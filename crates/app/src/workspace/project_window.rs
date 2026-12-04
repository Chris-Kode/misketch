//! Project windows and their tabs (DESIGN.md §6, Window tabs).
//!
//! A project window hosts one or more open projects, each a [`Workspace`]
//! with its own session, panels, thread and agent; one is shown at a time.
//! The tabs are the app's own, not the system's: projects open as tabs of
//! the current window, can move to a window of their own and merge back.
//! A tab that is not shown is not painted, but its session and agent go
//! on working, and the strip marks a tab whose agent is at work.
//!
//! Everything here reaches the window through its root view, so callers
//! only name a window (or nothing) and never see the tabs.
//!
//! Whenever the tabs change, the windows and their tabs are kept
//! ([`recent_projects::remember_open`]), so the next launch reopens them
//! ([`reopen`]).

use std::path::Path;

use gpui::{
    AnyElement, App, Context, Entity, EntityId, MouseButton, SharedString, Subscription, Window,
    WindowHandle, WindowId, div, prelude::*,
};

use super::Workspace;
use crate::{
    agent::Agent,
    app,
    components::IconButton,
    icons::Icon,
    recent_projects::{self, OpenWindow},
    session::Session,
    theme::{PresenceColor, Theme, ThemeStyled, TypeStyle, metrics},
    window_state,
};

/// The root view of a project window.
pub struct ProjectWindow {
    tabs: Vec<Tab>,
    /// The index of the tab shown.
    shown: usize,
}

/// One open project in a project window.
struct Tab {
    workspace: Entity<Workspace>,
    session: Entity<Session>,
    agent: Entity<Agent>,
    _agent_changed: Subscription,
}

/// Opens `session` as a new tab of the current project window (the active
/// one, else any), or in a new window when there is none.
pub(super) fn open_tab(session: Entity<Session>, cx: &mut App) {
    let target = cx
        .active_window()
        .and_then(|window| window.downcast::<ProjectWindow>())
        .or_else(|| project_windows(cx).into_iter().next());
    if let Some(window) = target {
        let added = window.update(cx, {
            let session = session.clone();
            move |root, window, cx| {
                root.add(session, window, cx);
                window.activate_window();
            }
        });
        if added.is_ok() {
            return;
        }
    }
    open_window(session, cx);
}

/// Brings forward the tab showing the project in `folder`, if one is open.
/// Returns whether one was.
pub(super) fn reveal(folder: &Path, cx: &mut App) -> bool {
    let wanted = canonical(folder);
    let found = project_windows(cx).into_iter().find_map(|window| {
        let root = window.read(cx).ok()?;
        let index = root
            .tabs
            .iter()
            .position(|tab| canonical(tab.session.read(cx).folder()) == wanted)?;
        Some((window, index))
    });
    let Some((window, index)) = found else {
        return false;
    };
    window
        .update(cx, |root, window, cx| {
            root.show(index, window, cx);
            window.activate_window();
        })
        .is_ok()
}

/// Brings forward the project in `folder` and runs `change` on it. Does
/// nothing when it is not open.
pub(super) fn with_project(
    folder: &Path,
    cx: &mut App,
    change: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) {
    if !reveal(folder, cx) {
        return;
    }
    let wanted = canonical(folder);
    let found = project_windows(cx).into_iter().find_map(|window| {
        let root = window.read(cx).ok()?;
        let tab = root
            .tabs
            .iter()
            .find(|tab| canonical(tab.session.read(cx).folder()) == wanted)?;
        Some((window, tab.workspace.clone()))
    });
    if let Some((window, workspace)) = found {
        // The window may have closed meanwhile.
        let _ = window.update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| change(workspace, window, cx))
        });
    }
}

/// Shows `message` as an error dialog over the project shown in the active
/// project window (else in any). Gives the message back when no project
/// window is open.
pub(super) fn show_error(message: String, cx: &mut App) -> Result<(), String> {
    let active = cx
        .active_window()
        .and_then(|window| window.downcast::<ProjectWindow>());
    let Some(window) = active.or_else(|| project_windows(cx).into_iter().next()) else {
        return Err(message);
    };
    let shown = window.update(cx, |root, window, cx| {
        let workspace = root.tabs.get(root.shown).map(|tab| tab.workspace.clone());
        if let Some(workspace) = workspace {
            workspace.update(cx, |workspace, cx| {
                workspace.show_error(message, window, cx)
            });
        }
    });
    shown.map_err(|_| "The project window closed.".to_string())
}

/// Whether `workspace` is the project its window shows. Projects in other
/// tabs keep working but leave the shared menu bar alone.
pub(super) fn is_shown(workspace: EntityId, window: &Window, cx: &App) -> bool {
    let Some(Some(root)) = window.root::<ProjectWindow>() else {
        return true;
    };
    let root = root.read(cx);
    root.tabs
        .get(root.shown)
        .is_none_or(|tab| tab.workspace.entity_id() == workspace)
}

/// Shows the tab after the shown one, wrapping around (`window.next_tab`).
pub fn select_next_tab(window: &Window, cx: &mut App) {
    with_root(window, cx, |root, window, cx| {
        let next = (root.shown + 1) % root.tabs.len();
        root.show(next, window, cx);
    });
}

/// Shows the tab before the shown one, wrapping around
/// (`window.previous_tab`).
pub fn select_previous_tab(window: &Window, cx: &mut App) {
    with_root(window, cx, |root, window, cx| {
        let previous = (root.shown + root.tabs.len() - 1) % root.tabs.len();
        root.show(previous, window, cx);
    });
}

/// Closes the shown tab, and the window with its last tab (`window.close`).
/// Any other window simply closes.
pub fn close_tab(window: &mut Window, cx: &mut App) {
    if !matches!(window.root::<ProjectWindow>(), Some(Some(_))) {
        window.remove_window();
        return;
    }
    with_root(window, cx, |root, window, cx| {
        root.close(root.shown, window, cx)
    });
}

/// Moves the shown tab to a window of its own
/// (`window.move_tab_to_new_window`). A window with one tab stays as it is.
pub fn move_tab_to_new_window(window: &Window, cx: &mut App) {
    with_root(window, cx, |root, window, cx| {
        if root.tabs.len() < 2 {
            return;
        }
        let tab = root.remove(root.shown, window, cx);
        open_window(tab.session, cx);
    });
}

/// Moves the tabs of every other project window into this one, after its
/// own, and closes those windows (`window.merge_all_windows`).
pub fn merge_all_windows(window: &Window, cx: &mut App) {
    let this = window.window_handle().window_id();
    with_root(window, cx, move |root, window, cx| {
        for other in project_windows(cx) {
            if other.window_id() == this {
                continue;
            }
            let sessions = other
                .read(cx)
                .map(|other| other.tabs.iter().map(|tab| tab.session.clone()).collect())
                .unwrap_or_else(|_| Vec::new());
            for session in sessions {
                let tab = Tab::new(session, window, cx);
                root.tabs.push(tab);
            }
            other.update(cx, |_, window, _| window.remove_window()).ok();
        }
        let shown = root.shown;
        root.show(shown, window, cx);
    });
}

/// The tab strip for the window `window` (DESIGN.md §6), or `None` while it
/// holds one project. The shown project draws it under its top bar.
pub(super) fn tab_strip(window: &Window, cx: &App) -> Option<AnyElement> {
    let Some(Some(root)) = window.root::<ProjectWindow>() else {
        return None;
    };
    let state = root.read(cx);
    let count = state.tabs.len();
    if count < 2 {
        return None;
    }
    let colors = *Theme::of(cx).colors();
    let tabs = state.tabs.iter().enumerate().map(|(index, tab)| {
        let shown = index == state.shown;
        let working = !shown && tab.agent.read(cx).is_working();
        let title: SharedString = tab.session.read(cx).name().to_string().into();
        let group: SharedString = format!("project-tab-{index}").into();
        let (select, middle_close, close) = (root.clone(), root.clone(), root.clone());
        div()
            .id(group.clone())
            .group(group.clone())
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_center()
            .gap(metrics::SPACE_1)
            .px(metrics::SPACE_6)
            .when(index + 1 < count, |this| {
                this.border_r(metrics::HAIRLINE).border_color(colors.rule)
            })
            .type_style(TypeStyle::Ui)
            .map(|this| {
                if shown {
                    this.bg(colors.surface_raised).text_color(colors.text)
                } else {
                    this.text_color(colors.text_2)
                        .hover(|style| style.bg(colors.surface_hover))
                }
            })
            // Tabs act on the press, as system tabs do.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                select.update(cx, |root, cx| root.show(index, window, cx));
            })
            .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                cx.stop_propagation();
                middle_close.update(cx, |root, cx| root.close(index, window, cx));
            })
            .child(div().truncate().child(title))
            .when(working, |this| {
                this.child(
                    div()
                        .flex_none()
                        .size(metrics::AGENT_MARKER)
                        .bg(PresenceColor::Agent.fill()),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(metrics::SPACE_1)
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .opacity(0.)
                    .group_hover(group, |style| style.opacity(1.))
                    // Runs before the tab's own press, which it then stops.
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        close.update(cx, |root, cx| root.close(index, window, cx));
                    })
                    .child(IconButton::new(
                        SharedString::from(format!("close-project-tab-{index}")),
                        Icon::Close,
                        "Close tab",
                    )),
            )
    });
    Some(
        div()
            .flex()
            .flex_none()
            .h(metrics::ROW_HEIGHT)
            .border_b(metrics::HAIRLINE)
            .border_color(colors.rule)
            .children(tabs)
            .into_any_element(),
    )
}

/// Reopens the project windows the app had when it last quit, each with
/// its tabs and its shown tab. A project that cannot be opened now is left
/// out, and its problem shown once the others are open.
pub(super) fn reopen(windows: Vec<OpenWindow>, cx: &mut App) {
    let mut problems = Vec::new();
    for kept in windows {
        let mut handle: Option<WindowHandle<ProjectWindow>> = None;
        let mut opened = 0;
        let mut shown = 0;
        for (index, folder) in kept.tabs.iter().enumerate() {
            let session = match Session::open(folder, cx) {
                Ok(session) => session,
                Err(error) => {
                    problems.push(error.to_string());
                    continue;
                }
            };
            if index <= kept.shown {
                shown = opened;
            }
            opened += 1;
            match handle {
                Some(window) => {
                    let _ = window.update(cx, |root, window, cx| root.add(session, window, cx));
                }
                None => handle = Some(open_window(session, cx)),
            }
        }
        if let Some(window) = handle {
            let _ = window.update(cx, |root, window, cx| root.show(shown, window, cx));
        }
    }
    for problem in problems {
        super::show_error(problem, cx);
    }
}

/// Keeps every project window's tabs for the next launch, leaving out the
/// window `closing` (it is going away). Runs after the current update, so
/// the window being changed is read as it ends up.
fn remember_open_tabs(closing: Option<WindowId>, cx: &mut App) {
    cx.defer(move |cx| {
        let windows: Vec<OpenWindow> = project_windows(cx)
            .into_iter()
            .filter(|window| Some(window.window_id()) != closing)
            .filter_map(|window| {
                let root = window.read(cx).ok()?;
                let tabs: Vec<std::path::PathBuf> = root
                    .tabs
                    .iter()
                    .map(|tab| canonical(tab.session.read(cx).folder()))
                    .collect();
                (!tabs.is_empty()).then_some(OpenWindow {
                    tabs,
                    shown: root.shown,
                })
            })
            .collect();
        recent_projects::remember_open(&windows);
    });
}

/// Opens a new project window showing `session`.
fn open_window(session: Entity<Session>, cx: &mut App) -> WindowHandle<ProjectWindow> {
    let title = session.read(cx).name().to_string();
    let bounds = window_state::restore(
        gpui::size(
            metrics::WINDOW_DEFAULT_WIDTH,
            metrics::WINDOW_DEFAULT_HEIGHT,
        ),
        cx,
    );
    let options = app::own_title_bar_drag(app::window_options(&title, bounds));
    cx.open_window(options, move |window, cx| {
        Theme::follow_system(window, cx);
        cx.new(|cx| ProjectWindow::new(session, window, cx))
    })
    .expect("the project window should open")
}

/// Every open project window.
fn project_windows(cx: &App) -> Vec<WindowHandle<ProjectWindow>> {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<ProjectWindow>())
        .collect()
}

/// Runs `change` on `window`'s tabs once the current update is over: tab
/// commands arrive from inside the shown project, which cannot be replaced
/// while it is busy. Does nothing in a window that is not a project window.
fn with_root(
    window: &Window,
    cx: &mut App,
    change: impl FnOnce(&mut ProjectWindow, &mut Window, &mut Context<ProjectWindow>) + 'static,
) {
    let Some(Some(root)) = window.root::<ProjectWindow>() else {
        return;
    };
    window.defer(cx, move |window, cx| {
        root.update(cx, |root, cx| {
            if !root.tabs.is_empty() {
                change(root, window, cx);
            }
        });
    });
}

fn canonical(folder: &Path) -> std::path::PathBuf {
    folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf())
}

impl ProjectWindow {
    fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Closing the window keeps unsaved work: every project saves now.
        let root = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            if let Some(root) = root.upgrade() {
                let sessions: Vec<Entity<Session>> = root
                    .read(cx)
                    .tabs
                    .iter()
                    .map(|tab| tab.session.clone())
                    .collect();
                for session in sessions {
                    session.update(cx, |session, _| session.save_now());
                }
            }
            remember_open_tabs(Some(window.window_handle().window_id()), cx);
            true
        });
        let tab = Tab::new(session, window, cx);
        let mut root = Self {
            tabs: vec![tab],
            shown: 0,
        };
        root.show(0, window, cx);
        root
    }

    /// Adds `session` as the last tab and shows it.
    fn add(&mut self, session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = Tab::new(session, window, cx);
        self.tabs.push(tab);
        self.show(self.tabs.len() - 1, window, cx);
    }

    /// Shows tab `index`: its project takes the window, its title, the
    /// keyboard and the menu bar.
    fn show(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        self.shown = index;
        window.set_window_title(tab.session.read(cx).name());
        tab.workspace
            .update(cx, |workspace, cx| workspace.bring_forward(window, cx));
        remember_open_tabs(None, cx);
        cx.notify();
    }

    /// Closes tab `index` after saving its project; the last tab closes
    /// the window.
    fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        let tab = self.remove(index, window, cx);
        tab.session.update(cx, |session, _| session.save_now());
    }

    /// Takes tab `index` out and shows a neighbour; the window closes when
    /// it was the last tab.
    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let tab = self.tabs.remove(index);
        if self.tabs.is_empty() {
            remember_open_tabs(Some(window.window_handle().window_id()), cx);
            window.remove_window();
            return tab;
        }
        if index < self.shown || self.shown >= self.tabs.len() {
            self.shown -= 1;
        }
        self.show(self.shown, window, cx);
        tab
    }
}

impl Tab {
    fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<ProjectWindow>) -> Self {
        let agent = Agent::for_session(&session, cx);
        let agent_changed = cx.observe(&agent, |_, _, cx| cx.notify());
        let workspace = cx.new(|cx| Workspace::new(session.clone(), window, cx));
        Self {
            workspace,
            session,
            agent,
            _agent_changed: agent_changed,
        }
    }
}

impl Render for ProjectWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(self.tabs.get(self.shown).map(|tab| tab.workspace.clone()))
    }
}
