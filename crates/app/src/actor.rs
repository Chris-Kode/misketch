//! The Actor component (DESIGN.md §7), the product's signature: every
//! participant, human or agent, drawn the same way. Cursor, name tag,
//! selection outline and avatar, as elements that can be placed at any
//! position over the canvas, plus [`CursorGlide`] for smooth cursor travel.
//!
//! An agent differs in exactly three fixed ways: its color is always the agent
//! presence color, its tag starts with a 6px ink square, and its avatar is a
//! rounded square.

use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClickEvent, Hsla, IntoElement, PathBuilder, Pixels, Point, SharedString, Window,
    canvas, div, point, prelude::*, px,
};

use crate::theme::{PresenceColor, Theme, ThemeStyled, TypeStyle, metrics, motion, radius};

/// Whether an actor is a person or an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActorKind {
    /// A person.
    Human,
    /// An agent (Claude).
    Agent,
}

/// Who an actor is, as the interface draws them. Plain data: the editor's
/// actor list maps onto it one to one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Actor {
    /// Display name ("Ana", "Claude").
    pub name: SharedString,
    /// Person or agent.
    pub kind: ActorKind,
    /// Presence color. Always [`PresenceColor::Agent`] for agents.
    pub color: PresenceColor,
}

impl Actor {
    /// A person who was the `join_order`-th other human to join the file.
    pub fn human(name: impl Into<SharedString>, join_order: usize) -> Self {
        Self {
            name: name.into(),
            kind: ActorKind::Human,
            color: PresenceColor::Human(join_order),
        }
    }

    /// An agent. Agents always use the agent presence color.
    pub fn agent(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            kind: ActorKind::Agent,
            color: PresenceColor::Agent,
        }
    }

    /// How the editor's actor `actor` is drawn.
    pub fn from_editor(actor: &misketch_editor::Actor) -> Self {
        let color = match actor.color {
            misketch_editor::PresenceColor::Agent => PresenceColor::Agent,
            // The editor counts humans from 1, the theme from 0.
            misketch_editor::PresenceColor::Human(order) => {
                PresenceColor::Human(usize::from(order.saturating_sub(1)))
            }
        };
        Self {
            name: actor.name.clone().into(),
            kind: match actor.kind {
                misketch_editor::ActorKind::Agent => ActorKind::Agent,
                misketch_editor::ActorKind::Human => ActorKind::Human,
            },
            color,
        }
    }

    /// The actor's presence fill.
    pub fn fill(&self) -> Hsla {
        self.color.fill()
    }

    /// Whether the actor is an agent.
    pub fn is_agent(&self) -> bool {
        self.kind == ActorKind::Agent
    }
}

/// The name tag (DESIGN.md §7.1): 18px, presence fill, ink text in
/// `--type-tag`, an optional status after a middle dot, and the agent's square
/// marker before the name.
#[derive(IntoElement)]
pub struct NameTag {
    actor: Actor,
    status: Option<SharedString>,
    text: Option<SharedString>,
}

impl NameTag {
    /// The tag of `actor`.
    pub fn new(actor: &Actor) -> Self {
        Self {
            actor: actor.clone(),
            status: None,
            text: None,
        }
    }

    /// Adds a status line (`reading 12 layers`, `editing`, `typing`).
    pub fn status(mut self, status: Option<SharedString>) -> Self {
        self.status = status;
        self
    }

    /// Replaces the name and status with `text`, keeping the actor's color
    /// and marker (`following Claude · esc to stop`).
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }
}

impl RenderOnce for NameTag {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let ink = PresenceColor::ink();
        let text = match (&self.text, &self.status) {
            (Some(text), _) => text.to_string(),
            (None, Some(status)) => format!("{} · {status}", self.actor.name),
            (None, None) => self.actor.name.to_string(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(metrics::SPACE_1)
            .h(metrics::TAG_HEIGHT)
            .px(metrics::TAG_PADDING)
            .rounded(radius::R1)
            .bg(self.actor.fill())
            .text_color(ink)
            .type_style(TypeStyle::Tag)
            .whitespace_nowrap()
            .when(self.actor.is_agent(), |this| {
                this.child(div().flex_none().size(metrics::AGENT_MARKER).bg(ink))
            })
            .child(text)
    }
}

/// An actor's cursor with its name tag, placed with its tip at `position`
/// inside the nearest relatively positioned ancestor (the canvas region).
#[derive(IntoElement)]
pub struct ActorCursor {
    actor: Actor,
    position: Point<Pixels>,
    status: Option<SharedString>,
    idle: bool,
    opacity: f32,
}

impl ActorCursor {
    /// `actor`'s cursor with its tip at `position`.
    pub fn new(actor: &Actor, position: Point<Pixels>) -> Self {
        Self {
            actor: actor.clone(),
            position,
            status: None,
            idle: false,
            opacity: 1.,
        }
    }

    /// Draws cursor and tag at `opacity` (0 to 1), as an agent's do while
    /// they fade in or out (DESIGN.md §9).
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Adds a status to the tag.
    pub fn status(mut self, status: Option<SharedString>) -> Self {
        self.status = status;
        self
    }

    /// Parks the cursor at 60% opacity, as when its actor is idle.
    pub fn idle(mut self, idle: bool) -> Self {
        self.idle = idle;
        self
    }
}

impl RenderOnce for ActorCursor {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let outline = Theme::of(cx).colors().surface_raised;
        let fill = self.actor.fill();
        div()
            .absolute()
            .left(self.position.x)
            .top(self.position.y)
            .opacity(if self.idle {
                metrics::IDLE_CURSOR_OPACITY * self.opacity
            } else {
                self.opacity
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        paint_cursor_arrow(bounds.origin, fill, outline, window)
                    },
                )
                .absolute()
                .size(metrics::CURSOR),
            )
            .child(
                div()
                    .absolute()
                    .left(metrics::TAG_OFFSET_X)
                    .top(metrics::TAG_OFFSET_Y)
                    .child(NameTag::new(&self.actor).status(self.status)),
            )
    }
}

/// The 16px arrow's outline, tip at the origin.
const ARROW: [(f32, f32); 7] = [
    (0., 0.),
    (0., 12.5),
    (3.5, 9.5),
    (5.75, 14.),
    (7.75, 13.),
    (5.5, 8.75),
    (10., 8.75),
];

fn paint_cursor_arrow(tip: Point<Pixels>, fill: Hsla, outline: Hsla, window: &mut Window) {
    let build = |mut builder: PathBuilder| {
        let mut points = ARROW
            .iter()
            .map(|(x, y)| point(tip.x + px(*x), tip.y + px(*y)));
        if let Some(first) = points.next() {
            builder.move_to(first);
            points.for_each(|next| builder.line_to(next));
            builder.close();
        }
        builder.build()
    };
    if let Ok(path) = build(PathBuilder::fill()) {
        window.paint_path(path, fill);
    }
    if let Ok(path) = build(PathBuilder::stroke(metrics::HAIRLINE)) {
        window.paint_path(path, outline);
    }
}

/// What an actor is doing with a selection, which sets how it is outlined
/// (DESIGN.md §7.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    /// Selected or being edited: solid outline.
    Editing,
    /// Being read: dashed outline.
    Reading,
}

/// Another actor's selection: a 1px outline in their color around `bounds`
/// (container coordinates) and their name tag at its top-left. No handles.
#[derive(IntoElement)]
pub struct SelectionOutline {
    actor: Actor,
    bounds: Bounds<Pixels>,
    mode: SelectionMode,
    status: Option<SharedString>,
}

impl SelectionOutline {
    /// `actor`'s selection around `bounds`.
    pub fn new(actor: &Actor, bounds: Bounds<Pixels>, mode: SelectionMode) -> Self {
        Self {
            actor: actor.clone(),
            bounds,
            mode,
            status: None,
        }
    }

    /// Adds a status to the tag.
    pub fn status(mut self, status: Option<SharedString>) -> Self {
        self.status = status;
        self
    }
}

impl RenderOnce for SelectionOutline {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let color = self.actor.fill();
        div()
            .absolute()
            .left(self.bounds.origin.x)
            .top(self.bounds.origin.y)
            .w(self.bounds.size.width)
            .h(self.bounds.size.height)
            .border(metrics::HAIRLINE)
            .border_color(color)
            .when(self.mode == SelectionMode::Reading, |this| {
                this.border_dashed()
            })
            .child(
                div()
                    .absolute()
                    .left(-metrics::HAIRLINE)
                    .bottom(self.bounds.size.height + metrics::HAIRLINE)
                    .child(NameTag::new(&self.actor).status(self.status)),
            )
    }
}

/// An actor's avatar (DESIGN.md §7.1): 20px with a 2px ring in the presence
/// color; a circle for people, a rounded square for agents.
#[derive(IntoElement)]
pub struct Avatar {
    actor: Actor,
    on_click: Option<crate::components::Handler<ClickEvent>>,
}

impl Avatar {
    /// `actor`'s avatar.
    pub fn new(actor: &Actor) -> Self {
        Self {
            actor: actor.clone(),
            on_click: None,
        }
    }

    /// Runs on click (follow that actor's viewport).
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(std::rc::Rc::new(handler));
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        let initial: String = self.actor.name.chars().take(1).collect();
        let agent = self.actor.is_agent();
        div()
            .id(SharedString::from(format!("avatar-{}", self.actor.name)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(metrics::AVATAR)
            .map(|this| {
                if agent {
                    this.rounded(radius::R2)
                } else {
                    this.rounded_full()
                }
            })
            .border(metrics::AVATAR_RING)
            .border_color(self.actor.fill())
            .bg(colors.surface_active)
            .text_color(colors.text)
            .type_style(TypeStyle::Tag)
            .child(initial)
            .when_some(self.on_click, |this, handler| {
                this.cursor_pointer()
                    .on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}

/// Smooth cursor travel (DESIGN.md §9): a cursor glides from where it is to
/// a new position over 120–240ms depending on distance, with the standard
/// easing. With reduced motion it jumps.
#[derive(Clone, Copy, Debug)]
pub struct CursorGlide {
    from: Point<Pixels>,
    to: Point<Pixels>,
    started: Instant,
    duration: Duration,
}

impl CursorGlide {
    /// Distance at which travel takes the longest time.
    const FAR: f32 = 640.;

    /// A cursor resting at `position`.
    pub fn at(position: Point<Pixels>) -> Self {
        Self {
            from: position,
            to: position,
            started: Instant::now(),
            duration: Duration::ZERO,
        }
    }

    /// Starts travelling from the current position to `target`.
    pub fn travel_to(&mut self, target: Point<Pixels>, cx: &App) {
        let now = Instant::now();
        let current = self.position_at(now);
        let distance = (target - current).magnitude() as f32;
        let span = motion::TRAVEL_MAX - motion::TRAVEL_MIN;
        let duration = motion::TRAVEL_MIN + span.mul_f32((distance / Self::FAR).clamp(0., 1.));
        *self = Self {
            from: current,
            to: target,
            started: now,
            duration: Theme::of(cx).duration(duration),
        };
    }

    /// Where the cursor is now.
    pub fn position(&self) -> Point<Pixels> {
        self.position_at(Instant::now())
    }

    /// Where the cursor will come to rest.
    pub fn target(&self) -> Point<Pixels> {
        self.to
    }

    /// Whether the cursor is still travelling; request another frame if so.
    pub fn is_moving(&self) -> bool {
        self.started.elapsed() < self.duration
    }

    fn position_at(&self, now: Instant) -> Point<Pixels> {
        if self.duration.is_zero() {
            return self.to;
        }
        let progress = (now.duration_since(self.started).as_secs_f32()
            / self.duration.as_secs_f32())
        .clamp(0., 1.);
        let eased = motion::ease(progress);
        self.from + (self.to - self.from) * eased
    }
}

/// A 6px mark identifying an actor in dense rows (history): a square for an
/// agent, a circle for a person, in their presence color.
#[derive(IntoElement)]
pub struct ActorMarker {
    actor: Actor,
}

impl ActorMarker {
    /// `actor`'s marker.
    pub fn new(actor: &Actor) -> Self {
        Self {
            actor: actor.clone(),
        }
    }
}

impl RenderOnce for ActorMarker {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .flex_none()
            .size(metrics::AGENT_MARKER)
            .bg(self.actor.fill())
            .when(!self.actor.is_agent(), |this| this.rounded_full())
    }
}
