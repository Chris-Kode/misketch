//! What the rasterizer needs to know about each node beyond the document:
//! its outline and text as drawable paths, and the area its subtree can
//! paint. Built once per document and updated from each [`Change`], so
//! drawing a tile never parses paths or lays out text again.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use kurbo::{BezPath, Rect};
use misketch_core::shape::StrokeGeometry;
use misketch_core::{
    Change, Document, Effect, FillRule, Node, NodeId, NodeKind, Op, PaintKind, StrokeJoin, shape,
    text,
};

use crate::geometry::{to_skia_path, union};
use crate::grid::{ChildGrid, LARGE};

/// A node's drawable geometry in its local coordinates.
#[derive(Debug, Default)]
pub(crate) struct Shape {
    /// The whole outline for the rasterizer, to stroke; `None` when it
    /// encloses nothing.
    pub path: Option<tiny_skia::Path>,
    /// The filled area: the union of these paths, each filled with its own
    /// rule.
    pub regions: Vec<Region>,
    /// Text only: glyph runs with the span whose fills paint them.
    pub runs: Vec<Run>,
    /// Text only: glyphs with their own colors (emoji), drawn as images on
    /// top of the runs.
    pub color_glyphs: Vec<text::ColorGlyph>,
    /// The stroke, ready to draw.
    pub stroke: StrokeGeometry,
    /// The path the stroke strokes, for the rasterizer.
    pub stroke_path: Option<tiny_skia::Path>,
    /// What the node paints itself (fills, strokes, markers), excluding
    /// children and effects. `None` when it paints nothing.
    pub ink: Option<Rect>,
}

/// One path of an outline with the rule that decides its inside.
#[derive(Clone, Debug)]
pub(crate) struct Region {
    /// The path, in local coordinates.
    pub outline: BezPath,
    /// The path for the rasterizer.
    pub path: tiny_skia::Path,
    /// Which enclosed areas are inside.
    pub rule: FillRule,
    /// Vector network regions with fills of their own; `None` paints the
    /// region with the layer's fills.
    pub paints: Option<Vec<misketch_core::Paint>>,
}

impl Region {
    fn new(outline: BezPath, rule: FillRule) -> Option<Self> {
        Self::painted(outline, rule, None)
    }

    fn painted(
        outline: BezPath,
        rule: FillRule,
        paints: Option<Vec<misketch_core::Paint>>,
    ) -> Option<Self> {
        Some(Self {
            path: to_skia_path(&outline)?,
            outline,
            rule,
            paints,
        })
    }
}

/// A shape's regions grouped by the paints that fill them: the layer's own
/// fills first, then each set of region fills (vector networks only).
/// Borrows the regions when they all use the layer's fills.
pub(crate) fn paint_groups<'a>(
    regions: &'a [Region],
    layer_fills: &'a [misketch_core::Paint],
) -> Vec<(&'a [misketch_core::Paint], std::borrow::Cow<'a, [Region]>)> {
    if regions.iter().all(|region| region.paints.is_none()) {
        return vec![(layer_fills, std::borrow::Cow::Borrowed(regions))];
    }
    let mut groups: Vec<(&[misketch_core::Paint], Vec<Region>)> = Vec::new();
    for region in regions {
        let paints = region.paints.as_deref().unwrap_or(layer_fills);
        match groups.iter_mut().find(|(group, _)| *group == paints) {
            Some((_, members)) => members.push(region.clone()),
            None => groups.push((paints, vec![region.clone()])),
        }
    }
    groups
        .into_iter()
        .map(|(paints, members)| (paints, std::borrow::Cow::Owned(members)))
        .collect()
}

/// Glyph outlines painted with one set of fills.
#[derive(Debug)]
pub(crate) struct Run {
    /// The outlines, in the text layer's local coordinates.
    pub outline: BezPath,
    /// The outlines for the rasterizer.
    pub path: Option<tiny_skia::Path>,
    /// The span whose fills paint the run; `None` for the layer's fills.
    pub span: Option<usize>,
}

/// One node's cached geometry.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    /// The node's own shape.
    pub shape: Arc<Shape>,
    /// Everything the node's subtree can paint, effects included, in the
    /// node's local coordinates. `None` when it paints nothing (hidden).
    pub bounds: Option<Rect>,
    /// Changes whenever the node's shape is made again, so caches of what
    /// it draws can tell they are out of date.
    pub version: u64,
}

/// Cached geometry for every node of a document (or of one subtree).
#[derive(Clone, Debug, Default)]
pub(crate) struct Scene {
    entries: imbl::HashMap<NodeId, Entry>,
    /// Spatial indexes of containers with many children.
    grids: imbl::HashMap<NodeId, ChildGrid>,
    /// Nodes that are masks (visible or not).
    masks: imbl::OrdSet<NodeId>,
    /// Visible nodes that read what is behind them, and how far.
    backdrops: imbl::HashMap<NodeId, f64>,
    /// The font revision text shapes were made with.
    fonts: u64,
}

/// The scenes of recently rendered pages, kept so that rendering the same
/// document again (or a slightly edited one) remakes only what changed.
#[derive(Default)]
pub(crate) struct Scenes {
    /// Most recently used first: page, the document it was made from, and
    /// the page's scene.
    recent: std::sync::Mutex<Vec<(NodeId, Document, Arc<Scene>)>>,
}

impl Scenes {
    /// How many pages are kept.
    const KEPT: usize = 4;

    /// The scene of `root` in `document`. A page's scene is kept and brought
    /// up to date on later calls; it is reused as is for an unchanged
    /// document (same revision), also for any layer on that page. Other
    /// subtrees are built each time, which is cheap for them and keeps
    /// one-off documents (staged prototype frames, previews) from evicting
    /// pages.
    pub(crate) fn of(&self, document: &Document, root: NodeId) -> Arc<Scene> {
        let lock = || {
            self.recent
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        let page = document.page_of(root);
        let unchanged = lock()
            .iter()
            .find(|(cached, old, scene)| {
                Some(*cached) == page
                    && old.revision() == document.revision()
                    && !scene.fonts_changed()
            })
            .map(|(_, _, scene)| scene.clone());
        if let Some(scene) = unchanged {
            return scene;
        }
        if document
            .node(root)
            .is_none_or(|node| node.kind != NodeKind::Page)
        {
            return Arc::new(Scene::build(document, root));
        }
        let previous = {
            let recent = lock();
            recent
                .iter()
                .find(|(page, ..)| *page == root)
                .map(|(_, old, scene)| (old.clone(), scene.clone()))
        };
        let scene = match previous {
            Some((old, scene))
                if !scene.fonts_changed() && old.revision() == document.revision() =>
            {
                scene
            }
            Some((old, scene)) if !scene.fonts_changed() => {
                let mut scene = Scene::clone(&scene);
                scene.refresh(&old, document, root);
                Arc::new(scene)
            }
            _ => Arc::new(Scene::build(document, root)),
        };
        let mut recent = lock();
        recent.retain(|(page, ..)| *page != root);
        recent.insert(0, (root, document.clone(), scene.clone()));
        recent.truncate(Self::KEPT);
        scene
    }
}

/// A region of a page that must be drawn again.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Damage {
    /// The page.
    pub page: NodeId,
    /// The region, in page coordinates.
    pub area: Rect,
}

/// A rectangle covering any page.
pub(crate) const EVERYWHERE: Rect = Rect::new(-1e300, -1e300, 1e300, 1e300);

impl Scene {
    /// The geometry of `root` and everything below it.
    pub(crate) fn build(document: &Document, root: NodeId) -> Self {
        let mut scene = Self {
            fonts: text::fonts::revision(),
            ..Self::default()
        };
        let mut order: Vec<NodeId> = std::iter::once(root)
            .chain(document.descendants(root))
            .collect();
        // Children before parents: bounds need them.
        order.reverse();
        // Shapes are independent of each other: make them on every core.
        let threads = std::thread::available_parallelism().map_or(1, |count| count.get());
        let chunk = order.len().div_ceil(threads).max(256);
        let shapes: Vec<Shape> = std::thread::scope(|scope| {
            let handles: Vec<_> = order
                .chunks(chunk)
                .map(|ids| {
                    scope.spawn(move || {
                        ids.iter()
                            .map(|id| {
                                document
                                    .node(*id)
                                    .map(|node| shape_of(document, *id, node))
                                    .unwrap_or_default()
                            })
                            .collect::<Vec<Shape>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().unwrap_or_default())
                .collect()
        });
        for (id, shape) in order.into_iter().zip(shapes) {
            if let Some(node) = document.node(id) {
                scene.install_shape(id, node, shape);
            }
            scene.refresh_bounds(document, id, &BTreeSet::new());
        }
        scene
    }

    /// The children of `parent` that may paint inside `area` (the parent's
    /// local coordinates), in sibling order; `None` when the parent keeps
    /// no index (few children), meaning all of them.
    pub(crate) fn children_in(&self, parent: NodeId, area: Rect) -> Option<Vec<NodeId>> {
        Some(self.grids.get(&parent)?.query(area))
    }

    /// The position at which `child` is drawn among its siblings (0 is the
    /// bottom), following `first_on_top`.
    pub(crate) fn drawing_position(&self, document: &Document, child: NodeId) -> Option<usize> {
        let parent = document.parent(child)?;
        let count = document.children(parent).len();
        let index = self.child_index(document, child)?;
        let first_on_top = document
            .node(parent)
            .is_some_and(|node| node.layout.first_on_top);
        Some(if first_on_top {
            count - 1 - index
        } else {
            index
        })
    }

    /// The position of `child` in its parent's list of children.
    pub(crate) fn child_index(&self, document: &Document, child: NodeId) -> Option<usize> {
        match self.grids.get(&document.parent(child)?) {
            Some(grid) => grid.position(child),
            None => document.index_in_parent(child),
        }
    }

    /// Whether a visible mask is drawn below `id` among its siblings, which
    /// makes it mask `id`.
    pub(crate) fn masked(&self, document: &Document, id: NodeId) -> bool {
        let parent = document.parent(id);
        let Some(position) = self.drawing_position(document, id) else {
            return false;
        };
        self.masks.iter().any(|mask| {
            document.parent(*mask) == parent
                && document.node(*mask).is_some_and(|node| node.visible)
                && self
                    .drawing_position(document, *mask)
                    .is_some_and(|below| below < position)
        })
    }

    /// Whether a mask is among the children of `parent`.
    pub(crate) fn has_mask_child(&self, document: &Document, parent: NodeId) -> bool {
        self.masks
            .iter()
            .any(|mask| document.parent(*mask) == Some(parent))
    }

    /// How far beyond itself any node in `root`'s subtree (`root`
    /// included) reads what is behind it (background blurs, glass), in
    /// pixels; 0.0 when none does.
    pub(crate) fn backdrop_reach(&self, document: &Document, root: NodeId) -> f64 {
        self.backdrop_reach_within(document, root, f64::INFINITY)
    }

    /// Like [`Scene::backdrop_reach`], leaving out the nodes that reach
    /// farther than `limit`.
    pub(crate) fn backdrop_reach_within(
        &self,
        document: &Document,
        root: NodeId,
        limit: f64,
    ) -> f64 {
        self.backdrops
            .iter()
            .filter(|(id, _)| **id == root || document.is_ancestor(root, **id))
            .map(|(_, radius)| *radius)
            .filter(|radius| *radius <= limit)
            .fold(0.0, f64::max)
    }

    /// Whether fonts were added or removed since text was shaped, so text
    /// shapes (and everything drawn from them) are out of date.
    pub(crate) fn fonts_changed(&self) -> bool {
        self.fonts != text::fonts::revision()
    }

    /// The cached geometry of a node.
    pub(crate) fn get(&self, id: NodeId) -> Option<&Entry> {
        self.entries.get(&id)
    }

    /// Where a node's subtree can paint, in page coordinates.
    pub(crate) fn page_bounds(&self, document: &Document, id: NodeId) -> Option<Rect> {
        let bounds = self.get(id)?.bounds?;
        Some(document.world_transform(id).transform_rect_bbox(bounds))
    }

    /// Brings the cache from `old` to `new` (which differ by `change`) and
    /// returns the page regions whose pixels may differ.
    pub(crate) fn update(
        &mut self,
        old: &Document,
        new: &Document,
        change: &Change,
    ) -> Vec<Damage> {
        let touched = change.touched();
        let mut damage = Vec::new();
        // Containers whose list of children changed rebuild their index.
        let mut restructured = BTreeSet::new();
        for op in change.ops() {
            match op {
                Op::Insert { parent, .. } => {
                    restructured.insert(*parent);
                }
                Op::Remove { id } => restructured.extend(old.parent(*id)),
                Op::Move { id, parent, .. } => {
                    restructured.insert(*parent);
                    restructured.extend(old.parent(*id));
                }
                _ => {}
            }
        }
        // Resizing or rounding a plainly painted box changes pixels only
        // along its edges and corners.
        let edges: HashMap<NodeId, Vec<Rect>> = touched
            .iter()
            .filter_map(|id| Some((*id, edge_damage(old.node(*id)?, new.node(*id)?)?)))
            .filter(|_| change.ops().iter().all(|op| matches!(op, Op::Patch { .. })))
            .collect();
        for (id, regions) in &edges {
            let Some(page) = new.page_of(*id) else {
                continue;
            };
            let to_page = new.world_transform(*id);
            for region in regions {
                self.push_widened(
                    new,
                    *id,
                    page,
                    Some(to_page.transform_rect_bbox(*region)),
                    &mut damage,
                );
            }
        }
        for id in touched.iter().filter(|id| !edges.contains_key(id)) {
            self.collect_damage(old, *id, &mut damage);
        }

        // A layer that only moved keeps its shape (and cached drawings).
        let mut only_moves: HashMap<NodeId, bool> = HashMap::new();
        for op in change.ops() {
            if let Some(id) = op.node_id() {
                let moves =
                    matches!(op, Op::Patch { patch, .. } if patch.fields() == ["transform"]);
                *only_moves.entry(id).or_insert(true) &= moves;
            }
        }
        self.apply(old, new, &touched, &restructured, &only_moves);

        for id in touched.iter().filter(|id| !edges.contains_key(id)) {
            self.collect_damage(new, *id, &mut damage);
        }
        damage
    }

    /// Brings the cache of `root`'s subtree from `old` to `new` without a
    /// record of the change: nodes are compared by identity (an edit copies
    /// only the nodes it changes), so this costs a walk of the subtree but
    /// remakes only what changed.
    pub(crate) fn refresh(&mut self, old: &Document, new: &Document, root: NodeId) {
        let mut touched = BTreeSet::new();
        let mut restructured = BTreeSet::new();
        for id in std::iter::once(root).chain(new.descendants(root)) {
            let current = new.node(id);
            match (old.node(id), current) {
                (Some(before), Some(after)) if std::ptr::eq(before, after) => {}
                (Some(before), Some(after)) => {
                    touched.insert(id);
                    if before.children() != after.children() {
                        restructured.insert(id);
                        // Children that left are gone or moved elsewhere.
                        touched.extend(
                            before
                                .children()
                                .iter()
                                .filter(|child| new.parent(**child) != Some(id)),
                        );
                    }
                }
                _ => {
                    touched.insert(id);
                    restructured.extend(new.parent(id));
                }
            }
        }
        self.apply(old, new, &touched, &restructured, &HashMap::new());
    }

    /// Remakes the cache for the `touched` nodes (as they are in `new`),
    /// drops nodes that are gone, and updates bounds up the tree.
    /// `restructured` containers changed their list of children;
    /// `only_moves` tells which nodes changed nothing but their transform.
    fn apply(
        &mut self,
        old: &Document,
        new: &Document,
        touched: &BTreeSet<NodeId>,
        restructured: &BTreeSet<NodeId>,
        only_moves: &HashMap<NodeId, bool>,
    ) {
        for id in touched {
            if old.contains(*id) {
                let subtree = std::iter::once(*id).chain(old.descendants(*id));
                let gone: Vec<NodeId> = subtree.filter(|id| !new.contains(*id)).collect();
                for id in gone {
                    self.entries.remove(&id);
                    self.grids.remove(&id);
                    self.masks.remove(&id);
                    self.backdrops.remove(&id);
                }
            }
        }

        // Shapes: touched nodes, nodes inserted below them, and boolean
        // ancestors whose outline is made of their children.
        let mut reshape = BTreeSet::new();
        let mut rebound = BTreeSet::new();
        let moved_only = |entries: &imbl::HashMap<NodeId, Entry>, id: NodeId| {
            only_moves.get(&id).copied().unwrap_or(false) && entries.contains_key(&id)
        };
        for &changed in touched.iter().filter(|id| new.contains(**id)) {
            if !moved_only(&self.entries, changed) {
                reshape.insert(changed);
            }
            rebound.insert(changed);
            for id in new.descendants(changed) {
                if !self.entries.contains_key(&id) {
                    reshape.insert(id);
                    rebound.insert(id);
                }
            }
            for ancestor in new.ancestors(changed) {
                rebound.insert(ancestor);
                if new
                    .node(ancestor)
                    .is_some_and(|node| node.kind == NodeKind::Boolean)
                {
                    reshape.insert(ancestor);
                }
            }
        }
        // Old parents of moved or removed nodes lose content.
        for id in touched {
            if let Some(parent) = old.parent(*id).filter(|parent| new.contains(*parent)) {
                rebound.insert(parent);
                rebound.extend(new.ancestors(parent));
            }
        }
        let depth = |id: &NodeId| new.ancestors(*id).count();
        let mut order: Vec<NodeId> = rebound.into_iter().collect();
        order.sort_by_key(|id| std::cmp::Reverse(depth(id)));
        for id in order {
            if reshape.contains(&id) {
                self.refresh_shape(new, id);
            }
            self.refresh_bounds(new, id, restructured);
        }
    }

    /// Adds the page region where `id` paints in `document` (as cached) to
    /// `damage`, widened by what its ancestors derive from it.
    fn collect_damage(&self, document: &Document, id: NodeId, damage: &mut Vec<Damage>) {
        let Some(page) = document.page_of(id) else {
            return;
        };
        let Some(node) = document.node(id) else {
            return;
        };
        if node.kind == NodeKind::Page || node.kind == NodeKind::Document {
            damage.push(Damage {
                page,
                area: EVERYWHERE,
            });
            return;
        }
        let mut area = self.page_bounds(document, id);
        // A mask decides the visibility of its siblings anywhere in them.
        if node.mask.is_some() {
            area = union(
                area,
                document
                    .parent(id)
                    .and_then(|parent| self.page_bounds(document, parent)),
            );
        }
        self.push_widened(document, id, page, area, damage);
    }

    /// Adds `area` (page coordinates) where `id` changed to `damage`,
    /// widened by what its ancestors derive from it: effects, and boolean
    /// outlines made of it.
    fn push_widened(
        &self,
        document: &Document,
        id: NodeId,
        page: NodeId,
        mut area: Option<Rect>,
        damage: &mut Vec<Damage>,
    ) {
        for ancestor in document.ancestors(id) {
            let Some(ancestor_node) = document.node(ancestor) else {
                break;
            };
            if ancestor_node.kind == NodeKind::Page {
                break;
            }
            if ancestor_node.kind == NodeKind::Boolean {
                area = union(area, self.page_bounds(document, ancestor));
            }
            area = area
                .map(|area| area.inflate(effect_reach(ancestor_node), effect_reach(ancestor_node)));
        }
        if let Some(area) = area {
            damage.push(Damage { page, area });
        }
    }

    fn refresh_shape(&mut self, document: &Document, id: NodeId) {
        let Some(node) = document.node(id) else {
            return;
        };
        let shape = shape_of(document, id, node);
        self.install_shape(id, node, shape);
    }

    fn install_shape(&mut self, id: NodeId, node: &Node, shape: Shape) {
        let shape = Arc::new(shape);
        let version = next_version();
        match self.entries.get_mut(&id) {
            Some(entry) => {
                entry.shape = shape;
                entry.version = version;
            }
            None => {
                self.entries.insert(
                    id,
                    Entry {
                        shape,
                        bounds: None,
                        version,
                    },
                );
            }
        }
        if node.mask.is_some() {
            self.masks.insert(id);
        } else {
            self.masks.remove(&id);
        }
        let reach = own_backdrop_reach(node);
        if reach > 0.0 && node.visible {
            self.backdrops.insert(id, reach);
        } else {
            self.backdrops.remove(&id);
        }
    }

    fn refresh_bounds(&mut self, document: &Document, id: NodeId, restructured: &BTreeSet<NodeId>) {
        let Some(node) = document.node(id) else {
            return;
        };
        if !self.entries.contains_key(&id) {
            self.refresh_shape(document, id);
        }
        let Some(entry) = self.entries.get(&id) else {
            return;
        };
        let mut content = entry.shape.ink;
        if draws_children(node) {
            let mut children = self.children_content(document, id, restructured);
            if node.clips_content {
                children = children.map(|children| children.intersect(node.local_bounds()));
            }
            content = union(content, children);
        }
        let bounds = if node.visible && node.kind != NodeKind::Slice {
            content.map(|content| with_effects(node, content))
        } else {
            None
        };
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.bounds = bounds;
        }
        // Keep the parent's index current, unless it is rebuilt anyway.
        if let Some(parent) = document
            .parent(id)
            .filter(|parent| !restructured.contains(parent))
            && let Some(grid) = self.grids.get_mut(&parent)
        {
            grid.update(
                id,
                bounds.map(|bounds| node.transform.transform_rect_bbox(bounds)),
            );
        }
    }

    /// What a container's children paint, in its coordinates. Containers
    /// with many children answer from their index, building it when needed.
    fn children_content(
        &mut self,
        document: &Document,
        id: NodeId,
        restructured: &BTreeSet<NodeId>,
    ) -> Option<Rect> {
        let children = document.children(id);
        if children.len() < LARGE {
            self.grids.remove(&id);
            return children
                .iter()
                .filter_map(|child| self.placed_bounds(document, *child))
                .fold(None, |content, bounds| union(content, Some(bounds)));
        }
        if restructured.contains(&id) || !self.grids.contains_key(&id) {
            let placed: Vec<(NodeId, Option<Rect>)> = children
                .iter()
                .map(|child| (*child, self.placed_bounds(document, *child)))
                .collect();
            self.grids.insert(id, ChildGrid::new(&placed));
        }
        self.grids.get(&id).and_then(ChildGrid::content)
    }

    /// A child's bounds in its parent's coordinates.
    fn placed_bounds(&self, document: &Document, child: NodeId) -> Option<Rect> {
        let bounds = self.entries.get(&child)?.bounds?;
        Some(document.node(child)?.transform.transform_rect_bbox(bounds))
    }
}

/// A number never handed out before, for [`Entry::version`].
fn next_version() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A node's children in the order they are drawn, bottom first. Auto
/// layout containers can draw their first child on top.
pub(crate) fn drawing_order<'a>(
    document: &'a Document,
    id: NodeId,
) -> std::borrow::Cow<'a, [NodeId]> {
    let children = document.children(id);
    match document.node(id) {
        Some(node) if node.layout.first_on_top => children.iter().rev().copied().collect(),
        _ => std::borrow::Cow::Borrowed(children),
    }
}

/// Whether a node's children are drawn as layers of their own (a boolean's
/// children only contribute to its outline).
pub(crate) fn draws_children(node: &Node) -> bool {
    node.kind.is_container() && node.kind != NodeKind::Boolean
}

fn shape_of(document: &Document, id: NodeId, node: &Node) -> Shape {
    let mut runs = Vec::new();
    let mut color_glyphs = Vec::new();
    let (outline, regions) = if node.kind == NodeKind::Text {
        let layout = text::layout(&node.text, node.size);
        color_glyphs = layout.color_glyphs.clone();
        let mut outline = BezPath::new();
        for run in &layout.runs {
            outline.extend(run.outline.iter());
            runs.push(Run {
                path: to_skia_path(&run.outline),
                outline: run.outline.clone(),
                span: run.span,
            });
        }
        let regions = Region::new(outline.clone(), FillRule::NonZero)
            .into_iter()
            .collect();
        (outline, regions)
    } else {
        let paths = shape::outline(document, id).paths;
        let mut outline = BezPath::new();
        for path in &paths {
            outline.extend(path.path.iter());
        }
        let regions = paths
            .into_iter()
            .filter_map(|path| Region::painted(path.path, path.fill_rule, path.fills))
            .collect();
        (outline, regions)
    };
    // Strokes without a visible paint draw nothing and reach nowhere.
    let stroke = if node.strokes.iter().any(|paint| paint.visible) {
        shape::stroke_geometry(document, id)
    } else {
        StrokeGeometry::default()
    };
    let stroke_path = stroke
        .outline
        .as_ref()
        .and_then(|outline| to_skia_path(&outline.path));
    let path = to_skia_path(&outline);
    let glyph_ink = color_glyphs
        .iter()
        .map(|glyph| glyph.bounds)
        .reduce(|a, b| a.union(b));
    let ink = union(ink_of(node, &outline, &stroke), glyph_ink);
    Shape {
        path,
        regions,
        runs,
        color_glyphs,
        stroke,
        stroke_path,
        ink,
    }
}

/// The area a node paints itself, in local coordinates.
fn ink_of(node: &Node, outline: &BezPath, stroke: &StrokeGeometry) -> Option<Rect> {
    use kurbo::Shape as _;
    let has_fill = node.fills.iter().any(|paint| paint.visible);
    // Masks and shadows need the silhouette even without paints.
    let silhouette = has_fill || node.mask.is_some() || node.effects.iter().any(Effect::is_visible);
    let fill = (silhouette && !outline.elements().is_empty()).then(|| outline.bounding_box());
    union(fill, stroke_ink(node, stroke))
}

/// The area a stroke covers, in local coordinates: its outline widened by
/// half the stroke width (allowing for miter joins and square caps), plus
/// rings and arrowheads.
fn stroke_ink(node: &Node, stroke: &StrokeGeometry) -> Option<Rect> {
    use kurbo::Shape as _;
    let style = &node.stroke;
    let miter = match style.join {
        StrokeJoin::Miter => style.miter_limit.max(1.0),
        _ => 1.0,
    };
    let outline = stroke.outline.as_ref().and_then(|outline| {
        let reach = outline.width / 2.0 * miter * std::f64::consts::SQRT_2;
        (!outline.path.elements().is_empty())
            .then(|| outline.path.bounding_box().inflate(reach, reach))
    });
    let fills = stroke
        .fills
        .iter()
        .map(|fill| fill.bounding_box())
        .reduce(|a, b| a.union(b));
    let reach = style.weight.max(0.0) * miter * std::f64::consts::SQRT_2;
    let lines = stroke
        .lines
        .iter()
        .map(|line| line.bounding_box().inflate(reach, reach))
        .reduce(|a, b| a.union(b));
    union(union(outline, fills), lines)
}

/// How far the stroke of a box reaches outside it, in local pixels.
fn box_stroke_reach(node: &Node) -> f64 {
    if !node.strokes.iter().any(|paint| paint.visible) {
        return 0.0;
    }
    let style = &node.stroke;
    let weight = match style.side_weights {
        Some(sides) => sides.top.max(sides.right).max(sides.bottom).max(sides.left),
        None => style.weight,
    }
    .max(0.0);
    let miter = match style.join {
        StrokeJoin::Miter => style.miter_limit.max(1.0),
        _ => 1.0,
    };
    weight * miter * std::f64::consts::SQRT_2
}

/// How far a node's effects reach outside what it paints, in local pixels,
/// in any direction.
pub(crate) fn effect_reach(node: &Node) -> f64 {
    let texture = texture_reach(node);
    node.effects
        .iter()
        .filter(|effect| effect.is_visible())
        .map(|effect| match effect {
            Effect::DropShadow(shadow) => {
                texture
                    + shadow.x.abs().max(shadow.y.abs())
                    + shadow.spread.max(0.0)
                    + blur_extent(shadow.blur)
            }
            Effect::LayerBlur(blur) => texture + blur_extent(blur.largest_radius()),
            Effect::Texture(_) => texture,
            Effect::InnerShadow(_)
            | Effect::BackgroundBlur(_)
            | Effect::Noise(_)
            | Effect::Glass(_) => 0.0,
        })
        .fold(0.0, f64::max)
}

/// How far around a point a node's inner shadows read the node's own
/// shape, in local pixels: a pixel deep inside still needs to know where
/// the edge is.
pub(crate) fn inner_reach(node: &Node) -> f64 {
    node.effects
        .iter()
        .filter(|effect| effect.is_visible())
        .map(|effect| match effect {
            Effect::InnerShadow(shadow) => {
                shadow.x.abs().max(shadow.y.abs()) + shadow.spread.abs() + blur_extent(shadow.blur)
            }
            _ => 0.0,
        })
        .fold(0.0, f64::max)
}

/// How far textures move the layer's edges outward, in local pixels.
fn texture_reach(node: &Node) -> f64 {
    node.effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Texture(texture) if texture.visible && !texture.clip_to_shape => {
                Some(texture.radius.max(0.0))
            }
            _ => None,
        })
        .fold(0.0, f64::max)
}

/// `content` grown by the node's effects: textured edges, shadows outside
/// it and blurs. Agrees with `Document::render_bounds`.
fn with_effects(node: &Node, content: Rect) -> Rect {
    let texture = texture_reach(node);
    let content = content.inflate(texture, texture);
    let mut bounds = content;
    for effect in node.effects.iter().filter(|effect| effect.is_visible()) {
        if let Effect::DropShadow(shadow) = effect {
            let grow = shadow.spread.max(0.0) + blur_extent(shadow.blur);
            bounds =
                bounds.union((content + kurbo::Vec2::new(shadow.x, shadow.y)).inflate(grow, grow));
        }
    }
    for effect in node.effects.iter().filter(|effect| effect.is_visible()) {
        if let Effect::LayerBlur(blur) = effect {
            let grow = blur_extent(blur.largest_radius());
            bounds = bounds.inflate(grow, grow);
        }
    }
    bounds
}

/// How far beyond itself a node reads what is behind it, in its own
/// pixels: the widest reach of its visible backdrop effects.
pub(crate) fn own_backdrop_reach(node: &Node) -> f64 {
    node.effects
        .iter()
        .filter(|effect| effect.is_visible())
        .map(backdrop_effect_reach)
        .fold(0.0, f64::max)
}

/// How far around a pixel a backdrop effect reads what is behind its
/// node, in the node's pixels: the spread of a background blur, or of
/// glass (frost and refraction). 0.0 for the other effects.
pub(crate) fn backdrop_effect_reach(effect: &Effect) -> f64 {
    match effect {
        Effect::BackgroundBlur(blur) => blur_extent(blur.largest_radius()),
        Effect::Glass(glass) => blur_extent(glass.frost) + glass.depth.max(0.0) * 2.0,
        _ => 0.0,
    }
}

/// The Gaussian standard deviation of a blur with Figma's `radius`.
pub(crate) fn blur_sigma(radius: f64) -> f64 {
    radius.max(0.0) / 2.0
}

/// How far a blur of `radius` visibly spreads, in the same unit.
pub(crate) fn blur_extent(radius: f64) -> f64 {
    blur_sigma(radius) * 3.0
}

/// Where a box layer's pixels can differ between `before` and `after`, in
/// its local coordinates, when only its size or corner radii changed and its
/// paints do not depend on its size (solid colors, no dashes or effects).
/// `None` when the whole layer may differ.
fn edge_damage(before: &Node, after: &Node) -> Option<Vec<Rect>> {
    let plain = |node: &Node| {
        matches!(
            node.kind,
            NodeKind::Frame
                | NodeKind::Rectangle
                | NodeKind::Section
                | NodeKind::Component
                | NodeKind::ComponentSet
                | NodeKind::Instance
        ) && node
            .fills
            .iter()
            .chain(&node.strokes)
            .filter(|paint| paint.visible)
            .all(|paint| matches!(paint.kind, PaintKind::Solid { .. }))
            && node.stroke.dashes.is_empty()
            && node.mask.is_none()
            && node.corner_smoothing == 0.0
            && !node.effects.iter().any(Effect::is_visible)
    };
    if !plain(before) || !plain(after) || before.visible != after.visible {
        return None;
    }
    let patch = before.diff(after);
    if patch.is_empty()
        || patch
            .fields()
            .iter()
            .any(|field| !matches!(*field, "size" | "corner_radii"))
    {
        return None;
    }
    // Inside strokes and per-side rings reach inward by their full weight.
    let weight = |node: &Node| match node.stroke.side_weights {
        Some(sides) => sides.top.max(sides.right).max(sides.bottom).max(sides.left),
        None => node.stroke.weight,
    };
    let reach = box_stroke_reach(before).max(box_stroke_reach(after))
        + weight(before).max(weight(after)).max(0.0)
        + 1.0;
    let radius = before
        .corner_radii
        .iter()
        .chain(&after.corner_radii)
        .fold(0.0, |largest: f64, radius| largest.max(*radius));
    let (old, new) = (before.size, after.size);
    // Radii larger than half a side are scaled down to fit, so then every
    // corner follows the size.
    let shortest = old.width.min(old.height).min(new.width).min(new.height);
    if radius * 2.0 >= shortest {
        return None;
    }
    let right = old.width.max(new.width) + reach;
    let bottom = old.height.max(new.height) + reach;
    let mut regions = Vec::new();
    if old.width != new.width {
        regions.push(Rect::new(
            old.width.min(new.width) - reach - radius,
            -reach,
            right,
            bottom,
        ));
    }
    if old.height != new.height {
        regions.push(Rect::new(
            -reach,
            old.height.min(new.height) - reach - radius,
            right,
            bottom,
        ));
    }
    if before.corner_radii != after.corner_radii {
        let corner = radius + reach;
        for (x, y) in [
            (0.0, 0.0),
            (old.width, 0.0),
            (old.width, old.height),
            (0.0, old.height),
            (new.width, 0.0),
            (new.width, new.height),
            (0.0, new.height),
        ] {
            regions.push(Rect::new(x - corner, y - corner, x + corner, y + corner));
        }
    }
    Some(regions)
}
