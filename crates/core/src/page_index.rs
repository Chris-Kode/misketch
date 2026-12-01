//! A page prepared for spatial queries: a tree mirroring the page's visible
//! nodes, each with the bounds of its subtree in its own coordinates.
//!
//! Queries descend from the page, placing each node on the page as they go,
//! and enter only subtrees whose bounds contain what they look for, so they
//! touch a handful of nodes even on large pages. Because bounds are local, a
//! node's entry depends only on its own subtree: after an edit the tree is
//! rebuilt from the previous one, sharing every subtree that did not change,
//! and moving a frame does not touch its descendants.

use std::sync::Arc;

use kurbo::{Affine, Point, Rect, Vec2};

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
    /// Local box of everything a hit in this subtree can touch.
    reach: Option<Rect>,
    /// Local box of everything this subtree draws, effects included.
    render: Option<Rect>,
    /// Visible children, bottom first.
    children: Vec<Arc<Placed>>,
    /// For each child, the position of the mask sibling below it that clips
    /// it. Empty when no child is masked.
    masks: Vec<Option<usize>>,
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
    /// index of an earlier version of the same page. `None` if `page` does
    /// not exist.
    pub(crate) fn build(
        document: &Document,
        page: NodeId,
        previous: Option<&PageIndex>,
    ) -> Option<Self> {
        let node = document.node_arc(page)?;
        let root = place(
            document,
            node,
            Role::Layer,
            previous.map(|previous| &previous.root),
        )?;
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
            located
                .children()
                .find(|(child, _)| child.placed.node.id() == id)
                .map(|(child, _)| child)
        })
    }
}

impl<'a> Located<'a> {
    /// The visible children, bottom first, each with the mask that clips it.
    pub(crate) fn children(
        self,
    ) -> impl DoubleEndedIterator<Item = (Located<'a>, Option<Located<'a>>)> + 'a {
        let placed = self.placed;
        let clip_bounds = if placed.clips() {
            intersect(
                Some(self.to_page.transform_rect_bbox(placed.node.local_bounds())),
                self.clip_bounds,
            )
        } else {
            self.clip_bounds
        };
        let at = move |child: &'a Arc<Placed>| Located {
            placed: child,
            to_page: self.to_page * child.node.transform,
            clip_bounds,
        };
        placed
            .children
            .iter()
            .enumerate()
            .map(move |(position, child)| {
                let mask = placed
                    .masks
                    .get(position)
                    .copied()
                    .flatten()
                    .map(|mask| at(&placed.children[mask]));
                let mut child = at(child);
                if let Some(mask) = mask {
                    let mask_bounds = mask
                        .to_page
                        .transform_rect_bbox(mask.placed.geometry.shape_bounds);
                    child.clip_bounds = intersect(Some(mask_bounds), child.clip_bounds);
                }
                (child, mask)
            })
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
        self.page_bounds(self.placed.render)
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

/// Places `node` (visible, in `role`) and its visible subtree. Returns
/// `earlier`, the node's entry in the previous index, when nothing in the
/// subtree changed.
fn place(
    document: &Document,
    node: &Arc<Node>,
    role: Role,
    earlier: Option<&Arc<Placed>>,
) -> Option<Arc<Placed>> {
    let same_node = earlier.filter(|earlier| Arc::ptr_eq(&earlier.node, node));
    // A boolean group's geometry also depends on its children and text on
    // the fonts, which the cache checks; anything else is unchanged when its
    // node is.
    let geometry = match same_node {
        Some(earlier) if !matches!(node.kind, NodeKind::Boolean | NodeKind::Text) => {
            earlier.geometry.clone()
        }
        _ => derived::geometry(document, node.id())?,
    };
    let child_role = if node.kind == NodeKind::Boolean || role != Role::Layer {
        Role::Operand
    } else {
        Role::Layer
    };

    let earlier_children = earlier.map_or(&[][..], |earlier| &earlier.children);
    // Built only once a child differs from the earlier index, so unchanged
    // subtrees cost no allocation.
    let mut changed: Option<Vec<Arc<Placed>>> = None;
    let mut count = 0;
    for child in node.children() {
        let Some(child_node) = document.node_arc(*child).filter(|child| child.visible) else {
            continue;
        };
        // Children usually keep their order, so the earlier entry of this
        // child is almost always at the same position.
        let earlier_child = match earlier_children.get(count) {
            Some(candidate) if candidate.node.id() == *child => Some(candidate),
            _ => earlier_children
                .iter()
                .find(|candidate| candidate.node.id() == *child),
        };
        let role = if child_node.mask.is_some() && child_role == Role::Layer {
            Role::Mask
        } else {
            child_role
        };
        let Some(placed) = place(document, child_node, role, earlier_child) else {
            continue;
        };
        let unchanged = earlier_children
            .get(count)
            .is_some_and(|earlier| Arc::ptr_eq(earlier, &placed));
        match &mut changed {
            Some(children) => children.push(placed),
            None if unchanged => {}
            None => {
                let mut children = earlier_children[..count].to_vec();
                children.push(placed);
                changed = Some(children);
            }
        }
        count += 1;
    }
    let children = match changed {
        Some(children) => children,
        None if count == earlier_children.len() => {
            if let Some(earlier) = same_node
                && earlier.role == role
                && Arc::ptr_eq(&earlier.geometry, &geometry)
            {
                return Some(earlier.clone());
            }
            earlier_children.to_vec()
        }
        None => earlier_children[..count].to_vec(),
    };
    Some(Arc::new(summarize(node.clone(), geometry, role, children)))
}

/// Computes the subtree bounds of a node from its geometry and its placed
/// children.
fn summarize(
    node: Arc<Node>,
    geometry: Arc<NodeGeometry>,
    role: Role,
    children: Vec<Arc<Placed>>,
) -> Placed {
    let mut masks = Vec::new();
    let mut active_mask: Option<(usize, Rect)> = None;
    let mut children_reach = None;
    let mut children_drawn = None;
    for (position, child) in children.iter().enumerate() {
        let in_parent = |bounds: Option<Rect>| {
            let bounds = bounds.map(|bounds| child.node.transform.transform_rect_bbox(bounds));
            intersect(bounds, active_mask.map(|(_, mask_bounds)| mask_bounds))
        };
        children_reach = union(children_reach, in_parent(child.reach));
        if child.role == Role::Mask {
            masks.resize(children.len(), None);
            let mask_bounds = child
                .node
                .transform
                .transform_rect_bbox(child.geometry.shape_bounds);
            active_mask = Some((position, mask_bounds));
        } else {
            children_drawn = union(children_drawn, in_parent(child.render));
            if let Some((mask, _)) = active_mask {
                masks[position] = Some(mask);
            }
        }
    }
    let clip_box = (node.clips_content && crate::shape::has_box_outline(node.kind))
        .then(|| node.local_bounds());
    let children_reach = intersect(children_reach, clip_box);
    let children_drawn = intersect(children_drawn, clip_box);

    let reach = union(Some(geometry.reach_bounds), children_reach);
    let mut drawn = geometry.drawn_bounds.filter(|_| role == Role::Layer);
    if role == Role::Layer && node.kind != NodeKind::Boolean {
        drawn = union(drawn, children_drawn);
    }
    let render = with_effects(&node, drawn);
    Placed {
        node,
        geometry,
        role,
        reach,
        render,
        children,
        masks,
    }
}

/// `content` (local coordinates) grown by the node's visible drop shadows
/// and layer blurs.
///
/// Blur radii follow Figma and CSS: the radius is twice the Gaussian's
/// standard deviation, and bounds extend three deviations, past which less
/// than 0.3% of the color remains.
fn with_effects(node: &Node, content: Option<Rect>) -> Option<Rect> {
    let content = content?;
    let extent = |radius: f64| radius.max(0.0) * 1.5;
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
            bounds = bounds.inflate(extent(blur.radius), extent(blur.radius));
        }
    }
    Some(bounds)
}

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
