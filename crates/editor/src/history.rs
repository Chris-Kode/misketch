//! One history for the whole file, with undo per actor, agent runs and
//! coalesced gestures.

mod stored;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use misketch_core::{Change, Document, NodeId, NodeKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ActorId;

pub(crate) use stored::{Kept, Participant};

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
    /// The actor's selection before and after the change, restored by undo
    /// and redo.
    #[serde(skip)]
    selections: Selections,
    /// For a gesture with many moves: the document before it, and the
    /// revision it left the document at. While the document stays at that
    /// revision, undo restores this state directly instead of replaying
    /// every frame (see [`restore_start`]).
    #[serde(skip)]
    start: Option<(Box<Document>, u64)>,
    /// The entry as it is kept between sessions, written once and again only
    /// after it changes.
    #[serde(skip)]
    line: OnceLock<Arc<str>>,
}

/// The label of a vector edit that began by turning a shape into a vector.
const EDIT_VECTOR: &str = "Edit vector";

/// An actor's selection around a history entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Selections {
    pub(crate) before: Vec<NodeId>,
    pub(crate) after: Vec<NodeId>,
}

/// A gesture in progress: the entry it records into, and the document as it
/// was when it began.
#[derive(Debug)]
struct Gesture {
    entry: Option<EntryId>,
    /// The first entry id recorded after the gesture began, by anyone.
    first_entry: EntryId,
    origin: Document,
    /// The entry is compacted when it holds this many operations, so a long
    /// drag of many layers does not carry (and copy) every frame's patches.
    compact_at: usize,
}

/// A gesture's entry is first compacted at this many operations, then each
/// time it doubles.
const GESTURE_COMPACT_FLOOR: usize = 4_096;

/// A gesture's entry with this many moves, inserts or removes (which
/// compaction cannot merge) is undone by restoring the state before it,
/// when that is equivalent (see [`restore_start`]).
const REBUILD_AT: usize = 512;

impl Entry {
    /// What the entry did, or, once undone, what redoing it would do.
    pub fn change(&self) -> &Change {
        &self.change
    }

    /// What the entry was about, in words: a layer's name, or `3 layers`.
    /// `None` for a change to no layer (pages, styles, variables).
    pub fn subject(&self, document: &Document) -> Option<String> {
        let touched = self.change.touched();
        // What the actor had in hand, as far as the change touched it; else
        // everything it touched.
        let in_hand = [&self.selections.after, &self.selections.before]
            .into_iter()
            .map(|selection| {
                selection
                    .iter()
                    .filter(|id| touched.contains(id))
                    .copied()
                    .collect::<Vec<_>>()
            })
            .find(|layers| !layers.is_empty());
        let layer = |id: NodeId| {
            document
                .node(id)
                .or_else(|| self.change.removed(id))
                .filter(|node| !matches!(node.kind, NodeKind::Page | NodeKind::Document))
        };
        let layers: Vec<_> = in_hand
            .unwrap_or_else(|| touched.into_iter().collect())
            .into_iter()
            .filter_map(layer)
            .collect();
        match layers.as_slice() {
            [] => None,
            [only] => Some(only.name.clone()),
            several => Some(format!("{} layers", several.len())),
        }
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
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    gestures: HashMap<ActorId, Gesture>,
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
        selections: Selections,
    ) {
        if change.is_empty() {
            return;
        }
        self.operations += change.ops().len();
        self.redo.remove(&actor);
        if let Some(latest) = self.entries.back_mut() {
            latest.start = None;
        }
        let gesture = self.gestures.get(&actor);
        let gesture_entry = gesture.and_then(|gesture| gesture.entry);
        let compact_at = gesture.map_or(usize::MAX, |gesture| gesture.compact_at);
        if let Some(entry) = gesture_entry.and_then(|id| self.entry_mut(id)) {
            // Entering vector edit converts the shape first; what the
            // person did is edit the vector.
            if entry.command == "vector.convert"
                && command.starts_with("vector.")
                && command != "vector.convert"
            {
                entry.command = command;
                entry.label = EDIT_VECTOR;
            }
            entry.change.extend(change);
            entry.selections.after = selections.after;
            entry.time = now();
            let before = entry.change.ops().len();
            if before >= compact_at {
                entry.change.compact();
                let after = entry.change.ops().len();
                self.operations = self.operations.saturating_sub(before - after);
                if let Some(gesture) = self.gestures.get_mut(&actor) {
                    gesture.compact_at = (after * 2).max(GESTURE_COMPACT_FLOOR);
                }
            }
        } else {
            let id = self.push_entry(actor, command, label, change, selections);
            if let Some(gesture) = self.gestures.get_mut(&actor) {
                gesture.entry = Some(id);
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
        selections: Selections,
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
            selections,
            start: None,
            line: OnceLock::new(),
        });
        id
    }

    /// Undoes the latest change of `actor` that still does something, and
    /// returns what changed in the document with the selection the actor had
    /// before it (`None` if nothing was undone). Changes undone by someone
    /// else's later edits are skipped over.
    pub(crate) fn undo(
        &mut self,
        actor: ActorId,
        document: &mut Document,
    ) -> (Change, Option<Vec<NodeId>>) {
        loop {
            let Some(index) = self
                .entries
                .iter()
                .rposition(|entry| self.is_undoable_by(entry, actor))
            else {
                return (Change::default(), None);
            };
            let entry = &mut self.entries[index];
            entry.line = OnceLock::new();
            // Reverting returns the change that was applied, which is also
            // the change that redoing reverts.
            entry.change = match entry.start.take() {
                Some((start, revision)) if revision == document.revision() => {
                    restore_start(&start, document, &entry.change)
                        .unwrap_or_else(|| document.revert(&entry.change))
                }
                _ => document.revert(&entry.change),
            };
            entry.undone = true;
            let (id, change) = (entry.id, entry.change.clone());
            let selection = entry.selections.before.clone();
            self.redo.entry(actor).or_default().push(id);
            self.mark_reverts(id, false);
            if !change.is_empty() {
                return (change, Some(selection));
            }
        }
    }

    /// Redoes the change `actor` undid last, and returns what changed in
    /// the document with the selection the actor had after it (`None` if
    /// nothing was redone).
    pub(crate) fn redo(
        &mut self,
        actor: ActorId,
        document: &mut Document,
    ) -> (Change, Option<Vec<NodeId>>) {
        while let Some(id) = self.redo.get_mut(&actor).and_then(Vec::pop) {
            let Some(entry) = self.entry_mut(id) else {
                continue;
            };
            entry.change = document.revert(&entry.change);
            entry.undone = false;
            let change = entry.change.clone();
            let selection = entry.selections.after.clone();
            self.mark_reverts(id, true);
            if !change.is_empty() {
                return (change, Some(selection));
            }
        }
        (Change::default(), None)
    }

    /// Reverts every change of a run that is not already undone, newest
    /// first, as one new entry of `actor` (so the revert can itself be
    /// undone), and marks the run reverted. Returns what changed.
    pub(crate) fn revert_run(
        &mut self,
        run: RunId,
        actor: ActorId,
        command: (&'static str, &'static str),
        selections: Selections,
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
        let entry = self.push_entry(actor, id, label, reverted.clone(), selections);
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
    /// `document` is the state the gesture starts from, kept for
    /// [`History::gesture_origin`].
    pub(crate) fn begin_gesture(&mut self, actor: ActorId, document: Document) {
        self.gestures.insert(
            actor,
            Gesture {
                entry: None,
                first_entry: EntryId(self.next_entry),
                origin: document,
                compact_at: GESTURE_COMPACT_FLOOR,
            },
        );
    }

    /// The document as it was when `actor`'s gesture began, if it has one:
    /// commands that run once per drag frame compute from it, so each frame
    /// replaces the last instead of adding to it.
    pub(crate) fn gesture_origin(&self, actor: ActorId) -> Option<&Document> {
        self.gestures.get(&actor).map(|gesture| &gesture.origin)
    }

    /// Ends `actor`'s gesture, keeping its entry, compacted to one patch per
    /// layer. `document` is the document as the gesture leaves it. No-op
    /// without a gesture.
    ///
    /// Compaction cannot merge moves (each changes its siblings' indices),
    /// so a live reorder in auto layout leaves every frame's moves in the
    /// entry. When there are many and no one else changed the file during
    /// the gesture, the entry keeps the document as the gesture began, and
    /// undo restores it directly while nothing has changed since.
    pub(crate) fn end_gesture(&mut self, actor: ActorId, document: &Document) {
        let Some((gesture, id, alone)) = self.close_gesture(actor) else {
            return;
        };
        let Some(entry) = self.entry_mut(id) else {
            return;
        };
        let before = entry.change.ops().len();
        entry.change.compact();
        if alone && many_moves(&entry.change) {
            entry.start = Some((Box::new(gesture.origin), document.revision()));
        }
        let after = entry.change.ops().len();
        self.operations = self.operations.saturating_sub(before.saturating_sub(after));
    }

    /// Ends `actor`'s gesture and undoes everything it did, removing its
    /// entry. Returns what changed in the document.
    pub(crate) fn cancel_gesture(&mut self, actor: ActorId, document: &mut Document) -> Change {
        let Some((gesture, id, alone)) = self.close_gesture(actor) else {
            return Change::default();
        };
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return Change::default();
        };
        let mut entry = self.entries.remove(index).expect("index was just found");
        self.operations = self.operations.saturating_sub(entry.change.ops().len());
        if alone
            && many_moves(&entry.change)
            && let Some(change) = restore_start(&gesture.origin, document, &entry.change)
        {
            return change;
        }
        // Undoing the compacted change is the same as undoing every frame.
        entry.change.compact();
        document.revert(&entry.change)
    }

    /// Removes `actor`'s gesture and returns it with its entry, and whether
    /// no one else recorded anything since it began. `None` without a
    /// gesture or when it recorded nothing.
    fn close_gesture(&mut self, actor: ActorId) -> Option<(Gesture, EntryId, bool)> {
        let gesture = self.gestures.remove(&actor)?;
        let id = gesture.entry?;
        let alone = self
            .entries
            .iter()
            .all(|entry| entry.id < gesture.first_entry || entry.actor == actor);
        Some((gesture, id, alone))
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

    /// Ends `actor`'s open run and returns it, or `None` if it had none. A
    /// run that changed nothing is forgotten at once: history has no group
    /// to show for it.
    pub(crate) fn end_run(&mut self, actor: ActorId, outcome: RunOutcome) -> Option<RunId> {
        let id = self.open_runs.remove(&actor)?;
        if let Some(run) = self.runs.iter_mut().find(|run| run.id == id) {
            run.outcome = Some(outcome);
        }
        if !self.entries.iter().any(|entry| entry.run == Some(id)) {
            self.runs.retain(|run| run.id != id);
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

    /// The entry `id`, to change.
    fn entry_mut(&mut self, id: EntryId) -> Option<&mut Entry> {
        let entry = self.entries.iter_mut().find(|entry| entry.id == id)?;
        entry.line = OnceLock::new();
        Some(entry)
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

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// Whether `change` has so many moves, inserts or removes that undoing it
/// by replay is slow: compaction merges patches but not these, since each
/// shifts its siblings (a live reorder in auto layout records every frame's
/// moves).
fn many_moves(change: &Change) -> bool {
    !change.touches_library()
        && change
            .ops()
            .iter()
            .filter(|op| !matches!(op, misketch_core::Op::Patch { .. }))
            .count()
            >= REBUILD_AT
}

/// Undoes `change` by putting `document` back to `start` (the document
/// before it), in time proportional to what differs rather than to every
/// operation `change` holds. Returns the change that did so, or `None`,
/// with `document` untouched, unless that is exactly what reverting
/// `change` would do: it changes only layers `change` touched, and each of
/// them ends as it was in `start`. Callers make sure nothing else changed
/// the document since `change`.
fn restore_start(start: &Document, document: &mut Document, change: &Change) -> Option<Change> {
    let restored = {
        let mut edit = document.edit();
        edit.restore(start);
        edit.finish()
    };
    let touched = restored.touched();
    let exact = touched.is_subset(&change.touched())
        && touched
            .iter()
            .all(|id| document.node(*id) == start.node(*id));
    if exact {
        Some(restored)
    } else {
        document.revert(&restored);
        None
    }
}
