//! Libraries across files: other projects linked as libraries, whose
//! components, styles and variables a document uses through local copies
//! that follow the library when the document accepts its updates.
//!
//! Using a library asset copies it into the document: a component (a
//! variant brings its whole set) goes to a hidden page
//! ([`Document::library_page`]) and instances point at that copy; styles
//! and variables (with their collection) become local ones. Every copy
//! remembers which library and asset it came from and at which version, so
//! [`Document::library_updates`] can list what changed in the library and
//! [`Edit::update_from_library`] can bring copies up to date. Instances
//! keep their overrides through updates, the way they keep them through any
//! change of their main component.
//!
//! Libraries are read with [`LibrarySnapshot::open`]; the document only
//! stores where they are.

mod import;
mod snapshot;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use snapshot::{LibrarySnapshot, PublishedAsset};

use crate::library::{CollectionId, ModeId, StyleId, VariableId};
use crate::touch::Origin;
use crate::{Document, Edit, Node, NodeId, NodeKind};
use import::Importer;

/// Identifies a linked library within one document.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct LinkedLibraryId(pub u64);

impl std::fmt::Display for LinkedLibraryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// A project linked as a library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LinkedLibrary {
    /// Its id in this document.
    pub id: LinkedLibraryId,
    /// Its name, as the library project was named when linked.
    pub name: String,
    /// Its folder: relative to the linking project's folder where
    /// possible, so projects linked side by side can move together.
    pub path: String,
}

impl LinkedLibrary {
    /// The library's folder, with a relative [`LinkedLibrary::path`]
    /// resolved against `project_folder` (the linking project's folder;
    /// `None` for a document not saved as a project, which leaves relative
    /// paths relative to the working directory).
    pub fn folder(&self, project_folder: Option<&Path>) -> PathBuf {
        let path = Path::new(&self.path);
        match project_folder {
            Some(base) if path.is_relative() => base.join(path),
            _ => path.to_path_buf(),
        }
    }
}

/// Where a copy came from: a library and the id of the node, style,
/// variable or collection it copies there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct LibraryKey {
    /// The library.
    pub library: LinkedLibraryId,
    /// The id of the original in the library's document.
    pub key: u64,
}

/// A local style or variable copied from a library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImportedAsset {
    /// What it copies.
    pub key: LibraryKey,
    /// The version of the library asset it was copied at.
    pub version: String,
}

/// A local variable collection copied from a library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImportedCollection {
    /// What it copies.
    pub key: LibraryKey,
    /// The local mode for each mode of the library's collection.
    pub modes: BTreeMap<ModeId, ModeId>,
}

/// The local styles, variables and collections that are copies of library
/// assets. Stored on the document root.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryImports {
    /// Copied styles, by local id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub styles: BTreeMap<StyleId, ImportedAsset>,
    /// Copied variables, by local id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<VariableId, ImportedAsset>,
    /// Copied collections, by local id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub collections: BTreeMap<CollectionId, ImportedCollection>,
}

/// An asset a library publishes, or (as returned by
/// [`Edit::import_from_library`]) its local copy.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum LibraryAsset {
    /// A main component, a component set, or one variant of a set.
    Component(NodeId),
    /// A style.
    Style(StyleId),
    /// A variable.
    Variable(VariableId),
}

/// A library asset this document uses whose library holds a different
/// version than the document's copy.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LibraryUpdate {
    /// The asset in the library.
    pub asset: LibraryAsset,
    /// Its local copy.
    pub local: LibraryAsset,
    /// Its name in the library (or the copy's, if removed).
    pub name: String,
    /// The library no longer publishes it: the copy stays as it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

/// A library asset this document holds a copy of.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ImportedLibraryAsset {
    /// The asset in the library.
    pub asset: LibraryAsset,
    /// Its local copy.
    pub local: LibraryAsset,
    /// The version it was copied at.
    pub version: String,
}

/// The name of the hidden page holding components copied from libraries.
const LIBRARY_PAGE_NAME: &str = "Library components";

impl Document {
    /// The projects linked as libraries, in the order they were linked.
    pub fn linked_libraries(&self) -> &[LinkedLibrary] {
        self.node(self.root())
            .map(|root| root.linked_libraries.as_slice())
            .unwrap_or_default()
    }

    /// The linked library with this id.
    pub fn linked_library(&self, id: LinkedLibraryId) -> Option<&LinkedLibrary> {
        self.linked_libraries()
            .iter()
            .find(|library| library.id == id)
    }

    /// The hidden page holding the components copied from libraries, once
    /// one has been used. Page lists and canvases leave it out.
    pub fn library_page(&self) -> Option<NodeId> {
        self.pages()
            .iter()
            .copied()
            .find(|page| self.node(*page).is_some_and(|node| node.library_page))
    }

    /// The pages people work on, in order: every page but the hidden
    /// [`Document::library_page`]. Page lists show these.
    pub fn canvas_pages(&self) -> Vec<NodeId> {
        self.pages()
            .iter()
            .copied()
            .filter(|page| self.node(*page).is_some_and(|node| !node.library_page))
            .collect()
    }

    /// The assets of `library` this document holds copies of: components
    /// and component sets (each once, by its published root), styles and
    /// variables.
    pub fn imported_from_library(&self, library: LinkedLibraryId) -> Vec<ImportedLibraryAsset> {
        let mut found = Vec::new();
        if let Some(page) = self.library_page() {
            for id in self.children(page) {
                let Some(node) = self.node(*id) else { continue };
                if let Some(key) = node.library_key
                    && key.library == library
                {
                    found.push(ImportedLibraryAsset {
                        asset: LibraryAsset::Component(NodeId(key.key)),
                        local: LibraryAsset::Component(*id),
                        version: node.library_version.clone(),
                    });
                }
            }
        }
        let imports = self.library_imports();
        for (local, imported) in &imports.styles {
            if imported.key.library == library && self.library().style(*local).is_some() {
                found.push(ImportedLibraryAsset {
                    asset: LibraryAsset::Style(StyleId(imported.key.key)),
                    local: LibraryAsset::Style(*local),
                    version: imported.version.clone(),
                });
            }
        }
        for (local, imported) in &imports.variables {
            if imported.key.library == library && self.library().variable(*local).is_some() {
                found.push(ImportedLibraryAsset {
                    asset: LibraryAsset::Variable(VariableId(imported.key.key)),
                    local: LibraryAsset::Variable(*local),
                    version: imported.version.clone(),
                });
            }
        }
        found
    }

    /// The copies of `library`'s assets that differ from what `snapshot`
    /// (the library as it is now) publishes. Empty when everything is up to
    /// date.
    pub fn library_updates(
        &self,
        library: LinkedLibraryId,
        snapshot: &LibrarySnapshot,
    ) -> Vec<LibraryUpdate> {
        self.imported_from_library(library)
            .into_iter()
            .filter_map(|imported| {
                let current = snapshot.version(imported.asset);
                if current == Some(imported.version.as_str()) {
                    return None;
                }
                let name = snapshot
                    .name_of(imported.asset)
                    .or_else(|| self.local_name(imported.local))
                    .unwrap_or_default();
                Some(LibraryUpdate {
                    asset: imported.asset,
                    local: imported.local,
                    name,
                    removed: current.is_none(),
                })
            })
            .collect()
    }

    fn library_imports(&self) -> &LibraryImports {
        static EMPTY: std::sync::LazyLock<LibraryImports> =
            std::sync::LazyLock::new(LibraryImports::default);
        self.node(self.root())
            .map(|root| &root.library_imports)
            .unwrap_or(&EMPTY)
    }

    fn local_name(&self, asset: LibraryAsset) -> Option<String> {
        let library = self.library();
        match asset {
            LibraryAsset::Component(id) => self.node(id).map(|node| node.name.clone()),
            LibraryAsset::Style(id) => library.style(id).map(|style| style.name.clone()),
            LibraryAsset::Variable(id) => {
                library.variable(id).map(|variable| variable.name.clone())
            }
        }
    }
}

impl Edit<'_> {
    /// Links the project in `path` as a library named `name` and returns
    /// its id. Linking a path that is already linked returns the existing
    /// library. `path` is stored as given (see [`LinkedLibrary::path`]);
    /// the folder need not exist yet.
    pub fn link_library(
        &mut self,
        name: impl Into<String>,
        path: impl Into<String>,
    ) -> LinkedLibraryId {
        let path = path.into();
        if let Some(existing) = self
            .linked_libraries()
            .iter()
            .find(|library| library.path == path)
        {
            return existing.id;
        }
        let id = LinkedLibraryId(self.fresh_id());
        let library = LinkedLibrary {
            id,
            name: name.into(),
            path,
        };
        let root = self.root();
        self.update(root, |root| root.linked_libraries.push(library));
        id
    }

    /// Unlinks a library. Its copies stay in the document and keep working
    /// as ordinary local components, styles and variables; they no longer
    /// receive updates. Does nothing if the library is not linked.
    pub fn unlink_library(&mut self, id: LinkedLibraryId) {
        let root = self.root();
        self.update(root, |root| {
            root.linked_libraries.retain(|library| library.id != id)
        });
    }

    /// Makes a library asset usable in this document and returns its local
    /// copy: the copy of a component (a variant's whole set is copied; the
    /// copy of the variant is returned), style or variable, with everything
    /// it uses. An asset copied before is reused as it is; updates are
    /// [`Edit::update_from_library`]'s job.
    ///
    /// `snapshot` is `library` as read from its folder. Returns `None` if
    /// `library` is not linked or `snapshot` does not publish `asset`.
    pub fn import_from_library(
        &mut self,
        library: LinkedLibraryId,
        snapshot: &LibrarySnapshot,
        asset: LibraryAsset,
    ) -> Option<LibraryAsset> {
        self.linked_library(library)?;
        self.with_origin(Origin::Derived, |edit| {
            let mut importer = Importer::new(edit, library, snapshot);
            match asset {
                LibraryAsset::Component(id) => importer.component(id).map(LibraryAsset::Component),
                LibraryAsset::Style(id) => importer.existing_style(id).map(LibraryAsset::Style),
                LibraryAsset::Variable(id) => {
                    importer.existing_variable(id).map(LibraryAsset::Variable)
                }
            }
        })
    }

    /// Brings the copies of `assets` (library assets, as listed by
    /// [`Document::library_updates`]) to what `snapshot` publishes now.
    /// Instances of updated components follow, keeping their overrides.
    /// Assets the library no longer publishes, or that this document holds
    /// no copy of, are left alone.
    pub fn update_from_library(
        &mut self,
        library: LinkedLibraryId,
        snapshot: &LibrarySnapshot,
        assets: &[LibraryAsset],
    ) {
        if self.linked_library(library).is_none() {
            return;
        }
        let imported = self.imported_from_library(library);
        self.with_origin(Origin::Derived, |edit| {
            let mut importer = Importer::new(edit, library, snapshot);
            for asset in assets {
                if snapshot.version(*asset).is_none()
                    || !imported.iter().any(|copy| copy.asset == *asset)
                {
                    continue;
                }
                match *asset {
                    LibraryAsset::Component(root) => {
                        importer.copy_root(root);
                    }
                    LibraryAsset::Style(id) => {
                        importer.style(id);
                    }
                    LibraryAsset::Variable(id) => {
                        importer.variable(id);
                    }
                }
            }
        });
    }

    /// The hidden page for library components, created (last, hidden from
    /// page lists) if there is none.
    fn make_library_page(&mut self) -> NodeId {
        if let Some(page) = self.library_page() {
            return page;
        }
        let mut page = Node::new(NodeKind::Page);
        page.name = LIBRARY_PAGE_NAME.to_owned();
        page.library_page = true;
        let root = self.root();
        self.insert_unchecked(page, root, usize::MAX)
            .expect("the root always exists")
    }

    /// The document's import records, for changing a copy of them.
    fn imports(&self) -> LibraryImports {
        self.library_imports().clone()
    }

    /// Changes the document's import records.
    fn update_imports(&mut self, change: impl FnOnce(&mut LibraryImports)) {
        let root = self.root();
        self.update(root, |root| change(&mut root.library_imports));
    }
}
