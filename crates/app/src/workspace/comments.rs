//! The comments list (FEATURES.md §11): the comment threads on your page,
//! opened from the top bar. Clicking a thread moves your view to its pin
//! with `view.set`; the canvas draws the pins and the thread popover.

use gpui::{
    App, Context, Entity, EventEmitter, IntoElement, SharedString, Subscription, Window, div,
    prelude::*,
};
use misketch_core::{NodeId, geometry::Point};
use misketch_editor::{ActorKind, CommentAnchor, CommentId, Editor};
use serde_json::json;

use crate::{
    actor::{Actor, ActorMarker},
    components::{CheckState, Checkbox, EmptyState, Row, ScrollArea},
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// The most threads visible before the list scrolls.
const VISIBLE_THREADS: usize = 10;

/// What the list asks its owner to do.
pub enum CommentsEvent {
    /// Close the list.
    Closed,
    /// The view moved to this thread's pin: close the list and open the
    /// thread there.
    Jumped(CommentId),
}

struct Thread {
    id: CommentId,
    author: Actor,
    text: SharedString,
    replies: usize,
    resolved: bool,
    page: NodeId,
    at: Point,
}

/// The comment threads of your page, as a floating list.
pub struct CommentsList {
    session: Entity<Session>,
    show_resolved: bool,
    _session_events: Subscription,
}

impl EventEmitter<CommentsEvent> for CommentsList {}

impl CommentsList {
    /// The list for `session`, kept up to date.
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let session_events = cx.subscribe(&session, |_, _, event, cx| {
            if matches!(event, SessionEvent::Document | SessionEvent::Actor(_)) {
                cx.notify();
            }
        });
        Self {
            session,
            show_resolved: false,
            _session_events: session_events,
        }
    }

    fn threads(&self, cx: &App) -> Vec<Thread> {
        let editor = self.session.read(cx).editor();
        let Some(page) = editor.actor(editor.you()).map(|you| you.page) else {
            return Vec::new();
        };
        editor
            .comments()
            .all()
            .iter()
            .filter(|comment| self.show_resolved || !comment.resolved)
            .filter_map(|comment| {
                let (on, at) = anchor(editor, &comment.anchor)?;
                (on == page).then(|| Thread {
                    id: comment.id(),
                    author: author(editor, &comment.message.author, comment.message.author_kind),
                    text: comment
                        .message
                        .body
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_string()
                        .into(),
                    replies: comment.replies.len(),
                    resolved: comment.resolved,
                    page: on,
                    at,
                })
            })
            .collect()
    }
}

/// Moves your view to the pin of comment `id` (its page, centered on the
/// pin), as choosing it in the comments list does. Returns whether the
/// comment exists; the caller opens its popover.
pub(super) fn reveal_pin(
    session: &Entity<Session>,
    id: CommentId,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let editor = session.read(cx).editor();
    let Some((page, at)) = editor
        .comments()
        .get(id)
        .and_then(|comment| anchor(editor, &comment.anchor))
    else {
        return false;
    };
    move_view_to(page, at, window, cx);
    true
}

/// Switches to `page` and centers your view on `at`, through the commands.
fn move_view_to(page: NodeId, at: Point, window: &mut Window, cx: &mut App) {
    let switch = RunCommand::with_arguments("page.switch", json!({ "page": page }));
    let view = RunCommand::with_arguments("view.set", json!({ "x": at.x, "y": at.y }));
    window.dispatch_action(Box::new(switch), cx);
    window.dispatch_action(Box::new(view), cx);
}

/// The page and page point of a comment's pin.
fn anchor(editor: &Editor, anchor: &CommentAnchor) -> Option<(NodeId, Point)> {
    let document = editor.document();
    match *anchor {
        CommentAnchor::Point { page, x, y } => Some((page, Point::new(x, y))),
        CommentAnchor::Layer { layer, x, y } => Some((
            document.page_of(layer)?,
            document.world_transform(layer) * Point::new(x, y),
        )),
    }
}

/// How the author of a message is drawn: as the actor of that name when
/// they are in the file, else by kind.
fn author(editor: &Editor, name: &str, kind: ActorKind) -> Actor {
    editor
        .actors()
        .find(|actor| actor.name == name)
        .map(Actor::from_editor)
        .unwrap_or_else(|| match kind {
            ActorKind::Agent => Actor::agent(name.to_string()),
            ActorKind::Human => Actor::human(name.to_string(), 0),
        })
}

impl Render for CommentsList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let threads = self.threads(cx);
        let rows: Vec<gpui::AnyElement> = threads
            .into_iter()
            .enumerate()
            .map(|(index, thread)| {
                let id = thread.id;
                let page = thread.page;
                let at = thread.at;
                let trailing = match (thread.resolved, thread.replies) {
                    (true, _) => "resolved".to_string(),
                    (false, 0) => String::new(),
                    (false, 1) => "1 reply".to_string(),
                    (false, replies) => format!("{replies} replies"),
                };
                Row::new(
                    ("comment", index),
                    SharedString::from(format!("{} · {}", thread.author.name, thread.text)),
                )
                .rounded()
                .leading(ActorMarker::new(&thread.author))
                .trailing(trailing)
                .muted(thread.resolved)
                .on_click(cx.listener(move |_, _, window, cx| {
                    move_view_to(page, at, window, cx);
                    cx.emit(CommentsEvent::Jumped(id));
                }))
                .into_any_element()
            })
            .collect();
        let show_resolved = self.show_resolved;
        div()
            .id("comments-list")
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .w(metrics::FIND_BAR_WIDTH)
            .p(metrics::SPACE_2)
            .floating(theme)
            .occlude()
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(CommentsEvent::Closed)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(metrics::ROW_HEIGHT)
                    .px(metrics::SPACE_1)
                    .type_style(TypeStyle::UiStrong)
                    .text_color(colors.text)
                    .child("Comments on this page"),
            )
            .child(if rows.is_empty() {
                EmptyState::new("No comments here. Press C and click the canvas to add one.")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .h(metrics::ROW_HEIGHT * rows.len().min(VISIBLE_THREADS) as f32)
                    .child(ScrollArea::new("comments-scroll").children(rows))
                    .into_any_element()
            })
            .child(
                div().px(metrics::SPACE_1).child(
                    Checkbox::new(
                        "show-resolved",
                        if show_resolved {
                            CheckState::Checked
                        } else {
                            CheckState::Unchecked
                        },
                    )
                    .label("Show resolved")
                    .on_toggle(cx.listener(
                        |this, state: &CheckState, _, cx| {
                            this.show_resolved = *state == CheckState::Checked;
                            cx.notify();
                        },
                    )),
                ),
            )
    }
}
