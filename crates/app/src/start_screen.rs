//! The start screen, shown when no project is open: one line of body text,
//! quiet buttons for a new or existing project, and the recent projects
//! (DESIGN.md §8 empty-state rules: no illustration).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, Context, DismissEvent, Entity, FocusHandle, Focusable, IntoElement,
    RenderImage, Role, Subscription, Window, WindowHandle, div, img, prelude::*,
};

use crate::{
    app::{self, FocusNext, FocusPrevious},
    commands,
    components::{Button, ButtonKind, Dialog, IconButton},
    icons::Icon,
    keymap, recent_projects,
    seams::RecentProject,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
    thumbnail, window_state,
};

/// Pixels per point of the project pictures, for sharp high-density screens.
const PICTURE_SCALE: f32 = 2.;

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
    /// Pictures of the recent projects, as they are drawn.
    pictures: HashMap<PathBuf, Arc<RenderImage>>,
    dialog: Option<(Entity<Dialog>, Subscription)>,
}

impl Focusable for StartScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl StartScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let recent = recent_projects::load();
        draw_pictures(&recent, cx);
        Self {
            focus_handle: cx.focus_handle(),
            recent,
            pictures: HashMap::new(),
            dialog: None,
        }
    }

    fn forget(&mut self, folder: &std::path::Path, cx: &mut Context<Self>) {
        recent_projects::forget(folder);
        self.recent = recent_projects::load();
        cx.notify();
    }

    /// One recent project: its picture, name and folder, and on hover a way
    /// to take it off the list.
    fn render_recent(
        &self,
        index: usize,
        project: &RecentProject,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = *Theme::of(cx).colors();
        let folder = project.folder.clone();
        let forgotten = project.folder.clone();
        let group = gpui::SharedString::from(format!("recent-{index}"));
        let picture = div()
            .flex_none()
            .w(metrics::PROJECT_PICTURE_WIDTH)
            .h(metrics::PROJECT_PICTURE_HEIGHT)
            .rounded(radius::R2)
            .overflow_hidden()
            .bg(colors.canvas)
            .children(
                self.pictures
                    .get(&project.folder)
                    .cloned()
                    .map(|picture| img(picture).size_full().object_fit(gpui::ObjectFit::Cover)),
            );
        div()
            .id(("recent", index))
            .role(Role::Button)
            .aria_label(format!("{}, {}", project.name, project.display_path()))
            .tab_index(0)
            .group(group.clone())
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .h(metrics::THREAD_ROW_HEIGHT)
            .px(metrics::SPACE_2)
            .rounded(radius::R2)
            .cursor_pointer()
            .hover(|style| style.bg(colors.surface_hover))
            .focus_visible(|style| style.bg(colors.surface_hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose(&StartChoice::Recent(folder.clone()), window, cx)
            }))
            .child(picture)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text)
                            .child(project.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(project.display_path()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .opacity(0.)
                    .group_hover(group, |style| style.opacity(1.))
                    .child(
                        IconButton::new(("forget", index), Icon::Close, "Remove from recent")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.forget(&forgotten, cx)
                            })),
                    ),
            )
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
            StartChoice::New => commands::prompt_for_new_project(open, cx),
            StartChoice::Open => commands::prompt_for_project(open, cx),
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

/// Draws each recent project's picture off the UI thread, one after
/// another, and shows each as it is ready.
fn draw_pictures(recent: &[RecentProject], cx: &mut Context<StartScreen>) {
    let folders: Vec<PathBuf> = recent
        .iter()
        .map(|project| project.folder.clone())
        .collect();
    let width = (f32::from(metrics::PROJECT_PICTURE_WIDTH) * PICTURE_SCALE) as u32;
    let height = (f32::from(metrics::PROJECT_PICTURE_HEIGHT) * PICTURE_SCALE) as u32;
    cx.spawn(async move |screen, cx| {
        for folder in folders {
            let source = folder.clone();
            let picture = cx
                .background_executor()
                .spawn(async move { thumbnail::of_project(&source, width, height) })
                .await;
            let Some(picture) = picture else {
                continue;
            };
            let shown = screen.update(cx, |screen, cx| {
                screen.pictures.insert(folder, picture);
                cx.notify();
            });
            if shown.is_err() {
                break;
            }
        }
    })
    .detach();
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
        let projects = self.recent.clone();
        let recent: Vec<_> = projects
            .iter()
            .enumerate()
            .map(|(index, project)| self.render_recent(index, project, cx).into_any_element())
            .collect();
        let choose = |choice: StartChoice| {
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.choose(&choice, window, cx)
            })
        };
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
                                        .id("recent-list")
                                        .flex()
                                        .flex_col()
                                        .mx(-metrics::SPACE_2)
                                        .max_h(metrics::RECENT_LIST_MAX)
                                        .overflow_y_scroll()
                                        .children(recent),
                                ),
                        )
                    }),
            )
            .children(self.dialog.as_ref().map(|(dialog, _)| dialog.clone()))
    }
}
