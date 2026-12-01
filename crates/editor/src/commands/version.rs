//! Named versions of the file: saving, listing and restoring them.

use misketch_core::Version;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<VersionSave>();
    registry.add::<VersionList>();
    registry.add::<VersionRestore>();
}

/// Saves a named version of the file.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VersionSave {
    /// What the version is called, such as `Before the redesign`.
    pub name: String,
}

impl Command for VersionSave {
    type Output = Version;
    const ID: &'static str = "version.save";
    const LABEL: &'static str = "Save version";
    const DESCRIPTION: &'static str = "Saves the whole file (pages, layers, styles and variables) as a named version that version.restore can bring back. Returns the version: its id, name and creation time in seconds since the Unix epoch.";
    const CATEGORY: Category = Category::History;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<Version, CommandError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(CommandError::failed(
                "The version needs a name. Say what it is, such as `Before the redesign`.",
            ));
        }
        let version = context
            .versions()
            .save(context.document(), name)
            .map_err(|error| CommandError::failed(error.to_string()))?;
        context.announce_versions();
        Ok(version)
    }
}

/// Lists the saved versions.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct VersionList {}

impl Command for VersionList {
    type Output = Vec<Version>;
    const ID: &'static str = "version.list";
    const LABEL: &'static str = "Show version history";
    const DESCRIPTION: &'static str = "Lists the file's saved versions, oldest first. Returns each version's id, name and creation time in seconds since the Unix epoch.";
    const CATEGORY: Category = Category::History;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Version>, CommandError> {
        context
            .versions()
            .list()
            .map_err(|error| CommandError::failed(error.to_string()))
    }
}

/// Brings back a saved version.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VersionRestore {
    /// The version's id, from version.list.
    pub version: u32,
}

impl Command for VersionRestore {
    type Output = ();
    const ID: &'static str = "version.restore";
    const LABEL: &'static str = "Restore version";
    const DESCRIPTION: &'static str = "Turns the whole file back into a saved version, as one change that undo reverses; layers that exist in both keep their ids. Save a version first to keep the current state. Returns nothing.";
    const CATEGORY: Category = Category::History;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let snapshot = context
            .versions()
            .load(self.version)
            .map_err(|error| CommandError::failed(error.to_string()))?;
        context.edit(|edit| edit.restore(&snapshot));
        Ok(())
    }
}
