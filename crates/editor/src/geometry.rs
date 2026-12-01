//! Coordinate conversions between page space and a layer's parent space,
//! shared by the commands that move layers around the tree.

use kurbo::{Affine, Point, Rect, Vec2};
use misketch_core::{Document, Edit, NodeId};

/// The union of the layers' boxes in page coordinates, or `None` for no
/// layers.
pub(crate) fn page_bounds(document: &Document, layers: &[NodeId]) -> Option<Rect> {
    layers
        .iter()
        .filter(|id| document.contains(**id))
        .map(|id| document.world_bounds(*id))
        .reduce(|union, rect| union.union(rect))
}

/// A page-space vector expressed in the coordinates of `id`'s parent.
pub(crate) fn page_to_parent_vector(document: &Document, id: NodeId, delta: Vec2) -> Vec2 {
    let parent = document
        .parent(id)
        .map_or(Affine::IDENTITY, |parent| document.world_transform(parent));
    let linear = parent.with_translation(Vec2::ZERO);
    (linear.inverse() * delta.to_point()).to_vec2()
}

/// A page point expressed in the local coordinates of `container`.
pub(crate) fn page_to_local(document: &Document, container: NodeId, point: Point) -> Point {
    document.world_transform(container).inverse() * point
}

/// Moves a layer by a page-space offset, whatever its parent's transform.
pub(crate) fn move_by(edit: &mut Edit, id: NodeId, delta: Vec2) {
    let local = page_to_parent_vector(edit, id, delta);
    if local == Vec2::ZERO {
        return;
    }
    edit.update(id, |node| {
        node.transform = Affine::translate(local) * node.transform;
    });
}

/// Moves a layer under `parent` at `index`, keeping where it appears on the
/// page.
pub(crate) fn move_keeping_place(edit: &mut Edit, id: NodeId, parent: NodeId, index: usize) {
    let world = edit.world_transform(id);
    edit.move_to(id, parent, index);
    if edit.parent(id) != Some(parent) {
        return;
    }
    let local = edit.world_transform(parent).inverse() * world;
    edit.update(id, |node| node.transform = local);
}

/// Resizes a container to the union of its children's boxes, moving the
/// container and counter-moving the children so nothing shifts on the page.
/// Used for groups, whose box always fits their children.
pub(crate) fn fit_to_children(edit: &mut Edit, id: NodeId) {
    let children = edit.children(id).to_vec();
    let Some(union) = children
        .iter()
        .filter_map(|child| edit.node(*child))
        .map(|child| child.transform.transform_rect_bbox(child.local_bounds()))
        .reduce(|union, rect| union.union(rect))
    else {
        return;
    };
    let offset = union.origin().to_vec2();
    if offset != Vec2::ZERO {
        for child in &children {
            edit.update(*child, |node| {
                node.transform = Affine::translate(-offset) * node.transform;
            });
        }
    }
    edit.update(id, |node| {
        node.transform *= Affine::translate(offset);
        node.size = union.size();
    });
}

/// The layers sorted in document order: parents before children, lower
/// siblings before higher ones.
pub(crate) fn in_document_order(document: &Document, layers: &[NodeId]) -> Vec<NodeId> {
    let mut keyed: Vec<(Vec<usize>, NodeId)> = layers
        .iter()
        .map(|id| (tree_path(document, *id), *id))
        .collect();
    keyed.sort();
    keyed.into_iter().map(|(_, id)| id).collect()
}

/// The index path from the root to a layer.
fn tree_path(document: &Document, id: NodeId) -> Vec<usize> {
    let mut path: Vec<usize> = std::iter::once(id)
        .chain(document.ancestors(id))
        .filter_map(|id| document.index_in_parent(id))
        .collect();
    path.reverse();
    path
}

/// Drops layers whose ancestor is also in the list, so an operation on a
/// subtree is not applied twice.
pub(crate) fn topmost(document: &Document, layers: &[NodeId]) -> Vec<NodeId> {
    let listed: std::collections::HashSet<NodeId> = layers.iter().copied().collect();
    layers
        .iter()
        .copied()
        .filter(|id| {
            !document
                .ancestors(*id)
                .any(|ancestor| listed.contains(&ancestor))
        })
        .collect()
}
