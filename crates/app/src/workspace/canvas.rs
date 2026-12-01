//! The canvas region: the only region with color. It shows the renderer's
//! pixels (through [`CanvasContent`]), other actors' cursors and selections
//! with gliding cursors, and the follow-mode frame.

use std::{collections::HashMap, rc::Rc};

use gpui::{
    App, Context, FocusHandle, Focusable, IntoElement, SharedString, Window, div, prelude::*,
};

use crate::{
    actor::{Actor, ActorCursor, CursorGlide, NameTag, SelectionOutline},
    seams::{CanvasContent, Presence},
    theme::{Theme, metrics},
};

/// The canvas region's view: content, presence and follow mode.
pub struct CanvasView {
    focus_handle: FocusHandle,
    content: Rc<dyn CanvasContent>,
    zoom: f32,
    presence: Vec<Presence>,
    glides: HashMap<SharedString, CursorGlide>,
    following: Option<Actor>,
}

impl Focusable for CanvasView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CanvasView {
    /// A canvas drawing `content`.
    pub fn new(content: Rc<dyn CanvasContent>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content,
            zoom: 1.,
            presence: Vec::new(),
            glides: HashMap::new(),
            following: None,
        }
    }

    /// Sets the zoom passed to the content (1.0 = 100%).
    pub fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.zoom = zoom;
        cx.notify();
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
}

impl Render for CanvasView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        if self.glides.values().any(CursorGlide::is_moving) {
            window.request_animation_frame();
        }
        let selections = self.presence.iter().filter_map(|presence| {
            let (bounds, mode) = presence.selection?;
            Some(SelectionOutline::new(&presence.actor, bounds, mode))
        });
        let cursors = self.presence.iter().map(|presence| {
            let position = self
                .glides
                .get(&presence.actor.name)
                .map(CursorGlide::position)
                .unwrap_or(presence.cursor);
            ActorCursor::new(&presence.actor, position)
                .status(presence.status.clone())
                .idle(presence.idle)
        });
        div()
            .id("canvas")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(colors.canvas)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .child(self.content.render(self.zoom, window, cx))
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
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .child(NameTag::new(&Actor {
                                    name: format!("following {} · esc to stop", actor.name).into(),
                                    ..actor
                                })),
                        ),
                )
            })
    }
}
