//! What Claude is told with each message besides the person's words: where
//! the person looks, the layers the message tags, and where the thread's
//! comment is pinned, so that "make this bigger" means the right layer.

use std::fmt::Write;

use misketch_core::{NodeId, NodeKind};
use misketch_editor::{CommentAnchor, CommentId, Editor};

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

/// Where the pin of a comment's thread is, and `unseen`, what was said there
/// that Claude has not been told (DESIGN.md §2, rule 5). Empty if the
/// comment is gone.
pub fn describe_pin(editor: &Editor, comment: CommentId, unseen: &[String]) -> String {
    let Some(pin) = editor.comments().get(comment) else {
        return String::new();
    };
    let document = editor.document();
    let name = |id: NodeId| {
        document
            .node(id)
            .map(|node| node.name.as_str())
            .unwrap_or("")
    };
    let place = match pin.anchor {
        CommentAnchor::Layer { layer, x, y } => format!(
            "on layer \"{}\" (id {layer}), at {x:.0}, {y:.0} in the layer's own coordinates",
            name(layer)
        ),
        CommentAnchor::Point { page, x, y } => {
            format!("on page \"{}\" (id {page}), at {x:.0}, {y:.0}", name(page))
        }
    };
    let mut note = format!(
        "<misketch_comment>\nThis conversation is comment {}, pinned {place}. A request here is about that spot. \
         The person reads your final message at the pin, so keep it to one or two sentences.\n",
        comment.0
    );
    if !unseen.is_empty() {
        let _ = writeln!(note, "Said there before:");
        for line in unseen {
            let _ = writeln!(note, "- {line}");
        }
    }
    note.push_str("</misketch_comment>\n\n");
    note
}

fn kind_name(kind: NodeKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}
