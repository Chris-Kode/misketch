//! Export presets saved on layers, and exporting.

use std::path::PathBuf;

use misketch_core::ExportSetting;
use misketch_render::export_file_name;
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::update_targets;
use crate::registry::Registry;
use crate::{
    Category, Command, CommandError, CommandKind, Context, ExportFile, HostAction, Shortcut,
    Targets,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ExportSettingAdd>();
    registry.add::<ExportSettingRemove>();
    registry.add::<ExportRun>();
}

/// Adds an export preset.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ExportSettingAdd {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The preset, such as `{"format": "png", "constraint": {"type":
    /// "scale", "value": 2}, "suffix": "@2x"}`. Defaults to PNG at 1x.
    pub setting: Option<ExportSetting>,
}

impl Command for ExportSettingAdd {
    type Output = ();
    const ID: &'static str = "export_setting.add";
    const LABEL: &'static str = "Add export setting";
    const DESCRIPTION: &'static str = "Saves an export preset (format, scale or size, file suffix) on layers, used by export.run. Returns nothing.";
    const CATEGORY: Category = Category::Export;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let setting = self.setting.unwrap_or_default();
        update_targets(context, &self.layers, |node| {
            node.export_settings.push(setting.clone())
        })?;
        Ok(())
    }
}

/// Removes an export preset.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ExportSettingRemove {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the preset, from 0. Omit to remove the last.
    pub index: Option<usize>,
}

impl Command for ExportSettingRemove {
    type Output = ();
    const ID: &'static str = "export_setting.remove";
    const LABEL: &'static str = "Remove export setting";
    const DESCRIPTION: &'static str =
        "Removes one export preset (by default the last) from layers. Returns nothing.";
    const CATEGORY: Category = Category::Export;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| {
            let settings = &mut node.export_settings;
            let index = self.index.or_else(|| settings.len().checked_sub(1));
            if let Some(index) = index.filter(|index| *index < settings.len()) {
                settings.remove(index);
            }
        })?;
        Ok(())
    }
}

/// Exports layers to files.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ExportRun {
    /// Layers to export. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Folder to write to. Defaults to the project's `exports/` folder.
    pub path: Option<PathBuf>,
    /// Export every layer with this preset instead of its saved ones, such
    /// as `{"format": "svg"}` or `{"format": "png", "constraint": {"type":
    /// "width", "value": 512}, "suffix": "-512"}`. Omit to use the saved
    /// presets.
    pub setting: Option<ExportSetting>,
}

impl Command for ExportRun {
    type Output = Vec<String>;
    const ID: &'static str = "export.run";
    const LABEL: &'static str = "Export";
    const DESCRIPTION: &'static str = "Renders layers with their saved export settings (PNG at 1x when they have none), or with one `setting` given here, and has the application write the files to a folder. Returns the file names.";
    const CATEGORY: Category = Category::Export;
    const KIND: CommandKind = CommandKind::Host;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-e")];

    fn run(self, context: &mut Context) -> Result<Vec<String>, CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let renderer = context.renderer();
        let fallback = [self.setting.clone().unwrap_or_default()];
        let files: Vec<ExportFile> = layers
            .iter()
            .filter_map(|id| Some((*id, document.node(*id)?)))
            .flat_map(|(id, node)| {
                let settings = if self.setting.is_some() || node.export_settings.is_empty() {
                    &fallback[..]
                } else {
                    &node.export_settings[..]
                };
                settings.iter().map(move |setting| ExportFile {
                    name: export_file_name(document, id, setting),
                    bytes: renderer.export(document, id, setting),
                })
            })
            .collect();
        let names = files.iter().map(|file| file.name.clone()).collect();
        context.host(HostAction::WriteFiles {
            folder: self.path,
            files,
        });
        Ok(names)
    }
}
