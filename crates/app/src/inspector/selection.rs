//! What the inspector looks at: a snapshot of your selection, and how a
//! property reads across it (one shared value, or "Mixed").

use std::sync::Arc;

use misketch_core::{Document, Node, NodeId, NodeKind};
use misketch_editor::Editor;

/// A property's value across the selection.
#[derive(Clone, Debug, PartialEq)]
pub enum Shared<T> {
    /// Every layer that has the property agrees on this value.
    Same(T),
    /// The layers disagree.
    Mixed,
}

impl<T> Shared<T> {
    /// The value, if every layer agrees.
    pub fn same(&self) -> Option<&T> {
        match self {
            Shared::Same(value) => Some(value),
            Shared::Mixed => None,
        }
    }

    /// What `values` agree on: `None` when there are none.
    pub fn of(values: impl IntoIterator<Item = T>) -> Option<Self>
    where
        T: PartialEq,
    {
        let mut shared = None;
        for value in values {
            shared = Some(match shared {
                None => Shared::Same(value),
                Some(Shared::Same(first)) if first == value => Shared::Same(first),
                Some(_) => Shared::Mixed,
            });
        }
        shared
    }
}

/// Your selection at one moment: the selected layers (as they were when the
/// snapshot was taken) and the document they live in. Cheap to clone.
#[derive(Clone)]
pub struct Selection {
    document: Document,
    nodes: Arc<[Node]>,
    page: Option<NodeId>,
}

impl Selection {
    /// Your current selection in `editor`. Layers that no longer exist are
    /// left out.
    pub fn of(editor: &Editor) -> Self {
        let document = editor.document().clone();
        let you = editor.actor(editor.you());
        let nodes = you
            .map(|actor| {
                actor
                    .selection
                    .iter()
                    .filter_map(|id| document.node(*id).cloned())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            page: you.map(|actor| actor.page),
            document,
            nodes,
        }
    }

    /// The selected layers, in the order they were selected.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// The ids of the selected layers.
    pub fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().map(Node::id)
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The document the snapshot was taken from.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// The page you are looking at, as it was when the snapshot was taken.
    pub fn page(&self) -> Option<&Node> {
        self.document.node(self.page?)
    }

    /// The parent of `node`, if it has one.
    pub fn parent_of(&self, node: &Node) -> Option<&Node> {
        self.document.node(node.parent()?)
    }

    /// Whether every selected layer satisfies `test` (false when empty).
    pub fn all(&self, test: impl Fn(&Node) -> bool) -> bool {
        !self.nodes.is_empty() && self.nodes.iter().all(test)
    }

    /// Whether every selected layer is of one of `kinds`.
    pub fn all_kinds(&self, kinds: &[NodeKind]) -> bool {
        self.all(|node| kinds.contains(&node.kind))
    }

    /// The value `read` gives across the selection: `None` when no layer
    /// has the property (`read` returned `None` for all of them), `Mixed`
    /// when the layers that have it disagree.
    pub fn common<T: PartialEq>(&self, read: impl Fn(&Node) -> Option<T>) -> Option<Shared<T>> {
        Shared::of(self.nodes.iter().filter_map(read))
    }
}
