use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::library::{Library, StylesFile, VariablesFile};
use crate::{Assets, Document, Node, NodeId};

/// Why a project could not be created, opened or saved. Every message says
/// what happened and what to do next.
#[derive(Debug, Error)]
pub enum ProjectError {
    /// A file or folder could not be read or written.
    #[error("Could not access {}: {source}. Check that the folder exists and you can write to it.", path.display())]
    Io {
        /// The file or folder involved.
        path: PathBuf,
        /// The underlying failure.
        source: io::Error,
    },
    /// The folder has no project manifest.
    #[error("{} is not a misketch project. Choose a folder that contains misketch.json.", .0.display())]
    NotAProject(PathBuf),
    /// A new project was asked for in a folder that already has files.
    #[error("{} already has files in it. Choose an empty folder or a new name.", .0.display())]
    NotEmpty(PathBuf),
    /// A project file is damaged.
    #[error("{} is damaged: {reason}. Restore it from a backup or version control.", path.display())]
    Damaged {
        /// The damaged file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// A saved version was asked for that does not exist.
    #[error("Version {0} does not exist. List the saved versions to see which do.")]
    UnknownVersion(u32),
    /// The project was saved by a newer version of the client.
    #[error("This project was saved by a newer version of misketch. Update misketch to open it.")]
    NewerFormat,
}

/// A project folder on disk: the design file, its assets and its fonts.
///
/// ```text
/// <project>/
///   misketch.json        manifest: format version, name, document root and page order
///   styles.json          styles, in list order
///   variables.json       variable collections with their modes and variables
///   pages/<id>.json      one file per page: the page and every layer on it
///   assets/<hash>.<ext>  images, addressed by content hash
///   fonts/               fonts that travel with the project
///   .misketch/           local state that is not meant for version control
/// ```
///
/// `Project` owns this layout; nothing else reads or writes these files.
/// Saving is atomic per file and only rewrites what changed.
#[derive(Debug)]
pub struct Project {
    folder: PathBuf,
    name: String,
    assets: Assets,
    document: Document,
    /// Hash of the content last written to each file, to skip unchanged files.
    written: HashMap<PathBuf, blake3::Hash>,
}

/// The history a project kept from an earlier session.
#[derive(Clone, Debug)]
pub struct KeptHistory {
    /// The history as the editor gave it to [`Project::save_history`].
    pub history: Vec<u8>,
    /// Whether the document's files are still those it was kept with. When
    /// they changed elsewhere (a version control checkout, an edit by hand),
    /// the history no longer applies.
    pub current: bool,
}

/// The on-disk format version this client writes and the newest it can read.
const FORMAT: u32 = 1;
const MANIFEST: &str = "misketch.json";
const STYLES: &str = "styles.json";
const VARIABLES: &str = "variables.json";
const PAGES: &str = "pages";
const COMMENTS: &str = "comments.json";
const HISTORY: &str = "history.jsonl";
const VERSIONS: &str = "versions";
const VERSION_INDEX: &str = "index.json";

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: u32,
    name: String,
    /// The document root; its `children` are the page ids, in order.
    document: Node,
}

#[derive(Serialize, Deserialize)]
struct PageFile {
    /// The page first, then every layer on it, parents before children.
    nodes: Vec<Node>,
}

impl Project {
    /// Creates a project in `folder`, creating the folder if needed, with an
    /// empty document named after the folder.
    ///
    /// # Errors
    ///
    /// Fails if the folder already contains files, or cannot be written.
    pub fn create(folder: impl Into<PathBuf>) -> Result<Self, ProjectError> {
        let folder = folder.into();
        let has_files = fs::read_dir(&folder)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false);
        if has_files {
            return Err(ProjectError::NotEmpty(folder));
        }
        for directory in [PAGES, "assets", "fonts", ".misketch"] {
            create_dir(&folder.join(directory))?;
        }
        // The local state folder ignores itself, so the project folder can be
        // put under version control without any setup.
        write_atomically(&folder.join(".misketch/.gitignore"), b"*\n")?;

        let name = folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_owned());
        let mut project = Self {
            assets: Assets::in_folder(folder.join("assets")),
            folder,
            name,
            document: Document::new(),
            written: HashMap::new(),
        };
        let document = project.document.clone();
        project.save(&document)?;
        Ok(project)
    }

    /// Opens the project in `folder`, or creates one there if the folder is
    /// missing or empty.
    ///
    /// # Errors
    ///
    /// Fails as [`Project::open`] does for an existing project, and as
    /// [`Project::create`] does for a folder that has files but no project.
    pub fn open_or_create(folder: impl Into<PathBuf>) -> Result<Self, ProjectError> {
        let folder = folder.into();
        match Self::open(&folder) {
            Err(ProjectError::NotAProject(_)) => Self::create(folder),
            opened => opened,
        }
    }

    /// Opens the project in `folder`.
    ///
    /// A page file that is missing is skipped, so one lost file does not make
    /// the rest of the project unreadable.
    ///
    /// # Errors
    ///
    /// Fails if the folder is not a project, was saved by a newer client, or
    /// a file in it is damaged or unreadable.
    pub fn open(folder: impl Into<PathBuf>) -> Result<Self, ProjectError> {
        let folder = folder.into();
        let manifest_path = folder.join(MANIFEST);
        if !manifest_path.is_file() {
            return Err(ProjectError::NotAProject(folder));
        }
        let mut written = HashMap::new();
        let manifest: Manifest = read_json(&manifest_path, &mut written)?;
        if manifest.format > FORMAT {
            return Err(ProjectError::NewerFormat);
        }

        let mut pages = Vec::new();
        for page in manifest.document.children() {
            let path = page_path(&folder, *page);
            if path.is_file() {
                pages.push(read_json::<PageFile>(&path, &mut written)?);
            }
        }
        let styles_path = folder.join(STYLES);
        let styles: StylesFile = if styles_path.is_file() {
            read_json(&styles_path, &mut written)?
        } else {
            StylesFile::default()
        };
        let variables_path = folder.join(VARIABLES);
        let variables: VariablesFile = if variables_path.is_file() {
            read_json(&variables_path, &mut written)?
        } else {
            VariablesFile::default()
        };
        let name = manifest.name.clone();
        let document = assemble(manifest, pages, styles, variables).map_err(|reason| {
            ProjectError::Damaged {
                path: manifest_path,
                reason,
            }
        })?;

        Ok(Self {
            assets: Assets::in_folder(folder.join("assets")),
            folder,
            name,
            document,
            written,
        })
    }

    /// The project folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The project's display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Renames the project. The folder keeps its name; the new name is
    /// written by the next [`Project::save`].
    pub fn set_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
    }

    /// The document as it was last opened or saved.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// The project's images. Inserting stores the file in the project folder.
    pub fn assets(&self) -> &Assets {
        &self.assets
    }

    /// The folder for fonts that travel with the project.
    pub fn fonts_folder(&self) -> PathBuf {
        self.folder.join("fonts")
    }

    /// The folder for local state that should not be shared or versioned
    /// (history, the thread, view state).
    pub fn state_folder(&self) -> PathBuf {
        self.folder.join(".misketch")
    }

    /// The default folder for exported files.
    pub fn exports_folder(&self) -> PathBuf {
        self.folder.join("exports")
    }

    /// Writes `document` to the project folder. Only files whose content
    /// changed are rewritten, each one atomically, and the files of deleted
    /// pages are removed. Cheap to call often.
    ///
    /// # Errors
    ///
    /// Fails if a file cannot be written. Files already written stay; the
    /// project remains openable.
    pub fn save(&mut self, document: &Document) -> Result<(), ProjectError> {
        create_dir(&self.folder.join(PAGES))?;
        for page in document.pages() {
            let nodes = std::iter::once(*page)
                .chain(document.descendants(*page))
                .filter_map(|id| document.node(id).cloned())
                .collect();
            self.write_json(page_path(&self.folder, *page), &PageFile { nodes })?;
        }
        if let Some(root) = document.node(document.root()) {
            let manifest = Manifest {
                format: FORMAT,
                name: self.name.clone(),
                document: root.clone(),
            };
            self.write_json(self.folder.join(MANIFEST), &manifest)?;
        }
        let (styles, variables) = document.library().to_files();
        self.write_json(self.folder.join(STYLES), &styles)?;
        self.write_json(self.folder.join(VARIABLES), &variables)?;
        self.remove_deleted_pages(document);
        self.document = document.clone();
        Ok(())
    }

    /// The project's comments as stored in `comments.json`, or `null` if
    /// the project has none yet. The editor owns their format; the project
    /// only keeps them with the rest of the file, so they travel with the
    /// folder (and its version control).
    ///
    /// # Errors
    ///
    /// Fails if the file exists but cannot be read or is not JSON.
    pub fn load_comments(&mut self) -> Result<serde_json::Value, ProjectError> {
        let path = self.folder.join(COMMENTS);
        if !path.exists() {
            return Ok(serde_json::Value::Null);
        }
        read_json(&path, &mut self.written)
    }

    /// Writes the project's comments to `comments.json`, atomically, and
    /// only when they changed since the last load or save.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be written.
    pub fn save_comments(&mut self, comments: &serde_json::Value) -> Result<(), ProjectError> {
        self.write_json(self.folder.join(COMMENTS), comments)
    }

    /// Keeps `history` in the state folder, marked as belonging to the
    /// document as it was last opened or saved: save the document first. The
    /// editor owns its format.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be written.
    pub fn save_history(&mut self, history: &[u8]) -> Result<(), ProjectError> {
        let mut bytes = self.document_fingerprint().into_bytes();
        bytes.push(b'\n');
        bytes.extend_from_slice(history);
        let hash = blake3::hash(&bytes);
        let path = self.state_folder().join(HISTORY);
        if self.written.get(&path) != Some(&hash) {
            create_dir(&self.state_folder())?;
            write_atomically(&path, &bytes)?;
            self.written.insert(path, hash);
        }
        Ok(())
    }

    /// The history last kept for this project, or `None` if there is none it
    /// can read. Call it before saving.
    pub fn load_history(&self) -> Option<KeptHistory> {
        let bytes = fs::read(self.state_folder().join(HISTORY)).ok()?;
        let split = bytes.iter().position(|byte| *byte == b'\n')?;
        Some(KeptHistory {
            current: bytes[..split] == *self.document_fingerprint().as_bytes(),
            history: bytes[split + 1..].to_vec(),
        })
    }

    /// A fingerprint of the files that hold the document, as last read or
    /// written.
    fn document_fingerprint(&self) -> String {
        let pages = self.folder.join(PAGES);
        let whole = [MANIFEST, STYLES, VARIABLES].map(|file| self.folder.join(file));
        let mut files: Vec<(&PathBuf, &blake3::Hash)> = self
            .written
            .iter()
            .filter(|(path, _)| path.parent() == Some(&pages) || whole.contains(path))
            .collect();
        files.sort_by_key(|(path, _)| *path);
        let mut hasher = blake3::Hasher::new();
        for (path, hash) in files {
            let relative = path.strip_prefix(&self.folder).unwrap_or(path);
            hasher.update(relative.to_string_lossy().as_bytes());
            hasher.update(hash.as_bytes());
        }
        hasher.finalize().to_hex().to_string()
    }

    /// The project's saved versions, kept in the state folder.
    pub fn versions(&self) -> Versions {
        Versions {
            store: Store::Folder(self.state_folder().join(VERSIONS)),
        }
    }

    fn write_json(&mut self, path: PathBuf, value: &impl Serialize) -> Result<(), ProjectError> {
        let json = to_json(&path, value)?;
        let hash = blake3::hash(&json);
        if self.written.get(&path) != Some(&hash) {
            write_atomically(&path, &json)?;
            self.written.insert(path, hash);
        }
        Ok(())
    }

    fn remove_deleted_pages(&mut self, document: &Document) {
        let current: HashSet<PathBuf> = document
            .pages()
            .iter()
            .map(|page| page_path(&self.folder, *page))
            .collect();
        let Ok(entries) = fs::read_dir(self.folder.join(PAGES)) else {
            return;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            let is_page_file = path
                .extension()
                .is_some_and(|extension| extension == "json");
            if is_page_file && !current.contains(&path) {
                // A leftover file is harmless: it is ignored on open.
                let _ = fs::remove_file(&path);
                self.written.remove(&path);
            }
        }
    }
}

/// Builds a document from the contents of its project files.
fn assemble(
    manifest: Manifest,
    pages: Vec<PageFile>,
    styles: StylesFile,
    variables: VariablesFile,
) -> Result<Document, String> {
    let mut nodes: Vec<Node> = pages.into_iter().flat_map(|page| page.nodes).collect();
    nodes.push(manifest.document);
    let mut document = Document::from_nodes(nodes).map_err(|error| error.to_string())?;
    document.set_library(Library::from_files(styles, variables));
    Ok(document)
}

/// A value as the pretty JSON, ending in a newline, that project files hold.
fn to_json(path: &Path, value: &impl Serialize) -> Result<Vec<u8>, ProjectError> {
    let mut json = serde_json::to_vec_pretty(value).map_err(|error| ProjectError::Damaged {
        path: path.to_owned(),
        reason: error.to_string(),
    })?;
    json.push(b'\n');
    Ok(json)
}

fn page_path(folder: &Path, page: NodeId) -> PathBuf {
    folder.join(PAGES).join(format!("{page}.json"))
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> ProjectError + '_ {
    move |source| ProjectError::Io {
        path: path.to_owned(),
        source,
    }
}

fn create_dir(path: &Path) -> Result<(), ProjectError> {
    fs::create_dir_all(path).map_err(io_error(path))
}

fn read_json<T: for<'de> Deserialize<'de>>(
    path: &Path,
    written: &mut HashMap<PathBuf, blake3::Hash>,
) -> Result<T, ProjectError> {
    let bytes = fs::read(path).map_err(io_error(path))?;
    let value = serde_json::from_slice(&bytes).map_err(|error| ProjectError::Damaged {
        path: path.to_owned(),
        reason: error.to_string(),
    })?;
    written.insert(path.to_owned(), blake3::hash(&bytes));
    Ok(value)
}

/// Writes through a temporary file and a rename, so a crash or a full disk
/// never leaves a half-written file where a good one was.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), ProjectError> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".tmp{}", std::process::id()));
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, bytes)
        .and_then(|()| fs::rename(&temporary, path))
        .map_err(|source| {
            let _ = fs::remove_file(&temporary);
            io_error(path)(source)
        })
}

/// A named snapshot of a document, listed by [`Versions::list`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    /// Identifies the version among the project's versions, counting from 1.
    pub id: u32,
    /// The name it was saved with.
    pub name: String,
    /// When it was saved, in seconds since the Unix epoch.
    pub created: u64,
}

/// Named snapshots of a document: of a project, kept in its
/// `.misketch/versions/` folder, or in memory for a document without one.
///
/// Each version stores the document's files (pages, styles, variables, the
/// manifest) by content hash, so files that did not change between versions
/// are stored once. Images are not copied: the project's assets keep every
/// image by its hash. Clones share the same storage.
#[derive(Clone, Debug, Default)]
pub struct Versions {
    store: Store,
}

/// Where versions live.
#[derive(Clone, Debug)]
enum Store {
    Folder(PathBuf),
    Memory(Arc<Mutex<HashMap<String, Vec<u8>>>>),
}

impl Default for Store {
    fn default() -> Self {
        Store::Memory(Arc::default())
    }
}

/// A version as listed in the index: its files by content hash.
#[derive(Clone, Serialize, Deserialize)]
struct VersionEntry {
    #[serde(flatten)]
    version: Version,
    manifest: String,
    styles: String,
    variables: String,
    pages: Vec<String>,
}

impl Versions {
    /// Versions kept in memory only, gone when the last clone is dropped.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Saves `document` as a new version called `name` and returns it.
    ///
    /// # Errors
    ///
    /// Fails if the version files cannot be written.
    pub fn save(&self, document: &Document, name: &str) -> Result<Version, ProjectError> {
        let mut entries = self.entries()?;
        let mut pages = Vec::new();
        for page in document.pages() {
            let nodes = std::iter::once(*page)
                .chain(document.descendants(*page))
                .filter_map(|id| document.node(id).cloned())
                .collect();
            pages.push(self.store_file(&PageFile { nodes })?);
        }
        let root = document.node(document.root()).cloned().unwrap_or_default();
        let manifest = self.store_file(&Manifest {
            format: FORMAT,
            name: name.to_owned(),
            document: root,
        })?;
        let (styles, variables) = document.library().to_files();
        let version = Version {
            id: entries
                .iter()
                .map(|entry| entry.version.id)
                .max()
                .unwrap_or(0)
                + 1,
            name: name.to_owned(),
            created: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs()),
        };
        entries.push(VersionEntry {
            version: version.clone(),
            manifest,
            styles: self.store_file(&styles)?,
            variables: self.store_file(&variables)?,
            pages,
        });
        let index = to_json(Path::new(VERSION_INDEX), &entries)?;
        self.store.write(VERSION_INDEX, &index)?;
        Ok(version)
    }

    /// Every saved version, oldest first.
    ///
    /// # Errors
    ///
    /// Fails if the version index exists but cannot be read.
    pub fn list(&self) -> Result<Vec<Version>, ProjectError> {
        Ok(self
            .entries()?
            .into_iter()
            .map(|entry| entry.version)
            .collect())
    }

    /// The document as saved in version `id`.
    ///
    /// # Errors
    ///
    /// Fails if there is no such version or its files are missing or
    /// damaged.
    pub fn load(&self, id: u32) -> Result<Document, ProjectError> {
        let entry = self
            .entries()?
            .into_iter()
            .find(|entry| entry.version.id == id)
            .ok_or(ProjectError::UnknownVersion(id))?;
        let mut pages = Vec::new();
        for page in &entry.pages {
            pages.push(self.store.read_json(&format!("{page}.json"))?);
        }
        let manifest: Manifest = self.store.read_json(&format!("{}.json", entry.manifest))?;
        let styles = self.store.read_json(&format!("{}.json", entry.styles))?;
        let variables = self.store.read_json(&format!("{}.json", entry.variables))?;
        assemble(manifest, pages, styles, variables).map_err(|reason| ProjectError::Damaged {
            path: self.store.path(VERSION_INDEX),
            reason,
        })
    }

    /// Stores one file's contents under their hash, once, and returns the
    /// hash.
    fn store_file(&self, value: &impl Serialize) -> Result<String, ProjectError> {
        let json = to_json(Path::new("version"), value)?;
        let hash = blake3::hash(&json).to_hex().to_string();
        let file = format!("{hash}.json");
        if !self.store.contains(&file) {
            self.store.write(&file, &json)?;
        }
        Ok(hash)
    }

    fn entries(&self) -> Result<Vec<VersionEntry>, ProjectError> {
        if !self.store.contains(VERSION_INDEX) {
            return Ok(Vec::new());
        }
        self.store.read_json(VERSION_INDEX)
    }
}

impl Store {
    fn path(&self, file: &str) -> PathBuf {
        match self {
            Store::Folder(folder) => folder.join(file),
            Store::Memory(_) => PathBuf::from(VERSIONS).join(file),
        }
    }

    fn contains(&self, file: &str) -> bool {
        match self {
            Store::Folder(folder) => folder.join(file).is_file(),
            Store::Memory(files) => files.lock().is_ok_and(|files| files.contains_key(file)),
        }
    }

    fn write(&self, file: &str, bytes: &[u8]) -> Result<(), ProjectError> {
        match self {
            Store::Folder(folder) => {
                create_dir(folder)?;
                write_atomically(&folder.join(file), bytes)
            }
            Store::Memory(files) => {
                if let Ok(mut files) = files.lock() {
                    files.insert(file.to_owned(), bytes.to_vec());
                }
                Ok(())
            }
        }
    }

    fn read_json<T: for<'de> Deserialize<'de>>(&self, file: &str) -> Result<T, ProjectError> {
        let path = self.path(file);
        let bytes = match self {
            Store::Folder(_) => fs::read(&path).map_err(io_error(&path))?,
            Store::Memory(files) => files
                .lock()
                .ok()
                .and_then(|files| files.get(file).cloned())
                .ok_or_else(|| ProjectError::Damaged {
                    path: path.clone(),
                    reason: "the file is missing".to_owned(),
                })?,
        };
        serde_json::from_slice(&bytes).map_err(|error| ProjectError::Damaged {
            path,
            reason: error.to_string(),
        })
    }
}
