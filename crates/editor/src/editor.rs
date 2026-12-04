//! The [`Editor`]: one document, the actors working on it, and the history
//! of what each of them did.

use std::collections::{BTreeMap, HashMap};

use misketch_core::{Assets, Document, NodeId, NodeKind, Op};
use misketch_render::Renderer;
use serde_json::Value;

use crate::command::Context;
use crate::event::Events;
use crate::registry::{self, Meta};
use crate::{
    Actor, ActorId, ActorKind, Clipboard, Command, CommandError, CommandInfo, CommandKind, Event,
    History, RunId, RunOutcome, Status, Viewport,
};

/// A design file being worked on: the document, the actors (the person and
/// each agent), and one history.
///
/// Reading is through accessors. Every change goes through a command, run
/// typed with [`Editor::run`] or by id with JSON arguments with
/// [`Editor::run_json`]; both take the same path, so the person and the
/// agent have the same abilities. After running commands, observers call
/// [`Editor::drain_events`] to learn what happened.
///
/// The editor is headless and synchronous: it never blocks or spawns, and
/// its only I/O is reading linked library projects (see
/// [`misketch_core::LibrarySnapshot::open`], cached per folder; hosts warm
/// it off the UI thread). Host-only work (dialogs, export, quitting) is queued as
/// [`crate::HostAction`] events.
pub struct Editor {
    state: State,
    /// Actors that left, as they were when they left, so history entries and
    /// runs still name them.
    departed: BTreeMap<ActorId, Actor>,
    you: ActorId,
    next_actor: u32,
}

/// The data commands work on, behind [`Context`].
pub(crate) struct State {
    pub(crate) document: Document,
    pub(crate) actors: BTreeMap<ActorId, Actor>,
    pub(crate) history: History,
    pub(crate) clipboards: HashMap<ActorId, Clipboard>,
    pub(crate) events: Events,
    pub(crate) assets: Assets,
    pub(crate) renderer: Renderer,
    /// Each actor's last duplicate: the originals and their copies, for
    /// repeating the copies' offset.
    pub(crate) comments: crate::Comments,
    pub(crate) versions: misketch_core::Versions,
    /// The prototype each actor is playing, with its clock in milliseconds.
    pub(crate) players: std::collections::HashMap<ActorId, (crate::Player, f64)>,
    pub(crate) duplicates:
        HashMap<ActorId, (Vec<misketch_core::NodeId>, Vec<misketch_core::NodeId>)>,
    /// The folder of the project being edited, against which linked
    /// libraries' relative paths resolve.
    pub(crate) project_folder: Option<std::path::PathBuf>,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new(Document::new(), Assets::new())
    }
}

impl Editor {
    /// An editor for `document`, whose images live in `assets` (the
    /// project's store; pass [`Assets::new`] for a file without images).
    /// The local person is already in the file as the editor actor named
    /// `You` (see [`Editor::you`]).
    pub fn new(document: Document, assets: Assets) -> Self {
        let mut editor = Self {
            state: State {
                document,
                actors: BTreeMap::new(),
                history: History::default(),
                clipboards: HashMap::new(),
                events: Events::default(),
                renderer: Renderer::new(assets.clone()),
                duplicates: HashMap::new(),
                comments: crate::Comments::default(),
                versions: misketch_core::Versions::in_memory(),
                players: std::collections::HashMap::new(),
                project_folder: None,
                assets,
            },
            departed: BTreeMap::new(),
            you: ActorId(0),
            next_actor: 0,
        };
        editor.you = editor.join(ActorKind::Human, "You");
        editor
    }

    /// The same editor with the project's stored comments.
    pub fn with_comments(mut self, comments: crate::Comments) -> Self {
        self.state.comments = comments;
        self
    }

    /// The same editor keeping saved versions in `versions`, such as
    /// `misketch_core::Project::versions`. Without it, versions live in
    /// memory for as long as the editor.
    pub fn with_versions(mut self, versions: misketch_core::Versions) -> Self {
        self.state.versions = versions;
        self
    }

    /// The same editor for the project in `folder`: linked libraries'
    /// relative paths resolve against it, and libraries linked by path are
    /// stored relative to it where possible. Without it, relative library
    /// paths resolve against the working directory.
    pub fn with_project_folder(mut self, folder: impl Into<std::path::PathBuf>) -> Self {
        self.state.project_folder = Some(folder.into());
        self
    }

    /// The prototype `actor` is playing (started with `prototype.play`), and
    /// the time on its clock in milliseconds. A presentation window draws
    /// `player.view(now)` and sends events through the `prototype.*`
    /// commands with `at_ms`.
    pub fn player(&self, actor: ActorId) -> Option<(&crate::Player, f64)> {
        self.state
            .players
            .get(&actor)
            .map(|(player, clock)| (player, *clock))
    }

    /// The file's comments. Store [`crate::Comments::stored`] with
    /// `misketch_core::Project::save_comments` after an [`Event::Comments`].
    pub fn comments(&self) -> &crate::Comments {
        &self.state.comments
    }

    /// The document as it is now.
    pub fn document(&self) -> &Document {
        &self.state.document
    }

    /// The local person, the first human in the file.
    pub fn you(&self) -> ActorId {
        self.you
    }

    /// The actor with the given id, if it is in the file.
    pub fn actor(&self, id: ActorId) -> Option<&Actor> {
        self.state.actors.get(&id)
    }

    /// Everyone in the file, in join order.
    pub fn actors(&self) -> impl Iterator<Item = &Actor> {
        self.state.actors.values()
    }

    /// Anyone who has been in the file: the actor as it is now if it is
    /// present, or as it was when it left (name and kind; no
    /// cursor, selection or status). For naming the authors of history
    /// entries and runs after agents have come and gone. `None` only for an
    /// id this editor never gave out.
    pub fn participant(&self, id: ActorId) -> Option<&Actor> {
        self.state
            .actors
            .get(&id)
            .or_else(|| self.departed.get(&id))
    }

    /// Hands the pin `comment` to the host's thread `thread`, which keeps
    /// what is said there from now on. Returns what the pin kept until now,
    /// for the thread to take over; nothing for a pin a thread already had,
    /// or no such pin.
    pub fn link_comment(&mut self, comment: crate::CommentId, thread: u64) -> Vec<crate::Message> {
        let Some(pin) = self.state.comments.get_mut(comment) else {
            return Vec::new();
        };
        if pin.thread == Some(thread) {
            return Vec::new();
        }
        let kept = match pin.thread.replace(thread) {
            Some(_) => Vec::new(),
            None => std::mem::take(&mut pin.messages),
        };
        pin.messages.clear();
        self.state.events.push(Event::Comments);
        kept
    }

    /// Takes the host's copy of what its thread holds for the pin
    /// `comment`, shown and listed but not stored. Nothing happens unless a
    /// thread keeps that pin.
    pub fn mirror_comment(&mut self, comment: crate::CommentId, messages: Vec<crate::Message>) {
        if let Some(pin) = self.state.comments.get_mut(comment)
            && pin.thread.is_some()
        {
            pin.messages = messages;
        }
    }

    /// The file's history.
    pub fn history(&self) -> &History {
        &self.state.history
    }

    /// The store holding the images the document's fills name. Clones share
    /// it.
    pub fn assets(&self) -> &Assets {
        &self.state.assets
    }

    /// Every command, in registration order: the source for the command bar,
    /// keymap, menus and the agent's tool list.
    pub fn commands(&self) -> &'static [CommandInfo] {
        registry::infos()
    }

    /// Whether the command `id` makes sense for `actor` right now, for
    /// graying out menu items. False for unknown commands and actors.
    pub fn is_enabled(&self, actor: ActorId, id: &str) -> bool {
        let (Some(actor), Some(command)) = (self.actor(actor), registry::find(id)) else {
            return false;
        };
        (command.is_enabled)(self, actor)
    }

    /// The file as it would be after reverting `run`, for looking at
    /// without doing it. `None` when there is nothing of the run to revert.
    pub fn document_without(&self, run: RunId) -> Option<Document> {
        let history = &self.state.history;
        if history.run(run)?.reverted {
            return None;
        }
        let entries: Vec<_> = history
            .run_entries(run)
            .filter(|entry| !entry.undone)
            .collect();
        if entries.is_empty() {
            return None;
        }
        let mut document = self.state.document.clone();
        for entry in entries.into_iter().rev() {
            document.revert(entry.change());
        }
        Some(document)
    }

    /// The latest run that [`Editor::document_without`] has something for.
    pub fn latest_revertible_run(&self) -> Option<RunId> {
        let history = &self.state.history;
        history
            .runs()
            .rev()
            .find(|run| !run.reverted && history.run_entries(run.id).any(|entry| !entry.undone))
            .map(|run| run.id)
    }

    /// The history as it should be kept for the next session of this file:
    /// every entry and run, who made them, and what you can redo. Cheap to
    /// call after every change.
    pub fn stored_history(&self) -> Vec<u8> {
        let participants = self
            .state
            .history
            .authors()
            .into_iter()
            .filter(|id| *id != self.you)
            .filter_map(|id| self.participant(id))
            .map(|actor| crate::history::Participant {
                id: actor.id,
                kind: actor.kind,
                name: actor.name.clone(),
            })
            .collect();
        self.state.history.store(
            self.you,
            self.next_actor,
            self.state.document.next_id(),
            participants,
        )
    }

    /// Takes up `stored`, from [`Editor::stored_history`] of an earlier
    /// session of the file exactly as it is now: its entries can be undone
    /// and its runs reverted. Call it before anyone else joins. Data this
    /// version cannot read is ignored.
    pub fn restore_history(&mut self, stored: &[u8]) {
        let Some(kept) = self.state.history.restore(self.you, stored) else {
            return;
        };
        for participant in &kept.participants {
            let departed = Actor {
                id: participant.id,
                kind: participant.kind,
                name: participant.name.clone(),
                page: self.state.document.root(),
                selection: Vec::new(),
                cursor: None,
                viewport: Viewport::default(),
                status: Status::Idle,
                following: None,
                view: crate::ViewOptions::default(),
                editing: None,
            };
            self.departed.insert(participant.id, departed);
        }
        self.carry_ids(&kept);
    }

    /// Drops `stored`, the history of the file as it was before it changed
    /// elsewhere, but never gives out its ids again, so nothing kept by id
    /// (such as a thread's run) comes to name someone else's work.
    pub fn retire_history(&mut self, stored: &[u8]) {
        if let Some(kept) = self.state.history.retire(stored) {
            self.carry_ids(&kept);
        }
    }

    fn carry_ids(&mut self, kept: &crate::history::Kept) {
        self.next_actor = self.next_actor.max(kept.next_actor);
        self.state.document.reserve_ids(kept.next_id);
    }

    /// Runs a command as `actor` and returns its typed result.
    ///
    /// # Errors
    ///
    /// Fails if the actor is not in the file or the command cannot do what
    /// was asked. A failed command changes nothing.
    pub fn run<C: Command>(
        &mut self,
        actor: ActorId,
        command: C,
    ) -> Result<C::Output, CommandError> {
        self.execute(actor, Meta::of::<C>(), |context| command.run(context))
    }

    /// Runs the command `id` as `actor` with JSON arguments (an object, or
    /// `null` for none) and returns its result as JSON. This is how the
    /// agent and the command bar run commands.
    ///
    /// # Errors
    ///
    /// As [`Editor::run`], and also if no command has that id or the
    /// arguments do not match its schema (unknown fields included).
    pub fn run_json(
        &mut self,
        actor: ActorId,
        id: &str,
        arguments: Value,
    ) -> Result<Value, CommandError> {
        let command =
            registry::find(id).ok_or_else(|| CommandError::UnknownCommand(id.to_owned()))?;
        let arguments = registry::check_arguments(command, arguments)?;
        let run = command.run;
        self.execute(actor, command.meta, |context| run(context, arguments))
    }

    /// Adds an actor to the file and returns its id. Several agents may
    /// share a name.
    pub fn join(&mut self, kind: ActorKind, name: impl Into<String>) -> ActorId {
        let id = ActorId(self.next_actor);
        self.next_actor += 1;
        let page = self.state.document.canvas_pages().first().copied();
        let mut actor = Actor {
            id,
            kind,
            name: name.into(),
            page: page.unwrap_or(self.state.document.root()),
            selection: Vec::new(),
            cursor: None,
            viewport: Viewport::default(),
            status: Status::Idle,
            following: None,
            view: crate::ViewOptions::default(),
            editing: None,
        };
        if let Some(page) = page {
            actor.viewport = framed_page(&self.state.document, page, actor.viewport);
        }
        self.state.actors.insert(id, actor);
        self.state.events.push(Event::Actor(id));
        id
    }

    /// Removes an actor from the file, stopping its run and gesture. Its
    /// history entries and runs stay, still named after it (see
    /// [`Editor::participant`]), and its runs can still be reverted; anyone
    /// following it stops. The local person cannot leave; that is a no-op,
    /// as is removing an actor that is not in the file.
    pub fn leave(&mut self, actor: ActorId) {
        if actor == self.you {
            return;
        }
        let Some(mut departed) = self.state.actors.remove(&actor) else {
            return;
        };
        departed.selection.clear();
        departed.cursor = None;
        departed.status = Status::Idle;
        departed.following = None;
        departed.editing = None;
        self.departed.insert(actor, departed);
        self.state.history.forget_actor(actor);
        self.state.clipboards.remove(&actor);
        self.state.players.remove(&actor);
        for other in self.state.actors.values_mut() {
            if other.following == Some(actor) {
                other.following = None;
                self.state.events.push(Event::Actor(other.id));
            }
        }
        self.state.events.push(Event::Actor(actor));
        self.state.events.push(Event::History);
    }

    /// Starts a gesture for `actor`: a drag or field scrub that issues the
    /// same command many times. Until [`Editor::end_gesture`], the actor's
    /// changes join one history entry. No-op for unknown actors.
    pub fn begin_gesture(&mut self, actor: ActorId) {
        if self.state.actors.contains_key(&actor) {
            let origin = self.state.document.clone();
            self.state.history.begin_gesture(actor, origin);
        }
    }

    /// Ends `actor`'s gesture, keeping what it did as one history entry.
    /// No-op without a gesture.
    pub fn end_gesture(&mut self, actor: ActorId) {
        self.state.history.end_gesture(actor, &self.state.document);
        self.stop_editing(actor);
    }

    /// Ends `actor`'s gesture and restores the document to how it was when
    /// the gesture began (`Esc` during a drag). No-op without a gesture.
    pub fn cancel_gesture(&mut self, actor: ActorId) {
        let change = self
            .state
            .history
            .cancel_gesture(actor, &mut self.state.document);
        self.stop_editing(actor);
        if !change.is_empty() {
            self.state.events.push(Event::Document(change));
            self.state.events.push(Event::History);
            self.settle();
        }
    }

    /// Opens a run for an agent's request: until [`Editor::end_run`], the
    /// actor's history entries group under `request`, anyone can revert
    /// them as one step, and its status line follows its work (`reading N
    /// layers`, `editing`). Ends the actor's previous run if it had one.
    ///
    /// Returns `None` for an actor that is not in the file.
    pub fn begin_run(&mut self, actor: ActorId, request: impl Into<String>) -> Option<RunId> {
        let run = self
            .state
            .actors
            .contains_key(&actor)
            .then(|| self.state.history.begin_run(actor, request.into()))?;
        self.set_status(actor, Status::Editing);
        self.state.events.push(Event::History);
        Some(run)
    }

    /// Ends `actor`'s run. Its status becomes `done · N changes` or
    /// `stopped`. No-op without a run.
    pub fn end_run(&mut self, actor: ActorId, outcome: RunOutcome) {
        let Some(run) = self.state.history.end_run(actor, outcome) else {
            return;
        };
        let status = match outcome {
            RunOutcome::Done => Status::Done {
                changes: self.state.history.run_entries(run).count(),
            },
            RunOutcome::Stopped => Status::Stopped,
        };
        self.set_status(actor, status);
        self.stop_editing(actor);
        self.state.events.push(Event::History);
    }

    /// Takes every event since the last call, oldest first.
    pub fn drain_events(&mut self) -> Vec<Event> {
        self.state.events.drain()
    }

    fn execute<T>(
        &mut self,
        actor: ActorId,
        meta: Meta,
        run: impl FnOnce(&mut Context) -> Result<T, CommandError>,
    ) -> Result<T, CommandError> {
        if !self.state.actors.contains_key(&actor) {
            return Err(CommandError::UnknownActor(actor));
        }
        let before: Vec<Actor> = self.state.actors.values().cloned().collect();

        let mut context = Context::new(&mut self.state, actor);
        let result = run(&mut context);
        let outcome = context.finish();

        let result = match result {
            Ok(value) => value,
            Err(error) => {
                self.state.document.revert(&outcome.change);
                self.state.actors = before.into_iter().map(|actor| (actor.id, actor)).collect();
                return Err(error);
            }
        };
        if !outcome.change.is_empty() {
            self.state
                .events
                .push(Event::Document(outcome.change.clone()));
            if self.state.actors[&actor].kind == ActorKind::Agent {
                let arrived: Vec<NodeId> = outcome
                    .change
                    .ops()
                    .iter()
                    .filter_map(|op| match op {
                        Op::Insert { node, .. } => Some(node.id()),
                        _ => None,
                    })
                    .collect();
                if !arrived.is_empty() {
                    self.state.events.push(Event::Arrived(arrived));
                }
            }
            if !outcome.history_handled {
                let selections = crate::history::Selections {
                    before: before
                        .iter()
                        .find(|old| old.id == actor)
                        .map(|old| old.selection.clone())
                        .unwrap_or_default(),
                    after: self.state.actors[&actor].selection.clone(),
                };
                self.state.history.record(
                    actor,
                    meta.id,
                    meta.label,
                    outcome.change.clone(),
                    selections,
                );
                self.state.events.push(Event::History);
            }
        }
        self.show_work(actor, meta.kind, &outcome);
        self.settle();
        self.announce_actor_changes(&before);
        Ok(result)
    }

    /// Updates an agent's presence to match what it just did: during a run
    /// its status follows its work, and its cursor travels to what it
    /// changed (DESIGN.md §7.3, §9).
    fn show_work(&mut self, actor: ActorId, kind: CommandKind, outcome: &crate::command::Outcome) {
        let in_run = self.state.history.open_run(actor).is_some();
        let in_gesture = self.state.history.gesture_origin(actor).is_some();
        let document = &self.state.document;
        let Some(acting) = self.state.actors.get_mut(&actor) else {
            return;
        };
        // A gesture keeps adding to what it edits; a run shows its latest
        // edit until it moves on to something else.
        match (&mut acting.editing, outcome.change.is_empty()) {
            (Some(editing), false) if in_gesture => editing.add(&outcome.change),
            (_, false) if in_gesture || in_run => {
                acting.editing = Some(crate::Editing::of(&outcome.change));
            }
            (_, true) if in_gesture => {}
            _ => acting.editing = None,
        }
        if in_run && kind == CommandKind::Query && !outcome.read.is_empty() {
            acting.status = Status::Reading {
                layers: outcome.read.clone(),
            };
        }
        if outcome.change.is_empty() {
            return;
        }
        if in_run {
            acting.status = Status::Editing;
        }
        if acting.kind == ActorKind::Agent {
            let touched = outcome.change.touched().into_iter().filter(|id| {
                document.page_of(*id) == Some(acting.page)
                    && document
                        .node(*id)
                        .is_some_and(|node| node.kind != NodeKind::Page)
            });
            if let Some(bounds) = touched
                .map(|id| document.world_bounds(id))
                .reduce(|union, bounds| union.union(bounds))
            {
                acting.cursor = Some(bounds.center());
            }
        }
    }

    /// Keeps actor state consistent with the document: selections only hold
    /// existing layers on the actor's page, every actor is on an existing
    /// page, and followers see what the actor they follow sees.
    fn settle(&mut self) {
        let document = &self.state.document;
        let first_page = document.canvas_pages().first().copied();
        for actor in self.state.actors.values_mut() {
            let on_canvas_page = document
                .node(actor.page)
                .is_some_and(|node| node.kind == NodeKind::Page && !node.library_page);
            if !on_canvas_page && let Some(page) = first_page {
                actor.page = page;
                actor.viewport = framed_page(document, page, actor.viewport);
            }
            actor
                .selection
                .retain(|id| document.page_of(*id) == Some(actor.page) && *id != actor.page);
            if let Status::Reading { layers } = &mut actor.status {
                layers.retain(|id| document.contains(*id));
            }
        }
        let leaders: Vec<(ActorId, Actor)> = self
            .state
            .actors
            .values()
            .filter_map(|actor| {
                let leader = self.state.actors.get(&actor.following?)?;
                Some((actor.id, leader.clone()))
            })
            .collect();
        for (follower, leader) in leaders {
            if let Some(follower) = self.state.actors.get_mut(&follower) {
                follower.page = leader.page;
                follower.viewport.center = leader.viewport.center;
                follower.viewport.zoom = leader.viewport.zoom;
            }
        }
    }

    fn announce_actor_changes(&mut self, before: &[Actor]) {
        for old in before {
            let Some(new) = self.state.actors.get(&old.id) else {
                continue;
            };
            if new.selection != old.selection {
                self.state.events.push(Event::Selection(old.id));
            }
            let mut without_selection = new.clone();
            without_selection.selection.clone_from(&old.selection);
            if without_selection != *old {
                self.state.events.push(Event::Actor(old.id));
            }
        }
    }

    /// Clears what `actor` is shown editing.
    fn stop_editing(&mut self, actor: ActorId) {
        if let Some(acting) = self.state.actors.get_mut(&actor)
            && acting.editing.take().is_some()
        {
            self.state.events.push(Event::Actor(actor));
        }
    }

    fn set_status(&mut self, actor: ActorId, status: Status) {
        if let Some(acting) = self.state.actors.get_mut(&actor)
            && acting.status != status
        {
            acting.status = status;
            self.state.events.push(Event::Actor(actor));
        }
    }
}

/// `viewport` moved to show the content of `page`, or its origin at 100% if
/// the page is empty.
pub(crate) fn framed_page(
    document: &Document,
    page: misketch_core::NodeId,
    viewport: Viewport,
) -> Viewport {
    let bounds = document
        .children(page)
        .iter()
        .map(|id| document.world_bounds(*id))
        .reduce(|union, rect| union.union(rect));
    match bounds {
        Some(bounds) => viewport.framing(bounds, 1.0),
        None => Viewport {
            center: kurbo::Point::ZERO,
            zoom: 1.0,
            size: viewport.size,
        },
    }
}
