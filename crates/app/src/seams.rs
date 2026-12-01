//! The data the shell's views show, as plain structs and small traits.
//!
//! These are the seams where the editor, the renderer and the agent plug in.
//! Views only read these types; nothing in a view knows where the data comes
//! from. [`crate::placeholder`] provides fake data until the real crates are
//! wired in.

use gpui::{AnyElement, App, Bounds, Hsla, Pixels, Point, SharedString, Window};

use crate::{actor::Actor, components::field::FieldLabel, icons::Icon};

/// One command as the command bar and keymap see it (DESIGN.md §2: every
/// change is a named command).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    /// Stable id, such as `frame.create`.
    pub id: SharedString,
    /// Sentence-case label, such as "Create frame".
    pub label: SharedString,
    /// Default shortcut in neutral notation ([`crate::keymap`]).
    pub shortcut: Option<SharedString>,
    /// Whether the command can run now (disabled commands still list).
    pub enabled: bool,
}

/// Where commands come from and where they go: the editor's command registry
/// and the agent.
pub trait CommandSource {
    /// Every command, in a stable order.
    fn commands(&self, cx: &App) -> Vec<CommandInfo>;

    /// Runs the command `id` as the person.
    fn run(&self, id: &str, window: &mut Window, cx: &mut App);

    /// Sends a plain-language request to the agent ("Ask Claude").
    fn ask_agent(&self, request: &str, window: &mut Window, cx: &mut App);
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

/// What another actor is doing on the canvas right now.
#[derive(Clone, Debug)]
pub struct Presence {
    /// The actor.
    pub actor: Actor,
    /// Where their cursor points, in document coordinates.
    pub cursor: Point<Pixels>,
    /// Their selection or the layers they are reading, in document
    /// coordinates.
    pub selection: Option<(Bounds<Pixels>, crate::actor::SelectionMode)>,
    /// Status line (`reading 12 layers`).
    pub status: Option<SharedString>,
    /// Whether they are idle (cursor parked at 60%).
    pub idle: bool,
}

/// What part of the document the canvas region shows: a zoom (1.0 = 100%)
/// and where the document origin sits in the region, in region pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Screen pixels per document pixel.
    pub zoom: f32,
    /// The document origin's position in the canvas region.
    pub offset: Point<Pixels>,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            zoom: 1.,
            offset: Point::default(),
        }
    }
}

impl Viewport {
    /// The smallest zoom (1%).
    pub const MIN_ZOOM: f32 = 0.01;
    /// The largest zoom (25600%).
    pub const MAX_ZOOM: f32 = 256.;

    /// Where a document point appears in the canvas region.
    pub fn to_region(self, point: Point<Pixels>) -> Point<Pixels> {
        self.offset + point * self.zoom
    }

    /// Where document bounds appear in the canvas region.
    pub fn bounds_to_region(self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let size = gpui::size(
            bounds.size.width * self.zoom,
            bounds.size.height * self.zoom,
        );
        Bounds::new(self.to_region(bounds.origin), size)
    }

    /// This viewport zoomed to `zoom` (clamped), keeping the document point
    /// under `anchor` (region pixels) where it is, as pinching does.
    pub fn zoomed_at(&self, zoom: f32, anchor: Point<Pixels>) -> Self {
        let zoom = zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        Self {
            zoom,
            offset: anchor - (anchor - self.offset) * (zoom / self.zoom),
        }
    }

    /// This viewport moved by `delta` region pixels (two-finger pan).
    pub fn panned(&self, delta: Point<Pixels>) -> Self {
        Self {
            zoom: self.zoom,
            offset: self.offset + delta,
        }
    }
}

/// The canvas region's content: the renderer's tiles and the editor's
/// overlays (your selection, handles, guides) go here. The canvas region
/// owns the viewport and turns trackpad gestures into it (two-finger pan,
/// pinch and ⌘-scroll zoom around the pointer).
pub trait CanvasContent {
    /// Builds the canvas pixels for `viewport`. Called every frame the region
    /// is drawn; draw overlays at a constant screen size.
    fn render(&self, viewport: &Viewport, window: &mut Window, cx: &mut App) -> AnyElement;
}
