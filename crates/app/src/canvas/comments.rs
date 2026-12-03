//! Comments on the canvas (DESIGN.md §7.4, §8 *Comment popover*): a pin for
//! each comment on your page, drawn as its author's avatar with the pin
//! point at its bottom-left corner, and the popover that is a comment's
//! thread at its pin. Resolved comments show only when
//! `view.resolved_comments` is on.
//!
//! The canvas view owns the popover's composer and messages and runs the
//! comment commands; this module places and draws.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Entity, IntoElement, Pixels, Point as ScreenPoint, ScrollHandle, Window, div,
    point, prelude::*,
};
use misketch_core::NodeId;
use misketch_core::geometry::Point;
use misketch_editor::{ActorKind, CommentAnchor, CommentId, Editor, Message};

use serde_json::json;

use super::viewport::Projection;
use crate::actor::{Actor, Avatar};
use crate::app::{FocusNext, FocusPrevious};
use crate::components::{Button, ButtonKind, scroll::Scrollbar};
use crate::keymap::RunCommand;
use crate::session::Session;
use crate::theme::{Theme, ThemeStyled, metrics};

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

/// Runs when *Open thread* is clicked.
pub type OpenThreadHandler = Rc<dyn Fn(&mut Window, &mut App)>;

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
            let id = comment.id;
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
                        Avatar::new(&author(comment.messages.first()))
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
    /// What was said there, oldest first, already drawn.
    pub messages: Vec<AnyElement>,
    /// Scrolls the messages.
    pub scroll: ScrollHandle,
    /// The composer for a new comment or a reply.
    pub composer: AnyElement,
    /// Resolves or reopens the comment.
    pub on_resolve: CommentHandler,
    /// Shows the comment's thread in the Agent tab, if it has one.
    pub on_open_thread: Option<OpenThreadHandler>,
    /// How much of the canvas region's right side a panel covers (the
    /// right panel over a narrow window); the popover stays clear of it.
    pub covered_right: Pixels,
}

/// The popover of a comment or a draft, beside its pin and inside the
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
    let messages = (!parts.messages.is_empty()).then(|| {
        div()
            .relative()
            .child(
                div()
                    .id("comment-messages")
                    .max_h(metrics::COMMENT_MESSAGES_MAX)
                    .overflow_y_scroll()
                    .track_scroll(&parts.scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(metrics::SPACE_4)
                            .children(parts.messages),
                    ),
            )
            .child(Scrollbar::new("comment-scrollbar", parts.scroll.clone()))
    });
    let footer = comment.map(|comment| {
        let id = comment.id;
        let on_resolve = parts.on_resolve.clone();
        let label = if comment.resolved {
            "Reopen"
        } else {
            "Resolve"
        };
        let open = parts.on_open_thread.map(|open| {
            Button::new("comment-open-thread", "Open thread")
                .kind(ButtonKind::Quiet)
                .on_click(move |_, window, cx| open(window, cx))
        });
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(div().children(open))
            .child(
                Button::new("comment-resolve", label)
                    .kind(ButtonKind::Quiet)
                    .on_click(move |_, window, cx| on_resolve(id, window, cx)),
            )
    });
    let region = projection.region().size;
    let width = metrics::COMMENT_POPOVER_WIDTH;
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
            // Tab moves between the popover's controls, not the layers.
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .w(width)
            .floating(theme)
            .p(metrics::SPACE_3)
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .children(messages)
            .child(parts.composer)
            .children(footer)
            .into_any_element(),
    )
}

/// How a pin's author is drawn: you, or an agent.
fn author(first: Option<&Message>) -> Actor {
    match first {
        Some(message) if message.author_kind == ActorKind::Agent => {
            Actor::agent(message.author.clone())
        }
        _ => Actor::you(),
    }
}

fn to_region(projection: &Projection, at: Point) -> ScreenPoint<Pixels> {
    let window = projection.to_window(at);
    let origin = projection.region().origin;
    point(window.x - origin.x, window.y - origin.y)
}
