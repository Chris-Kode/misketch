//! Components, variants and instances.

use kurbo::Point;
use misketch_core::{NodeId, NodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::shared::{CreatedLayer, container, default_center};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets, describe};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ComponentCreate>();
    registry.add::<ComponentCombineVariants>();
    registry.add::<ComponentSetDescription>();
    registry.add::<InstanceCreate>();
    registry.add::<InstanceDetach>();
    registry.add::<InstanceResetOverrides>();
    registry.add::<InstanceSwap>();
    registry.add::<InstanceSetVariant>();
    registry.add::<ComponentGoToMain>();
    registry.add::<ComponentList>();
    registry.add::<ComponentInstances>();
}

/// The component `id`, checked.
///
/// # Errors
///
/// Fails if `id` is not a component.
fn component(context: &Context, id: NodeId) -> Result<NodeId, CommandError> {
    match context.document().node(id) {
        Some(node) if node.kind == NodeKind::Component => Ok(id),
        _ => Err(CommandError::failed(format!(
            "Layer {id} is not a component. List components with component.list."
        ))),
    }
}

/// The targets that are instance roots.
///
/// # Errors
///
/// Fails if none of the targets is an instance.
fn instances(context: &Context, targets: &Targets) -> Result<Vec<NodeId>, CommandError> {
    let layers = context.targets(targets)?;
    let document = context.document();
    let instances: Vec<NodeId> = layers
        .into_iter()
        .filter(|id| {
            document
                .node(*id)
                .is_some_and(|node| node.kind == NodeKind::Instance)
        })
        .collect();
    if instances.is_empty() {
        return Err(CommandError::failed(
            "None of these layers is an instance. Select instances or pass their ids.",
        ));
    }
    Ok(instances)
}

/// Makes a component.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ComponentCreate {
    /// Layers to make into a component. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for ComponentCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "component.create";
    const LABEL: &'static str = "Create component";
    const DESCRIPTION: &'static str = "Makes a main component from layers: a single frame becomes the component itself, anything else is wrapped in a new component. Selects and returns the component.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [crate::Shortcut] = &[crate::Shortcut::new("cmd-alt-k")];

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let layers = context.targets(&self.layers)?;
        let id = context.edit(|edit| edit.create_component(&layers)).ok_or_else(|| {
            CommandError::failed(
                "These layers cannot become a component: they must share a parent and not be inside an instance or another component.",
            )
        })?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}

/// Combines components as variants.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ComponentCombineVariants {
    /// Sibling components to combine. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for ComponentCombineVariants {
    type Output = CreatedLayer;
    const ID: &'static str = "component.combine_variants";
    const LABEL: &'static str = "Combine as variants";
    const DESCRIPTION: &'static str = "Puts sibling components into a component set whose variants they become. Name the components `Property=Value, Other=Value` (layer.rename) to give them variant properties. Selects and returns the set.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let layers = context.targets(&self.layers)?;
        let id = context
            .edit(|edit| edit.combine_as_variants(&layers))
            .ok_or_else(|| {
                CommandError::failed("Select at least one component to combine as variants.")
            })?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}

/// Documents a component.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ComponentSetDescription {
    /// Components to document. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The documentation shown wherever the component is used.
    pub description: String,
}

impl Command for ComponentSetDescription {
    type Output = ();
    const ID: &'static str = "component.set_description";
    const LABEL: &'static str = "Describe component";
    const DESCRIPTION: &'static str = "Sets the documentation of components, shown in the assets panel and wherever they are used. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let components: Vec<NodeId> = layers
            .into_iter()
            .filter(|id| {
                document.node(*id).is_some_and(|node| {
                    matches!(node.kind, NodeKind::Component | NodeKind::ComponentSet)
                })
            })
            .collect();
        if components.is_empty() {
            return Err(CommandError::failed(
                "None of these layers is a component. Select components or pass their ids.",
            ));
        }
        context.edit(|edit| {
            for id in components {
                edit.update(id, |node| node.description.clone_from(&self.description));
            }
        });
        Ok(())
    }
}

/// Places an instance of a component.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct InstanceCreate {
    /// The component (a variant for component sets) to place. With
    /// `library`, a component, variant or component set of that library
    /// (from library.assets; a set places its first variant).
    pub component: NodeId,
    /// A linked library (from library.list) whose component to place: it
    /// is copied into this file first and follows the library's updates.
    pub library: Option<misketch_core::LinkedLibraryId>,
    /// The frame, group, section or page to place it in. Defaults to the
    /// current page.
    pub parent: Option<NodeId>,
    /// Position among the parent's children, 0 being the bottom. Defaults
    /// to the top.
    pub index: Option<usize>,
    /// X in the parent's coordinates. Omit `x` and `y` to center the
    /// instance in the view (or in the parent container).
    pub x: Option<f64>,
    /// Y in the parent's coordinates.
    pub y: Option<f64>,
}

impl Command for InstanceCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "instance.create";
    const LABEL: &'static str = "Create instance";
    const DESCRIPTION: &'static str = "Places an instance of a component (which follows the component's changes) in a container, and selects it. With `library`, places a linked library's component. Returns its id.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let parent = container(context, self.parent)?;
        let main = match self.library {
            Some(library) => {
                super::linked_library::import_component(context, library, self.component)?
            }
            None => component(context, self.component)?,
        };
        let center = default_center(context, parent);
        let index = self.index.unwrap_or(usize::MAX);
        let id = context
            .edit(|edit| {
                let id = edit.create_instance(main, parent, index)?;
                let size = edit.node(id)?.size;
                let position = match (self.x, self.y) {
                    (None, None) => Point::new(
                        (center.x - size.width / 2.0).round(),
                        (center.y - size.height / 2.0).round(),
                    ),
                    (x, y) => Point::new(x.unwrap_or_default(), y.unwrap_or_default()),
                };
                edit.update(id, |node| node.set_position(position));
                Some(id)
            })
            .ok_or_else(|| {
                CommandError::failed(
                    "The instance cannot go there: not inside another instance, and not inside the component itself.",
                )
            })?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}

/// Detaches instances.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct InstanceDetach {
    /// Instances to detach. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for InstanceDetach {
    type Output = ();
    const ID: &'static str = "instance.detach";
    const LABEL: &'static str = "Detach instance";
    const DESCRIPTION: &'static str = "Turns instances into ordinary frames with the same content, no longer following their main component (nested instances stay instances). Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [crate::Shortcut] = &[crate::Shortcut::new("cmd-alt-b")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let instances = instances(context, &self.layers)?;
        context.edit(|edit| {
            for id in instances {
                edit.detach_instance(id);
            }
        });
        Ok(())
    }
}

/// Resets overrides.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct InstanceResetOverrides {
    /// Instance layers to reset (an instance or a layer inside one). Omit to
    /// use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Reset only this property, such as `fills` or `text`. Omit to reset
    /// every override of the layers and the layers inside them.
    pub property: Option<String>,
}

impl Command for InstanceResetOverrides {
    type Output = ();
    const ID: &'static str = "instance.reset_overrides";
    const LABEL: &'static str = "Reset overrides";
    const DESCRIPTION: &'static str = "Clears overrides of instance layers so they show their main component's values again: all of them, or one property. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        context.edit(|edit| {
            for id in layers {
                match &self.property {
                    Some(property) => edit.reset_override(id, property),
                    None => edit.reset_overrides(id),
                }
            }
        });
        Ok(())
    }
}

/// Swaps instances to another component.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct InstanceSwap {
    /// Instances to swap. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The component they should follow instead.
    pub component: NodeId,
}

impl Command for InstanceSwap {
    type Output = ();
    const ID: &'static str = "instance.swap";
    const LABEL: &'static str = "Swap instance";
    const DESCRIPTION: &'static str = "Makes instances follow another component, keeping their position and the overrides that still match a layer of the same name and kind. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let main = component(context, self.component)?;
        let instances = instances(context, &self.layers)?;
        context.edit(|edit| {
            for id in instances {
                edit.swap_component(id, main);
            }
        });
        Ok(())
    }
}

/// Switches variant.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct InstanceSetVariant {
    /// Instances of variants to switch. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The variant property, such as `State`.
    pub property: String,
    /// Its new value, such as `Hover`.
    pub value: String,
}

impl Command for InstanceSetVariant {
    type Output = ();
    const ID: &'static str = "instance.set_variant";
    const LABEL: &'static str = "Set variant";
    const DESCRIPTION: &'static str = "Switches instances to the variant of their component set whose properties match theirs except `property`, which becomes `value`. Instances without such a variant are left alone. Returns nothing.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let instances = instances(context, &self.layers)?;
        context.edit(|edit| {
            for id in instances {
                edit.set_variant(id, &self.property, &self.value);
            }
        });
        Ok(())
    }
}

/// Selects the main component.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ComponentGoToMain {
    /// An instance, or a layer inside one. Omit to use the first selected
    /// layer.
    pub layer: Option<NodeId>,
}

impl Command for ComponentGoToMain {
    type Output = CreatedLayer;
    const ID: &'static str = "component.go_to_main";
    const LABEL: &'static str = "Go to main component";
    const DESCRIPTION: &'static str = "Selects the main component of an instance, switching to its page. Returns the component's id.";
    const CATEGORY: Category = Category::Component;
    const KIND: CommandKind = CommandKind::View;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let layers = context.targets(&Targets(self.layer.map(|layer| vec![layer])))?;
        let document = context.document();
        let main = document
            .main_component(layers[0])
            .filter(|main| document.contains(*main))
            .ok_or_else(|| {
                CommandError::failed(
                    "This layer is not in an instance, or its main component was deleted.",
                )
            })?;
        let bounds = document.world_bounds(main);
        context.select([main]);
        let actor = context.actor_mut();
        actor.viewport = actor.viewport.framing(bounds, 1.0);
        actor.following = None;
        Ok(CreatedLayer { id: main })
    }
}

/// Lists components.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ComponentList {
    /// Only components whose name contains this, ignoring case.
    pub name: Option<String>,
}

impl Command for ComponentList {
    type Output = Value;
    const ID: &'static str = "component.list";
    const LABEL: &'static str = "List components";
    const DESCRIPTION: &'static str = "Lists the file's main components, as the assets panel shows them. Returns each component's id, name, description, page, component set, variant properties and instance count, and `library` for copies of a linked library's components (place those with instance.create).";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let document = context.document();
        let filter = self.name.map(|name| name.to_lowercase());
        let list: Vec<Value> = document
            .descendants(document.root())
            .filter_map(|id| {
                let node = document.node(id)?;
                if node.kind != NodeKind::Component {
                    return None;
                }
                if filter
                    .as_ref()
                    .is_some_and(|filter| !node.name.to_lowercase().contains(filter))
                {
                    return None;
                }
                let set = node.parent().filter(|parent| {
                    document
                        .node(*parent)
                        .is_some_and(|parent| parent.kind == NodeKind::ComponentSet)
                });
                let mut entry = json!({
                    "id": id,
                    "name": node.name,
                    "page": document.page_of(id),
                    "instances": document.instances_of(id).len(),
                });
                let object = entry.as_object_mut()?;
                if !node.description.is_empty() {
                    object.insert("description".into(), json!(node.description));
                }
                if let Some(key) = node.library_key {
                    object.insert("library".into(), json!(key.library));
                }
                if let Some(set) = set {
                    object.insert("set".into(), json!(set));
                    object.insert("set_name".into(), json!(document.node(set)?.name));
                    object.insert("variant".into(), json!(document.variant_properties(id)));
                }
                Some(entry)
            })
            .collect();
        Ok(Value::Array(list))
    }
}

/// Lists a component's instances.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ComponentInstances {
    /// The main component.
    pub component: NodeId,
}

impl Command for ComponentInstances {
    type Output = Vec<Value>;
    const ID: &'static str = "component.instances";
    const LABEL: &'static str = "List instances";
    const DESCRIPTION: &'static str = "Lists every instance of a component. Returns each instance's id, kind, name, box and page.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Value>, CommandError> {
        let main = component(context, self.component)?;
        let document = context.document();
        let instances = document.instances_of(main);
        let list = instances
            .iter()
            .filter_map(|id| {
                let mut brief = describe::brief(document, *id)?;
                brief
                    .as_object_mut()?
                    .insert("page".into(), json!(document.page_of(*id)));
                Some(brief)
            })
            .collect();
        context.note_read(instances);
        Ok(list)
    }
}
