//! Gradient stop bar: the gradient drawn as a strip with a square marker at
//! each stop. Press a marker to choose it and drag to move it; press the
//! strip away from any marker to add a stop there. The owner keeps the
//! stops; the bar only reports what the person did.

use std::rc::Rc;

use gpui::{
    App, ElementId, Hsla, IntoElement, Window, div, linear_color_stop, linear_gradient, prelude::*,
    relative,
};

use super::{
    checkerboard::checkerboard,
    drag_pad::{DragPad, PadEvent},
};
use crate::theme::{Theme, metrics, radius};

/// How close to a marker, as a fraction of the bar's width, a press picks
/// that marker instead of adding a stop (half a marker at the panel width).
const PICK_DISTANCE: f32 = 0.03;

/// What a [`GradientStops`] bar tells its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StopEvent {
    /// The stop at `index` was chosen (pressed).
    Chosen(usize),
    /// The chosen stop is being dragged to `position` (0 to 1).
    Moved {
        /// The stop.
        index: usize,
        /// Its new position.
        position: f32,
    },
    /// A drag of a stop ended.
    Released,
    /// Esc during a drag: put the stop back.
    Cancelled,
    /// A new stop was asked for at `position`.
    Added(f32),
}

/// A stop as the bar draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    /// Position along the gradient, 0 to 1.
    pub position: f32,
    /// Its color.
    pub color: Hsla,
}

type StopHandler = Rc<dyn Fn(&StopEvent, &mut Window, &mut App)>;

/// A gradient's stops, editable.
#[derive(IntoElement)]
pub struct GradientStops {
    id: ElementId,
    stops: Vec<Stop>,
    chosen: Option<usize>,
    on_event: Option<StopHandler>,
}

impl GradientStops {
    /// A bar showing `stops` (ordered by position), `chosen` outlined.
    pub fn new(id: impl Into<ElementId>, stops: Vec<Stop>, chosen: Option<usize>) -> Self {
        Self {
            id: id.into(),
            stops,
            chosen,
            on_event: None,
        }
    }

    /// Called for every choice, move, release, cancel and addition.
    pub fn on_event(
        mut self,
        handler: impl Fn(&StopEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for GradientStops {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        // The strip is drawn as one two-color segment between each pair of
        // neighbouring stops (GPUI gradients take two stops).
        let mut segments = Vec::new();
        let first = self.stops.first().copied();
        let last = self.stops.last().copied();
        if let Some(first) = first {
            segments.push(div().w(relative(first.position)).h_full().bg(first.color));
        }
        for pair in self.stops.windows(2) {
            segments.push(
                div()
                    .w(relative((pair[1].position - pair[0].position).max(0.)))
                    .h_full()
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(pair[0].color, 0.),
                        linear_color_stop(pair[1].color, 1.),
                    )),
            );
        }
        if let Some(last) = last {
            segments.push(div().flex_1().h_full().bg(last.color));
        }
        let markers = self.stops.iter().enumerate().map(|(index, stop)| {
            let chosen = self.chosen == Some(index);
            div()
                .absolute()
                .top_0()
                .left(relative(stop.position))
                .ml(-metrics::SPACE_2 / 2.)
                .w(metrics::SPACE_2)
                .h(metrics::ICON)
                .rounded(radius::R1)
                .border_1()
                .border_color(if chosen { colors.accent } else { colors.text })
                .bg(colors.surface_raised)
                .p(metrics::HAIRLINE)
                .child(div().size_full().bg(stop.color))
        });
        let stops = self.stops.clone();
        let on_event = self.on_event;
        // Moves after the press drag the chosen stop: the one just pressed,
        // or the one just added (the owner chooses it and redraws the bar
        // before the pointer moves again).
        let chosen = self.chosen;
        DragPad::new(self.id)
            .w_full()
            .h(metrics::ICON)
            .flex()
            .items_center()
            .on_event(move |event, window, cx| {
                let Some(handler) = &on_event else { return };
                match *event {
                    PadEvent::Moved { at, started: true } => {
                        let nearest = stops
                            .iter()
                            .enumerate()
                            .map(|(index, stop)| (index, (stop.position - at.x).abs()))
                            .min_by(|a, b| a.1.total_cmp(&b.1))
                            .filter(|(_, distance)| *distance <= PICK_DISTANCE);
                        match nearest {
                            Some((index, _)) => handler(&StopEvent::Chosen(index), window, cx),
                            None => handler(&StopEvent::Added(at.x), window, cx),
                        }
                    }
                    PadEvent::Moved { at, started: false } => {
                        if let Some(index) = chosen {
                            let event = StopEvent::Moved {
                                index,
                                position: at.x,
                            };
                            handler(&event, window, cx);
                        }
                    }
                    PadEvent::Released => handler(&StopEvent::Released, window, cx),
                    PadEvent::Cancelled => handler(&StopEvent::Cancelled, window, cx),
                }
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
                    .child(checkerboard(cx))
                    .child(div().absolute().size_full().flex().children(segments)),
            )
            .children(markers)
    }
}
