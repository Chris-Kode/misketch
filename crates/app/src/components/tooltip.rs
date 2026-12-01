//! Tooltip (DESIGN.md §8): inverted colors, `--type-ui`, `--radius-2`, shown
//! after 500ms. Carries a name and, when there is one, the shortcut in mono.

use gpui::{AnyView, App, Context, IntoElement, Render, SharedString, Window, div, prelude::*};

use crate::{
    keymap,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// A tooltip's content. Attach one with [`Tooltip::builder`].
pub struct Tooltip {
    name: SharedString,
    shortcut: Option<SharedString>,
}

impl Tooltip {
    /// A builder for `.tooltip(...)` showing `name` and, if given, a shortcut
    /// in neutral notation (formatted for the platform).
    pub fn builder(
        name: impl Into<SharedString>,
        shortcut: Option<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let name = name.into();
        move |_, cx| {
            cx.new(|_| Tooltip {
                name: name.clone(),
                shortcut: shortcut.clone(),
            })
            .into()
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .px(metrics::SPACE_2)
            .py(metrics::SPACE_1)
            .rounded(radius::R2)
            .bg(colors.text)
            .text_color(colors.surface)
            .type_style(TypeStyle::Ui)
            .child(self.name.clone())
            .when_some(self.shortcut.as_ref(), |this, shortcut| {
                this.child(
                    div()
                        .type_style(TypeStyle::Label)
                        .child(keymap::display(shortcut)),
                )
            })
    }
}
