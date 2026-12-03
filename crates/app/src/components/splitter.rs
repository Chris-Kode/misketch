//! A draggable hairline between two regions (DESIGN.md §6: the hairline
//! between Layers and History, the left panel's edge).

use std::rc::Rc;

use gpui::{
    App, CursorStyle, ElementId, IntoElement, MouseButton, Pixels, Window, div, prelude::*,
};

use super::{Handler, drag::pointer_capture};
use crate::theme::{Theme, metrics};

/// Which way a splitter's hairline runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Orientation {
    /// A vertical hairline between columns; drags left and right.
    Vertical,
    /// A horizontal hairline between rows; drags up and down.
    Horizontal,
}

/// A 1px hairline with a wider invisible grab area. While dragged it reports
/// the pointer's window coordinate along its axis; the owner turns that into a
/// size and clamps it. Hovering and dragging draw the hairline in
/// `--rule-strong`.
#[derive(IntoElement)]
pub struct Splitter {
    id: ElementId,
    orientation: Orientation,
    on_drag: Option<Handler<Pixels>>,
    on_release: Option<Handler<()>>,
}

#[derive(Default)]
struct SplitterState {
    dragging: bool,
}

impl Splitter {
    /// A vertical hairline between two columns.
    pub fn vertical(id: impl Into<ElementId>) -> Self {
        Self::new(id, Orientation::Vertical)
    }

    /// A horizontal hairline between two rows.
    pub fn horizontal(id: impl Into<ElementId>) -> Self {
        Self::new(id, Orientation::Horizontal)
    }

    fn new(id: impl Into<ElementId>, orientation: Orientation) -> Self {
        Self {
            id: id.into(),
            orientation,
            on_drag: None,
            on_release: None,
        }
    }

    /// Called on every pointer move while dragging, with the pointer's x (for
    /// a vertical splitter) or y (horizontal) in window coordinates.
    pub fn on_drag(mut self, handler: impl Fn(&Pixels, &mut Window, &mut App) + 'static) -> Self {
        self.on_drag = Some(Rc::new(handler));
        self
    }

    /// Called once when a drag ends, to keep the size it left.
    pub fn on_release(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_release = Some(Rc::new(move |_: &(), window: &mut Window, cx: &mut App| {
            handler(window, cx)
        }));
        self
    }
}

impl RenderOnce for Splitter {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| SplitterState::default());
        let dragging = state.read(cx).dragging;
        let colors = Theme::of(cx).colors();
        let vertical = self.orientation == Orientation::Vertical;
        let cursor = if vertical {
            CursorStyle::ResizeColumn
        } else {
            CursorStyle::ResizeRow
        };
        let grab = metrics::SPLITTER_GRAB;
        let hairline_color = if dragging {
            colors.rule_strong
        } else {
            colors.rule
        };
        let hover_color = colors.rule_strong;
        let group = format!("splitter-{:?}", self.id);
        let start_state = state.clone();
        let handle = div()
            .id(self.id.clone())
            .absolute()
            .cursor(cursor)
            .map(|this| {
                if vertical {
                    this.top_0()
                        .bottom_0()
                        .left(-grab)
                        .w(grab * 2. + metrics::HAIRLINE)
                } else {
                    this.left_0()
                        .right_0()
                        .top(-grab)
                        .h(grab * 2. + metrics::HAIRLINE)
                }
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                start_state.update(cx, |state, _| state.dragging = true);
                window.refresh();
            });
        div()
            .relative()
            .flex_none()
            .group(group.clone())
            .bg(hairline_color)
            .group_hover(group, |style| style.bg(hover_color))
            .map(|this| {
                if vertical {
                    this.w(metrics::HAIRLINE).h_full()
                } else {
                    this.h(metrics::HAIRLINE).w_full()
                }
            })
            .child(handle)
            .when(dragging, |this| {
                let on_drag = self.on_drag.clone();
                let on_release = self.on_release.clone();
                let end_state = state.clone();
                this.child(pointer_capture(
                    cursor,
                    move |event, window, cx| {
                        if let Some(on_drag) = on_drag.as_ref() {
                            let along = if vertical {
                                event.position.x
                            } else {
                                event.position.y
                            };
                            on_drag(&along, window, cx);
                        }
                    },
                    move |_, window, cx| {
                        end_state.update(cx, |state, _| state.dragging = false);
                        if let Some(on_release) = on_release.as_ref() {
                            on_release(&(), window, cx);
                        }
                    },
                ))
            })
    }
}
