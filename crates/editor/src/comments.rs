//! Comments pinned to the canvas. A comment is a pin on a point or a layer.
//! What is said there is kept on the pin until a host hands it to a
//! conversation of its own (a thread with Claude); from then on the host
//! keeps the messages and gives the editor a copy to show and list.
//! Comments are not part of the document's history; the project keeps them
//! in `comments.json`.

use misketch_core::NodeId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Actor, ActorKind};

/// Identifies a comment or reply within a file. Ids are never reused.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct CommentId(pub u64);

/// Where a comment is pinned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CommentAnchor {
    /// A point on a page, in page coordinates.
    Point {
        /// The page.
        page: NodeId,
        /// X in page coordinates.
        x: f64,
        /// Y in page coordinates.
        y: f64,
    },
    /// A point on a layer, which follows the layer when it moves.
    Layer {
        /// The layer.
        layer: NodeId,
        /// X in the layer's own coordinates (0 is its left edge).
        x: f64,
        /// Y in the layer's own coordinates (0 is its top edge).
        y: f64,
    },
}

/// One thing said at a pin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Its id; `None` for a copy of a message the host keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<CommentId>,
    /// The author's name when they wrote it.
    pub author: String,
    /// Whether the author is a person or an agent.
    pub author_kind: ActorKind,
    /// The text.
    pub body: String,
    /// When it was written, in milliseconds since the Unix epoch.
    pub time: u64,
}

/// A comment pinned to the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredComment")]
pub struct Comment {
    /// The comment's id.
    pub id: CommentId,
    /// Where it is pinned.
    pub anchor: CommentAnchor,
    /// The host's thread that keeps what is said here, if one does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<u64>,
    /// Whether it is resolved (hidden by default).
    pub resolved: bool,
    /// What was said, oldest first. With a [`Comment::thread`] this is the
    /// host's copy, which is not stored.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<Message>,
}

/// A comment as `comments.json` holds it, including the shape of earlier
/// versions: a first `message` and its `replies`.
#[derive(Deserialize)]
struct StoredComment {
    id: Option<CommentId>,
    anchor: CommentAnchor,
    thread: Option<u64>,
    #[serde(default)]
    resolved: bool,
    #[serde(default)]
    messages: Vec<Message>,
    message: Option<Message>,
    #[serde(default)]
    replies: Vec<Message>,
}

impl From<StoredComment> for Comment {
    fn from(stored: StoredComment) -> Self {
        let id = stored
            .id
            .or(stored.message.as_ref().and_then(|message| message.id))
            .unwrap_or(CommentId(0));
        let messages = stored
            .message
            .into_iter()
            .chain(stored.replies)
            .chain(stored.messages)
            .collect();
        Self {
            id,
            anchor: stored.anchor,
            thread: stored.thread,
            resolved: stored.resolved,
            messages,
        }
    }
}

/// Every comment of a file. Store it with the project
/// (`misketch_core::Project::save_comments`, from [`Comments::stored`]) and
/// give it back to [`crate::Editor::with_comments`] when the project opens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Comments {
    comments: Vec<Comment>,
    next_id: u64,
}

impl Comments {
    /// Every comment, oldest first.
    pub fn all(&self) -> &[Comment] {
        &self.comments
    }

    /// The comment with this id.
    pub fn get(&self, id: CommentId) -> Option<&Comment> {
        self.comments.iter().find(|comment| comment.id == id)
    }

    /// The comments as they are to be stored: without the copies of what a
    /// thread keeps.
    pub fn stored(&self) -> Self {
        let mut stored = self.clone();
        for comment in &mut stored.comments {
            if comment.thread.is_some() {
                comment.messages.clear();
            }
        }
        stored
    }

    pub(crate) fn get_mut(&mut self, id: CommentId) -> Option<&mut Comment> {
        self.comments.iter_mut().find(|comment| comment.id == id)
    }

    /// A new message by `author`.
    pub(crate) fn message(&mut self, author: &Actor, body: String) -> Message {
        Message {
            id: Some(self.take_id()),
            author: author.name.clone(),
            author_kind: author.kind,
            body,
            time: crate::history::now(),
        }
    }

    /// Pins a comment saying `message` and returns its id.
    pub(crate) fn pin(&mut self, anchor: CommentAnchor, message: Message) -> CommentId {
        let id = message.id.unwrap_or_else(|| self.take_id());
        self.comments.push(Comment {
            id,
            anchor,
            thread: None,
            resolved: false,
            messages: vec![message],
        });
        id
    }

    pub(crate) fn remove(&mut self, id: CommentId) {
        self.comments.retain(|comment| comment.id != id);
    }

    fn take_id(&mut self) -> CommentId {
        let id = CommentId(self.next_id);
        self.next_id += 1;
        id
    }
}
