//! Panel section (DESIGN.md §8): a 28px title row in `--type-ui-strong` with
//! quiet icon buttons at the right, then content. Sections are divided by one
//! hairline. No cards, no nested boxes, no backgrounds.

use gpui::{AnyElement, App, IntoElement, SharedString, Window, div, prelude::*};

use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics};

/// A titled group of panel content.
#[derive(IntoElement)]
pub struct PanelSection {
    title: SharedString,
    actions: Vec<AnyElement>,
    children: Vec<AnyElement>,
    divided: bool,
    padded: bool,
}

impl PanelSection {
    /// A section titled `title`, divided from the one above by a hairline.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            actions: Vec::new(),
            children: Vec::new(),
            divided: true,
            padded: true,
        }
    }

    /// Adds a quiet control (usually an [`super::IconButton`]) to the title row.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Drops the top hairline (the first section of a panel).
    pub fn first(mut self) -> Self {
        self.divided = false;
        self
    }

    /// Lets content (lists of full-width rows) run to the panel edges.
    pub fn flush(mut self) -> Self {
        self.padded = false;
        self
    }
}

impl ParentElement for PanelSection {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for PanelSection {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        div()
            .flex()
            .flex_col()
            .w_full()
            .when(self.divided, |this| {
                this.border_t(metrics::HAIRLINE).border_color(colors.rule)
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(metrics::ROW_HEIGHT)
                    .pl(metrics::PANEL_PADDING)
                    .pr(metrics::SPACE_1)
                    .type_style(TypeStyle::UiStrong)
                    .text_color(colors.text)
                    .child(self.title)
                    .child(div().flex().items_center().children(self.actions)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(metrics::GROUP_GAP)
                    .when(self.padded, |this| {
                        this.px(metrics::PANEL_PADDING).pb(metrics::SPACE_3)
                    })
                    .children(self.children),
            )
    }
}
