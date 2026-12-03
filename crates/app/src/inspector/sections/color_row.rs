//! One color setting of a section: a swatch that opens the color picker
//! beside the panel, and a hex field. Used for the page's canvas color and
//! the prototype's background.

use std::rc::Rc;

use gpui::{Context, Div, Entity, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::Color;

use super::side_popover;
use crate::{
    components::{
        Field, FieldEvent, Swatch,
        color_picker::{ColorPicker, ColorPickerEvent},
        field::FieldChange,
    },
    inspector::{Edits, Write, color},
    theme::{Theme, metrics, radius},
};

/// A color row owned by the section `V`, which reaches it with `owner`.
pub(crate) struct ColorRow<V: 'static> {
    id: SharedString,
    edits: Edits,
    write: Rc<dyn Fn(Color) -> Write>,
    color: Option<Color>,
    hex: Entity<Field>,
    picker: Option<(Entity<ColorPicker>, Subscription)>,
    owner: fn(&mut V) -> &mut ColorRow<V>,
    _hex_events: Subscription,
}

impl<V: 'static> ColorRow<V> {
    /// A row whose changes run `write` with the new color; `id` keeps its
    /// elements apart from other rows.
    pub fn new(
        id: impl Into<SharedString>,
        edits: &Edits,
        write: impl Fn(Color) -> Write + 'static,
        owner: fn(&mut V) -> &mut ColorRow<V>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let hex = cx.new(|cx| Field::text("#", "", window, cx).mono());
        let hex_events = cx.subscribe_in(&hex, window, move |view: &mut V, _, event, _, cx| {
            if let FieldEvent::Commit(FieldChange::Text(text)) = event {
                let row = owner(view);
                let current = row.color.unwrap_or(Color::WHITE);
                if let Some(parsed) = color::parse_hex(text, current) {
                    row.edits.commit((row.write)(parsed), cx);
                }
            }
        });
        Self {
            id: id.into(),
            edits: edits.clone(),
            write: Rc::new(write),
            color: None,
            hex,
            picker: None,
            owner,
            _hex_events: hex_events,
        }
    }

    /// Shows `color`, touching the field and an open picker only when it
    /// changed.
    pub fn show(&mut self, color: Color, cx: &mut Context<V>) {
        if self.color == Some(color) {
            return;
        }
        self.color = Some(color);
        self.hex
            .update(cx, |field, cx| field.set_text(color::hex(color), cx));
        if let Some((picker, _)) = &self.picker {
            picker.update(cx, |picker, cx| picker.set_color(color::to_hsva(color), cx));
        }
        cx.notify();
    }

    /// Closes the picker (the section was hidden).
    pub fn close(&mut self) {
        self.picker = None;
    }

    fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<V>) {
        if self.picker.take().is_some() {
            cx.notify();
            return;
        }
        let start = color::to_hsva(self.color.unwrap_or(Color::WHITE));
        let picker = cx.new(|cx| ColorPicker::new(start, window, cx));
        let (edits, write) = (self.edits.clone(), self.write.clone());
        let events =
            cx.subscribe_in(
                &picker,
                window,
                move |_, picker, event, window, cx| match *event {
                    ColorPickerEvent::Preview(picked) => {
                        edits.preview(write(color::to_color(picked)), window, cx)
                    }
                    ColorPickerEvent::Commit(picked) => {
                        edits.commit(write(color::to_color(picked)), cx)
                    }
                    ColorPickerEvent::Cancel => edits.cancel(cx),
                    ColorPickerEvent::Eyedropper => edits.pick_color_into(picker, window),
                },
            );
        self.picker = Some((picker, events));
        cx.notify();
    }

    /// The swatch and hex field, with the picker while it is open.
    pub fn render(&self, window: &mut Window, cx: &mut Context<V>) -> Div {
        let colors = *Theme::of(cx).colors();
        let owner = self.owner;
        let swatch = self.color.map_or(colors.canvas, color::to_hsla);
        let popover = self.picker.as_ref().map(|(picker, _)| {
            side_popover(
                SharedString::from(format!("{}-picker", self.id)),
                div()
                    .w(metrics::INSPECTOR_POPOVER_WIDTH)
                    .p(metrics::SPACE_3)
                    .child(picker.clone()),
                cx.listener(move |view, _, _, cx| {
                    owner(view).picker = None;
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
            .child(
                div()
                    .id(SharedString::from(format!("{}-swatch", self.id)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(metrics::HIT_TARGET)
                    .rounded(radius::R2)
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.surface_hover))
                    .when(self.picker.is_some(), |this| this.bg(colors.surface_active))
                    .on_click(
                        cx.listener(move |view, _, window, cx| {
                            owner(view).toggle_picker(window, cx)
                        }),
                    )
                    .child(Swatch::new(swatch)),
            )
            .child(div().flex_1().min_w_0().child(self.hex.clone()))
            .children(popover)
    }
}
