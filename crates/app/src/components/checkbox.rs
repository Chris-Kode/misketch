//! Checkbox (DESIGN.md §5.2: `--radius-1`). Monochrome: the checked box is
//! filled with `--text`, because accent belongs to selection and focus.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, Role, SharedString, Toggled, Window, div, prelude::*};

use super::{Handler, button::focus_handle_for};
use crate::{
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// A checkbox's value. `Mixed` shows when a multi-selection disagrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    /// Not checked.
    Unchecked,
    /// Checked.
    Checked,
    /// Some of the selection is checked.
    Mixed,
}

impl CheckState {
    /// The state a click moves to: mixed and unchecked become checked.
    pub fn toggled(self) -> Self {
        match self {
            Self::Checked => Self::Unchecked,
            Self::Unchecked | Self::Mixed => Self::Checked,
        }
    }
}

/// A checkbox with an optional label to its right. The whole row is the hit
/// target.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    state: CheckState,
    label: Option<SharedString>,
    disabled: bool,
    on_toggle: Option<Handler<CheckState>>,
}

impl Checkbox {
    /// A checkbox showing `state`.
    pub fn new(id: impl Into<ElementId>, state: CheckState) -> Self {
        Self {
            id: id.into(),
            state,
            label: None,
            disabled: false,
            on_toggle: None,
        }
    }

    /// Adds a label after the box.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Disables the checkbox.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the new state when the person toggles the box.
    pub fn on_toggle(
        mut self,
        handler: impl Fn(&CheckState, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = focus_handle_for(&self.id, window, cx);
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let filled = self.state != CheckState::Unchecked;
        let mark = match self.state {
            CheckState::Checked => Some(Icon::Check),
            CheckState::Mixed => Some(Icon::Minus),
            CheckState::Unchecked => None,
        };
        let ink = if self.disabled {
            colors.text_3
        } else {
            colors.text
        };
        let state = self.state;
        div()
            .id(self.id)
            .role(Role::CheckBox)
            .aria_toggled(match self.state {
                CheckState::Checked => Toggled::True,
                CheckState::Unchecked => Toggled::False,
                CheckState::Mixed => Toggled::Mixed,
            })
            .when_some(self.label.clone(), |this, label| this.aria_label(label))
            .track_focus(&focus)
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .h(metrics::CONTROL_HEIGHT)
            .type_style(TypeStyle::Ui)
            .text_color(if self.disabled {
                colors.text_3
            } else {
                colors.text
            })
            .when(!self.disabled, |this| {
                this.cursor_pointer()
                    .when_some(self.on_toggle, |this, on_toggle| {
                        this.on_click(move |_, window, cx| on_toggle(&state.toggled(), window, cx))
                    })
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(metrics::CHECKBOX)
                    .rounded(radius::R1)
                    .border_1()
                    .border_color(if filled { ink } else { colors.rule_strong })
                    .when(filled, |this| this.bg(ink))
                    .text_color(colors.surface_raised)
                    .when_some(mark, |this, icon| {
                        this.child(icon.element().size(metrics::CHECKBOX))
                    }),
            )
            .when_some(self.label, |this, label| this.child(label))
            .focus_visible(|style| style.focus_ring(theme).rounded(radius::R2))
    }
}
