//! The [`Command`] trait every action implements, its metadata, and the
//! [`Context`] a command runs in.

use std::borrow::Cow;
use std::fmt;

use misketch_core::{Change, Document, Edit, NodeId, NodeKind};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::editor::State;
use crate::{Actor, ActorId, Clipboard, Editor, History, HostAction, Role, RunId};

/// One action in the shared command set. The person (through menus,
/// shortcuts, tools and the command bar) and the agent (through MCP tools)
/// reach every action through a command, so the struct that implements this
/// trait is both the typed call (`editor.run(actor, FillSet { .. })`) and the
/// JSON arguments the agent sends (`editor.run_json(actor, "fill.set", json)`).
///
/// Field doc comments become the argument descriptions in the JSON schema
/// the agent reads, so they are written for a language model.
pub trait Command: DeserializeOwned + JsonSchema + 'static {
    /// What the command returns: ids of created layers, query results, or
    /// `()` for nothing.
    type Output: Serialize;

    /// The stable id, lowercase `noun.verb`, such as `layer.rename`.
    const ID: &'static str;
    /// The label in menus and the command bar, in sentence case, such as
    /// `Rename layer` (DESIGN.md §10).
    const LABEL: &'static str;
    /// One or two sentences for a language model: what the command does and
    /// what it returns.
    const DESCRIPTION: &'static str;
    /// Where the command appears in menus.
    const CATEGORY: Category;
    /// What the command may change, which decides who may run it and
    /// whether it is recorded in history.
    const KIND: CommandKind;
    /// Default shortcuts, if any.
    const SHORTCUTS: &'static [Shortcut] = &[];
    /// Whether the command acts on the selection when no layers are given,
    /// so menus gray it out while nothing is selected.
    const NEEDS_SELECTION: bool = false;

    /// Whether the command makes sense for `actor` right now, for graying
    /// out menu items. Advisory only: [`Command::run`] still validates and
    /// fails with a helpful message. By default, true unless the command
    /// needs a selection and there is none.
    fn is_enabled(editor: &Editor, actor: &Actor) -> bool {
        let _ = editor;
        !Self::NEEDS_SELECTION || !actor.selection.is_empty()
    }

    /// Carries out the command. On error, every change the command made is
    /// rolled back.
    ///
    /// # Errors
    ///
    /// Fails with a message that says what happened and what to do next.
    fn run(self, context: &mut Context) -> Result<Self::Output, CommandError>;
}

/// Where a command appears in menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// Creating layers.
    Create,
    /// Changing the selection.
    Select,
    /// Structure and stacking of layers.
    Layer,
    /// Position, size, rotation, alignment.
    Arrange,
    /// Fills, strokes, effects and other visual properties.
    Style,
    /// Text content and typography.
    Text,
    /// Auto layout and constraints.
    Layout,
    /// Copy and paste.
    Clipboard,
    /// Components, variants and instances.
    Component,
    /// Shared styles and variables.
    Library,
    /// Editing vector paths point by point.
    Vector,
    /// Comments pinned to the canvas.
    Comment,
    /// Export presets and exporting.
    Export,
    /// Prototype interactions, flows and presenting them.
    Prototype,
    /// Developer handoff: code, measurements, annotations and dev status.
    Handoff,
    /// Pages.
    Page,
    /// Undo, redo and reverting runs.
    History,
    /// Zoom and viewport.
    View,
    /// Cursors, status and roles.
    Presence,
    /// Reading the file without changing it.
    Read,
    /// The application: projects, export, panels, theme, updates.
    App,
}

/// What a command may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandKind {
    /// Reads the file and returns data; changes nothing.
    Query,
    /// Changes only the acting actor's own state: selection, page,
    /// viewport, cursor, clipboard. Allowed for every role.
    View,
    /// Changes the file and is recorded in history. Needs the editor role.
    Edit,
    /// Adds or changes comments. Needs the commenter or editor role; not
    /// recorded in history.
    Comment,
    /// Asks the host application to do something.
    Host,
}

/// A default key binding, in platform-neutral notation: modifiers (`cmd`,
/// `ctrl`, `alt`, `shift`) and a key joined by `-`, such as `cmd-g`,
/// `shift-a`, `cmd-alt-]` or `]`. `cmd` is the primary modifier (⌘ on
/// macOS, Ctrl elsewhere). Keys are a character, a digit, or one of
/// `escape`, `enter`, `tab`, `delete`, `backspace`, `left`, `right`, `up`,
/// `down` and `minus` (for `-`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Shortcut {
    /// The key combination.
    pub keys: &'static str,
    /// The JSON arguments the shortcut runs the command with.
    pub arguments: &'static str,
}

impl Shortcut {
    /// A shortcut that runs the command with default arguments.
    pub const fn new(keys: &'static str) -> Self {
        Self {
            keys,
            arguments: "{}",
        }
    }

    /// A shortcut that runs the command with the given JSON arguments.
    pub const fn with(keys: &'static str, arguments: &'static str) -> Self {
        Self { keys, arguments }
    }
}

/// A command's metadata, from which the command bar, keymap, menus and the
/// agent's tool list are generated.
#[derive(Clone, Debug, Serialize)]
pub struct CommandInfo {
    /// The stable id, such as `fill.set`.
    pub id: &'static str,
    /// The menu label, such as `Set fills`.
    pub label: &'static str,
    /// What the command does and returns, for a language model.
    pub description: &'static str,
    /// Where the command appears in menus.
    pub category: Category,
    /// What the command may change.
    pub kind: CommandKind,
    /// Default key bindings.
    pub shortcuts: &'static [Shortcut],
    /// The JSON schema of the command's arguments.
    pub arguments: serde_json::Value,
}

/// Why a command did not run. Messages say what happened and what to do
/// next (DESIGN.md §10).
#[derive(Clone, Debug, PartialEq, Error)]
pub enum CommandError {
    /// No command has the given id.
    #[error("There is no command `{0}`. Pick one from the command list.")]
    UnknownCommand(String),
    /// The acting actor is not in the file.
    #[error("Actor {0} is not in this file. Join the file first.")]
    UnknownActor(ActorId),
    /// The JSON arguments do not match the command's schema.
    #[error(
        "The arguments for `{command}` are not valid: {reason}. Check them against its schema."
    )]
    InvalidArguments {
        /// The command id.
        command: &'static str,
        /// What is wrong, from the parser.
        reason: String,
    },
    /// The actor's role does not allow changing the file.
    #[error(
        "{name} is a {role} in this file and cannot change it. Ask an editor to make {name} an editor."
    )]
    NotAllowed {
        /// The actor's name.
        name: String,
        /// The actor's role.
        role: Role,
    },
    /// The command could not do what was asked.
    #[error("{0}")]
    Failed(String),
}

impl CommandError {
    /// A failure with a message that says what happened and what to do.
    pub fn failed(message: impl Into<String>) -> Self {
        CommandError::Failed(message.into())
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Role::Viewer => "viewer",
            Role::Commenter => "commenter",
            Role::Editor => "editor",
        })
    }
}

/// The layers a command acts on: explicit ids, or by default the acting
/// actor's selection. The same command thus serves a shortcut press and an
/// agent call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Targets(pub Option<Vec<NodeId>>);

impl Targets {
    /// The acting actor's selection.
    pub fn selection() -> Self {
        Self(None)
    }

    /// The given layers.
    pub fn layers(ids: impl IntoIterator<Item = NodeId>) -> Self {
        Self(Some(ids.into_iter().collect()))
    }
}

impl JsonSchema for Targets {
    fn schema_name() -> Cow<'static, str> {
        "Targets".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": ["array", "null"],
            "items": { "type": "integer", "minimum": 0 },
            "description": "Ids of the layers to act on. Omit to act on the current selection."
        })
    }
}

/// Everything a running command can read and change: the document, the
/// acting actor, the history and the host queue.
///
/// Changes made through [`Context::edit`] accumulate into one [`Change`]
/// that becomes the command's history entry.
pub struct Context<'a> {
    state: &'a mut State,
    actor: ActorId,
    change: Change,
    history_handled: bool,
    read: Vec<NodeId>,
}

/// What a finished command left behind for the editor to record.
pub(crate) struct Outcome {
    pub(crate) change: Change,
    pub(crate) history_handled: bool,
    pub(crate) read: Vec<NodeId>,
}

impl<'a> Context<'a> {
    pub(crate) fn new(state: &'a mut State, actor: ActorId) -> Self {
        Self {
            state,
            actor,
            change: Change::default(),
            history_handled: false,
            read: Vec::new(),
        }
    }

    pub(crate) fn finish(self) -> Outcome {
        Outcome {
            change: self.change,
            history_handled: self.history_handled,
            read: self.read,
        }
    }

    /// The document as it is now, including this command's changes so far.
    pub fn document(&self) -> &Document {
        &self.state.document
    }

    /// The actor running the command.
    pub fn actor(&self) -> &Actor {
        &self.state.actors[&self.actor]
    }

    pub(crate) fn actor_mut(&mut self) -> &mut Actor {
        self.state
            .actors
            .get_mut(&self.actor)
            .expect("the acting actor exists while its command runs")
    }

    pub(crate) fn actors(&self) -> impl Iterator<Item = &Actor> {
        self.state.actors.values()
    }

    pub(crate) fn actors_mut(&mut self) -> impl Iterator<Item = &mut Actor> {
        self.state.actors.values_mut()
    }

    /// Sets the role of every agent actor, present and future, and
    /// announces it as a change of the acting actor, so views that show the
    /// agents' role refresh even when no agent is in the file.
    pub(crate) fn set_agent_role(&mut self, role: Role) {
        self.state.agent_role = role;
        self.state.events.push(crate::Event::Actor(self.actor));
        for actor in self.state.actors.values_mut() {
            if actor.kind == crate::ActorKind::Agent {
                actor.role = role;
            }
        }
    }

    pub(crate) fn history(&self) -> &History {
        &self.state.history
    }

    /// Changes the document. Everything done through `edit` becomes part of
    /// this command's history entry.
    pub fn edit<R>(&mut self, edit: impl FnOnce(&mut Edit) -> R) -> R {
        let mut session = self.state.document.edit();
        let result = edit(&mut session);
        self.change.extend(session.finish());
        result
    }

    /// Resolves targets to existing layers (never the root or a page).
    /// Explicit ids that no longer exist are skipped.
    ///
    /// # Errors
    ///
    /// Fails if no layer is left: nothing is selected, or none of the given
    /// ids exist.
    pub fn targets(&self, targets: &Targets) -> Result<Vec<NodeId>, CommandError> {
        let document = self.document();
        let is_layer = |id: &NodeId| {
            document
                .node(*id)
                .is_some_and(|node| !matches!(node.kind, NodeKind::Document | NodeKind::Page))
        };
        let mut layers: Vec<NodeId> = match &targets.0 {
            Some(ids) => ids.iter().copied().filter(is_layer).collect(),
            None => self
                .actor()
                .selection
                .iter()
                .copied()
                .filter(is_layer)
                .collect(),
        };
        dedupe(&mut layers);
        if !layers.is_empty() {
            return Ok(layers);
        }
        Err(match &targets.0 {
            Some(ids) if ids.is_empty() => CommandError::failed(
                "`layers` is empty. Pass layer ids, or omit `layers` to use the selection.",
            ),
            Some(ids) => CommandError::failed(format!(
                "None of the layers {} exist. Read the page with layer.tree to get current ids.",
                list_ids(ids)
            )),
            None => CommandError::failed(
                "Nothing is selected. Select layers first, or pass their ids in `layers`.",
            ),
        })
    }

    /// Replaces the acting actor's selection. Missing layers, pages and the
    /// root are dropped; layers on a page other than the first layer's are
    /// dropped too, and the actor switches to that page.
    pub fn select(&mut self, layers: impl IntoIterator<Item = NodeId>) {
        let document = &self.state.document;
        let mut selection: Vec<NodeId> = layers
            .into_iter()
            .filter(|id| {
                document
                    .node(*id)
                    .is_some_and(|node| !matches!(node.kind, NodeKind::Document | NodeKind::Page))
            })
            .collect();
        dedupe(&mut selection);
        let page = selection.first().and_then(|first| document.page_of(*first));
        if let Some(page) = page {
            selection.retain(|id| document.page_of(*id) == Some(page));
        }
        let actor = self.actor_mut();
        if let Some(page) = page {
            actor.page = page;
        }
        actor.selection = selection;
    }

    /// Queues a request for the host application.
    pub fn host(&mut self, action: HostAction) {
        self.state.events.push(crate::Event::Host(action));
    }

    /// Notes that the command read these layers, so an agent in a run shows
    /// `reading N layers` with a dashed outline on them.
    pub(crate) fn note_read(&mut self, layers: impl IntoIterator<Item = NodeId>) {
        self.read.extend(layers);
    }

    pub(crate) fn assets(&self) -> &misketch_core::Assets {
        &self.state.assets
    }

    pub(crate) fn renderer(&self) -> &misketch_render::Renderer {
        &self.state.renderer
    }

    /// The acting actor's prototype player and its clock, if one is playing.
    pub(crate) fn player_mut(&mut self) -> Option<&mut (crate::Player, f64)> {
        self.state.players.get_mut(&self.actor)
    }

    /// Starts (or replaces) the acting actor's player, with its clock at
    /// `clock`, and announces the change to the actor's view.
    pub(crate) fn start_player(&mut self, player: crate::Player, clock: f64) {
        self.state.players.insert(self.actor, (player, clock));
        self.announce_player();
    }

    /// Stops the acting actor's player.
    pub(crate) fn stop_player(&mut self) {
        if self.state.players.remove(&self.actor).is_some() {
            self.announce_player();
        }
    }

    /// Tells the windows that the acting actor's player changed.
    pub(crate) fn announce_player(&mut self) {
        self.state.events.push(crate::Event::Actor(self.actor));
    }

    /// The offset to repeat when `layers` are exactly the copies the actor
    /// made last: how far they have moved from their originals. Zero
    /// otherwise.
    pub(crate) fn repeated_duplicate_offset(&self, layers: &[NodeId]) -> kurbo::Vec2 {
        let document = &self.state.document;
        let Some((originals, copies)) = self.state.duplicates.get(&self.actor) else {
            return kurbo::Vec2::ZERO;
        };
        if copies.as_slice() != layers {
            return kurbo::Vec2::ZERO;
        }
        let origin = |id: NodeId| document.world_transform(id) * kurbo::Point::ORIGIN;
        match (originals.first(), copies.first()) {
            (Some(original), Some(copy)) if document.contains(*original) => {
                origin(*copy) - origin(*original)
            }
            _ => kurbo::Vec2::ZERO,
        }
    }

    /// Remembers the actor's latest duplicate, for
    /// [`Context::repeated_duplicate_offset`].
    pub(crate) fn remember_duplicate(&mut self, originals: Vec<NodeId>, copies: Vec<NodeId>) {
        self.state
            .duplicates
            .insert(self.actor, (originals, copies));
    }

    /// The file's comments.
    /// The project folder linked libraries' relative paths resolve
    /// against, if the editor knows it.
    pub(crate) fn project_folder(&self) -> Option<&std::path::Path> {
        self.state.project_folder.as_deref()
    }

    pub(crate) fn comments(&self) -> &crate::Comments {
        &self.state.comments
    }

    /// The file's saved versions.
    pub(crate) fn versions(&self) -> &misketch_core::Versions {
        &self.state.versions
    }

    /// Announces that a version was saved, with the history it belongs to.
    pub(crate) fn announce_versions(&mut self) {
        self.state.events.push(crate::Event::History);
    }

    /// Changes the comments with `change` and announces it. `change`
    /// receives the comments, the acting actor (the author of any new
    /// message) and the names a message can mention.
    pub(crate) fn change_comments<R>(
        &mut self,
        change: impl FnOnce(&mut crate::Comments, &Actor, &[String]) -> R,
    ) -> R {
        let author = self.actor().clone();
        let names = crate::comments::mentionable_names(self.actors());
        let result = change(&mut self.state.comments, &author, &names);
        self.state.events.push(crate::Event::Comments);
        result
    }

    /// Announces the mentions in `message` of `comment`: a
    /// [`crate::Mention::Person`] for each person in the file it names, and
    /// one [`crate::Mention::Agent`] when a person names the agent, whether
    /// or not an agent is in the file. An agent naming the agent mentions
    /// no one.
    pub(crate) fn announce_mentions(
        &mut self,
        comment: crate::CommentId,
        message: &crate::Message,
    ) {
        let mut mentioned: Vec<crate::Mention> = self
            .actors()
            .filter(|actor| {
                actor.kind == crate::ActorKind::Human && message.mentions.contains(&actor.name)
            })
            .map(|actor| crate::Mention::Person(actor.id))
            .collect();
        let names_agent = message
            .mentions
            .iter()
            .any(|name| name == crate::AGENT_NAME);
        if names_agent && message.author_kind == crate::ActorKind::Human {
            mentioned.push(crate::Mention::Agent);
        }
        for mention in mentioned {
            self.state.events.push(crate::Event::Mentioned {
                mention,
                comment,
                message: message.id,
            });
        }
    }

    pub(crate) fn clipboard(&self) -> Option<&Clipboard> {
        self.state.clipboards.get(&self.actor)
    }

    pub(crate) fn clipboard_mut(&mut self) -> &mut Clipboard {
        self.state.clipboards.entry(self.actor).or_default()
    }

    /// Undoes the acting actor's latest change.
    pub(crate) fn undo(&mut self) {
        let (change, selection) = self
            .state
            .history
            .undo(self.actor, &mut self.state.document);
        self.take_history_change(change, selection);
    }

    /// Redoes the acting actor's latest undone change.
    pub(crate) fn redo(&mut self) {
        let (change, selection) = self
            .state
            .history
            .redo(self.actor, &mut self.state.document);
        self.take_history_change(change, selection);
    }

    /// Reverts a whole run as a new history entry of the acting actor,
    /// recorded under `command` (id and label).
    pub(crate) fn revert_run(&mut self, run: RunId, command: (&'static str, &'static str)) {
        let selection = self.actor().selection.clone();
        let selections = crate::history::Selections {
            before: selection.clone(),
            after: selection,
        };
        let change = self.state.history.revert_run(
            run,
            self.actor,
            command,
            selections,
            &mut self.state.document,
        );
        self.take_history_change(change, None);
    }

    /// The document as it was when the acting actor's gesture began, or as
    /// it is now outside a gesture. Commands issued once per drag frame
    /// compute from it so that frames replace each other.
    pub(crate) fn gesture_origin(&self) -> &Document {
        self.state
            .history
            .gesture_origin(self.actor)
            .unwrap_or(&self.state.document)
    }

    fn take_history_change(&mut self, change: Change, selection: Option<Vec<NodeId>>) {
        self.history_handled = true;
        self.change.extend(change);
        if let Some(selection) = selection {
            self.select(selection);
        }
        self.state.events.push(crate::Event::History);
    }
}

/// Removes repeated ids, keeping the first occurrence of each.
pub(crate) fn dedupe(ids: &mut Vec<NodeId>) {
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(*id));
}

/// Formats ids for messages: `12, 13 and 14`.
pub(crate) fn list_ids(ids: &[NodeId]) -> String {
    let names: Vec<String> = ids.iter().map(NodeId::to_string).collect();
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}
