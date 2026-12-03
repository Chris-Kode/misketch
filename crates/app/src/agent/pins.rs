//! Comments and their threads (DESIGN.md §8, *Comment popover*): a comment
//! is a thread with Claude pinned to a point or a layer. The thread keeps
//! what is said; the pin keeps where it is, which thread holds it and
//! whether it is resolved, with a copy of the messages for the canvas and
//! `comment.list`. This module keeps the two in step: pins start threads,
//! take their older messages with them, and get the copy back.

use gpui::{Context, Entity};
use misketch_core::NodeId;
use misketch_core::geometry::Point;
use misketch_editor::commands::{CommentCreate, CommentDelete};
use misketch_editor::{AGENT_NAME, ActorKind, CommandError, CommentId, Message as Said};

use super::store::{self, Message, Record};
use super::{Agent, Author, Origin, Request, ThreadId, tags};
use crate::session::Session;

/// What a pin says before its thread takes over, for a request of images
/// alone.
const IMAGE_ONLY: &str = "Reference image";

impl Agent {
    /// The thread of the comment `comment`, if it has one.
    pub fn comment_thread(&self, comment: CommentId) -> Option<ThreadId> {
        self.threads
            .iter()
            .find(|thread| thread.record.origin == Origin::Comment { comment })
            .map(|thread| thread.id())
    }

    /// Pins a new comment at the page point `at`, on `layer` if one is
    /// given, and starts its thread with `request`. Returns the comment.
    ///
    /// # Errors
    ///
    /// Fails, starting nothing, if the pin cannot be placed there.
    ///
    /// # Panics
    ///
    /// Panics if the project is closed.
    pub fn start_at_pin(
        &mut self,
        at: Point,
        layer: Option<NodeId>,
        request: Request,
        cx: &mut Context<Self>,
    ) -> Result<CommentId, CommandError> {
        let session = self.open_session();
        let words = tags::plain(&request.text).trim().to_owned();
        let create = CommentCreate {
            body: if words.is_empty() {
                IMAGE_ONLY.to_owned()
            } else {
                words
            },
            layer,
            x: Some(at.x),
            y: Some(at.y),
        };
        let comment = session
            .update(cx, |session, cx| session.run(create, cx))?
            .comment;
        let id = self.create_thread(Origin::Comment { comment }, &request.text, cx);
        // The request says what the pin held, so nothing is taken over.
        session.update(cx, |session, cx| session.link_comment(comment, id.0, cx));
        self.submit(id, request, cx);
        Ok(comment)
    }

    /// Sends `request` in the thread of the comment `comment`, starting one
    /// that takes over what the comment said if it has none. Nothing happens
    /// for an empty request or a comment that is gone.
    pub fn send_at_pin(&mut self, comment: CommentId, request: Request, cx: &mut Context<Self>) {
        if request.is_empty() {
            return;
        }
        if let Some(id) = self.thread_at(comment, &request.text, cx) {
            self.submit(id, request, cx);
        }
    }

    /// A `comment.reply` to a pin a thread keeps: an agent's reply joins the
    /// thread, a person's is sent to Claude.
    pub(super) fn take_reply(&mut self, comment: CommentId, said: Said, cx: &mut Context<Self>) {
        let Some(id) = self.thread_at(comment, &said.body, cx) else {
            return;
        };
        if said.author_kind == ActorKind::Human {
            self.submit(id, Request::new(said.body), cx);
        } else if let Some(thread) = self.find_mut(id) {
            thread.note(Message::noted(Author::Claude, said.body, said.time));
            cx.notify();
        }
    }

    /// Hands every pin that has a thread but still holds its messages (an
    /// earlier version's) to that thread.
    pub(super) fn adopt_pins(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        for thread in &mut self.threads {
            let Origin::Comment { comment } = thread.record.origin else {
                continue;
            };
            let id = thread.id().0;
            let kept = session.update(cx, |session, cx| session.link_comment(comment, id, cx));
            if !kept.is_empty() {
                take_over(&mut thread.record, kept);
                thread.save();
            }
        }
        self.mirror_pins(cx);
    }

    /// Gives each pin the current copy of what its thread holds.
    pub(super) fn mirror_pins(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        let comments = session.read(cx).editor().comments();
        let stale: Vec<(CommentId, Vec<Said>)> = self
            .threads
            .iter()
            .filter_map(|thread| {
                let Origin::Comment { comment } = thread.record.origin else {
                    return None;
                };
                let pin = comments.get(comment)?;
                let copy = copy_for_pin(&thread.record);
                (pin.thread == Some(thread.id().0) && pin.messages != copy)
                    .then_some((comment, copy))
            })
            .collect();
        if !stale.is_empty() {
            session.update(cx, |session, _| {
                for (comment, copy) in stale {
                    session.mirror_comment(comment, copy);
                }
            });
        }
    }

    /// Removes the pin of a thread about to be deleted.
    pub(super) fn remove_pin(&self, comment: CommentId, cx: &mut Context<Self>) {
        let Some(session) = self.session.upgrade() else {
            return;
        };
        if session.read(cx).editor().comments().get(comment).is_none() {
            return;
        }
        let delete = CommentDelete {
            comment,
            message: None,
        };
        if let Err(error) = session.update(cx, |session, cx| session.run(delete, cx)) {
            eprintln!("misketch: could not remove the comment: {error}");
        }
    }

    /// The thread of the pin `comment`, created and given the pin's
    /// messages if it has none. `words` title a new one. `None` if there is
    /// no such comment.
    fn thread_at(
        &mut self,
        comment: CommentId,
        words: &str,
        cx: &mut Context<Self>,
    ) -> Option<ThreadId> {
        if let Some(id) = self.comment_thread(comment) {
            return Some(id);
        }
        let session = self.session.upgrade()?;
        session.read(cx).editor().comments().get(comment)?;
        let id = self.create_thread(Origin::Comment { comment }, words, cx);
        let kept = session.update(cx, |session, cx| session.link_comment(comment, id.0, cx));
        take_over(&mut self.find_mut(id)?.record, kept);
        Some(id)
    }

    fn open_session(&self) -> Entity<Session> {
        self.session
            .upgrade()
            .expect("comments are written in an open project")
    }
}

/// What was said at the pin of `record`'s thread that Claude has not been
/// told: noted messages after its latest reply in this conversation, one
/// line each.
pub(super) fn unseen(record: &Record) -> Vec<String> {
    let after = record
        .messages
        .iter()
        .rposition(|message| {
            message.author == Author::Claude
                && !message.noted
                && !message.problem
                && !message.text.is_empty()
        })
        .map_or(0, |reply| reply + 1);
    record.messages[after..]
        .iter()
        .filter(|message| message.noted)
        .map(|message| format!("{}: {}", name_of(message.author), message.text))
        .collect()
}

/// Adds what a pin kept to its thread, in time order, leaving out what the
/// thread has already.
fn take_over(record: &mut Record, kept: Vec<Said>) {
    for said in kept {
        let author = match said.author_kind {
            ActorKind::Agent => Author::Claude,
            ActorKind::Human => Author::You,
        };
        let known = record.messages.iter().any(|message| {
            let from_here = message.old_comment.is_some()
                && message.old_comment.map(|old| old.message) == said.id;
            from_here || (message.author == author && message.text.trim() == said.body.trim())
        });
        if known {
            continue;
        }
        let at = record
            .messages
            .iter()
            .position(|message| message.time > said.time)
            .unwrap_or(record.messages.len());
        record.last_activity = record.last_activity.max(said.time);
        record
            .messages
            .insert(at, Message::noted(author, said.body, said.time));
    }
    if record.title.is_empty()
        && let Some(first) = record.messages.first()
    {
        record.title = store::title_from(&first.text);
    }
}

/// The copy of `record`'s messages its pin shows and `comment.list` returns.
fn copy_for_pin(record: &Record) -> Vec<Said> {
    record
        .messages
        .iter()
        .filter(|message| !message.problem && !message.text.is_empty())
        .map(|message| Said {
            id: None,
            author: name_of(message.author).to_owned(),
            author_kind: match message.author {
                Author::You => ActorKind::Human,
                Author::Claude => ActorKind::Agent,
            },
            body: tags::plain(&message.text),
            time: message.time,
        })
        .collect()
}

fn name_of(author: Author) -> &'static str {
    match author {
        Author::You => "You",
        Author::Claude => AGENT_NAME,
    }
}
