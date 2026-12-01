//! Editing styles, variables and how nodes use them. Every method records
//! its changes in the [`Edit`], and is a no-op when its target does not
//! exist or the change would be invalid.

use super::{
    BoundProperty, CollectionId, Mode, ModeId, Style, StyleId, StyleSlot, StyleValue, Variable,
    VariableCollection, VariableId, VariableValue,
};
use crate::{Edit, NodeId, Op};

impl Edit<'_> {
    /// Creates a style, listed last, and returns its id.
    pub fn create_style(&mut self, name: impl Into<String>, value: StyleValue) -> StyleId {
        let id = StyleId(self.fresh_id());
        self.record(Op::Style {
            id,
            style: Some(Box::new(Style {
                name: name.into(),
                description: String::new(),
                value,
            })),
        });
        id
    }

    /// Changes a style's name, description or value with `change`. Every
    /// node using the style gets the new value in this edit. A change that
    /// would turn the style into another kind is ignored.
    pub fn update_style(&mut self, id: StyleId, change: impl FnOnce(&mut Style)) {
        let Some(mut style) = self.library().style(id).cloned() else {
            return;
        };
        let kind = style.value.kind();
        change(&mut style);
        if style.value.kind() != kind {
            return;
        }
        self.record(Op::Style {
            id,
            style: Some(Box::new(style)),
        });
    }

    /// Deletes a style. Nodes that used it keep their values and lose the
    /// reference.
    pub fn delete_style(&mut self, id: StyleId) {
        for node in self.library().style_users(id) {
            self.update(node, |node| {
                for slot in StyleSlot::ALL {
                    if slot.of(node) == Some(id) {
                        slot.set(node, None);
                    }
                }
            });
        }
        self.record(Op::Style { id, style: None });
    }

    /// Copies a style under the name `<name> copy`, listed right after the
    /// original, and returns the copy's id.
    pub fn duplicate_style(&mut self, id: StyleId) -> Option<StyleId> {
        let original = self.library().style(id)?.clone();
        let index = self.style_index(id)? + 1;
        let copy = self.create_style(format!("{} copy", original.name), original.value);
        self.update_style(copy, |style| style.description = original.description);
        self.move_style(copy, index);
        Some(copy)
    }

    /// Moves a style to `index` in the list of styles (clamped to the end).
    pub fn move_style(&mut self, id: StyleId, index: usize) {
        let mut order: Vec<StyleId> = self.library().styles().iter().map(|(id, _)| *id).collect();
        let Some(current) = order.iter().position(|candidate| *candidate == id) else {
            return;
        };
        order.remove(current);
        order.insert(index.min(order.len()), id);
        self.record(Op::StyleOrder { order });
    }

    /// Makes `node` follow `style` in `slot`, giving it the style's value
    /// (and dropping variable bindings of that slot), or with `None`
    /// detaches the slot, keeping the current value. A style of the wrong
    /// kind for the slot changes nothing.
    pub fn set_style(&mut self, node: NodeId, slot: StyleSlot, style: Option<StyleId>) {
        if let Some(style) = style
            && self
                .library()
                .style(style)
                .is_none_or(|found| found.value.kind() != slot.kind())
        {
            return;
        }
        self.update(node, |node| {
            slot.set(node, style);
            if style.is_some() {
                node.bindings
                    .retain(|property, _| property.slot() != Some(slot));
            }
        });
    }

    /// Creates a style from the value `node` shows in `slot` (for text, the
    /// layer's base typography), applies it to the node and returns its id.
    pub fn create_style_from_node(
        &mut self,
        node: NodeId,
        slot: StyleSlot,
        name: impl Into<String>,
    ) -> Option<StyleId> {
        let value = slot.read(self.node(node)?);
        let style = self.create_style(name, value);
        self.set_style(node, slot, Some(style));
        Some(style)
    }

    /// Creates a variable collection with one mode, `Mode 1`, listed last,
    /// and returns its id.
    pub fn create_collection(&mut self, name: impl Into<String>) -> CollectionId {
        let id = CollectionId(self.fresh_id());
        let mode = ModeId(self.fresh_id());
        self.record(Op::Collection {
            id,
            collection: Some(Box::new(VariableCollection {
                name: name.into(),
                modes: vec![Mode {
                    id: mode,
                    name: "Mode 1".to_owned(),
                }],
                variable_order: Vec::new(),
            })),
        });
        id
    }

    /// Changes a collection with `change`: its name, the names and order of
    /// its modes, removing modes, or the order of its variables. Modes are
    /// added with [`Edit::add_mode`]; a change that adds unknown modes,
    /// repeats one or removes them all is ignored. Nodes set to a removed
    /// mode fall back to the inherited or default mode.
    pub fn update_collection(
        &mut self,
        id: CollectionId,
        change: impl FnOnce(&mut VariableCollection),
    ) {
        let Some(before) = self.library().collection(id).cloned() else {
            return;
        };
        let mut after = before.clone();
        change(&mut after);
        let mut seen = std::collections::HashSet::new();
        let valid = !after.modes.is_empty()
            && after
                .modes
                .iter()
                .all(|mode| before.has_mode(mode.id) && seen.insert(mode.id));
        if valid {
            self.record(Op::Collection {
                id,
                collection: Some(Box::new(after)),
            });
        }
    }

    /// Adds a mode named `name` to a collection, listed last, starting with
    /// the default mode's values, and returns its id.
    pub fn add_mode(
        &mut self,
        collection: CollectionId,
        name: impl Into<String>,
    ) -> Option<ModeId> {
        let mut updated = self.library().collection(collection)?.clone();
        let default_mode = updated.default_mode()?;
        let mode = ModeId(self.fresh_id());
        updated.modes.push(Mode {
            id: mode,
            name: name.into(),
        });
        self.record(Op::Collection {
            id: collection,
            collection: Some(Box::new(updated)),
        });
        let variables: Vec<(VariableId, Variable)> = self
            .library()
            .variables(collection)
            .into_iter()
            .map(|(id, variable)| (id, variable.clone()))
            .collect();
        for (id, mut variable) in variables {
            if let Some(value) = variable.values.get(&default_mode).cloned() {
                variable.values.insert(mode, value);
                self.record(Op::Variable {
                    id,
                    variable: Some(Box::new(variable)),
                });
            }
        }
        Some(mode)
    }

    /// Deletes a collection and its variables (see
    /// [`Edit::delete_variable`]). Nodes keep their values.
    pub fn delete_collection(&mut self, id: CollectionId) {
        let variables: Vec<VariableId> = self
            .library()
            .variables(id)
            .iter()
            .map(|(variable, _)| *variable)
            .collect();
        for variable in variables {
            self.delete_variable(variable);
        }
        self.record(Op::Collection {
            id,
            collection: None,
        });
    }

    /// Moves a collection to `index` in the list of collections (clamped to
    /// the end).
    pub fn move_collection(&mut self, id: CollectionId, index: usize) {
        let mut order: Vec<CollectionId> = self
            .library()
            .collections()
            .iter()
            .map(|(id, _)| *id)
            .collect();
        let Some(current) = order.iter().position(|candidate| *candidate == id) else {
            return;
        };
        order.remove(current);
        order.insert(index.min(order.len()), id);
        self.record(Op::CollectionOrder { order });
    }

    /// Creates a variable in `collection` with `value` in every mode, listed
    /// last, and returns its id. The variable's type is the value's (or the
    /// aliased variable's). `None` if the collection or aliased variable
    /// does not exist.
    pub fn create_variable(
        &mut self,
        collection: CollectionId,
        name: impl Into<String>,
        value: VariableValue,
    ) -> Option<VariableId> {
        let modes = self.library().collection(collection)?.modes.clone();
        let kind = match &value {
            VariableValue::Alias(target) => self.library().variable(*target)?.kind,
            concrete => concrete.kind()?,
        };
        let id = VariableId(self.fresh_id());
        self.record(Op::Variable {
            id,
            variable: Some(Box::new(Variable {
                name: name.into(),
                description: String::new(),
                collection,
                kind,
                values: modes.iter().map(|mode| (mode.id, value.clone())).collect(),
            })),
        });
        Some(id)
    }

    /// Changes a variable with `change`: its name, description, or values
    /// per mode (concrete values or aliases). Every node using it, directly
    /// or through aliases, gets the new values in this edit. The change is
    /// ignored if it alters the type or collection, sets a value of another
    /// type, or aliases a missing variable, one of another type, or one that
    /// leads back to this variable.
    pub fn update_variable(&mut self, id: VariableId, change: impl FnOnce(&mut Variable)) {
        let Some(before) = self.library().variable(id).cloned() else {
            return;
        };
        let mut after = before.clone();
        change(&mut after);
        let library = self.library();
        let valid_value = |value: &VariableValue| match value {
            VariableValue::Alias(target) => {
                *target != id
                    && library
                        .variable(*target)
                        .is_some_and(|target| target.kind == before.kind)
                    && !library.aliases_reach(*target, id)
            }
            concrete => concrete.kind() == Some(before.kind),
        };
        let valid = after.kind == before.kind
            && after.collection == before.collection
            && after.values.values().all(valid_value);
        if valid {
            self.record(Op::Variable {
                id,
                variable: Some(Box::new(after)),
            });
        }
    }

    /// Deletes a variable. Nodes bound to it keep their values and lose the
    /// binding; variables aliasing it take its current value instead.
    pub fn delete_variable(&mut self, id: VariableId) {
        if self.library().variable(id).is_none() {
            return;
        }
        for node in self.library().variable_users(id) {
            self.update(node, |node| node.bindings.retain(|_, bound| *bound != id));
        }
        let fallback = self.resolve_variable(id, self.root());
        let aliasers: Vec<(VariableId, Variable)> = self
            .library()
            .variables
            .iter()
            .filter(|(_, variable)| {
                variable
                    .values
                    .values()
                    .any(|value| *value == VariableValue::Alias(id))
            })
            .map(|(aliaser, variable)| (*aliaser, (**variable).clone()))
            .collect();
        for (aliaser, mut variable) in aliasers {
            let replacement = fallback
                .clone()
                .unwrap_or_else(|| VariableValue::default_of(variable.kind));
            for value in variable.values.values_mut() {
                if *value == VariableValue::Alias(id) {
                    *value = replacement.clone();
                }
            }
            self.record(Op::Variable {
                id: aliaser,
                variable: Some(Box::new(variable)),
            });
        }
        self.record(Op::Variable { id, variable: None });
    }

    /// Moves a variable to `index` among its collection's variables (clamped
    /// to the end).
    pub fn move_variable(&mut self, id: VariableId, index: usize) {
        let Some(collection) = self
            .library()
            .variable(id)
            .map(|variable| variable.collection)
        else {
            return;
        };
        let mut order: Vec<VariableId> = self
            .library()
            .variables(collection)
            .iter()
            .map(|(id, _)| *id)
            .collect();
        let Some(current) = order.iter().position(|candidate| *candidate == id) else {
            return;
        };
        order.remove(current);
        order.insert(index.min(order.len()), id);
        self.update_collection(collection, |collection| collection.variable_order = order);
    }

    /// Binds `property` of `node` to `variable`, giving it the variable's
    /// value (and detaching the style of that property's slot), or with
    /// `None` unbinds it, keeping the current value. A variable of the
    /// wrong type for the property changes nothing.
    pub fn bind(&mut self, node: NodeId, property: BoundProperty, variable: Option<VariableId>) {
        if let Some(variable) = variable
            && self
                .library()
                .variable(variable)
                .is_none_or(|found| found.kind != property.kind())
        {
            return;
        }
        self.update(node, |node| match variable {
            Some(variable) => {
                node.bindings.insert(property, variable);
                if let Some(slot) = property.slot() {
                    slot.set(node, None);
                }
            }
            None => {
                node.bindings.remove(&property);
            }
        });
    }

    /// Sets the mode `node` and everything below it use for `collection`,
    /// or with `None` returns to the inherited mode. A mode the collection
    /// does not have changes nothing.
    pub fn set_mode(&mut self, node: NodeId, collection: CollectionId, mode: Option<ModeId>) {
        if let Some(mode) = mode
            && self
                .library()
                .collection(collection)
                .is_none_or(|found| !found.has_mode(mode))
        {
            return;
        }
        self.update(node, |node| match mode {
            Some(mode) => {
                node.variable_modes.insert(collection, mode);
            }
            None => {
                node.variable_modes.remove(&collection);
            }
        });
    }

    fn style_index(&self, id: StyleId) -> Option<usize> {
        self.library()
            .styles()
            .iter()
            .position(|(candidate, _)| *candidate == id)
    }
}
