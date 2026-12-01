//! Claude as an actor in a project window: finds Claude Code, serves the
//! editor's tools to it, runs its conversation, and keeps the thread.
//!
//! One [`Agent`] exists per open project ([`Agent::for_session`]); the
//! thread panel and the command bar's "Ask Claude" reach the same one. Each
//! message the person sends becomes a run in the history (DESIGN.md §7):
//! Claude joins the file as an agent actor, its cursor and status show its
//! work, and the run can be stopped or reverted as one step.

mod context;
mod conversation;
mod mcp_command;
mod mcp_settings;
mod remote;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, BorrowAppContext, Context, Entity, EntityId, Global, Subscription, Task,
    WeakEntity,
};
use misketch_agent::{
    ClaudeCode, EditorTools, Event, McpServerStatus, Session as ClaudeSession, SessionOptions,
    ToolServer, TurnOutcome, TurnSummary,
};
use misketch_editor::{ActorId, ActorKind, CommentAnchor, CommentId, RunId, RunOutcome, Status};
use serde_json::json;

use conversation::Conversation;
pub use conversation::{Author, Message};
pub use mcp_command::run as serve_mcp;
pub use mcp_settings::dialog as mcp_settings_dialog;

use crate::session::{RemoteEditor, Session, SessionEvent};

/// Two presses of Escape within this time stop every run (DESIGN.md §7.5).
const DOUBLE_ESCAPE: Duration = Duration::from_millis(500);

/// Claude in one project window. See the module documentation.
pub struct Agent {
    session: WeakEntity<Session>,
    remote: RemoteEditor,
    state_folder: PathBuf,
    project_folder: PathBuf,
    tools: Arc<EditorTools<RemoteEditor>>,
    server: Option<ToolServer>,
    conversation: Conversation,
    live: Option<Live>,
    turn: Option<Turn>,
    /// Messages sent while a turn runs or Claude Code is still being found;
    /// each starts its own turn, in order.
    waiting: VecDeque<Request>,
    /// Claude's actor, once it has joined the file (right after the
    /// project opens, so @mentions resolve).
    actor: Option<ActorId>,
    mcp_servers: Vec<McpServerStatus>,
    _subscriptions: Vec<Subscription>,
}

/// A running Claude Code process and the task reading its events.
struct Live {
    session: Arc<ClaudeSession>,
    /// Whether it was started with `--resume`, so a failed resume can start
    /// over with a new conversation.
    resumed: bool,
    started: bool,
    _events: Task<()>,
}

/// The request being worked on.
struct Turn {
    /// The request, kept to send it again if Claude Code has to restart.
    request: Request,
    run: Option<RunId>,
    actor: Option<ActorId>,
    /// Index of Claude's reply in the conversation.
    reply: usize,
    /// Reply text of finished blocks; streaming deltas follow it.
    committed: String,
    stopping: bool,
    /// Claude Code reported a login problem; the reply already says so.
    authentication_failed: bool,
    started: Instant,
}

/// What the thread shows while a run is working.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// Claude's status in the file (`reading 12 layers`, `editing`).
    pub status: String,
    /// History entries the run has made so far.
    pub changes: usize,
    /// Seconds since the request was sent.
    pub seconds: u64,
}

impl Agent {
    /// The agent of the project `session` belongs to, created on first use.
    /// It lives as long as the session; closing the window stops Claude
    /// Code and the tool server.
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
        // Dropping the agent stops Claude Code and the tool server.
        cx.observe_release(session, move |_, cx| {
            cx.default_global::<Agents>().0.remove(&key);
        })
        .detach();
        agent
    }

    /// Sends the person's request to Claude ("Ask Claude" and the thread's
    /// composer). It starts a run as soon as Claude is free.
    pub fn ask(&mut self, request: &str, cx: &mut Context<Self>) {
        let request = request.trim();
        if request.is_empty() {
            return;
        }
        self.conversation
            .messages
            .push(Message::new(Author::You, request));
        self.save();
        self.waiting.push_back(Request {
            text: request.to_owned(),
            note: String::new(),
        });
        self.start_next_turn(cx);
        cx.notify();
    }

    /// The thread, oldest message first.
    pub fn messages(&self) -> &[Message] {
        &self.conversation.messages
    }

    /// Whether Claude is working on a request.
    pub fn is_working(&self) -> bool {
        self.turn.is_some()
    }

    /// The index of the reply being written, while Claude works.
    pub fn reply_in_progress(&self) -> Option<usize> {
        self.turn.as_ref().map(|turn| turn.reply)
    }

    /// The working run's status line, from Claude's state in the file.
    pub fn progress(&self, cx: &App) -> Option<Progress> {
        let turn = self.turn.as_ref()?;
        let session = self.session.upgrade()?;
        let editor = session.read(cx).editor();
        let actor = turn.actor.and_then(|actor| editor.actor(actor));
        let status = match actor.map(|actor| &actor.status) {
            Some(Status::Reading { layers }) => format!("reading {} layers", layers.len()),
            Some(Status::Editing) => "editing".to_owned(),
            Some(Status::Stopped) => "stopped".to_owned(),
            _ if turn.stopping => "stopping".to_owned(),
            _ => "thinking".to_owned(),
        };
        let changes = turn
            .run
            .map(|run| editor.history().run_entries(run).count())
            .unwrap_or(0);
        Some(Progress {
            status,
            changes,
            seconds: turn.started.elapsed().as_secs(),
        })
    }

    /// MCP servers Claude Code reported when the conversation started.
    pub fn mcp_servers(&self) -> &[McpServerStatus] {
        &self.mcp_servers
    }

    /// Stops the current run, keeping the conversation; requests waiting
    /// behind it are dropped. The run ends as `stopped`.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.waiting.clear();
        let Some(turn) = self.turn.as_mut() else {
            return;
        };
        turn.stopping = true;
        match &self.live {
            Some(live) => live.session.interrupt(),
            None => self.finish_turn(TurnEnd::Stopped(None), cx),
        }
        cx.notify();
    }

    /// Ends the conversation and starts a fresh one: Claude forgets what was
    /// said, and the thread is cleared. The file and its history are kept.
    pub fn new_conversation(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.live = None;
        self.turn = None;
        self.conversation = Conversation::default();
        self.mcp_servers.clear();
        self.save();
        cx.notify();
    }

    /// Reverts the run a message made, as one step, as the person.
    pub fn revert_run(&mut self, run: u64, cx: &mut Context<Self>) {
        self.run_as_person("history.revert_run", json!({ "run": run }), cx);
    }

    /// Makes the person's view follow Claude.
    pub fn follow(&mut self, cx: &mut Context<Self>) {
        if let Some(actor) = self.actor {
            self.run_as_person("view.follow", json!({ "actor": actor }), cx);
        }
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
        let tools = Arc::new(EditorTools::new(remote.clone()));
        let server = match ToolServer::start(tools.clone()) {
            Ok(mut server) => {
                if let Err(error) = server.advertise_in(&state_folder) {
                    eprintln!("misketch: could not advertise the MCP endpoint: {error}");
                }
                Some(server)
            }
            Err(error) => {
                eprintln!("misketch: could not start the MCP server: {error}");
                None
            }
        };
        let discovery = cx.observe_global::<Discovery>(|agent, cx| {
            agent.start_next_turn(cx);
            cx.notify();
        });
        let session_changes = cx.observe(session, |_, _, cx| cx.notify());
        // Globals are not dropped when the app quits, so Claude Code is
        // stopped here; closing the window drops the agent, which stops it
        // too.
        let quitting = cx.on_app_quit(|agent, _| {
            agent.live = None;
            async {}
        });
        let mentions = cx.subscribe(session, |agent, session, event: &SessionEvent, cx| {
            if let SessionEvent::Mentioned {
                actor,
                comment,
                message,
            } = *event
                && Some(actor) == agent.actor
            {
                agent.answer_mention(&session, comment, message, cx);
            }
        });
        // Claude joins the file when the project opens, so "@Claude" in a
        // comment names someone who is there.
        let joining = tools.clone();
        let join = cx
            .background_executor()
            .spawn(async move { joining.join() });
        cx.spawn(async move |agent, cx| {
            let actor = join.await;
            let _ = agent.update(cx, |agent, cx| {
                agent.actor = actor;
                cx.notify();
            });
        })
        .detach();
        Self {
            session: session.downgrade(),
            remote,
            conversation: Conversation::load(&state_folder),
            state_folder,
            project_folder,
            tools,
            server,
            live: None,
            turn: None,
            waiting: VecDeque::new(),
            actor: None,
            mcp_servers: Vec::new(),
            _subscriptions: vec![discovery, session_changes, mentions, quitting],
        }
    }

    /// Starts the next waiting request if Claude is free and found.
    fn start_next_turn(&mut self, cx: &mut Context<Self>) {
        if self.turn.is_some() || self.waiting.is_empty() {
            return;
        }
        let claude = match Discovery::result(cx) {
            None => return,
            Some(Ok(claude)) => claude,
            Some(Err(message)) => {
                self.waiting.clear();
                self.conversation.messages.push(Message::problem(message));
                self.save();
                cx.notify();
                return;
            }
        };
        let Some(server) = &self.server else {
            self.waiting.clear();
            self.conversation.messages.push(Message::problem(
                "misketch could not open a local port for Claude's tools. Restart misketch and try again.",
            ));
            self.save();
            cx.notify();
            return;
        };
        let Some(request) = self.waiting.pop_front() else {
            return;
        };
        let Some(session) = self.session.upgrade() else {
            return;
        };

        let view = context::describe_view(session.read(cx).editor());
        self.conversation
            .messages
            .push(Message::new(Author::Claude, ""));
        self.turn = Some(Turn {
            request: request.clone(),
            run: None,
            actor: None,
            reply: self.conversation.messages.len() - 1,
            committed: String::new(),
            stopping: false,
            authentication_failed: false,
            started: Instant::now(),
        });
        if self.live.is_none() {
            self.start_claude(&claude, server.endpoint().clone(), cx);
        }
        let tools = self.tools.clone();
        let remote = self.remote.clone();
        let you_view = view.clone();
        let opening = request.text.clone();
        let begin = cx.background_executor().spawn(async move {
            let actor = tools.join()?;
            let run = remote.call(move |editor| {
                let you = editor.you();
                let viewport = editor.actor(you).map(|you| (you.page, you.viewport));
                // Claude starts where the person is looking, so screenshots
                // and "this page" mean what the person sees.
                if let Some((page, viewport)) = viewport {
                    let _ = editor.run_json(actor, "page.switch", json!({ "page": page }));
                    let _ = editor.run_json(
                        actor,
                        "view.set",
                        json!({
                            "x": viewport.center.x, "y": viewport.center.y, "zoom": viewport.zoom,
                            "screen_width": viewport.size.width, "screen_height": viewport.size.height,
                        }),
                    );
                }
                editor.begin_run(actor, opening)
            })?;
            Some((actor, run))
        });
        cx.spawn(async move |agent, cx| {
            let started = begin.await;
            let _ = agent.update(cx, |agent, cx| {
                let Some(turn) = agent.turn.as_mut() else {
                    return;
                };
                if let Some((actor, run)) = started {
                    turn.actor = Some(actor);
                    turn.run = run;
                }
                let message = format!("{you_view}{}{}", request.note, request.text);
                let sent = agent.live.as_ref().map(|live| live.session.send(&message));
                if !matches!(sent, Some(Ok(()))) {
                    agent.finish_turn(
                        TurnEnd::Stopped(Some(
                            "Claude Code stopped before the message reached it. Send it again."
                                .into(),
                        )),
                        cx,
                    );
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn start_claude(
        &mut self,
        claude: &ClaudeCode,
        endpoint: misketch_agent::HttpEndpoint,
        cx: &mut Context<Self>,
    ) {
        let mut options = SessionOptions::new(self.project_folder.clone(), endpoint);
        options.resume = self.conversation.claude_session.clone();
        let resumed = options.resume.is_some();
        let session = match claude.start(&options) {
            Ok(session) => Arc::new(session),
            Err(error) => {
                self.conversation
                    .messages
                    .push(Message::problem(error.to_string()));
                return;
            }
        };
        let events = session.events();
        let pump = cx.spawn(async move |agent, cx| {
            while let Some(event) = events.next().await {
                if agent
                    .update(cx, |agent, cx| agent.on_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.live = Some(Live {
            session,
            resumed,
            started: false,
            _events: pump,
        });
    }

    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Started(info) => {
                if let Some(live) = self.live.as_mut() {
                    live.started = true;
                }
                self.conversation.claude_session = Some(info.session_id);
                // Each failing server is reported once per conversation, not
                // every time Claude Code starts again.
                let reported = &self.conversation.reported_servers;
                let failing: Vec<&McpServerStatus> = info
                    .mcp_servers
                    .iter()
                    .filter(|server| !server.is_connected() && server.name != "misketch")
                    .filter(|server| !reported.contains(&server.name))
                    .collect();
                let newly_reported: Vec<String> =
                    failing.iter().map(|server| server.name.clone()).collect();
                let failed: Vec<String> = failing
                    .into_iter()
                    .map(|server| match &server.error {
                        Some(error) => format!("{} ({error})", server.name),
                        None => server.name.clone(),
                    })
                    .collect();
                self.conversation.reported_servers.extend(newly_reported);
                self.mcp_servers = info.mcp_servers;
                if !failed.is_empty() {
                    let names = failed.join(", ");
                    let notice = Message::problem(format!(
                        "MCP server {names} did not connect, so its tools are missing from this conversation. Check it in MCP servers."
                    ));
                    // The notice goes before the reply being written.
                    let at = self
                        .turn
                        .as_ref()
                        .map_or(self.conversation.messages.len(), |turn| turn.reply);
                    self.conversation.messages.insert(at, notice);
                    if let Some(turn) = self.turn.as_mut() {
                        turn.reply += 1;
                    }
                }
                self.save();
            }
            Event::TextDelta(delta) => {
                if let Some(turn) = &self.turn
                    && let Some(reply) = self.conversation.messages.get_mut(turn.reply)
                {
                    reply.text.push_str(&delta);
                }
            }
            Event::Text(text) => {
                if let Some(turn) = self.turn.as_mut() {
                    if !turn.committed.is_empty() {
                        turn.committed.push_str("\n\n");
                    }
                    turn.committed.push_str(text.trim());
                    if let Some(reply) = self.conversation.messages.get_mut(turn.reply) {
                        reply.text = turn.committed.clone();
                    }
                }
            }
            Event::ToolStarted { .. } => {
                // The reply is Claude's final message: what it says after its
                // last tool call. Remarks between calls are working notes.
                if let Some(turn) = self.turn.as_mut() {
                    turn.committed.clear();
                    if let Some(reply) = self.conversation.messages.get_mut(turn.reply) {
                        reply.text.clear();
                    }
                }
            }
            Event::ToolFinished { .. } => {}
            Event::TurnFinished(summary) => self.turn_finished(summary, cx),
            Event::AuthenticationFailed { message } => {
                match self.turn.as_mut() {
                    Some(turn) => {
                        turn.authentication_failed = true;
                        if let Some(reply) = self.conversation.messages.get_mut(turn.reply) {
                            reply.text = message;
                            reply.problem = true;
                        }
                    }
                    None => self.conversation.messages.push(Message::problem(message)),
                }
                self.save();
            }
            Event::Exited { code, stderr } => self.claude_exited(code, stderr, cx),
        }
        cx.notify();
    }

    fn turn_finished(&mut self, summary: TurnSummary, cx: &mut Context<Self>) {
        let resume_failed = self
            .live
            .as_ref()
            .is_some_and(|live| live.resumed && !live.started);
        if resume_failed && matches!(summary.outcome, TurnOutcome::Failed { .. }) {
            // The saved conversation is gone from Claude Code (cleared, or a
            // different machine): start a new one and send the request again.
            self.restart_fresh(cx);
            return;
        }
        let authentication_failed = self
            .turn
            .as_ref()
            .is_some_and(|turn| turn.authentication_failed);
        let end = match summary.outcome {
            _ if authentication_failed => TurnEnd::Stopped(None),
            TurnOutcome::Success => TurnEnd::Done,
            TurnOutcome::Interrupted => TurnEnd::Stopped(None),
            TurnOutcome::MaxTurns => TurnEnd::Stopped(Some(
                "Claude reached its turn limit before finishing. Send a follow-up to continue."
                    .into(),
            )),
            TurnOutcome::Failed { reason } => {
                TurnEnd::Stopped(Some(format!("Claude stopped: {reason}")))
            }
        };
        if let (TurnEnd::Done, Some(turn)) = (&end, &self.turn)
            && let Some(reply) = self.conversation.messages.get_mut(turn.reply)
            && reply.text.trim().is_empty()
        {
            reply.text = summary.text;
        }
        self.finish_turn(end, cx);
    }

    fn claude_exited(&mut self, code: Option<i32>, stderr: String, cx: &mut Context<Self>) {
        let resume_failed = self
            .live
            .as_ref()
            .is_some_and(|live| live.resumed && !live.started);
        self.live = None;
        if self.turn.is_none() {
            return;
        }
        if resume_failed {
            self.restart_fresh(cx);
            return;
        }
        let detail = stderr.lines().last().unwrap_or_default().trim().to_owned();
        let code = code.map_or_else(|| "a signal".to_owned(), |code| format!("code {code}"));
        let message = if detail.is_empty() {
            format!("Claude Code exited with {code}. Send the message again to restart it.")
        } else {
            format!(
                "Claude Code exited with {code}: {detail}. Send the message again to restart it."
            )
        };
        self.finish_turn(TurnEnd::Stopped(Some(message)), cx);
    }

    /// Drops the saved Claude Code conversation and sends the current
    /// request again in a new one.
    fn restart_fresh(&mut self, cx: &mut Context<Self>) {
        self.live = None;
        self.conversation.claude_session = None;
        if let Some(turn) = self.turn.take() {
            if turn.reply < self.conversation.messages.len() {
                self.conversation.messages.remove(turn.reply);
            }
            self.waiting.push_front(turn.request);
            if let Some(actor) = turn.actor {
                let remote = self.remote.clone();
                cx.background_executor()
                    .spawn(async move {
                        remote.call(move |editor| editor.end_run(actor, RunOutcome::Stopped))
                    })
                    .detach();
            }
        }
        self.start_next_turn(cx);
    }

    /// Closes the run, records its change count on the reply and starts the
    /// next waiting request.
    fn finish_turn(&mut self, end: TurnEnd, cx: &mut Context<Self>) {
        let Some(turn) = self.turn.take() else { return };
        let (outcome, problem) = match end {
            TurnEnd::Done => (RunOutcome::Done, None),
            TurnEnd::Stopped(problem) => (RunOutcome::Stopped, problem),
        };
        let reply = self.conversation.messages.get_mut(turn.reply);
        let asks_question = reply
            .as_ref()
            .is_some_and(|reply| reply.text.trim_end().ends_with('?'));
        if let Some(reply) = reply {
            reply.run = turn.run.map(|run| run.0);
            if reply.text.trim().is_empty() {
                reply.text = match (&problem, outcome) {
                    (Some(_), _) => String::new(),
                    (None, RunOutcome::Stopped) => "Stopped.".to_owned(),
                    (None, RunOutcome::Done) => "Done.".to_owned(),
                };
            }
        }
        if let Some(problem) = problem {
            match self.conversation.messages.get_mut(turn.reply) {
                Some(reply) if reply.text.is_empty() => {
                    reply.text = problem;
                    reply.problem = true;
                }
                _ => self.conversation.messages.push(Message::problem(problem)),
            }
        }
        self.conversation
            .messages
            .retain(|message| !message.text.is_empty());
        self.save();

        if let (Some(actor), Some(run)) = (turn.actor, turn.run) {
            let remote = self.remote.clone();
            let reply = turn.reply;
            let changes = cx.background_executor().spawn(async move {
                remote.call(move |editor| {
                    editor.end_run(actor, outcome);
                    if asks_question && outcome == RunOutcome::Done {
                        let status = json!({ "status": { "state": "needs_answer" } });
                        let _ = editor.run_json(actor, "presence.set_status", status);
                    }
                    editor.history().run_entries(run).count()
                })
            });
            cx.spawn(async move |agent, cx| {
                let changes = changes.await.unwrap_or(0);
                let _ = agent.update(cx, |agent, cx| {
                    if let Some(message) = agent.conversation.messages.get_mut(reply)
                        && message.run == Some(run.0)
                    {
                        message.changes = changes;
                        agent.save();
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.start_next_turn(cx);
        cx.notify();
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

    /// Turns an @Claude in a comment into a request: the comment's text
    /// becomes the run, and Claude is told where it is pinned and to answer
    /// in the comment (DESIGN.md §2, rule 6).
    fn answer_mention(
        &mut self,
        session: &Entity<Session>,
        comment: CommentId,
        message: CommentId,
        cx: &mut Context<Self>,
    ) {
        let editor = session.read(cx).editor();
        let Some(thread) = editor.comments().get(comment) else {
            return;
        };
        let messages: Vec<_> = std::iter::once(&thread.message)
            .chain(&thread.replies)
            .collect();
        let Some(mention) = messages.iter().find(|candidate| candidate.id == message) else {
            return;
        };
        // Claude's own replies may name it; only people start runs.
        if mention.author_kind == ActorKind::Agent {
            return;
        }
        let document = editor.document();
        let place = match thread.anchor {
            CommentAnchor::Layer { layer, x, y } => {
                let name = document
                    .node(layer)
                    .map(|node| node.name.as_str())
                    .unwrap_or("");
                format!(
                    "on layer \"{name}\" (id {layer}), at {x:.0}, {y:.0} in the layer's own coordinates"
                )
            }
            CommentAnchor::Point { page, x, y } => {
                let name = document
                    .node(page)
                    .map(|node| node.name.as_str())
                    .unwrap_or("");
                format!("on page \"{name}\" (id {page}), at {x:.0}, {y:.0}")
            }
        };
        let conversation: Vec<String> = messages
            .iter()
            .map(|message| format!("- {}: {}", message.author, message.body))
            .collect();
        let id = comment.0;
        let note = format!(
            "<misketch_comment>\n{} mentioned you in comment {id}, pinned {place}. The thread so far:\n{}\n\
             Make the change at that spot. Then answer in the comment with comment.reply (comment {id}): \
             one or two sentences on what you did or what you need; they read it there.\n</misketch_comment>\n\n",
            mention.author,
            conversation.join("\n"),
        );
        let text = mention.body.trim().to_owned();
        let mut shown = Message::new(Author::You, text.clone());
        shown.comment = Some(comment.0);
        self.conversation.messages.push(shown);
        self.save();
        self.waiting.push_back(Request { text, note });
        self.start_next_turn(cx);
        cx.notify();
    }

    fn save(&self) {
        self.conversation.save(&self.state_folder);
    }
}

/// A request waiting for Claude: what the person asked (shown in the thread
/// and heading the run in history) and context only Claude reads.
#[derive(Clone)]
struct Request {
    text: String,
    note: String,
}

/// How a turn ended, with the problem to report if it did not finish.
enum TurnEnd {
    Done,
    Stopped(Option<String>),
}

/// Every open project's agent, by session.
#[derive(Default)]
struct Agents(HashMap<EntityId, Entity<Agent>>);

impl Global for Agents {}

/// Stops every run in every window: `Esc` twice (DESIGN.md §7.5).
pub fn stop_all(cx: &mut App) {
    let agents: Vec<Entity<Agent>> = cx
        .try_global::<Agents>()
        .map(|agents| agents.0.values().cloned().collect())
        .unwrap_or_default();
    for agent in agents {
        agent.update(cx, |agent, cx| agent.stop(cx));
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

/// Whether Claude Code is missing, with what to do, for the thread's empty
/// state. `None` while still looking or when it was found.
pub fn claude_problem(cx: &App) -> Option<String> {
    match Discovery::result(cx) {
        Some(Err(message)) => Some(message),
        _ => None,
    }
}
