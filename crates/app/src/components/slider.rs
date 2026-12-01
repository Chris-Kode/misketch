//! Slider: a horizontal track you press and drag along, with a square thumb
//! (DESIGN.md §5.2: no round shapes). The track's look is the caller's (a
//! hue ramp, an alpha ramp over a checkerboard, a plain hairline); the
//! slider only maps the pointer to a value from 0 to 1.

use std::rc::Rc;

use gpui::{AnyElement, App, ElementId, Hsla, IntoElement, Window, div, prelude::*, relative};

use super::drag_pad::{DragPad, PadEvent};
use crate::theme::{Theme, metrics, radius};

/// What a [`Slider`] tells its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SliderEvent {
    /// Pressed (`started`) or dragged to `value`, from 0 to 1.
    Moved {
        /// The new value.
        value: f32,
        /// Whether this is the press that starts the drag.
        started: bool,
    },
    /// The drag ended.
    Released,
    /// Esc during the drag: restore the value from before it.
    Cancelled,
}

type SliderHandler = Rc<dyn Fn(&SliderEvent, &mut Window, &mut App)>;

/// A horizontal slider.
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f32,
    thumb: Option<Hsla>,
    track: Vec<AnyElement>,
    on_event: Option<SliderHandler>,
}

impl Slider {
    /// A slider at `value` (0 to 1, clamped).
    pub fn new(id: impl Into<ElementId>, value: f32) -> Self {
        Self {
            id: id.into(),
            value: value.clamp(0., 1.),
            thumb: None,
            track: Vec::new(),
            on_event: None,
        }
    }

    /// Fills the thumb with `color` (the value it stands for).
    pub fn thumb_color(mut self, color: Hsla) -> Self {
        self.thumb = Some(color);
        self
    }

    /// Called for every press, move, release and cancel.
    pub fn on_event(
        mut self,
        handler: impl Fn(&SliderEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for Slider {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.track.extend(elements);
    }
}

impl RenderOnce for Slider {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let on_event = self.on_event;
        DragPad::new(self.id)
            .w_full()
            .h(metrics::ICON)
            .flex()
            .items_center()
            .on_event(move |event, window, cx| {
                let Some(handler) = &on_event else { return };
                let event = match *event {
                    PadEvent::Moved { at, started } => SliderEvent::Moved {
                        value: at.x,
                        started,
                    },
                    PadEvent::Released => SliderEvent::Released,
                    PadEvent::Cancelled => SliderEvent::Cancelled,
                };
                handler(&event, window, cx);
            })
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(metrics::SWATCH)
                    .rounded(radius::R1)
                    .overflow_hidden()
                    .border_1()
                    .border_color(colors.rule)
                    .children(self.track),
            )
            .child(
                // The thumb's center sits on the value, so it overhangs the
                // track by half its width at either end.
                div()
                    .absolute()
                    .top_0()
                    .left(relative(self.value))
                    .ml(-metrics::SPACE_1)
                    .w(metrics::SPACE_2)
                    .h(metrics::ICON)
                    .rounded(radius::R1)
                    .border_1()
                    .border_color(colors.text)
                    .bg(colors.surface_raised)
                    .p(metrics::HAIRLINE)
                    .child(
                        div()
                            .size_full()
                            .rounded(radius::R0)
                            .when_some(self.thumb, |this, color| this.bg(color)),
                    ),
            )
    }
}
