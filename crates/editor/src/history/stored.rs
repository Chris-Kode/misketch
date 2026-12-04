//! The history as it is kept between sessions of one file: a header line
//! (counters, runs, who made them) and one line per entry. Nothing outside
//! this module knows the format.
//!
//! Ids are never reused across sessions, including after a history that no
//! longer fits its file is dropped: what is kept elsewhere (a thread's run)
//! then names nothing rather than someone else's work.

use std::sync::{Arc, OnceLock};

use misketch_core::{Change, NodeId};
use serde::{Deserialize, Serialize};

use super::{EDIT_VECTOR, Entry, EntryId, History, Run, RunId, RunOutcome, Selections};
use crate::{ActorId, ActorKind, registry};

/// The format this version writes and reads.
const FORMAT: u32 = 1;

/// Someone who made entries or runs, as history names them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Participant {
    /// The actor's id.
    pub(crate) id: ActorId,
    /// Person or agent.
    pub(crate) kind: ActorKind,
    /// The name on its tag.
    pub(crate) name: String,
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: u32,
    next_entry: u64,
    next_run: u64,
    next_actor: u32,
    next_id: u64,
    participants: Vec<Participant>,
    runs: Vec<Run>,
    /// What the person can redo, oldest first.
    redo: Vec<EntryId>,
}

#[derive(Serialize)]
struct Written<'a> {
    id: EntryId,
    actor: ActorId,
    command: &'a str,
    label: &'a str,
    time: u64,
    run: Option<RunId>,
    undone: bool,
    change: &'a Change,
    before: &'a [NodeId],
    after: &'a [NodeId],
}

#[derive(Deserialize)]
struct Read {
    id: EntryId,
    actor: ActorId,
    command: String,
    label: String,
    time: u64,
    run: Option<RunId>,
    undone: bool,
    change: Change,
    before: Vec<NodeId>,
    after: Vec<NodeId>,
}

/// The counters a kept history carries over, and who was in it.
pub(crate) struct Kept {
    /// The next actor id not yet given out.
    pub(crate) next_actor: u32,
    /// The next layer id not yet given out.
    pub(crate) next_id: u64,
    /// Everyone who made an entry or a run.
    pub(crate) participants: Vec<Participant>,
}

impl History {
    /// The history in its kept form. `next_actor` and `next_id` are the
    /// editor's and the document's counters; `participants` names whoever
    /// made something; `you` is the one whose redo is kept.
    pub(crate) fn store(
        &self,
        you: ActorId,
        next_actor: u32,
        next_id: u64,
        participants: Vec<Participant>,
    ) -> Vec<u8> {
        let header = Header {
            format: FORMAT,
            next_entry: self.next_entry,
            next_run: self.next_run,
            next_actor,
            next_id,
            participants,
            runs: self.runs.iter().cloned().collect(),
            redo: self.redo.get(&you).cloned().unwrap_or_default(),
        };
        let mut stored = serde_json::to_vec(&header).unwrap_or_default();
        stored.push(b'\n');
        for entry in &self.entries {
            stored.extend_from_slice(entry.line().as_bytes());
            stored.push(b'\n');
        }
        stored
    }

    /// Everyone who made an entry or a run still remembered.
    pub(crate) fn authors(&self) -> std::collections::BTreeSet<ActorId> {
        self.entries
            .iter()
            .map(|entry| entry.actor)
            .chain(self.runs.iter().map(|run| run.actor))
            .collect()
    }

    /// Takes up the entries and runs of `stored`, in place of this history.
    /// A run that was in progress ended when its session did. `None`, with
    /// nothing changed, when `stored` cannot be read.
    pub(crate) fn restore(&mut self, you: ActorId, stored: &[u8]) -> Option<Kept> {
        let (header, lines) = split(stored)?;
        self.clear_to(header.next_entry, header.next_run);
        for line in lines {
            let Ok(read) = serde_json::from_slice::<Read>(line) else {
                continue;
            };
            let Some(entry) = read.into_entry() else {
                continue;
            };
            self.operations += entry.change.ops().len();
            self.entries.push_back(entry);
        }
        self.runs = header
            .runs
            .into_iter()
            .map(|mut run| {
                run.outcome.get_or_insert(RunOutcome::Stopped);
                run
            })
            .collect();
        let redo: Vec<EntryId> = header
            .redo
            .into_iter()
            .filter(|id| self.entry(*id).is_some())
            .collect();
        self.redo.insert(you, redo);
        Some(Kept {
            next_actor: header.next_actor,
            next_id: header.next_id,
            participants: header.participants,
        })
    }

    /// Takes over only the counters of `stored`, a history of the file as it
    /// no longer is.
    pub(crate) fn retire(&mut self, stored: &[u8]) -> Option<Kept> {
        let (header, _) = split(stored)?;
        self.clear_to(header.next_entry, header.next_run);
        Some(Kept {
            next_actor: header.next_actor,
            next_id: header.next_id,
            participants: Vec::new(),
        })
    }

    fn clear_to(&mut self, next_entry: u64, next_run: u64) {
        *self = History {
            next_entry,
            next_run,
            ..History::default()
        };
    }
}

fn split(stored: &[u8]) -> Option<(Header, impl Iterator<Item = &[u8]>)> {
    let mut lines = stored.split(|byte| *byte == b'\n');
    let header: Header = serde_json::from_slice(lines.next()?).ok()?;
    (header.format == FORMAT).then(|| (header, lines.filter(|line| !line.is_empty())))
}

impl Entry {
    fn line(&self) -> &Arc<str> {
        self.line.get_or_init(|| {
            let written = Written {
                id: self.id,
                actor: self.actor,
                command: self.command,
                label: self.label,
                time: self.time,
                run: self.run,
                undone: self.undone,
                change: &self.change,
                before: &self.selections.before,
                after: &self.selections.after,
            };
            serde_json::to_string(&written).unwrap_or_default().into()
        })
    }
}

impl Read {
    /// The entry, unless this version no longer has its command.
    fn into_entry(self) -> Option<Entry> {
        let command = registry::find(&self.command)?;
        let label = if self.label == EDIT_VECTOR {
            EDIT_VECTOR
        } else {
            command.meta.label
        };
        Some(Entry {
            id: self.id,
            actor: self.actor,
            command: command.meta.id,
            label,
            time: self.time,
            run: self.run,
            undone: self.undone,
            change: self.change,
            selections: Selections {
                before: self.before,
                after: self.after,
            },
            start: None,
            line: OnceLock::new(),
        })
    }
}
