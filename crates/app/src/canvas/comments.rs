//! Comments on the canvas (DESIGN.md §7.4): a pin for each comment on your
//! page, drawn as its author's avatar with the pin point at its bottom-left
//! corner, and the popover of the open thread or of a new comment being
//! written. Resolved comments show only when `view.resolved_comments` is on.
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

use super::presence::shown_actor;
use super::viewport::Projection;
use crate::actor::{Actor, Avatar};
use crate::components::{Button, ButtonKind, TextInput};
use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics};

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

/// Where comment `anchor` is on the page, if it is on `page`.
pub fn anchor_point(editor: &Editor, anchor: &CommentAnchor, page: NodeId) -> Option<Point> {
    let document = editor.document();
    match *anchor {
        CommentAnchor::Point { page: on, x, y } => (on == page).then_some(Point::new(x, y)),
        CommentAnchor::Layer { layer, x, y } => (document.page_of(layer) == Some(page))
            .then(|| document.world_transform(layer) * Point::new(x, y)),
    }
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
                        Avatar::new(&author(editor, &comment.message))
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
    /// The field for a new comment or a reply.
    pub input: Entity<TextInput>,
    /// Resolves or reopens the thread.
    pub on_resolve: CommentHandler,
}

/// The popover of a thread or a draft, beside its pin.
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
                .map(|message| message_row(editor, message))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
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
    Some(
        div()
            .id("comment-popover")
            .occlude()
            .absolute()
            .left(corner.x + metrics::AVATAR + metrics::SPACE_2)
            .top(corner.y - metrics::AVATAR)
            .w(metrics::RIGHT_PANEL_WIDTH)
            .floating(theme)
            .p(metrics::SPACE_3)
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .children(messages)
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
                    .child(parts.input),
            )
            .children(resolve.map(|resolve| div().flex().justify_end().child(resolve)))
            .into_any_element(),
    )
}

/// One message: avatar, name and time, then the text (left-aligned rows,
/// never bubbles).
fn message_row(editor: &Editor, message: &Message) -> AnyElement {
    let actor = author(editor, message);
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

/// How a message's author is drawn: their presence color if they are in
/// the file, the agent marker for agents.
fn author(editor: &Editor, message: &Message) -> Actor {
    match editor
        .actors()
        .find(|actor| actor.name == message.author && actor.kind == message.author_kind)
    {
        Some(actor) => shown_actor(actor.kind, &actor.name, actor.color),
        None if message.author_kind == ActorKind::Agent => Actor::agent(message.author.clone()),
        None => Actor::human(message.author.clone(), 0),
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
