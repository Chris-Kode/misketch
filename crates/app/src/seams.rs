//! The data the shell's views show, as plain structs and small traits.
//!
//! These are the seams where the editor, the renderer and the agent plug in.
//! Views only read these types; nothing in a view knows where the data comes
//! from. [`crate::placeholder`] provides fake data until the real crates are
//! wired in.

use gpui::SharedString;

use crate::actor::Actor;

/// One command entry as the command bar, menus and keymap list it: a
/// command id with the arguments to run it with (DESIGN.md §2: every change
/// is a named command).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    /// Stable id, such as `layer.group`.
    pub id: SharedString,
    /// Sentence-case label, such as "Group selection" or "Align left".
    pub label: SharedString,
    /// The JSON arguments this entry runs the command with (`{}` for none).
    pub arguments: SharedString,
    /// The shortcut shown beside it, in neutral notation.
    pub shortcut: Option<SharedString>,
    /// Whether the command can run now (disabled entries still list).
    pub enabled: bool,
}

impl CommandInfo {
    /// The action that runs this entry.
    pub fn action(&self) -> crate::keymap::RunCommand {
        crate::keymap::RunCommand {
            id: self.id.clone(),
            arguments: self.arguments.clone(),
        }
    }
}

/// One message in the file thread (DESIGN.md §7.4): a left-aligned row
/// starting with the avatar and name, never a bubble.
#[derive(Clone, Debug)]
pub struct ThreadMessage {
    /// Who wrote it.
    pub author: Actor,
    /// Time, preformatted (`12:04`).
    pub time: SharedString,
    /// The message text.
    pub text: SharedString,
    /// For messages that changed the file: the number of changes.
    pub changes: Option<usize>,
}

/// A project the start screen lists.
#[derive(Clone, Debug)]
pub struct RecentProject {
    /// Project name.
    pub name: SharedString,
    /// The project folder.
    pub folder: std::path::PathBuf,
}

impl RecentProject {
    /// The folder for display, with the home folder shortened to `~`.
    pub fn display_path(&self) -> SharedString {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        match home.and_then(|home| self.folder.strip_prefix(home).ok().map(ToOwned::to_owned)) {
            Some(relative) => format!("~/{}", relative.display()).into(),
            None => self.folder.display().to_string().into(),
        }
    }
}
