//! Component properties: defining them on components and component sets,
//! binding layers to them, and setting their values on instances.

use misketch_core::{
    ComponentProperty, ComponentPropertyKind, InstanceProperty, NodeId, NodeKind, PropertyTarget,
    PropertyValue,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ComponentPropertySet>();
    registry.add::<ComponentPropertyRename>();
    registry.add::<ComponentPropertyRenameValue>();
    registry.add::<ComponentPropertyDelete>();
    registry.add::<ComponentPropertyMove>();
    registry.add::<ComponentPropertyBind>();
    registry.add::<ComponentPropertyExpose>();
    registry.add::<InstanceSetProperty>();
    registry.add::<InstanceResetProperty>();
    registry.add::<ComponentPropertyList>();
    registry.add::<InstancePropertyList>();
}

/// The component or component set `id`, checked.
///
/// # Errors
///
/// Fails if `id` is neither.
fn definitions(context: &Context, id: NodeId) -> Result<NodeId, CommandError> {
    match context.document().node(id) {
        Some(node) if matches!(node.kind, NodeKind::Component | NodeKind::ComponentSet) => Ok(id),
        _ => Err(CommandError::failed(format!(
            "Layer {id} is not a component or component set. List components with component.list."
        ))),
    }
}

/// The property `name` of the component (or set) `id`.
///
/// # Errors
///
/// Fails if there is no such property.
fn property(context: &Context, id: NodeId, name: &str) -> Result<ComponentProperty, CommandError> {
    context
        .document()
        .component_properties(id)
        .into_iter()
        .find(|property| property.name == name)
        .ok_or_else(|| {
            CommandError::failed(format!(
                "Layer {id} has no component property named {name:?}. List them with component_property.list."
            ))
        })
}

/// The targets that are instances.
///
/// # Errors
///
/// Fails if none is.
fn instances(context: &Context, targets: &Targets) -> Result<Vec<NodeId>, CommandError> {
    let document = context.document();
    let found: Vec<NodeId> = context
        .targets(targets)?
        .into_iter()
        .filter(|id| {
            document
                .node(*id)
                .is_some_and(|node| node.kind == NodeKind::Instance)
        })
        .collect();
    if found.is_empty() {
        return Err(CommandError::failed(
            "None of these layers is an instance. Select instances or pass their ids.",
        ));
    }
    Ok(found)
}

/// Adds or replaces a component property.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ComponentPropertySet {
    /// The component or component set (a variant stands for its set).
    pub component: NodeId,
    /// The property: its name, `type` (`boolean`, `text`, `instance_swap`
    /// or `variant`) and default (`values` for a variant).
    #[serde(flatten)]
    pub property: ComponentProperty,
}

impl Command for ComponentPropertySet {
    type Output = ();
    const ID: &'static str = "component_property.set";
    const LABEL: &'static str = "Set component property";
    const DESCRIPTION: &'static str = "Adds a property to a component or component set, or replaces the one with the same name (bound layers stay bound). Boolean properties show or hide layers, text properties set characters, instance swap properties choose a nested instance's component, variant properties (component sets only) choose the variant: adding one names every variant with its first value. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let component = definitions(context, self.component)?;
        if self.property.name.trim().is_empty() {
            return Err(CommandError::failed("A component property needs a name."));
        }
        if let ComponentPropertyKind::Variant { values } = &self.property.kind {
            let in_set = context.document().node(component).is_some_and(|node| {
                node.kind == NodeKind::ComponentSet
                    || node.parent().is_some_and(|parent| {
                        context
                            .document()
                            .node(parent)
                            .is_some_and(|parent| parent.kind == NodeKind::ComponentSet)
                    })
            });
            if !in_set || values.is_empty() {
                return Err(CommandError::failed(
                    "Variant properties belong to component sets and need at least one value.",
                ));
            }
        }
        context.edit(|edit| edit.set_component_property(component, self.property));
        Ok(())
    }
}

/// Renames a component property.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ComponentPropertyRename {
    /// The component or component set.
    pub component: NodeId,
    /// The property's current name.
    pub name: String,
    /// Its new name, not used by another property.
    pub new_name: String,
}

impl Command for ComponentPropertyRename {
    type Output = ();
    const ID: &'static str = "component_property.rename";
    const LABEL: &'static str = "Rename component property";
    const DESCRIPTION: &'static str = "Renames a component property everywhere it is used: bound layers, values set on instances, and for a variant property the variants' names. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let component = definitions(context, self.component)?;
        property(context, component, &self.name)?;
        if self.new_name.trim().is_empty()
            || context
                .document()
                .component_properties(component)
                .iter()
                .any(|property| property.name == self.new_name)
        {
            return Err(CommandError::failed(format!(
                "{:?} is empty or already used by another property.",
                self.new_name
            )));
        }
        context.edit(|edit| edit.rename_component_property(component, &self.name, &self.new_name));
        Ok(())
    }
}

/// Renames a value of a variant property.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ComponentPropertyRenameValue {
    /// The component set.
    pub component: NodeId,
    /// The variant property.
    pub name: String,
    /// The value's current name.
    pub value: String,
    /// Its new name.
    pub new_value: String,
}

impl Command for ComponentPropertyRenameValue {
    type Output = ();
    const ID: &'static str = "component_property.rename_value";
    const LABEL: &'static str = "Rename variant value";
    const DESCRIPTION: &'static str = "Renames one value of a variant property in the names of every variant that has it. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let component = definitions(context, self.component)?;
        match property(context, component, &self.name)?.kind {
            ComponentPropertyKind::Variant { values } if values.contains(&self.value) => {}
            _ => {
                return Err(CommandError::failed(format!(
                    "{:?} is not a variant property with the value {:?}.",
                    self.name, self.value
                )));
            }
        }
        context.edit(|edit| {
            edit.rename_variant_value(component, &self.name, &self.value, &self.new_value);
        });
        Ok(())
    }
}

/// Deletes a component property.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ComponentPropertyDelete {
    /// The component or component set.
    pub component: NodeId,
    /// The property to delete.
    pub name: String,
}

impl Command for ComponentPropertyDelete {
    type Output = ();
    const ID: &'static str = "component_property.delete";
    const LABEL: &'static str = "Delete component property";
    const DESCRIPTION: &'static str = "Deletes a component property: bound layers keep their current values and stop following it, instances forget their values, and a variant property leaves the variants' names. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let component = definitions(context, self.component)?;
        property(context, component, &self.name)?;
        context.edit(|edit| edit.delete_component_property(component, &self.name));
        Ok(())
    }
}

/// Reorders component properties.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ComponentPropertyMove {
    /// The component or component set.
    pub component: NodeId,
    /// The property to move.
    pub name: String,
    /// Its new position in the list, 0 being the first.
    pub index: usize,
}

impl Command for ComponentPropertyMove {
    type Output = ();
    const ID: &'static str = "component_property.move";
    const LABEL: &'static str = "Move component property";
    const DESCRIPTION: &'static str = "Moves a component property to a position in the order the inspector lists them. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let component = definitions(context, self.component)?;
        property(context, component, &self.name)?;
        context.edit(|edit| edit.move_component_property(component, &self.name, self.index));
        Ok(())
    }
}

/// Binds layers to a component property.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ComponentPropertyBind {
    /// Layers inside a main component. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// What the property controls: `visible` (boolean property),
    /// `characters` (text layers, text property) or `main_component`
    /// (nested instances, instance swap property).
    pub target: PropertyTarget,
    /// The property's name. Omit to unbind.
    pub property: Option<String>,
}

impl Command for ComponentPropertyBind {
    type Output = ();
    const ID: &'static str = "component_property.bind";
    const LABEL: &'static str = "Bind to component property";
    const DESCRIPTION: &'static str = "Lets a property of the component control layers inside it: their visibility, a text layer's characters, or a nested instance's component. Omit `property` to unbind. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let bindable = |context: &Context, id: NodeId| {
            let document = context.document();
            let owner = document.ancestors(id).find(|a| {
                document
                    .node(*a)
                    .is_some_and(|n| matches!(n.kind, NodeKind::Component | NodeKind::Instance))
            });
            owner.is_some_and(|owner| {
                document
                    .node(owner)
                    .is_some_and(|n| n.kind == NodeKind::Component)
            })
        };
        if !layers.iter().all(|id| bindable(context, *id)) {
            return Err(CommandError::failed(
                "Only layers inside a main component (not inside an instance in it) can be bound to its properties.",
            ));
        }
        if let Some(name) = &self.property {
            let document = context.document();
            for id in &layers {
                let owner = document.ancestors(*id).find(|a| {
                    document
                        .node(*a)
                        .is_some_and(|n| n.kind == NodeKind::Component)
                });
                let fits = owner.and_then(|owner| {
                    document
                        .component_properties(owner)
                        .into_iter()
                        .find(|property| property.name == *name)
                });
                if fits.is_none() {
                    return Err(CommandError::failed(format!(
                        "The component of layer {id} has no property named {name:?}."
                    )));
                }
            }
        }
        context.edit(|edit| {
            for id in layers {
                edit.bind_component_property(id, self.target, self.property.as_deref());
            }
        });
        Ok(())
    }
}

/// Exposes nested instances' properties.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ComponentPropertyExpose {
    /// Instances nested in a main component. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Whether their properties are offered on the component's instances.
    #[serde(default = "yes")]
    pub exposed: bool,
}

fn yes() -> bool {
    true
}

impl Command for ComponentPropertyExpose {
    type Output = ();
    const ID: &'static str = "component_property.expose";
    const LABEL: &'static str = "Expose nested instance";
    const DESCRIPTION: &'static str = "Offers the properties of instances nested in a main component on the component's instances (or stops, with `exposed: false`). Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = instances(context, &self.layers)?;
        context.edit(|edit| {
            for id in layers {
                edit.set_exposed(id, self.exposed);
            }
        });
        Ok(())
    }
}

/// Sets a property value on instances.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct InstanceSetProperty {
    /// Instances to change. Omit to use the selection. For a property of an
    /// exposed nested instance, pass that nested instance (see
    /// instance.properties).
    #[serde(default)]
    pub layers: Targets,
    /// The property's name.
    pub name: String,
    /// The value, as `{"type": "boolean", "value": true}`, `{"type": "text",
    /// "value": "…"}`, `{"type": "instance_swap", "value": <component id or
    /// null>}` or `{"type": "variant", "value": "Large"}`.
    pub value: PropertyValue,
}

impl Command for InstanceSetProperty {
    type Output = ();
    const ID: &'static str = "instance.set_property";
    const LABEL: &'static str = "Set instance property";
    const DESCRIPTION: &'static str = "Sets a component property's value on instances; every layer bound to it follows (a variant property switches variant). Instances whose component lacks the property, or takes another type, are left alone. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = instances(context, &self.layers)?;
        if let PropertyValue::InstanceSwap(Some(component)) = self.value {
            let ok = context
                .document()
                .node(component)
                .is_some_and(|node| node.kind == NodeKind::Component);
            if !ok {
                return Err(CommandError::failed(format!(
                    "Layer {component} is not a component."
                )));
            }
        }
        let document = context.document();
        let accepted = layers.iter().any(|id| {
            document.component_properties(*id).iter().any(|property| {
                property.name == self.name
                    && std::mem::discriminant(&property.kind.default_value())
                        == std::mem::discriminant(&self.value)
            })
        });
        if !accepted {
            return Err(CommandError::failed(format!(
                "No instance here has a property {:?} taking this type of value. List them with instance.properties.",
                self.name
            )));
        }
        context.edit(|edit| {
            for id in layers {
                edit.set_property_value(id, &self.name, self.value.clone());
            }
        });
        Ok(())
    }
}

/// Resets a property value on instances.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct InstanceResetProperty {
    /// Instances to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The property's name.
    pub name: String,
}

impl Command for InstanceResetProperty {
    type Output = ();
    const ID: &'static str = "instance.reset_property";
    const LABEL: &'static str = "Reset instance property";
    const DESCRIPTION: &'static str =
        "Returns a component property of instances to its default. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = instances(context, &self.layers)?;
        context.edit(|edit| {
            for id in layers {
                edit.reset_property_value(id, &self.name);
            }
        });
        Ok(())
    }
}

/// Lists a component's properties.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ComponentPropertyList {
    /// A component, component set or instance. Omit to use the first
    /// selected layer.
    pub layer: Option<NodeId>,
}

impl Command for ComponentPropertyList {
    type Output = Vec<ComponentProperty>;
    const ID: &'static str = "component_property.list";
    const LABEL: &'static str = "List component properties";
    const DESCRIPTION: &'static str = "Lists the properties a component (or component set, or an instance's component) defines, in order, with their types and defaults (values for variant properties).";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<Vec<ComponentProperty>, CommandError> {
        let layers = context.targets(&Targets(self.layer.map(|layer| vec![layer])))?;
        Ok(context.document().component_properties(layers[0]))
    }
}

/// One property as an instance shows it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct InstancePropertyEntry {
    /// The instance to set the value on: the one asked about, or an exposed
    /// instance nested in it.
    pub instance: NodeId,
    /// The definition.
    #[serde(flatten)]
    pub property: ComponentProperty,
    /// The current value.
    pub value: PropertyValue,
}

impl From<InstanceProperty> for InstancePropertyEntry {
    fn from(entry: InstanceProperty) -> Self {
        Self {
            instance: entry.instance,
            property: entry.property,
            value: entry.value,
        }
    }
}

/// Lists an instance's property values.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct InstancePropertyList {
    /// An instance. Omit to use the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for InstancePropertyList {
    type Output = Vec<InstancePropertyEntry>;
    const ID: &'static str = "instance.properties";
    const LABEL: &'static str = "List instance properties";
    const DESCRIPTION: &'static str = "Lists the component properties of an instance with their current values, followed by those of exposed nested instances; each entry names the instance to pass to instance.set_property.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<Vec<InstancePropertyEntry>, CommandError> {
        let layers = context.targets(&Targets(self.layer.map(|layer| vec![layer])))?;
        Ok(context
            .document()
            .instance_properties(layers[0])
            .into_iter()
            .map(InstancePropertyEntry::from)
            .collect())
    }
}
