//! Local styles, shown with nothing selected: the file's styles by kind
//! (color, text, effect, grid), each renamed in place and deleted from its
//! row; a color style's swatch opens the color picker to change its value,
//! which every layer using it follows.

use gpui::{Context, Entity, Hsla, IntoElement, Subscription, Window, div, prelude::*};
use misketch_core::{Color, PaintKind, StyleId, StyleKind, StyleValue};
use misketch_editor::commands::{StyleDelete, StyleUpdate};

use super::{side_popover, style_slot::style_swatch};
use crate::{
    components::{
        Field, FieldEvent, IconButton, PanelSection, Swatch,
        color_picker::{ColorPicker, ColorPickerEvent},
        field::FieldChange,
    },
    icons::Icon,
    inspector::{Edits, Inspection, Section, Write, color},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

const KINDS: [(StyleKind, &str); 4] = [
    (StyleKind::Paint, "Color styles"),
    (StyleKind::Text, "Text styles"),
    (StyleKind::Effect, "Effect styles"),
    (StyleKind::Grid, "Grid styles"),
];

/// The paint style's value with its top solid color replaced by `color`.
fn recolored(value: &StyleValue, color: Color) -> Option<StyleValue> {
    let StyleValue::Paint { paints } = value else {
        return None;
    };
    let mut paints = paints.clone();
    let solid = paints
        .iter_mut()
        .rev()
        .find_map(|paint| match &mut paint.kind {
            PaintKind::Solid { color } => Some(color),
            _ => None,
        })?;
    *solid = color;
    Some(StyleValue::Paint { paints })
}

/// Sets the color of the paint style `style` as it was when the gesture
/// began (so a drag in the picker always starts from the same value).
fn recolor(style: StyleId, color: Color) -> Write {
    Write::steps(move |start, session, cx| {
        let Some(value) = start
            .document()
            .library()
            .style(style)
            .and_then(|current| recolored(&current.value, color))
        else {
            return;
        };
        let _ = session.run(
            StyleUpdate {
                style,
                name: None,
                description: None,
                value: Some(value),
            },
            cx,
        );
    })
}

struct StyleRow {
    id: StyleId,
    kind: StyleKind,
    swatch: Option<Hsla>,
    name: Entity<Field>,
    _events: Subscription,
}

/// The file's styles.
pub struct LocalStylesSection {
    edits: Edits,
    rows: Vec<StyleRow>,
    picker: Option<(StyleId, Entity<ColorPicker>, Subscription)>,
}

impl Section for LocalStylesSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            rows: Vec::new(),
            picker: None,
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = &inspection.selection;
        if !selection.is_empty() {
            self.picker = None;
            return false;
        }
        let styles = selection.document().library().styles();
        let ids: Vec<StyleId> = styles.iter().map(|(id, _)| *id).collect();
        if ids != self.rows.iter().map(|row| row.id).collect::<Vec<_>>() {
            self.rows = styles
                .iter()
                .map(|(id, style)| self.new_row(*id, style.value.kind(), window, cx))
                .collect();
        }
        for (row, (_, style)) in self.rows.iter_mut().zip(&styles) {
            row.swatch = style_swatch(&style.value);
            let name = style.name.clone();
            row.name.update(cx, |field, cx| {
                if field.typed(cx) != name {
                    field.set_text(name, cx)
                }
            });
        }
        if let Some((id, picker, _)) = &self.picker {
            match styles.iter().find(|(candidate, _)| candidate == id) {
                Some((_, style)) => {
                    if let StyleValue::Paint { paints } = &style.value
                        && let Some(PaintKind::Solid { color }) =
                            paints.last().map(|paint| &paint.kind)
                    {
                        let color = color::to_hsva(*color);
                        picker.update(cx, |picker, cx| picker.set_color(color, cx));
                    }
                }
                None => self.picker = None,
            }
        }
        cx.notify();
        !self.rows.is_empty()
    }
}

impl LocalStylesSection {
    fn new_row(
        &self,
        id: StyleId,
        kind: StyleKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> StyleRow {
        let name = cx.new(|cx| Field::text("", "", window, cx));
        let edits = self.edits.clone();
        let events = cx.subscribe_in(&name, window, move |_, _, event, _, cx| {
            if let FieldEvent::Commit(FieldChange::Text(text)) = event {
                let write = Write::command(StyleUpdate {
                    style: id,
                    name: Some(text.to_string()),
                    description: None,
                    value: None,
                });
                edits.commit(write, cx);
            }
        });
        StyleRow {
            id,
            kind,
            swatch: None,
            name,
            _events: events,
        }
    }

    fn toggle_picker(
        &mut self,
        id: StyleId,
        start: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.as_ref().is_some_and(|(open, _, _)| *open == id) {
            self.picker = None;
            cx.notify();
            return;
        }
        let rgba = gpui::Rgba::from(start);
        let byte = |channel: f32| (channel * 255.).round() as u8;
        let start = crate::components::color_picker::Hsva::from_rgba8(
            byte(rgba.r),
            byte(rgba.g),
            byte(rgba.b),
            byte(rgba.a),
        );
        let picker = cx.new(|cx| ColorPicker::new(start, window, cx));
        let edits = self.edits.clone();
        let events =
            cx.subscribe_in(
                &picker,
                window,
                move |_, picker, event, window, cx| match *event {
                    ColorPickerEvent::Preview(picked) => {
                        edits.preview(recolor(id, color::to_color(picked)), window, cx)
                    }
                    ColorPickerEvent::Commit(picked) => {
                        edits.commit(recolor(id, color::to_color(picked)), cx)
                    }
                    ColorPickerEvent::Cancel => edits.cancel(cx),
                    ColorPickerEvent::Eyedropper => edits.pick_color_into(picker, window),
                },
            );
        self.picker = Some((id, picker, events));
        cx.notify();
    }

    fn render_row(
        &self,
        row: &StyleRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let id = row.id;
        let edits = self.edits.clone();
        let leading = match (row.kind, row.swatch) {
            (StyleKind::Paint, Some(color)) => div()
                .id(("style-swatch", id.0 as usize))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(metrics::HIT_TARGET)
                .rounded(radius::R2)
                .cursor_pointer()
                .hover(|style| style.bg(colors.surface_hover))
                .on_click(cx.listener(move |section, _, window, cx| {
                    section.toggle_picker(id, color, window, cx)
                }))
                .child(Swatch::new(color))
                .into_any_element(),
            (kind, _) => div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(metrics::HIT_TARGET)
                .text_color(colors.text_2)
                .child(match kind {
                    StyleKind::Text => Icon::Text.element(),
                    StyleKind::Effect => Icon::Effects.element(),
                    StyleKind::Grid => Icon::Grid.element(),
                    StyleKind::Paint => Icon::Image.element(),
                })
                .into_any_element(),
        };
        let popover =
            self.picker
                .as_ref()
                .filter(|(open, _, _)| *open == id)
                .map(|(_, picker, _)| {
                    side_popover(
                        ("style-color", id.0 as usize),
                        div()
                            .w(metrics::INSPECTOR_POPOVER_WIDTH)
                            .p(metrics::SPACE_3)
                            .child(picker.clone()),
                        cx.listener(|section, _, _, cx| {
                            section.picker = None;
                            cx.notify();
                        }),
                        window,
                        cx,
                    )
                });
        div()
            .relative()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .child(leading)
            .child(div().flex_1().min_w_0().child(row.name.clone()))
            .child(
                IconButton::new(("delete-style", id.0 as usize), Icon::Minus, "Delete style")
                    .on_click(move |_, _, cx| {
                        edits.commit(Write::command(StyleDelete { style: id }), cx)
                    }),
            )
            .children(popover)
    }
}

impl Render for LocalStylesSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let mut section = PanelSection::new("Local styles");
        for (kind, title) in KINDS {
            let rows: Vec<_> = self
                .rows
                .iter()
                .filter(|row| row.kind == kind)
                .map(|row| self.render_row(row, window, cx).into_any_element())
                .collect();
            if rows.is_empty() {
                continue;
            }
            section = section.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(metrics::SPACE_1)
                    .child(
                        div()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(title),
                    )
                    .children(rows),
            );
        }
        section
    }
}
