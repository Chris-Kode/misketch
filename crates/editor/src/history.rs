//! One history for the whole file, with undo per actor, agent runs and
//! coalesced gestures.

use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use misketch_core::{Change, Document};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ActorId;

/// Identifies a history entry. Ids are never reused.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct EntryId(pub u64);

/// Identifies an agent run: the history entries made for one request.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct RunId(pub u64);

/// One change to the file, as shown in the history panel:
/// `actor · label · time`.
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    /// The entry's id.
    pub id: EntryId,
    /// Who made the change.
    pub actor: ActorId,
    /// The id of the command that made it, such as `layer.rename`.
    pub command: &'static str,
    /// The command's label, such as `Rename layer`.
    pub label: &'static str,
    /// When the change was made (or last extended by its gesture), in
    /// milliseconds since the Unix epoch.
    pub time: u64,
    /// The run the change belongs to, if it was made for an agent request.
    pub run: Option<RunId>,
    /// Whether the actor has undone the change.
    pub undone: bool,
    #[serde(skip)]
    change: Change,
}

impl Entry {
    /// What the entry did, or, once undone, what redoing it would do.
    pub fn change(&self) -> &Change {
        &self.change
    }
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    /// The agent finished the request.
    Done,
    /// The run was stopped or failed.
    Stopped,
}

/// The entries one agent made for one request, revertible as one step.
#[derive(Clone, Debug, Serialize)]
pub struct Run {
    /// The run's id.
    pub id: RunId,
    /// The agent doing the work.
    pub actor: ActorId,
    /// The request that started the run, which heads its group in history.
    pub request: String,
    /// When the run started, in milliseconds since the Unix epoch.
    pub started: u64,
    /// How the run ended; `None` while it is in progress.
    pub outcome: Option<RunOutcome>,
    /// Whether the run is reverted (and the revert not undone).
    pub reverted: bool,
    /// The entry that reverted the run, if any.
    pub reverted_by: Option<EntryId>,
}

/// The file's history: every change, who made it, and the state needed to
/// undo per actor.
///
/// Memory is bounded: past [`History::MAX_ENTRIES`] entries or
/// [`History::MAX_OPERATIONS`] recorded operations, the oldest entries are
/// forgotten and can no longer be undone.
#[derive(Debug, Default)]
pub struct History {
    entries: VecDeque<Entry>,
    runs: VecDeque<Run>,
    redo: HashMap<ActorId, Vec<EntryId>>,
    gestures: HashMap<ActorId, Option<EntryId>>,
    open_runs: HashMap<ActorId, RunId>,
    next_entry: u64,
    next_run: u64,
    operations: usize,
}

impl History {
    /// The most entries kept.
    pub const MAX_ENTRIES: usize = 2_000;
    /// The most document operations kept across all entries.
    pub const MAX_OPERATIONS: usize = 200_000;

    /// Every entry still remembered, oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> + ExactSizeIterator {
        self.entries.iter()
    }

    /// The entry with the given id, if it is still remembered.
    pub fn entry(&self, id: EntryId) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Every run with entries still remembered, and every run in progress,
    /// oldest first.
    pub fn runs(&self) -> impl DoubleEndedIterator<Item = &Run> {
        self.runs.iter()
    }

    /// The run with the given id, if it is still remembered.
    pub fn run(&self, id: RunId) -> Option<&Run> {
        self.runs.iter().find(|run| run.id == id)
    }

    /// The run `actor` is working on, if any.
    pub fn open_run(&self, actor: ActorId) -> Option<RunId> {
        self.open_runs.get(&actor).copied()
    }

    /// The entries of a run, oldest first.
    pub fn run_entries(&self, run: RunId) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(move |entry| entry.run == Some(run))
    }

    /// Whether `actor` has a change it can undo.
    pub fn can_undo(&self, actor: ActorId) -> bool {
        self.entries
            .iter()
            .any(|entry| self.is_undoable_by(entry, actor))
    }

    /// Whether `actor` has an undone change it can redo.
    pub fn can_redo(&self, actor: ActorId) -> bool {
        self.redo.get(&actor).is_some_and(|stack| !stack.is_empty())
    }

    /// Records a change made by `actor` with the command `command`. While
    /// the actor has a gesture open, the change joins the gesture's entry.
    /// Starting new work discards what the actor could redo.
    pub(crate) fn record(
        &mut self,
        actor: ActorId,
        command: &'static str,
        label: &'static str,
        change: Change,
    ) {
        if change.is_empty() {
            return;
        }
        self.operations += change.ops().len();
        self.redo.remove(&actor);
        let gesture_entry = self.gestures.get(&actor).copied().flatten();
        if let Some(entry) = gesture_entry.and_then(|id| self.entry_mut(id)) {
            entry.change.extend(change);
            entry.time = now();
        } else {
            let id = self.push_entry(actor, command, label, change);
            if let Some(gesture) = self.gestures.get_mut(&actor) {
                *gesture = Some(id);
            }
        }
        self.forget_oldest();
    }

    fn push_entry(
        &mut self,
        actor: ActorId,
        command: &'static str,
        label: &'static str,
        change: Change,
    ) -> EntryId {
        let id = EntryId(self.next_entry);
        self.next_entry += 1;
        self.entries.push_back(Entry {
            id,
            actor,
            command,
            label,
            time: now(),
            run: self.open_run(actor),
            undone: false,
            change,
        });
        id
    }

    /// Undoes the latest change of `actor` that still does something, and
    /// returns what changed in the document. Changes undone by someone
    /// else's later edits are skipped over.
    pub(crate) fn undo(&mut self, actor: ActorId, document: &mut Document) -> Change {
        loop {
            let Some(index) = self
                .entries
                .iter()
                .rposition(|entry| self.is_undoable_by(entry, actor))
            else {
                return Change::default();
            };
            let entry = &mut self.entries[index];
            // Reverting returns the change that was applied, which is also
            // the change that redoing reverts.
            entry.change = document.revert(&entry.change);
            entry.undone = true;
            let (id, change) = (entry.id, entry.change.clone());
            self.redo.entry(actor).or_default().push(id);
            self.mark_reverts(id, false);
            if !change.is_empty() {
                return change;
            }
        }
    }

    /// Redoes the change `actor` undid last, and returns what changed in
    /// the document.
    pub(crate) fn redo(&mut self, actor: ActorId, document: &mut Document) -> Change {
        while let Some(id) = self.redo.get_mut(&actor).and_then(Vec::pop) {
            let Some(entry) = self.entry_mut(id) else {
                continue;
            };
            entry.change = document.revert(&entry.change);
            entry.undone = false;
            let change = entry.change.clone();
            self.mark_reverts(id, true);
            if !change.is_empty() {
                return change;
            }
        }
        Change::default()
    }

    /// Reverts every change of a run that is not already undone, newest
    /// first, as one new entry of `actor` (so the revert can itself be
    /// undone), and marks the run reverted. Returns what changed.
    pub(crate) fn revert_run(
        &mut self,
        run: RunId,
        actor: ActorId,
        command: (&'static str, &'static str),
        document: &mut Document,
    ) -> Change {
        let mut reverted = Change::default();
        for entry in self.entries.iter().rev() {
            if entry.run == Some(run) && !entry.undone {
                reverted.extend(document.revert(&entry.change));
            }
        }
        if reverted.is_empty() {
            return reverted;
        }
        self.operations += reverted.ops().len();
        self.redo.remove(&actor);
        let (id, label) = command;
        let entry = self.push_entry(actor, id, label, reverted.clone());
        if let Some(run) = self.runs.iter_mut().find(|candidate| candidate.id == run) {
            run.reverted_by = Some(entry);
        }
        self.mark_reverts(entry, true);
        self.forget_oldest();
        reverted
    }

    /// Keeps runs' `reverted` flags in step with the entries that reverted
    /// them being undone and redone.
    fn mark_reverts(&mut self, entry: EntryId, active: bool) {
        for run in &mut self.runs {
            if run.reverted_by == Some(entry) {
                run.reverted = active;
            }
        }
    }

    /// Starts coalescing `actor`'s changes into one entry until
    /// [`History::end_gesture`] or [`History::cancel_gesture`].
    pub(crate) fn begin_gesture(&mut self, actor: ActorId) {
        self.gestures.insert(actor, None);
    }

    /// Ends `actor`'s gesture, keeping its entry. No-op without a gesture.
    pub(crate) fn end_gesture(&mut self, actor: ActorId) {
        self.gestures.remove(&actor);
    }

    /// Ends `actor`'s gesture and undoes everything it did, removing its
    /// entry. Returns what changed in the document.
    pub(crate) fn cancel_gesture(&mut self, actor: ActorId, document: &mut Document) -> Change {
        let Some(Some(id)) = self.gestures.remove(&actor) else {
            return Change::default();
        };
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return Change::default();
        };
        let entry = self.entries.remove(index).expect("index was just found");
        self.operations = self.operations.saturating_sub(entry.change.ops().len());
        document.revert(&entry.change)
    }

    /// Opens a run for `actor`, ending the one it had open as done.
    pub(crate) fn begin_run(&mut self, actor: ActorId, request: String) -> RunId {
        self.end_run(actor, RunOutcome::Done);
        let id = RunId(self.next_run);
        self.next_run += 1;
        self.runs.push_back(Run {
            id,
            actor,
            request,
            started: now(),
            outcome: None,
            reverted: false,
            reverted_by: None,
        });
        self.open_runs.insert(actor, id);
        id
    }

    /// Ends `actor`'s open run and returns it, or `None` if it had none.
    pub(crate) fn end_run(&mut self, actor: ActorId, outcome: RunOutcome) -> Option<RunId> {
        let id = self.open_runs.remove(&actor)?;
        if let Some(run) = self.runs.iter_mut().find(|run| run.id == id) {
            run.outcome = Some(outcome);
        }
        Some(id)
    }

    /// Forgets everything about an actor that left: its gesture, open run
    /// and redo stack. Its entries stay in the history.
    pub(crate) fn forget_actor(&mut self, actor: ActorId) {
        self.end_run(actor, RunOutcome::Stopped);
        self.gestures.remove(&actor);
        self.redo.remove(&actor);
    }

    fn is_undoable_by(&self, entry: &Entry, actor: ActorId) -> bool {
        entry.actor == actor
            && !entry.undone
            && !entry
                .run
                .and_then(|run| self.run(run))
                .is_some_and(|run| run.reverted)
    }

    fn entry_mut(&mut self, id: EntryId) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.id == id)
    }

    fn forget_oldest(&mut self) {
        while self.entries.len() > Self::MAX_ENTRIES
            || (self.operations > Self::MAX_OPERATIONS && self.entries.len() > 1)
        {
            let Some(oldest) = self.entries.pop_front() else {
                break;
            };
            self.operations = self.operations.saturating_sub(oldest.change.ops().len());
            for stack in self.redo.values_mut() {
                stack.retain(|id| *id != oldest.id);
            }
        }
        let open: Vec<RunId> = self.open_runs.values().copied().collect();
        let entries = &self.entries;
        self.runs.retain(|run| {
            open.contains(&run.id) || entries.iter().any(|entry| entry.run == Some(run.id))
        });
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}
