//! A region you press and drag in: the saturation/brightness square, the
//! sliders and the gradient stop bar are all one of these. It reports where
//! the pointer is as a fraction of the region, keeps following the pointer
//! outside it until release, and reports Esc as a cancel.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, CursorStyle, ElementId, FocusHandle, IntoElement, MouseButton, Pixels,
    Point, Window, canvas, div, point, prelude::*,
};

use super::drag::{escape_capture, pointer_capture};

/// What happens in a [`DragPad`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadEvent {
    /// Pressed (`started`) or dragged to this point, as fractions of the
    /// region's width and height, each clamped to `0.0..=1.0`.
    Moved {
        /// Where, from the top-left `(0, 0)` to the bottom-right `(1, 1)`.
        at: Point<f32>,
        /// Whether this is the press that starts the drag.
        started: bool,
    },
    /// The pointer was released: the drag is over.
    Released,
    /// Esc during the drag: undo it.
    Cancelled,
}

struct PadState {
    bounds: Option<Bounds<Pixels>>,
    dragging: bool,
    /// Focused during a drag, so Esc reaches the pad and cancels it.
    focus: FocusHandle,
}

type PadHandler = Rc<dyn Fn(&PadEvent, &mut Window, &mut App)>;

/// A draggable region. Style it like a `div` (size, background, children)
/// through [`DragPad::child`] and the builder methods.
#[derive(IntoElement)]
pub struct DragPad {
    id: ElementId,
    content: gpui::Div,
    on_event: Option<PadHandler>,
}

impl DragPad {
    /// A region identified by `id` (its drag state lives under this id).
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            content: div(),
            on_event: None,
        }
    }

    /// Called for every press, move, release and cancel.
    pub fn on_event(
        mut self,
        handler: impl Fn(&PadEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(handler));
        self
    }
}

impl Styled for DragPad {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.content.style()
    }
}

impl ParentElement for DragPad {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

fn fraction(bounds: Option<Bounds<Pixels>>, position: Point<Pixels>) -> Point<f32> {
    let Some(bounds) = bounds else {
        return point(0., 0.);
    };
    let along = |offset: Pixels, extent: Pixels| {
        if extent > Pixels::ZERO {
            (offset / extent).clamp(0., 1.)
        } else {
            0.
        }
    };
    point(
        along(position.x - bounds.left(), bounds.size.width),
        along(position.y - bounds.top(), bounds.size.height),
    )
}

impl RenderOnce for DragPad {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| PadState {
            bounds: None,
            dragging: false,
            focus: cx.focus_handle(),
        });
        let dragging = state.read(cx).dragging;
        let focus = state.read(cx).focus.clone();
        let on_event = self.on_event;
        let measure = state.clone();
        let press = state.clone();
        let press_handler = on_event.clone();
        let mut pad = self
            .content
            .id(self.id)
            .relative()
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                let (bounds, focus) = press.update(cx, |state, cx| {
                    state.dragging = true;
                    cx.notify();
                    (state.bounds, state.focus.clone())
                });
                window.focus(&focus, cx);
                if let Some(handler) = &press_handler {
                    let at = fraction(bounds, event.position);
                    handler(&PadEvent::Moved { at, started: true }, window, cx);
                }
            })
            .child(
                canvas(
                    move |bounds, _, cx| measure.update(cx, |state, _| state.bounds = Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        if dragging {
            let (moving, released, cancelled) = (state.clone(), state.clone(), state);
            let (on_move, on_release, on_cancel) = (on_event.clone(), on_event.clone(), on_event);
            pad = pad
                .child(pointer_capture(
                    CursorStyle::Arrow,
                    move |event, window, cx| {
                        let bounds = moving.read(cx).bounds;
                        if let Some(handler) = &on_move {
                            let at = fraction(bounds, event.position);
                            handler(&PadEvent::Moved { at, started: false }, window, cx);
                        }
                    },
                    move |_, window, cx| {
                        released.update(cx, |state, cx| {
                            state.dragging = false;
                            cx.notify();
                        });
                        if let Some(handler) = &on_release {
                            handler(&PadEvent::Released, window, cx);
                        }
                    },
                ))
                .child(escape_capture(&focus, move |window, cx| {
                    cancelled.update(cx, |state, cx| {
                        state.dragging = false;
                        cx.notify();
                    });
                    if let Some(handler) = &on_cancel {
                        handler(&PadEvent::Cancelled, window, cx);
                    }
                }));
        }
        pad
    }
}
