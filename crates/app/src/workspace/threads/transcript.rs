//! A thread's messages as the open thread and the comment popover show them
//! (DESIGN.md §7.4, §8 *Open thread*): your messages as quiet filled
//! blocks, Claude's replies as plain text, each with the controls that apply
//! to it.

use std::rc::Rc;

use chrono::{Datelike, Local, TimeZone};
use gpui::{
    AnyElement, App, Entity, Hsla, ImageSource, IntoElement, Role, SharedString, Stateful, Window,
    div, prelude::*,
};
use misketch_core::NodeId;
use misketch_editor::{ActorKind, Message as Said, RunId};
use serde_json::{Value, json};

use super::{
    composer::{Thumbnail, image_tooltip},
    steps::Steps,
};
use crate::{
    agent::{self, Agent, Author, MessageView, QueuedId, ThreadId, ThreadView},
    components::{Button, ButtonKind, ReplyText, RichText, Span, tooltip::Tooltip},
    icons::Icon,
    keymap::RunCommand,
    session::Session,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

/// What `View in history` runs.
pub(crate) type RevealRun = Rc<dyn Fn(RunId, &mut Window, &mut App)>;

/// Where a message sits in its thread: sent (with its index), or queued
/// (with its id).
#[derive(Clone, Copy)]
enum Place {
    Sent(usize),
    Queued(QueuedId),
}

/// What a thread's messages stand on, which sets how your block is filled.
#[derive(Clone, Copy)]
pub(crate) enum Ground {
    /// A docked panel.
    Panel,
    /// A floating surface, as the comment popover.
    Floating,
}

/// Draws a thread's messages. Their controls run the thread commands and
/// reach the agent directly, so they work wherever they are drawn.
pub(crate) struct Transcript {
    /// The project, for what its layer tags name.
    pub session: Entity<Session>,
    /// The project's threads.
    pub agent: Entity<Agent>,
    /// Shows a run in the history panel.
    pub reveal_run: RevealRun,
    /// What the messages are drawn on.
    pub ground: Ground,
}

impl Transcript {
    /// The messages of `view`, sent then queued, oldest first.
    pub(crate) fn messages(&self, view: &ThreadView, cx: &App) -> Vec<AnyElement> {
        let sent = view
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| (Place::Sent(index), message));
        let queued = view
            .queued
            .iter()
            .filter_map(|message| message.queued.map(|id| (Place::Queued(id), message)));
        sent.chain(queued)
            .map(|(place, message)| self.render_message(view, message, place, cx))
            .collect()
    }

    /// One message and what goes under it.
    fn render_message(
        &self,
        view: &ThreadView,
        message: &MessageView,
        place: Place,
        cx: &App,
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
                        .child(if message.problem {
                            message_text(message, colors.text, cx).into_any_element()
                        } else {
                            div()
                                .type_style(TypeStyle::Body)
                                .text_color(colors.text)
                                .child(ReplyText::new("text", message.text.clone()))
                                .into_any_element()
                        })
                        .into_any_element(),
                );
            }
            Author::Claude => {}
        }
        if let Some(line) = &message.steps {
            parts.push(Steps::new(("steps", view.id.0), line.clone()).into_any_element());
        }
        self.push_progress(&mut parts, view, message, cx);
        let buttons = self.resting_buttons(view, message, cx);
        if !buttons.is_empty() {
            parts.push(controls().children(buttons).into_any_element());
        }
        if let Place::Queued(queued) = place {
            parts.push(self.render_queued_line(view, queued, cx));
        }
        let speaker = match message.author {
            Author::You => "You",
            Author::Claude => "Claude",
        };
        div()
            .id(key)
            .role(Role::Article)
            .aria_label(format!("{speaker}: {}", message.text))
            .flex()
            .flex_col()
            .min_w_0()
            .gap(metrics::SPACE_1)
            .children(parts)
            .into_any_element()
    }

    /// Your message: a filled block with its text in `color`, layer tags
    /// and all, and its images.
    fn render_your_block(&self, message: &MessageView, color: Hsla, cx: &App) -> AnyElement {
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
        your_block(timed("yours", message.time), self.ground, cx)
            .children(text)
            .children(images)
            .into_any_element()
    }

    /// A sent message's text with its layer tags: pressing one selects its
    /// layers that still exist, hovering outlines them on the canvas. A tag
    /// whose layers are all gone is `--text-2` and does nothing.
    fn tagged_text(&self, message: &MessageView, cx: &App) -> RichText {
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

    /// What shows while a request runs or waits: the working reply's Follow
    /// and Stop, or the waiting note with Stop.
    fn push_progress(
        &self,
        parts: &mut Vec<AnyElement>,
        view: &ThreadView,
        message: &MessageView,
        cx: &App,
    ) {
        let colors = *Theme::of(cx).colors();
        let id = view.id;
        if message.working {
            let mut controls = controls();
            if view.can_follow {
                controls = controls.child(
                    Button::new("follow", "Follow")
                        .kind(ButtonKind::Quiet)
                        .on_click({
                            let agent = self.agent.clone();
                            move |_, _, cx| agent.update(cx, |agent, cx| agent.follow(id, cx))
                        }),
                );
            }
            parts.push(controls.child(stop_button(id)).into_any_element());
        }
        if message.waiting {
            parts.push(
                div()
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text_2)
                    .child(agent::waiting_note())
                    .into_any_element(),
            );
            parts.push(controls().child(stop_button(view.id)).into_any_element());
        }
    }

    /// The quiet buttons of a resting message, which share one row.
    fn resting_buttons(
        &self,
        view: &ThreadView,
        message: &MessageView,
        cx: &App,
    ) -> Vec<AnyElement> {
        let id = view.id;
        let mut buttons: Vec<AnyElement> = Vec::new();
        if let Some(changes) = message.changes
            && let Some(run) = changes.run
        {
            if !changes.reverted {
                buttons.push(
                    Button::new(("show-changes", run.0), "Show changes")
                        .kind(ButtonKind::Quiet)
                        .on_click(run_command("history.select_run", json!({ "run": run.0 })))
                        .into_any_element(),
                );
            }
            buttons.push(
                Button::new(("view-in-history", run.0), "View in history")
                    .kind(ButtonKind::Quiet)
                    .on_click({
                        let reveal = self.reveal_run.clone();
                        move |_, window, cx| reveal(run, window, cx)
                    })
                    .into_any_element(),
            );
            if !changes.reverted {
                buttons.push(
                    Button::new(("compare-run", run.0), "Compare")
                        .kind(ButtonKind::Quiet)
                        .on_click(run_command("run.compare", json!({ "run": run.0 })))
                        .into_any_element(),
                );
                buttons.push(
                    Button::new(("revert-run", run.0), "Revert run")
                        .kind(ButtonKind::Quiet)
                        .on_click({
                            let agent = self.agent.clone();
                            move |_, _, cx| agent.update(cx, |agent, cx| agent.revert_run(run, cx))
                        })
                        .into_any_element(),
                );
            }
        }
        if message.can_dismiss {
            buttons.push(
                Button::new("dismiss", "Dismiss")
                    .kind(ButtonKind::Quiet)
                    .on_click(run_command("thread.dismiss", json!({ "thread": id.0 })))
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
                    .on_click(run_command("thread.retry", json!({ "thread": id.0 })))
                    .into_any_element(),
            );
        }
        buttons
    }

    /// Under a queued message: `queued` and Cancel.
    fn render_queued_line(&self, view: &ThreadView, queued: QueuedId, cx: &App) -> AnyElement {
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
                    .on_click(run_command(
                        "thread.cancel_queued",
                        json!({ "thread": id.0, "message": queued.0 }),
                    )),
            )
            .into_any_element()
    }
}

/// Something said at a comment that has no thread, in the same styles. `index`
/// tells it from its neighbours.
pub(crate) fn said_message(index: usize, said: &Said, cx: &App) -> AnyElement {
    let colors = *Theme::of(cx).colors();
    let text = div()
        .type_style(TypeStyle::Body)
        .text_color(colors.text)
        .child(said.body.clone());
    let message = timed("said", said.time);
    let message = match said.author_kind {
        // Only the comment popover shows what was said without a thread.
        ActorKind::Human => your_block(message, Ground::Floating, cx),
        ActorKind::Agent => message,
    };
    div()
        .id(("said-message", index))
        .child(message.child(text))
        .into_any_element()
}

/// `message` as one of yours: a quiet filled block.
fn your_block(message: Stateful<gpui::Div>, ground: Ground, cx: &App) -> Stateful<gpui::Div> {
    let colors = Theme::of(cx).colors();
    message
        .flex()
        .flex_col()
        .gap(metrics::SPACE_2)
        .p(metrics::SPACE_2)
        .rounded(radius::R2)
        .bg(match ground {
            Ground::Panel => colors.surface_raised,
            Ground::Floating => colors.surface_hover,
        })
}

/// Stop for thread `id`'s working run or waiting request.
fn stop_button(id: ThreadId) -> impl IntoElement {
    Button::new("stop", "Stop")
        .kind(ButtonKind::Quiet)
        .on_click(run_command("thread.stop", json!({ "thread": id.0 })))
}

/// A click that runs the command `command` with `arguments`.
fn run_command<E>(
    command: &'static str,
    arguments: Value,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    move |_, window, cx| {
        let run = RunCommand::with_arguments(command, arguments.clone());
        window.dispatch_action(Box::new(run), cx);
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
