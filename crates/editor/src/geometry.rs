//! Ordering of layer lists, shared by commands that act on several layers
//! at once. Geometry itself (moving, reparenting, bounds) lives in core.

use misketch_core::{Document, NodeId};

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
