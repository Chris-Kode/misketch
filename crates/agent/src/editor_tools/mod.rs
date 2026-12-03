//! The editor's command set as MCP tools for an agent actor, with its cursor
//! travelling to each change before it happens, and trees of layers built
//! where the person can watch.

mod activity;
mod build;
mod drafts;
mod partial;
mod presence;
mod schema;
mod travel;

use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use base64::Engine;
use misketch_editor::commands::LayerCreate;
use misketch_editor::{ActorId, CommandInfo, CommandKind, Editor, RunId};
use serde_json::{Value, json};

use crate::claude::ToolDraft;
use crate::mcp_config::MISKETCH_SERVER;
use crate::tools::{Tool, ToolHost, ToolOutput};
use activity::describe_draft;
pub use activity::{ToolSource, describe_step, describe_tool_call};
use build::Build;
use drafts::Drafts;
pub use presence::RunEnd;
use presence::{FILE_CLOSED, OutsideRuns, Presence, RUN_OVER};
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
];

/// A batch that names or creates more layers than this travels once to the
/// whole group instead of to each command's target (DESIGN.md §9).
const BATCH_TRAVEL_LIMIT: usize = 20;

/// The command whose trees are built a layer at a time.
const LAYER_CREATE: &str = "layer.create";

const RUN_COMMANDS: &str = "run_commands";
const DESCRIBE_COMMANDS: &str = "describe_commands";

/// A command's tool name: its id with `.` written `_` (`fill.set` is
/// `fill_set`).
fn tool_name(id: &str) -> String {
    id.replace('.', "_")
}

/// The command `id_or_tool` names in `catalog`, by its id or its tool name.
fn find_command(catalog: &'static [CommandInfo], id_or_tool: &str) -> Option<&'static CommandInfo> {
    catalog
        .iter()
        .find(|info| info.id == id_or_tool || tool_name(info.id) == id_or_tool)
}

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

/// A [`ToolHost`] that runs the editor's commands as one agent actor named
/// Claude, and keeps that actor in the file only while it works. One
/// instance serves one conversation (a thread); several can work on the
/// same editor at once, each with its own actor, cursor and runs.
///
/// Every command is reachable, under its id with `.` written `_`
/// (`fill.set` is `fill_set`): the ones nearly every request needs are
/// tools of their own, the rest run through `run_commands`, a batch that
/// also saves round trips, and `describe_commands` gives their arguments.
/// Before an edit, the actor's cursor moves to where it will land and the
/// call waits 120–240 ms so the person sees it arrive; the edit itself runs
/// as one atomic command, so the person's own work interleaves safely.
///
/// There are two kinds, by who decides when work starts and ends:
///
/// - [`EditorTools::for_requests`]: the host opens a run for each request.
///   [`EditorTools::begin_run`] brings the actor in where the person is
///   looking; [`EditorTools::end_run`] closes the run, and after the
///   finished tag has shown for 4 s the actor leaves on its own, unless the
///   run ended with a question. A tool call outside a run (one still on its
///   way when the run was stopped) is refused and changes nothing.
/// - [`EditorTools::for_clients`]: an external client such as Claude Code
///   in a terminal, through `misketch mcp`. A tool call brings the actor
///   in; its edits are grouped into a run named after the client, which
///   ends after 8 quiet seconds; 4 s after its last call or run, the actor
///   leaves.
///
/// Either way [`EditorTools::leave`], or dropping the tools, takes the
/// actor out at once.
///
/// History entries and runs outlive the actor: they keep its name, and its
/// runs can still be reverted.
///
/// Methods that answer ([`EditorTools::begin_run`] and tool calls) wait for
/// the editor; call them off the editor's thread. The others only queue
/// work and return at once.
pub struct EditorTools<A> {
    access: A,
    catalog: OnceLock<&'static [CommandInfo]>,
    presence: Arc<Presence>,
    drafts: Drafts,
}

impl<A: EditorAccess> EditorTools<A> {
    /// Tools for a conversation the host drives, such as a thread: they
    /// act on the editor behind `access` only inside a run opened with
    /// [`EditorTools::begin_run`]. Nobody joins the file until a run begins.
    pub fn for_requests(access: A) -> Self {
        Self::with(access, OutsideRuns::Refused)
    }

    /// Tools for external MCP clients, which call them whenever they like:
    /// each call brings the actor into the file behind `access`, and edits
    /// are grouped into runs named after the client. Nobody joins the file
    /// until a tool is called.
    pub fn for_clients(access: A) -> Self {
        Self::with(access, OutsideRuns::ClientRuns)
    }

    fn with(access: A, outside_runs: OutsideRuns) -> Self {
        let presence = Arc::new(Presence::start(access.clone(), outside_runs));
        Self {
            drafts: Drafts::start(access.clone(), presence.clone()),
            presence,
            access,
            catalog: OnceLock::new(),
        }
    }

    /// Starts work on `request`, which heads the run's group in history:
    /// joins the file if the actor is not there (or stays, cancelling a
    /// pending leave), moves to the page and view the person is looking at,
    /// and opens a run that ends any run the actor had open. Returns the
    /// actor (to follow it or tell it apart from other threads' actors) and
    /// the run (for its changes and **Revert run**). `None` if the editor is
    /// gone.
    ///
    /// Waits for the editor: call it off the editor's thread.
    pub fn begin_run(&self, request: impl Into<String>) -> Option<(ActorId, RunId)> {
        self.presence.begin_run(request.into())
    }

    /// Ends the open run. With [`RunEnd::Done`] or [`RunEnd::Stopped`] the
    /// tag shows `done · N changes` or `stopped` for 4 s, then the actor
    /// leaves the file, unless a new run began meanwhile. With
    /// [`RunEnd::NeedsAnswer`] it shows `needs an answer` and stays until
    /// the next [`EditorTools::begin_run`] or [`EditorTools::leave`]. A
    /// no-op when the actor is not in the file. Returns at once.
    pub fn end_run(&self, end: RunEnd) {
        self.drafts.drop_all();
        self.presence.end_run(end);
    }

    /// The actor leaves the file now, ending any open run as stopped (a
    /// question waiting for an answer is dismissed). A no-op when it is not
    /// in the file. Returns at once; dropping the tools does the same.
    pub fn leave(&self) {
        self.drafts.drop_all();
        self.presence.leave();
    }

    /// Claude is still writing a tool call. For a `layer.create` call, the
    /// cursor goes where its first frame will be once that is known, and the
    /// frame and each complete child of it are built right away, for the
    /// call to take over when it arrives. Returns the words for what the
    /// thread is doing (`drafting 8 layers`), or `None` for other calls.
    /// Returns at once.
    pub fn draft(&self, draft: &ToolDraft) -> Option<String> {
        let tool = draft
            .name
            .strip_prefix("mcp__")?
            .strip_prefix(MISKETCH_SERVER)?
            .strip_prefix("__")?;
        if tool != tool_name(LAYER_CREATE) {
            return None;
        }
        let written = partial::read(&draft.input);
        let words = (written.layers > 0).then(|| describe_draft(written.layers))?;
        // Calls before this one in the same message may still be running;
        // building now would mix with them.
        if draft.first {
            self.drafts.written(draft.id.clone(), written);
        }
        Some(words)
    }

    /// The tool call `call` returned, or will never be made: whatever was
    /// built while it was being written is removed, unless the call took it
    /// over. Returns at once.
    pub fn drop_draft(&self, call: &str) {
        self.drafts.drop_call(call.to_owned());
    }

    /// The agent's actor while it is in the file: during a run, while its
    /// finished tag lingers, while it waits for an answer, and during an
    /// external client's calls. Returns at once.
    pub fn actor(&self) -> Option<ActorId> {
        self.presence.actor()
    }

    fn catalog(&self) -> &'static [CommandInfo] {
        self.catalog.get_or_init(|| {
            self.access
                .call(|editor| editor.commands())
                .unwrap_or_default()
        })
    }

    fn command(&self, id_or_name: &str) -> Option<&'static CommandInfo> {
        find_command(self.catalog(), id_or_name)
    }

    /// Runs one command as `actor`, travelling to its target first unless
    /// `travel` is `None`.
    fn run(
        &self,
        actor: ActorId,
        info: &'static CommandInfo,
        arguments: Value,
        travel: Option<Target>,
    ) -> Result<Value, String> {
        if let Some(target) = travel {
            self.travel_to(actor, target);
        }
        if info.id == LAYER_CREATE {
            return self.build(actor, arguments);
        }
        if info.kind == CommandKind::Edit && !self.presence.note_edit() {
            return Err(RUN_OVER.to_owned());
        }
        self.access
            .call(move |editor| editor.run_json(actor, info.id, arguments))
            .ok_or_else(|| FILE_CLOSED.to_owned())?
            .map_err(|error| error.to_string())
    }

    /// Runs `layer.create` where the person can watch it: the tree is checked
    /// whole, then built a layer at a time, continuing what was built while
    /// the call was being written.
    fn build(&self, actor: ActorId, arguments: Value) -> Result<Value, String> {
        let drafted = self.drafts.take();
        let checked = LayerCreate::checked(arguments).map_err(|error| error.to_string());
        let allowed = self.presence.note_edit();
        let (arguments, drafted) = match checked {
            Ok(arguments) if allowed => (arguments, drafted),
            refused => {
                if let Some(drafted) = drafted {
                    drafted.cancel(&self.access);
                }
                return Err(refused.err().unwrap_or_else(|| RUN_OVER.to_owned()));
            }
        };
        let plan = build::plan_tree(&arguments);
        let (parent, index) = (&arguments["parent"], &arguments["index"]);
        let mut build = match drafted {
            Some(drafted) if drafted.begins(actor, parent, index, &plan) => drafted,
            other => {
                if let Some(other) = other {
                    other.cancel(&self.access);
                }
                Build::new(actor, parent.clone(), index.clone())
            }
        };
        while build.len() < plan.len() {
            let step = if self.presence.note_edit() {
                build.advance(&self.access, &plan)
            } else {
                Err(RUN_OVER.to_owned())
            };
            if let Err(message) = step {
                let built = build.len();
                let created = build.stop(&self.access);
                return Err(match built {
                    0 => message,
                    _ => format!(
                        "{message} The tree is not complete; these layers of it were created and stay: {created}"
                    ),
                });
            }
        }
        Ok(build.finish(&self.access))
    }

    /// Where an edit by `actor` will land, if it is an edit and that can be
    /// told.
    fn target(
        &self,
        actor: ActorId,
        info: &'static CommandInfo,
        arguments: &Value,
    ) -> Option<Target> {
        if info.kind != CommandKind::Edit {
            return None;
        }
        let arguments = arguments.clone();
        self.access
            .call(move |editor| travel::target(editor, actor, &info.arguments, &arguments))
            .flatten()
    }

    fn travel_to(&self, actor: ActorId, target: Target) {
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

    fn call_command(
        &self,
        actor: ActorId,
        info: &'static CommandInfo,
        arguments: Value,
    ) -> ToolOutput {
        let travel = self.target(actor, info, &arguments);
        match self.run(actor, info, arguments, travel) {
            Ok(result) => {
                let mut output = Output::default();
                output.add(info, result);
                output.finish()
            }
            Err(message) => ToolOutput::error(message),
        }
    }

    fn run_commands(&self, actor: ActorId, arguments: &Value) -> ToolOutput {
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
            let target = self.target(actor, info, &arguments);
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
                self.travel_to(
                    actor,
                    Target {
                        bounds,
                        layer_count: layers,
                    },
                );
            }
        }

        let mut output = Output::default();
        let total = planned.len();
        for (index, (info, arguments, target)) in planned.into_iter().enumerate() {
            let travel = if travel_once { None } else { target };
            match self.run(actor, info, arguments, travel) {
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
                    tool_name(info.id),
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
        self.presence.set_client(client);
    }

    fn call(&self, name: &str, arguments: Value) -> ToolOutput {
        if name == DESCRIBE_COMMANDS {
            return self.describe_commands(&arguments);
        }
        let command = match name {
            RUN_COMMANDS => None,
            name => match self.command(name) {
                Some(info) => Some(info),
                None => {
                    return ToolOutput::error(format!(
                        "There is no tool `{name}`. Run other commands with run_commands; describe_commands lists them."
                    ));
                }
            },
        };
        // The actor is in the file for the length of the call.
        let visit = match self.presence.visit() {
            Ok(visit) => visit,
            Err(refusal) => return ToolOutput::error(refusal),
        };
        match command {
            Some(info) => self.call_command(visit.actor(), info, arguments),
            None => self.run_commands(visit.actor(), &arguments),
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
