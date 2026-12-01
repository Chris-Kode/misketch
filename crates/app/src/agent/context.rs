//! What Claude is told about the person's view with each message, so that
//! "make this bigger" means the layer the person has selected.

use std::fmt::Write;

use misketch_core::NodeKind;
use misketch_editor::Editor;

/// Most selected layers listed by name; the rest are counted.
const LISTED_SELECTION: usize = 12;

/// A short note on the person's page, view and selection, prepended to their
/// message. Ids let Claude act on the selection without searching.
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
    if you.selection.is_empty() {
        note.push_str("They have nothing selected.\n");
    } else {
        note.push_str("They have selected:\n");
        for id in you.selection.iter().take(LISTED_SELECTION) {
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
        let more = you.selection.len().saturating_sub(LISTED_SELECTION);
        if more > 0 {
            let _ = writeln!(note, "- and {more} more layers");
        }
    }
    note.push_str("</misketch_view>\n\n");
    note
}

fn kind_name(kind: NodeKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}
