use std::collections::{BTreeSet, HashSet};
use std::ops::Deref;
use std::sync::Arc;

use kurbo::{Affine, Rect};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::component::{self, Mirrors};
use crate::derived::DerivedGeometry;
use crate::layout;
use crate::library::resolve::{self, Pending};
use crate::library::{
    CollectionId, Library, Style, StyleId, Variable, VariableCollection, VariableId,
};
use crate::lineage::{IdHasher, Lineage};
use crate::touch::{Origin, Touch};
use crate::{Node, NodeId, NodeKind, NodePatch};

/// Why a set of nodes could not be assembled into a [`Document`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DocumentError {
    /// No node of kind [`NodeKind::Document`] was given.
    #[error("the file has no document root")]
    NoRoot,
    /// More than one node of kind [`NodeKind::Document`] was given.
    #[error("the file has more than one document root")]
    MultipleRoots,
    /// Two nodes share an id.
    #[error("two layers share the id {0}")]
    DuplicateId(NodeId),
}

/// The node map: persistent, so cloning a document shares every node, and
/// hashed cheaply, since ids are small sequential numbers and lookups are
/// the hottest path in layout and hit testing.
type Nodes = imbl::GenericHashMap<
    NodeId,
    Arc<Node>,
    std::hash::BuildHasherDefault<IdHasher>,
    imbl::shared_ptr::DefaultSharedPtr,
>;

/// A design file in memory: a tree of [`Node`]s under a single root, whose
/// children are the pages.
///
/// Reading is direct ([`Document::node`], [`Document::children`], …). Writing
/// goes through [`Document::edit`], which records a [`Change`] that
/// [`Document::revert`] can undo.
///
/// Cloning is cheap: clones share their nodes until one of them is edited, so
/// a clone is a consistent snapshot to hand to another thread.
#[derive(Clone, Debug)]
pub struct Document {
    nodes: Nodes,
    root: NodeId,
    next_id: u64,
    /// Outlines, bounds and hit-testing indexes derived from `nodes`. Shared
    /// by clones and validated against node identity, so edits never need
    /// to invalidate it.
    derived: DerivedGeometry,
    /// Identifies the current state of the nodes (its step) and logs which
    /// nodes each step touched, so `derived` caches can update
    /// incrementally.
    lineage: Lineage,
    /// Instance layers by the layer they mirror.
    mirrors: Mirrors,
    /// Styles and variables, with the index of the nodes using them.
    pub(crate) library: Library,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    /// An empty document with one page named `Page 1`.
    pub fn new() -> Self {
        let root = NodeId(0);
        let mut document = Self {
            nodes: Nodes::default(),
            root,
            next_id: 1,
            derived: DerivedGeometry::default(),
            lineage: Lineage::new(),
            mirrors: Mirrors::default(),
            library: Library::default(),
        };
        let mut root_node = Node::new(NodeKind::Document);
        root_node.id = root;
        document.nodes.insert(root, Arc::new(root_node));

        let mut edit = document.edit();
        let mut page = Node::new(NodeKind::Page);
        page.name = "Page 1".to_owned();
        edit.append(page, root);
        edit.finish();
        document
    }

    /// Assembles a document from loaded nodes, using each node's `children`
    /// list to rebuild the tree.
    ///
    /// Damaged input is repaired rather than rejected: child ids that do not
    /// exist are dropped, a node listed under two parents stays with the
    /// first, and nodes not reachable from the root are discarded.
    ///
    /// # Errors
    ///
    /// Fails if there is not exactly one node of kind
    /// [`NodeKind::Document`], or if two nodes share an id.
    pub fn from_nodes(nodes: impl IntoIterator<Item = Node>) -> Result<Self, DocumentError> {
        let mut loaded = std::collections::HashMap::new();
        let mut root = None;
        let mut next_id = 1;
        for mut node in nodes {
            let id = node.id;
            node.parent = None;
            next_id = next_id.max(id.0 + 1);
            if node.kind == NodeKind::Document && root.replace(id).is_some() {
                return Err(DocumentError::MultipleRoots);
            }
            if loaded.insert(id, node).is_some() {
                return Err(DocumentError::DuplicateId(id));
            }
        }
        let root = root.ok_or(DocumentError::NoRoot)?;

        let mut reachable = vec![root];
        let mut claimed = HashSet::from([root]);
        let mut next = 0;
        while let Some(&id) = reachable.get(next) {
            next += 1;
            let listed = loaded
                .get_mut(&id)
                .map(|node| std::mem::take(&mut node.children))
                .unwrap_or_default();
            let mut children = Vec::with_capacity(listed.len());
            for child in listed {
                if let Some(child_node) = loaded.get_mut(&child)
                    && claimed.insert(child)
                {
                    child_node.parent = Some(id);
                    children.push(child);
                }
            }
            reachable.extend(&children);
            if let Some(node) = loaded.get_mut(&id) {
                node.children = children;
            }
        }

        let nodes: Nodes = reachable
            .into_iter()
            .filter_map(|id| Some((id, Arc::new(loaded.remove(&id)?))))
            .collect();
        let mut mirrors = Mirrors::default();
        let mut library = Library::default();
        for node in nodes.values() {
            mirrors.add(node);
            library.reindex(None, Some(node));
        }
        Ok(Self {
            nodes,
            root,
            next_id,
            derived: DerivedGeometry::default(),
            lineage: Lineage::new(),
            mirrors,
            library,
        })
    }

    /// Replaces the styles and variables wholesale, as when a project is
    /// opened; not recorded in any change.
    /// The id the next new layer, style or variable gets.
    pub fn next_id(&self) -> u64 {
        self.next_id
    }

    /// Gives out no id below `next` from now on. For history kept between
    /// sessions, which names layers that no file holds any more: a new layer
    /// must not take the id of one an undo may bring back.
    pub fn reserve_ids(&mut self, next: u64) {
        self.next_id = self.next_id.max(next);
    }

    pub(crate) fn set_library(&mut self, mut library: Library) {
        for node in self.nodes.values() {
            library.reindex(None, Some(node));
        }
        self.next_id = self.next_id.max(library.max_id() + 1);
        self.library = library;
    }

    /// The id of the document root.
    pub fn root(&self) -> NodeId {
        self.root
    }

    /// The node with the given id, if it exists.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id).map(Arc::as_ref)
    }

    /// Whether a node with the given id exists.
    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    /// The number of nodes, including the root and pages.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Always false: a document has at least its root.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The pages, in order.
    pub fn pages(&self) -> &[NodeId] {
        self.children(self.root)
    }

    /// The children of a node, bottom of the stacking order first. Empty if
    /// the node does not exist.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.node(id).map(Node::children).unwrap_or_default()
    }

    /// The parent of a node; `None` for the root or a missing node.
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id)?.parent
    }

    /// The position of a node among its siblings.
    pub fn index_in_parent(&self, id: NodeId) -> Option<usize> {
        self.children(self.parent(id)?)
            .iter()
            .position(|sibling| *sibling == id)
    }

    /// The ancestors of a node, nearest first, ending with the root.
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.parent(id), |ancestor| self.parent(*ancestor))
    }

    /// Whether `ancestor` is above `id` in the tree. A node is not its own
    /// ancestor.
    pub fn is_ancestor(&self, ancestor: NodeId, id: NodeId) -> bool {
        self.ancestors(id).any(|candidate| candidate == ancestor)
    }

    /// Every node below `id`, parents before their children, siblings in
    /// stacking order.
    pub fn descendants(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut pending: Vec<NodeId> = self.children(id).iter().rev().copied().collect();
        std::iter::from_fn(move || {
            let next = pending.pop()?;
            pending.extend(self.children(next).iter().rev().copied());
            Some(next)
        })
    }

    /// The page a node is on. A page is on itself; the root is on no page.
    pub fn page_of(&self, id: NodeId) -> Option<NodeId> {
        std::iter::once(id)
            .chain(self.ancestors(id))
            .find(|candidate| self.parent(*candidate) == Some(self.root))
    }

    /// Maps a node's local coordinates to page coordinates. Identity for a
    /// missing node.
    pub fn world_transform(&self, id: NodeId) -> Affine {
        std::iter::once(id)
            .chain(self.ancestors(id))
            .filter_map(|id| self.node(id))
            .fold(Affine::IDENTITY, |transform, node| {
                node.transform * transform
            })
    }

    /// The axis-aligned bounding box of a node's box in page coordinates,
    /// ignoring strokes, effects and children that overflow.
    pub fn world_bounds(&self, id: NodeId) -> Rect {
        let local = self.node(id).map(Node::local_bounds).unwrap_or_default();
        self.world_transform(id).transform_rect_bbox(local)
    }

    /// Starts a group of changes. Call [`Edit::finish`] to get the [`Change`]
    /// that records them.
    pub fn edit(&mut self) -> Edit<'_> {
        Edit {
            document: self,
            ops: Vec::new(),
            inverse: Vec::new(),
            inverse_origins: Vec::new(),
            touches: Vec::new(),
            pending: Pending::default(),
            origin: Origin::User,
            replaying: false,
        }
    }

    /// Applies recorded operations and returns what actually changed.
    ///
    /// Operations that no longer make sense (the node is gone, the parent is
    /// gone, a move would create a cycle) are skipped, so replaying history
    /// after someone else's edits never fails.
    pub fn apply(&mut self, ops: &[Op]) -> Change {
        self.replay(ops, &[])
    }

    /// Undoes a change and returns the change that did so; reverting *that*
    /// redoes the original. Parts that no longer apply are skipped.
    pub fn revert(&mut self, change: &Change) -> Change {
        self.replay(&change.inverse, &change.inverse_origins)
    }

    /// Applies `ops`, each recorded with the origin at the same index in
    /// `origins` ([`Origin::User`] where missing).
    fn replay(&mut self, ops: &[Op], origins: &[Origin]) -> Change {
        let mut edit = self.edit();
        edit.replaying = true;
        for (index, op) in ops.iter().enumerate() {
            edit.origin = origins.get(index).copied().unwrap_or_default();
            edit.record(op.clone());
        }
        edit.origin = Origin::User;
        edit.finish()
    }

    /// The layers that mirror `id`, in id order.
    pub(crate) fn mirrors_of(&self, id: NodeId) -> Vec<NodeId> {
        self.mirrors.of(id)
    }

    /// The shared allocation holding a node. Its address identifies this
    /// version of the node: edits replace the allocation.
    pub(crate) fn node_arc(&self, id: NodeId) -> Option<&Arc<Node>> {
        self.nodes.get(&id)
    }

    /// The cache of geometry derived from this document's nodes.
    pub(crate) fn derived(&self) -> &DerivedGeometry {
        &self.derived
    }

    /// The current step: equal steps mean identical nodes. See `step`.
    pub(crate) fn step(&self) -> u64 {
        self.lineage.current()
    }

    /// The nodes whose state may differ between steps `from` and `to`, or
    /// `None` when that is not known.
    pub(crate) fn changed_between(&self, from: u64, to: u64) -> Option<Vec<NodeId>> {
        self.lineage.changed_between(from, to)
    }

    /// A number identifying the document's current state, for caches that
    /// want to skip work when nothing changed.
    ///
    /// Every applied operation (on nodes, styles or variables, including
    /// undo and redo) gives the document a new revision, never used before
    /// by any document in this process. So two documents with the same
    /// revision are identical, which holds across clones: a clone keeps the
    /// revision until either side is edited, and the two then diverge.
    /// Comparing revisions is O(1).
    pub fn revision(&self) -> u64 {
        self.lineage.current()
    }

    fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(&id).map(Arc::make_mut)
    }

    /// Applies one operation leniently. Returns the operation as it took
    /// effect and pushes the operations that undo it, or returns `None` and
    /// leaves the document unchanged if the operation does not apply.
    fn apply_op(&mut self, op: &Op, inverse: &mut Vec<Op>) -> Option<Op> {
        match op {
            Op::Insert {
                node,
                parent,
                index,
            } => {
                let id = node.id;
                if self.contains(id) || !self.contains(*parent) {
                    return None;
                }
                let siblings = &mut self.node_mut(*parent)?.children;
                let index = (*index).min(siblings.len());
                siblings.insert(index, id);

                let mut node = node.clone();
                node.parent = Some(*parent);
                node.children.clear();
                self.next_id = self.next_id.max(id.0 + 1);
                self.mirrors.add(&node);
                self.library.reindex(None, Some(&node));
                self.nodes.insert(id, Arc::new((*node).clone()));
                inverse.push(Op::Remove { id });
                Some(Op::Insert {
                    node,
                    parent: *parent,
                    index,
                })
            }
            Op::Remove { id } => {
                if *id == self.root || !self.contains(*id) {
                    return None;
                }
                let mut subtree = vec![*id];
                subtree.extend(self.descendants(*id));
                // Children go before their parents and later siblings before
                // earlier ones, so each recorded index is valid on replay.
                for id in subtree.into_iter().rev() {
                    let Some(node) = self.nodes.remove(&id) else {
                        continue;
                    };
                    let mut node = Arc::unwrap_or_clone(node);
                    node.children.clear();
                    self.mirrors.remove(&node);
                    self.library.reindex(Some(&node), None);
                    let Some(parent) = node.parent else { continue };
                    let Some(siblings) = self.node_mut(parent).map(|parent| &mut parent.children)
                    else {
                        continue;
                    };
                    let index = siblings
                        .iter()
                        .position(|sibling| *sibling == id)
                        .unwrap_or(siblings.len());
                    siblings.retain(|sibling| *sibling != id);
                    inverse.push(Op::Insert {
                        node: Box::new(node),
                        parent,
                        index,
                    });
                }
                Some(op.clone())
            }
            Op::Move { id, parent, index } => {
                let (id, parent) = (*id, *parent);
                if id == self.root
                    || id == parent
                    || !self.contains(parent)
                    || self.is_ancestor(id, parent)
                {
                    return None;
                }
                let old_parent = self.parent(id)?;
                let old_index = self.index_in_parent(id)?;
                self.node_mut(old_parent)?.children.remove(old_index);
                let siblings = &mut self.node_mut(parent)?.children;
                let index = (*index).min(siblings.len());
                siblings.insert(index, id);
                self.node_mut(id)?.parent = Some(parent);
                if old_parent == parent && old_index == index {
                    return None;
                }
                inverse.push(Op::Move {
                    id,
                    parent: old_parent,
                    index: old_index,
                });
                Some(Op::Move { id, parent, index })
            }
            Op::Patch { id, patch } => {
                let before = Arc::clone(self.nodes.get(id)?);
                let (narrowed, backward) = before.changes(patch);
                if backward.is_empty() {
                    return None;
                }
                // Usually every assigned value is new: keep the shared patch.
                let forward = narrowed.map_or_else(|| patch.clone(), Arc::new);
                let after = {
                    let slot = self.nodes.get_mut(id)?;
                    // `before` still shares the node, so this clones it
                    // straight into the new version's allocation.
                    Arc::make_mut(slot).apply(&forward);
                    Arc::clone(slot)
                };
                if forward.source.is_some() {
                    self.mirrors.remove(&before);
                    self.mirrors.add(&after);
                }
                if Library::indexes_any_of(&forward) {
                    self.library.reindex(Some(&before), Some(&after));
                }
                inverse.push(Op::Patch {
                    id: *id,
                    patch: Arc::new(backward),
                });
                Some(Op::Patch {
                    id: *id,
                    patch: forward,
                })
            }
            Op::Style { .. }
            | Op::StyleOrder { .. }
            | Op::Collection { .. }
            | Op::CollectionOrder { .. }
            | Op::Variable { .. } => {
                let applied = self.library.apply(op, inverse)?;
                self.next_id = self.next_id.max(self.library.max_id() + 1);
                Some(applied)
            }
        }
    }
}

/// One primitive, reversible operation on the document tree. Every edit, however
/// large, is recorded as a list of these.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Adds a node (without children) under `parent` at `index`.
    Insert {
        /// The node to add, carrying its id.
        node: Box<Node>,
        /// The node that becomes its parent.
        parent: NodeId,
        /// Position among the parent's children; clamped to the end.
        index: usize,
    },
    /// Removes a node and everything below it.
    Remove {
        /// The node to remove.
        id: NodeId,
    },
    /// Moves a node, with everything below it, to a new parent or position.
    Move {
        /// The node to move.
        id: NodeId,
        /// The new parent; may be the current one.
        parent: NodeId,
        /// Position among the new parent's children once the node has left
        /// its old position; clamped to the end.
        index: usize,
    },
    /// Assigns property values to a node.
    Patch {
        /// The node to change.
        id: NodeId,
        /// The values to assign. Shared, so that copying a change (for
        /// history and for listeners) does not copy every patch.
        patch: Arc<NodePatch>,
    },
    /// Creates, replaces or (with `None`) deletes a style.
    Style {
        /// The style.
        id: StyleId,
        /// Its new value.
        style: Option<Box<Style>>,
    },
    /// Sets the order styles are listed in.
    StyleOrder {
        /// Style ids, first listed first.
        order: Vec<StyleId>,
    },
    /// Creates, replaces or (with `None`) deletes a variable collection.
    Collection {
        /// The collection.
        id: CollectionId,
        /// Its new value.
        collection: Option<Box<VariableCollection>>,
    },
    /// Sets the order variable collections are listed in.
    CollectionOrder {
        /// Collection ids, first listed first.
        order: Vec<CollectionId>,
    },
    /// Creates, replaces or (with `None`) deletes a variable.
    Variable {
        /// The variable.
        id: VariableId,
        /// Its new value.
        variable: Option<Box<Variable>>,
    },
}

impl Op {
    /// The node this operation acts on; `None` for operations on styles and
    /// variables.
    pub fn node_id(&self) -> Option<NodeId> {
        match self {
            Op::Insert { node, .. } => Some(node.id),
            Op::Remove { id } | Op::Move { id, .. } | Op::Patch { id, .. } => Some(*id),
            Op::Style { .. }
            | Op::StyleOrder { .. }
            | Op::Collection { .. }
            | Op::CollectionOrder { .. }
            | Op::Variable { .. } => None,
        }
    }
}

/// A record of what an [`Edit`] did, with what is needed to undo it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Change {
    ops: Vec<Op>,
    inverse: Vec<Op>,
    /// Why each inverse operation's original was recorded, so replaying the
    /// inverse can tell edits from what settling derived from them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    inverse_origins: Vec<Origin>,
}

impl Change {
    /// Whether nothing changed.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// The operations that took effect, in order.
    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    /// The layer `id` as it was before the change removed it.
    pub fn removed(&self, id: NodeId) -> Option<&Node> {
        self.inverse.iter().find_map(|op| match op {
            Op::Insert { node, .. } if node.id == id => Some(&**node),
            _ => None,
        })
    }

    /// The ids of every node the change created, removed, moved or patched.
    /// Nodes below a removed node are not listed.
    pub fn touched(&self) -> BTreeSet<NodeId> {
        self.ops.iter().filter_map(Op::node_id).collect()
    }

    /// Whether the change created, changed, reordered or deleted styles or
    /// variables (nodes that use them are listed by [`Change::touched`]).
    pub fn touches_library(&self) -> bool {
        self.ops.iter().any(|op| op.node_id().is_none())
    }

    /// Shrinks the change without changing what it does or how it reverts:
    /// each run of consecutive property patches (with the same origin)
    /// becomes one patch per node, later values winning. A drag recorded as
    /// hundreds of patches per layer keeps one per layer.
    ///
    /// Applying or reverting the compacted change leads to the same
    /// document; only the order in which patches to different nodes of one
    /// run are replayed changes, which settling makes irrelevant.
    pub fn compact(&mut self) {
        self.inverse_origins
            .resize(self.inverse.len(), Origin::User);
        let ops = std::mem::take(&mut self.ops);
        let origins = vec![Origin::User; ops.len()];
        self.ops = merge_patch_runs(ops, origins).0;
        let inverse = std::mem::take(&mut self.inverse);
        let origins = std::mem::take(&mut self.inverse_origins);
        (self.inverse, self.inverse_origins) = merge_patch_runs(inverse, origins);
    }

    /// Appends a change that happened right after this one, so both revert
    /// as a single step.
    pub fn extend(&mut self, mut later: Change) {
        self.inverse_origins
            .resize(self.inverse.len(), Origin::User);
        later
            .inverse_origins
            .resize(later.inverse.len(), Origin::User);
        self.ops.extend(later.ops);
        self.inverse.splice(0..0, later.inverse);
        self.inverse_origins.splice(0..0, later.inverse_origins);
    }
}

/// Merges each run of consecutive [`Op::Patch`]es sharing an origin into
/// one patch per node, in order of first appearance. `origins` has one entry
/// per operation; the result keeps that pairing.
fn merge_patch_runs(ops: Vec<Op>, origins: Vec<Origin>) -> (Vec<Op>, Vec<Origin>) {
    let mut merged: Vec<Op> = Vec::with_capacity(ops.len());
    let mut merged_origins: Vec<Origin> = Vec::with_capacity(ops.len());
    // Where each node's patch sits in `merged`, for the run in progress.
    let mut run: std::collections::HashMap<NodeId, usize, std::hash::BuildHasherDefault<IdHasher>> =
        Default::default();
    let mut run_origin = None;
    for (op, origin) in ops.into_iter().zip(origins) {
        let Op::Patch { id, patch } = op else {
            run.clear();
            run_origin = None;
            merged.push(op);
            merged_origins.push(origin);
            continue;
        };
        if run_origin != Some(origin) {
            run.clear();
            run_origin = Some(origin);
        }
        match run.get(&id) {
            Some(&index) => {
                if let Op::Patch { patch: earlier, .. } = &mut merged[index] {
                    // A drag patches the same property again and again: the
                    // later patch then replaces the earlier one whole.
                    if patch.assigns_all_of(earlier) {
                        *earlier = patch;
                    } else {
                        Arc::make_mut(earlier).merge(Arc::unwrap_or_clone(patch));
                    }
                }
            }
            None => {
                run.insert(id, merged.len());
                merged.push(Op::Patch { id, patch });
                merged_origins.push(origin);
            }
        }
    }
    (merged, merged_origins)
}

/// A group of changes in progress, started by [`Document::edit`].
///
/// Reads go straight through to the document (an `Edit` dereferences to
/// [`Document`]) and see the changes made so far. Every method is a no-op when
/// its target does not exist, so callers need no existence checks.
pub struct Edit<'a> {
    document: &'a mut Document,
    ops: Vec<Op>,
    inverse: Vec<Op>,
    inverse_origins: Vec<Origin>,
    /// What the recorded operations touched, for settling derived layout.
    touches: Vec<Touch>,
    /// What the recorded operations changed, for detaching and re-resolving
    /// styles and variables.
    pending: Pending,
    /// Why operations are being recorded right now.
    origin: Origin,
    /// The edit replays recorded history ([`Document::apply`]).
    replaying: bool,
}

impl Deref for Edit<'_> {
    type Target = Document;

    fn deref(&self) -> &Document {
        self.document
    }
}

impl Edit<'_> {
    /// Adds `node` under `parent` at `index` (clamped to the end) and returns
    /// its new id. The node's own id and children are ignored. Returns `None`
    /// if `parent` does not exist.
    ///
    /// The layers of an instance are fixed by its main component, so
    /// inserting inside an instance does nothing and returns `None`.
    pub fn insert(&mut self, node: Node, parent: NodeId, index: usize) -> Option<NodeId> {
        if self.instance_of(parent).is_some() {
            return None;
        }
        self.insert_unchecked(node, parent, index)
    }

    /// [`Edit::insert`] without the instance check, for keeping instances in
    /// step with their main components.
    pub(crate) fn insert_unchecked(
        &mut self,
        mut node: Node,
        parent: NodeId,
        index: usize,
    ) -> Option<NodeId> {
        let id = NodeId(self.document.next_id);
        node.id = id;
        self.record(Op::Insert {
            node: Box::new(node),
            parent,
            index,
        })
        .then_some(id)
    }

    /// Adds `node` as the last child of `parent`: on top of its siblings.
    /// See [`Edit::insert`].
    pub fn append(&mut self, node: Node, parent: NodeId) -> Option<NodeId> {
        self.insert(node, parent, usize::MAX)
    }

    /// Copies the node `id` of `source`, with everything below it, under
    /// `parent` at `index`, giving every copy a new id. Returns the id of the
    /// copy of `id`. `source` may be a clone of this document.
    pub fn copy_from(
        &mut self,
        source: &Document,
        id: NodeId,
        parent: NodeId,
        index: usize,
    ) -> Option<NodeId> {
        if self.instance_of(parent).is_some() {
            return None;
        }
        let copy = self.copy_verbatim(source, id, parent, index)?;
        component::unlink_copy(self, source, id, copy);
        Some(copy)
    }

    fn copy_verbatim(
        &mut self,
        source: &Document,
        id: NodeId,
        parent: NodeId,
        index: usize,
    ) -> Option<NodeId> {
        let copy = self.insert_unchecked(source.node(id)?.clone(), parent, index)?;
        for child in source.children(id) {
            self.copy_verbatim(source, *child, copy, usize::MAX);
        }
        Some(copy)
    }

    /// Changes a node's properties in place.
    pub fn update(&mut self, id: NodeId, change: impl FnOnce(&mut Node)) {
        let Some(before) = self.document.node(id) else {
            return;
        };
        let mut after = before.clone();
        change(&mut after);
        let patch = before.diff(&after);
        self.patch(id, patch);
    }

    /// Assigns the property values in `patch` to a node.
    pub fn patch(&mut self, id: NodeId, patch: NodePatch) {
        self.record(Op::Patch {
            id,
            patch: Arc::new(patch),
        });
    }

    /// Removes a node and everything below it. The root cannot be removed,
    /// and neither can a layer inside an instance (hide it instead); a whole
    /// instance can.
    pub fn remove(&mut self, id: NodeId) {
        if self
            .parent(id)
            .and_then(|parent| self.instance_of(parent))
            .is_none()
        {
            self.remove_unchecked(id);
        }
    }

    /// [`Edit::remove`] without the instance check.
    pub(crate) fn remove_unchecked(&mut self, id: NodeId) {
        self.record(Op::Remove { id });
    }

    /// Moves a node, with everything below it, under `parent` at `index`
    /// (its position once the node has left its old place; clamped to the
    /// end). Does nothing if that would put a node inside itself, or move a
    /// layer into, out of or within an instance.
    pub fn move_to(&mut self, id: NodeId, parent: NodeId, index: usize) {
        let locked = |edit: &Self, id: Option<NodeId>| id.and_then(|id| edit.instance_of(id));
        if locked(self, self.parent(id)).is_none() && locked(self, Some(parent)).is_none() {
            self.move_unchecked(id, parent, index);
        }
    }

    /// [`Edit::move_to`] without the instance check.
    pub(crate) fn move_unchecked(&mut self, id: NodeId, parent: NodeId, index: usize) {
        self.record(Op::Move { id, parent, index });
    }

    /// Records the operations made inside `steps` with `origin`, then
    /// restores the previous origin.
    pub(crate) fn with_origin<T>(
        &mut self,
        origin: Origin,
        steps: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let previous = std::mem::replace(&mut self.origin, origin);
        let result = steps(self);
        self.origin = previous;
        result
    }

    /// Whether this edit replays recorded history.
    pub(crate) fn is_replaying(&self) -> bool {
        self.replaying
    }

    /// Takes what the operations recorded so far touched.
    pub(crate) fn take_touches(&mut self) -> Vec<Touch> {
        std::mem::take(&mut self.touches)
    }

    /// Ends the edit and returns the record of what changed.
    ///
    /// Derived layout (auto layout, group bounds, text auto-resize, layout
    /// sizing rules) is settled first, and the operations that settling
    /// performs are part of the returned change, so reverting it restores the
    /// derived values exactly.
    pub fn finish(mut self) -> Change {
        // Replay ([`Document::apply`], [`Document::revert`]) ends here too.
        // Every state a change leads to was settled when it was recorded, and
        // settling is deterministic and writes nothing that is already within
        // tolerance, so replaying a change (or its inverse) onto the state it
        // was recorded against settles to no further operations: undo → redo
        // → undo round trips record exactly the original operations. Only when
        // replay meets a document that others have changed since does settling
        // add operations, and those are recorded in the replayed change, so
        // reverting *that* stays exact as well.
        //
        // The steps run in this order because each feeds the next:
        // 1. Detaching: a direct edit of a styled or bound property drops the
        //    style or binding as part of the user's own edit, before
        //    component sync, so that the drop is mirrored from a main
        //    component into its instances, and on an instance layer is
        //    recorded as an override like the edit itself.
        // 2. Component sync: structure and properties of main components,
        //    including style references, bindings and modes, reach their
        //    instances. Sync never copies a property an instance layer
        //    derives from its own style or variable.
        // 3. Library resolution: every node whose styles, variables, modes or
        //    place in the tree changed, main component layers and instance
        //    layers alike, takes its values from the library in its own
        //    context (an instance under a `Dark` frame resolves in `Dark`).
        //    Running after sync means instances resolve the references they
        //    just received; resolution writes no override and is never
        //    mirrored, so nothing is applied twice.
        // 4. Layout settling: resolved sizes, gaps, paddings and text change
        //    boxes, so layout runs last over everything the steps touched.
        if !self.replaying {
            resolve::detach_changed(&mut self);
        }
        let mut touches = std::mem::take(&mut self.touches);
        component::sync(&mut self, &touches);
        resolve::resolve(&mut self);
        touches.extend(self.take_touches());
        layout::settle(&mut self, touches);
        self.inverse.reverse();
        self.inverse_origins.reverse();
        Change {
            ops: self.ops,
            inverse: self.inverse,
            inverse_origins: self.inverse_origins,
        }
    }

    /// A fresh id for a node, style, collection, mode or variable.
    pub(crate) fn fresh_id(&mut self) -> u64 {
        let id = self.document.next_id;
        self.document.next_id += 1;
        id
    }

    /// What the operations recorded so far changed in ways that matter to
    /// styles and variables.
    pub(crate) fn pending(&self) -> &Pending {
        &self.pending
    }

    /// Takes [`Edit::pending`].
    pub(crate) fn take_pending(&mut self) -> Pending {
        std::mem::take(&mut self.pending)
    }

    pub(crate) fn record(&mut self, op: Op) -> bool {
        let old_parent = op.node_id().and_then(|id| self.document.parent(id));
        let mut discarded = Vec::new();
        // Copies from main components and values resolved from a changed
        // library are recomputed on replay from what caused them, so their
        // inverse is not kept.
        let inverse = match (&op, self.origin) {
            (Op::Patch { .. }, Origin::Propagated | Origin::Resolved) => &mut discarded,
            _ => &mut self.inverse,
        };
        let applied = self.document.apply_op(&op, inverse);
        self.inverse_origins.resize(self.inverse.len(), self.origin);
        match applied {
            Some(applied) => {
                // Library operations touch no node but still move to a new
                // step, so that `revision` changes on every operation.
                let new_parent = match &applied {
                    Op::Insert { parent, .. } | Op::Move { parent, .. } => Some(*parent),
                    _ => None,
                };
                let touched = [applied.node_id(), old_parent, new_parent];
                self.document.lineage.touch(touched.into_iter().flatten());
                self.touches
                    .extend(Touch::new(&applied, old_parent, self.origin));
                self.pending
                    .note(&applied, self.inverse.last(), self.origin);
                self.ops.push(applied);
                true
            }
            None => false,
        }
    }
}
