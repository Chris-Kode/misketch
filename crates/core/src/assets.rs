use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, RwLockWriteGuard};

/// The binary files a project's layers refer to (images), addressed by the
/// hash of their content.
///
/// An `Assets` handle is cheap to clone and safe to share between threads;
/// all clones see the same files. A store opened with [`Assets::in_folder`]
/// keeps its files in that folder as `<hash>.<extension>` and reads them on
/// first use; a store made with [`Assets::new`] lives in memory only.
#[derive(Clone, Debug, Default)]
pub struct Assets {
    shared: Arc<Shared>,
}

#[derive(Debug, Default)]
struct Shared {
    folder: Option<PathBuf>,
    files: RwLock<HashMap<String, File>>,
}

#[derive(Debug, Default)]
struct File {
    on_disk: Option<PathBuf>,
    bytes: Option<Arc<[u8]>>,
}

impl Assets {
    /// An empty store that lives in memory only.
    pub fn new() -> Self {
        Self::default()
    }

    /// A store backed by `folder`. Files already there are available at once;
    /// a folder that does not exist yet is created on the first insert.
    pub fn in_folder(folder: impl Into<PathBuf>) -> Self {
        let folder = folder.into();
        let files = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let hash = path.file_stem()?.to_str()?.to_owned();
                let file = File {
                    on_disk: Some(path),
                    bytes: None,
                };
                Some((hash, file))
            })
            .collect();
        Self {
            shared: Arc::new(Shared {
                folder: Some(folder),
                files: RwLock::new(files),
            }),
        }
    }

    /// Stores `bytes` and returns the hash to refer to them by, as used in
    /// [`crate::ImagePaint::asset`]. Storing the same bytes twice returns the
    /// same hash and keeps one copy.
    ///
    /// If the store has a folder and the file cannot be written there, the
    /// bytes are still kept in memory, so the asset works for this session.
    pub fn insert(&self, bytes: &[u8]) -> String {
        let hash = blake3::hash(bytes).to_hex()[..32].to_owned();
        let mut files = self.lock_for_writing();
        let file = files.entry(hash.clone()).or_default();
        if file.bytes.is_none() {
            file.bytes = Some(Arc::from(bytes));
        }
        if file.on_disk.is_none()
            && let Some(folder) = &self.shared.folder
        {
            let path = folder.join(format!("{hash}.{}", extension_of(bytes)));
            if fs::create_dir_all(folder).is_ok() && fs::write(&path, bytes).is_ok() {
                file.on_disk = Some(path);
            }
        }
        hash
    }

    /// The bytes stored under `hash`, if any.
    pub fn get(&self, hash: &str) -> Option<Arc<[u8]>> {
        let on_disk = {
            let files = self
                .shared
                .files
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let file = files.get(hash)?;
            if let Some(bytes) = &file.bytes {
                return Some(bytes.clone());
            }
            file.on_disk.clone()?
        };
        let bytes: Arc<[u8]> = fs::read(on_disk).ok()?.into();
        if let Some(file) = self.lock_for_writing().get_mut(hash) {
            file.bytes = Some(bytes.clone());
        }
        Some(bytes)
    }

    /// The file holding `hash` on disk, if the store has a folder and the
    /// file is there.
    pub fn path(&self, hash: &str) -> Option<PathBuf> {
        let files = self
            .shared
            .files
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        files.get(hash)?.on_disk.clone()
    }

    /// Stores the file at `path`. See [`Assets::insert`].
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read.
    pub fn insert_file(&self, path: &Path) -> std::io::Result<String> {
        Ok(self.insert(&fs::read(path)?))
    }

    fn lock_for_writing(&self) -> RwLockWriteGuard<'_, HashMap<String, File>> {
        self.shared
            .files
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The file extension for image bytes, from their signature; `bin` if the
/// format is not recognized.
fn extension_of(bytes: &[u8]) -> &'static str {
    let starts_with = |signature: &[u8]| bytes.starts_with(signature);
    if starts_with(b"\x89PNG") {
        "png"
    } else if starts_with(b"\xFF\xD8\xFF") {
        "jpg"
    } else if starts_with(b"GIF8") {
        "gif"
    } else if starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else if starts_with(b"<svg") || starts_with(b"<?xml") {
        "svg"
    } else {
        "bin"
    }
}
