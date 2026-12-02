//! Which version of its nodes a document is at, and which nodes changed
//! between versions, so caches can catch up by revisiting only those.
//!
//! A version is a *step*: a number never handed out twice in the process.
//! Equal steps mean identical nodes. Edits do not each make a step: the
//! nodes they touch are collected, and the step is closed (logged) only when
//! something reads it. So a drag that edits the same hundred layers every
//! frame without anyone looking makes one step listing them once, and
//! catching up costs what changed, not how many operations changed it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::NodeId;

/// A document's current step and what has changed since the previous one.
pub(crate) struct Lineage {
    step: u64,
    /// The step this one follows; 0 for a document that was just made.
    previous: u64,
    /// The nodes touched since `previous`.
    touched: IdSet,
    /// Whether `step` has been read (and logged): the next edit must start
    /// a new step.
    sealed: AtomicBool,
    /// Shared by the document's clones.
    log: Arc<Mutex<StepLog>>,
}

/// A set of node ids with a cheap hash.
pub(crate) type IdSet = HashSet<NodeId, BuildHasherDefault<IdHasher>>;

impl Lineage {
    /// The lineage of a new document: a fresh, sealed step.
    pub(crate) fn new() -> Self {
        Self {
            step: new_step(),
            previous: 0,
            touched: IdSet::default(),
            sealed: AtomicBool::new(true),
            log: Arc::default(),
        }
    }

    /// Notes that an operation changed `touched` (the node, and the parents
    /// that gained or lost it). Every operation counts, even one on styles or
    /// variables that touches no node: once the step has been read, the next
    /// operation starts a new one.
    pub(crate) fn touch(&mut self, touched: impl IntoIterator<Item = NodeId>) {
        if *self.sealed.get_mut() {
            *self.sealed.get_mut() = false;
            self.previous = self.step;
            self.step = new_step();
            self.touched.clear();
        }
        self.touched.extend(touched);
    }

    /// The current step. Reading it closes it: later edits get a new one.
    pub(crate) fn current(&self) -> u64 {
        self.seal();
        self.step
    }

    /// The nodes whose state may differ between steps `from` and `to`, or
    /// `None` when the log cannot tell (too old, or so much changed that
    /// starting over is as cheap). See [`StepLog::changed_between`].
    pub(crate) fn changed_between(&self, from: u64, to: u64) -> Option<Vec<NodeId>> {
        self.seal();
        lock(&self.log).changed_between(from, to)
    }

    fn seal(&self) {
        if !self.sealed.swap(true, Ordering::AcqRel) {
            lock(&self.log).record(
                self.previous,
                self.step,
                self.touched.iter().copied().collect(),
            );
        }
    }
}

impl Clone for Lineage {
    /// Closes the step first, so a clone and its original never keep
    /// editing under one step.
    fn clone(&self) -> Self {
        self.seal();
        Self {
            step: self.step,
            previous: self.previous,
            touched: IdSet::default(),
            sealed: AtomicBool::new(true),
            log: self.log.clone(),
        }
    }
}

impl fmt::Debug for Lineage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Lineage({})", self.step)
    }
}

/// A new step, never handed out before in this process.
fn new_step() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn lock(log: &Mutex<StepLog>) -> MutexGuard<'_, StepLog> {
    // The log holds no invariant a panic could break mid-update.
    log.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Which nodes recent steps touched, for the last few thousand steps of
/// every document sharing the log.
#[derive(Default)]
pub(crate) struct StepLog {
    steps: HashMap<u64, LoggedStep>,
    order: VecDeque<u64>,
}

struct LoggedStep {
    previous: u64,
    touched: Vec<NodeId>,
}

impl StepLog {
    /// How many steps are kept.
    const CAPACITY: usize = 8192;
    /// Beyond this many changed nodes, starting over is as cheap.
    const MAX_CHANGED: usize = 50_000;

    fn record(&mut self, previous: u64, step: u64, touched: Vec<NodeId>) {
        if self.order.len() >= Self::CAPACITY
            && let Some(oldest) = self.order.pop_front()
        {
            self.steps.remove(&oldest);
        }
        self.steps.insert(step, LoggedStep { previous, touched });
        self.order.push_back(step);
    }

    /// The nodes whose state may differ between steps `from` and `to`: those
    /// touched on the way from their latest common step to each of them,
    /// each listed once. Works in both directions and across diverging
    /// clones.
    fn changed_between(&self, from: u64, to: u64) -> Option<Vec<NodeId>> {
        // Every step is newer than the one it follows, so stepping back from
        // whichever side is newer meets at the latest common step.
        let (mut from, mut to) = (from, to);
        let mut changed = IdSet::default();
        while from != to {
            let newer = if from > to { &mut from } else { &mut to };
            let logged = self.steps.get(newer)?;
            changed.extend(logged.touched.iter().copied());
            if changed.len() > Self::MAX_CHANGED {
                return None;
            }
            *newer = logged.previous;
        }
        Some(changed.into_iter().collect())
    }
}

/// Hashes node ids, which are plain integers (mostly sequential), with one
/// multiplication instead of SipHash.
#[derive(Default)]
pub(crate) struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        // The product's low bits depend only on the input's low bits; fold
        // the high ones in for tables that index by low bits.
        self.0 ^ (self.0 >> 32)
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(*byte)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}
