//! Styles and variables: the document's library of reusable values.
//!
//! Nodes always store resolved values, so rendering and layout never look at
//! the library. A node *references* styles per slot (`fill_style`,
//! `stroke_style`, `text_style`, `effect_style`, `grid_style`) and *binds*
//! properties to variables (`bindings`, with modes chosen per collection in
//! `variable_modes` and inherited down the tree). Whenever a style, a
//! variable, a reference, a binding, a mode or a node's place in the tree
//! changes, the affected nodes are re-resolved inside the same
//! [`crate::Edit`], before layout settles, so a [`crate::Change`] always
//! contains every consequence.
//!
//! Changing a styled or bound property directly detaches it, as in Figma:
//! the node keeps the new value and drops the reference (or binding).
//!
//! The library is edited through [`crate::Edit`] (`create_style`,
//! `create_variable`, `set_style`, `bind`, …) and read through
//! [`crate::Document::library`].

mod binding;
mod edit;
mod file;
pub(crate) mod resolve;
mod style;
mod variable;

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::hash::Hash;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use binding::{BoundProperty, UnknownProperty};
pub(crate) use file::{StylesFile, VariablesFile};
pub use style::{Style, StyleKind, StyleSlot, StyleValue};
pub use variable::{Mode, Variable, VariableCollection, VariableKind, VariableValue};

use crate::{Document, Node, NodeId, Op};

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
        )]
        #[serde(transparent)]
        pub struct $name(pub u64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

id_type!(
    /// Identifies a style within one document. Ids are never reused.
    StyleId
);
id_type!(
    /// Identifies a variable collection within one document.
    CollectionId
);
id_type!(
    /// Identifies a mode of a variable collection within one document.
    ModeId
);
id_type!(
    /// Identifies a variable within one document.
    VariableId
);

/// The styles and variables of a document, with an index of which nodes use
/// each of them.
///
/// Cheap to clone with its document. Changed only through [`crate::Edit`].
#[derive(Clone, Debug, Default)]
pub struct Library {
    styles: imbl::HashMap<StyleId, Arc<Style>>,
    style_order: Arc<Vec<StyleId>>,
    collections: imbl::HashMap<CollectionId, Arc<VariableCollection>>,
    collection_order: Arc<Vec<CollectionId>>,
    variables: imbl::HashMap<VariableId, Arc<Variable>>,
    /// Which nodes reference each style, in any slot.
    style_users: imbl::HashMap<StyleId, imbl::HashSet<NodeId>>,
    /// Which nodes bind each variable directly.
    variable_users: imbl::HashMap<VariableId, imbl::HashSet<NodeId>>,
}

impl Library {
    /// Whether the library has no styles and no variable collections.
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty() && self.collections.is_empty() && self.variables.is_empty()
    }

    /// Every style, in the order they are listed.
    pub fn styles(&self) -> Vec<(StyleId, &Style)> {
        ordered(&self.style_order, &self.styles)
    }

    /// The style with this id.
    pub fn style(&self, id: StyleId) -> Option<&Style> {
        self.styles.get(&id).map(Arc::as_ref)
    }

    /// The nodes that reference the style in any slot, by id.
    pub fn style_users(&self, id: StyleId) -> Vec<NodeId> {
        sorted(self.style_users.get(&id))
    }

    /// Every variable collection, in the order they are listed.
    pub fn collections(&self) -> Vec<(CollectionId, &VariableCollection)> {
        ordered(&self.collection_order, &self.collections)
    }

    /// The collection with this id.
    pub fn collection(&self, id: CollectionId) -> Option<&VariableCollection> {
        self.collections.get(&id).map(Arc::as_ref)
    }

    /// The variables of a collection, in the order they are listed.
    pub fn variables(&self, collection: CollectionId) -> Vec<(VariableId, &Variable)> {
        let order = self
            .collection(collection)
            .map(|collection| collection.variable_order.as_slice())
            .unwrap_or_default();
        let mut listed: Vec<(VariableId, &Variable)> = ordered(order, &self.variables);
        listed.retain(|(_, variable)| variable.collection == collection);
        listed
    }

    /// The variable with this id.
    pub fn variable(&self, id: VariableId) -> Option<&Variable> {
        self.variables.get(&id).map(Arc::as_ref)
    }

    /// The nodes that bind the variable directly (not through an alias), by
    /// id.
    pub fn variable_users(&self, id: VariableId) -> Vec<NodeId> {
        sorted(self.variable_users.get(&id))
    }

    /// The variables whose values alias any of `targets`, directly or
    /// through other aliases, including `targets` themselves.
    pub(crate) fn with_aliasers(&self, targets: &BTreeSet<VariableId>) -> BTreeSet<VariableId> {
        let mut found = targets.clone();
        loop {
            let before = found.len();
            for (id, variable) in self.variables.iter() {
                let aliases_found = variable.values.values().any(
                    |value| matches!(value, VariableValue::Alias(target) if found.contains(target)),
                );
                if aliases_found {
                    found.insert(*id);
                }
            }
            if found.len() == before {
                return found;
            }
        }
    }

    /// Whether `from` reaches `to` by following aliases.
    pub(crate) fn aliases_reach(&self, from: VariableId, to: VariableId) -> bool {
        let mut pending = vec![from];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if id == to {
                return true;
            }
            if !seen.insert(id) {
                continue;
            }
            if let Some(variable) = self.variable(id) {
                pending.extend(variable.values.values().filter_map(|value| match value {
                    VariableValue::Alias(target) => Some(*target),
                    _ => None,
                }));
            }
        }
        false
    }

    /// The largest id the library uses, for allocating fresh ones.
    pub(crate) fn max_id(&self) -> u64 {
        let styles = self.styles.keys().map(|id| id.0);
        let collections = self.collections.iter().flat_map(|(id, collection)| {
            std::iter::once(id.0).chain(collection.modes.iter().map(|mode| mode.id.0))
        });
        let variables = self.variables.keys().map(|id| id.0);
        styles
            .chain(collections)
            .chain(variables)
            .max()
            .unwrap_or(0)
    }

    /// Applies a library operation leniently, like node operations: returns
    /// the operation as it took effect and pushes its inverse, or returns
    /// `None` if it changes nothing or no longer applies.
    pub(crate) fn apply(&mut self, op: &Op, inverse: &mut Vec<Op>) -> Option<Op> {
        match op {
            Op::Style { id, style } => {
                let previous = self.styles.get(id).map(|style| Box::new((**style).clone()));
                if previous == *style {
                    return None;
                }
                match style {
                    Some(style) => self.styles.insert(*id, Arc::new((**style).clone())),
                    None => self.styles.remove(id),
                };
                inverse.push(Op::Style {
                    id: *id,
                    style: previous,
                });
            }
            Op::StyleOrder { order } => {
                if **self.style_order == *order {
                    return None;
                }
                let previous = std::mem::replace(&mut self.style_order, Arc::new(order.clone()));
                inverse.push(Op::StyleOrder {
                    order: (*previous).clone(),
                });
            }
            Op::Collection { id, collection } => {
                let previous = self
                    .collections
                    .get(id)
                    .map(|collection| Box::new((**collection).clone()));
                if previous == *collection
                    || collection.as_ref().is_some_and(|c| c.modes.is_empty())
                {
                    return None;
                }
                match collection {
                    Some(collection) => self
                        .collections
                        .insert(*id, Arc::new((**collection).clone())),
                    None => self.collections.remove(id),
                };
                inverse.push(Op::Collection {
                    id: *id,
                    collection: previous,
                });
            }
            Op::CollectionOrder { order } => {
                if **self.collection_order == *order {
                    return None;
                }
                let previous =
                    std::mem::replace(&mut self.collection_order, Arc::new(order.clone()));
                inverse.push(Op::CollectionOrder {
                    order: (*previous).clone(),
                });
            }
            Op::Variable { id, variable } => {
                let previous = self
                    .variables
                    .get(id)
                    .map(|variable| Box::new((**variable).clone()));
                let orphan = variable
                    .as_ref()
                    .is_some_and(|variable| !self.collections.contains_key(&variable.collection));
                if previous == *variable || orphan {
                    return None;
                }
                match variable {
                    Some(variable) => self.variables.insert(*id, Arc::new((**variable).clone())),
                    None => self.variables.remove(id),
                };
                inverse.push(Op::Variable {
                    id: *id,
                    variable: previous,
                });
            }
            _ => return None,
        }
        Some(op.clone())
    }

    /// Whether applying `patch` to a node can change what
    /// [`Library::reindex`] records for it: only style and variable
    /// references can.
    pub(crate) fn indexes_any_of(patch: &crate::NodePatch) -> bool {
        patch.fill_style.is_some()
            || patch.stroke_style.is_some()
            || patch.text_style.is_some()
            || patch.effect_style.is_some()
            || patch.grid_style.is_some()
            || patch.bindings.is_some()
    }

    /// Updates the usage index after a node changed from `before` to
    /// `after` (`None` when it did not or no longer exists).
    pub(crate) fn reindex(&mut self, before: Option<&Node>, after: Option<&Node>) {
        let styles = |node: Option<&Node>| -> BTreeSet<StyleId> {
            node.map(|node| {
                StyleSlot::ALL
                    .iter()
                    .filter_map(|slot| slot.of(node))
                    .collect()
            })
            .unwrap_or_default()
        };
        let variables = |node: Option<&Node>| -> BTreeSet<VariableId> {
            node.map(|node| node.bindings.values().copied().collect())
                .unwrap_or_default()
        };
        let Some(id) = after.or(before).map(Node::id) else {
            return;
        };
        update_index(&mut self.style_users, id, styles(before), styles(after));
        update_index(
            &mut self.variable_users,
            id,
            variables(before),
            variables(after),
        );
    }
}

/// Whether `node` takes the value of `field` from a style or variable of its
/// own, so that it resolves in its own context rather than copying another
/// layer's value.
pub(crate) fn derives(node: &Node, field: &str) -> bool {
    StyleSlot::ALL
        .iter()
        .any(|slot| slot.value_field() == field && slot.of(node).is_some())
        || node
            .bindings
            .keys()
            .any(|property| property.field() == field)
}

fn update_index<K: Copy + Ord + Hash>(
    index: &mut imbl::HashMap<K, imbl::HashSet<NodeId>>,
    node: NodeId,
    before: BTreeSet<K>,
    after: BTreeSet<K>,
) {
    for removed in before.difference(&after) {
        if let Some(users) = index.get_mut(removed) {
            users.remove(&node);
            if users.is_empty() {
                index.remove(removed);
            }
        }
    }
    for added in after.difference(&before) {
        index.entry(*added).or_default().insert(node);
    }
}

/// The entries of `map` in `order`, followed by entries missing from it,
/// oldest first; ids in `order` that no longer exist are skipped.
fn ordered<'a, K: Copy + Ord + Hash, V>(
    order: &[K],
    map: &'a imbl::HashMap<K, Arc<V>>,
) -> Vec<(K, &'a V)> {
    let mut listed = HashSet::new();
    let mut entries: Vec<(K, &V)> = order
        .iter()
        .filter(|id| listed.insert(**id))
        .filter_map(|id| map.get(id).map(|value| (*id, value.as_ref())))
        .collect();
    let mut rest: Vec<(K, &V)> = map
        .iter()
        .filter(|(id, _)| !listed.contains(*id))
        .map(|(id, value)| (*id, value.as_ref()))
        .collect();
    rest.sort_by_key(|(id, _)| *id);
    entries.extend(rest);
    entries
}

fn sorted(users: Option<&imbl::HashSet<NodeId>>) -> Vec<NodeId> {
    let mut users: Vec<NodeId> = users
        .map(|users| users.iter().copied().collect())
        .unwrap_or_default();
    users.sort();
    users
}

impl Document {
    /// The document's styles and variables.
    pub fn library(&self) -> &Library {
        &self.library
    }

    /// The mode `node` uses for `collection`: its own choice, else the
    /// nearest ancestor's, else the collection's first mode. Choices naming
    /// a mode the collection no longer has are ignored. `None` if the
    /// collection does not exist.
    pub fn mode_of(&self, node: NodeId, collection: CollectionId) -> Option<ModeId> {
        let modes = self.library.collection(collection)?;
        std::iter::once(node)
            .chain(self.ancestors(node))
            .filter_map(|id| self.node(id)?.variable_modes.get(&collection).copied())
            .find(|mode| modes.has_mode(*mode))
            .or_else(|| modes.default_mode())
    }

    /// The concrete value `variable` has for `node`, following aliases, each
    /// in the mode `node` uses for that variable's collection. Pass the
    /// document root for the default modes. `None` if the variable does not
    /// exist or its aliases loop.
    pub fn resolve_variable(&self, variable: VariableId, node: NodeId) -> Option<VariableValue> {
        let mut current = variable;
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(current) {
                return None;
            }
            let found = self.library.variable(current)?;
            let collection = self.library.collection(found.collection)?;
            let mode = self.mode_of(node, found.collection)?;
            let value = found
                .value_in(mode, &collection.modes)
                .cloned()
                .unwrap_or_else(|| VariableValue::default_of(found.kind));
            match value {
                VariableValue::Alias(next) => current = next,
                concrete => return Some(concrete),
            }
        }
    }
}
