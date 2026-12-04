//! Looking at the page without one run (DESIGN.md §8, *Compare*): a picture
//! of what reverting it would leave, over the view, until released. Nothing
//! in the file changes.

use std::sync::Arc;

use gpui::{App, IntoElement, RenderImage, Role, SharedString, Task, div, img, prelude::*};
use misketch_editor::RunId;

use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics};

/// The longest request the label spells out.
const LABEL_CHARS: usize = 40;

/// One comparison on screen.
pub struct Compare {
    /// The run left out.
    pub run: RunId,
    /// The request it was made for.
    pub request: SharedString,
    /// Whether releasing the key ends it.
    pub held: bool,
    /// The view without the run, once drawn.
    pub picture: Option<Arc<RenderImage>>,
    /// Draws the picture; dropping it stops.
    pub _drawing: Task<()>,
}

impl Compare {
    /// The overlay filling the canvas.
    pub fn overlay(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let request: String = match self.request.char_indices().nth(LABEL_CHARS) {
            Some((cut, _)) => format!("{}…", self.request[..cut].trim_end()),
            None => self.request.to_string(),
        };
        let words = match &self.picture {
            Some(_) => format!("Without \u{201C}{request}\u{201D} · esc to stop"),
            None => "Drawing the page without this run…".to_owned(),
        };
        div()
            .id("compare")
            .role(Role::Label)
            .aria_label(words.clone())
            .absolute()
            .inset_0()
            // The picture is see-through where the page has no color: the
            // canvas as it is must not show behind it.
            .when(self.picture.is_some(), |this| this.bg(colors.canvas))
            .children(
                self.picture
                    .clone()
                    .map(|picture| img(picture).size_full().object_fit(gpui::ObjectFit::Fill)),
            )
            .child(
                div()
                    .absolute()
                    .top(metrics::SPACE_2)
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(metrics::CONTROL_HEIGHT)
                            .px(metrics::SPACE_2)
                            .floating(theme)
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text)
                            .child(words),
                    ),
            )
    }
}
