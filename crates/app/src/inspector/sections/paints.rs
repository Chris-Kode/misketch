//! A paint list (fills or strokes), shared by the Fill and Stroke sections:
//! one row per paint, top paint first, each with a swatch that opens the
//! paint popover, a hex value, opacity, show/hide and remove; rows reorder
//! by dragging their swatch. When the selected layers' lists differ the
//! list reads "Mixed" and adding a paint replaces them all.

use gpui::{
    AnyElement, Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*,
};
use misketch_core::{BoundProperty, Color, Node, NodeKind, Paint, PaintKind};
use misketch_editor::{
    PaintInput, Properties, Targets,
    commands::{FillMove, StrokeMove},
};

use super::{Controls, paint_popover::PaintPopover, side_popover};
use crate::{
    components::{IconButton, Swatch, checkerboard::checkerboard},
    icons::Icon,
    inspector::{
        Edits, Inspection, Selection, Shared, Write,
        bind::{NumberControl, Property, TextControl, Toggle},
        color,
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// Which paint list of a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintList {
    /// Fills (text color for text).
    Fills,
    /// Stroke paints.
    Strokes,
}

impl PaintList {
    /// The node field the list is stored in.
    pub fn fields(self) -> &'static [&'static str] {
        match self {
            PaintList::Fills => &["fills"],
            PaintList::Strokes => &["strokes"],
        }
    }

    /// The layer's paints, if the layer can have this kind of paint.
    pub fn of(self, node: &Node) -> Option<&Vec<Paint>> {
        let applies = match self {
            PaintList::Fills => !matches!(
                node.kind,
                NodeKind::Group | NodeKind::Line | NodeKind::Slice
            ),
            PaintList::Strokes => !matches!(node.kind, NodeKind::Group | NodeKind::Slice),
        };
        applies.then_some(match self {
            PaintList::Fills => &node.fills,
            PaintList::Strokes => &node.strokes,
        })
    }

    /// What to set on a layer to give it `paints`.
    pub fn properties(self, paints: Vec<Paint>) -> Properties {
        let paints = Some(paints.into_iter().map(PaintInput).collect());
        match self {
            PaintList::Fills => Properties {
                fills: paints,
                ..Properties::default()
            },
            PaintList::Strokes => Properties {
                strokes: paints,
                ..Properties::default()
            },
        }
    }

    /// Changes each selected layer's own list with `change`.
    pub fn write(self, change: impl Fn(&mut Vec<Paint>) + 'static) -> Write {
        Write::layers(move |node| {
            let mut paints = self.of(node)?.clone();
            change(&mut paints);
            Some(self.properties(paints))
        })
    }

    /// Moves the paint at `from` to `to` (`fill.move`, `stroke.move`).
    pub fn reorder(self, from: usize, to: usize) -> Write {
        let layers = Targets::selection();
        match self {
            PaintList::Fills => Write::command(FillMove { layers, from, to }),
            PaintList::Strokes => Write::command(StrokeMove { layers, from, to }),
        }
    }

    /// How the color of the paint at `index` is bound to a variable.
    pub fn color_binding(self, index: usize) -> BoundProperty {
        match self {
            PaintList::Fills => BoundProperty::FillColor { paint: index },
            PaintList::Strokes => BoundProperty::StrokeColor { paint: index },
        }
    }

    /// A property of the paint at `index` (counted from the bottom).
    pub fn paint<T: Clone + PartialEq + 'static>(
        self,
        index: usize,
        read: impl Fn(&Paint) -> Option<T> + 'static,
        write: impl Fn(&mut Paint, &T) + 'static,
    ) -> Property<T> {
        Property::new(
            self.fields(),
            move |node| read(self.of(node)?.get(index)?),
            move |node, value| {
                let mut paints = self.of(node)?.clone();
                write(paints.get_mut(index)?, value);
                Some(self.properties(paints))
            },
        )
    }
}

/// The color a swatch shows for a paint: its color, a gradient's first
/// stop, or nothing for images.
pub fn swatch_color(paint: &Paint) -> Option<Color> {
    match &paint.kind {
        PaintKind::Solid { color } => Some(*color),
        PaintKind::Gradient(gradient) => gradient.stops.first().map(|stop| stop.color),
        PaintKind::Image(_) => None,
    }
}

/// A short name for a paint that has no hex value.
fn kind_name(paint: &Paint) -> &'static str {
    match &paint.kind {
        PaintKind::Solid { .. } => "Solid",
        PaintKind::Gradient(gradient) => match gradient.kind {
            misketch_core::GradientKind::Linear => "Linear",
            misketch_core::GradientKind::Radial => "Radial",
            misketch_core::GradientKind::Angular => "Angular",
            misketch_core::GradientKind::Diamond => "Diamond",
        },
        PaintKind::Image(_) => "Image",
    }
}

/// The paint a new row starts with: black for strokes, light grey for fills
/// (Figma's defaults).
fn new_paint(list: PaintList) -> Paint {
    match list {
        PaintList::Fills => Paint::solid(Color::rgb(0xD9, 0xD9, 0xD9)),
        PaintList::Strokes => Paint::solid(Color::BLACK),
    }
}

struct PaintRow {
    visible: Toggle,
    hex: TextControl,
    opacity: NumberControl,
}

enum Listed {
    Hidden,
    Mixed,
    Paints(Vec<Paint>),
}

struct OpenPopover {
    index: usize,
    popover: Entity<PaintPopover>,
}

/// The value a reorder drag carries: the list and the row it started on.
#[derive(Clone, Copy)]
struct DraggedPaint {
    list: PaintList,
    index: usize,
    color: Option<Color>,
}

/// What follows the pointer while a paint is dragged: its swatch.
struct DragGhost(Option<Color>);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        div()
            .size(metrics::HIT_TARGET)
            .flex()
            .items_center()
            .justify_center()
            .floating(Theme::of(cx))
            .rounded(radius::R2)
            .child(Swatch::new(
                self.0.map_or(colors.surface_active, color::to_hsla),
            ))
    }
}

/// The rows of one paint list in a section. The section owns it and
/// forwards `show` and `render`; `slot` finds it inside the section.
pub struct PaintsEditor<V: 'static> {
    list: PaintList,
    edits: Edits,
    listed: Listed,
    rows: Vec<PaintRow>,
    open: Option<OpenPopover>,
    selection: Option<Selection>,
    slot: fn(&mut V) -> &mut PaintsEditor<V>,
    _subscriptions: Vec<Subscription>,
}

impl<V: 'static> PaintsEditor<V> {
    /// An editor of `list`; `slot` finds it in the owning section.
    pub fn new(list: PaintList, edits: &Edits, slot: fn(&mut V) -> &mut PaintsEditor<V>) -> Self {
        Self {
            list,
            edits: edits.clone(),
            listed: Listed::Hidden,
            rows: Vec::new(),
            open: None,
            selection: None,
            slot,
            _subscriptions: Vec::new(),
        }
    }

    /// Opens or closes the paint popover, and tells the canvas which fill
    /// is being edited so it can show that gradient's handles.
    fn set_open(&mut self, open: Option<OpenPopover>, window: &mut Window) {
        let editing = open.as_ref().and_then(|open| {
            let layer = self.selection.as_ref()?.nodes().first()?.id();
            (self.list == PaintList::Fills).then_some((layer, open.index))
        });
        self.open = open;
        if editing != self.edits.editing_paint() {
            self.edits.set_editing_paint(editing);
            // The panel announces the change when it next draws.
            window.refresh();
        }
    }

    /// Whether the list has paints (Stroke shows its settings only then).
    pub fn has_paints(&self) -> bool {
        match &self.listed {
            Listed::Paints(paints) => !paints.is_empty(),
            Listed::Mixed => true,
            Listed::Hidden => false,
        }
    }

    /// Brings the rows up to date. Returns whether the list applies.
    pub fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        let list = self.list;
        self.listed = match inspection.selection.common(|node| list.of(node).cloned()) {
            None => Listed::Hidden,
            Some(Shared::Mixed) => Listed::Mixed,
            Some(Shared::Same(paints)) => Listed::Paints(paints),
        };
        let count = match &self.listed {
            Listed::Paints(paints) => paints.len(),
            _ => 0,
        };
        while self.rows.len() < count {
            let index = self.rows.len();
            let row = self.new_row(index, window, cx);
            self.rows.push(row);
        }
        self.rows.truncate(count);
        self.selection = Some(inspection.selection.clone());
        for row in &mut self.rows {
            row.visible.show(inspection);
            row.hex.show(inspection, window, cx);
            row.opacity.show(inspection, window, cx);
        }
        if let Some(open) = &self.open {
            match &self.listed {
                Listed::Paints(paints) if open.index < paints.len() => {
                    let paint = paints[open.index].clone();
                    open.popover
                        .update(cx, |popover, cx| popover.show(paint, cx));
                }
                _ => self.set_open(None, window),
            }
        }
        !matches!(self.listed, Listed::Hidden)
    }

    fn new_row(&self, index: usize, window: &mut Window, cx: &mut Context<V>) -> PaintRow {
        let list = self.list;
        let visible = Toggle::swapping(
            Icon::Visible,
            Icon::Hidden,
            "Show/hide paint",
            list.paint(
                index,
                |paint| Some(paint.visible),
                |paint, visible| paint.visible = *visible,
            ),
            &self.edits,
        );
        let mut controls = Controls::new(&self.edits, window, cx);
        let hex = controls.text(
            "#",
            list.paint(
                index,
                |paint| match &paint.kind {
                    PaintKind::Solid { color } => Some(SharedString::from(color::hex(*color))),
                    _ => None,
                },
                |paint, text| {
                    if let PaintKind::Solid { color } = &mut paint.kind
                        && let Some(parsed) = color::parse_hex(text, *color)
                    {
                        *color = parsed;
                    }
                },
            )
            .bindable(list.color_binding(index)),
        );
        let opacity = controls.number_in(
            "",
            "%",
            (0., 100.),
            list.paint(
                index,
                |paint| Some(effective_opacity(paint) * 100.),
                |paint, percent| set_effective_opacity(paint, percent / 100.),
            ),
        );
        PaintRow {
            visible,
            hex,
            opacity,
        }
    }

    /// The "Add" button for the section's title row.
    pub fn add_button(&self) -> IconButton {
        let list = self.list;
        let edits = self.edits.clone();
        let replace = matches!(self.listed, Listed::Mixed);
        let name = match list {
            PaintList::Fills => "Add fill",
            PaintList::Strokes => "Add stroke",
        };
        IconButton::new(SharedString::from(name), Icon::Plus, name).on_click(move |_, _, cx| {
            let paint = new_paint(list);
            let write = if replace {
                list.write(move |paints| *paints = vec![paint.clone()])
            } else {
                list.write(move |paints| paints.push(paint.clone()))
            };
            edits.commit(write, cx);
        })
    }

    fn toggle_popover(&mut self, index: usize, window: &mut Window, cx: &mut Context<V>) {
        if self.open.as_ref().is_some_and(|open| open.index == index) {
            self.set_open(None, window);
            cx.notify();
            return;
        }
        let Listed::Paints(paints) = &self.listed else {
            return;
        };
        let Some(paint) = paints.get(index).cloned() else {
            return;
        };
        let list = self.list;
        let edits = self.edits.clone();
        // The page's colors are gathered once, when the picker opens: a
        // page can be large and a drag refreshes every frame.
        let colors = self
            .selection
            .as_ref()
            .map(document_colors)
            .unwrap_or_default();
        let popover =
            cx.new(|cx| PaintPopover::new(list, index, paint, colors, &edits, window, cx));
        self.set_open(Some(OpenPopover { index, popover }), window);
        cx.notify();
    }

    /// The rows, top paint first.
    pub fn render(&self, window: &mut Window, cx: &mut Context<V>) -> AnyElement {
        let colors = *Theme::of(cx).colors();
        let paints = match &self.listed {
            Listed::Hidden => return div().into_any_element(),
            Listed::Mixed => {
                return div()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text_2)
                    .child("Mixed. Add one to replace them all.")
                    .into_any_element();
            }
            Listed::Paints(paints) => paints,
        };
        let rows = paints
            .iter()
            .enumerate()
            .rev()
            .zip(self.rows.iter().rev())
            .map(|((index, paint), row)| self.render_row(index, paint, row, window, cx));
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .children(rows)
            .into_any_element()
    }

    fn render_row(
        &self,
        index: usize,
        paint: &Paint,
        row: &PaintRow,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let list = self.list;
        let slot = self.slot;
        let swatch_color = swatch_color(paint);
        let open = self.open.as_ref().filter(|open| open.index == index);
        let translucent = paint.opacity < 1. || swatch_color.is_some_and(|color| color.a < 255);
        let swatch = div()
            .id(("paint-swatch", index))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(metrics::HIT_TARGET)
            .rounded(radius::R2)
            .cursor_pointer()
            .hover(|style| style.bg(colors.surface_hover))
            .when(open.is_some(), |this| this.bg(colors.surface_active))
            .on_click(cx.listener(move |section, _, window, cx| {
                slot(section).toggle_popover(index, window, cx)
            }))
            .on_drag(
                DraggedPaint {
                    list,
                    index,
                    color: swatch_color,
                },
                |dragged, _, _, cx| cx.new(|_| DragGhost(dragged.color)),
            )
            .child(
                div()
                    .relative()
                    .size(metrics::SWATCH)
                    .rounded(radius::R1)
                    .overflow_hidden()
                    .when(translucent, |this| this.child(checkerboard(cx)))
                    .child(match swatch_color {
                        Some(color) => Swatch::new(color::to_hsla(color)).into_any_element(),
                        None => Icon::Image
                            .element()
                            .size(metrics::SWATCH)
                            .into_any_element(),
                    }),
            );
        let value = if matches!(paint.kind, PaintKind::Solid { .. }) {
            div()
                .flex_1()
                .min_w_0()
                .child(row.hex.field())
                .into_any_element()
        } else {
            div()
                .id(("paint-kind", index))
                .flex_1()
                .min_w_0()
                .h(metrics::CONTROL_HEIGHT)
                .flex()
                .items_center()
                .px(metrics::SPACE_2)
                .rounded(radius::R2)
                .bg(colors.surface_raised)
                .border_1()
                .border_color(colors.rule)
                .type_style(TypeStyle::Ui)
                .text_color(colors.text)
                .cursor_pointer()
                .on_click(cx.listener(move |section, _, window, cx| {
                    slot(section).toggle_popover(index, window, cx)
                }))
                .child(kind_name(paint))
                .into_any_element()
        };
        let edits = self.edits.clone();
        let remove = IconButton::new(("remove-paint", index), Icon::Minus, "Remove").on_click(
            move |_, _, cx| {
                edits.commit(
                    list.write(move |paints| {
                        if index < paints.len() {
                            paints.remove(index);
                        }
                    }),
                    cx,
                )
            },
        );
        let drop_edits = self.edits.clone();
        let popover = open.map(|open| {
            side_popover(
                ("paint-popover", index),
                open.popover.clone(),
                cx.listener(move |section, _, window, cx| {
                    slot(section).set_open(None, window);
                    cx.notify();
                }),
                window,
                cx,
            )
        });
        div()
            .id(("paint-row", index))
            .relative()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .rounded(radius::R2)
            .drag_over::<DraggedPaint>(move |style, dragged, _, _| {
                if dragged.list == list && dragged.index != index {
                    style.bg(colors.accent_wash)
                } else {
                    style
                }
            })
            .on_drop(move |dragged: &DraggedPaint, _, cx| {
                if dragged.list != list || dragged.index == index {
                    return;
                }
                drop_edits.commit(list.reorder(dragged.index, index), cx);
            })
            .child(swatch)
            .child(value)
            .child(
                div()
                    .w(metrics::COLOR_ALPHA_FIELD)
                    .flex_none()
                    .child(row.opacity.field()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .child(row.visible.element(("paint-visible", index)))
                    .child(remove),
            )
            .children(popover)
            .into_any_element()
    }
}

/// The solid colors in use on the inspected page, for the picker.
fn document_colors(selection: &Selection) -> Vec<crate::components::color_picker::Hsva> {
    let Some(page) = selection.page() else {
        return Vec::new();
    };
    color::document_colors(selection.document(), page.id(), DOCUMENT_COLORS)
        .into_iter()
        .map(color::to_hsva)
        .collect()
}

/// How many document colors the picker offers (two rows of swatches).
const DOCUMENT_COLORS: usize = 18;

/// How opaque a paint draws, from 0 to 1: its opacity times, for a solid
/// paint, its color's alpha. The row shows the two as one number.
fn effective_opacity(paint: &Paint) -> f64 {
    match &paint.kind {
        // Alpha comes in 255 steps; whole percents keep the number readable.
        PaintKind::Solid { color } => {
            paint.opacity * (f64::from(color.a) / 255. * 100.).round() / 100.
        }
        _ => paint.opacity,
    }
}

/// Makes a paint draw at `opacity` (0 to 1), moving a solid color's alpha
/// into the paint's opacity so the number shown is the number stored.
fn set_effective_opacity(paint: &mut Paint, opacity: f64) {
    if let PaintKind::Solid { color } = &mut paint.kind {
        color.a = 255;
    }
    paint.opacity = opacity.clamp(0., 1.);
}
