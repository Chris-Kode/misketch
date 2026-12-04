//! The thread list (DESIGN.md §8, *Thread row*): the *New thread* row, then
//! one 40px row per thread in the agent's order, each with its title, the
//! time of its last activity and its live status line. The list is one tab
//! stop with its own keys (§11): Up and Down move the selected row, Enter
//! opens it, F2 renames it, Delete or Backspace asks to delete it and the
//! context-menu key opens its menu.

use gpui::{
    AnyElement, App, ClickEvent, Context, IntoElement, KeyBinding, MouseButton, MouseDownEvent,
    Role, Window, actions, div, prelude::*,
};
use serde_json::Value;

use super::{Shown, ThreadsPanel, can_stop, delete_item, stop_item, thread_items};
use crate::{
    agent::{self, ThreadId, ThreadStatus, ThreadSummary},
    commands,
    components::{EmptyState, IconButton, Menu, Row, ScrollArea, row::rename_field},
    icons::Icon,
    keymap::RunCommand,
    theme::{PresenceColor, Theme, ThemeStyled, TypeStyle, metrics},
};

actions!(
    thread_list,
    [
        SelectNextThread,
        SelectPreviousThread,
        OpenSelectedThread,
        RenameSelectedThread,
        DeleteSelectedThread,
        OpenSelectedThreadMenu
    ]
);

/// The key context of the Agent tab while it shows the list.
pub(super) const KEY_CONTEXT: &str = "ThreadList";

/// Shown in the empty list and in a thread with no messages (DESIGN.md
/// §10).
pub(super) const EMPTY: &str =
    "Ask Claude to change this file. You see its cursor and every change as it works.";

/// Binds the list's keys. Call once at startup.
pub(super) fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNextThread, context),
        KeyBinding::new("up", SelectPreviousThread, context),
        KeyBinding::new("enter", OpenSelectedThread, context),
        KeyBinding::new("f2", RenameSelectedThread, context),
        KeyBinding::new("delete", DeleteSelectedThread, context),
        KeyBinding::new("backspace", DeleteSelectedThread, context),
        KeyBinding::new("menu", OpenSelectedThreadMenu, context),
        KeyBinding::new("shift-f10", OpenSelectedThreadMenu, context),
    ]);
}

impl ThreadsPanel {
    /// The rows in the order shown: the agent's order, except that while a
    /// row is hovered, renamed or has its menu open the rows keep their
    /// places (new threads still come in at the top).
    fn list_rows(&mut self, cx: &App) -> Vec<ThreadSummary> {
        let mut rows = self.agent.read(cx).threads(cx);
        let hold = self.hovered.is_some() || self.renaming.is_some() || self.menu.is_open();
        if hold {
            rows.sort_by_key(|row| self.list_order.iter().position(|id| *id == row.id));
        }
        self.list_order = rows.iter().map(|row| row.id).collect();
        rows
    }

    pub(super) fn render_list(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let rows = self.list_rows(cx);
        let new_thread = Row::new("new-thread", "New thread")
            .icon(Icon::Plus)
            .shortcut("cmd-alt-n")
            .on_click(cx.listener(|this, _, window, cx| {
                this.run_command(&RunCommand::new("thread.new"), window, cx)
            }));
        let problem = agent::claude_problem(cx);
        // With threads, what is wrong still shows, above them.
        let problem_line = problem
            .clone()
            .filter(|_| !rows.is_empty())
            .map(|text| problem_line(text, cx));
        let content = if rows.is_empty() {
            let working = problem.is_none();
            let selected = !self.selection(cx).is_empty();
            let line = EmptyState::new(problem.unwrap_or_else(|| EMPTY.to_owned())).marked();
            match (working, selected) {
                (true, true) => line.rows(quick_action_rows()),
                (true, false) => line.rows(example_rows()),
                (false, _) => line,
            }
            .into_any_element()
        } else {
            let rows: Vec<AnyElement> = rows.iter().map(|row| self.render_row(row, cx)).collect();
            ScrollArea::new("thread-list")
                .track_scroll(&self.list_scroll)
                .children(rows)
                .into_any_element()
        };
        let usage = self.agent.read(cx).usage(None).map(|spent| {
            div()
                .flex_none()
                .px(metrics::PANEL_PADDING)
                .py(metrics::SPACE_1)
                .child(super::usage_line(format!("All threads · {spent}"), cx))
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(new_thread)
            .children(problem_line)
            .child(div().flex_1().min_h_0().child(content))
            .children(usage)
    }

    fn render_row(&self, summary: &ThreadSummary, cx: &mut Context<Self>) -> AnyElement {
        let colors = *Theme::of(cx).colors();
        let id = summary.id;
        let selected = self.highlighted == Some(id);
        let menu_open = self.menu_open_for(id);
        let show_more = self.hovered == Some(id) || menu_open;
        let pinned = summary.pin.is_some();
        // Read as "title, status, time" (DESIGN.md §11).
        let spoken = format!(
            "{}{}, {}, {}",
            summary.title,
            if pinned { ", pinned" } else { "" },
            summary.status.words(),
            crate::dates::when(summary.last_activity)
        );
        let row = div()
            .id(("thread-row", id.0))
            .role(Role::ListItem)
            .aria_label(spoken)
            .aria_selected(selected)
            .relative()
            .flex()
            .flex_col()
            .justify_center()
            .flex_none()
            .h(metrics::THREAD_ROW_HEIGHT)
            .px(metrics::PANEL_PADDING)
            .py(metrics::SPACE_1)
            .cursor_pointer()
            .when(selected, |this| this.bg(colors.accent_wash))
            .when(!selected, |this| {
                this.hover(|style| style.bg(colors.surface_hover))
                    .when(menu_open, |this| this.bg(colors.surface_hover))
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(id);
                } else if this.hovered == Some(id) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() >= 2 {
                    this.start_rename(id, window, cx);
                } else {
                    this.show(id, window, cx);
                    this.opened_by_click = Some(id);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.open_row_menu(id, Some(event.position), window, cx)
                }),
            );
        if let Some(input) = self.rename_input(id) {
            return row.child(rename_field(input, cx)).into_any_element();
        }
        let name = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(metrics::SPACE_1)
            .when(pinned, |this| {
                this.child(
                    Icon::Pin
                        .element()
                        .size(metrics::SPACE_3)
                        .text_color(colors.text_2),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .type_style(if selected {
                        TypeStyle::UiStrong
                    } else {
                        TypeStyle::Ui
                    })
                    .text_color(colors.text)
                    .child(summary.title.clone()),
            );
        let title = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .child(name)
            .child(
                div()
                    .flex_none()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .when(show_more, |this| this.invisible())
                    .child(crate::dates::when(summary.last_activity)),
            );
        let more = show_more.then(|| {
            div()
                .absolute()
                .top_0()
                .right(metrics::SPACE_2)
                .child(
                    IconButton::new(("thread-row-more", id.0), Icon::More, "More")
                        .menu_open(menu_open)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_row_menu(id, None, window, cx)
                        })),
                )
                .children(self.render_menu(id, cx))
        });
        row.child(title)
            .child(status_line(summary, cx))
            .children(more)
            .into_any_element()
    }

    /// Opens a row's menu: Open, Rename, Show comment, Follow, Stop, then
    /// Delete thread….
    fn open_row_menu(
        &mut self,
        id: ThreadId,
        position: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(summary) = self.agent.read(cx).summary_of(id, cx) else {
            return;
        };
        self.highlighted = Some(id);
        let panel = cx.weak_entity();
        let menu = Menu::build(window, cx, move |menu| {
            let open = panel.clone();
            let menu = menu.item("Open", move |window, cx| {
                let _ = open.update(cx, |this, cx| this.show(id, window, cx));
            });
            let mut menu = thread_items(menu, &summary, &panel);
            if can_stop(&summary) {
                // No shortcut: `⌘.` stops the open thread, not this row's.
                menu = stop_item(menu, &summary, &panel);
            }
            delete_item(menu.separator(), &summary, &panel)
        });
        self.open_menu(id, menu, position, window, cx);
    }

    /// Moves the selected row by `step`, stopping at the ends.
    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.list_order.is_empty() {
            return;
        }
        let current = self
            .highlighted
            .and_then(|id| self.list_order.iter().position(|row| *row == id));
        let next = match current {
            Some(index) => (index as isize + step).clamp(0, self.list_order.len() as isize - 1),
            None => 0,
        } as usize;
        self.highlighted = Some(self.list_order[next]);
        self.list_scroll.scroll_to_item(next);
        cx.notify();
    }

    pub(super) fn select_next(
        &mut self,
        _: &SelectNextThread,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(1, cx);
    }

    pub(super) fn select_previous(
        &mut self,
        _: &SelectPreviousThread,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(-1, cx);
    }

    pub(super) fn open_selected(
        &mut self,
        _: &OpenSelectedThread,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.highlighted.filter(|_| self.shown == Shown::List) {
            self.show(id, window, cx);
        }
    }

    pub(super) fn rename_selected(
        &mut self,
        _: &RenameSelectedThread,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_command(&RunCommand::new("thread.rename"), window, cx);
    }

    pub(super) fn delete_selected(
        &mut self,
        _: &DeleteSelectedThread,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_command(&RunCommand::new("thread.delete"), window, cx);
    }

    pub(super) fn open_selected_menu(
        &mut self,
        _: &OpenSelectedThreadMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.highlighted {
            self.open_row_menu(id, None, window, cx);
        }
    }
}

/// The quick actions about the selection, as rows named as their commands.
fn quick_action_rows() -> impl Iterator<Item = Row> {
    commands::quick_actions()
        .enumerate()
        .map(|(index, (name, arguments))| {
            let arguments: Value = serde_json::from_str(arguments).unwrap_or_default();
            Row::new(("quick-action", index), name)
                .panel_text()
                .on_click(move |_, window, cx| {
                    let run = RunCommand::with_arguments("thread.quick_action", arguments.clone());
                    window.dispatch_action(Box::new(run), cx);
                })
        })
}

/// The example requests, as rows of their own words.
pub(super) fn example_rows() -> impl Iterator<Item = Row> {
    commands::example_requests()
        .enumerate()
        .map(|(index, (words, arguments))| {
            let arguments: Value = serde_json::from_str(arguments).unwrap_or_default();
            Row::new(("example", index), words)
                .panel_text()
                .on_click(move |_, window, cx| {
                    let run = RunCommand::with_arguments("thread.example", arguments.clone());
                    window.dispatch_action(Box::new(run), cx);
                })
        })
}

/// Why Claude cannot work, over the rows: the warning icon and the text in
/// `--danger` (DESIGN.md §8, *Thread row*).
fn problem_line(text: String, cx: &App) -> impl IntoElement + use<> {
    let colors = Theme::of(cx).colors();
    div()
        .flex()
        .flex_none()
        .gap(metrics::SPACE_1)
        .px(metrics::PANEL_PADDING)
        .py(metrics::SPACE_2)
        .type_style(TypeStyle::Body)
        .text_color(colors.danger)
        .child(
            // Centered on the first line of text.
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(TypeStyle::Body.font().line_height)
                .child(Icon::Warning),
        )
        .child(div().flex_1().min_w_0().child(text))
}

/// A row's status line in mono (DESIGN.md §8, *Thread row*). While the
/// thread works: the agent's square marker, then the activity (which
/// truncates first) and the count and seconds (which always show).
fn status_line(summary: &ThreadSummary, cx: &App) -> impl IntoElement + use<> {
    let colors = *Theme::of(cx).colors();
    let line = div()
        .flex()
        .items_center()
        .min_w_0()
        .type_style(TypeStyle::Label)
        .text_color(colors.text_2);
    match &summary.status {
        ThreadStatus::Working(progress) => {
            let words = progress.words();
            let rest = words
                .strip_prefix(progress.activity.as_str())
                .unwrap_or_default()
                .to_owned();
            line.gap(metrics::SPACE_1)
                .child(
                    div()
                        .flex_none()
                        .size(metrics::AGENT_MARKER)
                        .bg(PresenceColor::Agent.fill()),
                )
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .child(div().min_w_0().truncate().child(progress.activity.clone()))
                        .child(div().flex_none().whitespace_nowrap().child(rest)),
                )
        }
        ThreadStatus::NeedsAnswer => line
            .text_color(colors.text)
            .child(div().min_w_0().truncate().child(summary.status.words())),
        status => line.child(div().min_w_0().truncate().child(status.words())),
    }
}
