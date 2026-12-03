//! Constraint diagram: the small picture of a layer inside its frame that
//! shows, and sets, which edges the layer is pinned to. Four bars stand for
//! the left, right, top and bottom edges and two for the centers; pinned
//! ones are drawn in `--text`, the rest in `--text-3`.

use std::rc::Rc;

use gpui::{App, Div, ElementId, IntoElement, Stateful, Window, div, prelude::*, relative};

use crate::theme::{Theme, metrics, radius};

/// How a layer follows its frame along one axis, as the diagram draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    /// The left or top edge.
    Start,
    /// The right or bottom edge.
    End,
    /// Both edges (the layer stretches).
    Both,
    /// The center.
    Center,
    /// Scales with the frame (no bar is drawn).
    Scale,
}

/// Which axis a choice in the diagram is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinAxis {
    /// Left, right and horizontal center.
    Horizontal,
    /// Top, bottom and vertical center.
    Vertical,
}

type PinHandler = Rc<dyn Fn(PinAxis, Pin, &mut Window, &mut App)>;

/// The diagram. `None` on an axis means the selection is mixed there.
#[derive(IntoElement)]
pub struct ConstraintDiagram {
    id: ElementId,
    horizontal: Option<Pin>,
    vertical: Option<Pin>,
    on_pin: Option<PinHandler>,
}

impl ConstraintDiagram {
    /// A diagram showing `horizontal` and `vertical`.
    pub fn new(id: impl Into<ElementId>, horizontal: Option<Pin>, vertical: Option<Pin>) -> Self {
        Self {
            id: id.into(),
            horizontal,
            vertical,
            on_pin: None,
        }
    }

    /// Called with the axis and pin the person clicked. Clicking the edge
    /// opposite a pinned one pins both; clicking a pinned edge of a pair
    /// keeps only the other.
    pub fn on_pin(
        mut self,
        handler: impl Fn(PinAxis, Pin, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pin = Some(Rc::new(handler));
        self
    }
}

/// The pin that clicking `clicked` leads to, given the current pin.
fn toggled(current: Option<Pin>, clicked: Pin) -> Pin {
    match (current, clicked) {
        (Some(Pin::Start), Pin::End) | (Some(Pin::End), Pin::Start) => Pin::Both,
        (Some(Pin::Both), Pin::Start) => Pin::End,
        (Some(Pin::Both), Pin::End) => Pin::Start,
        (_, clicked) => clicked,
    }
}

fn is_on(current: Option<Pin>, bar: Pin) -> bool {
    match (current, bar) {
        (Some(Pin::Both), Pin::Start | Pin::End) => true,
        (Some(current), bar) => current == bar,
        (None, _) => false,
    }
}

impl RenderOnce for ConstraintDiagram {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let size = metrics::HIT_TARGET * 3.;
        let bar = metrics::SPACE_3;
        let thickness = metrics::FOCUS_RING;
        let make = |id: &'static str,
                    axis: PinAxis,
                    pin: Pin,
                    current: Option<Pin>,
                    place: fn(Stateful<Div>) -> Stateful<Div>| {
            let on_pin = self.on_pin.clone();
            let on = is_on(current, pin);
            place(
                div()
                    .id(id)
                    .absolute()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        if let Some(handler) = &on_pin {
                            handler(axis, toggled(current, pin), window, cx);
                        }
                    }),
            )
            .child(
                div()
                    .when(axis == PinAxis::Horizontal, |this| this.w(bar).h(thickness))
                    .when(axis == PinAxis::Vertical, |this| this.w(thickness).h(bar))
                    .bg(if on { colors.text } else { colors.text_3 }),
            )
        };
        let (h, v) = (self.horizontal, self.vertical);
        div()
            .id(self.id)
            .relative()
            .flex_none()
            .size(size)
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .child(
                // The layer, in the middle of its frame.
                div()
                    .absolute()
                    .left(relative(1. / 3.))
                    .top(relative(1. / 3.))
                    .size(metrics::HIT_TARGET)
                    .rounded(radius::R1)
                    .border_1()
                    .border_color(colors.rule_strong),
            )
            .child(make(
                "pin-left",
                PinAxis::Horizontal,
                Pin::Start,
                h,
                |this| {
                    this.left_0()
                        .top(relative(1. / 3.))
                        .size(metrics::HIT_TARGET)
                },
            ))
            .child(make(
                "pin-right",
                PinAxis::Horizontal,
                Pin::End,
                h,
                |this| {
                    this.right_0()
                        .top(relative(1. / 3.))
                        .size(metrics::HIT_TARGET)
                },
            ))
            .child(make(
                "pin-center-x",
                PinAxis::Horizontal,
                Pin::Center,
                h,
                |this| {
                    this.left(relative(1. / 3.))
                        .top(relative(1. / 3.))
                        .w(metrics::HIT_TARGET)
                        .h(metrics::HIT_TARGET / 2.)
                },
            ))
            .child(make("pin-top", PinAxis::Vertical, Pin::Start, v, |this| {
                this.top_0()
                    .left(relative(1. / 3.))
                    .size(metrics::HIT_TARGET)
            }))
            .child(make("pin-bottom", PinAxis::Vertical, Pin::End, v, |this| {
                this.bottom_0()
                    .left(relative(1. / 3.))
                    .size(metrics::HIT_TARGET)
            }))
            .child(make(
                "pin-center-y",
                PinAxis::Vertical,
                Pin::Center,
                v,
                |this| {
                    this.left(relative(1. / 3.))
                        .top(relative(1. / 2.))
                        .w(metrics::HIT_TARGET)
                        .h(metrics::HIT_TARGET / 2.)
                },
            ))
    }
}
