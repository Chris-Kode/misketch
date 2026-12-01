//! Re-resolving nodes after an edit: styled and bound properties get the
//! current values of their styles and variables, and properties changed
//! directly lose their style or binding. [`crate::Edit::finish`] says where
//! these steps run among component sync and layout.

use std::collections::{BTreeMap, BTreeSet};

use super::{CollectionId, StyleId, StyleSlot, VariableId};
use crate::touch::Origin;
use crate::{Document, Edit, Node, NodeId, Op};

/// What an edit did that can change resolved values, gathered while its
/// operations are recorded.
#[derive(Debug, Default)]
pub(crate) struct Pending {
    /// Node fields assigned by patches of any origin but resolution and
    /// settling, per node.
    patched: BTreeMap<NodeId, BTreeSet<&'static str>>,
    /// The subset assigned directly by the user, which may detach.
    user_patched: BTreeMap<NodeId, BTreeSet<&'static str>>,
    /// Nodes inserted or moved: inherited modes may differ.
    placed: BTreeSet<NodeId>,
    styles: BTreeSet<StyleId>,
    collections: BTreeSet<CollectionId>,
    variables: BTreeSet<VariableId>,
}

impl Pending {
    /// Notes an operation that has just been applied with `origin`; `undo`
    /// is the operation that reverts it, when one was kept.
    pub(crate) fn note(&mut self, op: &Op, undo: Option<&Op>, origin: Origin) {
        match (op, undo) {
            (Op::Insert { node, .. }, _) => {
                self.placed.insert(node.id());
            }
            (Op::Move { id, .. }, _) => {
                self.placed.insert(*id);
            }
            (Op::Patch { .. }, _) if matches!(origin, Origin::Resolved | Origin::Settled) => {}
            (Op::Patch { id, patch }, _) => {
                let fields = patch.fields();
                if origin == Origin::User {
                    self.user_patched
                        .entry(*id)
                        .or_default()
                        .extend(fields.iter().copied());
                }
                self.patched.entry(*id).or_default().extend(fields);
            }
            // Renaming or describing changes no node; only values do.
            (Op::Style { id, style }, Some(Op::Style { style: before, .. })) => {
                let value = |style: &Option<Box<super::Style>>| {
                    style.as_ref().map(|style| style.value.clone())
                };
                if value(style) != value(before) {
                    self.styles.insert(*id);
                }
            }
            (
                Op::Collection { id, collection },
                Some(Op::Collection {
                    collection: before, ..
                }),
            ) => {
                let modes = |collection: &Option<Box<super::VariableCollection>>| {
                    collection
                        .as_ref()
                        .map(|collection| collection.modes.clone())
                };
                if modes(collection) != modes(before) {
                    self.collections.insert(*id);
                }
            }
            (
                Op::Variable { id, variable },
                Some(Op::Variable {
                    variable: before, ..
                }),
            ) => {
                let values = |variable: &Option<Box<super::Variable>>| {
                    variable.as_ref().map(|variable| variable.values.clone())
                };
                if values(variable) != values(before) {
                    self.variables.insert(*id);
                }
            }
            _ => {}
        }
    }
}

/// Drops the style references and bindings of properties the user changed
/// directly to something their style or variable does not give. Recorded as
/// part of the user's edit, so component sync mirrors it and, on an instance
/// layer, records it as an override.
pub(crate) fn detach_changed(edit: &mut Edit<'_>) {
    let user_patched = edit.pending().user_patched.clone();
    for (id, fields) in &user_patched {
        detach_node(edit, *id, fields);
    }
}

fn detach_node(edit: &mut Edit<'_>, id: NodeId, fields: &BTreeSet<&'static str>) {
    let Some(node) = edit.node(id) else { return };
    let detached_slots: Vec<StyleSlot> = StyleSlot::ALL
        .into_iter()
        .filter(|slot| {
            fields.contains(slot.value_field()) && !fields.contains(slot.reference_field())
        })
        .filter(|slot| {
            slot.of(node).is_some_and(|style| {
                !edit
                    .library()
                    .style(style)
                    .is_some_and(|style| slot.matches(node, &style.value))
            })
        })
        .collect();
    let unbound: Vec<_> = if fields.contains("bindings") {
        Vec::new()
    } else {
        node.bindings
            .iter()
            .filter(|(property, _)| fields.contains(property.field()))
            .filter(|(property, variable)| {
                property.read(node) != edit.resolve_variable(**variable, id)
            })
            .map(|(property, _)| *property)
            .collect()
    };
    if detached_slots.is_empty() && unbound.is_empty() {
        return;
    }
    edit.with_origin(Origin::User, |edit| {
        edit.update(id, |node| {
            for slot in detached_slots {
                slot.set(node, None);
            }
            for property in unbound {
                node.bindings.remove(&property);
            }
        });
    });
}

/// Gives every node affected by what the edit did the current values of its
/// styles and variables.
///
/// Values a node gets because its own references, bindings or modes changed
/// are recorded as [`Origin::Derived`]: kept in the inverse, so undoing
/// "apply a style" restores the old values. Values that follow from changes
/// elsewhere (a style's value, a variable, an ancestor's mode, a move) are
/// recorded as [`Origin::Resolved`]: replay recomputes them from the
/// replayed cause, so undoing a style change leaves alone a node someone has
/// detached since.
pub(crate) fn resolve(edit: &mut Edit<'_>) {
    let pending = edit.take_pending();
    let own: BTreeSet<NodeId> = pending
        .patched
        .iter()
        .filter(|(_, fields)| {
            fields.contains("bindings")
                || fields.contains("variable_modes")
                || StyleSlot::ALL
                    .iter()
                    .any(|slot| fields.contains(slot.reference_field()))
        })
        .map(|(id, _)| *id)
        .collect();

    let mut affected: BTreeSet<NodeId> = own.clone();
    let library = edit.library();
    for style in &pending.styles {
        affected.extend(library.style_users(*style));
    }
    let mut variables = pending.variables.clone();
    for collection in &pending.collections {
        variables.extend(library.variables(*collection).iter().map(|(id, _)| *id));
    }
    for variable in library.with_aliasers(&variables) {
        affected.extend(library.variable_users(variable));
    }
    let mode_roots = pending
        .patched
        .iter()
        .filter(|(_, fields)| fields.contains("variable_modes"))
        .map(|(id, _)| *id);
    for root in mode_roots.chain(pending.placed.iter().copied()) {
        affected.insert(root);
        affected.extend(
            edit.descendants(root)
                .filter(|id| edit.node(*id).is_some_and(|node| !node.bindings.is_empty())),
        );
    }

    for id in affected {
        let Some(node) = edit.node(id) else { continue };
        let patch = node.diff(&resolved(edit, node));
        if patch.is_empty() {
            continue;
        }
        let origin = if own.contains(&id) {
            Origin::Derived
        } else {
            Origin::Resolved
        };
        edit.with_origin(origin, |edit| edit.patch(id, patch));
    }
    // What resolution itself recorded needs no further resolving.
    edit.take_pending();
}

/// `node` with the current values of its styles and variables.
pub(crate) fn resolved(document: &Document, node: &Node) -> Node {
    let mut target = node.clone();
    for slot in StyleSlot::ALL {
        let style = slot
            .of(node)
            .and_then(|style| document.library().style(style));
        if let Some(style) = style {
            slot.write(&mut target, &style.value);
        }
    }
    for (property, variable) in &node.bindings {
        if let Some(value) = document.resolve_variable(*variable, node.id()) {
            property.write(&mut target, &value);
        }
    }
    target
}
