use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// The binary files a project's layers refer to (images), addressed by the
/// hash of their content.
///
/// An `Assets` handle is cheap to clone and safe to share between threads;
/// all clones see the same files.
#[derive(Clone, Debug, Default)]
pub struct Assets {
    files: Arc<RwLock<HashMap<String, Arc<[u8]>>>>,
}

impl Assets {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores `bytes` and returns the hash to refer to them by, as used in
    /// [`crate::ImagePaint::asset`]. Storing the same bytes twice returns the
    /// same hash and keeps one copy.
    pub fn insert(&self, bytes: &[u8]) -> String {
        let hash = blake3::hash(bytes).to_hex()[..32].to_owned();
        self.lock_for_writing()
            .entry(hash.clone())
            .or_insert_with(|| Arc::from(bytes));
        hash
    }

    /// The bytes stored under `hash`, if any.
    pub fn get(&self, hash: &str) -> Option<Arc<[u8]>> {
        let files = self
            .files
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        files.get(hash).cloned()
    }

    fn lock_for_writing(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<String, Arc<[u8]>>> {
        self.files
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
