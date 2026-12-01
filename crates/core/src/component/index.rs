//! Which layers mirror which: the index that makes propagation touch only
//! the instances of what changed.

use imbl::{HashMap, OrdSet};

use crate::{Node, NodeId};

/// For every layer that some instance layer mirrors (through its `source`),
/// the layers that mirror it. Kept up to date by the document as operations
/// apply; cheap to clone along with the document.
#[derive(Clone, Debug, Default)]
pub(crate) struct Mirrors {
    by_source: HashMap<NodeId, OrdSet<NodeId>>,
}

impl Mirrors {
    /// Starts tracking `node` if it mirrors a layer.
    pub(crate) fn add(&mut self, node: &Node) {
        if let Some(source) = node.source {
            self.by_source.entry(source).or_default().insert(node.id());
        }
    }

    /// Stops tracking `node`.
    pub(crate) fn remove(&mut self, node: &Node) {
        let Some(source) = node.source else { return };
        if let Some(mirrors) = self.by_source.get_mut(&source) {
            mirrors.remove(&node.id());
            if mirrors.is_empty() {
                self.by_source.remove(&source);
            }
        }
    }

    /// The layers whose `source` is `id`, in id order. They may include
    /// layers that were removed since; callers look each one up.
    pub(crate) fn of(&self, id: NodeId) -> Vec<NodeId> {
        self.by_source
            .get(&id)
            .map(|mirrors| mirrors.iter().copied().collect())
            .unwrap_or_default()
    }
}
