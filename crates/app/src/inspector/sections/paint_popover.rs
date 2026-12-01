//! The paint popover: what a paint's swatch opens. A type switch (solid,
//! four gradients, image), then the color picker for a solid paint, the
//! stop bar plus the picker for the chosen stop of a gradient, or the
//! scale mode and adjustments of an image. Every change edits the paint at
//! one position in each selected layer's list, as one gesture per drag.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{
    Color, Gradient, GradientKind, GradientStop, ImageFilters, ImageScaleMode, Paint, PaintKind,
};
use misketch_editor::{Targets, commands::FillSetImage};

use super::paints::{PaintList, swatch_color};
use crate::{
    components::{
        Button, IconButton, Select,
        color_picker::{ColorPicker, ColorPickerEvent, Hsva},
        gradient_stops::{GradientStops, Stop, StopEvent},
        select::SelectEvent,
        slider::{Slider, SliderEvent},
    },
    icons::Icon,
    inspector::{Edits, Write, color},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

const KINDS: [&str; 6] = ["Solid", "Linear", "Radial", "Angular", "Diamond", "Image"];
const GRADIENTS: [GradientKind; 4] = [
    GradientKind::Linear,
    GradientKind::Radial,
    GradientKind::Angular,
    GradientKind::Diamond,
];
const SCALE_MODES: [(ImageScaleMode, &str); 4] = [
    (ImageScaleMode::Fill, "Fill"),
    (ImageScaleMode::Fit, "Fit"),
    (ImageScaleMode::Crop, "Crop"),
    (ImageScaleMode::Tile, "Tile"),
];

type Filter = (&'static str, fn(&mut ImageFilters) -> &mut f64);

const FILTERS: [Filter; 7] = [
    ("Exposure", |filters| &mut filters.exposure),
    ("Contrast", |filters| &mut filters.contrast),
    ("Saturation", |filters| &mut filters.saturation),
    ("Temperature", |filters| &mut filters.temperature),
    ("Tint", |filters| &mut filters.tint),
    ("Highlights", |filters| &mut filters.highlights),
    ("Shadows", |filters| &mut filters.shadows),
];

fn kind_index(paint: &Paint) -> usize {
    match &paint.kind {
        PaintKind::Solid { .. } => 0,
        PaintKind::Gradient(gradient) => {
            1 + GRADIENTS
                .iter()
                .position(|kind| *kind == gradient.kind)
                .unwrap_or_default()
        }
        PaintKind::Image(_) => 5,
    }
}

/// The popover's content.
pub struct PaintPopover {
    list: PaintList,
    index: usize,
    edits: Edits,
    paint: Paint,
    chosen_stop: usize,
    kind: Entity<Select>,
    scale_mode: Entity<Select>,
    picker: Entity<ColorPicker>,
    _subscriptions: Vec<Subscription>,
}

impl PaintPopover {
    /// A popover editing paint `index` of `list`, now `paint`.
    pub fn new(
        list: PaintList,
        index: usize,
        paint: Paint,
        document_colors: Vec<Hsva>,
        edits: &Edits,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kind = cx.new(|cx| Select::new(KINDS, Some(kind_index(&paint)), cx));
        let scale_mode = cx.new(|cx| Select::new(SCALE_MODES.map(|(_, name)| name), Some(0), cx));
        let start = swatch_color(&paint).map_or(Hsva::from_rgba8(0, 0, 0, 255), color::to_hsva);
        let picker = cx.new(|cx| {
            let mut picker = ColorPicker::new(start, window, cx);
            picker.set_swatches(document_colors, cx);
            picker
        });
        let subscriptions = vec![
            cx.subscribe_in(&kind, window, |popover, _, event, _, cx| {
                let SelectEvent::Changed(choice) = event;
                popover.change_kind(*choice, cx);
            }),
            cx.subscribe_in(&scale_mode, window, |popover, _, event, _, cx| {
                let SelectEvent::Changed(choice) = event;
                let mode = SCALE_MODES[*choice].0;
                let write = popover.write(move |paint| {
                    if let PaintKind::Image(image) = &mut paint.kind {
                        image.mode = mode;
                    }
                });
                popover.edits.commit(write, cx);
            }),
            cx.subscribe_in(&picker, window, |popover, _, event, window, cx| {
                popover.on_color(event, window, cx)
            }),
        ];
        let mut popover = Self {
            list,
            index,
            edits: edits.clone(),
            paint: paint.clone(),
            chosen_stop: 0,
            kind,
            scale_mode,
            picker,
            _subscriptions: subscriptions,
        };
        popover.show(paint, cx);
        popover
    }

    /// Shows the paint as the file has it now.
    pub fn show(&mut self, paint: Paint, cx: &mut Context<Self>) {
        let index = kind_index(&paint);
        self.kind
            .update(cx, |select, cx| select.set_selected(Some(index), cx));
        if let PaintKind::Image(image) = &paint.kind {
            let mode = SCALE_MODES.iter().position(|(mode, _)| *mode == image.mode);
            self.scale_mode
                .update(cx, |select, cx| select.set_selected(mode, cx));
        }
        if let PaintKind::Gradient(gradient) = &paint.kind {
            self.chosen_stop = self.chosen_stop.min(gradient.stops.len().saturating_sub(1));
        }
        self.paint = paint;
        if let Some(color) = self.picked_color() {
            let color = color::to_hsva(color);
            self.picker
                .update(cx, |picker, cx| picker.set_color(color, cx));
        }
        cx.notify();
    }

    /// The color the picker edits: the solid color or the chosen stop's.
    fn picked_color(&self) -> Option<Color> {
        match &self.paint.kind {
            PaintKind::Solid { color } => Some(*color),
            PaintKind::Gradient(gradient) => {
                gradient.stops.get(self.chosen_stop).map(|stop| stop.color)
            }
            PaintKind::Image(_) => None,
        }
    }

    /// Changes this paint in each selected layer's list.
    fn write(&self, change: impl Fn(&mut Paint) + 'static) -> Write {
        let index = self.index;
        self.list.write(move |paints| {
            if let Some(paint) = paints.get_mut(index) {
                change(paint);
            }
        })
    }

    fn color_write(&self, picked: Hsva) -> Write {
        let picked = color::to_color(picked);
        let stop = self.chosen_stop;
        self.write(move |paint| match &mut paint.kind {
            PaintKind::Solid { color } => *color = picked,
            PaintKind::Gradient(gradient) => {
                if let Some(chosen) = gradient.stops.get_mut(stop) {
                    chosen.color = picked;
                }
            }
            PaintKind::Image(_) => {}
        })
    }

    fn on_color(&mut self, event: &ColorPickerEvent, window: &mut Window, cx: &mut Context<Self>) {
        match *event {
            ColorPickerEvent::Preview(color) => {
                self.edits.preview(self.color_write(color), window, cx)
            }
            ColorPickerEvent::Commit(color) => self.edits.commit(self.color_write(color), cx),
            ColorPickerEvent::Cancel => self.edits.cancel(cx),
            ColorPickerEvent::Eyedropper => self.edits.pick_color_into(&self.picker, window),
        }
    }

    /// Has the host ask for an image file and make it this fill
    /// (`fill.set_image`). Strokes take no images, as in Figma.
    fn pick_image(&self, cx: &mut Context<Self>) {
        if self.list != PaintList::Fills {
            return;
        }
        let write = Write::command(FillSetImage {
            layers: Targets::selection(),
            index: Some(self.index),
            asset: None,
            scale_mode: None,
        });
        self.edits.commit(write, cx);
    }

    fn change_kind(&mut self, choice: usize, cx: &mut Context<Self>) {
        if choice == 5 {
            self.pick_image(cx);
            return;
        }
        let base = swatch_color(&self.paint).unwrap_or(Color::BLACK);
        let write = self.write(move |paint| {
            paint.kind = match choice {
                0 => PaintKind::Solid {
                    color: swatch_color(paint).unwrap_or(base),
                },
                _ => {
                    let kind = GRADIENTS[choice - 1];
                    match &paint.kind {
                        PaintKind::Gradient(gradient) => PaintKind::Gradient(Gradient {
                            kind,
                            ..gradient.clone()
                        }),
                        _ => PaintKind::Gradient(default_gradient(kind, base)),
                    }
                }
            };
        });
        self.edits.commit(write, cx);
    }

    fn on_stop(&mut self, event: &StopEvent, window: &mut Window, cx: &mut Context<Self>) {
        match *event {
            StopEvent::Chosen(index) => {
                self.chosen_stop = index;
                if let Some(color) = self.picked_color() {
                    let color = color::to_hsva(color);
                    self.picker
                        .update(cx, |picker, cx| picker.set_color(color, cx));
                }
                cx.notify();
            }
            StopEvent::Moved { index, position } => {
                let write = self.write(move |paint| {
                    if let PaintKind::Gradient(gradient) = &mut paint.kind
                        && let Some(stop) = gradient.stops.get_mut(index)
                    {
                        stop.position = f64::from(position);
                    }
                });
                self.edits.preview(write, window, cx);
            }
            StopEvent::Released => {
                self.edits.finish(cx);
                // Stops are kept ordered by position once the drag ends.
                let chosen = self.chosen_stop;
                let position = match &self.paint.kind {
                    PaintKind::Gradient(gradient) => {
                        gradient.stops.get(chosen).map(|stop| stop.position)
                    }
                    _ => None,
                };
                let write = self.write(|paint| {
                    if let PaintKind::Gradient(gradient) = &mut paint.kind {
                        gradient
                            .stops
                            .sort_by(|a, b| a.position.total_cmp(&b.position));
                    }
                });
                self.edits.commit(write, cx);
                if let (Some(position), PaintKind::Gradient(gradient)) =
                    (position, &self.paint.kind)
                {
                    self.chosen_stop = gradient
                        .stops
                        .iter()
                        .filter(|stop| stop.position < position)
                        .count();
                }
            }
            StopEvent::Cancelled => self.edits.cancel(cx),
            StopEvent::Added(position) => {
                let position = f64::from(position);
                let added = match &self.paint.kind {
                    PaintKind::Gradient(gradient) => gradient
                        .stops
                        .iter()
                        .filter(|stop| stop.position < position)
                        .count(),
                    _ => return,
                };
                let write = self.write(move |paint| {
                    if let PaintKind::Gradient(gradient) = &mut paint.kind {
                        let color = color_at(&gradient.stops, position);
                        let at = added.min(gradient.stops.len());
                        gradient.stops.insert(at, GradientStop { position, color });
                    }
                });
                self.edits.commit(write, cx);
                self.chosen_stop = added;
                cx.notify();
            }
        }
    }

    fn remove_stop(&mut self, cx: &mut Context<Self>) {
        let chosen = self.chosen_stop;
        let write = self.write(move |paint| {
            if let PaintKind::Gradient(gradient) = &mut paint.kind
                && gradient.stops.len() > 2
                && chosen < gradient.stops.len()
            {
                gradient.stops.remove(chosen);
            }
        });
        self.edits.commit(write, cx);
        self.chosen_stop = chosen.saturating_sub(1);
    }

    fn on_filter(
        &mut self,
        filter: fn(&mut ImageFilters) -> &mut f64,
        event: &SliderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            SliderEvent::Moved { value, .. } => {
                let amount = f64::from(value) * 2. - 1.;
                let write = self.write(move |paint| {
                    if let PaintKind::Image(image) = &mut paint.kind {
                        *filter(&mut image.filters) = amount;
                    }
                });
                self.edits.preview(write, window, cx);
            }
            SliderEvent::Released => self.edits.finish(cx),
            SliderEvent::Cancelled => self.edits.cancel(cx),
        }
    }

    fn render_gradient(&self, gradient: &Gradient, cx: &mut Context<Self>) -> impl IntoElement {
        let stops = gradient
            .stops
            .iter()
            .map(|stop| Stop {
                position: stop.position as f32,
                color: color::to_hsla(stop.color),
            })
            .collect();
        let popover = cx.entity();
        let can_remove = gradient.stops.len() > 2;
        div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .child(div().flex_1().child(
                GradientStops::new("gradient-stops", stops, Some(self.chosen_stop)).on_event(
                    move |event, window, cx| {
                        popover.update(cx, |popover, cx| popover.on_stop(event, window, cx))
                    },
                ),
            ))
            .child(
                IconButton::new("remove-stop", Icon::Minus, "Remove stop")
                    .disabled(!can_remove)
                    .on_click(cx.listener(|popover, _, _, cx| popover.remove_stop(cx))),
            )
    }

    fn render_image(&self, filters: ImageFilters, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let sliders = FILTERS.iter().map(|(name, field)| {
            let field = *field;
            let mut current = filters;
            let value = (*field(&mut current) as f32 + 1.) / 2.;
            let popover = cx.entity();
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .w(metrics::COLOR_ALPHA_FIELD + metrics::SPACE_3)
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text_2)
                        .child(*name),
                )
                .child(div().flex_1().child(
                    Slider::new(SharedString::from(*name), value).on_event(
                        move |event, window, cx| {
                            popover.update(cx, |popover, cx| {
                                popover.on_filter(field, event, window, cx)
                            })
                        },
                    ),
                ))
        });
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_2)
            .child(self.scale_mode.clone())
            .children(sliders)
            .child(
                Button::new("choose-image", "Choose image")
                    .on_click(cx.listener(|popover, _, _, cx| popover.pick_image(cx))),
            )
    }
}

/// A new gradient from `color` to transparent, left to right.
fn default_gradient(kind: GradientKind, color: Color) -> Gradient {
    Gradient {
        kind,
        stops: vec![
            GradientStop {
                position: 0.,
                color,
            },
            GradientStop {
                position: 1.,
                color: color.with_alpha(0),
            },
        ],
        start: [0., 0.5],
        end: [1., 0.5],
        aspect: 1.,
    }
}

/// The color of the stop nearest `position`, for a new stop placed there.
fn color_at(stops: &[GradientStop], position: f64) -> Color {
    stops
        .iter()
        .min_by(|a, b| {
            (a.position - position)
                .abs()
                .total_cmp(&(b.position - position).abs())
        })
        .map_or(Color::BLACK, |stop| stop.color)
}

impl Render for PaintPopover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.paint.kind.clone() {
            PaintKind::Solid { .. } => self.picker.clone().into_any_element(),
            PaintKind::Gradient(gradient) => div()
                .flex()
                .flex_col()
                .gap(metrics::SPACE_3)
                .child(self.render_gradient(&gradient, cx))
                .child(self.picker.clone())
                .into_any_element(),
            PaintKind::Image(image) => self.render_image(image.filters, cx).into_any_element(),
        };
        div()
            .id("paint-popover")
            .w(metrics::INSPECTOR_POPOVER_WIDTH)
            .p(metrics::SPACE_3)
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .child(self.kind.clone())
            .child(body)
    }
}
