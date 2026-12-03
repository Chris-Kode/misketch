//! Comments: pinning, replying, resolving, editing, deleting, listing.
//! What is said at a pin that a thread holds is kept by the host, so a reply
//! there is handed to it and such messages cannot be edited here.

use kurbo::Point;
use misketch_core::NodeId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::registry::Registry;
use crate::{
    Category, Command, CommandError, CommandKind, CommentAnchor, CommentId, Context, Shortcut,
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

fn kept_by_thread() -> CommandError {
    CommandError::failed(
        "This comment is a thread with Claude, which keeps what was said. Reply with comment.reply instead.",
    )
}

/// Pins a comment.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CommentCreate {
    /// The message.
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
    const DESCRIPTION: &'static str =
        "Pins a comment at a point of the current page or on a layer. Returns the comment's id.";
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
        let comment = context.change_comments(|comments, author| {
            let message = comments.message(author, self.body);
            comments.pin(anchor, message)
        });
        Ok(CreatedComment {
            comment,
            message: comment,
        })
    }
}

/// Replies to a comment.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CommentReply {
    /// The comment thread.
    pub comment: CommentId,
    /// The reply.
    pub body: String,
}

impl Command for CommentReply {
    type Output = CreatedComment;
    const ID: &'static str = "comment.reply";
    const LABEL: &'static str = "Reply";
    const DESCRIPTION: &'static str = "Adds a reply to a comment (reopening it if resolved). On a comment that is a thread with Claude, your own reply is added to the thread and a person's is sent to Claude. Returns the reply's id.";
    const CATEGORY: Category = Category::Comment;
    const KIND: CommandKind = CommandKind::Comment;

    fn run(self, context: &mut Context) -> Result<CreatedComment, CommandError> {
        let held = context
            .comments()
            .get(self.comment)
            .ok_or_else(|| no_comment(self.comment))?
            .thread
            .is_some();
        if self.body.trim().is_empty() {
            return Err(CommandError::failed("The reply is empty. Write a message."));
        }
        let message = context.change_comments(|comments, author| {
            let message = comments.message(author, self.body);
            if let Some(comment) = comments.get_mut(self.comment) {
                comment.messages.push(message.clone());
                comment.resolved = false;
            }
            message
        });
        let id = message.id.unwrap_or(self.comment);
        if held {
            context.hand_to_host(self.comment, message);
        }
        Ok(CreatedComment {
            comment: self.comment,
            message: id,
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
        context.change_comments(|comments, _| {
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
    const DESCRIPTION: &'static str = "Replaces the text of your own comment or reply, on a comment that is not a thread with Claude. Returns nothing.";
    const CATEGORY: Category = Category::Comment;
    const KIND: CommandKind = CommandKind::Comment;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let target = self.message.unwrap_or(self.comment);
        let comment = context
            .comments()
            .get(self.comment)
            .ok_or_else(|| no_comment(self.comment))?;
        if comment.thread.is_some() {
            return Err(kept_by_thread());
        }
        let existing = comment
            .messages
            .iter()
            .find(|message| message.id == Some(target))
            .ok_or_else(|| no_comment(target))?;
        if existing.author != context.actor().name {
            return Err(CommandError::failed(
                "Only the author can edit a message. Reply instead.",
            ));
        }
        context.change_comments(|comments, _| {
            let Some(comment) = comments.get_mut(self.comment) else {
                return;
            };
            if let Some(message) = comment
                .messages
                .iter_mut()
                .find(|message| message.id == Some(target))
            {
                message.body = self.body;
            }
        });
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
    const DESCRIPTION: &'static str = "Deletes a whole comment, or one reply. A thread with Claude stays in the project without its pin. Returns nothing.";
    const CATEGORY: Category = Category::Comment;
    const KIND: CommandKind = CommandKind::Comment;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let held = context
            .comments()
            .get(self.comment)
            .ok_or_else(|| no_comment(self.comment))?
            .thread
            .is_some();
        if held && self.message.is_some_and(|message| message != self.comment) {
            return Err(kept_by_thread());
        }
        context.change_comments(|comments, _| match self.message {
            Some(reply) if reply != self.comment => {
                if let Some(comment) = comments.get_mut(self.comment) {
                    comment.messages.retain(|message| message.id != Some(reply));
                }
            }
            _ => comments.remove(self.comment),
        });
        Ok(())
    }
}

/// Lists comments.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct CommentList {
    /// Only comments on this page. Defaults to the current page.
    pub page: Option<NodeId>,
    /// Include resolved comments. Defaults to false.
    pub include_resolved: Option<bool>,
}

impl Command for CommentList {
    type Output = Vec<Value>;
    const ID: &'static str = "comment.list";
    const LABEL: &'static str = "List comments";
    const DESCRIPTION: &'static str = "Lists the comments on a page. Returns each comment's id, where it is pinned (page point and layer), whether it is resolved, whether it is a thread with Claude, and its messages with author, text and time.";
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
            .filter_map(|comment| {
                let (on_page, point, layer) = match comment.anchor {
                    CommentAnchor::Point { page, x, y } => (page, Point::new(x, y), None),
                    CommentAnchor::Layer { layer, x, y } => {
                        let on_page = document.page_of(layer)?;
                        (
                            on_page,
                            document.world_transform(layer) * Point::new(x, y),
                            Some(layer),
                        )
                    }
                };
                if on_page != page {
                    return None;
                }
                Some(json!({
                    "id": comment.id,
                    "page": on_page,
                    "position": [point.x, point.y],
                    "layer": layer,
                    "resolved": comment.resolved,
                    "thread": comment.thread.is_some(),
                    "messages": comment.messages,
                }))
            })
            .collect();
        Ok(list)
    }
}
