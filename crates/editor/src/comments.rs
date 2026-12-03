//! Comments pinned to the canvas: threads of messages from people and agents,
//! with @mentions. Comments are not part of the document's history; the
//! project keeps them in `comments.json`.

use misketch_core::NodeId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{AGENT_NAME, Actor, ActorKind};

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

/// One message: a comment's first message or a reply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// The message's id.
    pub id: CommentId,
    /// The author's name when they wrote it.
    pub author: String,
    /// Whether the author is a person or an agent.
    pub author_kind: ActorKind,
    /// The text.
    pub body: String,
    /// The names of actors mentioned with `@Name`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<String>,
    /// When it was written, in milliseconds since the Unix epoch.
    pub time: u64,
}

/// A comment thread pinned to the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    /// Where it is pinned.
    pub anchor: CommentAnchor,
    /// The first message; its id is the comment's id.
    pub message: Message,
    /// Replies, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Message>,
    /// Whether the thread is resolved (hidden by default).
    #[serde(default)]
    pub resolved: bool,
}

impl Comment {
    /// The comment's id.
    pub fn id(&self) -> CommentId {
        self.message.id
    }
}

/// Every comment of a file. Serialize it to store it with the project
/// (`misketch_core::Project::save_comments`) and give it back to
/// [`crate::Editor::with_comments`] when the project opens.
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
        self.comments.iter().find(|comment| comment.id() == id)
    }

    pub(crate) fn get_mut(&mut self, id: CommentId) -> Option<&mut Comment> {
        self.comments.iter_mut().find(|comment| comment.id() == id)
    }

    /// A new message by `author`, with its mentions of `names` found.
    pub(crate) fn message(&mut self, author: &Actor, body: String, names: &[String]) -> Message {
        let id = CommentId(self.next_id);
        self.next_id += 1;
        Message {
            id,
            author: author.name.clone(),
            author_kind: author.kind,
            mentions: mentions(&body, names),
            body,
            time: crate::history::now(),
        }
    }

    pub(crate) fn push(&mut self, comment: Comment) {
        self.comments.push(comment);
    }

    pub(crate) fn remove(&mut self, id: CommentId) {
        self.comments.retain(|comment| comment.id() != id);
    }
}

/// Every name `@Name` can mention among `actors`: each person once, in the
/// order given, then the agent's name, which is mentionable whether or not
/// an agent is in the file.
pub(crate) fn mentionable_names<'a>(actors: impl IntoIterator<Item = &'a Actor>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let people = actors
        .into_iter()
        .filter(|actor| actor.kind == ActorKind::Human);
    for name in people
        .map(|actor| actor.name.clone())
        .chain([AGENT_NAME.to_owned()])
    {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The `names` that `body` mentions as `@Name` (any case; names with spaces
/// match too), each once.
fn mentions(body: &str, names: &[String]) -> Vec<String> {
    let lower = body.to_lowercase();
    names
        .iter()
        .filter(|name| {
            let mention = format!("@{}", name.to_lowercase());
            lower.match_indices(&mention).any(|(at, _)| {
                lower[at + mention.len()..]
                    .chars()
                    .next()
                    .is_none_or(|next| !next.is_alphanumeric())
            })
        })
        .cloned()
        .collect()
}
