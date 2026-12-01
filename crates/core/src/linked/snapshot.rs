//! Reading a library project: what it publishes, and a version for each
//! asset, cached per folder.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use kurbo::Size;
use serde::Serialize;

use super::LibraryAsset;
use crate::library::StyleSlot;
use crate::{
    ComponentPropertyKind, Document, NodeId, NodeKind, Project, ProjectError, PropertyValue,
    VariableValue,
};

/// A library project as read from its folder: its document and the
/// versions of the assets it publishes. Cheap to share between threads.
#[derive(Debug)]
pub struct LibrarySnapshot {
    name: String,
    document: Document,
    versions: HashMap<LibraryAsset, String>,
}

/// One asset a library publishes, for listing and inserting.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PublishedAsset {
    /// The asset.
    pub asset: LibraryAsset,
    /// Its name; `/` separates groups.
    pub name: String,
    /// Its documentation.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Components and component sets: their size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// Component sets: their variants, each with its own id (pass it to
    /// insert that variant) and name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<(NodeId, String)>,
    /// Variables: the collection's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection: Option<String>,
    /// Styles: `paint`, `text`, `effect` or `grid`; variables: `color`,
    /// `number`, `string` or `boolean`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// When the files of a project folder last changed, cheaply: their count,
/// total size and latest modification time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    files: usize,
    bytes: u64,
    modified: Option<SystemTime>,
}

fn stamp(folder: &Path) -> Stamp {
    let mut stamp = Stamp {
        files: 0,
        bytes: 0,
        modified: None,
    };
    let mut note = |path: &Path| {
        if let Ok(metadata) = std::fs::metadata(path) {
            stamp.files += 1;
            stamp.bytes += metadata.len();
            let modified = metadata.modified().ok();
            stamp.modified = stamp.modified.max(modified);
        }
    };
    for file in ["misketch.json", "styles.json", "variables.json"] {
        note(&folder.join(file));
    }
    if let Ok(pages) = std::fs::read_dir(folder.join("pages")) {
        for page in pages.flatten() {
            note(&page.path());
        }
    }
    stamp
}

/// Snapshots by folder, with the stamp they were read at.
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

type Cache = HashMap<PathBuf, (Stamp, Arc<LibrarySnapshot>)>;

impl LibrarySnapshot {
    /// The library project in `folder`, as it is on disk now.
    ///
    /// Reads are cached per folder and only redone when the project's files
    /// change, which costs a few file metadata reads. A first read (or a
    /// read after the library changed) parses the project and can take a
    /// while for big libraries: hosts call this off the UI thread to warm
    /// the cache.
    ///
    /// # Errors
    ///
    /// Fails if the folder is missing, is not a misketch project, or a file
    /// in it is damaged.
    pub fn open(folder: &Path) -> Result<Arc<Self>, ProjectError> {
        let folder = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        let current = stamp(&folder);
        if let Some((cached, snapshot)) = lock().get(&folder)
            && *cached == current
        {
            return Ok(snapshot.clone());
        }
        let project = Project::open(&folder)?;
        let snapshot = Arc::new(Self::from_document(
            project.name().to_owned(),
            project.document().clone(),
        ));
        lock().insert(folder, (current, snapshot.clone()));
        Ok(snapshot)
    }

    /// A snapshot of a library document already in memory.
    pub fn from_document(name: String, document: Document) -> Self {
        let mut versions = HashMap::new();
        let mut hasher = Versions {
            document: &document,
            memo: HashMap::new(),
            visiting: BTreeSet::new(),
        };
        for asset in published(&document) {
            let version = hasher.version(asset);
            versions.insert(asset, version);
        }
        Self {
            name,
            document,
            versions,
        }
    }

    /// The library project's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The library's document, for reading assets and rendering their
    /// thumbnails (render a component with its id from
    /// [`PublishedAsset::asset`]).
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// The current version of a published asset; `None` if the library no
    /// longer publishes it.
    pub fn version(&self, asset: LibraryAsset) -> Option<&str> {
        self.versions.get(&asset).map(String::as_str)
    }

    /// What the library publishes: its components and component sets (not
    /// those whose name starts with `_` or `.`, nor its own copies of other
    /// libraries' components), its styles and its variables, in document
    /// order.
    pub fn assets(&self) -> Vec<PublishedAsset> {
        let document = &self.document;
        let library = document.library();
        published(document)
            .into_iter()
            .filter_map(|asset| {
                let entry = match asset {
                    LibraryAsset::Component(id) => {
                        let node = document.node(id)?;
                        let variants = if node.kind == NodeKind::ComponentSet {
                            node.children()
                                .iter()
                                .filter_map(|id| Some((*id, document.node(*id)?.name.clone())))
                                .collect()
                        } else {
                            Vec::new()
                        };
                        PublishedAsset {
                            asset,
                            name: node.name.clone(),
                            description: node.description.clone(),
                            size: Some(node.size),
                            variants,
                            collection: None,
                            kind: None,
                        }
                    }
                    LibraryAsset::Style(id) => {
                        let style = library.style(id)?;
                        PublishedAsset {
                            asset,
                            name: style.name.clone(),
                            description: style.description.clone(),
                            size: None,
                            variants: Vec::new(),
                            collection: None,
                            kind: Some(lowercase(&style.value.kind())),
                        }
                    }
                    LibraryAsset::Variable(id) => {
                        let variable = library.variable(id)?;
                        PublishedAsset {
                            asset,
                            name: variable.name.clone(),
                            description: variable.description.clone(),
                            size: None,
                            variants: Vec::new(),
                            collection: library
                                .collection(variable.collection)
                                .map(|collection| collection.name.clone()),
                            kind: Some(lowercase(&variable.kind)),
                        }
                    }
                };
                Some(entry)
            })
            .collect()
    }

    /// The name of a published asset (of a component's, also when not
    /// published itself).
    pub fn name_of(&self, asset: LibraryAsset) -> Option<String> {
        let library = self.document.library();
        match asset {
            LibraryAsset::Component(id) => self.document.node(id).map(|node| node.name.clone()),
            LibraryAsset::Style(id) => library.style(id).map(|style| style.name.clone()),
            LibraryAsset::Variable(id) => {
                library.variable(id).map(|variable| variable.name.clone())
            }
        }
    }

    /// The published asset holding the component `id` of the library: the
    /// component itself, or its component set for a variant.
    pub fn asset_of_component(&self, id: NodeId) -> Option<LibraryAsset> {
        let node = self.document.node(id)?;
        let root = match node.kind {
            NodeKind::Component => self
                .document
                .parent(id)
                .filter(|parent| {
                    self.document
                        .node(*parent)
                        .is_some_and(|parent| parent.kind == NodeKind::ComponentSet)
                })
                .unwrap_or(id),
            NodeKind::ComponentSet => id,
            _ => return None,
        };
        Some(LibraryAsset::Component(root))
    }
}

fn lock() -> std::sync::MutexGuard<'static, Cache> {
    CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lowercase(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Every asset `document` publishes, in document order.
fn published(document: &Document) -> Vec<LibraryAsset> {
    let mut assets = Vec::new();
    for page in document.pages() {
        if document.node(*page).is_some_and(|node| node.library_page) {
            continue;
        }
        for id in document.descendants(*page) {
            let Some(node) = document.node(id) else {
                continue;
            };
            let hidden = node.name.starts_with('_') || node.name.starts_with('.');
            let in_set = document
                .parent(id)
                .and_then(|parent| document.node(parent))
                .is_some_and(|parent| parent.kind == NodeKind::ComponentSet);
            let publishable = match node.kind {
                NodeKind::ComponentSet => true,
                NodeKind::Component => !in_set,
                _ => false,
            };
            if publishable && !hidden && document.instance_of(id).is_none() {
                assets.push(LibraryAsset::Component(id));
            }
        }
    }
    let library = document.library();
    assets.extend(
        library
            .styles()
            .into_iter()
            .map(|(id, _)| LibraryAsset::Style(id)),
    );
    for (collection, _) in library.collections() {
        assets.extend(
            library
                .variables(collection)
                .into_iter()
                .map(|(id, _)| LibraryAsset::Variable(id)),
        );
    }
    assets
}

/// Works out asset versions: a hash of the asset's content and of the
/// versions of everything it uses (nested components, styles, variables),
/// so a change to a dependency is an update of every asset using it.
struct Versions<'d> {
    document: &'d Document,
    memo: HashMap<LibraryAsset, String>,
    /// Guards against cycles (a component whose instance swap default is
    /// itself, aliases going round).
    visiting: BTreeSet<LibraryAsset>,
}

impl Versions<'_> {
    fn version(&mut self, asset: LibraryAsset) -> String {
        if let Some(version) = self.memo.get(&asset) {
            return version.clone();
        }
        if !self.visiting.insert(asset) {
            return String::new();
        }
        let mut hasher = blake3::Hasher::new();
        let mut dependencies = BTreeSet::new();
        let document = self.document;
        let library = document.library();
        match asset {
            LibraryAsset::Component(root) => {
                for id in std::iter::once(root).chain(document.descendants(root)) {
                    let Some(node) = document.node(id) else {
                        continue;
                    };
                    hasher.update(&serde_json::to_vec(node).unwrap_or_default());
                    dependencies.extend(node_dependencies(document, node));
                }
                dependencies.remove(&asset);
            }
            LibraryAsset::Style(id) => {
                if let Some(style) = library.style(id) {
                    hasher.update(&serde_json::to_vec(style).unwrap_or_default());
                }
            }
            LibraryAsset::Variable(id) => {
                if let Some(variable) = library.variable(id) {
                    hasher.update(&serde_json::to_vec(variable).unwrap_or_default());
                    if let Some(collection) = library.collection(variable.collection) {
                        hasher.update(&serde_json::to_vec(&collection.modes).unwrap_or_default());
                    }
                    for value in variable.values.values() {
                        if let VariableValue::Alias(target) = value {
                            dependencies.insert(LibraryAsset::Variable(*target));
                        }
                    }
                }
            }
        }
        for dependency in dependencies {
            hasher.update(self.version(dependency).as_bytes());
        }
        let version = hasher.finalize().to_hex()[..16].to_owned();
        self.visiting.remove(&asset);
        self.memo.insert(asset, version.clone());
        version
    }
}

/// The assets a library node uses: styles, bound variables, and the
/// components of nested instances and instance swap values.
pub(super) fn node_dependencies(document: &Document, node: &crate::Node) -> Vec<LibraryAsset> {
    let mut found = Vec::new();
    for slot in StyleSlot::ALL {
        if let Some(style) = slot.of(node) {
            found.push(LibraryAsset::Style(style));
        }
    }
    found.extend(node.bindings.values().map(|id| LibraryAsset::Variable(*id)));
    let mut components: Vec<NodeId> = node.component.into_iter().collect();
    for value in node.property_values.values() {
        if let PropertyValue::InstanceSwap(Some(id)) = value {
            components.push(*id);
        }
    }
    for property in &node.component_properties {
        if let ComponentPropertyKind::InstanceSwap { default, preferred } = &property.kind {
            components.extend(default.iter().chain(preferred));
        }
    }
    for component in components {
        if let Some(asset) = publish_root(document, component) {
            found.push(asset);
        }
    }
    found
}

/// The published asset a component belongs to (its set for a variant).
pub(super) fn publish_root(document: &Document, component: NodeId) -> Option<LibraryAsset> {
    let node = document.node(component)?;
    if node.kind != NodeKind::Component {
        return None;
    }
    let root = document
        .parent(component)
        .filter(|parent| {
            document
                .node(*parent)
                .is_some_and(|parent| parent.kind == NodeKind::ComponentSet)
        })
        .unwrap_or(component);
    Some(LibraryAsset::Component(root))
}
