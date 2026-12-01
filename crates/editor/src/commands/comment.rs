//! Comments: pinning, replying, resolving, editing, deleting, listing.

use kurbo::Point;
use misketch_core::NodeId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::registry::Registry;
use crate::{
    Category, Command, CommandError, CommandKind, Comment, CommentAnchor, CommentId, Context,
    Shortcut,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<CommentCreate>();
    registry.add::<CommentReply>();
    registry.add::<CommentResolve>();
    registry.add::<CommentEdit>();
    registry.add::<CommentDelete>();
    registry.add::<CommentList>();
}

/// The id of a new comment or reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CreatedComment {
    /// The comment thread.
    pub comment: CommentId,
    /// The new message (the comment itself, or the reply).
    pub message: CommentId,
}

fn no_comment(id: CommentId) -> CommandError {
    CommandError::failed(format!(
        "There is no comment {}. List comments with comment.list.",
        id.0
    ))
}

/// Pins a comment.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CommentCreate {
    /// The message. Mention people or agents with `@Name`, such as
    /// `@Claude`.
    pub body: String,
    /// Pin it to this layer, so it follows the layer. Omit to pin it to the
    /// page.
    pub layer: Option<NodeId>,
    /// X of the pin in page coordinates. Defaults to the layer's top-left,
    /// or the center of your view.
    pub x: Option<f64>,
    /// Y of the pin in page coordinates.
    pub y: Option<f64>,
}

impl Command for CommentCreate {
    type Output = CreatedComment;
    const ID: &'static str = "comment.create";
    const LABEL: &'static str = "Add comment";
    const DESCRIPTION: &'static str = "Pins a comment at a point of the current page or on a layer; `@Name` mentions an actor, who is notified. Returns the comment's id.";
    const CATEGORY: Category = Category::Comment;
    const KIND: CommandKind = CommandKind::Comment;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("c")];

    fn run(self, context: &mut Context) -> Result<CreatedComment, CommandError> {
        if self.body.trim().is_empty() {
            return Err(CommandError::failed(
                "The comment is empty. Write a message.",
            ));
        }
        let document = context.document();
        let actor = context.actor();
        let anchor = match self.layer {
            Some(layer) => {
                let world = document.world_transform(layer);
                if !document.contains(layer) {
                    return Err(CommandError::failed(format!(
                        "Layer {layer} does not exist. Pin the comment to an existing layer or the page."
                    )));
                }
                let point = match (self.x, self.y) {
                    (None, None) => Point::ZERO,
                    (x, y) => {
                        world.inverse() * Point::new(x.unwrap_or_default(), y.unwrap_or_default())
                    }
                };
                CommentAnchor::Layer {
                    layer,
                    x: point.x,
                    y: point.y,
                }
            }
            None => {
                let center = actor.viewport.center;
                CommentAnchor::Point {
                    page: actor.page,
                    x: self.x.unwrap_or(center.x),
                    y: self.y.unwrap_or(center.y),
                }
            }
        };
        let message = context.change_comments(|comments, author, actors| {
            let message = comments.message(author, self.body, actors);
            comments.push(Comment {
                anchor,
                message: message.clone(),
                replies: Vec::new(),
                resolved: false,
            });
            message
        });
        context.announce_mentions(message.id, &message);
        Ok(CreatedComment {
            comment: message.id,
            message: message.id,
        })
    }
}

/// Replies to a comment.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CommentReply {
    /// The comment thread.
    pub comment: CommentId,
    /// The reply; `@Name` mentions an actor.
    pub body: String,
}

impl Command for CommentReply {
    type Output = CreatedComment;
    const ID: &'static str = "comment.reply";
    const LABEL: &'static str = "Reply";
    const DESCRIPTION: &'static str = "Adds a reply to a comment thread (reopening it if resolved); `@Name` mentions an actor, who is notified. Returns the reply's id.";
    const CATEGORY: Category = Category::Comment;
    const KIND: CommandKind = CommandKind::Comment;

    fn run(self, context: &mut Context) -> Result<CreatedComment, CommandError> {
        if context.comments().get(self.comment).is_none() {
            return Err(no_comment(self.comment));
        }
        let message = context.change_comments(|comments, author, actors| {
            let message = comments.message(author, self.body, actors);
            if let Some(comment) = comments.get_mut(self.comment) {
                comment.replies.push(message.clone());
                comment.resolved = false;
            }
            message
        });
        context.announce_mentions(self.comment, &message);
        Ok(CreatedComment {
            comment: self.comment,
            message: message.id,
        })
    }
}

/// Resolves or reopens a comment.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CommentResolve {
    /// The comment thread.
    pub comment: CommentId,
    /// `true` resolves, `false` reopens. Defaults to `true`.
    pub resolved: Option<bool>,
}

impl Command for CommentResolve {
    type Output = ();
    const ID: &'static str = "comment.resolve";
    const LABEL: &'static str = "Resolve comment";
    const DESCRIPTION: &'static str =
        "Marks a comment thread resolved (hidden by default), or reopens it. Returns nothing.";
    const CATEGORY: Category = Category::Comment;
    const KIND: CommandKind = CommandKind::Comment;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        if context.comments().get(self.comment).is_none() {
            return Err(no_comment(self.comment));
        }
        context.change_comments(|comments, _, _| {
            if let Some(comment) = comments.get_mut(self.comment) {
                comment.resolved = self.resolved.unwrap_or(true);
            }
        });
        Ok(())
    }
}

/// Edits a message.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CommentEdit {
    /// The comment thread.
    pub comment: CommentId,
    /// The message to edit: the comment's own id or a reply's. Defaults to
    /// the comment itself.
    pub message: Option<CommentId>,
    /// The new text.
    pub body: String,
}

impl Command for CommentEdit {
    type Output = ();
    const ID: &'static str = "comment.edit";
    const LABEL: &'static str = "Edit comment";
    const DESCRIPTION: &'static str = "Replaces the text of your own comment or reply; new @mentions are notified. Returns nothing.";
    const CATEGORY: Category = Category::Comment;
    const KIND: CommandKind = CommandKind::Comment;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let target = self.message.unwrap_or(self.comment);
        let comment = context
            .comments()
            .get(self.comment)
            .ok_or_else(|| no_comment(self.comment))?;
        let existing = std::iter::once(&comment.message)
            .chain(&comment.replies)
            .find(|message| message.id == target)
            .ok_or_else(|| no_comment(target))?;
        if existing.author != context.actor().name {
            return Err(CommandError::failed(
                "Only the author can edit a message. Reply instead.",
            ));
        }
        let edited = context.change_comments(|comments, author, actors| {
            let fresh = comments.message(author, self.body, actors);
            let comment = comments.get_mut(self.comment)?;
            let message = std::iter::once(&mut comment.message)
                .chain(comment.replies.iter_mut())
                .find(|message| message.id == target)?;
            message.body = fresh.body;
            message.mentions = fresh.mentions;
            Some(message.clone())
        });
        if let Some(message) = edited {
            context.announce_mentions(self.comment, &message);
        }
        Ok(())
    }
}

/// Deletes a comment or reply.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CommentDelete {
    /// The comment thread.
    pub comment: CommentId,
    /// The reply to delete, by its id. Omit to delete the whole thread.
    pub message: Option<CommentId>,
}

impl Command for CommentDelete {
    type Output = ();
    const ID: &'static str = "comment.delete";
    const LABEL: &'static str = "Delete comment";
    const DESCRIPTION: &'static str =
        "Deletes a whole comment thread, or one reply. Returns nothing.";
    const CATEGORY: Category = Category::Comment;
    const KIND: CommandKind = CommandKind::Comment;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        if context.comments().get(self.comment).is_none() {
            return Err(no_comment(self.comment));
        }
        context.change_comments(|comments, _, _| match self.message {
            Some(reply) => {
                if let Some(comment) = comments.get_mut(self.comment) {
                    comment.replies.retain(|message| message.id != reply);
                }
            }
            None => comments.remove(self.comment),
        });
        Ok(())
    }
}

/// Lists comments.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct CommentList {
    /// Only comments on this page. Defaults to the current page.
    pub page: Option<NodeId>,
    /// Include resolved threads. Defaults to false.
    pub include_resolved: Option<bool>,
    /// Only threads that mention this name.
    pub mentioning: Option<String>,
}

impl Command for CommentList {
    type Output = Vec<Value>;
    const ID: &'static str = "comment.list";
    const LABEL: &'static str = "List comments";
    const DESCRIPTION: &'static str = "Lists comment threads on a page. Returns each thread's id, where it is pinned (page point and layer), whether it is resolved, and its messages with author, text, mentions and time.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Value>, CommandError> {
        let document = context.document();
        let page = self.page.unwrap_or(context.actor().page);
        let include_resolved = self.include_resolved.unwrap_or(false);
        let list = context
            .comments()
            .all()
            .iter()
            .filter(|comment| include_resolved || !comment.resolved)
            .filter(|comment| {
                self.mentioning.as_ref().is_none_or(|name| {
                    std::iter::once(&comment.message)
                        .chain(&comment.replies)
                        .any(|message| message.mentions.iter().any(|mention| mention.eq_ignore_ascii_case(name)))
                })
            })
            .filter_map(|comment| {
                let (on_page, point, layer) = match comment.anchor {
                    CommentAnchor::Point { page, x, y } => (page, Point::new(x, y), None),
                    CommentAnchor::Layer { layer, x, y } => {
                        let on_page = document.page_of(layer)?;
                        (on_page, document.world_transform(layer) * Point::new(x, y), Some(layer))
                    }
                };
                if on_page != page {
                    return None;
                }
                Some(json!({
                    "id": comment.id(),
                    "page": on_page,
                    "position": [point.x, point.y],
                    "layer": layer,
                    "resolved": comment.resolved,
                    "messages": std::iter::once(&comment.message).chain(&comment.replies).collect::<Vec<_>>(),
                }))
            })
            .collect();
        Ok(list)
    }
}
