//! Prototyping, as in Figma: interactions on layers (a trigger and an
//! action with a transition), scroll behavior of frames and layers, and the
//! flows, device and background of a page's presentation.
//!
//! The pure functions a player needs live here too: [`Easing::apply`],
//! [`transition_frame`] for how two screens are drawn mid-transition
//! (including smart animate), and [`stage`], which assembles what a player
//! shows into one document a renderer can draw.

mod animate;
mod stage;
mod transition;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Color, NodeId, VariableId, VariableValue, is_default};

pub use stage::{Stage, StageItem, Staged, stage};
pub use transition::{FramePlacement, ScreenRef, Side, TransitionFrame, transition_frame};

/// What a layer does when the person using the prototype acts on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Interaction {
    /// What sets it off.
    pub trigger: Trigger,
    /// What happens.
    pub action: Action,
}

/// What sets off an interaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    /// A click or tap.
    Click,
    /// While the pointer is over the layer; leaving undoes the action.
    Hover,
    /// While the pointer is pressed on the layer; releasing undoes it.
    Press,
    /// Dragging on the layer (a swipe).
    Drag,
    /// The pointer moves onto the layer.
    MouseEnter,
    /// The pointer moves off the layer.
    MouseLeave,
    /// Time passes after the screen with the layer appears.
    AfterDelay {
        /// How long, in milliseconds.
        delay_ms: u32,
    },
    /// A key is pressed while the screen with the layer is shown.
    KeyPress {
        /// The key, such as `a`, `enter`, `escape`, `left` or `space`.
        key: String,
    },
}

/// What an interaction does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Shows another top-level frame in place of the current one.
    Navigate {
        /// The frame to show.
        destination: NodeId,
        /// How the change looks.
        #[serde(default, skip_serializing_if = "is_default")]
        transition: Transition,
    },
    /// Shows a frame on top of the current screen.
    OpenOverlay {
        /// The frame to show.
        overlay: NodeId,
        /// Where it appears.
        #[serde(default, skip_serializing_if = "is_default")]
        position: OverlayPosition,
        /// Clicking outside the overlay closes it.
        #[serde(
            default = "crate::default_true",
            skip_serializing_if = "crate::is_true"
        )]
        close_on_click_outside: bool,
        /// A color drawn over the screen behind the overlay, such as
        /// `#00000066`. `None` leaves it as is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        background: Option<Color>,
        /// How the overlay appears.
        #[serde(default, skip_serializing_if = "is_default")]
        transition: Transition,
    },
    /// Replaces the topmost overlay with another frame.
    SwapOverlay {
        /// The frame to show instead.
        overlay: NodeId,
        /// How the change looks.
        #[serde(default, skip_serializing_if = "is_default")]
        transition: Transition,
    },
    /// Closes the topmost overlay.
    CloseOverlay,
    /// Goes back to the previous screen.
    Back,
    /// Scrolls the screen so a layer comes into view.
    ScrollTo {
        /// The layer to bring into view.
        layer: NodeId,
        /// How the scroll looks; instant or with an easing and duration.
        #[serde(default, skip_serializing_if = "is_default")]
        transition: Transition,
    },
    /// Opens a web address.
    OpenLink {
        /// The address.
        url: String,
    },
    /// Changes a variable's value for the rest of the presentation.
    SetVariable {
        /// The variable.
        variable: VariableId,
        /// Its new value.
        value: VariableValue,
    },
    /// Switches the instance the layer belongs to to another variant of its
    /// component set.
    ChangeTo {
        /// The variant (a component in the same set).
        variant: NodeId,
        /// How the change looks; smart animate morphs between the two.
        #[serde(default, skip_serializing_if = "is_default")]
        transition: Transition,
    },
}

impl Action {
    /// The frame or layer the action leads to, for drawing connections:
    /// the destination, overlay, scroll target or variant.
    pub fn target(&self) -> Option<NodeId> {
        match self {
            Action::Navigate { destination, .. } => Some(*destination),
            Action::OpenOverlay { overlay, .. } | Action::SwapOverlay { overlay, .. } => {
                Some(*overlay)
            }
            Action::ScrollTo { layer, .. } => Some(*layer),
            Action::ChangeTo { variant, .. } => Some(*variant),
            Action::CloseOverlay
            | Action::Back
            | Action::OpenLink { .. }
            | Action::SetVariable { .. } => None,
        }
    }

    /// The action's transition, if it has one.
    pub fn transition(&self) -> Option<&Transition> {
        match self {
            Action::Navigate { transition, .. }
            | Action::OpenOverlay { transition, .. }
            | Action::SwapOverlay { transition, .. }
            | Action::ScrollTo { transition, .. }
            | Action::ChangeTo { transition, .. } => Some(transition),
            Action::CloseOverlay
            | Action::Back
            | Action::OpenLink { .. }
            | Action::SetVariable { .. } => None,
        }
    }
}

/// Where an overlay appears on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OverlayPosition {
    /// In the middle of the screen.
    #[default]
    Center,
    /// Along the top edge, centered.
    TopCenter,
    /// In the top-left corner.
    TopLeft,
    /// In the top-right corner.
    TopRight,
    /// Along the bottom edge, centered.
    BottomCenter,
    /// In the bottom-left corner.
    BottomLeft,
    /// In the bottom-right corner.
    BottomRight,
    /// At a point of the screen.
    Manual {
        /// Left edge, in pixels from the screen's left.
        x: f64,
        /// Top edge, in pixels from the screen's top.
        y: f64,
    },
}

/// How a change of screen looks. The default is instant; an animated kind
/// without a duration takes Figma's 300 ms.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transition {
    /// The kind of animation.
    #[serde(default, skip_serializing_if = "is_default")]
    pub kind: TransitionKind,
    /// How progress speeds up and slows down.
    #[serde(default, skip_serializing_if = "is_default")]
    pub easing: Easing,
    /// How long it takes, in milliseconds; 0 for an instant transition.
    #[serde(
        default = "default_duration",
        skip_serializing_if = "is_default_duration"
    )]
    pub duration_ms: u32,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Instant,
            easing: Easing::EaseOut,
            duration_ms: DEFAULT_DURATION_MS,
        }
    }
}

/// Figma's duration for a new animated transition, in milliseconds.
const DEFAULT_DURATION_MS: u32 = 300;

fn default_duration() -> u32 {
    DEFAULT_DURATION_MS
}

fn is_default_duration(duration: &u32) -> bool {
    *duration == DEFAULT_DURATION_MS
}

impl Transition {
    /// Figma's default for a new animated transition: the given kind, ease
    /// out, 300 ms.
    pub fn animated(kind: TransitionKind) -> Self {
        Self {
            kind,
            easing: Easing::EaseOut,
            duration_ms: 300,
        }
    }

    /// Whether the change happens at once.
    pub fn is_instant(&self) -> bool {
        self.kind == TransitionKind::Instant || self.duration_ms == 0
    }
}

/// The kind of animation between two screens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransitionKind {
    /// No animation.
    #[default]
    Instant,
    /// The new screen fades in over the old one.
    Dissolve,
    /// The new screen moves in over the old one.
    MoveIn {
        /// Which way it moves.
        direction: Direction,
    },
    /// The old screen moves out, uncovering the new one.
    MoveOut {
        /// Which way it moves.
        direction: Direction,
    },
    /// The new screen pushes the old one out.
    Push {
        /// Which way both move.
        direction: Direction,
    },
    /// The new screen slides in and fades in while the old one shifts a
    /// little the same way.
    SlideIn {
        /// Which way it moves.
        direction: Direction,
    },
    /// The old screen slides out and fades out while the new one shifts in
    /// a little.
    SlideOut {
        /// Which way it moves.
        direction: Direction,
    },
    /// Layers with the same name and place in both screens morph into each
    /// other; the others fade.
    SmartAnimate,
}

/// The way a screen moves during a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Toward the left: the moving screen enters from the right.
    Left,
    /// Toward the right: it enters from the left.
    Right,
    /// Upward: it enters from the bottom.
    Up,
    /// Downward: it enters from the top.
    Down,
}

/// How a transition's progress follows time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Easing {
    /// Constant speed.
    Linear,
    /// Starts slowly.
    EaseIn,
    /// Ends slowly; the usual choice.
    #[default]
    EaseOut,
    /// Starts and ends slowly.
    EaseInOut,
    /// Pulls back a little before starting.
    EaseInBack,
    /// Overshoots a little before settling.
    EaseOutBack,
    /// Pulls back and overshoots.
    EaseInOutBack,
    /// A CSS-style cubic Bézier curve from (0, 0) to (1, 1).
    CustomBezier {
        /// First control point x, 0 to 1.
        x1: f64,
        /// First control point y.
        y1: f64,
        /// Second control point x, 0 to 1.
        x2: f64,
        /// Second control point y.
        y2: f64,
    },
}

impl Easing {
    /// The eased progress for linear progress `t` (clamped to 0–1). The
    /// result starts at 0 and ends at 1; the `back` curves go slightly
    /// outside that range in between.
    pub fn apply(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let (x1, y1, x2, y2) = match self {
            Easing::Linear => return t,
            Easing::EaseIn => (0.42, 0.0, 1.0, 1.0),
            Easing::EaseOut => (0.0, 0.0, 0.58, 1.0),
            Easing::EaseInOut => (0.42, 0.0, 0.58, 1.0),
            Easing::EaseInBack => (0.36, 0.0, 0.66, -0.56),
            Easing::EaseOutBack => (0.34, 1.56, 0.64, 1.0),
            Easing::EaseInOutBack => (0.68, -0.6, 0.32, 1.6),
            Easing::CustomBezier { x1, y1, x2, y2 } => (x1, y1, x2, y2),
        };
        cubic_bezier(x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2, t)
    }
}

/// The y of a CSS cubic Bézier timing curve at `x`, by bisection on the
/// curve's monotonic x.
fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let coordinate = |a: f64, b: f64, s: f64| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if coordinate(x1, x2, middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    coordinate(y1, y2, (low + high) / 2.0)
}

/// Which way a frame's content scrolls when it is larger than the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Overflow {
    /// It does not scroll.
    #[default]
    None,
    /// Up and down.
    Vertical,
    /// Left and right.
    Horizontal,
    /// Both ways.
    Both,
}

impl Overflow {
    /// Whether content scrolls horizontally.
    pub fn horizontal(self) -> bool {
        matches!(self, Overflow::Horizontal | Overflow::Both)
    }

    /// Whether content scrolls vertically.
    pub fn vertical(self) -> bool {
        matches!(self, Overflow::Vertical | Overflow::Both)
    }
}

/// How a layer behaves when the frame it is in scrolls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScrollPosition {
    /// It moves with the content.
    #[default]
    Scrolls,
    /// It stays where it is, like a navigation bar.
    Fixed,
    /// It scrolls until it reaches the frame's top edge, then stays there.
    Sticky,
}

/// A page's presentation settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PrototypeSettings {
    /// Named starting points of the prototype, in list order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flows: Vec<Flow>,
    /// The device the prototype is shown on; `None` shows each frame at
    /// its own size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<Device>,
    /// The color around the screen while presenting; `None` uses the
    /// page's canvas color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
}

/// A named starting point of a prototype.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Flow {
    /// The flow's name, such as `Onboarding`.
    pub name: String,
    /// The top-level frame it starts on.
    pub start: NodeId,
}

/// A device screen a prototype is shown on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Device {
    /// The device's name, such as `iPhone 15`.
    pub name: String,
    /// Screen width in pixels.
    pub width: f64,
    /// Screen height in pixels.
    pub height: f64,
}

/// The screen `id` is on: the top-level frame (a frame, component or
/// instance placed directly on a page or in a section) that is `id` or
/// contains it. `None` for pages, sections and layers outside any frame.
pub fn screen_of(document: &crate::Document, id: NodeId) -> Option<NodeId> {
    use crate::NodeKind;
    std::iter::once(id)
        .chain(document.ancestors(id))
        .find(|candidate| {
            let is_frame = document.node(*candidate).is_some_and(|node| {
                matches!(
                    node.kind,
                    NodeKind::Frame | NodeKind::Component | NodeKind::Instance
                )
            });
            let on_page = document
                .parent(*candidate)
                .and_then(|parent| document.node(parent))
                .is_some_and(|parent| matches!(parent.kind, NodeKind::Page | NodeKind::Section));
            is_frame && on_page
        })
}

/// A device a prototype can be presented on, from [`device_presets`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DevicePreset {
    /// The id commands take, such as `iphone_16`.
    pub id: &'static str,
    /// The name shown, such as `iPhone 16`.
    pub name: &'static str,
    /// Screen width in pixels.
    pub width: f64,
    /// Screen height in pixels.
    pub height: f64,
}

impl DevicePreset {
    /// The device to store in [`PrototypeSettings::device`].
    pub fn device(&self) -> Device {
        Device {
            name: self.name.to_owned(),
            width: self.width,
            height: self.height,
        }
    }
}

/// The device presets, in the order a picker lists them.
pub fn device_presets() -> &'static [DevicePreset] {
    const fn preset(id: &'static str, name: &'static str, width: f64, height: f64) -> DevicePreset {
        DevicePreset {
            id,
            name,
            width,
            height,
        }
    }
    const PRESETS: &[DevicePreset] = &[
        preset("iphone_16", "iPhone 16", 393.0, 852.0),
        preset("iphone_16_pro_max", "iPhone 16 Pro Max", 440.0, 956.0),
        preset("iphone_se", "iPhone SE", 375.0, 667.0),
        preset("android_compact", "Android Compact", 412.0, 917.0),
        preset("android_medium", "Android Medium", 700.0, 840.0),
        preset("ipad", "iPad", 820.0, 1180.0),
        preset("macbook_air", "MacBook Air", 1280.0, 832.0),
        preset("desktop", "Desktop", 1440.0, 1024.0),
    ];
    PRESETS
}
