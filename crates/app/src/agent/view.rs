//! What callers read about threads: the list's rows, the open thread with
//! its messages and the controls that apply, and the words of each status
//! (DESIGN.md §7.3, §8 *Thread row*, *Open thread*, §10). Plain values, so
//! a view can keep them while it draws.

use std::path::PathBuf;

use misketch_agent::{Model, Thinking};
use misketch_editor::{ActorId, CommentId, RunId};

use super::{Author, Origin, SelectionChip, ThreadId};

/// The model and thinking level a thread runs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// The model.
    pub model: Model,
    /// The thinking level.
    pub thinking: Thinking,
}

/// What a working thread is doing, for its activity line: `editing · 4
/// changes · 12s`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    /// The activity words of DESIGN.md §7.3 (`reading Header`, `creating 12
    /// layers`, `working`).
    pub activity: String,
    /// History entries the run has made so far.
    pub changes: usize,
    /// Seconds since the run started.
    pub seconds: u64,
}

impl Progress {
    /// The activity line, `<activity> · N changes · Ns` (`1m 12s` past a
    /// minute). The UI truncates the activity first.
    pub fn words(&self) -> String {
        let time = match self.seconds {
            seconds if seconds < 60 => format!("{seconds}s"),
            seconds => format!("{}m {}s", seconds / 60, seconds % 60),
        };
        format!("{} · {} · {time}", self.activity, changes(self.changes))
    }
}

/// Where a thread stands (DESIGN.md §8, *Thread row*).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadStatus {
    /// A run is working.
    Working(Progress),
    /// Its request waits for a free slot (or for Claude Code to be found).
    Waiting,
    /// Its last reply asks a question the person has not answered or
    /// dismissed.
    NeedsAnswer,
    /// Its last run was stopped or failed.
    Stopped,
    /// Nothing is going on; `changes` counts every run's changes.
    Resting {
        /// History entries made by all of the thread's runs.
        changes: usize,
    },
}

impl ThreadStatus {
    /// The status words, the same everywhere: `editing · 4 changes · 12s`,
    /// `waiting`, `needs an answer`, `stopped`, `3 changes`, `no changes`.
    pub fn words(&self) -> String {
        match self {
            ThreadStatus::Working(progress) => progress.words(),
            ThreadStatus::Waiting => "waiting".to_owned(),
            ThreadStatus::NeedsAnswer => "needs an answer".to_owned(),
            ThreadStatus::Stopped => "stopped".to_owned(),
            ThreadStatus::Resting { changes: 0 } => "no changes".to_owned(),
            ThreadStatus::Resting { changes: count } => changes(*count),
        }
    }

    /// Whether a run is working.
    pub fn is_working(&self) -> bool {
        matches!(self, ThreadStatus::Working(_))
    }
}

/// One row of the thread list.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadSummary {
    /// The thread.
    pub id: ThreadId,
    /// Its title.
    pub title: String,
    /// Where it stands.
    pub status: ThreadStatus,
    /// When something last happened in it, in milliseconds since the Unix
    /// epoch.
    pub last_activity: u64,
    /// Where it was started.
    pub origin: Origin,
}

impl ThreadSummary {
    /// The row's status line: the status words, with `in a comment · `
    /// before a resting status of a thread started in a comment.
    pub fn status_line(&self) -> String {
        let in_comment = matches!(self.origin, Origin::Comment { .. });
        match &self.status {
            ThreadStatus::Working(_) | ThreadStatus::Waiting => self.status.words(),
            status if in_comment => format!("in a comment · {}", status.words()),
            status => status.words(),
        }
    }
}

/// An open thread, as the Threads panel shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadView {
    /// The thread.
    pub id: ThreadId,
    /// Its title.
    pub title: String,
    /// Where it was started.
    pub origin: Origin,
    /// Where it stands.
    pub status: ThreadStatus,
    /// The model and thinking level for its next message.
    pub choice: Choice,
    /// The model line under the title: the model id Claude Code reported
    /// for the last run (`claude-opus-4-5`), or the chosen alias (`opus`)
    /// until it has reported.
    pub model_name: String,
    /// Messages, oldest first.
    pub messages: Vec<MessageView>,
    /// Messages waiting for the working run to end, in sending order, each
    /// with its [`MessageView::queued`] id.
    pub queued: Vec<MessageView>,
    /// Whether the thread's actor is in the file, so Follow applies.
    pub can_follow: bool,
    /// Whether Stop applies (it works or waits).
    pub can_stop: bool,
    /// Whether it can be deleted (not while it works).
    pub can_delete: bool,
}

/// One message of an open thread, with the controls that apply to it.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageView {
    /// Who wrote it.
    pub author: Author,
    /// The text; empty while a reply has not started.
    pub text: String,
    /// When it was written, in milliseconds since the Unix epoch.
    pub time: u64,
    /// Whether it reports a problem (warning icon, `--danger`).
    pub problem: bool,
    /// The comment it came from (`· in a comment` links to the pin).
    pub comment: Option<CommentId>,
    /// The selection chip a person's message carried.
    pub selection: Option<SelectionChip>,
    /// The reference images a person's message carried.
    pub images: Vec<ImageView>,
    /// The working reply's activity line; Follow and Stop go with it.
    pub activity: Option<Progress>,
    /// A person's request waiting for a slot: the waiting note
    /// ([`super::WAITING_NOTE`]) and Stop go under it.
    pub waiting: bool,
    /// A finished run's changes line.
    pub changes: Option<Changes>,
    /// The reply asks a question: Dismiss applies.
    pub can_dismiss: bool,
    /// The latest reply, whose run stopped or failed: Retry applies.
    pub can_retry: bool,
    /// A queued message's id, for Cancel ([`super::Agent::cancel_queued`]);
    /// `None` for a sent message.
    pub queued: Option<QueuedId>,
}

/// Identifies a queued message within its thread for as long as it is
/// queued, however the queue changes around it; ids are not reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QueuedId(pub u64);

/// A finished run's changes, for `N changes · view in history`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Changes {
    /// History entries the run made.
    pub count: usize,
    /// The run while it is in this session's history (runs do not survive
    /// a restart): `view in history` and Revert run apply.
    pub run: Option<RunId>,
    /// Whether the run is reverted.
    pub reverted: bool,
}

impl Changes {
    /// `N changes`, singular for one.
    pub fn words(&self) -> String {
        changes(self.count)
    }
}

/// A reference image on a sent message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageView {
    /// The image file, for the thumbnail.
    pub path: PathBuf,
    /// Its name (`moodboard.png`, `Pasted image`), for the tooltip.
    pub name: String,
    /// Its size in pixels, when known, for the tooltip.
    pub size: Option<(u32, u32)>,
}

/// An agent actor in the file and the thread it works for, for the top
/// bar's avatars (`Follow Claude: <thread title>`, or `Follow Claude`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentActor {
    /// The actor.
    pub actor: ActorId,
    /// Its thread and the thread's title; `None` for the actor an MCP
    /// client works through, which no thread owns.
    pub thread: Option<(ThreadId, String)>,
}

/// `N changes`, singular for one.
pub(super) fn changes(count: usize) -> String {
    match count {
        1 => "1 change".to_owned(),
        count => format!("{count} changes"),
    }
}
