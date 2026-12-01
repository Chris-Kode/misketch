//! A thread-safe memo with a memory budget: values are made once per key
//! (outside the lock, so other keys stay available) and the least recently
//! used ones are dropped when the budget is exceeded.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, OnceLock};

/// Values by key, made on first use and kept within `budget` bytes.
pub(crate) struct Memo<K, V> {
    budget: usize,
    size: fn(&V) -> usize,
    state: Mutex<State<K, V>>,
}

struct State<K, V> {
    slots: HashMap<K, Slot<V>>,
    clock: u64,
    bytes: usize,
}

struct Slot<V> {
    value: Arc<OnceLock<Option<Arc<V>>>>,
    last_used: u64,
    bytes: usize,
}

impl<K: Clone + Eq + Hash, V> Memo<K, V> {
    /// An empty memo keeping at most `budget` bytes, as measured by `size`.
    pub(crate) fn new(budget: usize, size: fn(&V) -> usize) -> Self {
        Self {
            budget,
            size,
            state: Mutex::new(State {
                slots: HashMap::new(),
                clock: 0,
                bytes: 0,
            }),
        }
    }

    /// The value for `key`, made by `make` if no thread made it yet. A
    /// `None` from `make` is remembered too.
    pub(crate) fn get_or_make(&self, key: K, make: impl FnOnce() -> Option<V>) -> Option<Arc<V>> {
        let cell = {
            let mut state = self.lock();
            state.clock += 1;
            let clock = state.clock;
            let slot = state.slots.entry(key.clone()).or_insert_with(|| Slot {
                value: Arc::new(OnceLock::new()),
                last_used: 0,
                bytes: 0,
            });
            slot.last_used = clock;
            slot.value.clone()
        };
        let mut made = false;
        let value = cell
            .get_or_init(|| {
                made = true;
                make().map(Arc::new)
            })
            .clone();
        if made {
            let bytes = value.as_deref().map_or(0, self.size);
            let mut state = self.lock();
            if let Some(slot) = state.slots.get_mut(&key) {
                slot.bytes = bytes;
                state.bytes += bytes;
            }
            self.evict(&mut state);
        }
        value
    }

    fn evict(&self, state: &mut State<K, V>) {
        while state.bytes > self.budget && state.slots.len() > 1 {
            let Some(oldest) = state
                .slots
                .iter()
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(slot) = state.slots.remove(&oldest) {
                state.bytes = state.bytes.saturating_sub(slot.bytes);
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State<K, V>> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
