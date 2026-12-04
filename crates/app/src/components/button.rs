//! Button and IconButton (DESIGN.md §8).

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FocusHandle, IntoElement, Role, SharedString, Window, div,
    prelude::*,
};

use super::{Handler, tooltip::Tooltip};
use crate::{
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

type ClickHandler = Handler<ClickEvent>;

/// The three button kinds, plus the destructive text variant of `Default`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ButtonKind {
    /// Accent fill. At most one per view.
    Primary,
    /// Hairline border, `--text`.
    #[default]
    Default,
    /// No border, `--text-2`, fill on hover.
    Quiet,
    /// The default kind with `--danger` text.
    Destructive,
}

/// A text button, 24px tall (28px in dialogs).
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    kind: ButtonKind,
    in_dialog: bool,
    disabled: bool,
    focus_handle: Option<FocusHandle>,
    on_click: Option<ClickHandler>,
}

impl Button {
    /// A default-kind button.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: ButtonKind::Default,
            in_dialog: false,
            disabled: false,
            focus_handle: None,
            on_click: None,
        }
    }

    /// Uses `handle` for keyboard focus, so an owner (a dialog's focus trap)
    /// can move focus to this button.
    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    /// Sets the kind.
    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    /// Uses the dialog control height (28px).
    pub fn in_dialog(mut self) -> Self {
        self.in_dialog = true;
        self
    }

    /// Disables the button: `--text-3`, no hover, no clicks.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs `handler` on click, or on Enter/Space while focused.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = match self.focus_handle {
            Some(handle) => handle,
            None => focus_handle_for(&self.id, window, cx),
        };
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let (background, border, text, hover) = match self.kind {
            ButtonKind::Primary => (colors.accent, colors.accent, colors.on_accent, None),
            ButtonKind::Default => (
                gpui::transparent_black(),
                colors.rule_strong,
                colors.text,
                Some(colors.surface_hover),
            ),
            ButtonKind::Destructive => (
                gpui::transparent_black(),
                colors.rule_strong,
                colors.danger,
                Some(colors.surface_hover),
            ),
            ButtonKind::Quiet => (
                gpui::transparent_black(),
                gpui::transparent_black(),
                colors.text_2,
                Some(colors.surface_hover),
            ),
        };
        let type_style = if self.kind == ButtonKind::Primary {
            TypeStyle::UiStrong
        } else {
            TypeStyle::Ui
        };
        let height = if self.in_dialog {
            metrics::CONTROL_HEIGHT_DIALOG
        } else {
            metrics::CONTROL_HEIGHT
        };
        let quiet = self.kind == ButtonKind::Quiet;
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label.clone())
            .track_focus(&focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(height)
            .px(metrics::SPACE_2)
            .rounded(radius::R2)
            .border_1()
            .border_color(border)
            .bg(background)
            .type_style(type_style)
            .text_color(if self.disabled { colors.text_3 } else { text })
            .when(self.disabled && self.kind == ButtonKind::Primary, |this| {
                this.bg(colors.surface_active)
                    .border_color(colors.surface_active)
            })
            .when(!self.disabled, |this| {
                this.cursor_pointer()
                    .when_some(hover, |this, hover| {
                        this.hover(|style| {
                            let style = style.bg(hover);
                            if quiet {
                                style.text_color(colors.text)
                            } else {
                                style
                            }
                        })
                    })
                    .active(|style| style.bg(colors.surface_active))
                    .when_some(self.on_click, |this, on_click| {
                        this.on_click(move |event, window, cx| on_click(event, window, cx))
                    })
            })
            .focus_visible(|style| style.focus_ring(theme))
            .child(self.label)
    }
}

/// A square icon-only button with a tooltip (name and shortcut). 24px in
/// panels, 28px in the toolbar.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: Icon,
    name: SharedString,
    shortcut: Option<SharedString>,
    active: bool,
    in_toolbar: bool,
    disabled: bool,
    menu_open: bool,
    primary: bool,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    /// An icon button named `name` (shown in its tooltip).
    pub fn new(id: impl Into<ElementId>, icon: Icon, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            name: name.into(),
            shortcut: None,
            active: false,
            in_toolbar: false,
            disabled: false,
            menu_open: false,
            primary: false,
            on_click: None,
        }
    }

    /// The primary kind, filled with `--accent`, for the one action a box
    /// is for (the composer's Send).
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// Shows `keys` (neutral notation) in the tooltip.
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Marks the button as the active tool or toggled state.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Marks the button's own menu as open: the tooltip stays hidden so it
    /// never covers the menu.
    pub fn menu_open(mut self, open: bool) -> Self {
        self.menu_open = open;
        self
    }

    /// Uses the toolbar hit target (28px).
    pub fn in_toolbar(mut self) -> Self {
        self.in_toolbar = true;
        self
    }

    /// Disables the button.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs `handler` on click, or on Enter/Space while focused.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = focus_handle_for(&self.id, window, cx);
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let size = if self.in_toolbar {
            metrics::HIT_TARGET_TOOLBAR
        } else {
            metrics::HIT_TARGET
        };
        let icon_color = match (self.disabled, self.active) {
            (true, _) => colors.text_3,
            (false, true) => colors.text,
            (false, false) => colors.text_2,
        };
        // The toolbar's active tool is the one in your hand: your color.
        let primary = self.primary || (self.active && self.in_toolbar);
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.name.clone())
            .when(self.active, |this| this.aria_selected(true))
            .when_some(self.shortcut.clone(), |this, keys| {
                this.aria_keyshortcuts(crate::keymap::display(&keys))
            })
            .track_focus(&focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size)
            .rounded(radius::R2)
            .border_1()
            .border_color(gpui::transparent_black())
            .text_color(icon_color)
            .when(self.active, |this| this.bg(colors.surface_active))
            .when(primary, |this| {
                if self.disabled {
                    this.bg(colors.surface_active)
                } else {
                    this.bg(colors.accent).text_color(colors.on_accent)
                }
            })
            .when(!self.disabled, |this| {
                this.when(!self.active && !primary, |this| {
                    this.hover(|style| style.bg(colors.surface_hover).text_color(colors.text))
                })
                .active(|style| style.bg(colors.surface_active).text_color(colors.text))
                .when_some(self.on_click, |this, on_click| {
                    this.on_click(move |event, window, cx| on_click(event, window, cx))
                })
            })
            .when(!self.menu_open, |this| {
                this.tooltip(Tooltip::builder(self.name, self.shortcut))
                    .tooltip_show_delay(motion::TOOLTIP_DELAY)
            })
            .focus_visible(|style| style.focus_ring(theme))
            .child(self.icon.element())
    }
}

/// A focus handle that lives as long as the element `id` keeps rendering, so
/// stateless components can still take keyboard focus.
pub(crate) fn focus_handle_for(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle().tab_stop(true))
        .read(cx)
        .clone()
}
