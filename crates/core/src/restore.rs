//! Turning a document back into an earlier state of itself, such as a saved
//! version, as one undoable edit.

use crate::document::{Edit, Op};
use crate::{Document, NodeId};

impl Edit<'_> {
    /// Makes the document equal to `snapshot`, an earlier state of the same
    /// document (such as a saved version): layers, pages, styles and
    /// variables are added, removed, moved and changed as needed, keeping
    /// their ids, so everything that refers to them by id still does.
    ///
    /// Does nothing if `snapshot` has a different document root, as a
    /// document from another file does.
    pub fn restore(&mut self, snapshot: &Document) {
        let root = self.root();
        if snapshot.root() != root {
            return;
        }
        self.restore_library(snapshot);
        let stale: Vec<NodeId> = self
            .descendants(root)
            .filter(|id| !snapshot.contains(*id))
            .collect();
        for id in stale {
            if self.contains(id) {
                self.record(Op::Remove { id });
            }
        }
        self.restore_properties(snapshot, root);
        self.restore_children(snapshot, root);
    }

    /// Puts the snapshot's children of `parent` in place, in order, then
    /// their children. Ancestors are placed before descendants, so no move
    /// can put a layer inside itself.
    fn restore_children(&mut self, snapshot: &Document, parent: NodeId) {
        // A parent shared with the snapshot has the same children in the
        // same order, so only their contents can differ.
        let same_order = self.same_version(snapshot, parent);
        for (index, &child) in snapshot.children(parent).iter().enumerate() {
            if same_order {
                self.restore_properties(snapshot, child);
            } else if self.contains(child) {
                if self.parent(child) != Some(parent) || self.index_in_parent(child) != Some(index)
                {
                    self.record(Op::Move {
                        id: child,
                        parent,
                        index,
                    });
                }
                self.restore_properties(snapshot, child);
            } else if let Some(node) = snapshot.node(child) {
                self.record(Op::Insert {
                    node: Box::new(node.clone()),
                    parent,
                    index,
                });
            }
            self.restore_children(snapshot, child);
        }
    }

    /// Whether node `id` is the very same version in both documents, as it
    /// is when neither changed it since one was cloned from the other.
    fn same_version(&self, snapshot: &Document, id: NodeId) -> bool {
        match (self.node_arc(id), snapshot.node_arc(id)) {
            (Some(now), Some(then)) => std::sync::Arc::ptr_eq(now, then),
            _ => false,
        }
    }

    /// Gives node `id` the properties it has in `snapshot`.
    fn restore_properties(&mut self, snapshot: &Document, id: NodeId) {
        if self.same_version(snapshot, id) {
            return;
        }
        let (Some(now), Some(then)) = (self.node(id), snapshot.node(id)) else {
            return;
        };
        let patch = now.diff(then);
        if !patch.is_empty() {
            self.record(Op::Patch {
                id,
                patch: std::sync::Arc::new(patch),
            });
        }
    }

    /// Gives the library the styles, collections and variables of
    /// `snapshot`'s, in its order.
    fn restore_library(&mut self, snapshot: &Document) {
        let (now, then) = (self.library().clone(), snapshot.library());
        for (id, style) in then.styles() {
            if now.style(id) != Some(style) {
                self.record(Op::Style {
                    id,
                    style: Some(Box::new(style.clone())),
                });
            }
        }
        for (id, collection) in then.collections() {
            if now.collection(id) != Some(collection) {
                self.record(Op::Collection {
                    id,
                    collection: Some(Box::new(collection.clone())),
                });
            }
            for (id, variable) in then.variables(id) {
                if now.variable(id) != Some(variable) {
                    self.record(Op::Variable {
                        id,
                        variable: Some(Box::new(variable.clone())),
                    });
                }
            }
        }
        for (collection, _) in now.collections() {
            for (id, _) in now.variables(collection) {
                if then.variable(id).is_none() {
                    self.record(Op::Variable { id, variable: None });
                }
            }
            if then.collection(collection).is_none() {
                self.record(Op::Collection {
                    id: collection,
                    collection: None,
                });
            }
        }
        for (id, _) in now.styles() {
            if then.style(id).is_none() {
                self.record(Op::Style { id, style: None });
            }
        }
        let style_order: Vec<_> = then.styles().into_iter().map(|(id, _)| id).collect();
        let collection_order: Vec<_> = then.collections().into_iter().map(|(id, _)| id).collect();
        self.record(Op::StyleOrder { order: style_order });
        self.record(Op::CollectionOrder {
            order: collection_order,
        });
    }
}
