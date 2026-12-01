//! The data the shell's views show, as plain structs and small traits.
//!
//! These are the seams where the editor, the renderer and the agent plug in.
//! Views only read these types; nothing in a view knows where the data comes
//! from. [`crate::placeholder`] provides fake data until the real crates are
//! wired in.

use gpui::{Hsla, SharedString};

use crate::{actor::Actor, components::field::FieldLabel, icons::Icon};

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

/// Identifies a layer across updates.
pub type LayerId = u64;

/// One layer in the layer tree, with its children.
#[derive(Clone, Debug)]
pub struct Layer {
    /// Stable id.
    pub id: LayerId,
    /// Display name.
    pub name: SharedString,
    /// Kind, as its icon.
    pub icon: Icon,
    /// Child layers, top of the stack first.
    pub children: Vec<Layer>,
    /// Whether the layer is shown.
    pub visible: bool,
    /// Whether the layer is locked.
    pub locked: bool,
    /// Whether it is in your selection.
    pub selected: bool,
    /// Another actor selecting it, if any (their presence bar).
    pub selected_by: Option<Actor>,
}

impl crate::components::TreeNode for Layer {
    type Key = LayerId;

    fn key(&self) -> LayerId {
        self.id
    }

    fn children(&self) -> &[Layer] {
        &self.children
    }
}

/// Things a person does to layers in the layer list. The owner turns each
/// into a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerAction {
    /// Select this layer; `extend` adds to the selection (shift or cmd).
    Select {
        /// The layer.
        id: LayerId,
        /// Whether to add to the current selection.
        extend: bool,
    },
    /// Rename a layer.
    Rename {
        /// The layer.
        id: LayerId,
        /// The new name.
        name: SharedString,
    },
    /// Show or hide a layer.
    ToggleVisible(LayerId),
    /// Lock or unlock a layer.
    ToggleLocked(LayerId),
}

/// One history entry (DESIGN.md §7.4): `actor marker · command label · time`.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    /// Who did it.
    pub actor: Actor,
    /// The command's label ("Rename layer").
    pub label: SharedString,
    /// Time of day, preformatted in mono (`12:04`).
    pub time: SharedString,
}

/// A run of history: a single entry, or an agent run grouped under the
/// request that started it.
#[derive(Clone, Debug)]
pub enum HistoryItem {
    /// One entry.
    Entry(HistoryEntry),
    /// An agent run, collapsible, revertible as one step.
    Run {
        /// Stable id of the run.
        id: u64,
        /// The agent.
        actor: Actor,
        /// The request that started it.
        request: SharedString,
        /// Time the run started.
        time: SharedString,
        /// Its entries, oldest first.
        entries: Vec<HistoryEntry>,
    },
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

/// A value shown in an inspector field.
#[derive(Clone, Debug, PartialEq)]
pub enum InspectorValue {
    /// A number (with an optional unit).
    Number(f64),
    /// Text.
    Text(SharedString),
    /// The selection disagrees.
    Mixed,
}

/// One field of an inspector section.
#[derive(Clone, Debug)]
pub struct InspectorField {
    /// The property this edits, as a command argument (`x`, `width`).
    pub property: SharedString,
    /// The field's label.
    pub label: FieldLabel,
    /// The current value.
    pub value: InspectorValue,
    /// Unit shown after numbers.
    pub unit: Option<SharedString>,
    /// Another actor changing this property right now.
    pub held_by: Option<Actor>,
}

/// One paint row (fills and strokes): a swatch, a hex value and opacity.
#[derive(Clone, Debug)]
pub struct InspectorPaint {
    /// The document color, shown unaltered.
    pub color: Hsla,
    /// Hex, without `#`.
    pub hex: SharedString,
    /// Opacity in percent.
    pub opacity: f64,
}

/// A quiet button in an inspector section's title row ("Add fill").
#[derive(Clone, Debug)]
pub struct SectionAction {
    /// The icon.
    pub icon: Icon,
    /// The command it runs (its label shows in the tooltip).
    pub command: CommandInfo,
}

/// One inspector section: a title and rows of fields or paints.
#[derive(Clone, Debug)]
pub struct InspectorSection {
    /// Title ("Layout", "Fill").
    pub title: SharedString,
    /// Buttons in the title row.
    pub actions: Vec<SectionAction>,
    /// Field rows, two fields per row at most.
    pub rows: Vec<Vec<InspectorField>>,
    /// Paint rows.
    pub paints: Vec<InspectorPaint>,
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
