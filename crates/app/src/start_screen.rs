//! The start screen, shown when no project is open: one line of body text,
//! quiet buttons for a new or existing project, and the recent projects
//! (DESIGN.md §8 empty-state rules: no illustration).

use std::path::PathBuf;

use gpui::{
    AnyWindowHandle, App, Context, DismissEvent, Entity, FocusHandle, Focusable, IntoElement,
    Subscription, Window, WindowHandle, div, prelude::*,
};

use crate::{
    app::{self, FocusNext, FocusPrevious},
    commands,
    components::{Button, ButtonKind, Dialog, Row},
    icons::Icon,
    keymap, recent_projects,
    seams::RecentProject,
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
    window_state,
};

/// What the start screen asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StartChoice {
    /// Create a project (the folder panel asks where).
    New,
    /// Open a project folder (the folder panel asks which).
    Open,
    /// Open this recent project.
    Recent(PathBuf),
}

/// The start screen view.
pub struct StartScreen {
    focus_handle: FocusHandle,
    recent: Vec<RecentProject>,
    dialog: Option<(Entity<Dialog>, Subscription)>,
}

impl Focusable for StartScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl StartScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            recent: recent_projects::load(),
            dialog: None,
        }
    }

    fn choose(&mut self, choice: &StartChoice, window: &mut Window, cx: &mut Context<Self>) {
        let screen = window.window_handle();
        let open = move |folder: PathBuf, cx: &mut App| match crate::workspace::open(&folder, cx) {
            // The project window takes over; the start window is done.
            Ok(()) => {
                screen
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            }
            Err(error) => {
                screen
                    .update(cx, |root, window, cx| {
                        if let Ok(start) = root.downcast::<StartScreen>() {
                            start.update(cx, |start, cx| {
                                start.show_error(error.to_string(), window, cx)
                            });
                        }
                    })
                    .ok();
            }
        };
        match choice {
            StartChoice::Recent(folder) => open(folder.clone(), cx),
            StartChoice::New => commands::prompt_for_project("Create", open, cx),
            StartChoice::Open => commands::prompt_for_project("Open", open, cx),
        }
    }

    /// Shows `message` in a dialog over the start screen.
    pub fn show_error(&mut self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| {
            Dialog::new("Something went wrong", cx)
                .body(message)
                .action("OK", ButtonKind::Primary, |_, _| {}, cx)
        });
        let subscription =
            cx.subscribe_in(&dialog, window, |this, _, _: &DismissEvent, window, cx| {
                this.dialog = None;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            });
        dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
        self.dialog = Some((dialog, subscription));
        cx.notify();
    }
}

/// Opens a window with the start screen.
pub fn open(cx: &mut App) -> WindowHandle<StartScreen> {
    let bounds = window_state::centered(
        gpui::size(metrics::WINDOW_MIN_WIDTH, metrics::WINDOW_MIN_HEIGHT),
        cx,
    );
    let options = app::window_options("misketch", bounds);
    cx.open_window(options, |window, cx| {
        Theme::follow_system(window, cx);
        let screen = cx.new(StartScreen::new);
        let focus = screen.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        screen
    })
    .expect("the start window should open")
}

/// Shows `message` on the start screen in `window`, or in a new start
/// screen when `window` is not one.
pub fn show_error(window: Option<AnyWindowHandle>, message: String, cx: &mut App) {
    let screen = window
        .and_then(|window| window.downcast::<StartScreen>())
        .unwrap_or_else(|| open(cx));
    screen
        .update(cx, |screen, window, cx| {
            screen.show_error(message, window, cx)
        })
        .ok();
}

impl Render for StartScreen {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let choose = |choice: StartChoice| {
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.choose(&choice, window, cx)
            })
        };
        let recent = self.recent.iter().enumerate().map(|(index, project)| {
            Row::new(("recent", index), project.name.clone())
                .icon(Icon::Page)
                .trailing(project.display_path())
                .on_click(choose(StartChoice::Recent(project.folder.clone())))
        });
        div()
            .id("start")
            .key_context(keymap::ROOT_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(
                cx.listener(|_, action: &crate::keymap::RunCommand, window, cx| {
                    if !crate::commands::run_window_command(&action.id, window, cx) {
                        cx.propagate();
                    }
                }),
            )
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(colors.surface)
            .child(
                div()
                    .w(metrics::DIALOG_WIDTH)
                    .flex()
                    .flex_col()
                    .gap(metrics::SPACE_5)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(metrics::SPACE_2)
                            .child(
                                div()
                                    .type_style(TypeStyle::Body)
                                    .text_color(colors.text_2)
                                    .child("Open a project folder, or start a new one."),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(metrics::SPACE_1)
                                    .ml(-metrics::SPACE_2)
                                    .child(
                                        Button::new("new-project", "New project")
                                            .kind(ButtonKind::Quiet)
                                            .on_click(choose(StartChoice::New)),
                                    )
                                    .child(
                                        Button::new("open-project", "Open project")
                                            .kind(ButtonKind::Quiet)
                                            .on_click(choose(StartChoice::Open)),
                                    ),
                            ),
                    )
                    .when(!self.recent.is_empty(), |this| {
                        this.child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .h(metrics::ROW_HEIGHT)
                                        .flex()
                                        .items_center()
                                        .type_style(TypeStyle::UiStrong)
                                        .text_color(colors.text)
                                        .child("Recent"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .mx(-metrics::SPACE_2)
                                        .children(recent),
                                ),
                        )
                    }),
            )
            .children(self.dialog.as_ref().map(|(dialog, _)| dialog.clone()))
    }
}
