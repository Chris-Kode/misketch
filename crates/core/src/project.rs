use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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

/// The on-disk format version this client writes and the newest it can read.
const FORMAT: u32 = 1;
const MANIFEST: &str = "misketch.json";
const STYLES: &str = "styles.json";
const VARIABLES: &str = "variables.json";
const PAGES: &str = "pages";
const COMMENTS: &str = "comments.json";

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

        let mut nodes = Vec::new();
        for page in manifest.document.children() {
            let path = page_path(&folder, *page);
            if path.is_file() {
                let page_file: PageFile = read_json(&path, &mut written)?;
                nodes.extend(page_file.nodes);
            }
        }
        nodes.push(manifest.document);
        let mut document = Document::from_nodes(nodes).map_err(|error| ProjectError::Damaged {
            path: manifest_path,
            reason: error.to_string(),
        })?;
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
        document.set_library(Library::from_files(styles, variables));

        Ok(Self {
            assets: Assets::in_folder(folder.join("assets")),
            folder,
            name: manifest.name,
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

    fn write_json(&mut self, path: PathBuf, value: &impl Serialize) -> Result<(), ProjectError> {
        let mut json = serde_json::to_vec_pretty(value).map_err(|error| ProjectError::Damaged {
            path: path.clone(),
            reason: error.to_string(),
        })?;
        json.push(b'\n');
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
