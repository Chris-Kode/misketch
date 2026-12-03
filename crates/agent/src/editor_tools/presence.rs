//! When the agent actor is in the file: it joins for a run or a tool call,
//! and leaves on its own once the work is over (DESIGN.md §7.3), so a
//! finished thread leaves no cursor behind.
//!
//! One worker thread per [`super::EditorTools`] owns this state and does all
//! the waiting: the 4 s linger after a run, and the quiet period that ends
//! an external client's run. Callers send it requests; the editor is reached
//! only through [`EditorAccess::call`], from the worker's thread.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use misketch_editor::{AGENT_NAME, ActorId, ActorKind, Editor, RunId, RunOutcome, Status};
use serde_json::json;

use super::EditorAccess;

/// How long a finished run's tag (`done · N changes`, `stopped`) shows
/// before the actor leaves (DESIGN.md §7.3), and how long an actor that
/// joined only for tool calls stays after the last one.
const LINGER: Duration = Duration::from_secs(4);
/// How long without edits before an external client's run ends.
const CLIENT_QUIET: Duration = Duration::from_secs(8);

/// Why a tool call outside a requested run did nothing.
pub(super) const RUN_OVER: &str = "The run was stopped. Nothing ran.";
/// Why a tool call did nothing once the file is gone.
pub(super) const FILE_CLOSED: &str = "The file was closed. Nothing ran.";

/// What happens to tool calls made outside a run opened with
/// [`Presence::begin_run`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OutsideRuns {
    /// They are refused: the conversation's host opens a run for each
    /// request, so a call after it ended (one still travelling when the run
    /// was stopped) must not change the file.
    Refused,
    /// They are an external client's work: its edits are grouped into runs
    /// named after the client, each ending after a quiet period.
    ClientRuns,
}

/// How a run ended, which decides what the agent's tag shows and whether it
/// stays in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunEnd {
    /// The request is done: the tag shows `done · N changes` for 4 s, then
    /// the actor leaves.
    Done,
    /// The run was stopped or failed: the tag shows `stopped` for 4 s, then
    /// the actor leaves.
    Stopped,
    /// The run finished with a question for the person: the tag shows
    /// `needs an answer` and the actor stays at the object until the next
    /// run begins or it is told to leave.
    NeedsAnswer,
}

/// The handle callers hold; the worker does the work.
pub(super) struct Presence {
    requests: Sender<Request>,
    actor: Arc<Mutex<Option<ActorId>>>,
}

/// One tool call while it runs: the actor stays in the file until it ends.
pub(super) struct Visit<'a> {
    presence: &'a Presence,
    actor: ActorId,
}

impl Visit<'_> {
    /// The agent's actor, in the file for the length of the call.
    pub(super) fn actor(&self) -> ActorId {
        self.actor
    }
}

impl Drop for Visit<'_> {
    fn drop(&mut self) {
        let _ = self.presence.requests.send(Request::CallEnded);
    }
}

enum Request {
    Visit(Sender<Result<ActorId, &'static str>>),
    CallEnded,
    NoteEdit(Sender<bool>),
    BeginRun(String, Sender<Option<(ActorId, RunId)>>),
    EndRun(RunEnd),
    Leave,
    SetClient(String),
}

impl Presence {
    /// Starts the worker for the editor behind `access`, treating calls
    /// outside requested runs as `outside_runs` says. Nobody joins yet.
    pub(super) fn start<A: EditorAccess>(access: A, outside_runs: OutsideRuns) -> Self {
        let (requests, receiver) = mpsc::channel();
        let actor = Arc::new(Mutex::new(None));
        let worker = Worker {
            access,
            actor: actor.clone(),
            calls: 0,
            run: None,
            needs_answer: false,
            leave_at: None,
            client: None,
            outside_runs,
        };
        // Without a worker every request finds the channel closed, which
        // reads as a closed file: tool calls fail with a message, nothing
        // hangs.
        let _ = thread::Builder::new()
            .name("misketch-agent-presence".into())
            .spawn(move || worker.serve(&receiver));
        Self { requests, actor }
    }

    /// The agent's actor while it is in the file.
    pub(super) fn actor(&self) -> Option<ActorId> {
        *lock(&self.actor)
    }

    /// Starts a tool call: joins the file if needed and keeps the actor
    /// there until the returned visit is dropped.
    ///
    /// # Errors
    ///
    /// Why the call cannot run, as the message the tool returns: the editor
    /// is gone, or the call came outside a requested run where those are
    /// refused.
    pub(super) fn visit(&self) -> Result<Visit<'_>, &'static str> {
        let actor = self.ask(Request::Visit).unwrap_or(Err(FILE_CLOSED))?;
        Ok(Visit {
            presence: self,
            actor,
        })
    }

    /// Notes that the visiting actor is about to edit, and says whether it
    /// may: inside a requested run it may; outside one, an external
    /// client's edit joins a run named after the client (opened now if
    /// needed, before this returns), and any other edit is refused (the
    /// run was stopped while the call was on its way).
    pub(super) fn note_edit(&self) -> bool {
        self.ask(Request::NoteEdit).unwrap_or(false)
    }

    /// See [`super::EditorTools::begin_run`].
    pub(super) fn begin_run(&self, request: String) -> Option<(ActorId, RunId)> {
        self.ask(|reply| Request::BeginRun(request, reply))?
    }

    /// See [`super::EditorTools::end_run`].
    pub(super) fn end_run(&self, end: RunEnd) {
        let _ = self.requests.send(Request::EndRun(end));
    }

    /// See [`super::EditorTools::leave`].
    pub(super) fn leave(&self) {
        let _ = self.requests.send(Request::Leave);
    }

    /// Names the external client whose edits are grouped into runs.
    pub(super) fn set_client(&self, client: &str) {
        let _ = self.requests.send(Request::SetClient(client.to_owned()));
    }

    fn ask<R>(&self, request: impl FnOnce(Sender<R>) -> Request) -> Option<R> {
        let (reply, answer) = mpsc::channel();
        self.requests.send(request(reply)).ok()?;
        answer.recv().ok()
    }
}

/// The state behind [`Presence`], owned by its thread.
struct Worker<A> {
    access: A,
    /// Mirrors the actor for [`Presence::actor`].
    actor: Arc<Mutex<Option<ActorId>>>,
    /// Tool calls in progress.
    calls: usize,
    run: Option<OpenRun>,
    /// The last run ended with a question; the actor stays.
    needs_answer: bool,
    /// When the actor leaves, unless something brings it back to work.
    leave_at: Option<Instant>,
    /// The external client's name, for the runs opened for its edits.
    client: Option<String>,
    outside_runs: OutsideRuns,
}

enum OpenRun {
    /// Opened by the host for a request.
    Requested,
    /// Opened for an external client's edits; ends after a quiet period.
    Client { run: RunId, last_edit: Instant },
}

impl<A: EditorAccess> Worker<A> {
    /// Answers requests until every handle is gone, then leaves the file.
    fn serve(mut self, requests: &Receiver<Request>) {
        loop {
            let request = match self.deadline() {
                Some(deadline) => {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    match requests.recv_timeout(wait) {
                        Ok(request) => Some(request),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match requests.recv() {
                    Ok(request) => Some(request),
                    Err(_) => break,
                },
            };
            match request {
                Some(request) => self.handle(request),
                None => self.on_time(),
            }
        }
        self.leave();
    }

    fn handle(&mut self, request: Request) {
        match request {
            Request::Visit(reply) => {
                let refused = self.outside_runs == OutsideRuns::Refused
                    && !matches!(self.run, Some(OpenRun::Requested));
                if refused {
                    let _ = reply.send(Err(RUN_OVER));
                    return;
                }
                self.leave_at = None;
                let actor = self.join();
                if actor.is_some() {
                    self.calls += 1;
                }
                let _ = reply.send(actor.ok_or(FILE_CLOSED));
            }
            Request::CallEnded => {
                self.calls = self.calls.saturating_sub(1);
                if self.calls == 0 && self.run.is_none() && !self.needs_answer {
                    self.leave_at = Some(Instant::now() + LINGER);
                }
            }
            Request::NoteEdit(reply) => {
                let allowed = self.note_edit();
                let _ = reply.send(allowed);
            }
            Request::BeginRun(request, reply) => {
                let _ = reply.send(self.begin_run(request));
            }
            Request::EndRun(end) => self.end_run(end),
            Request::Leave => self.leave(),
            Request::SetClient(client) => self.client = Some(client),
        }
    }

    /// The next moment something is due: a client's run going quiet, or
    /// the actor leaving.
    fn deadline(&self) -> Option<Instant> {
        let quiet = match self.run {
            Some(OpenRun::Client { last_edit, .. }) => Some(last_edit + CLIENT_QUIET),
            _ => None,
        };
        [quiet, self.leave_at].into_iter().flatten().min()
    }

    fn on_time(&mut self) {
        let now = Instant::now();
        if let Some(OpenRun::Client { run, last_edit }) = self.run
            && now >= last_edit + CLIENT_QUIET
        {
            self.run = None;
            if let Some(actor) = self.actor() {
                self.access.call(move |editor| {
                    // Someone may have ended it, or the host opened its own.
                    if editor.history().open_run(actor) == Some(run) {
                        editor.end_run(actor, RunOutcome::Done);
                    }
                });
            }
            self.leave_at = Some(now + LINGER);
        }
        if self.leave_at.is_some_and(|at| now >= at) {
            if self.calls == 0 && self.run.is_none() && !self.needs_answer {
                self.leave();
            } else {
                self.leave_at = None;
            }
        }
    }

    fn actor(&self) -> Option<ActorId> {
        *lock(&self.actor)
    }

    /// The actor in the file, joining first (where the person is looking)
    /// if it is not there. `None` if the editor is gone.
    fn join(&mut self) -> Option<ActorId> {
        let current = self.actor();
        let actor = self.access.call(move |editor| match current {
            Some(actor) if editor.actor(actor).is_some() => actor,
            _ => {
                let actor = editor.join(ActorKind::Agent, AGENT_NAME);
                look_where_the_person_looks(editor, actor);
                actor
            }
        });
        if actor != current {
            // A new actor has no run and no question pending.
            self.run = None;
            self.needs_answer = false;
        }
        *lock(&self.actor) = actor;
        actor
    }

    fn begin_run(&mut self, request: String) -> Option<(ActorId, RunId)> {
        self.leave_at = None;
        self.needs_answer = false;
        let actor = self.join()?;
        let run = self
            .access
            .call(move |editor| {
                // Claude starts where the person is looking, so screenshots
                // and "this page" mean what the person sees.
                look_where_the_person_looks(editor, actor);
                editor.begin_run(actor, request)
            })
            .flatten()?;
        self.run = Some(OpenRun::Requested);
        Some((actor, run))
    }

    fn end_run(&mut self, end: RunEnd) {
        self.run = None;
        let Some(actor) = self.actor() else { return };
        let outcome = match end {
            RunEnd::Done | RunEnd::NeedsAnswer => RunOutcome::Done,
            RunEnd::Stopped => RunOutcome::Stopped,
        };
        let asks = end == RunEnd::NeedsAnswer;
        self.access.call(move |editor| {
            editor.end_run(actor, outcome);
            if asks {
                let status = json!({ "status": Status::NeedsAnswer });
                let _ = editor.run_json(actor, "presence.set_status", status);
            }
        });
        self.needs_answer = asks;
        self.leave_at = (!asks).then(|| Instant::now() + LINGER);
    }

    /// Whether the visiting actor may edit now; see [`Presence::note_edit`].
    fn note_edit(&mut self) -> bool {
        match &mut self.run {
            Some(OpenRun::Requested) => return true,
            Some(OpenRun::Client { last_edit, .. }) => {
                *last_edit = Instant::now();
                return true;
            }
            None if self.outside_runs == OutsideRuns::Refused => return false,
            None => {}
        }
        let Some(actor) = self.actor() else {
            return false;
        };
        self.needs_answer = false;
        let request = match &self.client {
            Some(client) => format!("Changes from {client}"),
            None => "Changes from an MCP client".to_owned(),
        };
        let opened = self
            .access
            .call(move |editor| match editor.history().open_run(actor) {
                Some(_) => None,
                None => editor.begin_run(actor, request),
            })
            .flatten();
        self.run = opened.map(|run| OpenRun::Client {
            run,
            last_edit: Instant::now(),
        });
        true
    }

    /// The actor leaves the file now. A no-op when it is not there.
    fn leave(&mut self) {
        self.run = None;
        self.needs_answer = false;
        self.leave_at = None;
        // Released before calling into the editor: the editor's thread
        // reads the actor too, and would wait on this lock forever.
        let actor = lock(&self.actor).take();
        if let Some(actor) = actor {
            self.access.call(move |editor| editor.leave(actor));
        }
    }
}

/// Puts `actor` on the person's page with the person's view.
fn look_where_the_person_looks(editor: &mut Editor, actor: ActorId) {
    let you = editor.you();
    let Some((page, viewport)) = editor.actor(you).map(|you| (you.page, you.viewport)) else {
        return;
    };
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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
