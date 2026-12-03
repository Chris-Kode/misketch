//! What Claude is told with each message besides the person's words: where
//! the person looks, the layers the message tags, and the comment it came
//! from, so that "make this bigger" means the right layer.

use std::fmt::Write;

use misketch_core::{NodeId, NodeKind};
use misketch_editor::{ActorKind, CommentAnchor, Editor};

use super::store::CommentMessage;
use super::tags::LayerTag;

/// Most tagged layers listed one by one; the rest are counted.
const LISTED_LAYERS: usize = 24;

/// A short note on the person's page and view, prepended to every message.
pub fn describe_view(editor: &Editor) -> String {
    let Some(you) = editor.actor(editor.you()) else {
        return String::new();
    };
    let document = editor.document();
    let mut note = String::from("<misketch_view>\n");
    let page_name = document
        .node(you.page)
        .map(|page| page.name.as_str())
        .unwrap_or("");
    let _ = writeln!(
        note,
        "The person is on page \"{page_name}\" (id {}).",
        you.page
    );
    let view = you.viewport.visible_rect();
    let _ = writeln!(
        note,
        "Their view shows x {:.0} to {:.0}, y {:.0} to {:.0} at {:.0}% zoom.",
        view.x0,
        view.x1,
        view.y0,
        view.y1,
        you.viewport.zoom * 100.0
    );
    note.push_str("</misketch_view>\n\n");
    note
}

/// The layers a message tags, in the order it names them, by name, kind, id
/// and bounds, so Claude can act on them without searching. Empty when none
/// of them exists.
pub fn describe_tags(editor: &Editor, tags: &[LayerTag]) -> String {
    let document = editor.document();
    let mut existing: Vec<NodeId> = Vec::new();
    for id in tags.iter().flat_map(|tag| &tag.layers) {
        if document.node(*id).is_some() && !existing.contains(id) {
            existing.push(*id);
        }
    }
    if existing.is_empty() {
        return String::new();
    }
    let mut note = String::from(
        "<misketch_tags>\nThe message tags these layers, in the order it names them:\n",
    );
    for id in existing.iter().take(LISTED_LAYERS) {
        let Some(node) = document.node(*id) else {
            continue;
        };
        let bounds = document.world_bounds(*id);
        let _ = writeln!(
            note,
            "- \"{}\" ({}, id {id}) at {:.0}, {:.0}, {:.0} × {:.0}",
            node.name,
            kind_name(node.kind),
            bounds.x0,
            bounds.y0,
            bounds.width(),
            bounds.height()
        );
    }
    let more = existing.len().saturating_sub(LISTED_LAYERS);
    if more > 0 {
        let _ = writeln!(note, "- and {more} more layers");
    }
    note.push_str("</misketch_tags>\n\n");
    note
}

/// Where the comment a request came from is pinned, what was said in it,
/// and how to answer there (DESIGN.md §2, rule 6). Empty if the comment is
/// gone.
pub fn describe_comment(editor: &Editor, origin: CommentMessage) -> String {
    let Some(thread) = editor.comments().get(origin.comment) else {
        return String::new();
    };
    let messages: Vec<_> = std::iter::once(&thread.message)
        .chain(&thread.replies)
        .collect();
    let author = messages
        .iter()
        .find(|message| message.id == origin.message)
        .map_or("The person", |message| message.author.as_str());
    let document = editor.document();
    let place = match thread.anchor {
        CommentAnchor::Layer { layer, x, y } => {
            let name = document
                .node(layer)
                .map(|node| node.name.as_str())
                .unwrap_or("");
            format!(
                "on layer \"{name}\" (id {layer}), at {x:.0}, {y:.0} in the layer's own coordinates"
            )
        }
        CommentAnchor::Point { page, x, y } => {
            let name = document
                .node(page)
                .map(|node| node.name.as_str())
                .unwrap_or("");
            format!("on page \"{name}\" (id {page}), at {x:.0}, {y:.0}")
        }
    };
    let conversation: Vec<String> = messages
        .iter()
        .map(|message| format!("- {}: {}", message.author, message.body))
        .collect();
    let id = origin.comment.0;
    format!(
        "<misketch_comment>\n{author} wrote to you in comment {id}, pinned {place}. The thread so far:\n{}\n\
         Make the change at that spot. Then answer in the comment with comment.reply (comment {id}): \
         one or two sentences on what you did or what you need; they read it there.\n</misketch_comment>\n\n",
        conversation.join("\n"),
    )
}

/// What a person wrote in a comment message, for the thread: the text after
/// the mention of Claude, or all of it when nothing follows the mention.
/// `None` if the message is gone or an agent wrote it.
pub fn comment_request(editor: &Editor, origin: CommentMessage) -> Option<String> {
    let thread = editor.comments().get(origin.comment)?;
    let message = std::iter::once(&thread.message)
        .chain(&thread.replies)
        .find(|message| message.id == origin.message)?;
    if message.author_kind == ActorKind::Agent {
        return None;
    }
    let body = message.body.trim();
    let mention = format!("@{}", misketch_editor::AGENT_NAME);
    let after = body
        .find(&mention)
        .map(|at| body[at + mention.len()..].trim())
        .filter(|after| !after.is_empty());
    Some(after.unwrap_or(body).to_owned())
}

fn kind_name(kind: NodeKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}
