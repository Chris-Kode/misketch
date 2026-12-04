//! Toast: a quiet, non-modal message on the floating level, such as a
//! command's error ("Select a layer first.") or a finished export. It never
//! takes focus and leaves by itself; status color marks only its icon and
//! text (DESIGN.md §3.4).

use std::time::Duration;

use gpui::{App, IntoElement, Role, SharedString, Window, div, prelude::*};

use super::popover::appear;
use crate::{
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion},
};

/// What a toast reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// Something finished or changed ("Exported 3 files").
    Notice,
    /// Something could not be done; the text says what to do next.
    Error,
}

/// How long a toast stays before it leaves.
pub const TOAST_DURATION: Duration = motion::DONE_STATUS;

/// One toast. Render it where the window keeps transient messages; drop it
/// after [`TOAST_DURATION`].
#[derive(IntoElement)]
pub struct Toast {
    id: usize,
    text: SharedString,
    kind: ToastKind,
}

impl Toast {
    /// A toast saying `text`. `id` changes for every new message, so each
    /// one enters with the floating level's motion.
    pub fn new(id: usize, kind: ToastKind, text: impl Into<SharedString>) -> Self {
        Self {
            id,
            text: text.into(),
            kind,
        }
    }
}

impl RenderOnce for Toast {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let (icon, color) = match self.kind {
            ToastKind::Notice => (Icon::Check, colors.text),
            ToastKind::Error => (Icon::Error, colors.danger),
        };
        let panel = div()
            .id(("toast-text", self.id))
            .role(Role::Alert)
            .aria_label(self.text.clone())
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .max_w(metrics::COMMAND_BAR_WIDTH)
            .px(metrics::SPACE_3)
            .py(metrics::SPACE_2)
            .floating(theme)
            .type_style(TypeStyle::Ui)
            .text_color(color)
            .child(icon.element())
            .child(self.text);
        appear(("toast", self.id), motion::DURATION_2, panel, cx)
    }
}
