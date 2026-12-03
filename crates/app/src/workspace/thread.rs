//! The Thread panel (DESIGN.md §7.4): the conversation with Claude as
//! left-aligned rows that begin with the avatar and name (never bubbles),
//! the working run's status line and controls, and a composer.
//!
//! The panel shows one thread of the project's [`Agent`]: the one opened
//! last, or the most recently active. Sending, stopping and reverting go to
//! the agent. A message that changed the file ends with
//! `N changes · view in history`, which asks the owner to reveal the run.

use chrono::TimeZone;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ScrollHandle,
    SharedString, Subscription, Task, WeakEntity, Window, div, point, prelude::*, px,
};
use misketch_editor::RunId;
use std::time::Duration;

use crate::{
    actor::{Actor, Avatar},
    agent::{self, Agent, Author, MessageView, Origin, Progress, Request, ThreadId, ThreadView},
    components::{Button, ButtonKind, EmptyState, IconButton, ScrollArea, TextArea, TextAreaEvent},
    icons::Icon,
    session::Session,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// What the thread asks its owner to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadEvent {
    /// Show this run in the history panel (`view in history`).
    RevealRun(u64),
    /// Open the MCP servers settings.
    OpenMcpSettings,
}

/// The thread of one project window.
pub struct ThreadPanel {
    agent: Entity<Agent>,
    /// The thread shown; `None` shows the most recently active one, or an
    /// empty new thread after "New conversation".
    open: Option<ThreadId>,
    /// "New conversation" was chosen: the next message starts a thread.
    fresh: bool,
    weak_self: WeakEntity<Self>,
    focus_handle: FocusHandle,
    composer: Entity<TextArea>,
    scroll: ScrollHandle,
    /// Message count and reply length at the last render, to keep the view
    /// pinned to the newest text while it streams.
    seen: (usize, usize),
    _subscriptions: Vec<Subscription>,
    _ticking: Task<()>,
}

impl EventEmitter<ThreadEvent> for ThreadPanel {}

impl Focusable for ThreadPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ThreadPanel {
    /// The thread of `session`'s project, continuing its saved conversation.
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let agent = Agent::for_session(&session, cx);
        let composer = cx.new(|cx| {
            let mut area = TextArea::new(window, cx);
            area.set_placeholder("Ask Claude");
            area
        });
        let typing = cx.subscribe_in(
            &composer,
            window,
            |this, _, event, window, cx| match event {
                TextAreaEvent::Submitted => this.send(cx),
                TextAreaEvent::Cancelled => window.focus(&this.focus_handle, cx),
                TextAreaEvent::Changed => cx.notify(),
            },
        );
        let conversation = cx.observe(&agent, |this, _, cx| {
            this.follow_newest(cx);
            cx.notify();
        });
        // The status line counts seconds while Claude works.
        let ticking = cx.spawn(async move |panel: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = panel.update(cx, |panel, cx| {
                    if panel.agent.read(cx).is_working() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let mut panel = Self {
            agent,
            open: None,
            fresh: false,
            weak_self: cx.weak_entity(),
            focus_handle: cx.focus_handle(),
            composer,
            scroll: ScrollHandle::new(),
            seen: (0, 0),
            _subscriptions: vec![typing, conversation],
            _ticking: ticking,
        };
        panel.follow_newest(cx);
        panel
    }

    /// Starts a new thread with `request` from the command bar's "Ask
    /// Claude", and shows it.
    pub fn ask_in_new_thread(&mut self, request: &str, cx: &mut Context<Self>) {
        let request = Request::new(request);
        let started = self.agent.update(cx, |agent, cx| {
            agent.start_thread(Origin::CommandBar, request, cx)
        });
        if started.is_some() {
            self.open = started;
            self.fresh = false;
        }
        cx.notify();
    }

    /// Sends the composer's `request`: in the shown thread, or in a new one.
    fn ask(&mut self, request: &str, cx: &mut Context<Self>) {
        let request = Request::new(request);
        match self.shown(cx) {
            Some(id) => self
                .agent
                .update(cx, |agent, cx| agent.send(id, request, cx)),
            None => {
                let started = self.agent.update(cx, |agent, cx| {
                    agent.start_thread(Origin::ThreadPanel, request, cx)
                });
                self.open = started;
                self.fresh = false;
            }
        }
        cx.notify();
    }

    /// The thread shown.
    fn shown(&self, cx: &App) -> Option<ThreadId> {
        if self.fresh {
            return None;
        }
        let agent = self.agent.read(cx);
        self.open
            .filter(|id| agent.summary_of(*id, cx).is_some())
            .or_else(|| agent.threads(cx).first().map(|summary| summary.id))
    }

    fn view(&self, cx: &App) -> Option<ThreadView> {
        let id = self.shown(cx)?;
        self.agent.read(cx).thread(id, cx)
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.composer.update(cx, |input, cx| input.set_text("", cx));
        self.ask(&text, cx);
    }

    /// Scrolls to the bottom when a message arrives or the reply grows.
    fn follow_newest(&mut self, cx: &App) {
        let messages = self.view(cx).map(|view| view.messages).unwrap_or_default();
        let seen = (
            messages.len(),
            messages.last().map_or(0, |message| message.text.len()),
        );
        if seen != self.seen {
            self.seen = seen;
            self.scroll.set_offset(point(px(0.), px(f32::MIN)));
        }
    }

    fn render_message(
        &self,
        thread: ThreadId,
        message: &MessageView,
        cx: &App,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let author = match message.author {
            Author::You => Actor::human("You", 0),
            Author::Claude => Actor::agent("Claude"),
        };
        let working = message.activity.is_some();
        let progress = message.activity.clone();
        let text = if message.text.is_empty() && working {
            None
        } else {
            Some(message.text.clone())
        };

        div()
            .flex()
            .gap(metrics::SPACE_2)
            .px(metrics::PANEL_PADDING)
            .child(Avatar::new(&author))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(metrics::SPACE_1)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(metrics::SPACE_2)
                            .h(metrics::AVATAR)
                            .child(
                                div()
                                    .type_style(TypeStyle::UiStrong)
                                    .text_color(colors.text)
                                    .child(author.name.clone()),
                            )
                            .child(
                                div()
                                    .type_style(TypeStyle::Label)
                                    .text_color(colors.text_2)
                                    .child(clock(message.time)),
                            )
                            .when(message.comment.is_some(), |this| {
                                this.child(
                                    div()
                                        .type_style(TypeStyle::Label)
                                        .text_color(colors.text_2)
                                        .child("· in a comment"),
                                )
                            }),
                    )
                    .when_some(text, |this, text| {
                        this.child(
                            div()
                                .flex()
                                .gap(metrics::SPACE_1)
                                .type_style(TypeStyle::Body)
                                .text_color(if message.problem {
                                    colors.danger
                                } else {
                                    colors.text
                                })
                                .when(message.problem, |this| {
                                    this.child(
                                        div()
                                            .flex_none()
                                            .pt(metrics::HAIRLINE)
                                            .child(Icon::Warning),
                                    )
                                })
                                .child(div().flex_1().min_w_0().child(text)),
                        )
                    })
                    .when_some(progress, |this, progress| {
                        this.child(self.render_progress(thread, progress, cx))
                    })
                    .when_some(message.changes, |this, changes| match changes.run {
                        Some(run) => this.child(self.render_changes(
                            changes.count,
                            run,
                            changes.reverted,
                            cx,
                        )),
                        None => this,
                    }),
            )
    }

    /// The working run: a mono status line with a changing count, then
    /// Stop and Follow (DESIGN.md §7.3, §7.5). No spinner.
    fn render_progress(&self, thread: ThreadId, progress: Progress, cx: &App) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        let stop = self.agent.downgrade();
        let follow = self.agent.downgrade();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child(progress.words()),
            )
            .child(
                controls()
                    .child(
                        Button::new("thread-follow", "Follow")
                            .kind(ButtonKind::Quiet)
                            .on_click(move |_, _, cx| {
                                let _ = follow.update(cx, |agent, cx| agent.follow(thread, cx));
                            }),
                    )
                    .child(
                        Button::new("thread-stop", "Stop")
                            .kind(ButtonKind::Quiet)
                            .on_click(move |_, _, cx| {
                                let _ = stop.update(cx, |agent, cx| agent.stop(thread, cx));
                            }),
                    ),
            )
    }

    /// `N changes · view in history`, and Revert run.
    fn render_changes(
        &self,
        changes: usize,
        run: RunId,
        reverted: bool,
        cx: &App,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let count = match changes {
            1 => "1 change ·".to_owned(),
            count => format!("{count} changes ·"),
        };
        let thread = self.agent.downgrade();
        let reveal = self.weak();
        let summary = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .type_style(TypeStyle::Label)
            .text_color(colors.text_2)
            .child(count)
            .child(
                div()
                    .id(("view-in-history", run.0))
                    .text_color(colors.accent)
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .child("view in history")
                    .on_click(move |_, _, cx| {
                        let _ = reveal.update(cx, |_, cx| cx.emit(ThreadEvent::RevealRun(run.0)));
                    }),
            )
            .when(reverted, |this| this.child("· reverted"));
        div()
            .flex()
            .flex_col()
            .child(summary)
            .when(!reverted, |this| {
                this.child(
                    controls().child(
                        Button::new(("revert-run", run.0), "Revert run")
                            .kind(ButtonKind::Quiet)
                            .on_click(move |_, _, cx| {
                                let _ = thread.update(cx, |agent, cx| agent.revert_run(run, cx));
                            }),
                    ),
                )
            })
    }

    fn weak(&self) -> WeakEntity<Self> {
        self.weak_self.clone()
    }

    fn render_empty(&self, cx: &App) -> impl IntoElement {
        let text = agent::claude_problem(cx).unwrap_or_else(|| {
            "Ask Claude to change this file. You see its cursor and every change as it works."
                .to_owned()
        });
        EmptyState::new(text)
    }

    fn render_header(&self) -> impl IntoElement {
        let new = self.weak();
        let settings = self.weak();
        div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(metrics::SPACE_1)
            .px(metrics::PANEL_PADDING)
            .pb(metrics::SPACE_2)
            .child(
                Button::new("thread-mcp", "MCP servers")
                    .kind(ButtonKind::Quiet)
                    .on_click(move |_, _, cx| {
                        let _ = settings.update(cx, |_, cx| cx.emit(ThreadEvent::OpenMcpSettings));
                    }),
            )
            .child(
                Button::new("thread-new", "New conversation")
                    .kind(ButtonKind::Quiet)
                    .on_click(move |_, _, cx| {
                        let _ = new.update(cx, |panel, cx| {
                            panel.fresh = true;
                            cx.notify();
                        });
                    }),
            )
    }
}

/// A row of quiet buttons whose labels line up with the text above.
fn controls() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(metrics::SPACE_1)
        .ml(-metrics::SPACE_2)
}

/// Time of day in mono, `12:04`.
fn clock(time: u64) -> SharedString {
    chrono::Local
        .timestamp_millis_opt(time as i64)
        .single()
        .map(|time| time.format("%H:%M").to_string())
        .unwrap_or_default()
        .into()
}

impl Render for ThreadPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let focused = self.composer.read(cx).is_focused(window);
        let empty = self.composer.read(cx).text().trim().is_empty();
        let view = if self.fresh { None } else { self.view(cx) };
        let messages: Vec<_> = view
            .iter()
            .flat_map(|view| {
                view.messages
                    .iter()
                    .chain(&view.queued)
                    .map(|message| self.render_message(view.id, message, cx).into_any_element())
            })
            .collect();
        let has_messages = !messages.is_empty();
        let entity = cx.entity();
        div()
            .id("thread")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .when(has_messages, |this| this.child(self.render_header()))
            .child(div().flex_1().min_h_0().map(|this| {
                if has_messages {
                    this.child(
                        ScrollArea::new("thread-scroll")
                            .track_scroll(&self.scroll)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(metrics::SPACE_4)
                                    .pb(metrics::SPACE_3)
                                    .children(messages),
                            ),
                    )
                } else {
                    this.child(self.render_empty(cx))
                }
            }))
            .child(
                div()
                    .flex_none()
                    .px(metrics::PANEL_PADDING)
                    .pb(metrics::SPACE_3)
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(metrics::SPACE_1)
                            .min_h(metrics::CONTROL_HEIGHT_DIALOG)
                            .py(metrics::HAIRLINE)
                            .pl(metrics::SPACE_2)
                            .pr(metrics::HAIRLINE)
                            .rounded(radius::R2)
                            .bg(colors.surface_raised)
                            .border_1()
                            .border_color(colors.rule)
                            .when(focused, |this| this.focus_ring(theme))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .type_style(TypeStyle::Body)
                                    .text_color(colors.text)
                                    .child(self.composer.clone()),
                            )
                            .child(
                                IconButton::new("send", Icon::Send, "Send")
                                    .shortcut("enter")
                                    .disabled(empty)
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |thread, cx| thread.send(cx))
                                    }),
                            ),
                    ),
            )
    }
}
