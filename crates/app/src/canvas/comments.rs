//! Comments on the canvas (DESIGN.md §7.4, §8 *Comment popover*): a pin for
//! each comment on your page, drawn as its author's avatar with the pin
//! point at its bottom-left corner, and the popover of the open thread or of
//! a new comment being written. While the thread an @Claude started there
//! works, waits or needs an answer, the popover shows Claude's block: its
//! status with Stop (Dismiss for a question) and Open thread. Resolved
//! comments show only when `view.resolved_comments` is on.
//!
//! The canvas view owns the popover's input and runs the comment commands;
//! this module places and draws.

use std::rc::Rc;

use chrono::TimeZone;
use gpui::{
    AnyElement, App, Entity, IntoElement, Pixels, Point as ScreenPoint, SharedString, Window, div,
    point, prelude::*,
};
use misketch_core::NodeId;
use misketch_core::geometry::Point;
use misketch_editor::{ActorKind, CommentAnchor, CommentId, Editor, Message};

use serde_json::json;

use super::viewport::Projection;
use crate::actor::{Actor, Avatar};
use crate::agent::{ThreadId, ThreadStatus, ThreadSummary};
use crate::components::{Button, ButtonKind, MentionList};
use crate::keymap::RunCommand;
use crate::session::Session;
use crate::theme::{PresenceColor, Theme, ThemeStyled, TypeStyle, metrics};

/// What the comment popover shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CommentTarget {
    /// A new comment pinned at a page point, on a layer if one is given.
    Draft {
        /// Where the pin goes.
        at: Point,
        /// The layer it is pinned to, if any.
        layer: Option<NodeId>,
    },
    /// An existing thread.
    Thread(CommentId),
}

/// Runs when a pin or a popover button is clicked.
pub type CommentHandler = Rc<dyn Fn(CommentId, &mut Window, &mut App)>;

/// Runs when *Open thread* is clicked, with the comment's thread.
pub type ThreadHandler = Rc<dyn Fn(ThreadId, &mut Window, &mut App)>;

/// Where comment `anchor` is on the page, if it is on `page`.
pub fn anchor_point(editor: &Editor, anchor: &CommentAnchor, page: NodeId) -> Option<Point> {
    let document = editor.document();
    match *anchor {
        CommentAnchor::Point { page: on, x, y } => (on == page).then_some(Point::new(x, y)),
        CommentAnchor::Layer { layer, x, y } => (document.page_of(layer) == Some(page))
            .then(|| document.world_transform(layer) * Point::new(x, y)),
    }
}

/// Moves your view to the pin of comment `id` (its page, centered on the
/// pin) through `page.switch` and `view.set`. Returns whether the comment
/// exists; the caller opens its popover.
pub fn reveal_pin(
    session: &Entity<Session>,
    id: CommentId,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let editor = session.read(cx).editor();
    let document = editor.document();
    let Some((page, at)) = editor
        .comments()
        .get(id)
        .and_then(|comment| match comment.anchor {
            CommentAnchor::Point { page, x, y } => Some((page, Point::new(x, y))),
            CommentAnchor::Layer { layer, x, y } => Some((
                document.page_of(layer)?,
                document.world_transform(layer) * Point::new(x, y),
            )),
        })
    else {
        return false;
    };
    let switch = RunCommand::with_arguments("page.switch", json!({ "page": page }));
    let view = RunCommand::with_arguments("view.set", json!({ "x": at.x, "y": at.y }));
    window.dispatch_action(Box::new(switch), cx);
    window.dispatch_action(Box::new(view), cx);
    true
}

/// The pins of the comments on the page of `projection`, positioned in the
/// canvas region. `open` is clicked with the comment's id.
pub fn pins(editor: &Editor, projection: &Projection, open: CommentHandler) -> Vec<AnyElement> {
    let resolved_shown = editor
        .actor(editor.you())
        .is_some_and(|you| you.view.resolved_comments);
    editor
        .comments()
        .all()
        .iter()
        .filter(|comment| resolved_shown || !comment.resolved)
        .filter_map(|comment| {
            let at = anchor_point(editor, &comment.anchor, projection.page())?;
            let corner = to_region(projection, at);
            let id = comment.id();
            let open = open.clone();
            Some(
                div()
                    .id(("comment-pin", id.0))
                    .occlude()
                    .absolute()
                    .left(corner.x)
                    .top(corner.y - metrics::AVATAR)
                    .when(comment.resolved, |this| {
                        this.opacity(metrics::IDLE_CURSOR_OPACITY)
                    })
                    .child(
                        Avatar::new(&author(&comment.message))
                            .on_click(move |_, window, cx| open(id, window, cx)),
                    )
                    .into_any_element(),
            )
        })
        .collect()
}

/// What the popover needs besides the editor.
pub struct PopoverParts {
    /// What it shows.
    pub target: CommentTarget,
    /// The field for a new comment or a reply, with its mention list.
    pub field: Entity<MentionList>,
    /// Resolves or reopens the thread.
    pub on_resolve: CommentHandler,
    /// The thread with Claude the comment started, if any; Claude's block
    /// shows while it works, waits or needs an answer.
    pub claude: Option<ThreadSummary>,
    /// Shows that thread in the Threads region.
    pub on_open_thread: ThreadHandler,
    /// How much of the canvas region's right side a panel covers (the
    /// right panel over a narrow window); the popover stays clear of it.
    pub covered_right: Pixels,
}

/// The popover of a thread or a draft, beside its pin and inside the
/// visible canvas: right of the pin, or left of it when the right side has
/// no room; level with the pin's top, or with its bottom (growing upward)
/// for a pin in the lower half of the canvas.
pub fn popover(
    editor: &Editor,
    projection: &Projection,
    parts: PopoverParts,
    cx: &App,
) -> Option<AnyElement> {
    let theme = Theme::of(cx);
    let colors = theme.colors();
    let (at, comment) = match parts.target {
        CommentTarget::Draft { at, .. } => (at, None),
        CommentTarget::Thread(id) => {
            let comment = editor.comments().get(id)?;
            (
                anchor_point(editor, &comment.anchor, projection.page())?,
                Some(comment),
            )
        }
    };
    let corner = to_region(projection, at);
    let messages = comment
        .map(|comment| {
            std::iter::once(&comment.message)
                .chain(&comment.replies)
                .map(message_row)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let claude = parts
        .claude
        .filter(|thread| {
            matches!(
                thread.status,
                ThreadStatus::Working(_) | ThreadStatus::Waiting | ThreadStatus::NeedsAnswer
            )
        })
        .map(|thread| claude_block(thread, parts.on_open_thread.clone(), cx));
    let resolve = comment.map(|comment| {
        let id = comment.id();
        let on_resolve = parts.on_resolve.clone();
        Button::new(
            "comment-resolve",
            if comment.resolved {
                "Reopen"
            } else {
                "Resolve"
            },
        )
        .kind(ButtonKind::Quiet)
        .on_click(move |_, window, cx| on_resolve(id, window, cx))
    });
    let region = projection.region().size;
    let width = metrics::RIGHT_PANEL_WIDTH;
    let right_side = corner.x + metrics::AVATAR + metrics::SPACE_2;
    let left = if right_side + width + metrics::SPACE_2 <= region.width - parts.covered_right {
        right_side
    } else {
        (corner.x - metrics::SPACE_2 - width).max(metrics::SPACE_2)
    };
    let pin_top = corner.y - metrics::AVATAR;
    let in_lower_half = pin_top > region.height / 2.;
    Some(
        div()
            .id("comment-popover")
            .occlude()
            .absolute()
            .left(left)
            .map(|this| {
                if in_lower_half {
                    this.bottom((region.height - corner.y).max(metrics::SPACE_2))
                } else {
                    this.top(pin_top.max(metrics::SPACE_2))
                }
            })
            .w(width)
            .floating(theme)
            .p(metrics::SPACE_3)
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .children(messages)
            .children(claude)
            .child(
                div()
                    .h(metrics::CONTROL_HEIGHT)
                    .px(metrics::SPACE_2)
                    .flex()
                    .items_center()
                    .bg(colors.surface_raised)
                    .border(metrics::HAIRLINE)
                    .border_color(colors.rule_strong)
                    .rounded(crate::theme::radius::R2)
                    .text_color(colors.text)
                    .type_style(TypeStyle::Ui)
                    .child(parts.field),
            )
            .children(resolve.map(|resolve| div().flex().justify_end().child(resolve)))
            .into_any_element(),
    )
}

/// Claude's block: the agent's marker and the thread's status (the activity
/// truncates first; `needs an answer` in `--text`), then quiet Stop (Dismiss
/// for a question) and Open thread. The controls follow on the same line
/// when they fit and wrap under the status when they do not.
fn claude_block(thread: ThreadSummary, open: ThreadHandler, cx: &App) -> AnyElement {
    let colors = Theme::of(cx).colors();
    let id = thread.id;
    let words = thread.status.words();
    let (activity, rest) = match &thread.status {
        ThreadStatus::Working(progress) => {
            let rest = words
                .strip_prefix(progress.activity.as_str())
                .unwrap_or_default()
                .to_owned();
            (progress.activity.clone(), rest)
        }
        _ => (words, String::new()),
    };
    let needs_answer = thread.status == ThreadStatus::NeedsAnswer;
    let status = div()
        .flex()
        .flex_auto()
        .items_center()
        .gap(metrics::SPACE_1)
        .min_w_0()
        .type_style(TypeStyle::Label)
        .text_color(if needs_answer {
            colors.text
        } else {
            colors.text_2
        })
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
                .child(div().min_w_0().truncate().child(activity))
                .child(div().flex_none().whitespace_nowrap().child(rest)),
        );
    let (label, command) = if needs_answer {
        ("Dismiss", "thread.dismiss")
    } else {
        ("Stop", "thread.stop")
    };
    let control = RunCommand::with_arguments(command, json!({ "thread": id.0 }));
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(metrics::SPACE_1)
        .child(status)
        .child(
            div()
                .flex()
                .flex_none()
                .gap(metrics::SPACE_1)
                .child(
                    Button::new("comment-thread-control", label)
                        .kind(ButtonKind::Quiet)
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(Box::new(control.clone()), cx)
                        }),
                )
                .child(
                    Button::new("comment-open-thread", "Open thread")
                        .kind(ButtonKind::Quiet)
                        .on_click(move |_, window, cx| open(id, window, cx)),
                ),
        )
        .into_any_element()
}

/// One message: avatar, name and time, then the text (left-aligned rows,
/// never bubbles).
fn message_row(message: &Message) -> AnyElement {
    let actor = author(message);
    div()
        .flex()
        .flex_col()
        .gap(metrics::SPACE_1)
        .child(
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_2)
                .child(Avatar::new(&actor))
                .child(
                    div()
                        .type_style(TypeStyle::UiStrong)
                        .child(SharedString::from(message.author.clone())),
                )
                .child(
                    div()
                        .type_style(TypeStyle::Label)
                        .child(clock(message.time)),
                ),
        )
        .child(
            div()
                .type_style(TypeStyle::Body)
                .child(SharedString::from(message.body.clone())),
        )
        .into_any_element()
}

/// How a message's author is drawn: you, or an agent.
fn author(message: &Message) -> Actor {
    match message.author_kind {
        ActorKind::Agent => Actor::agent(message.author.clone()),
        ActorKind::Human => Actor::you(),
    }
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

fn to_region(projection: &Projection, at: Point) -> ScreenPoint<Pixels> {
    let window = projection.to_window(at);
    let origin = projection.region().origin;
    point(window.x - origin.x, window.y - origin.y)
}
