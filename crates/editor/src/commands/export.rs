//! Export presets saved on layers, and exporting.

use std::path::PathBuf;

use misketch_core::ExportSetting;
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::update_targets;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, HostAction, Shortcut, Targets};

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
}

impl Command for ExportRun {
    type Output = ();
    const ID: &'static str = "export.run";
    const LABEL: &'static str = "Export";
    const DESCRIPTION: &'static str = "Asks the application to export layers with their export settings (PNG at 1x when they have none) to a folder. Returns nothing; files are written after the call.";
    const CATEGORY: Category = Category::Export;
    const KIND: CommandKind = CommandKind::Host;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-e")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        context.host(HostAction::Export {
            layers,
            path: self.path,
        });
        Ok(())
    }
}
