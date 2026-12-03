//! The participants in a file: the person and each agent, with the same shape.

use std::fmt;

use kurbo::{Point, Rect, Size};
use misketch_core::NodeId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The name every agent actor joins the file with, and the name `@Name`
/// mentions of the agent use (DESIGN.md §10). Several agent actors may be in
/// the file at once, all under this name.
pub const AGENT_NAME: &str = "Claude";

/// Identifies an actor within one [`crate::Editor`]. Ids are never reused.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct ActorId(pub u32);

impl fmt::Display for ActorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Whether an actor is a person or an agent. Parity is about ability, not
/// identity: the kind only decides how the actor is marked (DESIGN.md §7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    /// A person.
    Human,
    /// An agent such as Claude.
    Agent,
}

/// What an actor may do in the file, as in the share dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Can look, select and navigate, but not change the file.
    Viewer,
    /// Can comment, but not change the file.
    Commenter,
    /// Can change the file.
    Editor,
}

impl Role {
    /// Whether this role may run commands that change the file.
    pub fn can_edit(self) -> bool {
        self == Role::Editor
    }

    /// Whether this role may add and change comments.
    pub fn can_comment(self) -> bool {
        self != Role::Viewer
    }
}

/// The presence color an actor is drawn with (DESIGN.md §3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "slot", rename_all = "snake_case")]
pub enum PresenceColor {
    /// `--presence-agent`, shared by every agent.
    Agent,
    /// `--presence-N` for N from 1 to 6, given to humans in join order.
    Human(u8),
}

/// The visible part of a page for one actor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    /// The page point at the center of the view.
    pub center: Point,
    /// Screen pixels per page pixel; 1.0 is 100%.
    pub zoom: f64,
    /// The view's size in screen pixels.
    pub size: Size,
}

impl Viewport {
    /// The smallest zoom level, 2%.
    pub const MIN_ZOOM: f64 = 0.02;
    /// The largest zoom level, 25600%.
    pub const MAX_ZOOM: f64 = 256.0;

    /// The part of the page that is visible, in page coordinates.
    pub fn visible_rect(&self) -> Rect {
        let half = Size::new(
            self.size.width / (2.0 * self.zoom),
            self.size.height / (2.0 * self.zoom),
        );
        Rect::from_center_size(self.center, half * 2.0)
    }

    /// Converts a page point to screen pixels relative to the view's top-left.
    pub fn to_screen(&self, point: Point) -> Point {
        let visible = self.visible_rect();
        Point::new(
            (point.x - visible.x0) * self.zoom,
            (point.y - visible.y0) * self.zoom,
        )
    }

    /// Converts screen pixels relative to the view's top-left to a page point.
    pub fn to_page(&self, point: Point) -> Point {
        let visible = self.visible_rect();
        Point::new(
            visible.x0 + point.x / self.zoom,
            visible.y0 + point.y / self.zoom,
        )
    }

    /// The same view showing `bounds` as large as fits, with a margin of
    /// 48 screen pixels, never zooming in past `max_zoom`.
    pub(crate) fn framing(self, bounds: Rect, max_zoom: f64) -> Self {
        const MARGIN: f64 = 48.0;
        let available = Size::new(
            (self.size.width - 2.0 * MARGIN).max(1.0),
            (self.size.height - 2.0 * MARGIN).max(1.0),
        );
        let zoom = (available.width / bounds.width().max(1.0))
            .min(available.height / bounds.height().max(1.0))
            .min(max_zoom);
        Self {
            center: bounds.center(),
            zoom: zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM),
            size: self.size,
        }
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            center: Point::ZERO,
            zoom: 1.0,
            size: Size::new(1280.0, 800.0),
        }
    }
}

/// The short status shown after an actor's name (DESIGN.md §7.3).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// Nothing in progress: the tag shows the name only.
    #[default]
    Idle,
    /// Inspecting layers, drawn with a dashed outline: `reading N layers`.
    Reading {
        /// The layers being read.
        layers: Vec<NodeId>,
    },
    /// Changing the file: `editing`.
    Editing,
    /// Typing text: `typing`.
    Typing,
    /// Waiting on a person: `needs an answer`.
    NeedsAnswer,
    /// A run finished: `done · N changes`.
    Done {
        /// The number of history entries the run made.
        changes: usize,
    },
    /// A run was stopped or failed: `stopped`.
    Stopped,
}

/// A participant in the file: the person or an agent. Every actor has the
/// same parts, whatever its kind.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Actor {
    /// The actor's id.
    pub id: ActorId,
    /// Person or agent.
    pub kind: ActorKind,
    /// The name on the actor's tag, such as `You` or `Claude`.
    pub name: String,
    /// The color of the actor's cursor, tag and selection.
    pub color: PresenceColor,
    /// What the actor may do.
    pub role: Role,
    /// The page the actor is looking at.
    pub page: NodeId,
    /// The selected layers, all on `page`, in the order they were selected.
    pub selection: Vec<NodeId>,
    /// The cursor position in page coordinates, if the cursor is on the canvas.
    pub cursor: Option<Point>,
    /// What part of the page the actor sees.
    pub viewport: Viewport,
    /// The status after the actor's name.
    pub status: Status,
    /// The actor whose page and viewport this actor follows, if any.
    pub following: Option<ActorId>,
    /// What the actor's canvas shows besides the content.
    pub view: ViewOptions,
    /// What the actor is changing right now (during a drag or scrub, or the
    /// latest edit of an agent's run), so the inspector can outline those
    /// fields in the actor's color and keep them read-only for others.
    pub editing: Option<Editing>,
}

/// Layers and properties an actor is in the middle of changing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Editing {
    /// The layers being changed.
    pub layers: Vec<NodeId>,
    /// The properties being changed, by name (`transform`, `size`, `fills`,
    /// `text`, …), as in layer.get.
    pub properties: Vec<String>,
}

impl Editing {
    /// What `change` patched or created.
    pub(crate) fn of(change: &misketch_core::Change) -> Self {
        let mut editing = Self::default();
        editing.add(change);
        editing
    }

    /// Adds what `change` patched or created.
    pub(crate) fn add(&mut self, change: &misketch_core::Change) {
        for op in change.ops() {
            let (layer, fields) = match op {
                misketch_core::Op::Patch { id, patch } => (*id, patch.fields()),
                misketch_core::Op::Insert { node, .. } => (node.id(), Vec::new()),
                _ => continue,
            };
            if !self.layers.contains(&layer) {
                self.layers.push(layer);
            }
            for field in fields {
                if !self.properties.iter().any(|known| known == field) {
                    self.properties.push(field.to_owned());
                }
            }
        }
    }
}

/// Canvas aids each actor turns on or off for their own view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewOptions {
    /// Rulers along the canvas edges.
    pub rulers: bool,
    /// Frames' layout grids.
    pub layout_grids: bool,
    /// The pixel grid at high zoom.
    pub pixel_grid: bool,
    /// Outlines instead of rendered content (wireframe view).
    pub outlines: bool,
    /// Resolved comments' pins.
    pub resolved_comments: bool,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            rulers: false,
            layout_grids: true,
            pixel_grid: true,
            outlines: false,
            resolved_comments: false,
        }
    }
}
