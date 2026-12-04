//! One thread at work: its kept record, the request waiting to be sent, the
//! messages queued after the working run, and its live run (its own agent
//! actor and tool server, its own Claude Code process, and the turn being
//! answered). [`super::Agent`] decides when a thread may start; this module
//! knows how a request waits, how a run starts, reports and ends, and what
//! happens to the messages sent meanwhile.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gpui::{Context, Task};
use misketch_agent::{
    ClaudeCode, EditorTools, Event, MISKETCH_SERVER, Model, Prompt, RunEnd,
    Session as ClaudeSession, SessionInfo, SessionOptions, Thinking, ToolDraft, ToolServer,
    ToolSource, TurnOutcome, TurnSummary,
};
use misketch_editor::{ActorId, RunId};

use super::steps::RunLog;
use super::store::{Author, Message, Outcome, Record};
use super::{Agent, Happened, QueuedId};
use crate::session::RemoteEditor;

/// How long a thread's Claude Code process stays after its last run. The
/// next message starts it again with `--resume`.
const IDLE: Duration = Duration::from_secs(120);

/// How long a stopped run's process gets to answer the interrupt before it
/// is ended, so a process that hangs cannot keep its thread working.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// Shown when a resumed conversation is gone from Claude Code (DESIGN.md
/// §10).
const CONVERSATION_GONE: &str = "Claude Code no longer has this conversation, so Claude started a new one. The messages above stay here, but Claude does not see them.";

/// Shown when a stopped run's process did not answer (DESIGN.md §10).
const DID_NOT_STOP: &str =
    "Claude Code did not stop when asked, so misketch ended it. Retry to start it again.";

/// One thread. See the module documentation.
pub(super) struct Thread {
    pub record: Record,
    state_folder: Arc<PathBuf>,
    /// The index of a person's message that waits to be sent: for a free
    /// slot, or for Claude Code to be found.
    pending: Option<usize>,
    /// Messages sent while the thread works, sent in order after its run.
    queue: Vec<Queued>,
    /// The id the next queued message gets.
    next_queued: u64,
    turn: Option<Turn>,
    tools: Option<Tools>,
    live: Option<Live>,
    idle: Option<Task<()>>,
    /// Ends a stopped run whose process does not answer the interrupt.
    stop_deadline: Option<Task<()>>,
    /// Counts turns, so a late answer from an earlier turn is recognized.
    turns_begun: u64,
    /// How the turn that ended last ended, until the agent tells of it.
    ended: Option<Happened>,
    /// When the latest run started, in milliseconds since the Unix epoch:
    /// agent actors are listed in this order.
    last_run_started: u64,
}

/// A message waiting for the working run to end.
struct Queued {
    id: QueuedId,
    message: Message,
}

/// The turn being answered.
pub(super) struct Turn {
    serial: u64,
    pub run: Option<RunId>,
    pub actor: Option<ActorId>,
    /// The index of Claude's reply in the messages.
    pub reply: usize,
    /// Reply text of finished blocks; streaming deltas follow it.
    committed: String,
    /// What Claude is doing, in the activity words of DESIGN.md §7.3.
    pub activity: String,
    /// The prompt reached Claude Code, so a stop interrupts it.
    sent: bool,
    /// Claude Code reported a login problem; the reply already says so.
    authentication_failed: bool,
    pub started: Instant,
    /// The model it runs with, for a problem that names it.
    model: Model,
}

/// The agent actor and the tool server Claude Code reaches it through.
struct Tools {
    editor: Arc<EditorTools<RemoteEditor>>,
    server: ToolServer,
}

/// A running Claude Code process and the task reading its events.
struct Live {
    session: Arc<ClaudeSession>,
    model: Model,
    thinking: Thinking,
    /// What the process was started with has changed since: the next run
    /// starts another.
    outdated: bool,
    _events: Task<()>,
}

/// What starting a turn needs from outside the thread.
pub(super) struct Launch<'a> {
    pub claude: &'a ClaudeCode,
    pub project_folder: &'a Path,
    pub remote: RemoteEditor,
    /// The prompt's text, context notes included.
    pub text: String,
    /// The reference image files the message carried, read off the UI
    /// thread when the run begins.
    pub images: Vec<PathBuf>,
    /// The person's words, which head the run in history.
    pub request: String,
}

/// How a turn ended, with the problem to report if it did not finish.
pub(super) enum TurnEnd {
    /// It finished.
    Done,
    Stopped(Option<String>),
}

/// What the agent saw in the file when an event arrived.
pub(super) struct Observed {
    /// The tool call, for [`Event::ToolDrafting`] and
    /// [`Event::ToolStarted`].
    pub call: Option<Call>,
    /// History entries the working run has made so far.
    pub changes: usize,
}

/// A tool call as the agent describes it.
pub(super) struct Call {
    /// The activity words, for the name tag and the thread's status.
    pub activity: String,
    /// Where the tool comes from.
    pub source: ToolSource,
    /// The call's step label.
    pub label: String,
}

/// What became of a person's message given to [`Thread::add_request`].
#[derive(PartialEq, Eq)]
pub(super) enum Added {
    /// It waits for the working run (or the waiting request) to end.
    Queued,
    /// It is the thread's request now, waiting for a slot.
    Waiting,
}

/// What the agent does after a thread reported an event.
#[derive(PartialEq, Eq)]
pub(super) enum After {
    /// Nothing more.
    Nothing,
    /// The turn ended: start the thread's next message or another thread.
    TurnEnded,
    /// Claude Code started over without the old conversation: send the
    /// request again now.
    SendAgain,
}

impl Thread {
    pub fn new(record: Record, state_folder: Arc<PathBuf>) -> Self {
        Self {
            record,
            state_folder,
            pending: None,
            queue: Vec::new(),
            next_queued: 0,
            turn: None,
            tools: None,
            live: None,
            idle: None,
            stop_deadline: None,
            turns_begun: 0,
            ended: None,
            last_run_started: 0,
        }
    }

    pub fn id(&self) -> super::ThreadId {
        self.record.id
    }

    pub fn state_folder(&self) -> &Path {
        &self.state_folder
    }

    /// The turn being answered, while the thread works.
    pub fn turn(&self) -> Option<&Turn> {
        self.turn.as_ref()
    }

    /// Whether a run is working.
    pub fn is_working(&self) -> bool {
        self.turn.is_some()
    }

    /// The index of the person's request that waits for a slot, while it
    /// does.
    pub fn waiting_request(&self) -> Option<usize> {
        self.pending.filter(|_| self.turn.is_none())
    }

    /// The request that waits for a slot, to start it.
    pub fn pending_message(&self) -> Option<&Message> {
        self.pending
            .and_then(|index| self.record.messages.get(index))
    }

    /// When the latest run started, in milliseconds since the Unix epoch.
    pub fn last_run_started(&self) -> u64 {
        self.last_run_started
    }

    /// The messages waiting for the working run, in sending order.
    pub fn queued(&self) -> impl Iterator<Item = (QueuedId, &Message)> {
        self.queue.iter().map(|queued| (queued.id, &queued.message))
    }

    /// The thread's agent actor while it is in the file.
    pub fn actor(&self) -> Option<ActorId> {
        self.tools.as_ref().and_then(|tools| tools.editor.actor())
    }

    pub fn save(&self) {
        self.record.save(&self.state_folder);
    }

    /// Adds something said at the thread's pin that is not a request: before
    /// the reply being written, otherwise at the end.
    pub fn note(&mut self, message: Message) {
        self.record.last_activity = message.time.max(self.record.last_activity);
        self.insert_before_reply(message);
        self.save();
    }

    /// Adds a message at the end and notes the activity.
    pub fn push(&mut self, message: Message) {
        self.record.last_activity = message.time.max(self.record.last_activity);
        self.record.messages.push(message);
    }

    /// Takes a person's message: queued while the thread works or waits,
    /// otherwise added as the request that waits for a slot.
    pub fn add_request(&mut self, message: Message) -> Added {
        if self.turn.is_some() || self.pending.is_some() {
            self.queue.push(Queued {
                id: QueuedId(self.next_queued),
                message,
            });
            self.next_queued += 1;
            return Added::Queued;
        }
        self.push(message);
        self.pending = Some(self.record.messages.len() - 1);
        self.save();
        Added::Waiting
    }

    /// Makes the first queued message the request that waits, once the run
    /// has ended. Returns whether there was one.
    pub fn take_next_queued(&mut self) -> bool {
        if self.turn.is_some() || self.pending.is_some() || self.queue.is_empty() {
            return false;
        }
        let next = self.queue.remove(0);
        self.add_request(next.message);
        true
    }

    /// Removes the queued message `id` unsent, or the last one with `None`.
    /// A message that is no longer queued (sent meanwhile) is left alone.
    pub fn cancel_queued(&mut self, id: Option<QueuedId>) {
        let index = match id {
            Some(id) => self.queue.iter().position(|queued| queued.id == id),
            None => self.queue.len().checked_sub(1),
        };
        if let Some(index) = index {
            let queued = self.queue.remove(index);
            super::store::forget_images(
                &self.state_folder,
                &queued.message.images,
                &self.record.messages,
            );
        }
    }

    /// Cancels the request that waits for a slot, and the queued messages:
    /// the request is answered with `problem`, or with `Stopped.` Returns
    /// whether a request was waiting.
    pub fn cancel_request(&mut self, problem: Option<String>) -> bool {
        self.drop_queue();
        if self.turn.is_some() || self.pending.take().is_none() {
            return false;
        }
        self.push(match problem {
            Some(problem) => Message::problem(problem),
            None => Message {
                outcome: Some(Outcome::Stopped),
                ..Message::new(Author::Claude, "Stopped.")
            },
        });
        self.save();
        true
    }

    /// The last message, when it is a reply that asks a question nobody
    /// answered or dismissed.
    pub fn open_question(&self) -> Option<usize> {
        if self.turn.is_some() || self.pending.is_some() {
            return None;
        }
        let last = self.record.messages.len().checked_sub(1)?;
        (self.record.messages[last].outcome == Some(Outcome::Question)).then_some(last)
    }

    /// The last message, when it is a reply whose run stopped or failed.
    pub fn stopped_reply(&self) -> Option<usize> {
        if self.turn.is_some() || self.pending.is_some() {
            return None;
        }
        let last = self.record.messages.len().checked_sub(1)?;
        let message = &self.record.messages[last];
        (message.author == Author::Claude && message.outcome == Some(Outcome::Stopped))
            .then_some(last)
    }

    /// Ends the question without an answer: the actor leaves.
    pub fn dismiss_question(&mut self) {
        if let Some(index) = self.open_question() {
            self.record.messages[index].outcome = Some(Outcome::Done);
            if let Some(tools) = &self.tools {
                tools.editor.leave();
            }
            self.save();
        }
    }

    /// Starts a turn for the waiting request: Claude's reply is added, the
    /// actor joins and the images are read (off the UI thread), and the
    /// prompt is sent once Claude Code runs. Problems end the turn at once,
    /// reported in the thread.
    pub fn begin_turn(&mut self, launch: Launch, cx: &mut Context<Agent>) {
        self.pending = None;
        self.idle = None;
        self.turns_begun += 1;
        let serial = self.turns_begun;
        self.last_run_started = super::store::now_millis();
        self.push(Message {
            log: Some(RunLog::new(super::store::now_millis())),
            ..Message::new(Author::Claude, "")
        });
        self.turn = Some(Turn {
            serial,
            run: None,
            actor: None,
            reply: self.record.messages.len() - 1,
            committed: String::new(),
            activity: "working".to_owned(),
            sent: false,
            authentication_failed: false,
            started: Instant::now(),
            model: self.record.model,
        });
        if self.tools.is_none() {
            let editor = Arc::new(EditorTools::for_requests(launch.remote));
            match ToolServer::start(editor.clone()) {
                Ok(server) => self.tools = Some(Tools { editor, server }),
                Err(error) => {
                    eprintln!("misketch: could not start the MCP server: {error}");
                    self.finish_turn(
                        TurnEnd::Stopped(Some(
                            "misketch could not open a local port for Claude's tools. Restart misketch and try again."
                                .into(),
                        )),
                        0,
                    );
                    return;
                }
            }
        }
        if let Err(problem) = self.ensure_live(launch.claude, launch.project_folder, cx) {
            self.finish_turn(TurnEnd::Stopped(Some(problem)), 0);
            return;
        }
        let Some(tools) = self.tools.as_ref().map(|tools| tools.editor.clone()) else {
            return;
        };
        let id = self.id();
        let (text, images, request) = (launch.text, launch.images, launch.request);
        let begin = cx.background_executor().spawn(async move {
            let prompt = images
                .iter()
                .try_fold(Prompt::new(text), |prompt, image| {
                    prompt.with_image_file(image)
                })
                .map_err(|error| error.to_string());
            (tools.begin_run(request), prompt)
        });
        cx.spawn(async move |agent, cx| {
            let (started, prompt) = begin.await;
            let _ = agent.update(cx, |agent, cx| {
                agent.run_begun(id, serial, started, prompt, cx)
            });
        })
        .detach();
    }

    /// The actor joined and the run opened (or the file is gone), and the
    /// prompt was read: sends it. A run that opened for a turn already over
    /// is ended; a prompt that could not be read ends the turn.
    pub fn run_begun(
        &mut self,
        serial: u64,
        started: Option<(ActorId, RunId)>,
        prompt: Result<Prompt, String>,
    ) -> After {
        let current = self.turn.as_ref().is_some_and(|turn| turn.serial == serial);
        if !current {
            if started.is_some()
                && self.turn.is_none()
                && let Some(tools) = &self.tools
            {
                tools.editor.end_run(RunEnd::Stopped);
            }
            return After::Nothing;
        }
        let Some(turn) = self.turn.as_mut() else {
            return After::Nothing;
        };
        if let Some((actor, run)) = started {
            turn.actor = Some(actor);
            turn.run = Some(run);
        }
        let prompt = match prompt {
            Ok(prompt) => prompt,
            Err(problem) => {
                self.finish_turn(TurnEnd::Stopped(Some(problem)), 0);
                return After::TurnEnded;
            }
        };
        let sent = self.live.as_ref().map(|live| live.session.send(prompt));
        if matches!(sent, Some(Ok(()))) {
            turn.sent = true;
            return After::Nothing;
        }
        self.finish_turn(
            TurnEnd::Stopped(Some(
                "Claude Code stopped before the message reached it. Retry to send it again.".into(),
            )),
            0,
        );
        After::TurnEnded
    }

    /// Stops the working run: Claude Code is interrupted, or the turn ends
    /// at once when the prompt has not reached it yet. Queued messages are
    /// dropped. A process that has not ended the turn after a short grace
    /// is ended ([`Agent::stop_overdue`] calls [`Thread::end_overdue`]).
    /// Returns whether the turn already ended.
    pub fn stop(&mut self, cx: &mut Context<Agent>) -> bool {
        self.drop_queue();
        let Some(turn) = self.turn.as_ref() else {
            return false;
        };
        match (&self.live, turn.sent) {
            (Some(live), true) => {
                live.session.interrupt();
                let (id, serial) = (self.id(), turn.serial);
                self.stop_deadline = Some(cx.spawn(async move |agent, cx| {
                    cx.background_executor().timer(STOP_GRACE).await;
                    let _ = agent.update(cx, |agent, cx| agent.stop_overdue(id, serial, cx));
                }));
                false
            }
            _ => {
                self.finish_turn(TurnEnd::Stopped(None), 0);
                true
            }
        }
    }

    /// Turn `serial` was stopped and its process did not end it in time:
    /// the process is ended and the turn ends as stopped, saying so.
    /// Returns whether it ended the turn (not when the turn ended already).
    pub fn end_overdue(&mut self, serial: u64, changes: usize) -> bool {
        if !self.turn.as_ref().is_some_and(|turn| turn.serial == serial) {
            return false;
        }
        if let Some(live) = self.live.take() {
            stop_in_background(live.session);
        }
        self.finish_turn(TurnEnd::Stopped(Some(DID_NOT_STOP.into())), changes);
        true
    }

    /// Removes the queued messages and their images.
    fn drop_queue(&mut self) {
        for queued in std::mem::take(&mut self.queue) {
            super::store::forget_images(
                &self.state_folder,
                &queued.message.images,
                &self.record.messages,
            );
        }
    }

    /// Follows the working run's events, with what the agent saw in the
    /// file. Returns what the agent does next.
    pub fn on_event(&mut self, event: Event, observed: Observed) -> After {
        match event {
            Event::Started(info) => self.started(info),
            Event::TextDelta(delta) => {
                if let Some(turn) = &self.turn
                    && let Some(reply) = self.record.messages.get_mut(turn.reply)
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
                    if let Some(reply) = self.record.messages.get_mut(turn.reply) {
                        reply.text = turn.committed.clone();
                    }
                }
            }
            Event::ToolDrafting(draft) => self.step(draft.id, observed.call),
            Event::ToolStarted { id, .. } => {
                // The reply is Claude's final message: what it says after its
                // last tool call. Remarks between calls are working notes.
                if let Some(turn) = self.turn.as_mut() {
                    turn.committed.clear();
                    if let Some(reply) = self.record.messages.get_mut(turn.reply) {
                        reply.text.clear();
                    }
                }
                self.step(id, observed.call);
            }
            Event::ToolFinished {
                id,
                summary,
                is_error,
                ..
            } => {
                if let Some(tools) = &self.tools {
                    tools.editor.drop_draft(&id);
                }
                if let Some(log) = self.reply_log() {
                    log.finish(&id, is_error.then_some(summary), super::store::now_millis());
                }
            }
            Event::TurnFinished(summary) => return self.turn_finished(summary, observed.changes),
            Event::AuthenticationFailed { message } => {
                match self.turn.as_mut() {
                    Some(turn) => {
                        turn.authentication_failed = true;
                        if let Some(reply) = self.record.messages.get_mut(turn.reply) {
                            reply.text = message;
                            reply.problem = true;
                        }
                    }
                    None => self.push(Message::problem(message)),
                }
                self.save();
            }
            Event::Exited { code, stderr } => {
                return self.claude_exited(code, &stderr, observed.changes);
            }
        }
        After::Nothing
    }

    /// Claude is still writing a tool call: what the tools can already do
    /// with it, and the words for it. `None` when they say nothing.
    pub fn draft(&self, draft: &ToolDraft) -> Option<String> {
        self.tools.as_ref()?.editor.draft(draft)
    }

    /// Notes `call`, whose id is `id`, on the working reply.
    fn step(&mut self, id: String, call: Option<Call>) {
        let (Some(turn), Some(call)) = (self.turn.as_mut(), call) else {
            return;
        };
        turn.activity = call.activity;
        let reply = self.record.messages.get_mut(turn.reply);
        if let Some(log) = reply.and_then(|reply| reply.log.as_mut()) {
            log.begin(id, call.source, call.label, super::store::now_millis());
        }
    }

    /// The log of the reply being written.
    fn reply_log(&mut self) -> Option<&mut RunLog> {
        let turn = self.turn.as_ref()?;
        self.record.messages.get_mut(turn.reply)?.log.as_mut()
    }

    /// Notes on the reply being written what its run cost. Claude Code
    /// reports the conversation's cost so far, so the run's share is what it
    /// grew by.
    fn spent(&mut self, summary: &TurnSummary) {
        let total = summary.cost_usd;
        let cost = (total > 0.)
            .then(|| self.record.claude_cost.replace(total))
            .flatten()
            .map(|before| (total - before).max(0.));
        let usage = summary.usage;
        let tokens = usage.input_tokens
            + usage.output_tokens
            + usage.cache_read_input_tokens
            + usage.cache_creation_input_tokens;
        if let Some(log) = self.reply_log() {
            log.spent(cost, tokens);
        }
    }

    /// Arms the idle timer: after a quiet while the process stops, and the
    /// tool server goes once the actor has left.
    pub fn rest(&mut self, cx: &mut Context<Agent>) {
        if self.turn.is_some() || (self.live.is_none() && self.tools.is_none()) {
            return;
        }
        let id = self.id();
        self.idle = Some(cx.spawn(async move |agent, cx| {
            cx.background_executor().timer(IDLE).await;
            let _ = agent.update(cx, |agent, cx| agent.thread_idle(id, cx));
        }));
    }

    /// The idle timer fired: stops what nothing uses. Returns whether
    /// something is still kept (the actor waits on an answer).
    pub fn idle_out(&mut self) -> bool {
        if self.turn.is_some() {
            return false;
        }
        if let Some(live) = self.live.take() {
            stop_in_background(live.session);
        }
        if self.actor().is_none() {
            self.tools = None;
            return false;
        }
        true
    }

    /// The next run starts a new process, which reads what the project and
    /// the person allow as it is then.
    pub fn restart_for_next_run(&mut self) {
        if let Some(live) = &mut self.live {
            live.outdated = true;
        }
    }

    /// Stops the process now, for quitting or closing the project; the
    /// caller waits for the returned sessions to end.
    pub fn take_process(&mut self) -> Option<Arc<ClaudeSession>> {
        self.idle = None;
        self.live.take().map(|live| live.session)
    }

    fn ensure_live(
        &mut self,
        claude: &ClaudeCode,
        project_folder: &Path,
        cx: &mut Context<Agent>,
    ) -> Result<(), String> {
        let (model, thinking) = (self.record.model, self.record.thinking);
        if let Some(live) = &self.live {
            if live.model == model && live.thinking == thinking && !live.outdated {
                return Ok(());
            }
            // The person chose another model or thinking level: the next
            // run continues the conversation in a process that uses it.
            if let Some(live) = self.live.take() {
                stop_in_background(live.session);
            }
        }
        let Some(tools) = &self.tools else {
            return Err("misketch could not open a local port for Claude's tools. Restart misketch and try again.".into());
        };
        let mut options = SessionOptions::new(project_folder, tools.server.endpoint().clone());
        options.model = Some(model);
        options.thinking = Some(thinking);
        options.resume = self.record.claude_session.clone();
        if options.resume.is_none() {
            self.record.claude_cost = Some(0.);
        }
        let session = Arc::new(claude.start(&options).map_err(|error| error.to_string())?);
        let events = session.events();
        let id = self.id();
        let pump = cx.spawn(async move |agent, cx| {
            while let Some(event) = events.next().await {
                if agent
                    .update(cx, |agent, cx| agent.thread_event(id, event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.live = Some(Live {
            session,
            model,
            thinking,
            outdated: false,
            _events: pump,
        });
        Ok(())
    }

    fn started(&mut self, info: SessionInfo) {
        self.record.claude_session = Some(info.session_id.clone());
        if !info.model.is_empty() {
            self.record.reported_model = Some(info.model.clone());
        }
        // Each failing server is reported once per thread, not every time
        // Claude Code starts again.
        let reported = &self.record.reported_servers;
        let failing: Vec<_> = info
            .mcp_servers
            .iter()
            .filter(|server| !server.is_connected() && server.name != MISKETCH_SERVER)
            .filter(|server| !reported.contains(&server.name))
            .collect();
        let names: Vec<String> = failing.iter().map(|server| server.name.clone()).collect();
        let described: Vec<String> = failing
            .iter()
            .map(|server| match &server.error {
                Some(error) => format!("{} ({error})", server.name),
                None => server.name.clone(),
            })
            .collect();
        self.record.reported_servers.extend(names);
        if !described.is_empty() {
            let notice = notice(format!(
                "MCP server {} did not connect, so its tools are missing from this thread. Check it in MCP servers.",
                described.join(", ")
            ));
            self.insert_before_reply(notice);
        }
        self.save();
    }

    /// Puts a notice before the reply being written.
    fn insert_before_reply(&mut self, message: Message) {
        let at = self
            .turn
            .as_ref()
            .map_or(self.record.messages.len(), |turn| turn.reply);
        self.record.messages.insert(at, message);
        if let Some(turn) = self.turn.as_mut() {
            turn.reply += 1;
        }
        if let Some(pending) = self.pending.as_mut()
            && *pending >= at
        {
            *pending += 1;
        }
    }

    fn turn_finished(&mut self, summary: TurnSummary, changes: usize) -> After {
        if summary.outcome == TurnOutcome::ConversationNotFound {
            return self.start_over();
        }
        self.spent(&summary);
        let Some(turn) = &self.turn else {
            return After::Nothing;
        };
        let end = match summary.outcome {
            _ if turn.authentication_failed => TurnEnd::Stopped(None),
            TurnOutcome::Success => TurnEnd::Done,
            TurnOutcome::Interrupted => TurnEnd::Stopped(None),
            TurnOutcome::MaxTurns => TurnEnd::Stopped(Some(
                "Claude reached its turn limit before finishing. Send a follow-up to continue."
                    .into(),
            )),
            TurnOutcome::Failed { reason } if model_unavailable(&reason) => {
                // The reply holds Claude Code's own wording of it.
                if let Some(reply) = self.record.messages.get_mut(turn.reply) {
                    reply.text.clear();
                }
                TurnEnd::Stopped(Some(format!(
                    "{} is not available on your plan. Choose another model below and retry.",
                    turn.model.label()
                )))
            }
            TurnOutcome::Failed { reason } => {
                TurnEnd::Stopped(Some(format!("Claude stopped: {reason}")))
            }
            TurnOutcome::ConversationNotFound => unreachable!("handled above"),
        };
        if let (TurnEnd::Done, Some(reply)) = (&end, self.record.messages.get_mut(turn.reply))
            && reply.text.trim().is_empty()
        {
            reply.text = summary.text;
        }
        self.finish_turn(end, changes);
        After::TurnEnded
    }

    /// The process ended. During a turn that is a failure, reported with
    /// what Claude Code said; the conversation is kept, so Retry continues
    /// it.
    fn claude_exited(&mut self, code: Option<i32>, stderr: &str, changes: usize) -> After {
        self.live = None;
        if self.turn.is_none() {
            return After::Nothing;
        }
        let detail = stderr.lines().last().unwrap_or_default().trim().to_owned();
        let code = code.map_or_else(|| "a signal".to_owned(), |code| format!("code {code}"));
        let message = if detail.is_empty() {
            format!("Claude Code exited with {code}. Retry to start it again.")
        } else {
            format!("Claude Code exited with {code}: {detail}. Retry to start it again.")
        };
        self.finish_turn(TurnEnd::Stopped(Some(message)), changes);
        After::TurnEnded
    }

    /// Drops the saved Claude Code conversation, says so, and makes the
    /// current request pending again, to be sent in a new conversation.
    fn start_over(&mut self) -> After {
        if let Some(live) = self.live.take() {
            stop_in_background(live.session);
        }
        self.record.claude_session = None;
        let Some(turn) = self.turn.take() else {
            return After::Nothing;
        };
        if turn.reply < self.record.messages.len() {
            self.record.messages.remove(turn.reply);
        }
        if turn.actor.is_some()
            && let Some(tools) = &self.tools
        {
            tools.editor.end_run(RunEnd::Stopped);
        }
        // The request is the last person's message before the reply.
        let request = self.record.messages[..turn.reply.min(self.record.messages.len())]
            .iter()
            .rposition(|message| message.author == Author::You);
        self.push(notice(CONVERSATION_GONE));
        self.pending = request;
        self.save();
        After::SendAgain
    }

    /// Closes the run: records how it ended and its change count on the
    /// reply, reports a problem, and lets the actor's tag show the result.
    pub fn finish_turn(&mut self, end: TurnEnd, changes: usize) {
        let Some(turn) = self.turn.take() else { return };
        self.stop_deadline = None;
        let (stopped, problem) = match end {
            TurnEnd::Done => (false, None),
            TurnEnd::Stopped(problem) => (true, problem),
        };
        let mut asks_question = false;
        let made = changes;
        if let Some(reply) = self.record.messages.get_mut(turn.reply) {
            reply.run = turn.run.map(|run| run.0);
            reply.changes = changes;
            if let Some(log) = &mut reply.log {
                log.end(super::store::now_millis());
            }
            asks_question = !stopped && reply.text.trim_end().ends_with('?');
            reply.outcome = Some(match (stopped, asks_question) {
                (true, _) => Outcome::Stopped,
                (false, true) => Outcome::Question,
                (false, false) => Outcome::Done,
            });
            if reply.text.trim().is_empty() && problem.is_none() {
                reply.text = if stopped { "Stopped." } else { "Done." }.to_owned();
            }
        }
        if let Some(problem) = problem {
            match self.record.messages.get_mut(turn.reply) {
                Some(reply) if reply.text.trim().is_empty() => {
                    reply.text = problem;
                    reply.problem = true;
                }
                _ => self.push(Message::problem(problem)),
            }
        }
        self.record.messages.retain(|message| {
            !message.text.trim().is_empty() || !message.images.is_empty() || message.log.is_some()
        });
        self.record.last_activity = super::store::now_millis();
        self.ended = Some(match (stopped, asks_question) {
            (true, _) => Happened::Stopped,
            (false, true) => Happened::NeedsAnswer,
            (false, false) => Happened::Finished(made),
        });
        self.save();
        if turn.actor.is_some()
            && let Some(tools) = &self.tools
        {
            tools.editor.end_run(match (stopped, asks_question) {
                (true, _) => RunEnd::Stopped,
                (false, true) => RunEnd::NeedsAnswer,
                (false, false) => RunEnd::Done,
            });
        }
    }

    /// How the last turn ended, once.
    pub fn take_ended(&mut self) -> Option<Happened> {
        self.ended.take()
    }

    /// The working turn's run, for its change count.
    pub fn working_run(&self) -> Option<RunId> {
        self.turn.as_ref().and_then(|turn| turn.run)
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        if let Some(session) = self.take_process() {
            stop_in_background(session);
        }
    }
}

/// A notice in the thread that is not the end of a run.
pub(super) fn notice(text: impl Into<String>) -> Message {
    Message {
        problem: true,
        ..Message::new(Author::Claude, text)
    }
}

/// Whether Claude Code's failure says the chosen model cannot be used.
///
/// Claude Code 2.1.335 reports an unusable model as a failed turn whose text
/// reads "There's an issue with the selected model (…). It may not exist or
/// you may not have access to it." Its other wordings (a model not on the
/// plan, restricted by the organization, or not on the deployment) all say
/// "not available"; they are matched by those words, unverified.
fn model_unavailable(reason: &str) -> bool {
    let reason = reason.to_lowercase();
    reason.contains("issue with the selected model")
        || (reason.contains("not available")
            && (reason.contains("model") || reason.contains("plan")))
        || reason.contains("not available with the claude")
}

/// Processes being stopped in the background, so quitting can wait for
/// them ([`wait_for_stopping`]).
static STOPPING: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Ends a Claude Code process without making the UI thread wait for it.
/// [`wait_for_stopping`] waits for it.
pub(super) fn stop_in_background(session: Arc<ClaudeSession>) {
    let stopping = std::thread::Builder::new()
        .name("claude-code-stop".into())
        .spawn(move || session.stop());
    let mut handles = STOPPING.lock().unwrap_or_else(PoisonError::into_inner);
    handles.retain(|handle| !handle.is_finished());
    if let Ok(handle) = stopping {
        handles.push(handle);
    }
}

/// Waits until every process [`stop_in_background`] is ending has ended
/// (about a second at most), so none outlives the app.
pub(super) fn wait_for_stopping() {
    let handles = std::mem::take(&mut *STOPPING.lock().unwrap_or_else(PoisonError::into_inner));
    for handle in handles {
        let _ = handle.join();
    }
}
