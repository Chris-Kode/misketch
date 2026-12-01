//! Page: with nothing selected, the page's own properties (its canvas
//! color, with the same picker as paints). Local styles and variables will
//! be listed here as sections of their own.

use gpui::{Context, Entity, IntoElement, Subscription, Window, div, prelude::*};
use misketch_core::{Color, PaintKind};
use misketch_editor::commands::PageSetBackground;

use super::side_popover;
use crate::{
    components::{
        Button, ButtonKind, Field, FieldEvent, PanelSection, Swatch,
        color_picker::{ColorPicker, ColorPickerEvent},
        field::FieldChange,
    },
    inspector::{Edits, Inspection, Section, Write, color},
    theme::{Theme, metrics, radius},
};

fn background_write(color: Color) -> Write {
    Write::command(PageSetBackground {
        page: None,
        color: Some(color),
    })
}

/// The page's canvas color.
pub struct PageSection {
    edits: Edits,
    background: Option<Color>,
    /// Whether the field shows `background` yet.
    shown: bool,
    hex: Entity<Field>,
    picker: Option<(Entity<ColorPicker>, Subscription)>,
    _hex_events: Subscription,
}

impl Section for PageSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hex = cx.new(|cx| Field::text("#", "", window, cx).mono());
        let hex_events = cx.subscribe_in(&hex, window, |section: &mut Self, _, event, _, cx| {
            if let FieldEvent::Commit(FieldChange::Text(text)) = event {
                let current = section.background.unwrap_or(Color::WHITE);
                if let Some(parsed) = color::parse_hex(text, current) {
                    section.edits.commit(background_write(parsed), cx);
                }
            }
        });
        Self {
            edits: edits.clone(),
            background: None,
            shown: false,
            hex,
            picker: None,
            _hex_events: hex_events,
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = &inspection.selection;
        if !selection.is_empty() {
            self.picker = None;
            return false;
        }
        let background = selection.page().and_then(|page| {
            page.fills.iter().find_map(|paint| match paint.kind {
                PaintKind::Solid { color } => Some(color),
                _ => None,
            })
        });
        if background != self.background || !self.shown {
            self.background = background;
            self.shown = true;
            // A page without a color of its own is painted with the theme's
            // `--canvas`, so that is its value.
            let canvas = color::from_hsla(Theme::of(cx).colors().canvas);
            let text = color::hex(background.unwrap_or(canvas));
            self.hex.update(cx, |field, cx| field.set_text(text, cx));
            if let (Some(color), Some((picker, _))) = (background, &self.picker) {
                picker.update(cx, |picker, cx| picker.set_color(color::to_hsva(color), cx));
            }
            cx.notify();
        }
        true
    }
}

impl PageSection {
    fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            cx.notify();
            return;
        }
        let canvas = color::from_hsla(Theme::of(cx).colors().canvas);
        let start = color::to_hsva(self.background.unwrap_or(canvas));
        let picker = cx.new(|cx| ColorPicker::new(start, window, cx));
        let edits = self.edits.clone();
        let events =
            cx.subscribe_in(
                &picker,
                window,
                move |_, picker, event, window, cx| match *event {
                    ColorPickerEvent::Preview(picked) => {
                        edits.preview(background_write(color::to_color(picked)), window, cx)
                    }
                    ColorPickerEvent::Commit(picked) => {
                        edits.commit(background_write(color::to_color(picked)), cx)
                    }
                    ColorPickerEvent::Cancel => edits.cancel(cx),
                    ColorPickerEvent::Eyedropper => edits.pick_color_into(picker, window),
                },
            );
        self.picker = Some((picker, events));
        cx.notify();
    }
}

impl Render for PageSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let swatch = self.background.map_or(colors.canvas, color::to_hsla);
        let popover = self.picker.as_ref().map(|(picker, _)| {
            side_popover(
                "page-background-picker",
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
        PanelSection::new("Page")
            .first()
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .child(
                        div()
                            .id("page-background-swatch")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(metrics::HIT_TARGET)
                            .rounded(radius::R2)
                            .cursor_pointer()
                            .hover(|style| style.bg(colors.surface_hover))
                            .when(self.picker.is_some(), |this| this.bg(colors.surface_active))
                            .on_click(cx.listener(|section, _, window, cx| {
                                section.toggle_picker(window, cx)
                            }))
                            .child(Swatch::new(swatch)),
                    )
                    .child(div().flex_1().min_w_0().child(self.hex.clone()))
                    .children(popover),
            )
            .child({
                let edits = self.edits.clone();
                Button::new("local-variables", "Local variables")
                    .kind(ButtonKind::Default)
                    .on_click(move |_, window, _| edits.show_variables_dialog(true, window))
            })
    }
}
