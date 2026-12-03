//! Component properties, as Figma's: definitions on a component or
//! component set, layers inside it that a property controls, and values set
//! on instances.
//!
//! A boolean property controls layers' visibility, a text property their
//! characters, an instance swap property which component nested instances
//! use, and variant properties which variant of a set an instance shows.
//! Variant properties are kept in step with the variants' names
//! (`Size=Large, State=Hover`), which stay the source of each variant's
//! values, so files that only have names keep working.
//!
//! Values apply when an edit finishes, as part of component sync: callers
//! set a value and every layer bound to the property follows, in the
//! instance and in instances nested inside it.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{is_instance_root, mirror_of};
use crate::touch::Origin;
use crate::{Document, Edit, Node, NodeId, NodeKind};

/// A property a component offers to its instances.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ComponentProperty {
    /// The name shown in the inspector, unique within the component.
    pub name: String,
    /// What the property controls, with its default.
    #[serde(flatten)]
    pub kind: ComponentPropertyKind,
}

/// What a component property controls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ComponentPropertyKind {
    /// Shows or hides the layers bound to it.
    Boolean {
        /// The value instances start with.
        default: bool,
    },
    /// The characters of the text layers bound to it.
    Text {
        /// The value instances start with.
        default: String,
    },
    /// Which component the nested instances bound to it use.
    InstanceSwap {
        /// The component instances start with; `None` keeps the nested
        /// instance's own component.
        default: Option<NodeId>,
        /// Components offered first when choosing a value.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        preferred: Vec<NodeId>,
    },
    /// Component sets only: which variant an instance shows, by the value
    /// its variants carry in their names.
    Variant {
        /// The values, in the order the inspector offers them.
        values: Vec<String>,
    },
}

impl ComponentPropertyKind {
    /// The value instances have when they set none.
    pub fn default_value(&self) -> PropertyValue {
        match self {
            ComponentPropertyKind::Boolean { default } => PropertyValue::Boolean(*default),
            ComponentPropertyKind::Text { default } => PropertyValue::Text(default.clone()),
            ComponentPropertyKind::InstanceSwap { default, .. } => {
                PropertyValue::InstanceSwap(*default)
            }
            ComponentPropertyKind::Variant { values } => {
                PropertyValue::Variant(values.first().cloned().unwrap_or_default())
            }
        }
    }

    fn accepts(&self, value: &PropertyValue) -> bool {
        matches!(
            (self, value),
            (
                ComponentPropertyKind::Boolean { .. },
                PropertyValue::Boolean(_)
            ) | (ComponentPropertyKind::Text { .. }, PropertyValue::Text(_))
                | (
                    ComponentPropertyKind::InstanceSwap { .. },
                    PropertyValue::InstanceSwap(_)
                )
                | (
                    ComponentPropertyKind::Variant { .. },
                    PropertyValue::Variant(_)
                )
        )
    }

    fn same_type(&self, other: &Self) -> bool {
        self.accepts(&other.default_value())
    }
}

/// The value of a component property on an instance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum PropertyValue {
    /// A boolean property's value.
    Boolean(bool),
    /// A text property's value.
    Text(String),
    /// An instance swap property's value: the component to use, or `None`
    /// for the nested instance's own.
    InstanceSwap(Option<NodeId>),
    /// A variant property's value.
    Variant(String),
}

/// Which property of a layer a component property controls.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PropertyTarget {
    /// The layer's visibility, by a boolean property.
    Visible,
    /// A text layer's characters, by a text property.
    Characters,
    /// A nested instance's component, by an instance swap property.
    MainComponent,
}

impl PropertyTarget {
    /// The node field this target controls.
    pub(super) fn field(self) -> &'static str {
        match self {
            PropertyTarget::Visible => "visible",
            PropertyTarget::Characters => "text",
            PropertyTarget::MainComponent => "component",
        }
    }

    fn accepts(self, kind: &ComponentPropertyKind) -> bool {
        matches!(
            (self, kind),
            (
                PropertyTarget::Visible,
                ComponentPropertyKind::Boolean { .. }
            ) | (
                PropertyTarget::Characters,
                ComponentPropertyKind::Text { .. }
            ) | (
                PropertyTarget::MainComponent,
                ComponentPropertyKind::InstanceSwap { .. }
            )
        )
    }
}

/// A component property as an instance shows it in the inspector.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InstanceProperty {
    /// The instance the value is set on: the instance asked about, or an
    /// exposed instance nested in it.
    pub instance: NodeId,
    /// The definition.
    pub property: ComponentProperty,
    /// The current value.
    pub value: PropertyValue,
}

impl Document {
    /// The properties a component offers, given the component, its
    /// component set, or one of its instances: the stored definitions, plus
    /// variant properties read from variant names that are not stored yet.
    pub fn component_properties(&self, id: NodeId) -> Vec<ComponentProperty> {
        let Some(owner) = self.definitions_owner(id) else {
            return Vec::new();
        };
        let mut properties = self
            .node(owner)
            .map(|node| node.component_properties.clone())
            .unwrap_or_default();
        if self
            .node(owner)
            .is_some_and(|node| node.kind == NodeKind::ComponentSet)
        {
            properties = merge_variants(properties, &self.variants_by_name(owner));
        }
        properties
    }

    /// The properties an instance shows, with their current values, followed
    /// by those of exposed instances nested in it (set those on the nested
    /// instance named in each entry). Empty for anything but an instance.
    pub fn instance_properties(&self, instance: NodeId) -> Vec<InstanceProperty> {
        let mut found = Vec::new();
        self.collect_instance_properties(instance, &mut found);
        found
    }

    fn collect_instance_properties(&self, instance: NodeId, found: &mut Vec<InstanceProperty>) {
        let Some(node) = self
            .node(instance)
            .filter(|node| node.kind == NodeKind::Instance)
        else {
            return;
        };
        let variant = node
            .component
            .map(|component| self.variant_properties(component))
            .unwrap_or_default();
        for property in self.component_properties(instance) {
            let value = match &property.kind {
                ComponentPropertyKind::Variant { .. } => {
                    PropertyValue::Variant(variant.get(&property.name).cloned().unwrap_or_default())
                }
                kind => self
                    .set_value(instance, &property.name)
                    .filter(|value| kind.accepts(value))
                    .unwrap_or_else(|| kind.default_value()),
            };
            found.push(InstanceProperty {
                instance,
                property,
                value,
            });
        }
        for nested in self.owned_layers(instance) {
            if nested != instance
                && self
                    .node(nested)
                    .is_some_and(|node| node.kind == NodeKind::Instance && node.exposed)
            {
                self.collect_instance_properties(nested, found);
            }
        }
    }

    /// The value set for property `name` on `instance`: its own, or else
    /// the one its main component's nested instance sets, and so on down
    /// a chain of nested instances. `None` means the default.
    pub(super) fn set_value(&self, instance: NodeId, name: &str) -> Option<PropertyValue> {
        let mut current = self.node(instance);
        while let Some(node) = current {
            if let Some(value) = node.property_values.get(name) {
                return Some(value.clone());
            }
            current = node
                .source
                .and_then(|source| self.node(source))
                .filter(|source| source.kind == NodeKind::Instance);
        }
        None
    }

    /// Every value set on `instance` or inherited along its chain (see
    /// [`Document::set_value`]), its own winning.
    pub(super) fn inherited_values(&self, instance: NodeId) -> BTreeMap<String, PropertyValue> {
        let mut values = BTreeMap::new();
        let mut current = self.node(instance);
        while let Some(node) = current {
            for (name, value) in &node.property_values {
                values.entry(name.clone()).or_insert_with(|| value.clone());
            }
            current = node
                .source
                .and_then(|source| self.node(source))
                .filter(|source| source.kind == NodeKind::Instance);
        }
        values
    }

    /// Instances whose values fall back on `instance`'s: the copies of it
    /// in instances of its main component, and theirs in turn.
    pub(super) fn inheriting_instances(&self, instance: NodeId) -> Vec<NodeId> {
        let mut found = Vec::new();
        let mut pending = vec![instance];
        while let Some(id) = pending.pop() {
            for mirror in self.mirrors_of(id) {
                if self
                    .node(mirror)
                    .is_some_and(|node| node.kind == NodeKind::Instance)
                {
                    found.push(mirror);
                    pending.push(mirror);
                }
            }
        }
        found
    }

    /// The node holding the property definitions for `id` (a component, a
    /// component set, or an instance): the set for variants.
    fn definitions_owner(&self, id: NodeId) -> Option<NodeId> {
        let node = self.node(id)?;
        let component = match node.kind {
            NodeKind::ComponentSet => return Some(id),
            NodeKind::Component => id,
            NodeKind::Instance => node.component.filter(|id| self.contains(*id))?,
            _ => return None,
        };
        let parent = self.parent(component);
        Some(
            parent
                .filter(|parent| {
                    self.node(*parent)
                        .is_some_and(|node| node.kind == NodeKind::ComponentSet)
                })
                .unwrap_or(component),
        )
    }

    /// The component or instance whose properties control the layer `id`:
    /// its nearest ancestor (not itself) that is one.
    pub(super) fn property_owner(&self, id: NodeId) -> Option<NodeId> {
        self.ancestors(id).find(|ancestor| {
            self.node(*ancestor)
                .is_some_and(|node| matches!(node.kind, NodeKind::Component | NodeKind::Instance))
        })
    }

    /// The layers whose properties `owner` controls: everything below it,
    /// down to and including nested instances but not their layers.
    fn owned_layers(&self, owner: NodeId) -> Vec<NodeId> {
        let mut layers = Vec::new();
        let mut pending: Vec<NodeId> = self.children(owner).iter().rev().copied().collect();
        while let Some(id) = pending.pop() {
            layers.push(id);
            if self
                .node(id)
                .is_some_and(|node| node.kind != NodeKind::Instance)
            {
                pending.extend(self.children(id).iter().rev().copied());
            }
        }
        layers
    }

    /// Variant properties and their values in the order the variants of a
    /// set name them.
    fn variants_by_name(&self, set: NodeId) -> Vec<(String, Vec<String>)> {
        let mut found: Vec<(String, Vec<String>)> = Vec::new();
        for variant in self.children(set) {
            for (property, value) in parse_variant_name(self.node(*variant).map_or("", |n| &n.name))
            {
                match found.iter_mut().find(|(name, _)| *name == property) {
                    Some((_, values)) if !values.contains(&value) => values.push(value),
                    Some(_) => {}
                    None => found.push((property, vec![value])),
                }
            }
        }
        found
    }
}

/// `(property, value)` pairs of a variant name such as `Size=Large, State=Hover`.
pub(super) fn parse_variant_name(name: &str) -> Vec<(String, String)> {
    name.split(',')
        .filter_map(|part| {
            let (property, value) = part.split_once('=')?;
            Some((property.trim().to_owned(), value.trim().to_owned()))
        })
        .collect()
}

fn variant_name(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(property, value)| format!("{property}={value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `stored` with its variant properties brought in line with the variants'
/// names: stored order and value order first, new ones after, properties no
/// variant names dropped.
fn merge_variants(
    stored: Vec<ComponentProperty>,
    named: &[(String, Vec<String>)],
) -> Vec<ComponentProperty> {
    let mut merged: Vec<ComponentProperty> = Vec::new();
    for property in stored {
        match &property.kind {
            ComponentPropertyKind::Variant { values } => {
                let Some((_, current)) = named.iter().find(|(name, _)| *name == property.name)
                else {
                    continue;
                };
                let mut kept: Vec<String> = values
                    .iter()
                    .filter(|v| current.contains(v))
                    .cloned()
                    .collect();
                kept.extend(current.iter().filter(|v| !values.contains(v)).cloned());
                merged.push(ComponentProperty {
                    name: property.name,
                    kind: ComponentPropertyKind::Variant { values: kept },
                });
            }
            _ => merged.push(property),
        }
    }
    for (name, values) in named {
        if !merged.iter().any(|property| property.name == *name) {
            merged.push(ComponentProperty {
                name: name.clone(),
                kind: ComponentPropertyKind::Variant {
                    values: values.clone(),
                },
            });
        }
    }
    merged
}

impl Edit<'_> {
    /// Adds a property to a component or component set, or replaces the one
    /// with the same name (its layers stay bound). Given a variant of a set,
    /// the property goes on the set.
    ///
    /// Adding a variant property names every variant with its first value
    /// (`Size=Small`); replacing one renames variants whose value is no
    /// longer listed to the first value. Does nothing for other layers, for
    /// an empty name, or for a variant property on a lone component.
    pub fn set_component_property(&mut self, component: NodeId, property: ComponentProperty) {
        let Some(owner) = self.definitions_owner(component) else {
            return;
        };
        if property.name.trim().is_empty()
            || self
                .node(owner)
                .is_some_and(|n| n.kind == NodeKind::Instance)
        {
            return;
        }
        let is_set = self
            .node(owner)
            .is_some_and(|node| node.kind == NodeKind::ComponentSet);
        if let ComponentPropertyKind::Variant { values } = &property.kind {
            if !is_set || values.is_empty() {
                return;
            }
            let first = values[0].clone();
            for variant in self.children(owner).to_vec() {
                let Some(name) = self.node(variant).map(|node| node.name.clone()) else {
                    continue;
                };
                let mut pairs = parse_variant_name(&name);
                match pairs.iter_mut().find(|(name, _)| *name == property.name) {
                    Some((_, value)) if values.contains(value) => {}
                    Some((_, value)) => *value = first.clone(),
                    None => pairs.push((property.name.clone(), first.clone())),
                }
                let renamed = variant_name(&pairs);
                self.update(variant, |node| node.name = renamed);
            }
        }
        let mut properties = self.component_properties(owner);
        match properties
            .iter_mut()
            .find(|existing| existing.name == property.name)
        {
            Some(existing) => *existing = property,
            None => properties.push(property),
        }
        self.update(owner, |node| node.component_properties = properties);
    }

    /// Renames a property of a component or component set, everywhere: its
    /// definition, the layers bound to it, the values instances set, and
    /// for a variant property the variants' names. Does nothing if `old`
    /// does not exist or `new` is empty or taken.
    pub fn rename_component_property(&mut self, component: NodeId, old: &str, new: &str) {
        let Some(owner) = self.definitions_owner(component) else {
            return;
        };
        let mut properties = self.component_properties(owner);
        if new.trim().is_empty()
            || properties.iter().any(|property| property.name == new)
            || !properties.iter().any(|property| property.name == old)
        {
            return;
        }
        for property in &mut properties {
            if property.name == old {
                property.name = new.to_owned();
            }
        }
        let variant = properties
            .iter()
            .any(|p| p.name == new && matches!(p.kind, ComponentPropertyKind::Variant { .. }));
        self.update(owner, |node| node.component_properties = properties);
        for component in self.components_of(owner) {
            if variant {
                self.rewrite_variant_name(component, |pairs| {
                    for (property, _) in pairs.iter_mut() {
                        if property == old {
                            *property = new.to_owned();
                        }
                    }
                });
                continue;
            }
            for layer in self.owned_layers(component) {
                self.update(layer, |node| {
                    for name in node.property_refs.values_mut() {
                        if name == old {
                            *name = new.to_owned();
                        }
                    }
                });
            }
            for instance in self.instances_of(component) {
                self.with_origin(Origin::Derived, |edit| {
                    edit.update(instance, |node| {
                        if let Some(value) = node.property_values.remove(old) {
                            node.property_values.insert(new.to_owned(), value);
                        }
                    });
                });
            }
        }
    }

    /// Renames one value of a variant property in every variant named with
    /// it. Does nothing if the set has no such property and value.
    pub fn rename_variant_value(&mut self, set: NodeId, property: &str, old: &str, new: &str) {
        let Some(owner) = self.definitions_owner(set) else {
            return;
        };
        let mut properties = self.component_properties(owner);
        let Some(ComponentPropertyKind::Variant { values }) = properties
            .iter_mut()
            .find(|candidate| candidate.name == property)
            .map(|property| &mut property.kind)
        else {
            return;
        };
        if new.trim().is_empty()
            || !values.iter().any(|v| v == old)
            || values.iter().any(|v| v == new)
        {
            return;
        }
        for value in values.iter_mut() {
            if value == old {
                *value = new.to_owned();
            }
        }
        self.update(owner, |node| node.component_properties = properties);
        for component in self.components_of(owner) {
            self.rewrite_variant_name(component, |pairs| {
                for (name, value) in pairs.iter_mut() {
                    if name == property && value == old {
                        *value = new.to_owned();
                    }
                }
            });
        }
    }

    /// Deletes a property: layers bound to it keep their current values and
    /// stop following it, instances forget their values, and a variant
    /// property leaves the variants' names. Does nothing if it does not
    /// exist.
    pub fn delete_component_property(&mut self, component: NodeId, name: &str) {
        let Some(owner) = self.definitions_owner(component) else {
            return;
        };
        let mut properties = self.component_properties(owner);
        let Some(index) = properties.iter().position(|property| property.name == name) else {
            return;
        };
        let removed = properties.remove(index);
        self.update(owner, |node| node.component_properties = properties);
        for component in self.components_of(owner) {
            if matches!(removed.kind, ComponentPropertyKind::Variant { .. }) {
                self.rewrite_variant_name(component, |pairs| pairs.retain(|(p, _)| p != name));
                continue;
            }
            for layer in self.owned_layers(component) {
                self.update(layer, |node| {
                    node.property_refs.retain(|_, bound| bound != name)
                });
            }
            for instance in self.instances_of(component) {
                self.with_origin(Origin::Derived, |edit| {
                    edit.update(instance, |node| {
                        node.property_values.remove(name);
                    });
                });
            }
        }
    }

    /// Moves a property to `index` in the order the inspector lists them
    /// (clamped). Does nothing if it does not exist.
    pub fn move_component_property(&mut self, component: NodeId, name: &str, index: usize) {
        let Some(owner) = self.definitions_owner(component) else {
            return;
        };
        let mut properties = self.component_properties(owner);
        let Some(from) = properties.iter().position(|property| property.name == name) else {
            return;
        };
        let property = properties.remove(from);
        properties.insert(index.min(properties.len()), property);
        self.update(owner, |node| node.component_properties = properties);
    }

    /// Binds what `target` names on the layer `id` (inside a main component)
    /// to the component's property `name`, or unbinds it with `None`. The
    /// layer takes the property's default at once. Does nothing outside
    /// main components, for a property that does not exist, or for a target
    /// that does not fit the property (visibility needs a boolean, characters
    /// a text layer and a text property, a component a nested instance and
    /// an instance swap property).
    pub fn bind_component_property(
        &mut self,
        id: NodeId,
        target: PropertyTarget,
        name: Option<&str>,
    ) {
        let Some(layer) = self.node(id) else { return };
        let Some(owner) = self.property_owner(id) else {
            return;
        };
        if self
            .node(owner)
            .is_none_or(|node| node.kind != NodeKind::Component)
        {
            return;
        }
        let fits = match target {
            PropertyTarget::Characters => layer.kind == NodeKind::Text,
            PropertyTarget::MainComponent => layer.kind == NodeKind::Instance,
            PropertyTarget::Visible => true,
        };
        let Some(name) = name else {
            self.update(id, |node| {
                node.property_refs.remove(&target);
            });
            return;
        };
        let exists = self
            .component_properties(owner)
            .iter()
            .any(|property| property.name == name && target.accepts(&property.kind));
        if fits && exists {
            self.update(id, |node| {
                node.property_refs.insert(target, name.to_owned());
            });
        }
    }

    /// Sets the value of a property on an instance (for a variant property,
    /// switches variant). Does nothing if the instance's component has no
    /// such property, or the value is of another type.
    pub fn set_property_value(&mut self, instance: NodeId, name: &str, value: PropertyValue) {
        if self
            .node(instance)
            .is_none_or(|node| node.kind != NodeKind::Instance)
        {
            return;
        }
        let properties = self.component_properties(instance);
        let Some(property) = properties.iter().find(|property| property.name == name) else {
            return;
        };
        if !property.kind.accepts(&value) {
            return;
        }
        if let PropertyValue::Variant(value) = &value {
            self.set_variant(instance, name, value);
            return;
        }
        self.update(instance, |node| {
            node.property_values.insert(name.to_owned(), value);
        });
    }

    /// Returns a property of an instance to its default. Does nothing if
    /// the instance sets no value for it.
    pub fn reset_property_value(&mut self, instance: NodeId, name: &str) {
        if self
            .node(instance)
            .is_some_and(|node| node.property_values.contains_key(name))
        {
            self.update(instance, |node| {
                node.property_values.remove(name);
            });
        }
    }

    /// Offers (or stops offering) the properties of a nested instance inside
    /// a main component on the component's instances. Does nothing unless
    /// `id` is an instance inside a main component.
    pub fn set_exposed(&mut self, id: NodeId, exposed: bool) {
        let nested = self
            .node(id)
            .is_some_and(|node| node.kind == NodeKind::Instance);
        let in_main = self
            .property_owner(id)
            .and_then(|owner| self.node(owner))
            .is_some_and(|node| node.kind == NodeKind::Component);
        if nested && in_main {
            self.update(id, |node| node.exposed = exposed);
        }
    }

    /// The components whose properties `owner` defines: itself, or a set's
    /// variants.
    fn components_of(&self, owner: NodeId) -> Vec<NodeId> {
        match self.node(owner) {
            Some(node) if node.kind == NodeKind::ComponentSet => self
                .children(owner)
                .iter()
                .copied()
                .filter(|id| {
                    self.node(*id)
                        .is_some_and(|n| n.kind == NodeKind::Component)
                })
                .collect(),
            Some(_) => vec![owner],
            None => Vec::new(),
        }
    }

    fn rewrite_variant_name(
        &mut self,
        component: NodeId,
        change: impl FnOnce(&mut Vec<(String, String)>),
    ) {
        let Some(name) = self.node(component).map(|node| node.name.clone()) else {
            return;
        };
        let mut pairs = parse_variant_name(&name);
        change(&mut pairs);
        let renamed = variant_name(&pairs);
        self.update(component, |node| node.name = renamed);
    }

    /// Records a direct edit of a bound property of `id` as the value of
    /// the property that controls it: on the instance that owns it, or as
    /// the default when `id` is a main component's layer. Returns the fields
    /// it took care of, which are not overrides.
    pub(super) fn capture_bound_edit(
        &mut self,
        id: NodeId,
        fields: &BTreeSet<&'static str>,
    ) -> BTreeSet<&'static str> {
        let mut captured = BTreeSet::new();
        let Some(node) = self.node(id) else {
            return captured;
        };
        // Most layers bind nothing: skip the walk up to the owner.
        if node.property_refs.is_empty() {
            return captured;
        }
        let Some(owner) = self.property_owner(id) else {
            return captured;
        };
        let refs: Vec<(PropertyTarget, String)> = node
            .property_refs
            .iter()
            .map(|(target, name)| (*target, name.clone()))
            .filter(|(target, _)| {
                *target != PropertyTarget::MainComponent && fields.contains(target.field())
            })
            .collect();
        for (target, name) in refs {
            let Some(node) = self.node(id) else { break };
            let value = match target {
                PropertyTarget::Visible => PropertyValue::Boolean(node.visible),
                PropertyTarget::Characters => PropertyValue::Text(node.text.characters.clone()),
                PropertyTarget::MainComponent => continue,
            };
            // Text edits beyond the characters (style) remain overrides.
            let only_characters = target != PropertyTarget::Characters
                || node
                    .source
                    .and_then(|source| self.node(source))
                    .is_none_or(|source| {
                        let mut text = node.text.clone();
                        text.characters.clone_from(&source.text.characters);
                        text == source.text
                    });
            if only_characters {
                captured.insert(target.field());
            }
            let owner_node = self.node(owner);
            if owner_node.is_some_and(|n| n.kind == NodeKind::Instance) {
                self.with_origin(Origin::Derived, |edit| {
                    edit.update(owner, |node| {
                        node.property_values.insert(name, value);
                    });
                });
            } else if let Some(definitions) = self.definitions_owner(owner) {
                let mut properties = self.component_properties(definitions);
                if let Some(property) = properties.iter_mut().find(|p| p.name == name) {
                    match (&mut property.kind, value) {
                        (ComponentPropertyKind::Boolean { default }, PropertyValue::Boolean(v)) => {
                            *default = v
                        }
                        (ComponentPropertyKind::Text { default }, PropertyValue::Text(v)) => {
                            *default = v
                        }
                        _ => {}
                    }
                }
                self.with_origin(Origin::Derived, |edit| {
                    edit.update(definitions, |node| node.component_properties = properties);
                });
            }
        }
        captured
    }

    /// Applies the property values of `owner` (a main component, showing
    /// defaults, or an instance) to the layers bound to them.
    pub(super) fn apply_properties(&mut self, owner: NodeId) {
        let Some(node) = self.node(owner) else { return };
        if !matches!(node.kind, NodeKind::Component | NodeKind::Instance) {
            return;
        }
        let properties = self.component_properties(owner);
        let values: BTreeMap<String, PropertyValue> = properties
            .iter()
            .map(|property| {
                let value = self
                    .set_value(owner, &property.name)
                    .filter(|value| property.kind.accepts(value))
                    .unwrap_or_else(|| property.kind.default_value());
                (property.name.clone(), value)
            })
            .collect();
        let value_of = |name: &str| values.get(name).cloned();
        for layer in self.owned_layers(owner) {
            let Some(node) = self.node(layer) else {
                continue;
            };
            let refs = node.property_refs.clone();
            for (target, name) in refs {
                match (target, value_of(&name)) {
                    (PropertyTarget::Visible, Some(PropertyValue::Boolean(visible))) => {
                        if self.node(layer).is_some_and(|node| node.visible != visible) {
                            self.with_origin(Origin::Propagated, |edit| {
                                edit.update(layer, |node| node.visible = visible);
                            });
                        }
                    }
                    (PropertyTarget::Characters, Some(PropertyValue::Text(characters))) => {
                        if self
                            .node(layer)
                            .is_some_and(|node| node.text.characters != characters)
                        {
                            self.with_origin(Origin::Propagated, |edit| {
                                edit.update(layer, |node| node.text.characters = characters);
                            });
                        }
                    }
                    (PropertyTarget::MainComponent, Some(PropertyValue::InstanceSwap(choice))) => {
                        self.apply_swap(layer, choice);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Makes the nested instance `layer` use `choice`, or, with `None`, the
    /// component it has in its main component.
    fn apply_swap(&mut self, layer: NodeId, choice: Option<NodeId>) {
        let Some(node) = self.node(layer) else { return };
        let own = node
            .swapped
            .or(node.source)
            .and_then(|original| self.node(original))
            .and_then(|original| match original.kind {
                NodeKind::Component => Some(original.id()),
                _ => original.component,
            })
            .or(node.component);
        let wanted = choice.filter(|id| self.contains(*id)).or(own);
        if wanted == node.component || wanted.is_none() {
            return;
        }
        if wanted == own && node.swapped.is_some() {
            self.unswap(layer);
        } else if let Some(wanted) = wanted {
            self.with_origin(Origin::Derived, |edit| edit.swap_component(layer, wanted));
        }
    }

    /// Returns a swapped nested instance to mirroring the layer of its main
    /// component it stands in for.
    pub(super) fn unswap(&mut self, id: NodeId) {
        let Some(original) = self.node(id).and_then(|node| node.swapped) else {
            return;
        };
        let Some(source) = self.node(original) else {
            return;
        };
        let source_is_component = source.kind == NodeKind::Component;
        let mut restored = mirror_of(source);
        let current = self.node(id).cloned();
        self.with_origin(Origin::Derived, |edit| {
            for child in edit.children(id).to_vec() {
                edit.remove_unchecked(child);
            }
            if let Some(current) = current {
                restored.transform = current.transform;
                restored.property_values = current.property_values.clone();
                restored.swapped = None;
                restored.kind = NodeKind::Instance;
                if source_is_component {
                    restored.component = Some(original);
                }
                let patch = current.diff(&restored);
                edit.patch(id, patch);
            }
            for child in edit.children(original).to_vec() {
                edit.insert_mirror(child, id, usize::MAX);
            }
        });
    }

    /// Keeps a component set's variant properties in step with its
    /// variants' names.
    pub(super) fn sync_variant_definitions(&mut self, set: NodeId) {
        let Some(node) = self
            .node(set)
            .filter(|node| node.kind == NodeKind::ComponentSet)
        else {
            return;
        };
        let merged = merge_variants(
            node.component_properties.clone(),
            &self.variants_by_name(set),
        );
        if merged != node.component_properties {
            self.with_origin(Origin::Derived, |edit| {
                edit.update(set, |node| node.component_properties = merged);
            });
        }
    }

    /// Keeps only the values `instance` sets for properties its (new)
    /// component also has, with the same type.
    pub(super) fn keep_matching_values(
        &mut self,
        instance: NodeId,
        previous: &[ComponentProperty],
    ) {
        let properties = self.component_properties(instance);
        let Some(node) = self.node(instance) else {
            return;
        };
        let kept: BTreeMap<String, PropertyValue> = node
            .property_values
            .iter()
            .filter(|(name, _)| {
                let old = previous.iter().find(|p| p.name == **name);
                let new = properties.iter().find(|p| p.name == **name);
                matches!((old, new), (Some(old), Some(new)) if old.kind.same_type(&new.kind))
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        if kept != node.property_values {
            self.update(instance, |node| node.property_values = kept);
        }
    }
}

/// Whether `field` of `node` is controlled by a component property, so it
/// is never copied from the layer it mirrors.
pub(super) fn bound(node: &Node, field: &str) -> bool {
    node.property_refs
        .keys()
        .any(|target| *target != PropertyTarget::Characters && target.field() == field)
}

/// Whether a text layer's characters come from a component property, so
/// copying its text from the layer it mirrors must keep them.
pub(super) fn keeps_characters(node: &Node) -> bool {
    node.property_refs.contains_key(&PropertyTarget::Characters)
}

/// Whether `node` can be swapped as a nested instance: an instance root, or
/// an instance inside another instance.
pub(super) fn swappable(document: &Document, node: &Node) -> bool {
    node.kind == NodeKind::Instance
        && (is_instance_root(node)
            || document
                .parent(node.id())
                .is_some_and(|parent| document.instance_of(parent).is_some()))
}
