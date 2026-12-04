//! The welcome page (DESIGN.md §8, *Welcome page*): the mark and name, ways
//! to start, and the recent projects drawn as artboards that select like
//! layers. Each time it opens, Claude's cursor arrives at the mark once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{
    Animation, AnimationExt, AnyElement, AnyWindowHandle, App, Context, DismissEvent, Entity,
    FocusHandle, Focusable, IntoElement, ObjectFit, Role, SharedString, Subscription, Task, Window,
    WindowHandle, canvas, div, fill, img, point, prelude::*, size,
};

use crate::{
    actor::{Actor, ActorCursor},
    app::{self, FocusNext, FocusPrevious},
    commands,
    components::{Button, ButtonKind, Dialog, IconButton, Mark, button::focus_handle_for, mark},
    dates,
    icons::Icon,
    keymap, recent_projects,
    seams::RecentProject,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion},
    thumbnail::{self, ProjectPicture},
    window_state,
};

/// Pixels per point of the project pictures, for sharp high-density screens.
const PICTURE_SCALE: f32 = 2.;

/// What the welcome page asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StartChoice {
    /// Create a project (the folder panel asks where).
    New,
    /// Open a project folder (the folder panel asks which).
    Open,
    /// Create the sample project (the folder panel asks where).
    Sample,
    /// Open this recent project.
    Recent(PathBuf),
}

/// How far Claude's one arrival at the mark has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrival {
    /// Not yet in sight.
    Awaited,
    /// Its cursor is on its way.
    Travelling,
    /// At the mark, saying it is done.
    Done,
    /// Fading out.
    Leaving,
    /// Gone; its anchor stays filled.
    Gone,
}

impl Arrival {
    fn has_arrived(self) -> bool {
        matches!(self, Self::Done | Self::Leaving | Self::Gone)
    }
}

/// The welcome page view.
pub struct StartScreen {
    focus_handle: FocusHandle,
    recent: Vec<RecentProject>,
    /// Pictures of the recent projects, as they are drawn.
    pictures: HashMap<PathBuf, ProjectPicture>,
    /// The project under the pointer.
    hovered: Option<usize>,
    arrival: Arrival,
    dialog: Option<(Entity<Dialog>, Subscription)>,
    _arriving: Task<()>,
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
        // With motion reduced Claude is simply there already.
        let arrival = if cx.reduce_motion() {
            Arrival::Gone
        } else {
            Arrival::Awaited
        };
        let arriving = match arrival {
            Arrival::Awaited => arrive(cx),
            _ => Task::ready(()),
        };
        Self {
            focus_handle: cx.focus_handle(),
            recent,
            pictures: HashMap::new(),
            hovered: None,
            arrival,
            dialog: None,
            _arriving: arriving,
        }
    }

    fn forget(&mut self, folder: &Path, cx: &mut Context<Self>) {
        recent_projects::forget(folder);
        self.recent = recent_projects::load();
        self.hovered = None;
        cx.notify();
    }

    /// The mark and name, with Claude's cursor while it is in sight.
    fn render_hero(&self, cx: &App) -> impl IntoElement + use<> {
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_4)
            .child(Mark::new(metrics::MARK_HERO).claude_present(self.arrival.has_arrived()))
            .child(mark::name(cx))
            .children(self.render_arrival(cx))
    }

    /// Claude's cursor on its way to the mark, at it, or fading.
    fn render_arrival(&self, cx: &App) -> Option<AnyElement> {
        let claude = Actor::agent("Claude");
        let to = Mark::claude_anchor(metrics::MARK_HERO);
        let from = to + point(metrics::ARRIVAL_FROM_X, metrics::ARRIVAL_FROM_Y);
        let layer = div().absolute().top_0().left_0();
        let done =
            move || ActorCursor::new(&Actor::agent("Claude"), to).status(Some("done".into()));
        Some(match self.arrival {
            Arrival::Awaited | Arrival::Gone => return None,
            Arrival::Travelling => layer
                .with_animation(
                    "arrival-travel",
                    Animation::new(motion::ARRIVAL_TRAVEL).with_easing(motion::ease),
                    move |layer, progress| {
                        let at = from + (to - from) * progress;
                        layer.child(ActorCursor::new(&claude, at))
                    },
                )
                .into_any_element(),
            Arrival::Done => layer.child(done()).into_any_element(),
            Arrival::Leaving => layer
                .with_animation(
                    "arrival-leave",
                    Animation::new(Theme::of(cx).duration(motion::DURATION_2))
                        .with_easing(motion::ease),
                    move |layer, progress| layer.child(done().opacity(1. - progress)),
                )
                .into_any_element(),
        })
    }

    /// One recent project, drawn as an artboard: its name, its picture, where
    /// it is and when it was opened. Hovering or focusing it selects it.
    fn render_recent(
        &self,
        index: usize,
        project: &RecentProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = gpui::ElementId::from(("recent", index));
        let focus = focus_handle_for(&id, window, cx);
        let selected = self.hovered == Some(index) || focus.contains_focused(window, cx);
        let colors = *Theme::of(cx).colors();
        let folder = project.folder.clone();
        let forgotten = project.folder.clone();
        let picture = self.pictures.get(&project.folder);
        let location = project.location();
        let opened = project
            .opened
            .map(|time| SharedString::from(format!("opened {}", dates::when(time))));
        let spoken = format!(
            "{}, in {location}{}",
            project.name,
            opened
                .as_ref()
                .map(|opened| format!(", {opened}"))
                .unwrap_or_default()
        );
        let detail = |text: SharedString| {
            div()
                .truncate()
                .type_style(TypeStyle::Label)
                .text_color(colors.text_2)
                .child(text)
        };

        let header = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .h(metrics::HIT_TARGET)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .type_style(TypeStyle::Ui)
                    .text_color(if selected {
                        colors.accent
                    } else {
                        colors.text_2
                    })
                    .child(project.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .opacity(if selected { 1. } else { 0. })
                    .child(
                        IconButton::new(("forget", index), Icon::Close, "Remove from recent")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.forget(&forgotten, cx)
                            })),
                    ),
            );

        let artboard = div()
            .relative()
            .w(metrics::PROJECT_PICTURE_WIDTH)
            .h(metrics::PROJECT_PICTURE_HEIGHT)
            .child(
                div()
                    .size_full()
                    .overflow_hidden()
                    .bg(colors.surface)
                    .border(metrics::HAIRLINE)
                    .border_color(colors.rule)
                    .children(
                        picture
                            .and_then(|picture| picture.image.clone())
                            .map(|image| img(image).size_full().object_fit(ObjectFit::Cover)),
                    ),
            )
            .when(selected, |this| {
                this.child(selection(picture.map(|picture| picture.pages), cx))
            });

        div()
            .id(id)
            .role(Role::Button)
            .aria_label(spoken)
            .track_focus(&focus)
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .w(metrics::PROJECT_PICTURE_WIDTH)
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(index);
                } else if this.hovered == Some(index) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose(&StartChoice::Recent(folder.clone()), window, cx)
            }))
            .child(header)
            .child(artboard)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pt(metrics::SPACE_1)
                    .child(detail(location))
                    .children(opened.map(detail)),
            )
    }

    fn choose(&mut self, choice: &StartChoice, window: &mut Window, cx: &mut Context<Self>) {
        let screen = window.window_handle();
        let open = move |folder: PathBuf, cx: &mut App| match crate::workspace::open(&folder, cx) {
            // The project window takes over; the welcome window is done.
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
            // After this click: a window cannot close itself from inside
            // its own update.
            StartChoice::Recent(folder) => {
                let folder = folder.clone();
                cx.defer(move |cx| open(folder, cx));
            }
            StartChoice::New => commands::prompt_for_new_project(open, cx),
            StartChoice::Open => commands::prompt_for_project(open, cx),
            StartChoice::Sample => commands::prompt_for_sample_project(open, cx),
        }
    }

    /// Shows `message` in a dialog over the welcome page.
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

/// A selected project, marked as a selected layer is: an outline, four
/// handles and a badge with its page count.
fn selection(pages: Option<usize>, cx: &App) -> impl IntoElement + use<> {
    let colors = *Theme::of(cx).colors();
    let inset = -metrics::HANDLE / 2.;
    let handle = || {
        div()
            .absolute()
            .size(metrics::HANDLE)
            .bg(colors.surface_raised)
            .border(metrics::HAIRLINE)
            .border_color(colors.accent)
    };
    let badge = pages.map(|pages| {
        let words = match pages {
            1 => "1 page".to_owned(),
            pages => format!("{pages} pages"),
        };
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(-metrics::TAG_HEIGHT / 2.)
            .flex()
            .justify_center()
            .child(
                div()
                    .px(metrics::TAG_PADDING)
                    .h(metrics::TAG_HEIGHT)
                    .flex()
                    .items_center()
                    .bg(colors.accent)
                    .type_style(TypeStyle::Tag)
                    .text_color(colors.on_accent)
                    .child(words),
            )
    });
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border(metrics::HAIRLINE)
        .border_color(colors.accent)
        .child(handle().top(inset).left(inset))
        .child(handle().top(inset).right(inset))
        .child(handle().bottom(inset).left(inset))
        .child(handle().bottom(inset).right(inset))
        .children(badge)
}

/// The dot grid behind the page.
fn dots(cx: &App) -> impl IntoElement + use<> {
    let color = Theme::of(cx).colors().rule_strong;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let dot = size(metrics::HAIRLINE, metrics::HAIRLINE);
            let mut y = metrics::DOT_SPACING;
            while y < bounds.size.height {
                let mut x = metrics::DOT_SPACING;
                while x < bounds.size.width {
                    let at = bounds.origin + point(x, y);
                    window.paint_quad(fill(gpui::Bounds::new(at, dot), color));
                    x += metrics::DOT_SPACING;
                }
                y += metrics::DOT_SPACING;
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Walks Claude's arrival through its steps.
fn arrive(cx: &mut Context<StartScreen>) -> Task<()> {
    let steps = [
        (motion::ARRIVAL_PAUSE, Arrival::Travelling),
        (motion::ARRIVAL_TRAVEL, Arrival::Done),
        (motion::DONE_STATUS, Arrival::Leaving),
        (motion::DURATION_2, Arrival::Gone),
    ];
    cx.spawn(async move |screen, cx| {
        for (wait, next) in steps {
            cx.background_executor().timer(wait).await;
            let moved = screen.update(cx, |screen, cx| {
                screen.arrival = next;
                cx.notify();
            });
            if moved.is_err() {
                break;
            }
        }
    })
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

/// Brings the welcome page forward, opening its window if there is none
/// (`app.welcome`).
pub fn show(cx: &mut App) {
    let screen = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<StartScreen>());
    match screen {
        Some(screen) => {
            screen
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        }
        None => {
            open(cx);
        }
    }
}

/// Opens a window with the welcome page.
pub fn open(cx: &mut App) -> WindowHandle<StartScreen> {
    let bounds = window_state::centered(
        gpui::size(
            metrics::WELCOME_WINDOW_WIDTH,
            metrics::WELCOME_WINDOW_HEIGHT,
        ),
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
    .expect("the welcome window should open")
}

/// Shows `message` on the welcome page in `window`, or on a new one when
/// `window` is not one.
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let projects = self.recent.clone();
        let recent: Vec<_> = projects
            .iter()
            .enumerate()
            .map(|(index, project)| {
                self.render_recent(index, project, window, cx)
                    .into_any_element()
            })
            .collect();
        let choose = |choice: StartChoice| {
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.choose(&choice, window, cx)
            })
        };
        let actions = div()
            .flex()
            .gap(metrics::SPACE_2)
            .child(
                Button::new("new-project", "New project")
                    .kind(ButtonKind::Primary)
                    .in_dialog()
                    .on_click(choose(StartChoice::New)),
            )
            .child(
                Button::new("open-project", "Open project")
                    .in_dialog()
                    .on_click(choose(StartChoice::Open)),
            )
            .child(
                Button::new("sample-project", "Sample project")
                    .in_dialog()
                    .on_click(choose(StartChoice::Sample)),
            );
        let projects = if recent.is_empty() {
            div()
                .type_style(TypeStyle::Body)
                .text_color(colors.text_2)
                .child("Open a project folder, or start a new one.")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .type_style(TypeStyle::UiStrong)
                        .text_color(colors.text)
                        .child("Recent"),
                )
                .child(
                    // Room around the grid for a selection's handles, which
                    // the scrolled box would otherwise cut.
                    div()
                        .id("recent-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .mx(-metrics::SPACE_2)
                        .px(metrics::SPACE_2)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(metrics::SPACE_5)
                                .pb(metrics::SPACE_3)
                                .children(recent),
                        ),
                )
                .into_any_element()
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
            .justify_center()
            .bg(colors.canvas)
            .child(dots(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(metrics::WELCOME_WIDTH + metrics::SPACE_2 * 2.)
                    .px(metrics::SPACE_2)
                    .h_full()
                    .pt(metrics::SPACE_7)
                    .pb(metrics::SPACE_4)
                    .gap(metrics::SPACE_5)
                    .when(self.recent.is_empty(), |this| this.justify_center())
                    .child(self.render_hero(cx))
                    .child(actions)
                    .child(projects),
            )
            .children(self.dialog.as_ref().map(|(dialog, _)| dialog.clone()))
    }
}
