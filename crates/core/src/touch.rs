//! What an edit's operations touched: the input to settling.

use serde::{Deserialize, Serialize};

use crate::{NodeId, Op};

/// Why an operation is being recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Origin {
    /// A direct request: an ordinary edit, or replayed history.
    #[default]
    User,
    /// A consequence of a request worked out inside the edit (children
    /// following constraints, a swapped instance being rebuilt). Recorded and
    /// undone like user operations, but never counted as instance overrides.
    Derived,
    /// A value copied from a main component into its instances. Its inverse
    /// is not recorded: replay copies again from whatever the main component
    /// holds then, which keeps undo exact and leaves overrides made by others
    /// in the meantime alone.
    Propagated,
    /// A value a node takes from a style or variable it already used, after
    /// the library, its modes or its place in the tree changed. Like
    /// [`Origin::Propagated`], its inverse is not recorded: replay resolves
    /// again from whatever the replayed change did to the library, which
    /// leaves alone nodes detached by others in the meantime.
    Resolved,
    /// Derived layout worked out by settling (auto layout, group bounds,
    /// text boxes, sizing rules). Replaying it restores derived values; it
    /// is never mirrored into instances, which settle their own layout.
    Settled,
}

/// One applied operation, described for settling.
#[derive(Debug)]
pub(crate) struct Touch {
    pub(crate) what: Touched,
    pub(crate) origin: Origin,
}

/// What an operation did to which node.
#[derive(Debug)]
pub(crate) enum Touched {
    /// A node was inserted, or moved from `old_parent`.
    Placed {
        id: NodeId,
        old_parent: Option<NodeId>,
    },
    /// A node (with everything below it) was removed from `parent`.
    Removed { parent: Option<NodeId> },
    /// Properties of a node changed; `fields` names them.
    Patched {
        id: NodeId,
        fields: Vec<&'static str>,
    },
}

impl Touch {
    /// Describes `op`, which has just been applied; `old_parent` is the
    /// parent its node had before.
    /// Operations on styles and variables touch no node: `None`.
    pub(crate) fn new(op: &Op, old_parent: Option<NodeId>, origin: Origin) -> Option<Self> {
        let what = match op {
            Op::Insert { node, .. } => Touched::Placed {
                id: node.id(),
                old_parent: None,
            },
            Op::Move { id, .. } => Touched::Placed {
                id: *id,
                old_parent,
            },
            Op::Remove { .. } => Touched::Removed { parent: old_parent },
            Op::Patch { id, patch } => Touched::Patched {
                id: *id,
                fields: patch.fields(),
            },
            Op::Style { .. }
            | Op::StyleOrder { .. }
            | Op::Collection { .. }
            | Op::CollectionOrder { .. }
            | Op::Variable { .. } => return None,
        };
        Some(Self { what, origin })
    }
}
