//! Libraries across files: linking other projects and using, and updating,
//! their components, styles and variables.
//!
//! Library assets are used through the ordinary commands: `instance.create`,
//! `style.apply` and `variable.bind` take a `library` and the asset's id in
//! that library, and copy it into the file first. These commands link,
//! list and update.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use misketch_core::{LibraryAsset, LibrarySnapshot, LinkedLibrary, LinkedLibraryId, NodeKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<LibraryLink>();
    registry.add::<LibraryUnlink>();
    registry.add::<LibraryList>();
    registry.add::<LibraryAssets>();
    registry.add::<LibraryImport>();
    registry.add::<LibraryUpdates>();
    registry.add::<LibraryUpdate>();
}

/// A linked library and the library as read from its folder now.
///
/// # Errors
///
/// Fails if the library is not linked or its folder cannot be read.
fn open(
    context: &Context,
    library: LinkedLibraryId,
) -> Result<(LinkedLibrary, Arc<LibrarySnapshot>), CommandError> {
    let linked = context
        .document()
        .linked_library(library)
        .cloned()
        .ok_or_else(|| {
            CommandError::failed(format!(
                "No library {library} is linked to this file. List libraries with library.list."
            ))
        })?;
    let folder = linked.folder(context.project_folder());
    let snapshot = LibrarySnapshot::open(&folder).map_err(|error| {
        CommandError::failed(format!(
            "The library {} cannot be read: {error} Link it again with library.link if it moved.",
            linked.name
        ))
    })?;
    Ok((linked, snapshot))
}

/// Copies a library asset into the file (unless it is there already) and
/// returns its local copy. Part of the running command's change.
///
/// # Errors
///
/// Fails if the library cannot be read or does not publish `asset`.
pub(crate) fn import(
    context: &mut Context,
    library: LinkedLibraryId,
    asset: LibraryAsset,
) -> Result<LibraryAsset, CommandError> {
    let (linked, snapshot) = open(context, library)?;
    context
        .edit(|edit| edit.import_from_library(library, &snapshot, asset))
        .ok_or_else(|| {
            CommandError::failed(format!(
                "The library {} publishes no {}. List what it publishes with library.assets.",
                linked.name,
                describe_asset(asset)
            ))
        })
}

fn describe_asset(asset: LibraryAsset) -> String {
    match asset {
        LibraryAsset::Component(id) => format!("component {id}"),
        LibraryAsset::Style(id) => format!("style {id}"),
        LibraryAsset::Variable(id) => format!("variable {id}"),
    }
}

/// `target` relative to `base` when both are absolute, such as
/// `../Design System` for side by side folders.
fn relative_path(base: &Path, target: &Path) -> Option<PathBuf> {
    if !base.is_absolute() || !target.is_absolute() {
        return None;
    }
    let base: Vec<Component> = base.components().collect();
    let target: Vec<Component> = target.components().collect();
    let shared = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    // Different drives or roots: no relative path.
    if shared == 0 {
        return None;
    }
    let mut relative = PathBuf::new();
    for _ in shared..base.len() {
        relative.push("..");
    }
    for part in &target[shared..] {
        relative.push(part);
    }
    Some(relative)
}

/// What `library.link` returns.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LinkedLibraryResult {
    /// The library's id in this file.
    pub id: LinkedLibraryId,
    /// Its name.
    pub name: String,
    /// Its folder, as stored.
    pub path: String,
}

/// Links another project as a library.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LibraryLink {
    /// The library project's folder (the one holding `misketch.json`).
    /// Stored relative to this project's folder when possible.
    pub path: String,
    /// The name to show. Defaults to the library project's name.
    pub name: Option<String>,
}

impl Command for LibraryLink {
    type Output = LinkedLibraryResult;
    const ID: &'static str = "library.link";
    const LABEL: &'static str = "Link library";
    const DESCRIPTION: &'static str = "Links another misketch project folder as a library, so this file can use its components, styles and variables (see library.assets) and receive their updates. Linking a folder already linked returns it again. Returns the library's id, name and stored path.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<LinkedLibraryResult, CommandError> {
        let given = PathBuf::from(&self.path);
        let base = context.project_folder().map(Path::to_path_buf);
        let folder = match &base {
            Some(base) if given.is_relative() => base.join(&given),
            _ => given.clone(),
        };
        let snapshot = LibrarySnapshot::open(&folder).map_err(|error| {
            CommandError::failed(format!("{} cannot be linked: {error}", self.path))
        })?;
        let canonical = folder.canonicalize().unwrap_or(folder);
        if let Some(base) = &base
            && base.canonicalize().ok().as_deref() == Some(canonical.as_path())
        {
            return Err(CommandError::failed(
                "A project cannot be its own library. Pick another project folder.",
            ));
        }
        let stored = base
            .and_then(|base| relative_path(&base.canonicalize().ok()?, &canonical))
            .unwrap_or(canonical)
            .to_string_lossy()
            .into_owned();
        let name = self.name.unwrap_or_else(|| snapshot.name().to_owned());
        let id = context.edit(|edit| edit.link_library(name, stored));
        let linked = context.document().linked_library(id).expect("just linked");
        Ok(LinkedLibraryResult {
            id,
            name: linked.name.clone(),
            path: linked.path.clone(),
        })
    }
}

/// Unlinks a library.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LibraryUnlink {
    /// The library, from library.list.
    pub library: LinkedLibraryId,
}

impl Command for LibraryUnlink {
    type Output = ();
    const ID: &'static str = "library.unlink";
    const LABEL: &'static str = "Unlink library";
    const DESCRIPTION: &'static str = "Unlinks a library. Its components, styles and variables already used in this file stay and keep working, but no longer receive updates. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        if context.document().linked_library(self.library).is_none() {
            return Err(CommandError::failed(format!(
                "No library {} is linked to this file. List libraries with library.list.",
                self.library
            )));
        }
        context.edit(|edit| edit.unlink_library(self.library));
        Ok(())
    }
}

/// Lists linked libraries.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LibraryList {}

impl Command for LibraryList {
    type Output = Vec<Value>;
    const ID: &'static str = "library.list";
    const LABEL: &'static str = "List libraries";
    const DESCRIPTION: &'static str = "Lists the libraries linked to this file. Returns each one's id, name, path and status (`ok`, or `missing` when its folder cannot be read), and when ok how many components, styles and variables it publishes, how many of them this file uses, and how many of those have updates.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Value>, CommandError> {
        let document = context.document();
        let list = document
            .linked_libraries()
            .iter()
            .map(|linked| {
                let mut entry = json!({
                    "id": linked.id,
                    "name": linked.name,
                    "path": linked.path,
                });
                let object = entry.as_object_mut().expect("an object");
                let folder = linked.folder(context.project_folder());
                match LibrarySnapshot::open(&folder) {
                    Ok(snapshot) => {
                        let assets = snapshot.assets();
                        let count = |wanted: fn(&LibraryAsset) -> bool| {
                            assets.iter().filter(|entry| wanted(&entry.asset)).count()
                        };
                        object.insert("status".into(), json!("ok"));
                        object.insert(
                            "components".into(),
                            json!(count(|asset| matches!(asset, LibraryAsset::Component(_)))),
                        );
                        object.insert(
                            "styles".into(),
                            json!(count(|asset| matches!(asset, LibraryAsset::Style(_)))),
                        );
                        object.insert(
                            "variables".into(),
                            json!(count(|asset| matches!(asset, LibraryAsset::Variable(_)))),
                        );
                        object.insert(
                            "used".into(),
                            json!(document.imported_from_library(linked.id).len()),
                        );
                        object.insert(
                            "updates".into(),
                            json!(document.library_updates(linked.id, &snapshot).len()),
                        );
                    }
                    Err(error) => {
                        object.insert("status".into(), json!("missing"));
                        object.insert("error".into(), json!(error.to_string()));
                    }
                }
                entry
            })
            .collect();
        Ok(list)
    }
}

/// Lists what a library publishes.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LibraryAssets {
    /// The library, from library.list.
    pub library: LinkedLibraryId,
    /// Only assets whose name contains this, ignoring case.
    pub name: Option<String>,
}

impl Command for LibraryAssets {
    type Output = Vec<Value>;
    const ID: &'static str = "library.assets";
    const LABEL: &'static str = "List library assets";
    const DESCRIPTION: &'static str = "Lists the components and component sets, styles and variables a linked library publishes. Returns each asset as {type, id} with its name, description, and size and variants (id and name) for components, kind for styles and variables, and collection for variables. Use the ids with `library` in instance.create, style.apply and variable.bind.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Value>, CommandError> {
        let (_, snapshot) = open(context, self.library)?;
        let filter = self.name.map(|name| name.to_lowercase());
        Ok(snapshot
            .assets()
            .into_iter()
            .filter(|entry| {
                filter
                    .as_ref()
                    .is_none_or(|filter| entry.name.to_lowercase().contains(filter))
            })
            .filter_map(|entry| serde_json::to_value(entry).ok())
            .collect())
    }
}

/// Copies a library asset into the file.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LibraryImport {
    /// The library, from library.list.
    pub library: LinkedLibraryId,
    /// The asset, as library.assets lists it: `{"type": "component", "id":
    /// 12}` (a component, component set or variant), `{"type": "style",
    /// "id": 3}` or `{"type": "variable", "id": 7}`.
    pub asset: LibraryAsset,
}

impl Command for LibraryImport {
    type Output = LibraryAsset;
    const ID: &'static str = "library.import";
    const LABEL: &'static str = "Use library asset";
    const DESCRIPTION: &'static str = "Copies a library's component, style or variable into this file, where it follows the library's updates, and returns the local copy as {type, id}. Usually not needed: instance.create, style.apply and variable.bind take `library` and do this themselves.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<LibraryAsset, CommandError> {
        import(context, self.library, self.asset)
    }
}

/// Lists available library updates.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LibraryUpdates {
    /// Only this library. Omit for every linked library.
    pub library: Option<LinkedLibraryId>,
}

impl Command for LibraryUpdates {
    type Output = Vec<Value>;
    const ID: &'static str = "library.updates";
    const LABEL: &'static str = "List library updates";
    const DESCRIPTION: &'static str = "Lists the library components, styles and variables this file uses that changed in their library since they were copied. Returns each update's library, asset ({type, id} in the library), local copy, name, and `removed` when the library no longer publishes it. Missing libraries are skipped. Accept updates with library.update.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Value>, CommandError> {
        let libraries = libraries(context, self.library)?;
        let document = context.document();
        let mut list = Vec::new();
        for library in libraries {
            let Ok((_, snapshot)) = open(context, library) else {
                continue;
            };
            for update in document.library_updates(library, &snapshot) {
                let mut entry = serde_json::to_value(update).unwrap_or_default();
                if let Some(object) = entry.as_object_mut() {
                    object.insert("library".into(), json!(library));
                }
                list.push(entry);
            }
        }
        Ok(list)
    }
}

/// The given library, checked, or every linked library.
fn libraries(
    context: &Context,
    library: Option<LinkedLibraryId>,
) -> Result<Vec<LinkedLibraryId>, CommandError> {
    let linked = context.document().linked_libraries();
    match library {
        Some(id) if linked.iter().any(|library| library.id == id) => Ok(vec![id]),
        Some(id) => Err(CommandError::failed(format!(
            "No library {id} is linked to this file. List libraries with library.list."
        ))),
        None => Ok(linked.iter().map(|library| library.id).collect()),
    }
}

/// What `library.update` returns.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UpdatedAssets {
    /// How many assets were brought up to date.
    pub updated: usize,
}

/// Accepts library updates.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LibraryUpdate {
    /// Only this library's updates. Omit for every linked library.
    pub library: Option<LinkedLibraryId>,
    /// Only these assets (as library.updates lists them, ids in the
    /// library); needs `library`. Omit to accept every update.
    pub assets: Option<Vec<LibraryAsset>>,
}

impl Command for LibraryUpdate {
    type Output = UpdatedAssets;
    const ID: &'static str = "library.update";
    const LABEL: &'static str = "Accept library updates";
    const DESCRIPTION: &'static str = "Brings the library components, styles and variables this file uses up to date with their libraries, as one undoable step. Instances keep their overrides. Returns how many assets were updated.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<UpdatedAssets, CommandError> {
        if self.assets.is_some() && self.library.is_none() {
            return Err(CommandError::failed(
                "Pass `library` with `assets`: asset ids are ids in one library.",
            ));
        }
        let mut updated = 0;
        for library in libraries(context, self.library)? {
            let snapshot = match open(context, library) {
                Ok((_, snapshot)) => snapshot,
                Err(error) if self.library.is_some() => return Err(error),
                Err(_) => continue,
            };
            let available: Vec<LibraryAsset> = context
                .document()
                .library_updates(library, &snapshot)
                .into_iter()
                .filter(|update| !update.removed)
                .map(|update| update.asset)
                .collect();
            let chosen: Vec<LibraryAsset> = match &self.assets {
                Some(assets) => available
                    .into_iter()
                    .filter(|asset| assets.contains(asset))
                    .collect(),
                None => available,
            };
            if chosen.is_empty() {
                continue;
            }
            updated += chosen.len();
            context.edit(|edit| edit.update_from_library(library, &snapshot, &chosen));
        }
        Ok(UpdatedAssets { updated })
    }
}

/// The local copy of library component `component` (a component, variant
/// or set's default variant), for placing an instance of it.
///
/// # Errors
///
/// Fails if the library cannot be read or does not publish the component.
pub(crate) fn import_component(
    context: &mut Context,
    library: LinkedLibraryId,
    component: misketch_core::NodeId,
) -> Result<misketch_core::NodeId, CommandError> {
    let local = match import(context, library, LibraryAsset::Component(component))? {
        LibraryAsset::Component(local) => local,
        other => {
            return Err(CommandError::failed(format!(
                "{} is not a component.",
                describe_asset(other)
            )));
        }
    };
    // A component set stands for its first variant.
    let document = context.document();
    Ok(match document.node(local) {
        Some(node) if node.kind == NodeKind::ComponentSet => {
            node.children().first().copied().unwrap_or(local)
        }
        _ => local,
    })
}
