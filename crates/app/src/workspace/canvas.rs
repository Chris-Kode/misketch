//! The canvas region: the only region with color. It owns the viewport and
//! turns trackpad gestures into it (two-finger pan, pinch and ⌘-scroll zoom
//! around the pointer), shows the renderer's pixels through
//! [`CanvasContent`], other actors' cursors and selections with gliding
//! cursors, and the follow-mode frame.

use std::{collections::HashMap, rc::Rc};

use gpui::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, PinchEvent,
    Pixels, Point, ScrollEvent, SharedString, Window, canvas, div, prelude::*,
};

use crate::{
    actor::{Actor, ActorCursor, CursorGlide, NameTag, SelectionOutline},
    seams::{CanvasContent, Presence, Viewport},
    session::Session,
    theme::{Theme, metrics},
};

/// How much one pixel of vertical ⌘-scroll changes the zoom, as a factor
/// exponent: scrolling 200px doubles or halves it.
const SCROLL_ZOOM_RATE: f32 = std::f32::consts::LN_2 / 200.;

/// What the canvas region tells its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CanvasEvent {
    /// The viewport moved or zoomed (the zoom label follows it).
    ViewportChanged(Viewport),
}

/// The canvas region's view: viewport, content, presence and follow mode.
pub struct CanvasView {
    _session: Entity<Session>,
    focus_handle: FocusHandle,
    content: Rc<dyn CanvasContent>,
    viewport: Viewport,
    bounds: Bounds<Pixels>,
    presence: Vec<Presence>,
    glides: HashMap<SharedString, CursorGlide>,
    following: Option<Actor>,
}

impl EventEmitter<CanvasEvent> for CanvasView {}

impl Focusable for CanvasView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CanvasView {
    /// A canvas drawing `content` at 100%.
    pub fn new(session: Entity<Session>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let content: Rc<dyn CanvasContent> = Rc::new(crate::placeholder::PlaceholderCanvas);
        Self {
            _session: session,
            focus_handle: cx.focus_handle(),
            content,
            viewport: Viewport::default(),
            bounds: Bounds::default(),
            presence: Vec::new(),
            glides: HashMap::new(),
            following: None,
        }
    }

    /// The current viewport.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Zooms to `zoom` around the region's center (zoom commands).
    pub fn zoom_to(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let center = Point::new(self.bounds.size.width / 2., self.bounds.size.height / 2.);
        self.set_viewport(self.viewport.zoomed_at(zoom, center), cx);
    }

    /// Returns to 100% with the document origin at the region's corner.
    pub fn reset_view(&mut self, cx: &mut Context<Self>) {
        self.set_viewport(Viewport::default(), cx);
    }

    /// Shows other actors. Cursors that moved glide to their new position.
    pub fn set_presence(&mut self, presence: Vec<Presence>, cx: &mut Context<Self>) {
        for actor in &presence {
            let target = actor.cursor;
            self.glides
                .entry(actor.actor.name.clone())
                .and_modify(|glide| {
                    if glide.target() != target {
                        glide.travel_to(target, cx);
                    }
                })
                .or_insert_with(|| CursorGlide::at(target));
        }
        self.glides
            .retain(|name, _| presence.iter().any(|actor| actor.actor.name == *name));
        self.presence = presence;
        cx.notify();
    }

    /// Frames the viewport in `actor`'s color while following them, or stops
    /// following with `None`.
    pub fn follow(&mut self, actor: Option<Actor>, cx: &mut Context<Self>) {
        self.following = actor;
        cx.notify();
    }

    /// Whether an actor is being followed.
    pub fn is_following(&self) -> bool {
        self.following.is_some()
    }

    fn set_viewport(&mut self, viewport: Viewport, cx: &mut Context<Self>) {
        if viewport != self.viewport {
            self.viewport = viewport;
            cx.emit(CanvasEvent::ViewportChanged(viewport));
            cx.notify();
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        if event.modifiers.platform || event.modifiers.control {
            let anchor = event.position - self.bounds.origin;
            let zoom = self.viewport.zoom * (f32::from(delta.y) * SCROLL_ZOOM_RATE).exp();
            self.set_viewport(self.viewport.zoomed_at(zoom, anchor), cx);
        } else {
            self.set_viewport(self.viewport.panned(delta), cx);
        }
    }

    fn on_pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        let anchor = event.position - self.bounds.origin;
        let zoom = self.viewport.zoom * (1. + event.delta);
        self.set_viewport(self.viewport.zoomed_at(zoom, anchor), cx);
    }
}

impl Render for CanvasView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        if self.glides.values().any(CursorGlide::is_moving) {
            window.request_animation_frame();
        }
        let viewport = self.viewport;
        let selections = self.presence.iter().filter_map(|presence| {
            let (bounds, mode) = presence.selection?;
            Some(SelectionOutline::new(
                &presence.actor,
                viewport.bounds_to_region(bounds),
                mode,
            ))
        });
        let cursors = self.presence.iter().map(|presence| {
            let position = self
                .glides
                .get(&presence.actor.name)
                .map(CursorGlide::position)
                .unwrap_or(presence.cursor);
            ActorCursor::new(&presence.actor, viewport.to_region(position))
                .status(presence.status.clone())
                .idle(presence.idle)
        });
        let entity = cx.entity();
        div()
            .id("canvas")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(colors.canvas)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .on_scroll(cx.listener(Self::on_scroll))
            .on_pinch(cx.listener(Self::on_pinch))
            .child(
                canvas(
                    move |bounds, _, cx| entity.update(cx, |view, _| view.bounds = bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(self.content.render(&viewport, window, cx))
            .children(selections)
            .children(cursors)
            .when_some(self.following.clone(), |this, actor| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border(metrics::FOLLOW_BORDER)
                        .border_color(actor.fill())
                        .child(
                            div().absolute().top_0().left_0().child(
                                NameTag::new(&actor)
                                    .text(format!("following {} · esc to stop", actor.name)),
                            ),
                        ),
                )
            })
    }
}
