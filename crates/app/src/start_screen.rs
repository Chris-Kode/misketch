//! The start screen, shown when no project is open: one line of body text,
//! quiet buttons for a new or existing project, and the recent projects
//! (DESIGN.md §8 empty-state rules: no illustration).

use std::rc::Rc;

use gpui::{
    App, Context, FocusHandle, Focusable, IntoElement, SharedString, Window, div, prelude::*,
};

use crate::{
    app::{self, FocusNext, FocusPrevious},
    commands,
    components::{Button, ButtonKind, Handler, Row},
    icons::Icon,
    keymap,
    seams::RecentProject,
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
    window_state,
};

/// What the start screen asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartChoice {
    /// Create a project (the host asks where).
    New,
    /// Open a project folder (the host asks which).
    Open,
    /// Open this recent project.
    Recent(SharedString),
}

/// The start screen view.
pub struct StartScreen {
    focus_handle: FocusHandle,
    recent: Vec<RecentProject>,
    on_choose: Handler<StartChoice>,
}

impl Focusable for StartScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl StartScreen {
    /// A start screen listing `recent`, reporting choices to `on_choose`.
    pub fn new(
        recent: Vec<RecentProject>,
        on_choose: impl Fn(&StartChoice, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            recent,
            on_choose: Rc::new(on_choose),
        }
    }
}

/// Opens a window with the start screen. Choosing a project replaces it with
/// the project's workspace.
pub fn open(recent: Vec<RecentProject>, cx: &mut App) {
    let bounds = window_state::centered(
        gpui::size(metrics::WINDOW_MIN_WIDTH, metrics::WINDOW_MIN_HEIGHT),
        cx,
    );
    let options = app::window_options("misketch", bounds);
    cx.open_window(options, move |window, cx| {
        Theme::follow_system(window, cx);
        let screen = cx.new(|cx| {
            StartScreen::new(
                recent,
                |choice, window, cx| {
                    let handle = window.window_handle();
                    let show_project = move |project: SharedString, cx: &mut App| {
                        handle
                            .update(cx, |_, window, cx| {
                                window.set_window_title(&project);
                                window.replace_root(cx, |window, cx| {
                                    crate::workspace::Workspace::new(project, window, cx)
                                });
                            })
                            .ok();
                    };
                    match choice {
                        StartChoice::Recent(name) => show_project(name.clone(), cx),
                        StartChoice::New => {
                            commands::prompt_for_project("Create", show_project, cx)
                        }
                        StartChoice::Open => commands::prompt_for_project("Open", show_project, cx),
                    }
                },
                cx,
            )
        });
        let focus = screen.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        screen
    })
    .expect("the start window should open");
}

impl Render for StartScreen {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let choose = |choice: StartChoice, on_choose: Handler<StartChoice>| {
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                on_choose(&choice, window, cx)
            }
        };
        let recent = self.recent.iter().enumerate().map(|(index, project)| {
            Row::new(("recent", index), project.name.clone())
                .icon(Icon::Page)
                .trailing(project.path.clone())
                .on_click(choose(
                    StartChoice::Recent(project.name.clone()),
                    self.on_choose.clone(),
                ))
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
                                            .on_click(choose(
                                                StartChoice::New,
                                                self.on_choose.clone(),
                                            )),
                                    )
                                    .child(
                                        Button::new("open-project", "Open project")
                                            .kind(ButtonKind::Quiet)
                                            .on_click(choose(
                                                StartChoice::Open,
                                                self.on_choose.clone(),
                                            )),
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
    }
}
