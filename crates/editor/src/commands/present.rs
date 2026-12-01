//! Playing prototypes: start a flow, click, hover, press keys, scroll, wait
//! and look, through the same player a presentation window draws.
//!
//! Each actor has their own player. Every command takes an optional `at_ms`
//! for a window that runs on a real clock; without it the player's own
//! clock is used and then moved on until transitions have finished, so the
//! agent always sees the settled result.

use base64::Engine;
use kurbo::{Point, Vec2};
use misketch_core::NodeId;
use misketch_core::prototype::screen_of;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Screenshot;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Player};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<PrototypePlay>();
    registry.add::<PrototypeClick>();
    registry.add::<PrototypePointer>();
    registry.add::<PrototypeKey>();
    registry.add::<PrototypeBack>();
    registry.add::<PrototypeRestart>();
    registry.add::<PrototypeScroll>();
    registry.add::<PrototypeWait>();
    registry.add::<PrototypeScreenshot>();
    registry.add::<PrototypeStop>();
}

/// Where a played prototype stands, returned by every play command.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlayerStatus {
    /// The top-level frame shown.
    pub screen: NodeId,
    /// Its name.
    pub screen_name: String,
    /// Frames open as overlays, bottom first.
    pub overlays: Vec<NodeId>,
    /// Whether prototype.back has an overlay to close or a screen to return
    /// to.
    pub can_go_back: bool,
    /// The presentation screen's `[width, height]` in pixels.
    pub size: [f64; 2],
    /// The player's clock in milliseconds.
    pub time_ms: f64,
    /// Whether a transition or scroll is still running at that time.
    pub animating: bool,
    /// When the next after-delay interaction fires, if one is waiting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_timer_ms: Option<f64>,
    /// Web addresses opened by interactions since the last command.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opened_links: Vec<String>,
}

const NOT_PLAYING: &str = "No prototype is playing. Start one with prototype.play.";

/// Runs `event` on the acting actor's player at `at_ms` (or its clock),
/// settles it, and reports where it stands.
fn drive(
    context: &mut Context,
    at_ms: Option<f64>,
    event: impl FnOnce(&mut Player, f64),
) -> Result<PlayerStatus, CommandError> {
    let (player, clock) = context
        .player_mut()
        .ok_or_else(|| CommandError::failed(NOT_PLAYING))?;
    let now = at_ms.map_or(*clock, |at| clock.max(at));
    event(player, now);
    player.advance(now);
    *clock = match at_ms {
        Some(_) => now,
        None => {
            let settled = player.idle_at(now);
            player.advance(settled);
            settled
        }
    };
    let status = status(player, *clock);
    context.announce_player();
    Ok(status)
}

fn status(player: &mut Player, now: f64) -> PlayerStatus {
    let size = player.size();
    PlayerStatus {
        screen: player.screen(),
        screen_name: player
            .document()
            .node(player.screen())
            .map(|node| node.name.clone())
            .unwrap_or_default(),
        overlays: player
            .overlays()
            .iter()
            .map(|overlay| overlay.frame)
            .collect(),
        can_go_back: player.can_go_back(),
        size: [size.width, size.height],
        time_ms: now,
        animating: player.is_animating(now),
        next_timer_ms: player.next_timer(),
        opened_links: player.take_opened_links(),
    }
}

/// Starts playing a prototype.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypePlay {
    /// The top-level frame to start on.
    pub start: Option<NodeId>,
    /// Or the name of a flow on the current page.
    pub flow: Option<String>,
    /// The time on a real clock, in milliseconds, for a window. Omit to
    /// start the player's own clock at 0.
    pub at_ms: Option<f64>,
}

impl Command for PrototypePlay {
    type Output = PlayerStatus;
    const ID: &'static str = "prototype.play";
    const LABEL: &'static str = "Present";
    const DESCRIPTION: &'static str = "Starts playing the prototype in your own player: on `start`, or the named `flow`, or else the current page's first flow, the selected layer's frame, or the page's first frame. Changes made while playing (variables, variants) stay in the player. Returns the player's status: screen, overlays, size and clock.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<PlayerStatus, CommandError> {
        let document = context.document();
        let page = context.actor().page;
        let flows = &document
            .node(page)
            .expect("actors are on pages")
            .prototype
            .flows;
        let start = match (self.start, &self.flow) {
            (Some(start), _) => start,
            (None, Some(name)) => flows
                .iter()
                .find(|flow| flow.name.eq_ignore_ascii_case(name))
                .map(|flow| flow.start)
                .ok_or_else(|| {
                    CommandError::failed(format!(
                        "There is no flow named `{name}` on this page. Read prototype.get for its flows."
                    ))
                })?,
            (None, None) => flows
                .first()
                .map(|flow| flow.start)
                .or_else(|| {
                    let selected = context.actor().selection.first()?;
                    screen_of(document, *selected)
                })
                .or_else(|| {
                    document
                        .children(page)
                        .iter()
                        .copied()
                        .find(|id| screen_of(document, *id) == Some(*id))
                })
                .ok_or_else(|| {
                    CommandError::failed(
                        "This page has no frame to present. Add a frame, or give `start`.",
                    )
                })?,
        };
        let now = self.at_ms.unwrap_or(0.0);
        let mut player = Player::new(document, start, now)
            .map_err(|error| CommandError::failed(error.to_string()))?;
        player.advance(now);
        let status = status(&mut player, now);
        context.start_player(player, now);
        Ok(status)
    }
}

/// Clicks in the prototype.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct PrototypeClick {
    /// X on the presentation screen, in pixels from its left edge.
    pub x: f64,
    /// Y on the presentation screen, in pixels from its top edge.
    pub y: f64,
    /// The time on a real clock, for a window. Omit to use the player's.
    pub at_ms: Option<f64>,
}

impl Command for PrototypeClick {
    type Output = PlayerStatus;
    const ID: &'static str = "prototype.click";
    const LABEL: &'static str = "Click in prototype";
    const DESCRIPTION: &'static str = "Clicks a point of the playing prototype's screen, running the click interactions of the layer there (or of its nearest ancestor with one); outside an overlay it may close it. Returns the player's status after the transition.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<PlayerStatus, CommandError> {
        let point = Point::new(self.x, self.y);
        drive(context, self.at_ms, |player, now| player.click(point, now))
    }
}

/// What the pointer did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PointerEvent {
    /// It moved (hover, mouse enter and leave, dragging).
    Move,
    /// It was pressed.
    Down,
    /// It was released (a click unless it was dragged).
    Up,
}

/// Sends a pointer event to the prototype.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct PrototypePointer {
    /// What the pointer did.
    pub event: PointerEvent,
    /// X on the presentation screen, in pixels.
    pub x: f64,
    /// Y on the presentation screen, in pixels.
    pub y: f64,
    /// The time on a real clock, for a window. Omit to use the player's.
    pub at_ms: Option<f64>,
}

impl Command for PrototypePointer {
    type Output = PlayerStatus;
    const ID: &'static str = "prototype.pointer";
    const LABEL: &'static str = "Move pointer in prototype";
    const DESCRIPTION: &'static str = "Moves, presses or releases the pointer on the playing prototype's screen, for hover, press, mouse enter and leave, and drag interactions (prototype.click is a press and release). Returns the player's status.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<PlayerStatus, CommandError> {
        let point = Point::new(self.x, self.y);
        drive(context, self.at_ms, |player, now| match self.event {
            PointerEvent::Move => player.pointer_move(point, now),
            PointerEvent::Down => player.pointer_down(point, now),
            PointerEvent::Up => player.pointer_up(point, now),
        })
    }
}

/// Presses a key in the prototype.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct PrototypeKey {
    /// The key, such as `a`, `enter`, `escape`, `space` or `left`.
    pub key: String,
    /// The time on a real clock, for a window. Omit to use the player's.
    pub at_ms: Option<f64>,
}

impl Command for PrototypeKey {
    type Output = PlayerStatus;
    const ID: &'static str = "prototype.key";
    const LABEL: &'static str = "Press key in prototype";
    const DESCRIPTION: &'static str = "Presses a key in the playing prototype, running the key press interactions of the topmost overlay or the screen. Returns the player's status.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<PlayerStatus, CommandError> {
        drive(context, self.at_ms, |player, now| {
            player.key(&self.key, now)
        })
    }
}

/// Goes back in the prototype.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypeBack {
    /// The time on a real clock, for a window. Omit to use the player's.
    pub at_ms: Option<f64>,
}

impl Command for PrototypeBack {
    type Output = PlayerStatus;
    const ID: &'static str = "prototype.back";
    const LABEL: &'static str = "Back";
    const DESCRIPTION: &'static str = "Goes back in the playing prototype, as the presentation's Back button: closes the topmost overlay, or returns to the previous screen with the reverse of the transition that led there (nothing happens when `can_go_back` is false). Returns the player's status.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<PlayerStatus, CommandError> {
        drive(context, self.at_ms, |player, now| player.back(now))
    }
}

/// Starts the prototype over.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypeRestart {
    /// The time on a real clock, for a window. Omit to use the player's.
    pub at_ms: Option<f64>,
}

impl Command for PrototypeRestart {
    type Output = PlayerStatus;
    const ID: &'static str = "prototype.restart";
    const LABEL: &'static str = "Restart";
    const DESCRIPTION: &'static str = "Starts the playing prototype over on the frame it started on, from the file as it is now: closes overlays, forgets the way back, resets scrolling and undoes variable and variant changes made while playing. Returns the player's status.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<PlayerStatus, CommandError> {
        let (player, clock) = context
            .player_mut()
            .ok_or_else(|| CommandError::failed(NOT_PLAYING))?;
        let (start, now) = (
            player.start(),
            self.at_ms.map_or(*clock, |at| clock.max(at)),
        );
        let mut player = Player::new(context.document(), start, now).map_err(|_| {
            CommandError::failed(format!(
                "Frame {start}, where the prototype started, is no longer a top-level frame. Start again with prototype.play."
            ))
        })?;
        player.advance(now);
        let status = status(&mut player, now);
        context.start_player(player, now);
        Ok(status)
    }
}

/// Scrolls in the prototype.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct PrototypeScroll {
    /// X of the point to scroll at, on the presentation screen.
    pub x: f64,
    /// Y of the point to scroll at.
    pub y: f64,
    /// Pixels to scroll right; negative scrolls left.
    #[serde(default)]
    pub dx: f64,
    /// Pixels to scroll down; negative scrolls up.
    #[serde(default)]
    pub dy: f64,
    /// The time on a real clock, for a window. Omit to use the player's.
    pub at_ms: Option<f64>,
}

impl Command for PrototypeScroll {
    type Output = PlayerStatus;
    const ID: &'static str = "prototype.scroll";
    const LABEL: &'static str = "Scroll in prototype";
    const DESCRIPTION: &'static str = "Scrolls the innermost scrolling frame under a point of the playing prototype (a frame with overflow scrolling, or a screen taller or wider than the device). Returns the player's status.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<PlayerStatus, CommandError> {
        let (point, delta) = (Point::new(self.x, self.y), Vec2::new(self.dx, self.dy));
        drive(context, self.at_ms, |player, now| {
            player.scroll(point, delta, now)
        })
    }
}

/// Lets time pass in the prototype.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypeWait {
    /// Milliseconds to move the player's clock on. Omit with `at_ms`.
    pub ms: Option<f64>,
    /// The time on a real clock, for a window: finishes transitions and
    /// fires after-delay interactions due by then.
    pub at_ms: Option<f64>,
}

impl Command for PrototypeWait {
    type Output = PlayerStatus;
    const ID: &'static str = "prototype.wait";
    const LABEL: &'static str = "Wait in prototype";
    const DESCRIPTION: &'static str = "Lets time pass in the playing prototype so after-delay interactions fire and transitions finish. Returns the player's status.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<PlayerStatus, CommandError> {
        let at = match (self.ms, self.at_ms) {
            (_, Some(at)) => Some(at),
            (Some(ms), None) => {
                let (_, clock) = context
                    .player_mut()
                    .ok_or_else(|| CommandError::failed(NOT_PLAYING))?;
                Some(*clock + ms.max(0.0))
            }
            (None, None) => None,
        };
        drive(context, at, |_, _| {})
    }
}

/// Renders the prototype as it is now.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypeScreenshot {
    /// The longest side of the image in pixels. Defaults to the screen's
    /// own size, at most 2048.
    pub max_size: Option<u32>,
}

impl Command for PrototypeScreenshot {
    type Output = Screenshot;
    const ID: &'static str = "prototype.screenshot";
    const LABEL: &'static str = "Take prototype screenshot";
    const DESCRIPTION: &'static str = "Renders what the playing prototype shows now (screen, overlays, scroll, a running transition) as a PNG, to check how it looks and where to click. Returns the PNG as base64 with its size; `area` is the screen in its own pixels.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Screenshot, CommandError> {
        let (player, clock) = context
            .player_mut()
            .ok_or_else(|| CommandError::failed(NOT_PLAYING))?;
        let staged = player.view(*clock);
        let size = player.size();
        let longest = size.width.max(size.height).max(1.0);
        let max_size = f64::from(self.max_size.unwrap_or(2048).clamp(16, 4096));
        let scale = (max_size / longest).min(1.0);
        let image = context
            .renderer()
            .render_node(&staged.document, staged.screen, scale);
        Ok(Screenshot {
            png_base64: base64::engine::general_purpose::STANDARD.encode(image.to_png()),
            width: image.width(),
            height: image.height(),
            area: [0.0, 0.0, size.width, size.height],
            scale,
        })
    }
}

/// Stops playing.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PrototypeStop {}

impl Command for PrototypeStop {
    type Output = ();
    const ID: &'static str = "prototype.stop";
    const LABEL: &'static str = "Stop presenting";
    const DESCRIPTION: &'static str =
        "Stops your prototype player; nothing it changed reaches the file. Returns nothing.";
    const CATEGORY: Category = Category::Prototype;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.stop_player();
        Ok(())
    }
}
