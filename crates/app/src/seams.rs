//! The data the shell's views show, as plain structs and small traits.
//!
//! These are the seams where the editor, the renderer and the agent plug in.
//! Views only read these types; nothing in a view knows where the data comes
//! from. [`crate::placeholder`] provides fake data until the real crates are
//! wired in.

use gpui::SharedString;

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

/// The most characters of [`RecentProject::location`]: what fits under a
/// project's picture.
const LOCATION_CHARS: usize = 34;

/// A project the welcome page lists.
#[derive(Clone, Debug)]
pub struct RecentProject {
    /// Project name.
    pub name: SharedString,
    /// The project folder.
    pub folder: std::path::PathBuf,
    /// When it was last opened, in milliseconds since the Unix epoch, where
    /// that is known.
    pub opened: Option<u64>,
}

impl RecentProject {
    /// The folder the project is in, with the home folder shortened to `~`
    /// and, where it is long, cut at its start (`…/Work/Designs`), since
    /// the nearest folders tell projects apart.
    pub fn location(&self) -> SharedString {
        let parent = self.folder.parent().unwrap_or(&self.folder);
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let whole = match home.and_then(|home| parent.strip_prefix(home).ok()) {
            Some(relative) if relative.as_os_str().is_empty() => "~".to_owned(),
            Some(relative) => format!("~/{}", relative.display()),
            None => parent.display().to_string(),
        };
        cut_at_start(&whole).into()
    }
}

/// `path` within [`LOCATION_CHARS`]: its last folders after `…/`, or the end
/// of the last one when even that is too long.
fn cut_at_start(path: &str) -> String {
    let length = |text: &str| text.chars().count();
    if length(path) <= LOCATION_CHARS {
        return path.to_owned();
    }
    let room = LOCATION_CHARS - length("…/");
    let kept = path
        .match_indices('/')
        .map(|(at, _)| &path[at + 1..])
        .find(|tail| length(tail) <= room);
    match kept {
        Some(tail) => format!("…/{tail}"),
        None => {
            let skipped = length(path) - room;
            format!("…{}", path.chars().skip(skipped).collect::<String>())
        }
    }
}
