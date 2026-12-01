//! What the rasterizer needs to know about each node beyond the document:
//! its outline and text as drawable paths, and the area its subtree can
//! paint. Built once per document and updated from each [`Change`], so
//! drawing a tile never parses paths or lays out text again.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use kurbo::{BezPath, Rect};
use misketch_core::{
    Change, Document, Effect, FillRule, Node, NodeId, NodeKind, Op, PaintKind, shape, text,
};

use crate::geometry::{StrokeGeometry, to_skia_path, union};

/// A node's drawable geometry in its local coordinates.
#[derive(Debug, Default)]
pub(crate) struct Shape {
    /// The outline that fills fill and strokes stroke. For text, every glyph
    /// run together.
    pub outline: BezPath,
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
    /// What the node paints itself (fills, strokes, markers), excluding
    /// children and effects. `None` when it paints nothing.
    pub ink: Option<Rect>,
}

/// One path of an outline with the rule that decides its inside.
#[derive(Debug)]
pub(crate) struct Region {
    /// The path, in local coordinates.
    pub outline: BezPath,
    /// The path for the rasterizer.
    pub path: tiny_skia::Path,
    /// Which enclosed areas are inside.
    pub rule: FillRule,
}

impl Region {
    fn new(outline: BezPath, rule: FillRule) -> Option<Self> {
        Some(Self {
            path: to_skia_path(&outline)?,
            outline,
            rule,
        })
    }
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
    /// The largest background blur radius in the subtree, in pixels.
    pub backdrop_blur: f64,
}

/// Cached geometry for every node of a document (or of one subtree).
#[derive(Clone, Debug, Default)]
pub(crate) struct Scene {
    entries: imbl::HashMap<NodeId, Entry>,
    /// The font revision text shapes were made with.
    fonts: u64,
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
        // Children before parents: boolean outlines and bounds need them.
        order.reverse();
        for id in order {
            scene.refresh_shape(document, id);
            scene.refresh_bounds(document, id);
        }
        scene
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

        for id in &touched {
            if old.contains(*id) {
                let subtree = std::iter::once(*id).chain(old.descendants(*id));
                let gone: Vec<NodeId> = subtree.filter(|id| !new.contains(*id)).collect();
                for id in gone {
                    self.entries.remove(&id);
                }
            }
        }

        // Shapes: touched nodes, nodes inserted below them, and boolean
        // ancestors whose outline is made of their children.
        let mut reshape = BTreeSet::new();
        let mut rebound = BTreeSet::new();
        for &changed in touched.iter().filter(|id| new.contains(**id)) {
            reshape.insert(changed);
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
        for id in &touched {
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
            self.refresh_bounds(new, id);
        }

        for id in touched.iter().filter(|id| !edges.contains_key(id)) {
            self.collect_damage(new, *id, &mut damage);
        }
        damage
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
        let shape = Arc::new(shape_of(document, id, node));
        match self.entries.get_mut(&id) {
            Some(entry) => entry.shape = shape,
            None => {
                self.entries.insert(
                    id,
                    Entry {
                        shape,
                        bounds: None,
                        backdrop_blur: 0.0,
                    },
                );
            }
        }
    }

    fn refresh_bounds(&mut self, document: &Document, id: NodeId) {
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
        let mut backdrop_blur = own_backdrop_blur(node);
        if draws_children(node) {
            let mut children = None;
            for child in document.children(id) {
                let (Some(child_node), Some(child_entry)) =
                    (document.node(*child), self.entries.get(child))
                else {
                    continue;
                };
                backdrop_blur = backdrop_blur.max(child_entry.backdrop_blur);
                if let Some(bounds) = child_entry.bounds {
                    children = union(
                        children,
                        Some(child_node.transform.transform_rect_bbox(bounds)),
                    );
                }
            }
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
            entry.backdrop_blur = if node.visible { backdrop_blur } else { 0.0 };
        }
    }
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
            .filter_map(|path| Region::new(path.path, path.fill_rule))
            .collect();
        (outline, regions)
    };
    let stroke = StrokeGeometry::of(node, &outline);
    let path = to_skia_path(&outline);
    let glyph_ink = color_glyphs
        .iter()
        .map(|glyph| glyph.bounds)
        .reduce(|a, b| a.union(b));
    let ink = union(ink_of(node, &outline, &stroke), glyph_ink);
    Shape {
        outline,
        path,
        regions,
        runs,
        color_glyphs,
        stroke,
        ink,
    }
}

/// The area a node paints itself, in local coordinates.
fn ink_of(node: &Node, outline: &BezPath, stroke: &StrokeGeometry) -> Option<Rect> {
    use kurbo::Shape as _;
    if outline.elements().is_empty() {
        return None;
    }
    let has_fill = node.fills.iter().any(|paint| paint.visible);
    if !has_fill && stroke.is_empty() {
        // Masks and shadows still need the silhouette.
        if node.mask.is_none() && !node.effects.iter().any(Effect::is_visible) {
            return None;
        }
    }
    let area = outline.bounding_box();
    let reach = StrokeGeometry::reach(node);
    Some(area.inflate(reach, reach))
}

/// How far a node's effects reach outside what it paints, in local pixels,
/// in any direction.
pub(crate) fn effect_reach(node: &Node) -> f64 {
    node.effects
        .iter()
        .filter(|effect| effect.is_visible())
        .map(|effect| match effect {
            Effect::DropShadow(shadow) => {
                shadow.x.abs().max(shadow.y.abs())
                    + shadow.spread.max(0.0)
                    + blur_extent(shadow.blur)
            }
            Effect::LayerBlur(blur) => blur_extent(blur.radius),
            Effect::InnerShadow(_) | Effect::BackgroundBlur(_) => 0.0,
        })
        .fold(0.0, f64::max)
}

/// `content` grown by the node's effects: shadows outside it and blurs.
fn with_effects(node: &Node, content: Rect) -> Rect {
    let mut bounds = content;
    for effect in node.effects.iter().filter(|effect| effect.is_visible()) {
        match effect {
            Effect::DropShadow(shadow) => {
                let grow = shadow.spread.max(0.0) + blur_extent(shadow.blur);
                bounds = bounds
                    .union((content + kurbo::Vec2::new(shadow.x, shadow.y)).inflate(grow, grow));
            }
            Effect::LayerBlur(blur) => {
                let grow = blur_extent(blur.radius);
                bounds = bounds.inflate(grow, grow);
            }
            Effect::InnerShadow(_) | Effect::BackgroundBlur(_) => {}
        }
    }
    bounds
}

fn own_backdrop_blur(node: &Node) -> f64 {
    node.effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::BackgroundBlur(blur) if blur.visible => Some(blur.radius),
            _ => None,
        })
        .fold(0.0, f64::max)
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
    let reach = StrokeGeometry::reach(before).max(StrokeGeometry::reach(after))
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
