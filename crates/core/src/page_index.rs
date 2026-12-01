//! A page prepared for spatial queries: a tree mirroring the page's visible
//! nodes, each with the bounds of its subtree in its own coordinates.
//!
//! Queries descend from the page, placing each node on the page as they go,
//! and enter only subtrees whose bounds contain what they look for, so they
//! touch a handful of nodes even on large pages: each node keeps its
//! children's bounds side by side, so even a page with thousands of
//! top-level layers is filtered with one pass over a compact array.
//!
//! Because bounds are local, a node's entry depends only on its own subtree,
//! and moving a frame does not touch its descendants. After an edit the tree
//! is rebuilt from an earlier one: when it is known which nodes changed
//! ([`Changed`]), only their branches are visited and everything else is
//! shared as is.

use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, OnceLock};

use imbl::Vector;

use kurbo::{Affine, Point, Rect, Vec2};

mod grid;

use self::grid::ChildGrid;
use crate::derived::{self, NodeGeometry, union};
use crate::{Document, Effect, Node, NodeId, NodeKind};

/// The prepared page. See the module documentation.
#[derive(Debug)]
pub(crate) struct PageIndex {
    /// The page itself.
    root: Arc<Placed>,
    /// The page's transform (normally the identity).
    to_page: Affine,
}

/// How a node takes part in drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// Drawn with its own paints.
    Layer,
    /// Inside a boolean group or a mask: its shape counts, its paints are
    /// not drawn.
    Operand,
    /// A mask: clips the siblings above it and is not drawn itself.
    Mask,
}

/// A visible node and its visible subtree.
#[derive(Debug)]
pub(crate) struct Placed {
    pub(crate) node: Arc<Node>,
    pub(crate) geometry: Arc<NodeGeometry>,
    pub(crate) role: Role,
    /// Local box of everything a hit in this subtree can touch. Never too
    /// small; after edits it may be a little larger than needed.
    reach: Option<Rect>,
    /// Local box of everything this subtree draws, effects included; see
    /// [`Placed::render`].
    render: OnceLock<Option<Rect>>,
    /// Visible children, bottom first. Persistent vectors: replacing a few
    /// children of a node with thousands shares everything else.
    children: Vector<Arc<Placed>>,
    /// The children's ids, in the same order: found without touching them.
    child_ids: Vector<NodeId>,
    /// Each child's `reach` in this node's coordinates, cut by the mask that
    /// clips it (but not by this node's own clip).
    child_reach: Vector<Option<Rect>>,
    /// Each child's `render` in this node's coordinates, likewise.
    child_render: Vector<Option<Rect>>,
    /// For each child, the position of the mask sibling below it that clips
    /// it. Empty when no child is masked.
    masks: Vec<Option<usize>>,
    /// For containers with many children: where they are, by grid cell.
    grid: Option<ChildGrid>,
}

/// The nodes that changed since an earlier index, with all their ancestors:
/// the branches a rebuild must visit.
pub(crate) struct Changed(HashSet<NodeId, BuildHasherDefault<IdHasher>>);

impl Changed {
    /// The branches of `document` leading to the nodes in `touched`.
    pub(crate) fn new(document: &Document, touched: Vec<NodeId>) -> Self {
        let mut branches =
            HashSet::with_capacity_and_hasher(touched.len() * 4, BuildHasherDefault::default());
        for id in touched {
            if branches.insert(id) {
                for ancestor in document.ancestors(id) {
                    if !branches.insert(ancestor) {
                        break;
                    }
                }
            }
        }
        Self(branches)
    }

    fn contains(&self, id: NodeId) -> bool {
        self.0.contains(&id)
    }

    fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.0.iter().copied()
    }
}

/// Hashes node ids, which are already well-spread integers, with one
/// multiplication instead of SipHash: rebuilding a wide page asks the
/// [`Changed`] set about every child.
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(*byte)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// A placed node and where it lands on the page, as found by descending
/// from the page.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Located<'a> {
    pub(crate) placed: &'a Placed,
    /// Maps the node's local coordinates to page coordinates.
    pub(crate) to_page: Affine,
    /// Page-space box of every clip around the node; `None` when unclipped.
    pub(crate) clip_bounds: Option<Rect>,
}

impl PageIndex {
    /// Prepares `page`, sharing whatever is unchanged with `previous`, an
    /// index of an earlier version of the same page. With `changed`, the
    /// nodes that changed since `previous`, only their branches are visited;
    /// without it, every node is checked. `None` if `page` does not exist.
    pub(crate) fn build(
        document: &Document,
        page: NodeId,
        previous: Option<&PageIndex>,
        changed: Option<&Changed>,
    ) -> Option<Self> {
        let node = document.node_arc(page)?;
        let builder = Builder { document, changed };
        let root = builder.place(node, Role::Layer, previous.map(|previous| &previous.root))?;
        Some(Self {
            root,
            to_page: document.world_transform(page),
        })
    }

    /// The page, as the starting point of a descent.
    pub(crate) fn page(&self) -> Located<'_> {
        Located {
            placed: &self.root,
            to_page: self.to_page,
            clip_bounds: None,
        }
    }

    /// Node `id` placed on the page, if it is visible there. `path` lists
    /// its ancestors below the page, outermost first.
    pub(crate) fn locate(&self, path: impl IntoIterator<Item = NodeId>) -> Option<Located<'_>> {
        path.into_iter().try_fold(self.page(), |located, id| {
            let position = position_of(&located.placed.child_ids, id)?;
            Some(located.child(position).0)
        })
    }
}

impl<'a> Located<'a> {
    /// The visible children whose reach overlaps `area` (in this node's
    /// coordinates, edges included), bottom first, each with the mask that
    /// clips it.
    pub(crate) fn children_within(
        self,
        area: Rect,
    ) -> impl DoubleEndedIterator<Item = (Located<'a>, Option<Located<'a>>)> + 'a {
        let overlapping = move |position: &usize| {
            self.placed
                .child_reach
                .get(*position)
                .copied()
                .flatten()
                .is_some_and(|reach| overlaps(reach, area))
        };
        let candidates = self
            .placed
            .grid
            .as_ref()
            .and_then(|grid| grid.candidates(area));
        let positions: Vec<usize> = match candidates {
            Some(candidates) => candidates.into_iter().filter(overlapping).collect(),
            // Scanned a contiguous chunk at a time: most queries keep only a
            // few children.
            None => {
                let mut positions = Vec::new();
                let mut offset = 0;
                for chunk in self.placed.child_reach.leaves() {
                    positions.extend(
                        chunk
                            .iter()
                            .enumerate()
                            .filter(|(_, reach)| reach.is_some_and(|reach| overlaps(reach, area)))
                            .map(|(position, _)| offset + position),
                    );
                    offset += chunk.len();
                }
                positions
            }
        };
        positions
            .into_iter()
            .map(move |position| self.child(position))
    }

    /// The child at `position` with the mask that clips it.
    fn child(self, position: usize) -> (Located<'a>, Option<Located<'a>>) {
        let placed = self.placed;
        let clip_bounds = if placed.clips() {
            narrow(
                self.clip_bounds,
                self.to_page.transform_rect_bbox(placed.node.local_bounds()),
            )
        } else {
            self.clip_bounds
        };
        let at = |child: &'a Arc<Placed>| Located {
            placed: child,
            to_page: self.to_page * child.node.transform,
            clip_bounds,
        };
        let mask = placed
            .masks
            .get(position)
            .copied()
            .flatten()
            .map(|mask| at(&placed.children[mask]));
        let mut child = at(&placed.children[position]);
        if let Some(mask) = mask {
            let mask_bounds = mask
                .to_page
                .transform_rect_bbox(mask.placed.geometry.shape_bounds);
            child.clip_bounds = narrow(child.clip_bounds, mask_bounds);
        }
        (child, mask)
    }

    /// Page-space box of everything a hit in this subtree can touch.
    pub(crate) fn subtree_reach(self) -> Option<Rect> {
        self.page_bounds(self.placed.reach)
    }

    /// Page-space box of everything a hit on this node alone can touch.
    pub(crate) fn own_reach(self) -> Option<Rect> {
        self.page_bounds(Some(self.placed.geometry.reach_bounds))
    }

    /// Page-space box of everything this subtree draws.
    pub(crate) fn render_bounds(self) -> Option<Rect> {
        self.page_bounds(self.placed.render())
    }

    /// Whether `point` (page coordinates) is inside the shape this node
    /// clips with, when it is a clipping frame or a mask.
    pub(crate) fn clip_contains(self, point: Point) -> bool {
        let Some(local) = self.to_local(point) else {
            return false;
        };
        let fill = &self.placed.geometry.fill;
        if fill.paths.is_empty() {
            // A group used as a mask clips to its box.
            return self.placed.node.local_bounds().contains(local);
        }
        fill.paths.iter().any(|path| path.covers(local))
    }

    /// `point` in the node's local coordinates; `None` if the node is
    /// collapsed to nothing.
    pub(crate) fn to_local(self, point: Point) -> Option<Point> {
        (self.to_page.determinant().abs() > f64::EPSILON).then(|| self.to_page.inverse() * point)
    }

    /// How many page pixels one local pixel spans, on average.
    pub(crate) fn scale(self) -> f64 {
        self.to_page.determinant().abs().sqrt()
    }

    fn page_bounds(self, local: Option<Rect>) -> Option<Rect> {
        intersect(
            local.map(|bounds| self.to_page.transform_rect_bbox(bounds)),
            self.clip_bounds,
        )
    }
}

impl Placed {
    /// Whether the node hides what its children draw outside its box.
    pub(crate) fn clips(&self) -> bool {
        self.node.clips_content && crate::shape::has_box_outline(self.node.kind)
    }
}

/// Builds placements, reusing an earlier index.
struct Builder<'a> {
    document: &'a Document,
    changed: Option<&'a Changed>,
}

impl Builder<'_> {
    /// Whether node `id` is known to be unchanged since the earlier index.
    fn unchanged(&self, id: NodeId) -> bool {
        self.changed.is_some_and(|changed| !changed.contains(id))
    }

    /// Places `node` (visible, in `role`) and its visible subtree. Returns
    /// `earlier`, the node's entry in the earlier index, when nothing in the
    /// subtree changed.
    fn place(
        &self,
        node: &Arc<Node>,
        role: Role,
        earlier: Option<&Arc<Placed>>,
    ) -> Option<Arc<Placed>> {
        let same_node = earlier.filter(|earlier| Arc::ptr_eq(&earlier.node, node));
        if let Some(earlier) = same_node
            && earlier.role == role
            && self.unchanged(node.id())
        {
            return Some(earlier.clone());
        }
        // A boolean group's geometry also depends on its children and text on
        // the fonts, which the cache checks; anything else is unchanged when
        // its node is.
        let geometry = match same_node {
            Some(earlier) if !matches!(node.kind, NodeKind::Boolean | NodeKind::Text) => {
                earlier.geometry.clone()
            }
            _ => derived::geometry(self.document, node.id())?,
        };
        let child_role = if node.kind == NodeKind::Boolean || role != Role::Layer {
            Role::Operand
        } else {
            Role::Layer
        };
        // Children inherit their role, so only a parent placed as before can
        // keep its unchanged children.
        if let Some(earlier) = earlier
            && earlier.role == role
            && earlier.node.kind == node.kind
            && let Some(updates) = self.changed_children(node, child_role, earlier)
        {
            if updates.is_empty()
                && same_node.is_some()
                && earlier.role == role
                && Arc::ptr_eq(&earlier.geometry, &geometry)
            {
                return Some(earlier.clone());
            }
            return Some(Arc::new(update(
                earlier,
                node.clone(),
                geometry,
                role,
                updates,
            )));
        }
        let children = self.children(node, child_role, earlier);
        Some(Arc::new(summarize(node.clone(), geometry, role, children)))
    }

    /// When `node` has the same children as `earlier` did, in the same order
    /// and with the same ones visible and masking, the children to replace:
    /// those that changed, placed again, with their positions. `None` when
    /// the children must all be placed again (or nothing says which changed).
    fn changed_children(
        &self,
        node: &Node,
        role: Role,
        earlier: &Placed,
    ) -> Option<Vec<(usize, Arc<Placed>)>> {
        let changed = self.changed?;
        if !earlier.masks.is_empty() || node.children() != earlier.node.children() {
            return None;
        }
        let mut updates = Vec::new();
        for id in changed.ids() {
            if self.document.parent(id) != Some(node.id()) {
                continue;
            }
            let child = self.document.node_arc(id)?;
            let position = position_of(&earlier.child_ids, id);
            let placed = match (position, child.visible) {
                (None, false) => continue,
                (Some(position), true) => {
                    let before = &earlier.children[position];
                    // A child turning into a mask changes its siblings' clips.
                    if child.mask.is_some() != (before.role == Role::Mask) {
                        return None;
                    }
                    let role = if before.role == Role::Mask {
                        Role::Mask
                    } else {
                        role
                    };
                    let placed = self.place(child, role, Some(before))?;
                    if Arc::ptr_eq(&placed, before) {
                        continue;
                    }
                    (position, placed)
                }
                // Shown or hidden: the list of visible children changes.
                _ => return None,
            };
            updates.push(placed);
        }
        Some(updates)
    }

    /// Places all visible children of `node`, reusing those of `earlier`.
    fn children(&self, node: &Node, role: Role, earlier: Option<&Arc<Placed>>) -> Vec<Arc<Placed>> {
        let empty = Vector::new();
        let earlier_children = earlier.map_or(&empty, |earlier| &earlier.children);
        let empty_ids = Vector::new();
        let earlier_ids = earlier.map_or(&empty_ids, |earlier| &earlier.child_ids);
        let mut placed_children = Vec::with_capacity(node.children().len());
        // Children usually keep their order, so the earlier entry of a child
        // is almost always the next one.
        let mut cursor = 0;
        for child in node.children() {
            let earlier_child = match earlier_ids.get(cursor) {
                Some(candidate) if candidate == child => {
                    cursor += 1;
                    Some(&earlier_children[cursor - 1])
                }
                _ => None,
            };
            if let Some(earlier_child) = earlier_child
                && self.unchanged(*child)
                && earlier_child.role == child_role(&earlier_child.node, role)
            {
                // Unchanged since the earlier index: same node, same place.
                placed_children.push(earlier_child.clone());
                continue;
            }
            let Some(child_node) = self.document.node_arc(*child).filter(|child| child.visible)
            else {
                continue;
            };
            let earlier_child = earlier_child.or_else(|| {
                let position = position_of(earlier_ids, *child)?;
                cursor = cursor.max(position + 1);
                Some(&earlier_children[position])
            });
            if let Some(placed) =
                self.place(child_node, child_role(child_node, role), earlier_child)
            {
                placed_children.push(placed);
            }
        }
        placed_children
    }
}

/// The role of `child` among children placed in `role`: masks clip their
/// siblings, except inside boolean groups and masks, where only shape counts.
fn child_role(child: &Node, role: Role) -> Role {
    if child.mask.is_some() && role == Role::Layer {
        Role::Mask
    } else {
        role
    }
}

/// A node's entry from its geometry and all its placed children.
fn summarize(
    node: Arc<Node>,
    geometry: Arc<NodeGeometry>,
    role: Role,
    children: Vec<Arc<Placed>>,
) -> Placed {
    let mut child_reach = Vector::new();
    let mut child_render = Vector::new();
    let mut masks = Vec::new();
    let mut active_mask: Option<(usize, Rect)> = None;
    for (position, child) in children.iter().enumerate() {
        let mask_bounds = active_mask.map(|(_, bounds)| bounds);
        child_reach.push_back(intersect(in_parent(child, child.reach), mask_bounds));
        if child.role == Role::Mask {
            masks.resize(children.len(), None);
            let bounds = child
                .node
                .transform
                .transform_rect_bbox(child.geometry.shape_bounds);
            active_mask = Some((position, bounds));
            // A mask draws nothing itself.
            child_render.push_back(None);
        } else {
            child_render.push_back(intersect(in_parent(child, child.render()), mask_bounds));
            if let Some((mask, _)) = active_mask {
                masks[position] = Some(mask);
            }
        }
    }
    let child_ids = children.iter().map(|child| child.node.id()).collect();
    let grid = ChildGrid::build(&child_reach);
    complete(Placed {
        node,
        geometry,
        role,
        reach: None,
        render: OnceLock::new(),
        children: children.into_iter().collect(),
        child_ids,
        child_reach,
        child_render,
        masks,
        grid,
    })
}

/// `earlier` with its node, geometry and role replaced and some children
/// (at the given positions) replaced, sharing everything else. The children
/// must be the same nodes as before, with no masks among them.
fn update(
    earlier: &Placed,
    node: Arc<Node>,
    geometry: Arc<NodeGeometry>,
    role: Role,
    updates: Vec<(usize, Arc<Placed>)>,
) -> Placed {
    let mut children = earlier.children.clone();
    let mut child_reach = earlier.child_reach.clone();
    let mut child_render = earlier.child_render.clone();
    // Grown by what changed rather than recomputed over every child, so a
    // parent of thousands updates in constant time; the reach only prunes
    // queries, and the next full rebuild makes it tight again.
    let mut reach = union(earlier.reach, Some(geometry.reach_bounds));
    let clip_box = (node.clips_content && crate::shape::has_box_outline(node.kind))
        .then(|| node.local_bounds());
    let mut grid = earlier.grid.clone();
    for (position, child) in updates {
        let child_reach_in_parent = in_parent(&child, child.reach);
        reach = union(reach, intersect(child_reach_in_parent, clip_box));
        if let Some(grid) = &mut grid {
            let before = earlier.child_reach.get(position).copied().flatten();
            grid.update(position as u32, before, child_reach_in_parent);
        }
        child_reach.set(position, child_reach_in_parent);
        child_render.set(position, in_parent(&child, child.render()));
        children.set(position, child);
    }
    Placed {
        node,
        geometry,
        role,
        reach,
        render: OnceLock::new(),
        children,
        child_ids: earlier.child_ids.clone(),
        child_reach,
        child_render,
        masks: Vec::new(),
        grid,
    }
}

impl Placed {
    /// Local box of everything this subtree draws, effects included;
    /// computed on first use, since edits replace entries far more often than
    /// anything asks for render bounds.
    fn render(&self) -> Option<Rect> {
        *self.render.get_or_init(|| {
            let drawn_children = intersect(fold_union(&self.child_render), self.clip_box());
            let mut drawn = self
                .geometry
                .drawn_bounds
                .filter(|_| self.role == Role::Layer);
            if self.role == Role::Layer && self.node.kind != NodeKind::Boolean {
                drawn = union(drawn, drawn_children);
            }
            with_effects(&self.node, drawn)
        })
    }

    /// The box this node clips its children to, if it clips.
    fn clip_box(&self) -> Option<Rect> {
        self.clips().then(|| self.node.local_bounds())
    }
}

/// Fills in `placed`'s reach from its geometry and all per-child bounds.
fn complete(mut placed: Placed) -> Placed {
    let children_reach = intersect(fold_union(&placed.child_reach), placed.clip_box());
    placed.reach = union(Some(placed.geometry.reach_bounds), children_reach);
    placed
}

/// Where `id` is in `ids`, scanning a contiguous chunk at a time.
fn position_of(ids: &Vector<NodeId>, id: NodeId) -> Option<usize> {
    let mut offset = 0;
    for chunk in ids.leaves() {
        if let Some(position) = chunk.iter().position(|candidate| *candidate == id) {
            return Some(offset + position);
        }
        offset += chunk.len();
    }
    None
}

/// The union of all the boxes in `bounds`.
fn fold_union(bounds: &Vector<Option<Rect>>) -> Option<Rect> {
    bounds
        .leaves()
        .flat_map(|chunk| chunk.iter().copied())
        .fold(None, union)
}

/// `bounds`, in `child`'s coordinates, as a box in its parent's.
fn in_parent(child: &Placed, bounds: Option<Rect>) -> Option<Rect> {
    bounds.map(|bounds| child.node.transform.transform_rect_bbox(bounds))
}

/// `content` (local coordinates) grown by the node's visible drop shadows
/// and layer blurs, and edges moved out by textures.
///
/// Blur radii follow Figma and CSS: the radius is twice the Gaussian's
/// standard deviation, and bounds extend three deviations, past which less
/// than 0.3% of the color remains.
fn with_effects(node: &Node, content: Option<Rect>) -> Option<Rect> {
    let mut content = content?;
    let extent = |radius: f64| radius.max(0.0) * 1.5;
    // A texture moves edges outward by up to its radius.
    for effect in node.effects.iter().filter(|effect| effect.is_visible()) {
        if let Effect::Texture(texture) = effect
            && !texture.clip_to_shape
        {
            content = content.inflate(texture.radius.max(0.0), texture.radius.max(0.0));
        }
    }
    let mut bounds = content;
    for effect in node.effects.iter().filter(|effect| effect.is_visible()) {
        if let Effect::DropShadow(shadow) = effect {
            let reach = shadow.spread.max(0.0) + extent(shadow.blur);
            let shadow_bounds = content + Vec2::new(shadow.x, shadow.y);
            bounds = bounds.union(shadow_bounds.inflate(reach, reach));
        }
    }
    for effect in node.effects.iter().filter(|effect| effect.is_visible()) {
        if let Effect::LayerBlur(blur) = effect {
            let radius = blur.largest_radius();
            bounds = bounds.inflate(extent(radius), extent(radius));
        }
    }
    Some(bounds)
}

/// A clip region (`None`: unclipped) narrowed to `by`. A region narrowed to
/// nothing stays a (empty) region: it must not turn back into "unclipped".
fn narrow(clip: Option<Rect>, by: Rect) -> Option<Rect> {
    Some(match clip {
        None => by,
        Some(clip) if overlaps(clip, by) => clip.intersect(by),
        Some(_) => NOTHING,
    })
}

/// A clip region nothing is inside: no rectangle overlaps it.
const NOTHING: Rect = Rect::new(
    f64::INFINITY,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NEG_INFINITY,
);

/// The intersection of two optional rectangles, where `None` for `clip`
/// means "unclipped" and no overlap means nothing is left.
pub(crate) fn intersect(bounds: Option<Rect>, clip: Option<Rect>) -> Option<Rect> {
    let bounds = bounds?;
    let Some(clip) = clip else {
        return Some(bounds);
    };
    let overlaps = bounds.x0 <= clip.x1
        && clip.x0 <= bounds.x1
        && bounds.y0 <= clip.y1
        && clip.y0 <= bounds.y1;
    overlaps.then(|| bounds.intersect(clip))
}

/// Whether two rectangles overlap or touch.
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}
