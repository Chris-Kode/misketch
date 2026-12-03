//! Prototyping: interactions on layers, scroll behavior, and a page's
//! flows, device and presentation background.

use misketch_core::prototype::{
    Action, Device, Flow, Interaction, Overflow, ScrollPosition, Transition, Trigger,
    device_presets, screen_of,
};
use misketch_core::{Color, Document, NodeId, NodeKind};
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::shared::update_targets;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<PrototypeConnect>();
    registry.add::<InteractionAdd>();
    registry.add::<InteractionSet>();
    registry.add::<InteractionRemove>();
    registry.add::<ScrollBehaviorSet>();
    registry.add::<FlowAdd>();
    registry.add::<FlowRename>();
    registry.add::<FlowRemove>();
    registry.add::<PrototypeSetDevice>();
    registry.add::<PrototypeGet>();
    registry.add::<PrototypeConnections>();
}

/// The trigger grammar, written out for a language model: shorter and
/// clearer than the generated schema of [`Trigger`].
const TRIGGER: &str = "Hover and press undo their action when the pointer leaves or is released. Example: {\"type\": \"after_delay\", \"delay_ms\": 800}.";

/// The transition grammar.
const TRANSITION: &str = "Every part is optional: the default is instant; an animated kind defaults to ease out over 300 ms. `direction` is the way the screen moves. Smart animate morphs layers with the same name between the two frames. Example: {\"kind\": {\"type\": \"push\", \"direction\": \"left\"}, \"easing\": {\"type\": \"ease_out\"}, \"duration_ms\": 300}.";

/// The action grammar.
const ACTION: &str = "Destinations and overlays are top-level frames on the same page; `transition` is optional everywhere; `close_on_click_outside` defaults to true; a set_variable value is one of {\"color\": \"#hex\"}, {\"number\": 1}, {\"string\": \"…\"}, {\"boolean\": true}. Example: {\"type\": \"open_overlay\", \"overlay\": 30, \"position\": {\"type\": \"bottom_center\"}, \"background\": \"#00000066\"}.";

/// A union branch: an object whose `type` is `tag`, with `fields`
/// (required ones listed in `required`) and nothing else.
fn variant(tag: &str, fields: &[(&str, Value)], required: &[&str]) -> Value {
    let mut properties = serde_json::Map::new();
    properties.insert("type".into(), json!({ "const": tag }));
    for (name, schema) in fields {
        properties.insert((*name).into(), schema.clone());
    }
    let mut branch = json!({ "properties": properties, "additionalProperties": false });
    if !required.is_empty() {
        branch["required"] = json!(required);
    }
    branch
}

/// One branch for every tag that carries no fields.
fn plain(tags: &[&str]) -> Vec<Value> {
    vec![json!({ "properties": { "type": { "enum": tags } }, "additionalProperties": false })]
}

/// Declares a schema once in `$defs` under `name`, described by
/// `description`, and returns a reference to it.
fn define(
    generator: &mut SchemaGenerator,
    name: &'static str,
    description: &str,
    schema: Value,
) -> Value {
    let mut schema = schema;
    if let Some(object) = schema.as_object_mut() {
        object.insert("description".into(), json!(description));
    }
    let definitions = generator.definitions_mut();
    definitions.entry(name.to_owned()).or_insert(schema);
    json!({ "$ref": format!("#/$defs/{name}") })
}

fn integer() -> Value {
    json!({ "type": "integer", "minimum": 0 })
}

fn transition_ref(generator: &mut SchemaGenerator) -> Value {
    let direction = json!({ "enum": ["left", "right", "up", "down"] });
    let mut kinds = plain(&["instant", "dissolve", "smart_animate"]);
    kinds.push(json!({
        "properties": {
            "type": { "enum": ["move_in", "move_out", "push", "slide_in", "slide_out"] },
            "direction": direction
        },
        "required": ["direction"],
        "additionalProperties": false
    }));
    let mut easings = plain(&[
        "linear",
        "ease_in",
        "ease_out",
        "ease_in_out",
        "ease_in_back",
        "ease_out_back",
        "ease_in_out_back",
    ]);
    let number = json!({ "type": "number" });
    easings.push(variant(
        "custom_bezier",
        &[
            ("x1", number.clone()),
            ("y1", number.clone()),
            ("x2", number.clone()),
            ("y2", number),
        ],
        &["x1", "y1", "x2", "y2"],
    ));
    define(
        generator,
        "Transition",
        TRANSITION,
        json!({
            "type": "object",
            "properties": {
                "kind": { "oneOf": kinds },
                "easing": { "oneOf": easings },
                "duration_ms": integer()
            },
            "additionalProperties": false
        }),
    )
}

fn trigger_ref(generator: &mut SchemaGenerator) -> Value {
    let mut triggers = plain(&[
        "click",
        "hover",
        "press",
        "drag",
        "mouse_enter",
        "mouse_leave",
    ]);
    triggers.push(variant(
        "after_delay",
        &[("delay_ms", integer())],
        &["delay_ms"],
    ));
    triggers.push(variant(
        "key_press",
        &[("key", json!({ "type": "string" }))],
        &["key"],
    ));
    define(
        generator,
        "Trigger",
        TRIGGER,
        json!({ "type": "object", "oneOf": triggers }),
    )
}

fn action_ref(generator: &mut SchemaGenerator) -> Value {
    let transition = transition_ref(generator);
    let id = integer();
    let mut positions = plain(&[
        "center",
        "top_center",
        "top_left",
        "top_right",
        "bottom_center",
        "bottom_left",
        "bottom_right",
    ]);
    let number = json!({ "type": "number" });
    positions.push(variant(
        "manual",
        &[("x", number.clone()), ("y", number)],
        &["x", "y"],
    ));
    let value = json!({
        "type": "object",
        "properties": {
            "color": { "type": "string" },
            "number": { "type": "number" },
            "string": { "type": "string" },
            "boolean": { "type": "boolean" },
            "alias": integer()
        },
        "minProperties": 1,
        "maxProperties": 1,
        "additionalProperties": false
    });
    let actions = vec![
        variant(
            "navigate",
            &[
                ("destination", id.clone()),
                ("transition", transition.clone()),
            ],
            &["destination"],
        ),
        variant(
            "open_overlay",
            &[
                ("overlay", id.clone()),
                ("position", json!({ "oneOf": positions })),
                ("close_on_click_outside", json!({ "type": "boolean" })),
                ("background", json!({ "type": "string" })),
                ("transition", transition.clone()),
            ],
            &["overlay"],
        ),
        variant(
            "swap_overlay",
            &[("overlay", id.clone()), ("transition", transition.clone())],
            &["overlay"],
        ),
        variant(
            "scroll_to",
            &[("layer", id.clone()), ("transition", transition.clone())],
            &["layer"],
        ),
        variant(
            "open_link",
            &[("url", json!({ "type": "string" }))],
            &["url"],
        ),
        variant(
            "set_variable",
            &[("variable", id.clone()), ("value", value)],
            &["variable", "value"],
        ),
        change_to(transition),
    ];
    let mut actions = actions;
    actions.extend(plain(&["close_overlay", "back"]));
    define(
        generator,
        "Action",
        ACTION,
        json!({ "type": "object", "oneOf": actions }),
    )
}

/// The change-to branch: a variant id and an optional transition.
fn change_to(transition: Value) -> Value {
    variant(
        "change_to",
        &[("variant", integer()), ("transition", transition)],
        &["variant"],
    )
}

fn nullable(reference: Value) -> Schema {
    Schema::try_from(json!({ "anyOf": [reference, { "type": "null" }] }))
        .expect("an object is a schema")
}

fn optional_trigger_schema(generator: &mut SchemaGenerator) -> Schema {
    nullable(trigger_ref(generator))
}

fn action_schema(generator: &mut SchemaGenerator) -> Schema {
    Schema::try_from(json!({ "allOf": [action_ref(generator)] })).expect("an object is a schema")
}

fn optional_action_schema(generator: &mut SchemaGenerator) -> Schema {
    nullable(action_ref(generator))
}

fn optional_transition_schema(generator: &mut SchemaGenerator) -> Schema {
    nullable(transition_ref(generator))
}

/// Checks that `action` on layer `source` points at things that exist and
/// fit: screens on the same page for navigation and overlays, a variant of
/// the instance's own set for change to, an existing variable.
fn check_action(document: &Document, source: NodeId, action: &Action) -> Result<(), CommandError> {
    let page = document.page_of(source);
    let screen = |id: NodeId, role: &str| {
        if screen_of(document, id) != Some(id) {
            return Err(CommandError::failed(format!(
                "Layer {id} is not a top-level frame, so it cannot be the {role}. Pick a frame placed directly on the page."
            )));
        }
        if document.page_of(id) != page {
            return Err(CommandError::failed(format!(
                "Frame {id} is on another page. Prototypes connect frames on the same page."
            )));
        }
        Ok(())
    };
    match action {
        Action::Navigate { destination, .. } => screen(*destination, "destination"),
        Action::OpenOverlay { overlay, .. } | Action::SwapOverlay { overlay, .. } => {
            screen(*overlay, "overlay")
        }
        Action::ScrollTo { layer, .. } => {
            if screen_of(document, *layer).is_none() {
                return Err(CommandError::failed(format!(
                    "Layer {layer} is not inside a frame on a page, so there is nothing to scroll to. Pick a layer inside a frame."
                )));
            }
            Ok(())
        }
        Action::ChangeTo { variant, .. } => {
            let instance = document.instance_of(source).ok_or_else(|| {
                CommandError::failed(format!(
                    "Layer {source} is not part of an instance, so it has no variant to change. Use it on an instance of a component set."
                ))
            })?;
            let set_of = |component: NodeId| {
                document.parent(component).filter(|parent| {
                    document
                        .node(*parent)
                        .is_some_and(|node| node.kind == NodeKind::ComponentSet)
                })
            };
            let current = document.node(instance).and_then(|node| node.component);
            match (current.and_then(set_of), set_of(*variant)) {
                (Some(a), Some(b)) if a == b => Ok(()),
                _ => Err(CommandError::failed(format!(
                    "Component {variant} is not a variant in the same set as instance {instance}. Pick a variant from component.list."
                ))),
            }
        }
        Action::SetVariable { variable, .. } => {
            if document.library().variable(*variable).is_none() {
                return Err(CommandError::failed(format!(
                    "Variable {variable} does not exist. Read variable.list for ids."
                )));
            }
            Ok(())
        }
        Action::OpenLink { url } if url.trim().is_empty() => Err(CommandError::failed(
            "The link is empty. Give a web address such as https://example.com.",
        )),
        Action::OpenLink { .. } | Action::CloseOverlay | Action::Back => Ok(()),
    }
}

/// Checks `action` against every layer in `layers`.
fn check_for_all(
    context: &Context,
    layers: &[NodeId],
    action: &Action,
) -> Result<(), CommandError> {
    layers
        .iter()
        .try_for_each(|layer| check_action(context.document(), *layer, action))
}

/// Connects a layer to a frame.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct PrototypeConnect {
    /// The layer that is clicked (or otherwise triggers the interaction).
    pub source: NodeId,
    /// A top-level frame to navigate to, or a layer of the same screen to
    /// scroll to.
    pub destination: NodeId,
    /// What sets it off. Defaults to a click.
    #[serde(default)]
    #[schemars(schema_with = "optional_trigger_schema")]
    pub trigger: Option<Trigger>,
    /// How the change looks. Defaults to instant.
    #[serde(default)]
    #[schemars(schema_with = "optional_transition_schema")]
    pub transition: Option<Transition>,
}

impl Command for PrototypeConnect {
    type Output = ();
    const ID: &'static str = "prototype.connect";
    const LABEL: &'static str = "Connect";
    const DESCRIPTION: &'static str = "Connects a layer to a destination, as dragging a prototype connection does: a top-level frame becomes a navigate action, a layer in the same screen a scroll-to action. It replaces the layer's interaction with the same trigger. Use interaction.add for overlays, back, links, variables and variants. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let document = context.document();
        let transition = self.transition.unwrap_or_default();
        let action = if screen_of(document, self.destination) == Some(self.destination) {
            Action::Navigate {
                destination: self.destination,
                transition,
            }
        } else {
            Action::ScrollTo {
                layer: self.destination,
                transition,
            }
        };
        if !document.contains(self.source) {
            return Err(CommandError::failed(format!(
                "Layer {} does not exist. Read the page with layer.tree for current ids.",
                self.source
            )));
        }
        check_action(document, self.source, &action)?;
        let interaction = Interaction {
            trigger: self.trigger.unwrap_or(Trigger::Click),
            action,
        };
        context.edit(|edit| {
            edit.update(self.source, |node| {
                match node
                    .interactions
                    .iter_mut()
                    .find(|existing| existing.trigger == interaction.trigger)
                {
                    Some(existing) => *existing = interaction,
                    None => node.interactions.push(interaction),
                }
            })
        });
        Ok(())
    }
}

/// Adds an interaction to layers.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct InteractionAdd {
    /// Layers to add it to. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// What sets it off. Defaults to a click.
    #[serde(default)]
    #[schemars(schema_with = "optional_trigger_schema")]
    pub trigger: Option<Trigger>,
    /// What happens, with its transition.
    #[schemars(schema_with = "action_schema")]
    pub action: Action,
}

impl Command for InteractionAdd {
    type Output = ();
    const ID: &'static str = "interaction.add";
    const LABEL: &'static str = "Add interaction";
    const DESCRIPTION: &'static str = "Adds an interaction (a trigger such as click, hover or after delay, and an action such as navigate, open overlay, back, scroll to, open link, set variable or change to a variant, with a transition) to layers. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        check_for_all(context, &layers, &self.action)?;
        let interaction = Interaction {
            trigger: self.trigger.unwrap_or(Trigger::Click),
            action: self.action,
        };
        update_targets(context, &Targets(Some(layers)), |node| {
            node.interactions.push(interaction.clone())
        })?;
        Ok(())
    }
}

/// Changes an interaction.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct InteractionSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the interaction in the layer's list, from 0.
    pub index: usize,
    /// The new trigger. Omit to keep.
    #[serde(default)]
    #[schemars(schema_with = "optional_trigger_schema")]
    pub trigger: Option<Trigger>,
    /// The new action, with its transition. Omit to keep.
    #[serde(default)]
    #[schemars(schema_with = "optional_action_schema")]
    pub action: Option<Action>,
}

impl Command for InteractionSet {
    type Output = ();
    const ID: &'static str = "interaction.set";
    const LABEL: &'static str = "Edit interaction";
    const DESCRIPTION: &'static str = "Replaces the trigger and/or the action of one interaction of layers, by its position in the list (layer.get shows `interactions`); layers with fewer interactions are skipped. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        if let Some(action) = &self.action {
            check_for_all(context, &layers, action)?;
        }
        update_targets(context, &Targets(Some(layers)), |node| {
            if let Some(interaction) = node.interactions.get_mut(self.index) {
                if let Some(trigger) = &self.trigger {
                    interaction.trigger = trigger.clone();
                }
                if let Some(action) = &self.action {
                    interaction.action = action.clone();
                }
            }
        })?;
        Ok(())
    }
}

/// Removes interactions.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct InteractionRemove {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the interaction to remove, from 0. Omit to remove all of
    /// the layers' interactions.
    pub index: Option<usize>,
}

impl Command for InteractionRemove {
    type Output = ();
    const ID: &'static str = "interaction.remove";
    const LABEL: &'static str = "Remove interaction";
    const DESCRIPTION: &'static str =
        "Removes one interaction of layers by position, or all of them. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| match self.index {
            Some(index) if index < node.interactions.len() => {
                node.interactions.remove(index);
            }
            Some(_) => {}
            None => node.interactions.clear(),
        })?;
        Ok(())
    }
}

/// Sets how frames and layers scroll.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ScrollBehaviorSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Frames only: which way content larger than the frame scrolls:
    /// `none`, `vertical`, `horizontal` or `both`. Omit to keep.
    pub overflow: Option<Overflow>,
    /// How the layer moves when its frame scrolls: `scrolls`, `fixed` (stays
    /// put, drawn on top) or `sticky` (stops at the top edge). Omit to keep.
    pub position: Option<ScrollPosition>,
}

impl Command for ScrollBehaviorSet {
    type Output = ();
    const ID: &'static str = "scroll_behavior.set";
    const LABEL: &'static str = "Set scroll behavior";
    const DESCRIPTION: &'static str = "Sets a frame's overflow scrolling and/or how layers move when their frame scrolls in a prototype (also settable with layer.set `overflow` and `scroll_position`). Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| {
            if let Some(overflow) = self.overflow {
                node.overflow = overflow;
            }
            if let Some(position) = self.position {
                node.scroll_position = position;
            }
        })?;
        Ok(())
    }
}

/// The page a screen is on, after checking it is a top-level frame.
fn page_of_screen(context: &Context, start: NodeId) -> Result<NodeId, CommandError> {
    let document = context.document();
    if screen_of(document, start) != Some(start) {
        return Err(CommandError::failed(format!(
            "Layer {start} is not a top-level frame. A flow starts on a frame placed directly on the page."
        )));
    }
    document
        .page_of(start)
        .ok_or_else(|| CommandError::failed(format!("Frame {start} is not on a page.")))
}

/// Changes the prototype settings of `page`.
fn update_settings(
    context: &mut Context,
    page: NodeId,
    change: impl FnOnce(&mut misketch_core::prototype::PrototypeSettings),
) {
    context.edit(|edit| edit.update(page, |node| change(&mut node.prototype)));
}

/// Adds a flow starting point.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct FlowAdd {
    /// The top-level frame the flow starts on.
    pub start: NodeId,
    /// The flow's name. Defaults to `Flow 1`, `Flow 2`, …
    pub name: Option<String>,
}

impl Command for FlowAdd {
    type Output = ();
    const ID: &'static str = "flow.add";
    const LABEL: &'static str = "Add flow starting point";
    const DESCRIPTION: &'static str = "Makes a top-level frame the starting point of a named flow on its page; a frame starts at most one flow. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_of_screen(context, self.start)?;
        let flows = &context
            .document()
            .node(page)
            .expect("page exists")
            .prototype
            .flows;
        if flows.iter().any(|flow| flow.start == self.start) {
            return Err(CommandError::failed(format!(
                "Frame {} already starts a flow. Rename it with flow.rename.",
                self.start
            )));
        }
        let name = self
            .name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("Flow {}", flows.len() + 1));
        update_settings(context, page, |settings| {
            settings.flows.push(Flow {
                name,
                start: self.start,
            })
        });
        Ok(())
    }
}

/// Renames a flow.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct FlowRename {
    /// The frame the flow starts on.
    pub start: NodeId,
    /// The new name.
    pub name: String,
}

impl Command for FlowRename {
    type Output = ();
    const ID: &'static str = "flow.rename";
    const LABEL: &'static str = "Rename flow";
    const DESCRIPTION: &'static str = "Renames the flow that starts on a frame. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_with_flow(context, self.start)?;
        update_settings(context, page, |settings| {
            for flow in &mut settings.flows {
                if flow.start == self.start {
                    flow.name = self.name.clone();
                }
            }
        });
        Ok(())
    }
}

/// The page holding the flow that starts on `start`.
fn page_with_flow(context: &Context, start: NodeId) -> Result<NodeId, CommandError> {
    let document = context.document();
    document
        .pages()
        .iter()
        .copied()
        .find(|page| {
            document
                .node(*page)
                .is_some_and(|node| node.prototype.flows.iter().any(|flow| flow.start == start))
        })
        .ok_or_else(|| {
            CommandError::failed(format!(
                "No flow starts on frame {start}. Read prototype.get for the flows."
            ))
        })
}

/// Removes a flow starting point.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct FlowRemove {
    /// The frame the flow starts on.
    pub start: NodeId,
}

impl Command for FlowRemove {
    type Output = ();
    const ID: &'static str = "flow.remove";
    const LABEL: &'static str = "Remove flow starting point";
    const DESCRIPTION: &'static str = "Removes the flow that starts on a frame; the frame and its connections stay. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_with_flow(context, self.start)?;
        update_settings(context, page, |settings| {
            settings.flows.retain(|flow| flow.start != self.start)
        });
        Ok(())
    }
}

/// A device: a preset id, `none`, or a custom size.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DeviceInput {
    /// A preset: `iphone_16`, `iphone_16_pro_max`, `iphone_se`,
    /// `android_compact`, `android_medium`, `ipad`, `macbook_air` or
    /// `desktop`; or `none` to show each frame at its own size.
    Preset(String),
    /// A custom screen: `{"name": "Kiosk", "width": 1080, "height": 1920}`.
    Custom(Device),
}

/// Sets the presentation device and background.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypeSetDevice {
    /// The page. Defaults to the current page.
    pub page: Option<NodeId>,
    /// The device. Omit to keep.
    pub device: Option<DeviceInput>,
    /// The color around the screen while presenting, as hex, or `page` to
    /// use the page's canvas color. Omit to keep.
    pub background: Option<String>,
}

impl Command for PrototypeSetDevice {
    type Output = ();
    const ID: &'static str = "prototype.set_device";
    const LABEL: &'static str = "Set prototype device";
    const DESCRIPTION: &'static str = "Sets the device a page's prototype is presented on (a preset, a custom size or none) and/or the background around it. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_argument(context, self.page)?;
        let device = match self.device {
            None => None,
            Some(DeviceInput::Preset(preset)) if preset == "none" => Some(None),
            Some(DeviceInput::Preset(preset)) => {
                let found = device_presets()
                    .iter()
                    .find(|candidate| candidate.id == preset)
                    .ok_or_else(|| {
                        let ids: Vec<&str> = device_presets().iter().map(|preset| preset.id).collect();
                        CommandError::failed(format!(
                            "There is no device `{preset}`. Use one of {}, `none`, or a custom size.",
                            ids.join(", ")
                        ))
                    })?;
                Some(Some(found.device()))
            }
            Some(DeviceInput::Custom(device)) if device.width >= 1.0 && device.height >= 1.0 => {
                Some(Some(device))
            }
            Some(DeviceInput::Custom(_)) => {
                return Err(CommandError::failed(
                    "A device needs a width and height of at least 1 pixel.",
                ));
            }
        };
        let background = match self.background.as_deref() {
            None => None,
            Some("page") => Some(None),
            Some(hex) => Some(Some(Color::from_hex(hex).ok_or_else(|| {
                CommandError::failed(format!(
                    "`{hex}` is not a color. Use #RRGGBB, or `page` for the canvas color."
                ))
            })?)),
        };
        update_settings(context, page, |settings| {
            if let Some(device) = device {
                settings.device = device;
            }
            if let Some(background) = background {
                settings.background = background;
            }
        });
        Ok(())
    }
}

/// `page` if it is a page, else the actor's current page.
fn page_argument(context: &Context, page: Option<NodeId>) -> Result<NodeId, CommandError> {
    let Some(page) = page else {
        return Ok(context.actor().page);
    };
    match context.document().node(page) {
        Some(node) if node.kind == NodeKind::Page => Ok(page),
        _ => Err(CommandError::failed(format!(
            "Layer {page} is not a page. Read page.list for page ids."
        ))),
    }
}

/// A flow as listed by [`PrototypeGet`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FlowInfo {
    /// The flow's name.
    pub name: String,
    /// The frame it starts on.
    pub start: NodeId,
    /// That frame's name.
    pub start_name: String,
}

/// A page's prototype settings as read by [`PrototypeGet`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PrototypeInfo {
    /// The flows, in order.
    pub flows: Vec<FlowInfo>,
    /// The device, if one is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<Device>,
    /// The presentation background, if not the page's canvas color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
}

/// Reads a page's prototype settings.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypeGet {
    /// The page. Defaults to the current page.
    pub page: Option<NodeId>,
}

impl Command for PrototypeGet {
    type Output = PrototypeInfo;
    const ID: &'static str = "prototype.get";
    const LABEL: &'static str = "Show prototype settings";
    const DESCRIPTION: &'static str = "Reads a page's prototype settings. Returns its flows in order (name, starting frame id and that frame's name), the device (name, width, height) if set, and the presentation background if set.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<PrototypeInfo, CommandError> {
        let page = page_argument(context, self.page)?;
        let document = context.document();
        let settings = &document.node(page).expect("page exists").prototype;
        let flows = settings
            .flows
            .iter()
            .filter_map(|flow| {
                Some(FlowInfo {
                    name: flow.name.clone(),
                    start: flow.start,
                    start_name: document.node(flow.start)?.name.clone(),
                })
            })
            .collect();
        Ok(PrototypeInfo {
            flows,
            device: settings.device.clone(),
            background: settings.background,
        })
    }
}

/// A connection as listed by [`PrototypeConnections`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Connection {
    /// The layer with the interaction.
    pub source: NodeId,
    /// Its name.
    pub source_name: String,
    /// The top-level frame it is on.
    pub screen: NodeId,
    /// The interaction's position in the source's list.
    pub index: usize,
    /// What sets it off.
    pub trigger: Trigger,
    /// The action's type, such as `navigate` or `open_overlay`.
    pub action: String,
    /// The frame or layer it leads to; absent for back, close overlay,
    /// links and variables.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<NodeId>,
}

/// Lists a page's connections.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypeConnections {
    /// The page. Defaults to the current page.
    pub page: Option<NodeId>,
}

impl Command for PrototypeConnections {
    type Output = Vec<Connection>;
    const ID: &'static str = "prototype.connections";
    const LABEL: &'static str = "Show connections";
    const DESCRIPTION: &'static str = "Lists every interaction on a page, for drawing connections. Returns each one's source layer and name, its screen, its position in the source's list, the trigger, the action type and the target frame or layer (targets that no longer exist are left out).";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Connection>, CommandError> {
        let page = page_argument(context, self.page)?;
        let document = context.document();
        let mut connections = Vec::new();
        for source in document.descendants(page) {
            let node = document.node(source).expect("descendants exist");
            for (index, interaction) in node.interactions.iter().enumerate() {
                let target = interaction.action.target();
                if target.is_some_and(|target| !document.contains(target)) {
                    continue;
                }
                let action = serde_json::to_value(&interaction.action)
                    .ok()
                    .and_then(|value| value["type"].as_str().map(str::to_owned))
                    .unwrap_or_default();
                connections.push(Connection {
                    source,
                    source_name: node.name.clone(),
                    screen: screen_of(document, source).unwrap_or(source),
                    index,
                    trigger: interaction.trigger.clone(),
                    action,
                    target,
                });
            }
        }
        Ok(connections)
    }
}
