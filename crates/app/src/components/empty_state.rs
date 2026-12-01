//! Empty state (DESIGN.md §8): one line of `--type-body` in `--text-2` and one
//! quiet button. No illustration.

use gpui::{AnyElement, App, IntoElement, SharedString, Window, div, prelude::*};

use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics};

/// A centered line of text with an optional quiet action below.
#[derive(IntoElement)]
pub struct EmptyState {
    text: SharedString,
    actions: Vec<AnyElement>,
}

impl EmptyState {
    /// An empty state saying `text`.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            actions: Vec::new(),
        }
    }

    /// Adds an action, normally one quiet [`super::Button`].
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(metrics::SPACE_2)
            .p(metrics::SPACE_4)
            .size_full()
            .child(
                div()
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text_2)
                    .text_center()
                    .child(self.text),
            )
            .child(div().flex().gap(metrics::SPACE_1).children(self.actions))
    }
}
