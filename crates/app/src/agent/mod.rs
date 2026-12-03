//! Claude as actors in a project window: the project's threads with Claude,
//! kept and many, several working at once (DESIGN.md §6 *Threads region*,
//! §7.3–§7.5).
//!
//! One [`Agent`] exists per open project ([`Agent::for_session`]); the
//! Threads panel, the command bar, comments, the top bar and the canvas
//! reach the same one. Callers start a thread with a [`Request`]
//! ([`Agent::start_thread`]), continue one ([`Agent::send`]), and read
//! [`Agent::threads`] (the list) and [`Agent::thread`] (one open thread).
//! Everything else is hidden: each thread is kept in a file of its own,
//! works with its own agent actor and Claude Code process, and at most four
//! threads of a project work at once while the others wait their turn.
//!
//! ```ignore
//! let agent = Agent::for_session(&session, cx);
//! let id = agent.update(cx, |agent, cx| agent.start_thread(Origin::CommandBar, Request::new("Tidy the header"), cx));
//! let summaries = agent.read(cx).threads(cx);
//! ```

mod context;
mod mcp_command;
mod mcp_settings;
mod remote;
mod request;
mod store;
mod thread;
mod view;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, BorrowAppContext, Context, Entity, EntityId, EventEmitter, Global,
    Subscription, Task, WeakEntity,
};
use misketch_agent::{
    ClaudeCode, EditorTools, Event, McpServerStatus, Model, Thinking, ToolServer,
    describe_tool_call,
};
use misketch_editor::{ActorId, ActorKind, CommentId, Editor, Mention, RunId};
use serde_json::json;

pub use mcp_command::run as serve_mcp;
pub use mcp_settings::dialog as mcp_settings_dialog;
pub use request::{AttachError, Request};
pub use store::{Author, Origin, SelectionChip, ThreadId};
pub use view::{
    AgentActor, Changes, Choice, ImageView, MessageView, Progress, QueuedId, ThreadStatus,
    ThreadSummary, ThreadView,
};

use request::Attachment;
use store::{CommentMessage, Message, Record};
use thread::{Added, After, Launch, Observed, Thread};

use crate::session::{RemoteEditor, Session, SessionEvent};
use crate::settings::Settings;

/// At most this many threads of a project work at once; the others wait.
const WORKING_LIMIT: usize = 4;

/// Two presses of Escape within this time stop every thread (DESIGN.md
/// §7.5).
const DOUBLE_ESCAPE: Duration = Duration::from_millis(500);

/// Under a waiting thread's request in the open thread (DESIGN.md §10).
pub fn waiting_note() -> String {
    format!("{WORKING_LIMIT} threads are working. This one starts when one finishes.")
}

/// What an [`Agent`] tells its observers besides `notify`, which it sends
/// for every other change.
pub enum AgentEvent {
    /// The reply being written in this thread grew by streamed text. Only
    /// the open thread shows that text, so nothing else needs to redraw.
    ReplyGrew(ThreadId),
}

/// Claude in one project. See the module documentation.
pub struct Agent {
    session: WeakEntity<Session>,
    state_folder: Arc<PathBuf>,
    project_folder: PathBuf,
    remote: RemoteEditor,
    threads: Vec<Thread>,
    /// Threads with a request waiting for a free slot, in the order they
    /// start.
    waiting: VecDeque<ThreadId>,
    /// The tools `misketch mcp` reaches through the advertised endpoint,
    /// separate from every thread.
    advertised: Option<(Arc<EditorTools<RemoteEditor>>, ToolServer)>,
    mcp_servers: Vec<McpServerStatus>,
    /// Messages with reference images go here to have their images saved
    /// (off the UI thread), and so does every message sent while one is
    /// there, so messages keep their order.
    storing: async_channel::Sender<Unsaved>,
    /// Messages in `storing`.
    unsaved: usize,
    _saving: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AgentEvent> for Agent {}

/// A person's message whose images are still to be saved.
struct Unsaved {
    thread: ThreadId,
    message: Message,
    images: Vec<Attachment>,
}

impl Agent {
    /// The agent of the project `session` belongs to, created on first use
    /// with the project's kept threads. It lives as long as the session;
    /// closing the project stops every Claude Code process.
    pub fn for_session(session: &Entity<Session>, cx: &mut App) -> Entity<Agent> {
        let key = session.entity_id();
        if let Some(agent) = cx
            .try_global::<Agents>()
            .and_then(|agents| agents.0.get(&key))
        {
            return agent.clone();
        }
        let agent = cx.new(|cx| Agent::new(session, cx));
        Discovery::start(cx);
        install_double_escape(cx);
        cx.default_global::<Agents>().0.insert(key, agent.clone());
        // Dropping the agent stops Claude Code and the tool servers.
        cx.observe_release(session, move |_, cx| {
            cx.default_global::<Agents>().0.remove(&key);
        })
        .detach();
        agent
    }

    /// Starts a new thread with `request` as its first message, sent at once
    /// or as soon as a slot is free. It runs with the choice for new threads
    /// ([`new_thread_choice`]). `None` if the request is empty.
    pub fn start_thread(
        &mut self,
        origin: Origin,
        request: Request,
        cx: &mut Context<Self>,
    ) -> Option<ThreadId> {
        if request.is_empty() {
            return None;
        }
        let id = self.create_thread(origin, &request.text, cx);
        self.submit(id, request, cx);
        Some(id)
    }

    /// Sends `request` in thread `id`: at once, or after its working run
    /// (queued, visibly, until then), or when a slot is free. Nothing
    /// happens for an empty request or a thread that does not exist.
    pub fn send(&mut self, id: ThreadId, request: Request, cx: &mut Context<Self>) {
        if request.is_empty() || self.find(id).is_none() {
            return;
        }
        self.submit(id, request, cx);
    }

    /// Every thread, in the list's order: working threads (newest start
    /// first), then waiting threads (in the order they will start), then
    /// the others by last activity, newest first.
    pub fn threads(&self, cx: &App) -> Vec<ThreadSummary> {
        let mut rows: Vec<(u8, u64, ThreadSummary)> = self
            .threads
            .iter()
            .map(|thread| {
                let summary = self.summary(thread, cx);
                let (group, key) = match &summary.status {
                    ThreadStatus::Working(_) => (0, u64::MAX - thread.last_run_started()),
                    ThreadStatus::Waiting => {
                        let place = self.waiting.iter().position(|id| *id == thread.id());
                        (1, place.map_or(u64::MAX, |place| place as u64))
                    }
                    _ => (2, u64::MAX - summary.last_activity),
                };
                (group, key, summary)
            })
            .collect();
        rows.sort_by_key(|(group, key, _)| (*group, *key));
        rows.into_iter().map(|(_, _, summary)| summary).collect()
    }

    /// One thread's row, or `None` if there is no such thread.
    pub fn summary_of(&self, id: ThreadId, cx: &App) -> Option<ThreadSummary> {
        self.find(id).map(|thread| self.summary(thread, cx))
    }

    /// Thread `id` as the open thread shows it, or `None` if there is no
    /// such thread.
    pub fn thread(&self, id: ThreadId, cx: &App) -> Option<ThreadView> {
        let thread = self.find(id)?;
        let session = self.session.upgrade()?;
        let editor = session.read(cx).editor();
        let status = self.status(thread, cx);
        let question = thread.open_question();
        let stopped = thread.stopped_reply();
        let messages = thread
            .record
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                let mut view = self.message_view(message, editor);
                if let (Some(turn), ThreadStatus::Working(progress)) = (thread.turn(), &status)
                    && turn.reply == index
                {
                    view.activity = Some(progress.clone());
                    view.changes = None;
                }
                view.waiting = thread.waiting_request() == Some(index);
                view.can_dismiss = question == Some(index);
                view.can_retry = stopped == Some(index);
                view
            })
            .collect();
        let queued = thread
            .queued()
            .map(|(id, message)| MessageView {
                queued: Some(id),
                ..self.message_view(message, editor)
            })
            .collect();
        let record = &thread.record;
        Some(ThreadView {
            id,
            title: record.title.clone(),
            origin: record.origin,
            choice: Choice {
                model: record.model,
                thinking: record.thinking,
            },
            model_name: record
                .reported_model
                .clone()
                .unwrap_or_else(|| record.model.label().to_lowercase()),
            messages,
            queued,
            can_follow: thread.actor().is_some(),
            can_stop: thread.is_working() || thread.waiting_request().is_some(),
            can_delete: !thread.is_working(),
            status,
        })
    }

    /// Stops thread `id`'s run, or cancels its waiting request; its queued
    /// messages are dropped. The run ends as `stopped`.
    pub fn stop(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        let Some(thread) = self.find_mut(id) else {
            return;
        };
        if !thread.is_working() {
            thread.cancel_request(None);
            self.waiting.retain(|waiting| *waiting != id);
            cx.notify();
            return;
        }
        if thread.stop(cx) {
            self.after_turn(id, cx);
        }
        cx.notify();
    }

    /// Thread `id`'s stopped turn `serial` has not ended: its process is
    /// ended, and the thread's slot goes to the next one.
    fn stop_overdue(&mut self, id: ThreadId, serial: u64, cx: &mut Context<Self>) {
        let changes = self.changes_of(id, cx);
        let Some(thread) = self.find_mut(id) else {
            return;
        };
        if thread.end_overdue(serial, changes) {
            self.after_turn(id, cx);
            cx.notify();
        }
    }

    /// Stops every thread of this project, and cancels every waiting
    /// request.
    pub fn stop_every_thread(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ThreadId> = self.threads.iter().map(Thread::id).collect();
        for id in ids {
            self.stop(id, cx);
        }
    }

    /// Stops the thread working on history run `run` (Stop on a run group).
    /// Nothing happens if no thread works on it.
    pub fn stop_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        let owner = self
            .threads
            .iter()
            .find(|thread| thread.working_run() == Some(run))
            .map(Thread::id);
        if let Some(id) = owner {
            self.stop(id, cx);
        }
    }

    /// Whether history run `run` is a thread's working run, so Stop on its
    /// group applies. A run no thread owns (an MCP client's) cannot be
    /// stopped from here.
    pub fn can_stop_run(&self, run: RunId) -> bool {
        self.threads
            .iter()
            .any(|thread| thread.working_run() == Some(run))
    }

    /// Sends the request of thread `id`'s latest reply again, with the
    /// thread's current model and thinking. Applies only while that reply's
    /// run stopped or failed ([`MessageView::can_retry`]).
    pub fn retry(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        let Some(thread) = self.find(id) else {
            return;
        };
        let Some(reply) = thread.stopped_reply() else {
            return;
        };
        let Some(request) = thread.record.messages[..reply]
            .iter()
            .rev()
            .find(|message| message.author == Author::You)
        else {
            return;
        };
        let again = Message {
            text: request.text.clone(),
            comment: request.comment,
            selection: request.selection.clone(),
            images: request.images.clone(),
            ..Message::new(Author::You, "")
        };
        self.send_message(id, again, cx);
    }

    /// Ends thread `id`'s open question without an answer: the actor leaves
    /// and the thread rests.
    pub fn dismiss_question(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        if let Some(thread) = self.find_mut(id) {
            thread.dismiss_question();
            cx.notify();
        }
    }

    /// Removes thread `id`'s queued message `queued` unsent, or its last
    /// queued message with `None`. Nothing happens if that message is no
    /// longer queued (it was sent meanwhile).
    pub fn cancel_queued(
        &mut self,
        id: ThreadId,
        queued: Option<QueuedId>,
        cx: &mut Context<Self>,
    ) {
        if let Some(thread) = self.find_mut(id) {
            thread.cancel_queued(queued);
            cx.notify();
        }
    }

    /// Renames thread `id`. A blank title is ignored.
    pub fn rename(&mut self, id: ThreadId, title: &str, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        if let Some(thread) = self.find_mut(id) {
            thread.record.title = title.to_owned();
            thread.save();
            cx.notify();
        }
    }

    /// Deletes thread `id`, its messages and its images. The changes it made
    /// stay in the file and in history. Nothing happens while it works.
    pub fn delete(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        let Some(index) = self.threads.iter().position(|thread| thread.id() == id) else {
            return;
        };
        if self.threads[index].is_working() {
            return;
        }
        let thread = self.threads.remove(index);
        thread.record.delete(thread.state_folder());
        self.waiting.retain(|waiting| *waiting != id);
        cx.notify();
    }

    /// Sets the model thread `id` uses from its next message; a working run
    /// keeps the one it started with. It also becomes the choice for new
    /// threads.
    pub fn set_model(&mut self, id: ThreadId, model: Model, cx: &mut Context<Self>) {
        if let Some(thread) = self.find_mut(id) {
            thread.record.model = model;
            thread.save();
        }
        let choice = new_thread_choice(cx);
        choose_for_new_threads(Choice { model, ..choice }, cx);
        cx.notify();
    }

    /// Sets the thinking level thread `id` uses from its next message; a
    /// working run keeps the one it started with. It also becomes the
    /// choice for new threads.
    pub fn set_thinking(&mut self, id: ThreadId, thinking: Thinking, cx: &mut Context<Self>) {
        if let Some(thread) = self.find_mut(id) {
            thread.record.thinking = thinking;
            thread.save();
        }
        let choice = new_thread_choice(cx);
        choose_for_new_threads(Choice { thinking, ..choice }, cx);
        cx.notify();
    }

    /// Reverts history run `run` as one step, as the person, whether or not
    /// its actor is still in the file.
    pub fn revert_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.run_as_person("history.revert_run", json!({ "run": run.0 }), cx);
    }

    /// Makes the person's view follow thread `id`'s actor. Nothing happens
    /// when it is not in the file.
    pub fn follow(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        if let Some(actor) = self.find(id).and_then(Thread::actor) {
            self.run_as_person("view.follow", json!({ "actor": actor }), cx);
        }
    }

    /// The thread tied to `comment` (started by an @Claude there), with its
    /// status, for the comment popover.
    pub fn thread_for_comment(&self, comment: CommentId, cx: &App) -> Option<ThreadSummary> {
        let thread = self.comment_thread(comment)?;
        Some(self.summary(thread, cx))
    }

    /// What agent actor `actor` is doing while its run works, in the
    /// activity words of DESIGN.md §7.3, for its name tag.
    pub fn activity_of(&self, actor: ActorId) -> Option<String> {
        self.threads
            .iter()
            .filter_map(Thread::turn)
            .find(|turn| turn.actor == Some(actor))
            .map(|turn| turn.activity.clone())
    }

    /// The agent actors in the file, each with its thread: the threads'
    /// in the order their runs started, then the one an MCP client works
    /// through (no thread owns it).
    pub fn agent_actors(&self) -> Vec<AgentActor> {
        let mut actors: Vec<(u64, AgentActor)> = self
            .threads
            .iter()
            .filter_map(|thread| {
                Some((
                    thread.last_run_started(),
                    AgentActor {
                        actor: thread.actor()?,
                        thread: Some((thread.id(), thread.record.title.clone())),
                    },
                ))
            })
            .collect();
        actors.sort_by_key(|(started, _)| *started);
        let client = self
            .advertised
            .as_ref()
            .and_then(|(tools, _)| tools.actor())
            .map(|actor| AgentActor {
                actor,
                thread: None,
            });
        actors
            .into_iter()
            .map(|(_, actor)| actor)
            .chain(client)
            .collect()
    }

    /// How many threads are working.
    pub fn working_count(&self) -> usize {
        self.threads
            .iter()
            .filter(|thread| thread.is_working())
            .count()
    }

    /// Whether any thread is working (the project tab's marker).
    pub fn is_working(&self) -> bool {
        self.working_count() > 0
    }

    /// MCP servers Claude Code reported when a thread's process last
    /// started.
    pub fn mcp_servers(&self) -> &[McpServerStatus] {
        &self.mcp_servers
    }

    fn new(session: &Entity<Session>, cx: &mut Context<Self>) -> Self {
        let (remote, project_folder, state_folder) = {
            let session = session.read(cx);
            (
                session.remote(),
                session.folder().to_owned(),
                session.state_folder(),
            )
        };
        let advertised_tools = Arc::new(EditorTools::for_clients(remote.clone()));
        let advertised = match ToolServer::start(advertised_tools.clone()) {
            Ok(mut server) => {
                if let Err(error) = server.advertise_in(&state_folder) {
                    eprintln!("misketch: could not advertise the MCP endpoint: {error}");
                }
                Some((advertised_tools, server))
            }
            Err(error) => {
                eprintln!("misketch: could not start the MCP server: {error}");
                None
            }
        };
        let discovery = cx.observe_global::<Discovery>(|agent, cx| {
            agent.start_waiting(cx);
            cx.notify();
        });
        let session_changes = cx.observe(session, |_, _, cx| cx.notify());
        // Globals are not dropped when the app quits, so Claude Code is
        // stopped here; closing the project drops the agent, which stops it
        // too.
        let quitting = cx.on_app_quit(|agent, _| {
            agent.stop_processes();
            async {}
        });
        let comments = cx.subscribe(session, |agent, _, event: &SessionEvent, cx| match *event {
            SessionEvent::Mentioned {
                mention: Mention::Agent,
                comment,
                message,
            } => agent.answer_in_comment(CommentMessage { comment, message }, cx),
            SessionEvent::Comments => agent.answer_questions_in_comments(cx),
            _ => {}
        });
        let choice = new_thread_choice(cx);
        let state_folder = Arc::new(state_folder);
        let threads = store::load_all(&state_folder, choice.model, choice.thinking)
            .into_iter()
            .map(|record| Thread::new(record, state_folder.clone()))
            .collect();
        let (storing, unsaved) = async_channel::unbounded::<Unsaved>();
        let images_folder = state_folder.clone();
        let saving = cx.spawn(async move |agent: WeakEntity<Agent>, cx| {
            while let Ok(job) = unsaved.recv().await {
                let folder = images_folder.clone();
                let (message, problems) = cx
                    .background_executor()
                    .spawn(async move { job.save_images(&folder) })
                    .await;
                let delivered = agent.update(cx, |agent, cx| {
                    agent.unsaved -= 1;
                    agent.deliver(message, problems, cx);
                });
                if delivered.is_err() {
                    break;
                }
            }
        });
        Self {
            session: session.downgrade(),
            state_folder,
            project_folder,
            remote,
            threads,
            waiting: VecDeque::new(),
            advertised,
            mcp_servers: Vec::new(),
            storing,
            unsaved: 0,
            _saving: saving,
            _subscriptions: vec![discovery, session_changes, comments, quitting],
        }
    }

    fn find(&self, id: ThreadId) -> Option<&Thread> {
        self.threads.iter().find(|thread| thread.id() == id)
    }

    fn find_mut(&mut self, id: ThreadId) -> Option<&mut Thread> {
        self.threads.iter_mut().find(|thread| thread.id() == id)
    }

    fn comment_thread(&self, comment: CommentId) -> Option<&Thread> {
        self.threads
            .iter()
            .find(|thread| thread.record.origin == Origin::Comment { comment })
    }

    fn create_thread(&mut self, origin: Origin, request: &str, cx: &mut Context<Self>) -> ThreadId {
        let choice = new_thread_choice(cx);
        let id = store::new_id(self.threads.iter().map(|thread| &thread.record.id));
        let mut record = Record::new(id, origin, choice.model, choice.thinking);
        record.title = store::title_from(request);
        self.threads
            .push(Thread::new(record, self.state_folder.clone()));
        id
    }

    /// Sends the person's `request` in thread `id`, with the selection
    /// chip as it is now. Its images are saved as files off the UI thread
    /// first; a message sent meanwhile waits behind it.
    fn submit(&mut self, id: ThreadId, mut request: Request, cx: &mut Context<Self>) {
        let selection = self
            .session
            .upgrade()
            .and_then(|session| SelectionChip::of(session.read(cx).editor(), &request.selection));
        let images = request.take_images();
        let message = Message {
            selection,
            ..Message::new(Author::You, request.text.trim())
        };
        if images.is_empty() && self.unsaved == 0 {
            self.send_message(id, message, cx);
            return;
        }
        let unsaved = Unsaved {
            thread: id,
            message,
            images,
        };
        if self.storing.try_send(unsaved).is_ok() {
            self.unsaved += 1;
        }
    }

    /// A message whose images were saved (those in `problems` could not
    /// be): each problem is noted in the thread, then the message is sent.
    fn deliver(
        &mut self,
        (id, message): (ThreadId, Message),
        problems: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(thread) = self.find_mut(id)
            && !problems.is_empty()
        {
            for problem in problems {
                thread.push(thread::notice(problem));
            }
            thread.save();
        }
        self.send_message(id, message, cx);
    }

    /// Sends a person's message in thread `id`: queued while the thread
    /// works or waits, otherwise added and started as soon as a slot is
    /// free.
    fn send_message(&mut self, id: ThreadId, message: Message, cx: &mut Context<Self>) {
        let Some(thread) = self.find_mut(id) else {
            return;
        };
        if thread.add_request(message) == Added::Waiting {
            self.waiting.push_back(id);
            self.start_waiting(cx);
        }
        cx.notify();
    }

    /// Starts waiting threads, in order, while slots are free and Claude
    /// Code is found.
    fn start_waiting(&mut self, cx: &mut Context<Self>) {
        match Discovery::result(cx) {
            None => {}
            Some(Ok(_)) => {
                while self.working_count() < WORKING_LIMIT {
                    let Some(id) = self.waiting.pop_front() else {
                        break;
                    };
                    self.start_turn(id, cx);
                }
            }
            Some(Err(problem)) => {
                for id in std::mem::take(&mut self.waiting) {
                    if let Some(thread) = self.find_mut(id) {
                        thread.cancel_request(Some(problem.clone()));
                    }
                }
            }
        }
    }

    /// Starts thread `id`'s waiting request now. When it cannot start, or
    /// its run ends at once, the thread's slot goes on: its next queued
    /// message, or another thread.
    fn start_turn(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        self.begin_turn(id, cx);
        if self.find(id).is_some_and(|thread| !thread.is_working()) {
            self.after_turn(id, cx);
        }
        cx.notify();
    }

    fn begin_turn(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        let Some(Ok(claude)) = Discovery::result(cx) else {
            return;
        };
        let Some(session) = self.session.upgrade() else {
            return;
        };
        let Some(message) = self.find(id).and_then(Thread::pending_message).cloned() else {
            return;
        };
        let (text, comment_mark) = {
            let editor = session.read(cx).editor();
            let mut note = context::describe_view(editor);
            if let Some(selection) = &message.selection {
                note.push_str(&context::describe_selection(editor, &selection.layers()));
            }
            if let Some(origin) = message.comment {
                note.push_str(&context::describe_comment(editor, origin));
            }
            let origin = self.find(id).map(|thread| thread.record.origin);
            (
                format!("{note}{}", message.text),
                origin.and_then(|origin| latest_in_comment(editor, origin)),
            )
        };
        let images = message
            .images
            .iter()
            .map(|image| image.path(&self.state_folder))
            .collect();
        let project_folder = self.project_folder.clone();
        let remote = self.remote.clone();
        let Some(thread) = self.find_mut(id) else {
            return;
        };
        thread.begin_turn(
            Launch {
                claude: &claude,
                project_folder: &project_folder,
                remote,
                text,
                images,
                request: message.text.clone(),
                comment_mark,
            },
            cx,
        );
    }

    /// The actor of thread `id`'s turn `serial` joined and its prompt was
    /// read: send it.
    fn run_begun(
        &mut self,
        id: ThreadId,
        serial: u64,
        started: Option<(ActorId, RunId)>,
        prompt: Result<misketch_agent::Prompt, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.find_mut(id) else {
            return;
        };
        if thread.run_begun(serial, started, prompt) == After::TurnEnded {
            self.after_turn(id, cx);
        }
        cx.notify();
    }

    /// History entries thread `id`'s working run has made so far.
    fn changes_of(&self, id: ThreadId, cx: &App) -> usize {
        let run = self.find(id).and_then(Thread::working_run);
        self.session
            .upgrade()
            .map_or(0, |session| run_changes(session.read(cx).editor(), run))
    }

    /// An event from thread `id`'s Claude Code process.
    fn thread_event(&mut self, id: ThreadId, event: Event, cx: &mut Context<Self>) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        if let Event::Started(info) = &event {
            self.mcp_servers = info.mcp_servers.clone();
        }
        let observed = {
            let editor = session.read(cx).editor();
            let thread = self.find(id);
            let origin = thread.map(|thread| thread.record.origin);
            Observed {
                activity: match &event {
                    Event::ToolStarted { name, input, .. } => {
                        Some(describe_tool_call(editor, name, input))
                    }
                    _ => None,
                },
                changes: run_changes(editor, thread.and_then(Thread::working_run)),
                asked_in_comment: matches!(event, Event::TurnFinished(_))
                    && thread.is_some_and(|thread| {
                        asked_in_comment(editor, thread.record.origin, thread.comment_mark())
                    }),
                comment_latest: origin.and_then(|origin| latest_in_comment(editor, origin)),
            }
        };
        let streamed = matches!(event, Event::TextDelta(_));
        let Some(thread) = self.find_mut(id) else {
            return;
        };
        match thread.on_event(event, observed) {
            After::Nothing => {}
            After::TurnEnded => self.after_turn(id, cx),
            After::SendAgain => self.start_turn(id, cx),
        }
        if streamed {
            cx.emit(AgentEvent::ReplyGrew(id));
        } else {
            cx.notify();
        }
    }

    /// Thread `id`'s turn ended: its next queued message goes now (the
    /// thread keeps its slot), or it rests and a waiting thread starts.
    fn after_turn(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        if let Some(thread) = self.find_mut(id)
            && !thread.is_working()
        {
            if thread.take_next_queued() {
                self.start_turn(id, cx);
            } else {
                thread.rest(cx);
            }
        }
        self.start_waiting(cx);
    }

    /// Thread `id` has been quiet for a while: its process stops.
    fn thread_idle(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        if let Some(thread) = self.find_mut(id)
            && thread.idle_out()
        {
            thread.rest(cx);
        }
    }

    /// Stops every Claude Code process now and waits for them, together.
    fn stop_processes(&mut self) {
        let stopping: Vec<_> = self
            .threads
            .iter_mut()
            .filter_map(Thread::take_process)
            .map(|session| std::thread::spawn(move || session.stop()))
            .collect();
        for stop in stopping {
            let _ = stop.join();
        }
        thread::wait_for_stopping();
    }

    /// A person wrote to Claude in a comment (an @Claude, or an answer to
    /// its question there): starts the comment's thread, or continues it.
    /// A message already handled (a mention re-announced by an edit) is
    /// ignored.
    fn answer_in_comment(&mut self, origin: CommentMessage, cx: &mut Context<Self>) {
        self.send_from_comment(&[origin], cx);
    }

    /// Sends what a person wrote in a comment, one or more messages there
    /// (several answers to a question go as one message), in the comment's
    /// thread: started now if it has none. Messages already handled are
    /// left out.
    fn send_from_comment(&mut self, messages: &[CommentMessage], cx: &mut Context<Self>) {
        let messages: Vec<CommentMessage> = messages
            .iter()
            .copied()
            .filter(|message| !self.handled(*message))
            .collect();
        let Some(&origin) = messages.last() else {
            return;
        };
        let Some(session) = self.session.upgrade() else {
            return;
        };
        let texts: Vec<String> = messages
            .iter()
            .filter_map(|message| context::comment_request(session.read(cx).editor(), *message))
            .collect();
        if texts.is_empty() {
            return;
        }
        let text = texts.join("\n\n");
        let message = Message {
            comment: Some(origin),
            ..Message::new(Author::You, text.clone())
        };
        let id = match self.comment_thread(origin.comment) {
            Some(thread) => thread.id(),
            None => self.create_thread(
                Origin::Comment {
                    comment: origin.comment,
                },
                &text,
                cx,
            ),
        };
        self.send_message(id, message, cx);
    }

    /// While a comment's thread needs an answer, a person's replies in
    /// that comment written after the question reach Claude without a
    /// mention, together as one message.
    fn answer_questions_in_comments(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        let mut answers: Vec<Vec<CommentMessage>> = Vec::new();
        {
            let editor = session.read(cx).editor();
            for thread in &self.threads {
                let Origin::Comment { comment } = thread.record.origin else {
                    continue;
                };
                if thread.open_question().is_none() {
                    continue;
                }
                let Some(pinned) = editor.comments().get(comment) else {
                    continue;
                };
                // Only what was written after the question answers it:
                // after the comment's latest message when it was asked
                // (known until a restart), Claude's latest reply there, and
                // what the thread already has.
                let last_handled = thread
                    .record
                    .messages
                    .iter()
                    .filter_map(|message| message.comment)
                    .map(|origin| origin.message)
                    .max();
                let claude_last = pinned
                    .replies
                    .iter()
                    .filter(|reply| reply.author_kind == ActorKind::Agent)
                    .map(|reply| reply.id)
                    .max();
                let after = [thread.question_asked_after(), claude_last, last_handled]
                    .into_iter()
                    .flatten()
                    .max();
                let replies: Vec<CommentMessage> = pinned
                    .replies
                    .iter()
                    .filter(|reply| reply.author_kind == ActorKind::Human)
                    .filter(|reply| after.is_none_or(|after| reply.id > after))
                    .map(|reply| CommentMessage {
                        comment,
                        message: reply.id,
                    })
                    .collect();
                if !replies.is_empty() {
                    answers.push(replies);
                }
            }
        }
        for replies in answers {
            self.send_from_comment(&replies, cx);
        }
    }

    /// Whether a thread already has this comment message, sent or queued.
    fn handled(&self, origin: CommentMessage) -> bool {
        self.threads.iter().any(|thread| {
            thread
                .record
                .messages
                .iter()
                .chain(thread.queued().map(|(_, message)| message))
                .any(|message| message.comment == Some(origin))
        })
    }

    fn summary(&self, thread: &Thread, cx: &App) -> ThreadSummary {
        ThreadSummary {
            id: thread.id(),
            title: thread.record.title.clone(),
            status: self.status(thread, cx),
            last_activity: thread.record.last_activity,
            origin: thread.record.origin,
        }
    }

    fn status(&self, thread: &Thread, cx: &App) -> ThreadStatus {
        if let Some(turn) = thread.turn() {
            let changes = self.session.upgrade().map_or(0, |session| {
                run_changes(session.read(cx).editor(), turn.run)
            });
            return ThreadStatus::Working(Progress {
                activity: turn.activity.clone(),
                changes,
                seconds: turn.started.elapsed().as_secs(),
            });
        }
        if thread.waiting_request().is_some() {
            return ThreadStatus::Waiting;
        }
        if thread.open_question().is_some() {
            return ThreadStatus::NeedsAnswer;
        }
        if thread.stopped_reply().is_some() {
            return ThreadStatus::Stopped;
        }
        ThreadStatus::Resting {
            changes: thread
                .record
                .messages
                .iter()
                .map(|message| message.changes)
                .sum(),
        }
    }

    fn message_view(&self, message: &Message, editor: &Editor) -> MessageView {
        let changes = (message.author == Author::Claude && message.changes > 0).then(|| {
            let run = message
                .run
                .map(RunId)
                .filter(|run| editor.history().run(*run).is_some());
            Changes {
                count: message.changes,
                run,
                reverted: run
                    .and_then(|run| editor.history().run(run))
                    .is_some_and(|run| run.reverted),
            }
        });
        MessageView {
            author: message.author,
            text: message.text.clone(),
            time: message.time,
            problem: message.problem,
            comment: message.comment.map(|origin| origin.comment),
            selection: message.selection.clone(),
            images: message
                .images
                .iter()
                .map(|image| ImageView {
                    path: image.path(&self.state_folder),
                    name: image.name.clone(),
                    size: image.size,
                })
                .collect(),
            activity: None,
            waiting: false,
            changes,
            can_dismiss: false,
            can_retry: false,
            queued: None,
        }
    }

    fn run_as_person(
        &mut self,
        id: &'static str,
        arguments: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        session.update(cx, |session, cx| {
            if let Err(error) = session.run_json(id, arguments, cx) {
                eprintln!("misketch: {id} failed: {error}");
            }
        });
    }
}

/// Whether this run asked the person a question in the comment a thread
/// answers: the comment's last message is Claude's, written after `since`
/// (the comment's latest message when the run began), and ends with a
/// question mark.
fn asked_in_comment(editor: &Editor, origin: Origin, since: Option<CommentId>) -> bool {
    let Origin::Comment { comment } = origin else {
        return false;
    };
    editor
        .comments()
        .get(comment)
        .and_then(|pinned| pinned.replies.last())
        .is_some_and(|last| {
            last.author_kind == ActorKind::Agent
                && since.is_none_or(|since| last.id > since)
                && last.body.trim_end().ends_with('?')
        })
}

/// The id of the latest message in the comment a thread answers: its last
/// reply, or the comment itself. `None` for a thread not from a comment, or
/// a comment that is gone.
fn latest_in_comment(editor: &Editor, origin: Origin) -> Option<CommentId> {
    let Origin::Comment { comment } = origin else {
        return None;
    };
    let pinned = editor.comments().get(comment)?;
    Some(
        pinned
            .replies
            .last()
            .map_or(pinned.message.id, |last| last.id),
    )
}

/// History entries `run` has made so far.
fn run_changes(editor: &Editor, run: Option<RunId>) -> usize {
    run.map_or(0, |run| editor.history().run_entries(run).count())
}

impl SelectionChip {
    /// The chip for `layers` as they are now in `editor`: the layer's name
    /// and type for one, `N layers` for more. `None` for none, or when none
    /// of them exists.
    pub fn of(editor: &Editor, layers: &[misketch_core::NodeId]) -> Option<SelectionChip> {
        let document = editor.document();
        let existing: Vec<_> = layers
            .iter()
            .copied()
            .filter(|id| document.node(*id).is_some())
            .collect();
        match existing.as_slice() {
            [] => None,
            [layer] => {
                let node = document.node(*layer)?;
                // An unnamed layer reads as its kind, as in the layer list.
                let name = if node.name.is_empty() {
                    node.kind.label().to_owned()
                } else {
                    node.name.clone()
                };
                Some(SelectionChip::Layer {
                    layer: *layer,
                    name,
                    node_kind: node.kind,
                })
            }
            layers => Some(SelectionChip::Layers {
                layers: layers.to_vec(),
            }),
        }
    }
}

impl Unsaved {
    /// Saves the images as files of the thread, off the UI thread. Returns
    /// the message with the images that were saved, and a notice for each
    /// one that could not be (the message goes without it).
    fn save_images(self, state_folder: &Path) -> ((ThreadId, Message), Vec<String>) {
        let mut message = self.message;
        let mut problems = Vec::new();
        for image in &self.images {
            match store::store_image(state_folder, self.thread, image.name(), image.bytes()) {
                Ok(stored) => message.images.push(stored),
                Err(error) => problems.push(format!(
                    "Could not save {} ({error}), so the message was sent without it.",
                    image.name()
                )),
            }
        }
        ((self.thread, message), problems)
    }
}

/// The model and thinking level a new thread starts with: the last choice
/// made anywhere in the app, Opus and Medium before any.
pub fn new_thread_choice(cx: &App) -> Choice {
    let settings = cx.try_global::<Settings>().copied().unwrap_or_default();
    Choice {
        model: settings.thread_model,
        thinking: settings.thread_thinking,
    }
}

/// Sets the model and thinking level new threads start with (the
/// composer's selects while the thread list is shown). Kept app-wide.
pub fn choose_for_new_threads(choice: Choice, cx: &mut App) {
    if cx.try_global::<Settings>().is_none() {
        return;
    }
    Settings::change(cx, |settings| {
        settings.thread_model = choice.model;
        settings.thread_thinking = choice.thinking;
    });
}

/// Every open project's agent, by session.
#[derive(Default)]
struct Agents(HashMap<EntityId, Entity<Agent>>);

impl Global for Agents {}

/// Stops every thread of every project, in every window, and cancels every
/// waiting request: `Esc` twice and `agent.stop` (DESIGN.md §7.5).
pub fn stop_all(cx: &mut App) {
    let agents: Vec<Entity<Agent>> = cx
        .try_global::<Agents>()
        .map(|agents| agents.0.values().cloned().collect())
        .unwrap_or_default();
    for agent in agents {
        agent.update(cx, |agent, cx| agent.stop_every_thread(cx));
    }
}

/// Watches for Escape pressed twice in quick succession, once per app.
fn install_double_escape(cx: &mut App) {
    if cx.try_global::<DoubleEscape>().is_some() {
        return;
    }
    let mut last: Option<Instant> = None;
    let subscription = cx.observe_keystrokes(move |event, _, cx| {
        if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() {
            last = None;
            return;
        }
        let now = Instant::now();
        if last.is_some_and(|previous| now - previous <= DOUBLE_ESCAPE) {
            last = None;
            stop_all(cx);
        } else {
            last = Some(now);
        }
    });
    cx.set_global(DoubleEscape(subscription));
}

struct DoubleEscape(
    #[expect(dead_code, reason = "kept alive for the app's lifetime")] Subscription,
);

impl Global for DoubleEscape {}

/// Finding Claude Code, once per app, off the UI thread.
#[derive(Default)]
struct Discovery {
    result: Option<Result<ClaudeCode, String>>,
    started: bool,
}

impl Global for Discovery {}

impl Discovery {
    fn start(cx: &mut App) {
        if cx.default_global::<Discovery>().started {
            return;
        }
        cx.default_global::<Discovery>().started = true;
        let find = cx
            .background_executor()
            .spawn(async { ClaudeCode::find().map_err(|error| error.to_string()) });
        cx.spawn(async move |cx| {
            let result = find.await;
            cx.update(|cx| {
                cx.update_global::<Discovery, _>(|discovery, _| discovery.result = Some(result))
            });
        })
        .detach();
    }

    /// Claude Code, why it cannot be used, or `None` while still looking.
    fn result(cx: &App) -> Option<Result<ClaudeCode, String>> {
        cx.try_global::<Discovery>()
            .and_then(|discovery| discovery.result.clone())
    }
}

/// Whether Claude Code is missing, with what to do, for the Threads empty
/// state. `None` while still looking or when it was found.
pub fn claude_problem(cx: &App) -> Option<String> {
    match Discovery::result(cx) {
        Some(Err(message)) => Some(message),
        _ => None,
    }
}
