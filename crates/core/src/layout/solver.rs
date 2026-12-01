//! State shared by one settle or resize pass, and the geometry helpers every
//! layout step uses.

use std::collections::{HashMap, HashSet};

use kurbo::{Affine, Rect, Size};

use crate::{Edit, LayoutMode, Node, NodeId, NodeKind};

/// The smallest width or height a resize leaves a node with, in pixels.
pub(super) const MIN_SIZE: f64 = 0.01;

/// Differences smaller than this (in pixels) are not written. Settling an
/// already settled document must record nothing, and recomputing a rotated
/// node's position can differ from the stored one in the last bits.
pub(super) const TOLERANCE: f64 = 1e-6;

/// A layout pass over an [`Edit`]: reads the document as edited so far and
/// records every change it makes through the edit.
pub(super) struct Solver<'e, 'a> {
    pub(super) edit: &'e mut Edit<'a>,
    /// Content sizes measured during the current layout, by node and the
    /// width and height imposed on it (`None` lets the node choose).
    pub(super) measured: HashMap<(NodeId, Option<u64>, Option<u64>), Size>,
    /// Auto layout containers whose content changed, so they must be laid out
    /// even when their parent gives them the same size as before.
    pub(super) pending: HashSet<NodeId>,
}

impl<'e, 'a> Solver<'e, 'a> {
    pub(super) fn new(edit: &'e mut Edit<'a>) -> Self {
        Self {
            edit,
            measured: HashMap::new(),
            pending: HashSet::new(),
        }
    }

    pub(super) fn node(&self, id: NodeId) -> Option<&Node> {
        self.edit.node(id)
    }

    /// Writes a node's size and transform, skipping values within
    /// [`TOLERANCE`] of the stored ones.
    pub(super) fn set_box(&mut self, id: NodeId, size: Size, transform: Affine) {
        let Some(node) = self.node(id) else { return };
        let size_changed = !same_size(node.size, size);
        let transform_changed = !same_transform(node.transform, transform);
        if size_changed || transform_changed {
            self.edit.update(id, |node| {
                if size_changed {
                    node.size = size;
                }
                if transform_changed {
                    node.transform = transform;
                }
            });
        }
    }

    /// Whether `id` is laid out by its parent's auto layout.
    pub(super) fn in_flow(&self, id: NodeId) -> bool {
        let Some(node) = self.node(id) else {
            return false;
        };
        node.visible
            && !node.layout_item.absolute
            && self
                .edit
                .parent(id)
                .and_then(|parent| self.node(parent))
                .is_some_and(flows)
    }
}

/// Whether a node arranges its children with auto layout.
pub(super) fn flows(node: &Node) -> bool {
    node.layout.mode != LayoutMode::None && can_flow(node.kind)
}

/// Whether nodes of this kind can be auto layout containers.
pub(super) fn can_flow(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Frame | NodeKind::Component | NodeKind::ComponentSet | NodeKind::Instance
    )
}

/// Whether a node's box always fits its children.
pub(super) fn fits_children(kind: NodeKind) -> bool {
    matches!(kind, NodeKind::Group | NodeKind::Boolean)
}

/// The axis-aligned box a node takes up in its parent's coordinates.
pub(super) fn footprint(node: &Node) -> Rect {
    node.transform.transform_rect_bbox(node.local_bounds())
}

/// How a node's local axes sit in its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Orientation {
    /// Local x runs along the parent's x axis (possibly flipped).
    Upright,
    /// Rotated by 90° or 270°: local x runs along the parent's y axis.
    Sideways,
    /// Rotated by any other angle.
    Tilted,
}

pub(super) fn orientation(transform: Affine) -> Orientation {
    let [a, b, c, d, ..] = transform.as_coeffs();
    const EPSILON: f64 = 1e-9;
    if b.abs() < EPSILON && c.abs() < EPSILON {
        Orientation::Upright
    } else if a.abs() < EPSILON && d.abs() < EPSILON {
        Orientation::Sideways
    } else {
        Orientation::Tilted
    }
}

/// `size` with both sides at least [`MIN_SIZE`]; a line keeps its zero height.
pub(super) fn clamp_size(kind: NodeKind, size: Size) -> Size {
    let height = if kind == NodeKind::Line && size.height <= 0.0 {
        0.0
    } else {
        size.height.max(MIN_SIZE)
    };
    Size::new(size.width.max(MIN_SIZE), height)
}

pub(super) fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= TOLERANCE
}

pub(super) fn same_size(a: Size, b: Size) -> bool {
    same(a.width, b.width) && same(a.height, b.height)
}

fn same_transform(a: Affine, b: Affine) -> bool {
    a.as_coeffs()
        .iter()
        .zip(b.as_coeffs())
        .all(|(a, b)| same(*a, b))
}
