//! Segmented control (DESIGN.md §8, Field and Icon button): a 24px row of
//! options in one field-like box. The chosen option takes `--surface-active`
//! and `--text`; the others are quiet `--text-2` and fill on hover. Options
//! are icons (named in tooltips) or short labels. None chosen means the
//! selection is mixed.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, Role, SharedString, Window, div, prelude::*};

use super::{Handler, tooltip::Tooltip};
use crate::{
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

enum Face {
    Icon(Icon, SharedString),
    Label(SharedString),
}

/// A row of mutually exclusive options.
#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    faces: Vec<Face>,
    selected: Option<usize>,
    disabled: bool,
    on_change: Option<Handler<usize>>,
}

impl Segmented {
    /// An empty row; add options with [`Segmented::icon`] and
    /// [`Segmented::label`].
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            faces: Vec::new(),
            selected: None,
            disabled: false,
            on_change: None,
        }
    }

    /// Adds an option drawn as `icon`, named `name` in its tooltip.
    pub fn icon(mut self, icon: Icon, name: impl Into<SharedString>) -> Self {
        self.faces.push(Face::Icon(icon, name.into()));
        self
    }

    /// Adds an option drawn as a short label.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.faces.push(Face::Label(label.into()));
        self
    }

    /// Marks the option at `index` as chosen; `None` for a mixed selection.
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    /// Shows the row without letting anyone change it.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the option's index when the person chooses one.
    pub fn on_change(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let cells = self.faces.into_iter().enumerate().map(|(index, face)| {
            let chosen = self.selected == Some(index);
            let ink = match (self.disabled, chosen) {
                (true, _) => colors.text_3,
                (false, true) => colors.text,
                (false, false) => colors.text_2,
            };
            let name = match &face {
                Face::Icon(_, name) => name.clone(),
                Face::Label(label) => label.clone(),
            };
            let cell = div()
                .id(index)
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_selected(chosen)
                .flex()
                .flex_1()
                .min_w(metrics::HIT_TARGET)
                .h_full()
                .items_center()
                .justify_center()
                .rounded(radius::R2)
                .text_color(ink)
                .when(chosen, |this| this.bg(colors.surface_active))
                .when(!self.disabled && !chosen, |this| {
                    this.cursor_pointer()
                        .hover(|style| style.bg(colors.surface_hover).text_color(colors.text))
                })
                .when_some(
                    self.on_change.clone().filter(|_| !self.disabled),
                    |this, on_change| {
                        this.on_click(move |_, window, cx| on_change(&index, window, cx))
                    },
                );
            match face {
                Face::Icon(icon, name) => cell
                    .tooltip(Tooltip::builder(name, None))
                    .tooltip_show_delay(motion::TOOLTIP_DELAY)
                    .child(icon.element()),
                Face::Label(label) => cell.px(metrics::SPACE_1).child(label),
            }
        });
        div()
            .id(self.id)
            .role(Role::RadioGroup)
            .flex()
            .items_center()
            .w_full()
            .h(metrics::CONTROL_HEIGHT)
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .type_style(TypeStyle::Ui)
            .children(cells)
    }
}
