//! The editor's command set as MCP tools for an agent actor, with its cursor
//! travelling to each change before it happens.

mod client_runs;
mod schema;
mod travel;

use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use base64::Engine;
use misketch_editor::{ActorId, ActorKind, CommandInfo, CommandKind, Editor};
use serde_json::{Value, json};

use crate::tools::{Tool, ToolHost, ToolOutput};
use client_runs::ClientRuns;
use travel::Target;

/// Commands offered as tools of their own: what nearly every request uses.
/// Every other command is reached through `run_commands`, and described by
/// `describe_commands`.
///
/// Measured with Claude Code 2.1.333: one tool per command adds about 31,000
/// tokens to every request (Claude Code loads MCP tools upfront because
/// misketch leaves out its tool search), and with tool search the model
/// built screens one element at a time; this set adds about 10,000 tokens,
/// cached, and the model builds a screen with one `layer_create` call.
const FEATURED: &[&str] = &[
    "document.summary",
    "layer.tree",
    "layer.get",
    "layer.find",
    "canvas.screenshot",
    "layer.create",
    "layer.set",
    "layer.delete",
    "text.set_characters",
    // What the file already has, so Claude reuses it as a designer would.
    "component.list",
    "style.list",
    "variable.list",
    "component.create",
    "instance.create",
    // Prototyping: connect screens, then click through and look.
    "prototype.connect",
    "interaction.add",
    "flow.add",
    "prototype.play",
    "prototype.click",
    "prototype.screenshot",
    // Answering where a person asked: an @mention in a comment.
    "comment.reply",
];

/// A batch that names or creates more layers than this travels once to the
/// whole group instead of to each command's target (DESIGN.md §9).
const BATCH_TRAVEL_LIMIT: usize = 20;

/// The agent's name in the file (DESIGN.md §10).
const AGENT_NAME: &str = "Claude";

const RUN_COMMANDS: &str = "run_commands";
const DESCRIBE_COMMANDS: &str = "describe_commands";

/// How tool calls reach the editor, which lives on another thread (the
/// application's UI thread) or behind a lock (headless use). Handles are
/// cheap to clone; clones reach the same editor.
pub trait EditorAccess: Clone + Send + Sync + 'static {
    /// Runs `work` with the editor, waiting for its result. Returns `None`
    /// if the editor is gone (the project was closed).
    fn call<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Editor) -> R + Send + 'static,
    ) -> Option<R>;
}

impl EditorAccess for Arc<Mutex<Editor>> {
    fn call<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Editor) -> R + Send + 'static,
    ) -> Option<R> {
        let mut editor = self.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(work(&mut editor))
    }
}

/// A [`ToolHost`] that runs the editor's commands as Claude, an agent actor
/// that joins the file on the first call (or [`EditorTools::join`]).
///
/// Every command is reachable, under its id with `.` written `_`
/// (`fill.set` is `fill_set`): the ones nearly every request needs are
/// tools of their own, the rest run through `run_commands`, a batch that
/// also saves round trips, and `describe_commands` gives their arguments.
/// Before an edit, the actor's cursor moves to where it will land and the
/// call waits 120–240 ms so the person sees it arrive; the edit itself runs
/// as one atomic command, so the person's own work interleaves safely.
///
/// Edits made while Claude has no run open (a client such as Claude Code in a
/// terminal, through `misketch mcp`) are grouped into a run named after the
/// client, which ends after a few quiet seconds, so they can be reverted as
/// one step.
pub struct EditorTools<A> {
    access: A,
    actor: Mutex<Option<ActorId>>,
    catalog: OnceLock<&'static [CommandInfo]>,
    client_runs: ClientRuns,
}

impl<A: EditorAccess> EditorTools<A> {
    /// Tools that act on the editor behind `access`. Nobody joins the file
    /// until the first tool call or [`EditorTools::join`].
    pub fn new(access: A) -> Self {
        Self {
            access,
            actor: Mutex::new(None),
            catalog: OnceLock::new(),
            client_runs: ClientRuns::default(),
        }
    }

    /// Claude's actor in the file, joining it first if Claude has not yet.
    /// Every later call returns the same actor. `None` if the editor is
    /// gone.
    pub fn join(&self) -> Option<ActorId> {
        let mut actor = self
            .actor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if actor.is_none() {
            *actor = self
                .access
                .call(|editor| editor.join(ActorKind::Agent, AGENT_NAME));
        }
        *actor
    }

    fn catalog(&self) -> &'static [CommandInfo] {
        self.catalog.get_or_init(|| {
            self.access
                .call(|editor| editor.commands())
                .unwrap_or_default()
        })
    }

    fn command(&self, id_or_name: &str) -> Option<&'static CommandInfo> {
        self.catalog()
            .iter()
            .find(|info| info.id == id_or_name || info.id.replace('.', "_") == id_or_name)
    }

    /// Runs one command, travelling to its target first unless `travel` is
    /// `None`.
    fn run(
        &self,
        info: &'static CommandInfo,
        arguments: Value,
        travel: Option<Target>,
    ) -> Result<Value, String> {
        if let Some(target) = travel {
            self.travel_to(target);
        }
        let closed = || "The file was closed. Nothing ran.".to_owned();
        let actor = self.join().ok_or_else(closed)?;
        if info.kind == CommandKind::Edit {
            self.client_runs.note_edit(&self.access, actor);
        }
        self.access
            .call(move |editor| editor.run_json(actor, info.id, arguments))
            .ok_or_else(closed)?
            .map_err(|error| error.to_string())
    }

    /// Where an edit will land, if it is an edit and that can be told.
    fn target(&self, info: &'static CommandInfo, arguments: &Value) -> Option<Target> {
        if info.kind != CommandKind::Edit {
            return None;
        }
        let actor = self.join()?;
        let arguments = arguments.clone();
        self.access
            .call(move |editor| travel::target(editor, actor, &info.arguments, &arguments))
            .flatten()
    }

    fn travel_to(&self, target: Target) {
        let Some(actor) = self.join() else { return };
        let wait = self
            .access
            .call(move |editor| travel::move_cursor(editor, actor, target.bounds))
            .unwrap_or_default();
        // Waiting here, on the tool call's own thread, keeps the editor and
        // the person's work free meanwhile.
        if wait > Duration::ZERO {
            thread::sleep(wait);
        }
    }

    fn call_command(&self, info: &'static CommandInfo, arguments: Value) -> ToolOutput {
        let travel = self.target(info, &arguments);
        match self.run(info, arguments, travel) {
            Ok(result) => {
                let mut output = Output::default();
                output.add(info, result);
                output.finish()
            }
            Err(message) => ToolOutput::error(message),
        }
    }

    fn run_commands(&self, arguments: &Value) -> ToolOutput {
        let Some(steps) = arguments.get("commands").and_then(Value::as_array) else {
            return ToolOutput::error(
                "Give `commands`: a list of {\"command\": id, \"arguments\": {...}}.",
            );
        };
        let mut planned = Vec::with_capacity(steps.len());
        for (index, step) in steps.iter().enumerate() {
            let id = step
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some(info) = self.command(id) else {
                return ToolOutput::error(format!(
                    "Command {} (`{id}`) does not exist; nothing ran. Call describe_commands for the list.",
                    index + 1
                ));
            };
            let arguments = step.get("arguments").cloned().unwrap_or(Value::Null);
            let target = self.target(info, &arguments);
            planned.push((info, arguments, target));
        }

        // Many small edits read as one: the cursor goes to the whole group
        // once instead of darting between them.
        let layers: usize = planned
            .iter()
            .filter_map(|(_, _, target)| *target)
            .map(|t| t.layer_count)
            .sum();
        let travel_once = layers > BATCH_TRAVEL_LIMIT;
        if travel_once {
            let bounds = travel::union(
                planned
                    .iter()
                    .filter_map(|(_, _, target)| target.map(|t| t.bounds)),
            );
            if let Some(bounds) = bounds {
                self.travel_to(Target {
                    bounds,
                    layer_count: layers,
                });
            }
        }

        let mut output = Output::default();
        let total = planned.len();
        for (index, (info, arguments, target)) in planned.into_iter().enumerate() {
            let travel = if travel_once { None } else { target };
            match self.run(info, arguments, travel) {
                Ok(result) => output.add(info, result),
                Err(message) => {
                    return output.fail(format!(
                        "Command {} of {total} (`{}`) failed: {message} Commands before it ran and stay applied; none after it ran.",
                        index + 1,
                        info.id
                    ));
                }
            }
        }
        output.finish()
    }

    fn describe_commands(&self, arguments: &Value) -> ToolOutput {
        let ids: Vec<&str> = arguments
            .get("commands")
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            // Grouped by category so families (auto layout, components,
            // styles, variables) read as one block.
            let mut groups: Vec<(String, Vec<String>)> = Vec::new();
            for info in self
                .catalog()
                .iter()
                .filter(|info| info.kind != CommandKind::Host)
            {
                let category = serde_json::to_value(info.category)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default();
                let line = format!("{}: {}", info.id, first_sentence(info.description));
                match groups.iter_mut().find(|(name, _)| *name == category) {
                    Some((_, lines)) => lines.push(line),
                    None => groups.push((category, vec![line])),
                }
            }
            let text: Vec<String> = groups
                .into_iter()
                .map(|(category, lines)| format!("[{category}]\n{}", lines.join("\n")))
                .collect();
            return ToolOutput::text(text.join("\n\n"));
        }
        let mut described = serde_json::Map::new();
        for id in ids {
            let Some(info) = self.command(id) else {
                return ToolOutput::error(format!(
                    "There is no command `{id}`. Call describe_commands without ids for the list."
                ));
            };
            described.insert(
                info.id.to_owned(),
                json!({ "description": info.description, "arguments": schema::compact(&info.arguments) }),
            );
        }
        ToolOutput::text(Value::Object(described).to_string())
    }
}

impl<A: EditorAccess> ToolHost for EditorTools<A> {
    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> = self
            .catalog()
            .iter()
            .filter(|info| FEATURED.contains(&info.id))
            .map(|info| {
                let tool = Tool::new(
                    info.id.replace('.', "_"),
                    info.description,
                    schema::compact(&info.arguments),
                );
                if info.kind == CommandKind::Query {
                    tool.read_only()
                } else {
                    tool
                }
            })
            .collect();
        tools.push(Tool::new(
            RUN_COMMANDS,
            "Runs any misketch commands in order in one call and returns each result; stops at the first failure \
             (earlier commands stay applied). Use it for several edits at once and for every command without a tool \
             of its own (alignment, auto layout, effects, pages, undo, …). Each step is {\"command\": id such as \
             \"auto_layout.add\", \"arguments\": {...}}; call describe_commands for ids, and for the arguments of a command before you first use it.",
            json!({
                "type": "object",
                "properties": {
                    "commands": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "command": { "type": "string", "description": "A command id, such as `layer.align`." },
                                "arguments": { "type": "object", "description": "The command's arguments; omit for none." }
                            },
                            "required": ["command"]
                        }
                    }
                },
                "required": ["commands"]
            }),
        ));
        tools.push(
            Tool::new(
                DESCRIBE_COMMANDS,
                "Without `commands`: lists every misketch command id with what it does. With `commands`: returns \
                 those commands' full descriptions and argument schemas, to use with run_commands.",
                json!({
                    "type": "object",
                    "properties": {
                        "commands": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Command ids to describe, such as [\"auto_layout.set\", \"effect.add\"]."
                        }
                    }
                }),
            )
            .read_only(),
        );
        tools
    }

    fn connected(&self, client: &str) {
        self.client_runs.set_client(client);
    }

    fn call(&self, name: &str, arguments: Value) -> ToolOutput {
        match name {
            RUN_COMMANDS => self.run_commands(&arguments),
            DESCRIBE_COMMANDS => self.describe_commands(&arguments),
            name => match self.command(name) {
                Some(info) => self.call_command(info, arguments),
                None => ToolOutput::error(format!(
                    "There is no tool `{name}`. Run other commands with run_commands; describe_commands lists them."
                )),
            },
        }
    }
}

/// Collects command results into compact text, with screenshots as image
/// blocks the model can see.
#[derive(Default)]
struct Output {
    results: Vec<Value>,
    images: Vec<Vec<u8>>,
}

impl Output {
    fn add(&mut self, info: &CommandInfo, mut result: Value) {
        if let Some(png) = result
            .as_object_mut()
            .and_then(|object| object.remove("png_base64"))
            .and_then(|png| {
                base64::engine::general_purpose::STANDARD
                    .decode(png.as_str()?)
                    .ok()
            })
        {
            self.images.push(png);
        }
        self.results
            .push(json!({ "command": info.id, "result": result }));
    }

    fn text(&self) -> String {
        match self.results.as_slice() {
            [single] => match &single["result"] {
                Value::Null => "Done.".to_owned(),
                result => result.to_string(),
            },
            results => Value::Array(results.to_vec()).to_string(),
        }
    }

    fn finish(self) -> ToolOutput {
        let text = self.text();
        self.images
            .into_iter()
            .fold(ToolOutput::text(text), |output, png| {
                output.with_image(png, "image/png")
            })
    }

    fn fail(self, message: String) -> ToolOutput {
        let mut output = if self.results.is_empty() {
            ToolOutput::error(message)
        } else {
            ToolOutput::error(format!("{message}\nResults so far: {}", self.text()))
        };
        for png in self.images {
            output = output.with_image(png, "image/png");
        }
        output
    }
}

fn first_sentence(text: &str) -> &str {
    match text.find(". ") {
        Some(end) => &text[..=end],
        None => text,
    }
}
