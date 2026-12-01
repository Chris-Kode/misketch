//! Things only the host application can do. Each command queues a
//! [`HostAction`] for the client to carry out.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, HostAction, Shortcut, Theme};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ProjectNew>();
    registry.add::<ProjectOpen>();
    registry.add::<ImagePlace>();
    registry.add::<PanelsToggle>();
    registry.add::<ThemeSet>();
    registry.add::<CommandBarOpen>();
    registry.add::<AppCheckForUpdates>();
    registry.add::<AppQuit>();
}

/// Creates a project.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ProjectNew {
    /// The folder to create. Omit to ask the person.
    pub path: Option<PathBuf>,
}

impl Command for ProjectNew {
    type Output = ();
    const ID: &'static str = "project.new";
    const LABEL: &'static str = "New project";
    const DESCRIPTION: &'static str =
        "Asks the application to create a project folder and open it. Returns nothing.";
    const CATEGORY: Category = Category::App;
    const KIND: CommandKind = CommandKind::Host;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-n")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.host(HostAction::NewProject { path: self.path });
        Ok(())
    }
}

/// Opens a project.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ProjectOpen {
    /// The project folder. Omit to show a folder picker.
    pub path: Option<PathBuf>,
}

impl Command for ProjectOpen {
    type Output = ();
    const ID: &'static str = "project.open";
    const LABEL: &'static str = "Open project";
    const DESCRIPTION: &'static str =
        "Asks the application to open a project folder. Returns nothing.";
    const CATEGORY: Category = Category::App;
    const KIND: CommandKind = CommandKind::Host;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-o")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.host(HostAction::OpenProject { path: self.path });
        Ok(())
    }
}

/// Places an image chosen by the person.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ImagePlace {}

impl Command for ImagePlace {
    type Output = ();
    const ID: &'static str = "image.place";
    const LABEL: &'static str = "Place image";
    const DESCRIPTION: &'static str = "Asks the person to pick an image file, which the application imports and places. Agents with an asset hash use image.create instead. Returns nothing.";
    const CATEGORY: Category = Category::App;
    const KIND: CommandKind = CommandKind::Host;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-k")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.host(HostAction::PlaceImage);
        Ok(())
    }
}

/// Shows or hides the side panels.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PanelsToggle {}

impl Command for PanelsToggle {
    type Output = ();
    const ID: &'static str = "panels.toggle";
    const LABEL: &'static str = "Show/hide panels";
    const DESCRIPTION: &'static str =
        "Shows or hides both side panels of the window. Returns nothing.";
    const CATEGORY: Category = Category::App;
    const KIND: CommandKind = CommandKind::Host;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-\\")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.host(HostAction::TogglePanels);
        Ok(())
    }
}

/// Switches the interface theme.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ThemeSet {
    /// `system`, `light` or `dark`.
    pub theme: Theme,
}

impl Command for ThemeSet {
    type Output = ();
    const ID: &'static str = "theme.set";
    const LABEL: &'static str = "Set theme";
    const DESCRIPTION: &'static str =
        "Switches the interface between light, dark and the system setting. Returns nothing.";
    const CATEGORY: Category = Category::App;
    const KIND: CommandKind = CommandKind::Host;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.host(HostAction::SetTheme { theme: self.theme });
        Ok(())
    }
}

/// Opens the command bar.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct CommandBarOpen {}

impl Command for CommandBarOpen {
    type Output = ();
    const ID: &'static str = "command_bar.open";
    const LABEL: &'static str = "Open command bar";
    const DESCRIPTION: &'static str = "Opens the command bar, where a person runs commands by name or asks Claude. Returns nothing.";
    const CATEGORY: Category = Category::App;
    const KIND: CommandKind = CommandKind::Host;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-k"), Shortcut::new("cmd-/")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.host(HostAction::OpenCommandBar);
        Ok(())
    }
}

/// Checks for a newer version.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct AppCheckForUpdates {}

impl Command for AppCheckForUpdates {
    type Output = ();
    const ID: &'static str = "app.check_for_updates";
    const LABEL: &'static str = "Check for updates";
    const DESCRIPTION: &'static str = "Asks the application to look for a newer version and offer to install it. Returns nothing.";
    const CATEGORY: Category = Category::App;
    const KIND: CommandKind = CommandKind::Host;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.host(HostAction::CheckForUpdates);
        Ok(())
    }
}

/// Quits the application.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct AppQuit {}

impl Command for AppQuit {
    type Output = ();
    const ID: &'static str = "app.quit";
    const LABEL: &'static str = "Quit";
    const DESCRIPTION: &'static str = "Quits the application after saving. Returns nothing.";
    const CATEGORY: Category = Category::App;
    const KIND: CommandKind = CommandKind::Host;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-q")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.host(HostAction::Quit);
        Ok(())
    }
}
