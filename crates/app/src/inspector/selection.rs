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
/// snapshot was taken) and the document they live in. Cheap to take and to
/// clone: the layers are read from the document's own copy, never copied.
#[derive(Clone)]
pub struct Selection {
    document: Document,
    /// The selected layers that exist, in the order they were selected.
    ids: Arc<[NodeId]>,
    page: Option<NodeId>,
}

impl Selection {
    /// Your current selection in `editor`. Layers that no longer exist are
    /// left out.
    pub fn of(editor: &Editor) -> Self {
        let document = editor.document().clone();
        let you = editor.actor(editor.you());
        let ids = you
            .map(|actor| {
                actor
                    .selection
                    .iter()
                    .copied()
                    .filter(|id| document.node(*id).is_some())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            page: you.map(|actor| actor.page),
            document,
            ids,
        }
    }

    /// The selected layers, in the order they were selected.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = &Node> + Clone + '_ {
        self.ids.iter().map(|id| {
            self.document
                .node(*id)
                .expect("the snapshot keeps only layers of its document")
        })
    }

    /// The first selected layer, if any.
    pub fn first(&self) -> Option<&Node> {
        self.nodes().next()
    }

    /// The selected layer, when exactly one is selected.
    pub fn single(&self) -> Option<&Node> {
        match *self.ids {
            [id] => self.document.node(id),
            _ => None,
        }
    }

    /// How many layers are selected.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// The ids of the selected layers.
    pub fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.ids.iter().copied()
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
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
        !self.is_empty() && self.nodes().all(test)
    }

    /// Whether every selected layer is of one of `kinds`.
    pub fn all_kinds(&self, kinds: &[NodeKind]) -> bool {
        self.all(|node| kinds.contains(&node.kind))
    }

    /// The value `read` gives across the selection: `None` when no layer
    /// has the property (`read` returned `None` for all of them), `Mixed`
    /// when the layers that have it disagree.
    pub fn common<T: PartialEq>(&self, read: impl Fn(&Node) -> Option<T>) -> Option<Shared<T>> {
        Shared::of(self.nodes().filter_map(read))
    }
}
