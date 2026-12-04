//! What a tool call does, in words: the activity words of DESIGN.md §7.3
//! for the agent's name tag and its thread (`reading Header`, `creating 12
//! layers`, `working`), and the label of each step of a run (§8, *Steps
//! line*), which names the tools those words leave out.

use misketch_core::NodeId;
use misketch_editor::{CommandInfo, CommandKind, Editor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{DESCRIBE_COMMANDS, RUN_COMMANDS};
use crate::mcp_config::MISKETCH_SERVER;

/// Argument fields that name existing layers a command acts on.
const LAYER_FIELDS: &[&str] = &["layers", "layer", "ids", "target", "page"];

/// Commands that add layers to the file.
const CREATING: &[&str] = &[
    "layer.create",
    "layer.duplicate",
    "layer.group",
    "layer.frame",
    "layer.compose",
    "layer.flatten",
    "frame.create",
    "rectangle.create",
    "ellipse.create",
    "line.create",
    "arrow.create",
    "polygon.create",
    "star.create",
    "text.create",
    "vector.create",
    "section.create",
    "boolean.create",
    "image.create",
    "image.import",
    "image.place",
    "import.svg",
    "import.web",
    "component.create",
    "component.combine_variants",
    "instance.create",
    "page.create",
    "page.duplicate",
    "clipboard.paste",
    "clipboard.paste_in_place",
    "clipboard.paste_over_selection",
    "library.import",
];

/// Commands that rename a layer.
const RENAMING: &[&str] = &["layer.rename", "page.rename"];

/// Commands that move layers, or change their order.
const MOVING: &[&str] = &[
    "layer.move",
    "layer.move_into",
    "layer.nudge",
    "layer.align",
    "layer.distribute",
    "layer.tidy_up",
    "layer.set_position",
    "layer.bring_forward",
    "layer.bring_to_front",
    "layer.send_backward",
    "layer.send_to_back",
    "page.move",
    "grid.place",
];

/// Commands that change layers' size.
const RESIZING: &[&str] = &[
    "layer.resize",
    "layer.scale",
    "layer.set_bounds",
    "sizing.set",
];

/// Commands that delete layers.
const DELETING: &[&str] = &["layer.delete", "page.delete", "clipboard.cut"];

/// Command families that change how layers look.
const STYLING_FAMILIES: &[&str] = &["fill", "stroke", "effect", "style"];

/// Single commands that change how layers look.
const STYLING: &[&str] = &[
    "opacity.set",
    "blend_mode.set",
    "corner_radius.set",
    "text.set_style",
    "text.set_align",
    "clipboard.paste_properties",
];

/// `layer.set` properties that change how a layer looks.
const STYLE_PROPERTIES: &[&str] = &[
    "opacity",
    "blend_mode",
    "fills",
    "strokes",
    "stroke",
    "corner_radius",
    "corner_smoothing",
    "effects",
    "font_family",
    "font_style",
    "font_weight",
    "font_size",
    "line_height",
    "letter_spacing",
    "paragraph_spacing",
    "text_case",
    "text_decoration",
    "text_align",
    "text_vertical_align",
];

/// What a tool call is doing, as DESIGN.md §7.3's activity words: one of
/// `reading`, `creating`, `renaming`, `moving`, `resizing`, `styling`,
/// `deleting` or `editing`, followed by the layer's name for one layer or
/// `N layers` for more (`reading Header`, `creating 12 layers`). A command
/// with no layer target reads `editing` (`reading` for one that only looks);
/// work outside the file (Claude Code's own tools: files, the web; other
/// MCP servers) reads `working`.
///
/// `name` and `input` are the tool's full name and arguments as
/// [`crate::Event::ToolStarted`] reports them; layer names are read from
/// `editor`. A `run_commands` batch reads as one action over all its layers
/// when its steps share a word, and as `editing` with them otherwise. Never
/// empty.
pub fn describe_tool_call(editor: &Editor, name: &str, input: &Value) -> String {
    let Some(tool) = name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .and_then(|(server, tool)| (server == MISKETCH_SERVER).then_some(tool))
    else {
        return WORKING.to_owned();
    };
    let action = match tool {
        DESCRIBE_COMMANDS => return WORKING.to_owned(),
        RUN_COMMANDS => batch(editor, input),
        tool => match command(editor, tool) {
            Some(info) => Action::of(info, input),
            None => return WORKING.to_owned(),
        },
    };
    action.describe(editor)
}

const WORKING: &str = "working";

/// The words while Claude writes a new tree of `layers` layers.
pub(super) fn describe_draft(layers: usize) -> String {
    match layers {
        1 => "drafting 1 layer".to_owned(),
        layers => format!("drafting {layers} layers"),
    }
}

/// Most characters of a step label's argument.
const ARGUMENT_CHARS: usize = 60;

/// Where a tool comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSource {
    /// misketch's own commands.
    Misketch,
    /// Another MCP server, by name.
    Server(String),
    /// A tool of Claude Code's own: files, the web, the shell.
    ClaudeCode,
}

/// Where a tool call's tool comes from, and the call's label as a step of a
/// run: the activity words for misketch's tools ([`describe_tool_call`]),
/// `<server> · <tool>` for another MCP server's, and for Claude Code's own
/// the tool's name and main argument (`WebSearch "grid systems"`, `Read
/// tokens.json`). `name` and `input` are as [`crate::Event::ToolStarted`]
/// reports them.
pub fn describe_step(editor: &Editor, name: &str, input: &Value) -> (ToolSource, String) {
    match name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    {
        Some((MISKETCH_SERVER, _)) => (
            ToolSource::Misketch,
            describe_tool_call(editor, name, input),
        ),
        Some((server, tool)) => (
            ToolSource::Server(server.to_owned()),
            format!("{server} · {tool}"),
        ),
        None => {
            let label = match main_argument(name, input) {
                Some(argument) => format!("{name} {argument}"),
                None => name.to_owned(),
            };
            (ToolSource::ClaudeCode, label)
        }
    }
}

/// The argument that says what a call of Claude Code's tool `name` is about,
/// as its label shows it.
fn main_argument(name: &str, input: &Value) -> Option<String> {
    let text = |field: &str| {
        input
            .get(field)
            .and_then(Value::as_str)
            .and_then(|value| value.lines().next())
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let quoted = |value: &str| format!("\"{}\"", cut(value));
    let file = |value: &str| {
        let name = std::path::Path::new(value).file_name();
        cut(&name.map_or_else(|| value.into(), |name| name.to_string_lossy()))
    };
    match name {
        "WebSearch" | "ToolSearch" => text("query").map(quoted),
        "Grep" | "Glob" => text("pattern").map(quoted),
        "Read" | "Write" | "Edit" => text("file_path").map(file),
        "NotebookEdit" => text("notebook_path").map(file),
        "WebFetch" => text("url").map(cut),
        "Bash" => text("command").map(cut),
        "Task" | "Agent" => text("description").map(cut),
        "Skill" => text("skill").map(cut),
        _ => None,
    }
}

fn cut(argument: &str) -> String {
    match argument.char_indices().nth(ARGUMENT_CHARS) {
        Some((end, _)) => format!("{}…", &argument[..end]),
        None => argument.to_owned(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    Reading,
    Creating,
    Renaming,
    Moving,
    Resizing,
    Styling,
    Deleting,
    Editing,
}

impl Verb {
    fn word(self) -> &'static str {
        match self {
            Verb::Reading => "reading",
            Verb::Creating => "creating",
            Verb::Renaming => "renaming",
            Verb::Moving => "moving",
            Verb::Resizing => "resizing",
            Verb::Styling => "styling",
            Verb::Deleting => "deleting",
            Verb::Editing => "editing",
        }
    }

    fn of(info: &CommandInfo, arguments: &Value) -> Verb {
        let id = info.id;
        let family = id.split('.').next().unwrap_or_default();
        match info.kind {
            CommandKind::Query | CommandKind::View => return Verb::Reading,
            CommandKind::Comment | CommandKind::Host => return Verb::Editing,
            CommandKind::Edit => {}
        }
        if id == "layer.set" {
            return layer_set_verb(arguments);
        }
        if CREATING.contains(&id) {
            Verb::Creating
        } else if RENAMING.contains(&id) {
            Verb::Renaming
        } else if MOVING.contains(&id) {
            Verb::Moving
        } else if RESIZING.contains(&id) {
            Verb::Resizing
        } else if DELETING.contains(&id) {
            Verb::Deleting
        } else if STYLING.contains(&id) || STYLING_FAMILIES.contains(&family) {
            Verb::Styling
        } else {
            Verb::Editing
        }
    }
}

/// `layer.set` by the properties it sets: only the name is renaming, only
/// the position moving, size (with or without position) resizing, only
/// looks styling; a mix is editing.
fn layer_set_verb(arguments: &Value) -> Verb {
    let empty = Map::new();
    let properties: Vec<&str> = arguments
        .as_object()
        .unwrap_or(&empty)
        .keys()
        .map(String::as_str)
        .filter(|key| *key != "layers")
        .collect();
    let only = |allowed: &[&str]| {
        !properties.is_empty() && properties.iter().all(|key| allowed.contains(key))
    };
    let sizes = properties
        .iter()
        .any(|key| matches!(*key, "width" | "height"));
    if only(&["name"]) {
        Verb::Renaming
    } else if only(&["x", "y"]) {
        Verb::Moving
    } else if sizes && only(&["x", "y", "width", "height"]) {
        Verb::Resizing
    } else if only(STYLE_PROPERTIES) {
        Verb::Styling
    } else {
        Verb::Editing
    }
}

/// What the verb acts on.
#[derive(Clone, Debug, PartialEq)]
enum Object {
    /// Nothing that can be named.
    Nothing,
    /// Existing layers.
    Layers(Vec<NodeId>),
    /// One new layer, by the name it is given.
    New(String),
    /// New layers, counted.
    Count(usize),
}

#[derive(Clone, Debug, PartialEq)]
struct Action {
    verb: Verb,
    object: Object,
}

impl Action {
    fn of(info: &CommandInfo, arguments: &Value) -> Action {
        let verb = Verb::of(info, arguments);
        let layers = named_layers(arguments);
        let object = if verb == Verb::Creating && info.id == "layer.create" {
            match single_name(arguments) {
                Some(name) => Object::New(name),
                None => Object::Count(created(arguments)),
            }
        } else if verb == Verb::Creating && layers.is_empty() {
            match arguments.get("name").and_then(Value::as_str) {
                Some(name) if !name.is_empty() => Object::New(name.to_owned()),
                _ => Object::Count(1),
            }
        } else if layers.is_empty() {
            Object::Nothing
        } else {
            Object::Layers(layers)
        };
        Action { verb, object }
    }

    /// Several actions as one: their verb if they share it, `editing`
    /// otherwise, over all their layers.
    fn merge(actions: Vec<Action>) -> Action {
        let Some(first) = actions.first() else {
            return Action {
                verb: Verb::Editing,
                object: Object::Nothing,
            };
        };
        if actions.len() == 1 {
            return first.clone();
        }
        let shared = actions.iter().all(|action| action.verb == first.verb);
        let verb = if shared { first.verb } else { Verb::Editing };
        let mut layers: Vec<NodeId> = Vec::new();
        let mut new = 0;
        for action in &actions {
            match &action.object {
                Object::Layers(ids) => {
                    for id in ids {
                        if !layers.contains(id) {
                            layers.push(*id);
                        }
                    }
                }
                Object::New(_) => new += 1,
                Object::Count(count) => new += count,
                Object::Nothing => {}
            }
        }
        let object = match (verb, new, layers.is_empty()) {
            (Verb::Creating, new, _) if new > 0 => Object::Count(new),
            (_, _, false) => Object::Layers(layers),
            _ => Object::Nothing,
        };
        Action { verb, object }
    }

    fn describe(&self, editor: &Editor) -> String {
        let word = self.verb.word();
        let object = match &self.object {
            Object::Nothing => None,
            Object::Layers(layers) => Some(layer_phrase(editor, layers)),
            Object::New(name) => Some(name.clone()),
            Object::Count(count) => Some(count_of_layers(*count)),
        };
        match object {
            Some(object) => format!("{word} {object}"),
            // Only reading names no target and still says what it does.
            None if self.verb == Verb::Reading => word.to_owned(),
            None => Verb::Editing.word().to_owned(),
        }
    }
}

/// A `run_commands` batch as one action.
fn batch(editor: &Editor, input: &Value) -> Action {
    let actions = input
        .get("commands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|step| {
            let id = step.get("command").and_then(Value::as_str)?;
            let arguments = step.get("arguments").cloned().unwrap_or(Value::Null);
            Some(Action::of(command(editor, id)?, &arguments))
        })
        .collect();
    Action::merge(actions)
}

/// One layer by name, or several by count.
fn layer_phrase(editor: &Editor, layers: &[NodeId]) -> String {
    match layers {
        [single] => editor
            .document()
            .node(*single)
            .map(|node| node.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| count_of_layers(1)),
        layers => count_of_layers(layers.len()),
    }
}

fn count_of_layers(count: usize) -> String {
    match count {
        1 => "1 layer".to_owned(),
        count => format!("{count} layers"),
    }
}

/// The existing layers a command's arguments name.
fn named_layers(arguments: &Value) -> Vec<NodeId> {
    let mut ids = Vec::new();
    for field in LAYER_FIELDS {
        collect_ids(arguments.get(*field), &mut ids);
    }
    ids.dedup();
    ids
}

fn collect_ids(value: Option<&Value>, ids: &mut Vec<NodeId>) {
    match value {
        Some(Value::Number(number)) => ids.extend(number.as_u64().map(NodeId)),
        Some(Value::Array(items)) => items.iter().for_each(|item| collect_ids(Some(item), ids)),
        _ => {}
    }
}

/// The name of the one layer `layer.create` arguments make, when they make
/// exactly one and name it.
fn single_name(arguments: &Value) -> Option<String> {
    if created(arguments) != 1 {
        return None;
    }
    arguments
        .get("layers")
        .and_then(Value::as_array)
        .and_then(|specs| specs.first())
        .and_then(|spec| spec.get("name"))
        .or_else(|| arguments.get("name"))
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// How many layers `layer.create` arguments make, children included.
fn created(arguments: &Value) -> usize {
    fn count(spec: &Value) -> usize {
        1 + spec
            .get("children")
            .and_then(Value::as_array)
            .map_or(0, |children| children.iter().map(count).sum())
    }
    match arguments.get("layers").and_then(Value::as_array) {
        Some(specs) => specs.iter().map(count).sum(),
        None => 1,
    }
}

fn command(editor: &Editor, id_or_tool: &str) -> Option<&'static CommandInfo> {
    super::find_command(editor.commands(), id_or_tool)
}
