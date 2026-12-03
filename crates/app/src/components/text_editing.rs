//! Text positions shared by the text components: grapheme and word
//! boundaries, the UTF-16 offsets platform input methods use, and the
//! rectangles behind a stretch of wrapped text. Offsets
//! are UTF-8 byte offsets into the text unless named otherwise.

use std::ops::Range;

use gpui::{Bounds, Pixels, Point, point};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::metrics;

/// The grapheme boundary before `offset`, or 0.
pub fn previous_boundary(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true)
        .rev()
        .find_map(|(index, _)| (index < offset).then_some(index))
        .unwrap_or(0)
}

/// The grapheme boundary after `offset`, or the end.
pub fn next_boundary(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true)
        .find_map(|(index, _)| (index > offset).then_some(index))
        .unwrap_or(text.len())
}

/// The start of the word before `offset`, or 0.
pub fn previous_word_start(text: &str, offset: usize) -> usize {
    text.unicode_word_indices()
        .rev()
        .find_map(|(index, _)| (index < offset).then_some(index))
        .unwrap_or(0)
}

/// The end of the word after `offset`, or the end.
pub fn next_word_end(text: &str, offset: usize) -> usize {
    text.unicode_word_indices()
        .find_map(|(index, word)| (index + word.len() > offset).then_some(index + word.len()))
        .unwrap_or(text.len())
}

/// The word (or run of punctuation or spaces) touching `offset`.
pub fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    text.split_word_bound_indices()
        .map(|(index, word)| index..index + word.len())
        .find(|range| range.contains(&offset) || range.end == offset && offset == text.len())
        .unwrap_or(offset..offset)
}

/// The UTF-8 offset of the UTF-16 offset `offset`.
pub fn offset_from_utf16(text: &str, offset: usize) -> usize {
    let mut utf8_offset = 0;
    let mut utf16_count = 0;
    for character in text.chars() {
        if utf16_count >= offset {
            break;
        }
        utf16_count += character.len_utf16();
        utf8_offset += character.len_utf8();
    }
    utf8_offset
}

/// The UTF-16 offset of the UTF-8 offset `offset`.
pub fn offset_to_utf16(text: &str, offset: usize) -> usize {
    let mut utf16_offset = 0;
    let mut utf8_count = 0;
    for character in text.chars() {
        if utf8_count >= offset {
            break;
        }
        utf8_count += character.len_utf8();
        utf16_offset += character.len_utf16();
    }
    utf16_offset
}

/// A UTF-8 range as UTF-16.
pub fn range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    offset_to_utf16(text, range.start)..offset_to_utf16(text, range.end)
}

/// A UTF-16 range as UTF-8.
pub fn range_from_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    offset_from_utf16(text, range.start)..offset_from_utf16(text, range.end)
}

/// The rectangles covering text from `start` to `end` (the top-left corners
/// of its first and last places), one per visual row, in a block reaching
/// from `left` to `right`.
pub(crate) fn span_rows(
    start: Point<Pixels>,
    end: Point<Pixels>,
    line_height: Pixels,
    left: Pixels,
    right: Pixels,
) -> Vec<Bounds<Pixels>> {
    let row = |from: Pixels, to: Pixels, top: Pixels| {
        Bounds::from_corners(
            point(from, top),
            point(to.max(from + metrics::CARET), top + line_height),
        )
    };
    if start.y == end.y {
        return vec![row(start.x, end.x, start.y)];
    }
    let mut rows = vec![row(start.x, right, start.y)];
    let mut top = start.y + line_height;
    while top < end.y {
        rows.push(row(left, right, top));
        top += line_height;
    }
    rows.push(row(left, end.x, end.y));
    rows
}
