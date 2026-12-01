//! Page: with nothing selected, the page's own properties (its canvas
//! color, with the same picker as paints). Local styles and variables will
//! be listed here as sections of their own.

use gpui::{Context, IntoElement, Window, prelude::*};
use misketch_core::{Color, PaintKind};
use misketch_editor::commands::PageSetBackground;

use super::color_row::ColorRow;
use crate::{
    components::{Button, ButtonKind, PanelSection},
    inspector::{Edits, Inspection, Section, Write, color},
    theme::Theme,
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
    background: ColorRow<PageSection>,
}

impl Section for PageSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            background: ColorRow::new(
                "page-background",
                edits,
                background_write,
                |section| &mut section.background,
                window,
                cx,
            ),
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = &inspection.selection;
        if !selection.is_empty() {
            self.background.close();
            return false;
        }
        let background = selection.page().and_then(|page| {
            page.fills.iter().find_map(|paint| match paint.kind {
                PaintKind::Solid { color } => Some(color),
                _ => None,
            })
        });
        // A page without a color of its own is painted with the theme's
        // `--canvas`, so that is its value.
        let canvas = color::from_hsla(Theme::of(cx).colors().canvas);
        self.background.show(background.unwrap_or(canvas), cx);
        true
    }
}

impl Render for PageSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let edits = self.edits.clone();
        PanelSection::new("Page")
            .child(self.background.render(window, cx))
            .child(
                Button::new("local-variables", "Local variables")
                    .kind(ButtonKind::Default)
                    .on_click(move |_, window, _| edits.show_variables_dialog(true, window)),
            )
    }
}
