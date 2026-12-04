//! The *Project brief* dialog (DESIGN.md §8, *Project brief*): edits the
//! project's `CLAUDE.md`, which Claude follows in every thread.

use std::path::Path;

use gpui::{App, AppContext, Context, Entity, IntoElement, Window, div, prelude::*};
use misketch_agent::ProjectBrief;

use crate::components::{ButtonKind, Dialog, TextArea, TextAreaEvent};
use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics, radius};

/// The lines of the brief shown before it scrolls.
const LINES: usize = 12;

const EXPLANATION: &str = "Claude follows this in every thread of this project: what the product \
     is, its tone and its rules. It is saved as CLAUDE.md in the project folder.";

const PLACEHOLDER: &str = "A coffee subscription app. Warm, plain words. Corners 12px, \
     spacing in steps of 8.";

/// The brief's text area, in a field of its own.
struct Editor {
    text: Entity<TextArea>,
}

/// The dialog for the project in `folder`, and the text area to focus in
/// it; or why the brief cannot be read.
pub fn dialog(
    folder: &Path,
    window: &mut Window,
    cx: &mut App,
) -> Result<(Entity<Dialog>, gpui::FocusHandle), String> {
    let brief = ProjectBrief::new(folder);
    let current = brief
        .read()
        .map_err(|error| format!("Could not read CLAUDE.md: {error}. Check the file."))?;
    let text = cx.new(|cx| {
        let mut text = TextArea::new(window, cx);
        text.set_document();
        text.set_lines(LINES, LINES);
        text.set_placeholder(PLACEHOLDER);
        text.set_text(current, cx);
        text
    });
    let focus = gpui::Focusable::focus_handle(text.read(cx), cx);
    let editor = cx.new(|cx| {
        // Redraws the field's ring as focus moves in and out.
        cx.subscribe(&text, |_, _, _: &TextAreaEvent, cx| cx.notify())
            .detach();
        Editor { text: text.clone() }
    });
    let dialog = cx.new(|cx| {
        Dialog::new("Project brief", cx)
            .body(EXPLANATION)
            .content(editor)
            .action("Cancel", ButtonKind::Default, |_, _| {}, cx)
            .action(
                "Save",
                ButtonKind::Primary,
                move |_, cx| {
                    let words = text.read(cx).text().to_owned();
                    if let Err(error) = brief.write(&words) {
                        crate::workspace::show_error(
                            format!("Could not save CLAUDE.md: {error}. Check the folder."),
                            cx,
                        );
                    }
                },
                cx,
            )
    });
    Ok((dialog, focus))
}

impl gpui::Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let focused = self.text.read(cx).is_focused(window);
        div()
            .p(metrics::SPACE_2)
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .when(focused, |this| this.focus_ring(theme))
            .type_style(TypeStyle::Body)
            .text_color(colors.text)
            .child(self.text.clone())
    }
}
