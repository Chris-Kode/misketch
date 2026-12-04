//! Empty state (DESIGN.md §8): one line of `--type-body` in `--text-2` and one
//! quiet button, or full-width rows under it. No illustration; where work
//! starts, the mark stands above the line.

use gpui::{AnyElement, App, IntoElement, Role, SharedString, Window, div, prelude::*};

use super::Mark;
use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics};

/// A centered line of text with an optional quiet action below.
#[derive(IntoElement)]
pub struct EmptyState {
    marked: bool,
    text: SharedString,
    actions: Vec<AnyElement>,
    rows: Vec<AnyElement>,
}

impl EmptyState {
    /// An empty state saying `text`.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            marked: false,
            text: text.into(),
            actions: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// Puts the mark above the line, for a place where work starts.
    pub fn marked(mut self) -> Self {
        self.marked = true;
        self
    }

    /// Adds an action, normally one quiet [`super::Button`].
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Adds full-width rows under the line.
    pub fn rows(mut self, rows: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.rows
            .extend(rows.into_iter().map(IntoElement::into_any_element));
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
            .py(metrics::SPACE_4)
            .size_full()
            .when(self.marked, |this| {
                this.child(Mark::new(metrics::MARK_EMPTY))
            })
            .child(
                div()
                    .id("empty-state")
                    .role(Role::Label)
                    .aria_label(self.text.clone())
                    .px(metrics::SPACE_4)
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text_2)
                    .text_center()
                    .child(self.text),
            )
            .when(!self.actions.is_empty(), |this| {
                this.child(div().flex().gap(metrics::SPACE_1).children(self.actions))
            })
            .when(!self.rows.is_empty(), |this| {
                this.child(div().flex().flex_col().w_full().children(self.rows))
            })
    }
}
