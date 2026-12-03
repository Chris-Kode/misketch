//! Color picker: the saturation/brightness square, hue and alpha sliders,
//! inputs in hex, RGB, HSL or HSB, and the colors already in use in the
//! document. It edits one color and tells its owner as it goes; it knows
//! nothing about layers or paints.
//!
//! Dragging in the square or a slider, or scrubbing a channel's label,
//! sends [`ColorPickerEvent::Preview`]s and a final
//! [`ColorPickerEvent::Commit`] (Esc sends [`ColorPickerEvent::Cancel`]
//! instead); typing a value or choosing a document color commits at once.
//! The eyedropper button asks the owner to pick a color from the canvas
//! ([`ColorPickerEvent::Eyedropper`]); the owner hands the result back
//! with [`ColorPicker::pick`], which commits it like a swatch.

use gpui::{
    Context, Entity, EventEmitter, Hsla, IntoElement, Rgba, SharedString, Subscription, Window,
    div, linear_color_stop, linear_gradient, prelude::*, relative,
};

use super::{
    Field, FieldEvent, IconButton,
    checkerboard::checkerboard,
    drag_pad::{DragPad, PadEvent},
    expression::NumberEdit,
    field::FieldChange,
    segmented::Segmented,
    slider::{Slider, SliderEvent},
    swatch::Swatch,
};
use crate::icons::Icon;
use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics, radius};

/// A color as hue (degrees, 0 to 360), saturation, brightness and alpha (0
/// to 1): the picker's own model, so hue survives greys and black.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsva {
    /// Hue in degrees, 0 to 360.
    pub h: f32,
    /// Saturation, 0 to 1.
    pub s: f32,
    /// Brightness (value), 0 to 1.
    pub v: f32,
    /// Alpha, 0 to 1.
    pub a: f32,
}

impl Hsva {
    /// The color with these 8-bit channels.
    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        let [r, g, b] = [r, g, b].map(|channel| f32::from(channel) / 255.);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let h = if delta == 0. {
            0.
        } else if max == r {
            60. * ((g - b) / delta).rem_euclid(6.)
        } else if max == g {
            60. * ((b - r) / delta + 2.)
        } else {
            60. * ((r - g) / delta + 4.)
        };
        let s = if max == 0. { 0. } else { delta / max };
        Self {
            h,
            s,
            v: max,
            a: f32::from(a) / 255.,
        }
    }

    /// The color's 8-bit channels.
    pub fn to_rgba8(self) -> [u8; 4] {
        let c = self.v * self.s;
        let h = self.h.rem_euclid(360.) / 60.;
        let x = c * (1. - (h % 2. - 1.).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.),
            1 => (x, c, 0.),
            2 => (0., c, x),
            3 => (0., x, c),
            4 => (x, 0., c),
            _ => (c, 0., x),
        };
        let m = self.v - c;
        let byte = |channel: f32| ((channel + m).clamp(0., 1.) * 255.).round() as u8;
        [
            byte(r),
            byte(g),
            byte(b),
            (self.a.clamp(0., 1.) * 255.).round() as u8,
        ]
    }

    /// The color for drawing.
    pub fn to_hsla(self) -> Hsla {
        let [r, g, b, a] = self.to_rgba8();
        Rgba {
            r: f32::from(r) / 255.,
            g: f32::from(g) / 255.,
            b: f32::from(b) / 255.,
            a: f32::from(a) / 255.,
        }
        .into()
    }

    /// `RRGGBB` in upper case, without alpha.
    pub fn hex(self) -> String {
        let [r, g, b, _] = self.to_rgba8();
        format!("{r:02X}{g:02X}{b:02X}")
    }

    /// Reads `RGB`, `RRGGBB` or `RRGGBBAA`, with or without `#`; three- and
    /// six-digit forms keep this color's alpha.
    pub fn with_hex(self, text: &str) -> Option<Self> {
        let digits = text.trim().trim_start_matches('#');
        let expanded: String = match digits.len() {
            3 => digits.chars().flat_map(|digit| [digit, digit]).collect(),
            6 | 8 => digits.to_string(),
            _ => return None,
        };
        let byte = |index: usize| u8::from_str_radix(expanded.get(index..index + 2)?, 16).ok();
        let alpha = if expanded.len() == 8 {
            byte(6)?
        } else {
            self.to_rgba8()[3]
        };
        Some(Self::from_rgba8(byte(0)?, byte(2)?, byte(4)?, alpha))
    }

    fn hsl(self) -> [f32; 3] {
        let l = self.v * (1. - self.s / 2.);
        let s = if l <= 0. || l >= 1. {
            0.
        } else {
            (self.v - l) / l.min(1. - l)
        };
        [self.h, s, l]
    }

    fn with_hsl(self, [h, s, l]: [f32; 3]) -> Self {
        let v = l + s * l.min(1. - l);
        let s = if v <= 0. { 0. } else { 2. * (1. - l / v) };
        Self { h, s, v, a: self.a }
    }

    /// The same color, fully opaque.
    pub fn opaque(self) -> Self {
        Self { a: 1., ..self }
    }
}

/// What a [`ColorPicker`] tells its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorPickerEvent {
    /// A drag or scrub in progress shows this color.
    Preview(Hsva),
    /// The color is chosen (ends a drag, or a typed value or swatch).
    Commit(Hsva),
    /// Esc during a drag: go back to the color from before it.
    Cancel,
    /// The eyedropper was pressed: pick a color from the canvas and hand
    /// it back with [`ColorPicker::pick`].
    Eyedropper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Hex,
    Rgb,
    Hsl,
    Hsb,
}

const MODES: [(Mode, &str); 4] = [
    (Mode::Hex, "Hex"),
    (Mode::Rgb, "RGB"),
    (Mode::Hsl, "HSL"),
    (Mode::Hsb, "HSB"),
];

/// The channels a person can type, by mode: RGB, then HSL, then HSB.
const CHANNELS: [(&str, f64); 9] = [
    ("R", 255.),
    ("G", 255.),
    ("B", 255.),
    ("H", 360.),
    ("S", 100.),
    ("L", 100.),
    ("H", 360.),
    ("S", 100.),
    ("B", 100.),
];

/// The color picker. Create with `cx.new(|cx| ColorPicker::new(color,
/// window, cx))` and subscribe to [`ColorPickerEvent`]s.
pub struct ColorPicker {
    color: Hsva,
    mode: Mode,
    swatches: Vec<Hsva>,
    dragging: bool,
    hex: Entity<Field>,
    channels: Vec<Entity<Field>>,
    alpha: Entity<Field>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ColorPickerEvent> for ColorPicker {}

impl ColorPicker {
    /// A picker showing `color`.
    pub fn new(color: Hsva, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hex = cx.new(|cx| Field::text("#", color.hex(), window, cx).mono());
        let alpha = cx.new(|cx| {
            Field::number("A", 100., window, cx)
                .unit("%", cx)
                .range(0., 100.)
        });
        let channels: Vec<Entity<Field>> = CHANNELS
            .iter()
            .map(|(label, max)| {
                let label = SharedString::from(*label);
                cx.new(|cx| {
                    Field::number(super::field::FieldLabel::Text(label), 0., window, cx)
                        .range(0., *max)
                })
            })
            .collect();
        let mut subscriptions = vec![
            cx.subscribe_in(&hex, window, |picker, _, event, _, cx| {
                if let FieldEvent::Commit(FieldChange::Text(text)) = event
                    && let Some(color) = picker.color.with_hex(text)
                {
                    picker.choose(color, cx);
                }
            }),
            cx.subscribe_in(&alpha, window, |picker, _, event, _, cx| {
                picker.on_channel(
                    event,
                    |color, value| Hsva {
                        a: value / 100.,
                        ..color
                    },
                    cx,
                )
            }),
        ];
        for (index, field) in channels.iter().enumerate() {
            subscriptions.push(
                cx.subscribe_in(field, window, move |picker, _, event, _, cx| {
                    picker.on_channel(
                        event,
                        move |color, value| with_channel(color, index, value),
                        cx,
                    )
                }),
            );
        }
        let mut picker = Self {
            color,
            mode: Mode::Hex,
            swatches: Vec::new(),
            dragging: false,
            hex,
            channels,
            alpha,
            _subscriptions: subscriptions,
        };
        picker.show_inputs(cx);
        picker
    }

    /// Shows `color`, as when the file changed under the picker. Ignored
    /// during a drag, and when it is the color already shown (so the hue of
    /// a grey is kept).
    pub fn set_color(&mut self, color: Hsva, cx: &mut Context<Self>) {
        if self.dragging || color.to_rgba8() == self.color.to_rgba8() {
            return;
        }
        self.color = color;
        self.show_inputs(cx);
        cx.notify();
    }

    /// Offers `colors` (the document's colors) as swatches.
    pub fn set_swatches(&mut self, colors: Vec<Hsva>, cx: &mut Context<Self>) {
        if colors != self.swatches {
            self.swatches = colors;
            cx.notify();
        }
    }

    fn on_channel(
        &mut self,
        event: &FieldEvent,
        change: impl Fn(Hsva, f32) -> Hsva,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Preview(FieldChange::Number(edit)) => {
                let color = self.edited(edit, &change);
                self.preview(color, cx);
            }
            FieldEvent::Commit(FieldChange::Number(edit)) => {
                let color = self.edited(edit, &change);
                self.choose(color, cx);
            }
            FieldEvent::Cancel => cx.emit(ColorPickerEvent::Cancel),
            _ => {}
        }
    }

    fn edited(&self, edit: &NumberEdit, change: &impl Fn(Hsva, f32) -> Hsva) -> Hsva {
        let NumberEdit::To(value) = edit else {
            return self.color;
        };
        change(self.color, *value as f32)
    }

    fn preview(&mut self, color: Hsva, cx: &mut Context<Self>) {
        self.color = color;
        self.show_inputs(cx);
        cx.emit(ColorPickerEvent::Preview(color));
        cx.notify();
    }

    /// Takes a color picked elsewhere (the canvas' eyedropper) as if a
    /// swatch were chosen: shows it and commits it. Alpha is kept.
    pub fn pick(&mut self, color: Hsva, cx: &mut Context<Self>) {
        let color = Hsva {
            a: self.color.a,
            ..color
        };
        self.choose(color, cx);
    }

    fn choose(&mut self, color: Hsva, cx: &mut Context<Self>) {
        self.color = color;
        self.show_inputs(cx);
        cx.emit(ColorPickerEvent::Commit(color));
        cx.notify();
    }

    fn on_drag(
        &mut self,
        event: &PadEvent,
        change: impl Fn(Hsva, f32, f32) -> Hsva,
        cx: &mut Context<Self>,
    ) {
        match *event {
            PadEvent::Moved { at, .. } => {
                self.dragging = true;
                let color = change(self.color, at.x, at.y);
                self.preview(color, cx);
            }
            PadEvent::Released => {
                self.dragging = false;
                cx.emit(ColorPickerEvent::Commit(self.color));
            }
            PadEvent::Cancelled => {
                self.dragging = false;
                cx.emit(ColorPickerEvent::Cancel);
            }
        }
    }

    fn on_slide(
        &mut self,
        event: &SliderEvent,
        change: impl Fn(Hsva, f32) -> Hsva,
        cx: &mut Context<Self>,
    ) {
        let event = match *event {
            SliderEvent::Moved { value, started } => PadEvent::Moved {
                at: gpui::point(value, 0.),
                started,
            },
            SliderEvent::Released => PadEvent::Released,
            SliderEvent::Cancelled => PadEvent::Cancelled,
        };
        self.on_drag(&event, |color, x, _| change(color, x), cx);
    }

    fn show_inputs(&mut self, cx: &mut Context<Self>) {
        let color = self.color;
        let [r, g, b, _] = color.to_rgba8();
        let [h, s, l] = color.hsl();
        let values = [
            f64::from(r),
            f64::from(g),
            f64::from(b),
            f64::from(h).round(),
            f64::from(s * 100.).round(),
            f64::from(l * 100.).round(),
            f64::from(color.h).round(),
            f64::from(color.s * 100.).round(),
            f64::from(color.v * 100.).round(),
        ];
        for (field, value) in self.channels.iter().zip(values) {
            field.update(cx, |field, cx| field.set_number(value, cx));
        }
        self.hex
            .update(cx, |field, cx| field.set_text(color.hex(), cx));
        self.alpha.update(cx, |field, cx| {
            field.set_number(f64::from(color.a * 100.).round(), cx)
        });
    }

    fn render_square(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let hue = Hsva {
            h: self.color.h,
            s: 1.,
            v: 1.,
            a: 1.,
        }
        .to_hsla();
        let white = Hsla::white();
        let black = Hsla::black();
        let picker = cx.entity();
        DragPad::new("color-square")
            .w_full()
            .h(metrics::COLOR_SQUARE_HEIGHT)
            .rounded(radius::R1)
            .overflow_hidden()
            .bg(hue)
            .on_event(move |event, _, cx| {
                picker.update(cx, |picker, cx| {
                    picker.on_drag(
                        event,
                        |color, x, y| Hsva {
                            s: x,
                            v: 1. - y,
                            ..color
                        },
                        cx,
                    )
                })
            })
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(white, 0.),
                linear_color_stop(white.opacity(0.), 1.),
            )))
            .child(div().absolute().size_full().bg(linear_gradient(
                180.,
                linear_color_stop(black.opacity(0.), 0.),
                linear_color_stop(black, 1.),
            )))
            .child(
                // The marker's center sits on the color.
                div()
                    .absolute()
                    .left(relative(self.color.s))
                    .top(relative(1. - self.color.v))
                    .ml(-metrics::SWATCH / 2.)
                    .mt(-metrics::SWATCH / 2.)
                    .size(metrics::SWATCH)
                    .rounded(radius::R1)
                    .border(metrics::FOCUS_RING)
                    .border_color(colors.surface_raised)
                    .bg(self.color.opaque().to_hsla()),
            )
    }

    fn render_sliders(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let color = self.color;
        let ramp = (0..6).map(|segment| {
            let from = Hsva {
                h: segment as f32 * 60.,
                s: 1.,
                v: 1.,
                a: 1.,
            };
            let to = Hsva {
                h: (segment + 1) as f32 * 60.,
                ..from
            };
            div().flex_1().h_full().bg(linear_gradient(
                90.,
                linear_color_stop(from.to_hsla(), 0.),
                linear_color_stop(to.to_hsla(), 1.),
            ))
        });
        let hue_picker = cx.entity();
        let alpha_picker = cx.entity();
        let hue = Slider::new("hue", color.h / 360.)
            .thumb_color(
                Hsva {
                    s: 1.,
                    v: 1.,
                    a: 1.,
                    ..color
                }
                .to_hsla(),
            )
            .on_event(move |event, _, cx| {
                hue_picker.update(cx, |picker, cx| {
                    picker.on_slide(
                        event,
                        |color, value| Hsva {
                            h: value * 360.,
                            ..color
                        },
                        cx,
                    )
                })
            })
            .child(div().absolute().size_full().flex().children(ramp));
        let opaque = color.opaque().to_hsla();
        let alpha = Slider::new("alpha", color.a)
            .thumb_color(color.to_hsla())
            .on_event(move |event, _, cx| {
                alpha_picker.update(cx, |picker, cx| {
                    picker.on_slide(event, |color, value| Hsva { a: value, ..color }, cx)
                })
            })
            .child(checkerboard(cx))
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(opaque.opacity(0.), 0.),
                linear_color_stop(opaque, 1.),
            )));
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .child(hue)
            .child(alpha)
    }

    fn render_inputs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = cx.entity();
        let mode_index = MODES.iter().position(|(mode, _)| *mode == self.mode);
        let mut modes = Segmented::new("color-mode").selected(mode_index);
        for (_, label) in MODES {
            modes = modes.label(label);
        }
        let modes = modes.on_change(move |index, _, cx| {
            picker.update(cx, |picker, cx| {
                picker.mode = MODES[*index].0;
                cx.notify();
            })
        });
        let first = match self.mode {
            Mode::Hex => None,
            Mode::Rgb => Some(0),
            Mode::Hsl => Some(3),
            Mode::Hsb => Some(6),
        };
        let values = div()
            .flex()
            .gap(metrics::SPACE_1)
            .map(|row| match first {
                None => row.child(div().flex_1().child(self.hex.clone())),
                Some(first) => row.children(
                    self.channels[first..first + 3]
                        .iter()
                        .map(|field| div().flex_1().min_w_0().child(field.clone())),
                ),
            })
            .child(
                div()
                    .w(metrics::COLOR_ALPHA_FIELD)
                    .child(self.alpha.clone()),
            )
            .child(
                IconButton::new("eyedropper", Icon::Eyedropper, "Pick color from canvas")
                    .shortcut("i")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ColorPickerEvent::Eyedropper))),
            );
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_2)
            .child(modes)
            .child(values)
    }

    fn render_swatches(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.swatches.is_empty() {
            return None;
        }
        let colors = *Theme::of(cx).colors();
        let swatches = self.swatches.iter().enumerate().map(|(index, swatch)| {
            let swatch = *swatch;
            let picker = cx.entity();
            div()
                .id(("document-color", index))
                .flex()
                .items_center()
                .justify_center()
                .size(metrics::HIT_TARGET)
                .rounded(radius::R2)
                .cursor_pointer()
                .hover(|style| style.bg(colors.surface_hover))
                .on_click(move |_, _, cx| picker.update(cx, |picker, cx| picker.choose(swatch, cx)))
                .child(Swatch::new(swatch.to_hsla()))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(metrics::SPACE_1)
                .child(
                    div()
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text_2)
                        .child("Document colors"),
                )
                .child(div().flex().flex_wrap().children(swatches)),
        )
    }
}

fn with_channel(color: Hsva, index: usize, value: f32) -> Hsva {
    match index {
        0..=2 => {
            let mut rgba = color.to_rgba8();
            rgba[index] = value.round().clamp(0., 255.) as u8;
            let next = Hsva::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
            // Greys have no hue of their own: keep the one shown.
            if next.s == 0. {
                Hsva { h: color.h, ..next }
            } else {
                next
            }
        }
        3..=5 => {
            let mut hsl = color.hsl();
            hsl[index - 3] = if index == 3 { value } else { value / 100. };
            color.with_hsl(hsl)
        }
        6 => Hsva { h: value, ..color },
        7 => Hsva {
            s: value / 100.,
            ..color
        },
        _ => Hsva {
            v: value / 100.,
            ..color
        },
    }
}

impl Render for ColorPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .w_full()
            .child(self.render_square(cx))
            .child(self.render_sliders(cx))
            .child(self.render_inputs(cx))
            .children(self.render_swatches(cx))
    }
}
