//! Dialog (DESIGN.md §5.3, §8): modal level, 400px wide, 16px padding, a
//! `--type-title` title, actions right-aligned with the primary action last.
//! Focus stays inside the dialog; Enter presses the focused action (the
//! primary one when focus is on the dialog itself), Esc or a click on the
//! scrim cancels.

use std::rc::Rc;

use gpui::{
    AnyView, App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyBinding, Role, SharedString, Window, actions, div, prelude::*,
};

use super::{
    button::{Button, ButtonKind, IconButton},
    popover::appear,
};
use crate::{
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion},
};

actions!(
    dialog,
    [FocusNextControl, FocusPreviousControl, PressFocused, Cancel]
);

const KEY_CONTEXT: &str = "Dialog";

/// Binds the dialog's focus-trap, confirm and cancel keys. Call once at
/// startup.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("tab", FocusNextControl, context),
        KeyBinding::new("shift-tab", FocusPreviousControl, context),
        // Without its own binding, Enter would reach the window's shortcuts
        // (`selection.children` is bound to it) before a focused button
        // could take it as a click. A field inside the dialog binds Enter
        // closer to the focus, so it still submits the field.
        KeyBinding::new("enter", PressFocused, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
}

type ActionHandler = Rc<dyn Fn(&mut Window, &mut App)>;

struct DialogAction {
    label: SharedString,
    kind: ButtonKind,
    focus: FocusHandle,
    handler: ActionHandler,
}

/// A modal dialog. Build it with `cx.new(|cx| Dialog::new(title, cx)...)`,
/// render it as the last child of the window's root, and drop it when it
/// emits [`DismissEvent`] (after any action, Esc or a scrim click).
pub struct Dialog {
    focus_handle: FocusHandle,
    title: SharedString,
    body: Option<SharedString>,
    content: Option<AnyView>,
    actions: Vec<DialogAction>,
    wide: bool,
}

impl EventEmitter<DismissEvent> for Dialog {}

impl Focusable for Dialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Dialog {
    /// A dialog titled `title`, with no actions yet.
    pub fn new(title: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            title: title.into(),
            body: None,
            content: None,
            actions: Vec::new(),
            wide: false,
        }
    }

    /// The wide kind, for tables and long lists: 800 × 520px, the content
    /// filling it, with a close button in the title row. It takes no
    /// actions.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// Adds a paragraph of `--type-body` text.
    pub fn body(mut self, text: impl Into<SharedString>) -> Self {
        self.body = Some(text.into());
        self
    }

    /// Adds custom content below the body.
    pub fn content(mut self, view: impl Into<AnyView>) -> Self {
        self.content = Some(view.into());
        self
    }

    /// Adds an action button. Add the primary action last; the dialog closes
    /// after `handler` runs.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        kind: ButtonKind,
        handler: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        self.actions.push(DialogAction {
            label: label.into(),
            kind,
            focus: cx.focus_handle().tab_stop(true),
            handler: Rc::new(handler),
        });
        self
    }

    /// Moves focus into the dialog, on its last (primary) action.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.actions.last() {
            Some(action) => window.focus(&action.focus, cx),
            None => window.focus(&self.focus_handle, cx),
        }
    }

    fn cycle_focus(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.actions.len() as isize;
        if count == 0 {
            return;
        }
        let current = self
            .actions
            .iter()
            .position(|action| action.focus.is_focused(window))
            .map(|index| index as isize)
            .unwrap_or(-1);
        let next = (current + step).rem_euclid(count) as usize;
        window.focus(&self.actions[next].focus, cx);
    }

    fn focus_next(&mut self, _: &FocusNextControl, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_focus(1, window, cx);
    }

    fn focus_previous(
        &mut self,
        _: &FocusPreviousControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_focus(-1, window, cx);
    }

    /// Presses the focused action, or the primary (last) one when no
    /// action has focus.
    fn press_focused(&mut self, _: &PressFocused, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self
            .actions
            .iter()
            .find(|action| action.focus.is_focused(window))
            .or(self.actions.last())
        else {
            return;
        };
        let handler = action.handler.clone();
        cx.emit(DismissEvent);
        handler(window, cx);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl Render for Dialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let entity = cx.entity();
        let buttons = self.actions.iter().enumerate().map(|(index, action)| {
            let handler = action.handler.clone();
            let entity = entity.clone();
            Button::new(("dialog-action", index), action.label.clone())
                .kind(action.kind)
                .in_dialog()
                .focus_handle(action.focus.clone())
                .on_click(move |_, window, cx| {
                    entity.update(cx, |_, cx| cx.emit(DismissEvent));
                    handler(window, cx);
                })
        });
        let title = div()
            .type_style(TypeStyle::Title)
            .text_color(colors.text)
            .child(self.title.clone());
        let title = if self.wide {
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(title)
                .child(
                    IconButton::new("close-dialog", Icon::Close, "Close")
                        .shortcut("escape")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
        } else {
            title
        };
        let panel = div()
            .id("dialog")
            .role(Role::Dialog)
            .aria_label(self.title.clone())
            .occlude()
            .map(|this| {
                if self.wide {
                    this.w(metrics::VARIABLES_DIALOG_WIDTH)
                        .h(metrics::VARIABLES_DIALOG_HEIGHT)
                } else {
                    this.w(metrics::DIALOG_WIDTH)
                }
            })
            .p(metrics::DIALOG_PADDING)
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .floating(theme)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(title)
            .when_some(self.body.clone(), |this, body| {
                this.child(
                    div()
                        .id("dialog-body")
                        .role(Role::Label)
                        .aria_label(body.clone())
                        .type_style(TypeStyle::Body)
                        .text_color(colors.text)
                        .child(body),
                )
            })
            .when_some(self.content.clone(), |this, content| {
                if self.wide {
                    this.child(div().flex_1().min_h_0().child(content))
                } else {
                    this.child(content)
                }
            })
            .when(!self.actions.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(metrics::SPACE_2)
                        .pt(metrics::SPACE_1)
                        .children(buttons),
                )
            });
        div()
            .id("dialog-scrim")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::press_focused))
            .on_action(cx.listener(Self::cancel))
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(colors.scrim)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(appear("dialog-panel", motion::DURATION_2, panel, cx))
    }
}
