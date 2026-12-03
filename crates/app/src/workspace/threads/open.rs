//! The open thread (DESIGN.md §7.4, §8 *Open thread*): your messages as
//! quiet filled blocks, Claude's replies as plain text, each with the
//! controls that apply to it, kept scrolled to the newest while a reply
//! streams.

use chrono::{Datelike, Local, TimeZone};
use gpui::{
    AnyElement, App, Context, Hsla, ImageSource, IntoElement, SharedString, Stateful, div, point,
    prelude::*, px,
};
use misketch_core::NodeId;
use misketch_editor::RunId;
use serde_json::json;

use super::{
    ThreadsEvent, ThreadsPanel,
    composer::{Thumbnail, image_tooltip},
    list::EMPTY,
};
use crate::{
    agent::{self, Author, MessageView, Progress, QueuedId, ThreadView},
    components::{Button, ButtonKind, EmptyState, RichText, ScrollArea, Span, tooltip::Tooltip},
    icons::Icon,
    keymap::RunCommand,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

/// Where a message sits in its thread: sent (with its index), or queued
/// (with its id).
#[derive(Clone, Copy)]
enum Place {
    Sent(usize),
    Queued(QueuedId),
}

impl ThreadsPanel {
    /// The open thread's messages, or the empty state line for a thread
    /// with none.
    pub(super) fn render_open(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = self
            .open_id()
            .and_then(|id| self.agent.read(cx).thread(id, cx));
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
        if messages.is_empty() {
            let text = agent::claude_problem(cx).unwrap_or_else(|| EMPTY.to_owned());
            return EmptyState::new(text).into_any_element();
        }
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

    /// One message and what goes under it.
    fn render_message(
        &self,
        view: &ThreadView,
        message: &MessageView,
        place: Place,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = *Theme::of(cx).colors();
        let key: SharedString = match place {
            Place::Sent(index) => format!("message-{index}").into(),
            Place::Queued(queued) => format!("queued-{}", queued.0).into(),
        };
        let mut parts: Vec<AnyElement> = Vec::new();
        match message.author {
            Author::You => {
                let color = match place {
                    Place::Sent(_) => colors.text,
                    Place::Queued(_) => colors.text_2,
                };
                parts.push(self.render_your_block(message, color, cx));
            }
            Author::Claude if !message.text.is_empty() => {
                parts.push(
                    timed("reply", message.time)
                        .child(message_text(message, colors.text, cx))
                        .into_any_element(),
                );
            }
            Author::Claude => {}
        }
        self.push_progress(&mut parts, view, message, cx);
        let buttons = self.resting_buttons(&mut parts, view, message, cx);
        if !buttons.is_empty() {
            parts.push(controls().children(buttons).into_any_element());
        }
        if let Place::Queued(queued) = place {
            parts.push(self.render_queued_line(view, queued, cx));
        }
        div()
            .id(key)
            .flex()
            .flex_col()
            .min_w_0()
            .gap(metrics::SPACE_1)
            .px(metrics::PANEL_PADDING)
            .children(parts)
            .into_any_element()
    }

    /// Your message: a filled block with its text in `color`, layer tags
    /// and all, and its images.
    fn render_your_block(
        &self,
        message: &MessageView,
        color: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = *Theme::of(cx).colors();
        let text = (!message.text.is_empty()).then(|| {
            div()
                .type_style(TypeStyle::Body)
                .text_color(color)
                .child(self.tagged_text(message, cx))
        });
        let images = (!message.images.is_empty()).then(|| {
            let thumbnails = message.images.iter().enumerate().map(|(index, image)| {
                Thumbnail::new(
                    ("image", index),
                    ImageSource::from(image.path.clone()),
                    image_tooltip(&image.name, image.size),
                )
            });
            div()
                .flex()
                .flex_wrap()
                .gap(metrics::SPACE_1)
                .children(thumbnails)
        });
        timed("yours", message.time)
            .flex()
            .flex_col()
            .gap(metrics::SPACE_2)
            .p(metrics::SPACE_2)
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .children(text)
            .children(images)
            .into_any_element()
    }

    /// A sent message's text with its layer tags: pressing one selects its
    /// layers that still exist, hovering outlines them on the canvas. A tag
    /// whose layers are all gone is `--text-2` and does nothing.
    fn tagged_text(&self, message: &MessageView, cx: &mut Context<Self>) -> RichText {
        let colors = *Theme::of(cx).colors();
        let document = self.session.read(cx).editor().document();
        let layers: Vec<Vec<NodeId>> = message
            .tags
            .iter()
            .map(|tag| {
                tag.layers
                    .iter()
                    .copied()
                    .filter(|layer| document.node(*layer).is_some())
                    .collect()
            })
            .collect();
        let spans = message
            .tags
            .iter()
            .zip(&layers)
            .map(|(tag, existing)| Span {
                range: tag.range(),
                color: existing.is_empty().then_some(colors.text_2),
                filled: true,
                pressable: !existing.is_empty(),
                ..Span::default()
            })
            .collect();
        let pressed = layers.clone();
        let session = self.session.clone();
        RichText::new("tagged", message.text.clone())
            .spans(spans)
            .on_press(move |tag, window, cx| {
                let select =
                    RunCommand::with_arguments("selection.set", json!({ "layers": pressed[tag] }));
                window.dispatch_action(Box::new(select), cx);
            })
            .on_hover(move |tag, _, cx| {
                let outlined = tag.map(|tag| layers[tag].clone()).unwrap_or_default();
                session.update(cx, |session, cx| session.set_hovered_layers(outlined, cx));
            })
    }

    /// What shows while a request runs or waits: its activity line with
    /// Follow and Stop, or the waiting note with Stop.
    fn push_progress(
        &self,
        parts: &mut Vec<AnyElement>,
        view: &ThreadView,
        message: &MessageView,
        cx: &mut Context<Self>,
    ) {
        let colors = *Theme::of(cx).colors();
        let id = view.id;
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
    }

    /// The quiet buttons of a resting message, which share one row; the
    /// line saying what its run changed goes into `parts` above them.
    fn resting_buttons(
        &self,
        parts: &mut Vec<AnyElement>,
        view: &ThreadView,
        message: &MessageView,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = *Theme::of(cx).colors();
        let id = view.id;
        let mut buttons: Vec<AnyElement> = Vec::new();
        if let Some(changes) = message.changes {
            let mut words = changes.words();
            if changes.reverted {
                words.push_str(" · reverted");
            }
            parts.push(
                div()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child(words)
                    .into_any_element(),
            );
            if let Some(run) = changes.run {
                buttons.push(
                    Button::new(("view-in-history", run.0), "View in history")
                        .kind(ButtonKind::Quiet)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ThreadsEvent::RevealRun(RunId(run.0)))
                        }))
                        .into_any_element(),
                );
                if !changes.reverted {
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
        buttons
    }

    /// Under a queued message: `queued` and Cancel.
    fn render_queued_line(
        &self,
        view: &ThreadView,
        queued: QueuedId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = *Theme::of(cx).colors();
        let id = view.id;
        div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .child(
                div()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child("queued"),
            )
            .child(
                Button::new(("cancel-queued", queued.0), "Cancel")
                    .kind(ButtonKind::Quiet)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let cancel = RunCommand::with_arguments(
                            "thread.cancel_queued",
                            json!({ "thread": id.0, "message": queued.0 }),
                        );
                        this.run_command(&cancel, window, cx)
                    })),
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

/// A message's text block, which tells when it was written on hover.
fn timed(id: &'static str, time: u64) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .min_w_0()
        .tooltip(Tooltip::builder(written_at(time), None))
        .tooltip_show_delay(motion::TOOLTIP_DELAY)
}

/// A message's text in `color`; a problem in `--danger` after the warning
/// icon.
fn message_text(message: &MessageView, color: Hsla, cx: &App) -> impl IntoElement + use<> {
    let colors = Theme::of(cx).colors();
    div()
        .flex()
        .gap(metrics::SPACE_1)
        .type_style(TypeStyle::Body)
        .text_color(if message.problem {
            colors.danger
        } else {
            color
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
        .flex_wrap()
        .items_center()
        .gap(metrics::SPACE_1)
        .ml(-metrics::SPACE_2)
}

/// When a message was written: `14:05`, with the date before today (`3 Dec
/// 14:05`).
fn written_at(time: u64) -> SharedString {
    let Some(then) = Local.timestamp_millis_opt(time as i64).single() else {
        return SharedString::default();
    };
    let clock = then.format("%H:%M");
    if then.date_naive() == Local::now().date_naive() {
        clock.to_string().into()
    } else {
        format!("{} {} {clock}", then.day(), then.format("%b")).into()
    }
}
