//! The open thread (DESIGN.md §6 *Threads region*, §7.4, §8 *Open thread*):
//! the model line under the title row, then the messages as left-aligned
//! rows that begin with the avatar and name, each with the controls that
//! apply to it, kept scrolled to the newest while a reply streams.

use chrono::TimeZone;
use gpui::{
    AnyElement, App, Context, ImageSource, IntoElement, SharedString, div, point, prelude::*, px,
};
use misketch_editor::RunId;
use serde_json::json;

use super::{
    ThreadsEvent, ThreadsPanel,
    composer::{ChipView, Thumbnail, image_tooltip},
    list::EMPTY,
};
use crate::{
    actor::{Actor, Avatar},
    agent::{self, Author, Changes, MessageView, Progress, QueuedId, ThreadView},
    components::{Button, ButtonKind, EmptyState, ScrollArea},
    icons::Icon,
    keymap::RunCommand,
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// Where a message sits in its thread: sent (with its index), or queued
/// (with its id).
#[derive(Clone, Copy)]
enum Place {
    Sent(usize),
    Queued(QueuedId),
}

impl ThreadsPanel {
    /// The open thread under the title row: the model line, then its
    /// messages (or the empty state line for a thread with none).
    pub(super) fn render_open(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = *Theme::of(cx).colors();
        let view = self
            .open_id()
            .and_then(|id| self.agent.read(cx).thread(id, cx));
        let model = match &view {
            Some(view) => view.model_name.clone(),
            None => agent::new_thread_choice(cx).model.label().to_lowercase(),
        };
        let messages: Vec<AnyElement> =
            view.iter()
                .flat_map(|view| {
                    let sent = view
                        .messages
                        .iter()
                        .enumerate()
                        .map(|(index, message)| (Place::Sent(index), message));
                    let queued = view.queued.iter().filter_map(|message| {
                        message.queued.map(|id| (Place::Queued(id), message))
                    });
                    sent.chain(queued)
                        .map(|(place, message)| self.render_message(view, message, place, cx))
                        .collect::<Vec<_>>()
                })
                .collect();
        let content = if messages.is_empty() {
            let text = agent::claude_problem(cx).unwrap_or_else(|| EMPTY.to_owned());
            EmptyState::new(text).into_any_element()
        } else {
            ScrollArea::new("thread-messages")
                .track_scroll(&self.messages_scroll)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(metrics::SPACE_4)
                        .pt(metrics::SPACE_2)
                        .pb(metrics::SPACE_3)
                        .children(messages),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex_none()
                    .px(metrics::PANEL_PADDING)
                    .pb(metrics::SPACE_1)
                    .truncate()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child(model),
            )
            .child(div().flex_1().min_h_0().child(content))
    }

    /// Scrolls to the newest message when one arrives or the reply grows.
    pub(super) fn follow_newest(&mut self, cx: &App) {
        let view = self
            .open_id()
            .and_then(|id| self.agent.read(cx).thread(id, cx));
        let seen = view.map_or((0, 0), |view| {
            (
                view.messages.len() + view.queued.len(),
                view.messages.last().map_or(0, |message| message.text.len()),
            )
        });
        if seen != self.seen {
            self.seen = seen;
            self.messages_scroll.set_offset(point(px(0.), px(f32::MIN)));
        }
    }

    fn render_message(
        &self,
        view: &ThreadView,
        message: &MessageView,
        place: Place,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = *Theme::of(cx).colors();
        let author = match message.author {
            Author::You => Actor::human("You", 0),
            Author::Claude => Actor::agent("Claude"),
        };
        let queued = matches!(place, Place::Queued(_));
        let mut time = clock(message.time).to_string();
        if queued {
            time.push_str(" · queued");
        }
        let header = div()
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
                    .flex()
                    .gap(metrics::SPACE_1)
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child(time)
                    .when_some(message.comment, |this, comment| {
                        this.child("·").child(
                            div()
                                .id("in-a-comment")
                                .text_color(colors.accent)
                                .cursor_pointer()
                                .hover(|style| style.underline())
                                .child("in a comment")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(ThreadsEvent::ShowComment(comment))
                                })),
                        )
                    }),
            );
        let text = (!message.text.is_empty()).then(|| {
            div()
                .flex()
                .gap(metrics::SPACE_1)
                .type_style(TypeStyle::Body)
                .text_color(if message.problem {
                    colors.danger
                } else if queued {
                    colors.text_2
                } else {
                    colors.text
                })
                .when(message.problem, |this| {
                    // Centered on the first line of text.
                    this.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(TypeStyle::Body.font().line_height)
                            .child(Icon::Warning),
                    )
                })
                .child(div().flex_1().min_w_0().child(message.text.clone()))
        });
        let id = view.id;
        let mut parts: Vec<AnyElement> = Vec::new();
        if let Some(progress) = &message.activity {
            parts.push(activity_line(progress, cx).into_any_element());
            let mut controls = controls();
            if view.can_follow {
                controls = controls.child(
                    Button::new("follow", "Follow")
                        .kind(ButtonKind::Quiet)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.agent.update(cx, |agent, cx| agent.follow(id, cx))
                        })),
                );
            }
            parts.push(controls.child(self.stop_button(cx)).into_any_element());
        }
        if message.waiting {
            parts.push(
                div()
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text_2)
                    .child(agent::waiting_note())
                    .into_any_element(),
            );
            parts.push(controls().child(self.stop_button(cx)).into_any_element());
        }
        // The quiet buttons of a resting message share one row.
        let mut buttons: Vec<AnyElement> = Vec::new();
        if let Some(changes) = message.changes {
            parts.push(changes_line(changes, cx));
            if let Some(run) = changes.run.filter(|_| !changes.reverted) {
                buttons.push(
                    Button::new(("revert-run", run.0), "Revert run")
                        .kind(ButtonKind::Quiet)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.agent.update(cx, |agent, cx| agent.revert_run(run, cx))
                        }))
                        .into_any_element(),
                );
            }
        }
        if message.can_dismiss {
            buttons.push(
                Button::new("dismiss", "Dismiss")
                    .kind(ButtonKind::Quiet)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let dismiss =
                            RunCommand::with_arguments("thread.dismiss", json!({ "thread": id.0 }));
                        this.run_command(&dismiss, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        if message.can_retry {
            // Retry cannot succeed while Claude Code cannot be found.
            let claude_missing = agent::claude_problem(cx).is_some();
            buttons.push(
                Button::new("retry", "Retry")
                    .kind(ButtonKind::Quiet)
                    .disabled(claude_missing)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let retry =
                            RunCommand::with_arguments("thread.retry", json!({ "thread": id.0 }));
                        this.run_command(&retry, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        if let Place::Queued(queued) = place {
            buttons.push(
                Button::new(("cancel-queued", queued.0), "Cancel")
                    .kind(ButtonKind::Quiet)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let cancel = RunCommand::with_arguments(
                            "thread.cancel_queued",
                            json!({ "thread": id.0, "message": queued.0 }),
                        );
                        this.run_command(&cancel, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        if !buttons.is_empty() {
            parts.push(controls().children(buttons).into_any_element());
        }
        if let Some(chip) = &message.selection {
            let layers = chip.layers();
            let chip = ChipView::new(chip, self.session.read(cx).editor()).on_press(cx.listener(
                move |this, _, window, cx| {
                    let document = this.session.read(cx).editor().document();
                    let existing: Vec<_> = layers
                        .iter()
                        .copied()
                        .filter(|layer| document.node(*layer).is_some())
                        .collect();
                    if !existing.is_empty() {
                        let select = RunCommand::with_arguments(
                            "selection.set",
                            json!({ "layers": existing }),
                        );
                        window.dispatch_action(Box::new(select), cx);
                    }
                },
            ));
            parts.push(div().flex().child(chip).into_any_element());
        }
        if !message.images.is_empty() {
            let thumbnails = message.images.iter().enumerate().map(|(index, image)| {
                Thumbnail::new(
                    ("image", index),
                    ImageSource::from(image.path.clone()),
                    image_tooltip(&image.name, image.size),
                )
            });
            parts.push(
                div()
                    .flex()
                    .gap(metrics::SPACE_1)
                    .children(thumbnails)
                    .into_any_element(),
            );
        }
        let key: SharedString = match place {
            Place::Sent(index) => format!("message-{index}").into(),
            Place::Queued(queued) => format!("queued-{}", queued.0).into(),
        };
        div()
            .id(key)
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
                    .child(header)
                    .children(text)
                    .children(parts),
            )
            .into_any_element()
    }

    /// Stop for the open thread's working run or waiting request.
    fn stop_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Button::new("stop", "Stop")
            .kind(ButtonKind::Quiet)
            .on_click(cx.listener(|this, _, window, cx| {
                this.run_command(&RunCommand::new("thread.stop"), window, cx)
            }))
    }
}

/// A finished run's `N changes · view in history`, `· reverted` after a
/// revert.
fn changes_line(changes: Changes, cx: &mut Context<ThreadsPanel>) -> AnyElement {
    let colors = *Theme::of(cx).colors();
    let line = div()
        .flex()
        .items_center()
        .gap(metrics::SPACE_1)
        .type_style(TypeStyle::Label)
        .text_color(colors.text_2)
        .whitespace_nowrap()
        .min_w_0()
        .child(div().flex_none().child(changes.words()));
    let Some(run) = changes.run else {
        return line.into_any_element();
    };
    line.child("·")
        .child(
            div()
                .id(("view-in-history", run.0))
                .flex_none()
                .text_color(colors.accent)
                .cursor_pointer()
                .hover(|style| style.underline())
                .child("view in history")
                .on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(ThreadsEvent::RevealRun(RunId(run.0)))),
                ),
        )
        .when(changes.reverted, |this| {
            this.child(div().min_w_0().truncate().child("· reverted"))
        })
        .into_any_element()
}

/// The working reply's activity line, `<activity> · N changes · Ns`: the
/// activity truncates first, the count and time always show.
fn activity_line(progress: &Progress, cx: &App) -> impl IntoElement + use<> {
    let colors = Theme::of(cx).colors();
    let words = progress.words();
    let rest = words
        .strip_prefix(progress.activity.as_str())
        .unwrap_or_default()
        .to_owned();
    div()
        .flex()
        .min_w_0()
        .type_style(TypeStyle::Label)
        .text_color(colors.text_2)
        .child(div().min_w_0().truncate().child(progress.activity.clone()))
        .child(div().flex_none().whitespace_nowrap().child(rest))
}

/// A row of quiet buttons 4px apart, shifted so their labels line up with
/// the text above.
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
