//! Panel section (DESIGN.md §8): a 28px title row in `--type-ui-strong` with
//! quiet icon buttons at the right, then content. Sections are divided by one
//! hairline. No cards, no nested boxes, no backgrounds.

use std::rc::Rc;

use gpui::{AnyElement, App, Hsla, IntoElement, Role, SharedString, Window, div, prelude::*};

use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics};

/// A titled group of panel content.
#[derive(IntoElement)]
pub struct PanelSection {
    title: SharedString,
    modes: Option<Modes>,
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
            modes: None,
            actions: Vec::new(),
            children: Vec::new(),
            divided: true,
            padded: true,
        }
    }

    /// Turns the title into a mode switch (DESIGN.md §6, Layers and
    /// Assets): every name in `names`, `current` in `--text` and the others
    /// in `--text-2`. Clicking a name calls `on_switch` with its index.
    pub fn modes(
        mut self,
        names: &[&'static str],
        current: usize,
        on_switch: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.modes = Some(Modes {
            names: names.to_vec(),
            current,
            marked: None,
            last_apart: false,
            on_switch: Rc::new(move |index: &usize, window: &mut Window, cx: &mut App| {
                on_switch(*index, window, cx)
            }),
        });
        self
    }

    /// Marks mode `index` with a small square of `color` after its name,
    /// for something happening there (DESIGN.md §6, §8). Only with
    /// [`PanelSection::modes`].
    pub fn mark_mode(mut self, index: usize, color: Hsla) -> Self {
        if let Some(modes) = &mut self.modes {
            modes.marked = Some((index, color));
        }
        self
    }

    /// Sets the last mode apart at the title row's right end (DESIGN.md §6,
    /// *Agent*). Only with [`PanelSection::modes`], on a row with no actions.
    pub fn last_mode_apart(mut self) -> Self {
        if let Some(modes) = &mut self.modes {
            modes.last_apart = true;
        }
        self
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
        // A name at the right end lines up as the left ones do; icon buttons
        // there carry their own inset.
        let end_padding = match &self.modes {
            Some(modes) if modes.last_apart => metrics::PANEL_PADDING,
            _ => metrics::SPACE_1,
        };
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
                    .pr(end_padding)
                    .type_style(TypeStyle::UiStrong)
                    .text_color(colors.text)
                    .map(|this| match self.modes {
                        Some(modes) => this.child(modes.render(cx)),
                        None => this.child(self.title),
                    })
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

struct Modes {
    names: Vec<&'static str>,
    current: usize,
    marked: Option<(usize, Hsla)>,
    last_apart: bool,
    on_switch: super::Handler<usize>,
}

impl Modes {
    fn render(self, cx: &App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let apart = self.last_apart.then(|| self.names.len().saturating_sub(1));
        let row = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_3)
            .when(apart.is_some(), |this| this.flex_1());
        row.children(self.names.into_iter().enumerate().map(|(index, name)| {
            let on_switch = self.on_switch.clone();
            let current = index == self.current;
            div()
                .id(name)
                .role(Role::Tab)
                .aria_label(name)
                .aria_selected(current)
                .when(apart == Some(index), |this| this.ml_auto())
                .text_color(if current { colors.text } else { colors.text_2 })
                .when(!current, |this| {
                    this.cursor_pointer()
                        .hover(|style| style.text_color(colors.text))
                        .on_click(move |_, window, cx| on_switch(&index, window, cx))
                })
                .flex()
                .items_center()
                .gap(metrics::SPACE_1)
                .child(name)
                .when_some(
                    self.marked.filter(|(marked, _)| *marked == index),
                    |this, (_, color)| this.child(div().size(metrics::AGENT_MARKER).bg(color)),
                )
        }))
    }
}
