//! What a tool call does, as a short phrase for the activity line of the
//! thread that made it: `reading Header`, `creating 12 layers`.

use misketch_core::NodeId;
use misketch_editor::{CommandInfo, CommandKind, Editor};
use serde_json::Value;

use super::{DESCRIBE_COMMANDS, RUN_COMMANDS};
use crate::mcp_config::MISKETCH_SERVER;

/// Argument fields that name existing layers a command acts on.
const LAYER_FIELDS: &[&str] = &["layers", "layer", "ids", "target"];

/// Verbs whose last consonant doubles before `-ing` (`set`, `setting`).
const DOUBLING_VERBS: &[&str] = &[
    "set", "cut", "get", "run", "put", "stop", "drop", "wrap", "snap", "flip", "pin", "step",
    "swap", "clip", "quit", "plan", "drag", "trim", "tap",
];

/// What a tool call is doing, as a short lowercase phrase in the
/// interface's voice for a thread's activity line: `reading Header`,
/// `reading 12 layers`, `creating 12 layers`, `editing Card`, `taking a
/// screenshot`, `searching the web`, `reading brief.pdf`.
///
/// `name` and `input` are the tool's full name and arguments as
/// [`crate::Event::ToolStarted`] reports them. misketch's own tools are
/// described from the command they run, with layer names read from
/// `editor` (a batch through `run_commands` by its count and kind, such as
/// `renaming 5 layers` or `running 8 commands`); Claude Code's built-in
/// tools and other MCP servers' tools get a phrase of their own (`using
/// figma`). Never empty: an unknown tool reads `working`.
pub fn describe_tool_call(editor: &Editor, name: &str, input: &Value) -> String {
    let Some(rest) = name.strip_prefix("mcp__") else {
        return describe_built_in(name, input);
    };
    let (server, tool) = rest.split_once("__").unwrap_or((rest, ""));
    if server != MISKETCH_SERVER {
        return format!("using {}", server.replace(['_', '-'], " "));
    }
    match tool {
        DESCRIBE_COMMANDS => "looking up commands".to_owned(),
        RUN_COMMANDS => describe_batch(editor, input),
        tool => match command(editor, tool) {
            Some(info) => describe_command(editor, info, input),
            None => "working".to_owned(),
        },
    }
}

fn describe_built_in(name: &str, input: &Value) -> String {
    let field = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
    match name {
        "Read" => match file_name(field("file_path")) {
            "" => "reading a file".to_owned(),
            file => format!("reading {file}"),
        },
        "Glob" | "Grep" => "searching files".to_owned(),
        "WebSearch" => "searching the web".to_owned(),
        "WebFetch" => match host(field("url")) {
            "" => "reading a web page".to_owned(),
            host => format!("reading {host}"),
        },
        _ => "working".to_owned(),
    }
}

/// A `run_commands` batch: one step reads as that step, steps of one
/// command as that command over all their layers, others by their count.
fn describe_batch(editor: &Editor, input: &Value) -> String {
    let steps: Vec<(&'static CommandInfo, Value)> = input
        .get("commands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|step| {
            let id = step.get("command").and_then(Value::as_str)?;
            let arguments = step.get("arguments").cloned().unwrap_or(Value::Null);
            Some((command(editor, id)?, arguments))
        })
        .collect();
    let Some((first, _)) = steps.first() else {
        return "running commands".to_owned();
    };
    if steps.len() == 1 {
        return describe_command(editor, first, &steps[0].1);
    }
    if steps.iter().any(|(info, _)| info.id != first.id) {
        return format!("running {} commands", steps.len());
    }
    if first.id == "layer.create" {
        let count: usize = steps.iter().map(|(_, arguments)| created(arguments)).sum();
        return format!("creating {}", count_of_layers(count));
    }
    let mut layers: Vec<NodeId> = Vec::new();
    for (_, arguments) in &steps {
        for id in named_layers(arguments) {
            if !layers.contains(&id) {
                layers.push(id);
            }
        }
    }
    match layers.as_slice() {
        [] => format!("running {} commands", steps.len()),
        layers => act_on(first, &layer_phrase(editor, layers)),
    }
}

fn describe_command(editor: &Editor, info: &CommandInfo, arguments: &Value) -> String {
    let layers = named_layers(arguments);
    let target = (!layers.is_empty()).then(|| layer_phrase(editor, &layers));
    match (info.id, target) {
        ("canvas.screenshot" | "prototype.screenshot", _) => "taking a screenshot".to_owned(),
        ("document.summary", _) => "reading the file".to_owned(),
        ("layer.find", _) => "searching layers".to_owned(),
        ("comment.reply", _) => "replying to a comment".to_owned(),
        ("comment.create", _) => "adding a comment".to_owned(),
        ("prototype.play", _) => "playing the prototype".to_owned(),
        ("prototype.click", _) => "clicking through the prototype".to_owned(),
        ("layer.create", _) => {
            let single = arguments
                .get("layers")
                .and_then(Value::as_array)
                .filter(|specs| specs.len() == 1 && created(arguments) == 1)
                .and_then(|specs| specs[0].get("name"))
                .or_else(|| arguments.get("name"))
                .and_then(Value::as_str);
            match single {
                Some(name) => format!("creating {name}"),
                None => format!("creating {}", count_of_layers(created(arguments))),
            }
        }
        ("layer.set", Some(target)) => format!("editing {target}"),
        ("layer.set", None) => "editing the selection".to_owned(),
        ("layer.tree", None) => "reading the layer tree".to_owned(),
        (_, Some(target)) if info.kind == CommandKind::Query => format!("reading {target}"),
        ("layer.get", None) => "reading the selection".to_owned(),
        (_, Some(target)) => act_on(info, &target),
        (_, None) => gerund(info.label),
    }
}

/// The command's label as acting on `target`: `renaming Card` (`Rename
/// layer`), `deleting 3 layers` (`Delete`), `setting fills on Card`.
fn act_on(info: &CommandInfo, target: &str) -> String {
    let doing = gerund(info.label);
    if !doing.contains(' ') {
        return format!("{doing} {target}");
    }
    let (verb, object) = doing.rsplit_once(' ').unwrap_or((&doing, ""));
    match object {
        "layer" | "layers" | "selection" => format!("{verb} {target}"),
        _ => format!("{doing} on {target}"),
    }
}

/// A sentence-case label as a lowercase activity: `Set fills` becomes
/// `setting fills`, `Show/hide` becomes `showing/hiding`.
fn gerund(label: &str) -> String {
    let (verb, rest) = label.split_once(' ').unwrap_or((label, ""));
    let verb = verb
        .split('/')
        .map(|verb| ing(&verb.to_lowercase()))
        .collect::<Vec<_>>()
        .join("/");
    if rest.is_empty() {
        verb
    } else {
        format!("{verb} {rest}")
    }
}

fn ing(verb: &str) -> String {
    if DOUBLING_VERBS.contains(&verb) {
        let last = verb.chars().last().unwrap_or_default();
        return format!("{verb}{last}ing");
    }
    match verb.strip_suffix('e') {
        Some(stem) if !verb.ends_with("ee") && !stem.is_empty() => format!("{stem}ing"),
        _ => format!("{verb}ing"),
    }
}

/// One layer by name, or several by count.
fn layer_phrase(editor: &Editor, layers: &[NodeId]) -> String {
    match layers {
        [single] => editor
            .document()
            .node(*single)
            .map(|node| node.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "a layer".to_owned()),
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
    editor
        .commands()
        .iter()
        .find(|info| info.id == id_or_tool || info.id.replace('.', "_") == id_or_tool)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn host(url: &str) -> &str {
    let without_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = without_scheme.split(['/', '?', '#']).next().unwrap_or("");
    host.strip_prefix("www.").unwrap_or(host)
}
