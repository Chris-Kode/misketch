//! Layer tags (DESIGN.md §8, *Layer tag* and *Selection tags*): layers
//! named inside a message as one unit of its text. A message keeps its
//! words as written, with each tag's bytes and the layers it stands for.

use std::ops::Range;

use misketch_core::NodeId;
use misketch_editor::Editor;
use serde::{Deserialize, Serialize};

/// The space inside a tag: it keeps the tag's words on one line, and tells
/// them from the words around it.
pub const HELD_SPACE: char = '\u{a0}';

/// Most characters of a layer's name a tag shows.
const NAME_CHARS: usize = crate::theme::metrics::LAYER_TAG_MAX;

/// Most selected layers offered as one tag each.
const OFFERED_SINGLY: usize = 3;

/// A tag in a message's text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerTag {
    /// The first byte of the text it covers.
    pub start: usize,
    /// The byte after the last it covers.
    pub end: usize,
    /// The layers it names; one, or several for `N layers`.
    pub layers: Vec<NodeId>,
}

impl LayerTag {
    /// The bytes of the text it covers.
    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// The words of a tag reading `name`.
pub fn tag_words(name: &str) -> String {
    let mut shown: String = name.chars().take(NAME_CHARS).collect();
    if name.chars().count() > NAME_CHARS {
        shown.push('…');
    }
    let shown: String = shown
        .chars()
        .map(|character| {
            if character.is_whitespace() {
                HELD_SPACE
            } else {
                character
            }
        })
        .collect();
    format!("{HELD_SPACE}{shown}{HELD_SPACE}")
}

/// The words of a tag for `layers` as they are now: the layer's name for
/// one, `N layers` for more. `None` when none of them exists.
pub fn words_for(editor: &Editor, layers: &[NodeId]) -> Option<String> {
    let document = editor.document();
    let existing: Vec<_> = layers.iter().filter_map(|id| document.node(*id)).collect();
    match existing.as_slice() {
        [] => None,
        // An unnamed layer reads as its kind, as in the layer list.
        [node] if node.name.is_empty() => Some(tag_words(node.kind.label())),
        [node] => Some(tag_words(&node.name)),
        several => Some(tag_words(&format!("{} layers", several.len()))),
    }
}

/// The tags a selection is offered as: one per layer up to three, else one
/// for all of them.
pub fn offered(selection: &[NodeId]) -> Vec<Vec<NodeId>> {
    if selection.len() <= OFFERED_SINGLY {
        selection.iter().map(|layer| vec![*layer]).collect()
    } else {
        vec![selection.to_vec()]
    }
}

/// `text` as words, for what reads it that way: a title, a run's label, or
/// Claude. The spaces that pad a tag go, so a tag reads as its name with one
/// space beside it and none at the end of a line; other spacing is kept.
pub fn plain(text: &str) -> String {
    let space = |character: char| character == ' ' || character == HELD_SPACE;
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(space) {
        plain.push_str(&rest[..start]);
        let from = &rest[start..];
        let (run, after) = from.split_at(from.find(|c| !space(c)).unwrap_or(from.len()));
        if !run.contains(HELD_SPACE) {
            plain.push_str(run);
        } else if !(plain.is_empty() || plain.ends_with('\n'))
            && !(after.is_empty() || after.starts_with('\n'))
        {
            plain.push(' ');
        }
        rest = after;
    }
    plain.push_str(rest);
    plain
}

/// Takes the blank space off both ends of a message, keeping `tags` on
/// their words.
pub fn trim(text: &mut String, tags: &mut [LayerTag]) {
    let blank = |character: char| character.is_whitespace() && character != HELD_SPACE;
    let end = text.trim_end_matches(blank).len();
    text.truncate(end);
    let lead = text.len() - text.trim_start_matches(blank).len();
    text.drain(..lead);
    for tag in tags {
        tag.start = tag.start.saturating_sub(lead);
        tag.end = tag.end.saturating_sub(lead);
    }
}
