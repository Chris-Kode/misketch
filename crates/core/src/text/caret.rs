//! Carets and selections on a laid-out text, for in-place editing.

use std::ops::Range;

use kurbo::{Point, Rect};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::{Cluster, TextLayout, TextLine};

/// Which line a caret belongs to when its offset is both the end of a
/// wrapped line and the start of the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Affinity {
    /// At the start of the next line (the usual case).
    #[default]
    Downstream,
    /// At the end of the wrapped line, as after pressing End.
    Upstream,
}

/// A caret position in a text.
///
/// Carets remember the horizontal position that vertical movement started
/// from, so that moving up and down through short lines returns to the same
/// column; keep the caret returned by [`TextLayout::move_caret`] rather than
/// rebuilding it from its offset.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Caret {
    /// UTF-8 byte offset into [`super::TextData::characters`], on a grapheme
    /// boundary.
    pub offset: usize,
    /// The line the caret is shown on when the offset is at a wrap.
    pub affinity: Affinity,
    /// The x coordinate vertical movement aims for.
    goal_x: Option<f64>,
}

impl Caret {
    /// A caret before the character at `offset`.
    pub fn new(offset: usize) -> Self {
        Self {
            offset,
            ..Self::default()
        }
    }

    /// A caret at `offset` shown at the end of the line before when `offset`
    /// is at a wrap.
    pub fn upstream(offset: usize) -> Self {
        Self {
            offset,
            affinity: Affinity::Upstream,
            goal_x: None,
        }
    }
}

impl From<usize> for Caret {
    fn from(offset: usize) -> Self {
        Self::new(offset)
    }
}

/// A caret movement, as bound to arrow keys and their modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Movement {
    /// One user-perceived character back.
    PreviousGrapheme,
    /// One user-perceived character forward.
    NextGrapheme,
    /// To the start of the current or previous word.
    PreviousWord,
    /// To the end of the current or next word.
    NextWord,
    /// To the start of the visual line.
    LineStart,
    /// To the end of the visual line.
    LineEnd,
    /// To the line above, keeping the horizontal position; from the first
    /// line, to the start of the text.
    LineUp,
    /// To the line below, keeping the horizontal position; from the last
    /// line, to the end of the text.
    LineDown,
    /// To the start of the text.
    TextStart,
    /// To the end of the text.
    TextEnd,
}

impl TextLayout {
    /// The caret closest to `point` (layer-local coordinates). Points above
    /// or below the text hit the first or last line; points beside a line
    /// hit its start or end. A point past the end of a wrapped line gives an
    /// upstream caret.
    pub fn hit(&self, point: Point) -> Caret {
        let Some(index) = self
            .lines
            .iter()
            .position(|line| point.y < line.bounds.y1)
            .or(self.lines.len().checked_sub(1))
        else {
            return Caret::new(0);
        };
        self.hit_in_line(index, point.x)
    }

    /// The caret's rectangle: zero wide, spanning the line's font extent
    /// around the baseline. Offsets out of range are clamped.
    pub fn caret_rect(&self, caret: impl Into<Caret>) -> Rect {
        let caret = self.clamp(caret.into());
        let Some(line) = self.line_of(caret).map(|index| &self.lines[index]) else {
            return Rect::ZERO;
        };
        let x = self.caret_x(line, caret.offset);
        Rect::new(
            x,
            line.baseline - line.ascent,
            x,
            line.baseline + line.descent,
        )
    }

    /// Rectangles covering the characters in `range`, one per line fragment
    /// (right-to-left text inside left-to-right text can split a line into
    /// several fragments), each the full line height. A selected line break
    /// shows as a narrow rectangle at the end of its line. Empty or
    /// out-of-range parts select nothing.
    pub fn selection_rects(&self, range: Range<usize>) -> Vec<Rect> {
        let range = self.clamp_offset(range.start)..self.clamp_offset(range.end);
        if range.is_empty() {
            return Vec::new();
        }
        let mut rects = Vec::new();
        for line in &self.lines {
            let mut spans: Vec<(f64, f64)> = line
                .clusters
                .iter()
                .filter_map(|cluster| self.cluster_span(cluster, &range))
                .collect();
            let breaks_after = !line.wrapped
                && range.start <= line.range.end
                && range.end > line.range.end
                && self.characters[line.range.end..].starts_with(['\n', '\u{2028}']);
            if breaks_after {
                let x = self.caret_x(line, line.range.end);
                spans.push((x, x + (line.ascent + line.descent) * 0.25));
            }
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f64, f64)> = Vec::new();
            for (left, right) in spans {
                match merged.last_mut() {
                    Some(last) if left <= last.1 + 0.5 => last.1 = last.1.max(right),
                    _ => merged.push((left, right)),
                }
            }
            rects.extend(
                merged
                    .into_iter()
                    .map(|(left, right)| Rect::new(left, line.bounds.y0, right, line.bounds.y1)),
            );
        }
        rects
    }

    /// The caret after `movement`. Offsets out of range are clamped first.
    pub fn move_caret(&self, caret: Caret, movement: Movement) -> Caret {
        let caret = self.clamp(caret);
        let text = &*self.characters;
        match movement {
            Movement::PreviousGrapheme => Caret::new(
                GraphemeCursor::new(caret.offset, text.len(), true)
                    .prev_boundary(text, 0)
                    .ok()
                    .flatten()
                    .unwrap_or(0),
            ),
            Movement::NextGrapheme => Caret::new(
                GraphemeCursor::new(caret.offset, text.len(), true)
                    .next_boundary(text, 0)
                    .ok()
                    .flatten()
                    .unwrap_or(text.len()),
            ),
            Movement::PreviousWord => Caret::new(
                words(text)
                    .filter(|word| word.start < caret.offset)
                    .last()
                    .map_or(0, |word| word.start),
            ),
            Movement::NextWord => Caret::new(
                words(text)
                    .find(|word| word.end > caret.offset)
                    .map_or(text.len(), |word| word.end),
            ),
            Movement::LineStart => match self.line_of(caret) {
                Some(index) => Caret::new(self.lines[index].range.start),
                None => Caret::new(0),
            },
            Movement::LineEnd => match self.line_of(caret) {
                Some(index) => self.line_end_caret(index),
                None => Caret::new(text.len()),
            },
            Movement::LineUp | Movement::LineDown => {
                let Some(index) = self.line_of(caret) else {
                    return caret;
                };
                let goal_x = caret
                    .goal_x
                    .unwrap_or_else(|| self.caret_x(&self.lines[index], caret.offset));
                let target = if movement == Movement::LineUp {
                    index.checked_sub(1)
                } else {
                    Some(index + 1).filter(|next| *next < self.lines.len())
                };
                let moved = match target {
                    Some(target) => self.hit_in_line(target, goal_x),
                    None if movement == Movement::LineUp => Caret::new(0),
                    None => Caret::new(text.len()),
                };
                Caret {
                    goal_x: Some(goal_x),
                    ..moved
                }
            }
            Movement::TextStart => Caret::new(0),
            Movement::TextEnd => Caret::new(text.len()),
        }
    }

    /// The word (or run of spaces or punctuation) at `offset`, as selected
    /// by a double click. At the boundary right after a word, the word wins.
    pub fn word_range(&self, offset: usize) -> Range<usize> {
        let text = &*self.characters;
        let offset = self.clamp_offset(offset);
        let segments: Vec<Range<usize>> = text
            .split_word_bound_indices()
            .map(|(start, segment)| start..start + segment.len())
            .collect();
        let Some(position) = segments
            .iter()
            .position(|segment| segment.contains(&offset))
            .or(segments.len().checked_sub(1))
        else {
            return offset..offset;
        };
        let at_start = segments[position].start == offset;
        if position > 0
            && (at_start && !is_word(&text[segments[position].clone()]) || offset == text.len())
            && is_word(&text[segments[position - 1].clone()])
            && segments[position - 1].end == offset
        {
            return segments[position - 1].clone();
        }
        segments[position].clone()
    }

    /// The paragraph at `offset` (the text between line breaks, without
    /// them), as selected by a triple click.
    pub fn paragraph_range(&self, offset: usize) -> Range<usize> {
        let text = &*self.characters;
        let offset = self.clamp_offset(offset);
        let start = text[..offset].rfind('\n').map_or(0, |index| index + 1);
        let end = text[offset..]
            .find('\n')
            .map_or(text.len(), |index| offset + index);
        start..end
    }

    fn hit_in_line(&self, index: usize, x: f64) -> Caret {
        let line = &self.lines[index];
        let Some(cluster) = line
            .clusters
            .iter()
            .find(|cluster| x < cluster.right)
            .or(line.clusters.last())
        else {
            return Caret::new(line.range.start);
        };
        let logical_end = line.clusters.iter().map(|cluster| cluster.source.end).max();
        let beyond_end_side = if cluster.right_to_left {
            x < cluster.left
        } else {
            x >= cluster.right
        };
        let offset = if beyond_end_side && Some(cluster.source.end) == logical_end {
            // Past the end of the line, including whitespace hanging at a
            // wrap that has no glyphs.
            line.range.end
        } else if cluster.source.is_empty() {
            cluster.source.start
        } else {
            let boundaries = grapheme_boundaries(&self.characters, cluster.source.clone());
            let width = (cluster.right - cluster.left).max(f64::EPSILON);
            let mut fraction = ((x - cluster.left) / width).clamp(0.0, 1.0);
            if cluster.right_to_left {
                fraction = 1.0 - fraction;
            }
            let step = (fraction * (boundaries.len() - 1) as f64).round() as usize;
            boundaries[step.min(boundaries.len() - 1)]
        };
        let offset = offset.clamp(line.range.start, line.range.end);
        if offset == line.range.end && line.wrapped {
            Caret::upstream(offset)
        } else {
            Caret::new(offset)
        }
    }

    fn line_end_caret(&self, index: usize) -> Caret {
        let line = &self.lines[index];
        if line.wrapped {
            Caret::upstream(line.range.end)
        } else {
            Caret::new(line.range.end)
        }
    }

    /// The index of the line showing `caret`.
    fn line_of(&self, caret: Caret) -> Option<usize> {
        let mut candidates = self
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.range.start <= caret.offset && caret.offset <= line.range.end)
            .map(|(index, _)| index);
        match (candidates.next(), candidates.next()) {
            (Some(first), Some(second)) => Some(
                if caret.affinity == Affinity::Upstream && self.lines[first].wrapped {
                    first
                } else {
                    second
                },
            ),
            (Some(only), None) => Some(only),
            _ if self
                .lines
                .first()
                .is_some_and(|line| caret.offset < line.range.start) =>
            {
                Some(0)
            }
            _ => self.lines.len().checked_sub(1),
        }
    }

    /// The x coordinate of a caret before the character at `offset` on
    /// `line`.
    fn caret_x(&self, line: &TextLine, offset: usize) -> f64 {
        if let Some(cluster) = line
            .clusters
            .iter()
            .find(|cluster| cluster.source.start == offset && offset < line.range.end)
        {
            return leading_edge(cluster);
        }
        if let Some(cluster) = line
            .clusters
            .iter()
            .find(|cluster| cluster.source.start < offset && offset < cluster.source.end)
        {
            let boundaries = grapheme_boundaries(&self.characters, cluster.source.clone());
            let step = boundaries.iter().position(|b| *b >= offset).unwrap_or(0);
            let mut fraction = step as f64 / (boundaries.len() - 1).max(1) as f64;
            if cluster.right_to_left {
                fraction = 1.0 - fraction;
            }
            return cluster.left + (cluster.right - cluster.left) * fraction;
        }
        if let Some(cluster) = line
            .clusters
            .iter()
            .filter(|cluster| cluster.source.end <= offset)
            .max_by_key(|cluster| cluster.source.end)
        {
            return trailing_edge(cluster);
        }
        line.clusters
            .iter()
            .min_by_key(|cluster| cluster.source.start)
            .map_or(line.bounds.x0, leading_edge)
    }

    /// The horizontal extent of the part of `cluster` inside `range`.
    fn cluster_span(&self, cluster: &Cluster, range: &Range<usize>) -> Option<(f64, f64)> {
        let start = cluster.source.start.max(range.start);
        let end = cluster.source.end.min(range.end);
        if start >= end {
            return None;
        }
        if start == cluster.source.start && end == cluster.source.end {
            return Some((cluster.left, cluster.right));
        }
        let boundaries = grapheme_boundaries(&self.characters, cluster.source.clone());
        let steps = (boundaries.len() - 1).max(1) as f64;
        let fraction_of = |offset: usize| {
            let step = boundaries.iter().position(|b| *b >= offset).unwrap_or(0) as f64;
            step / steps
        };
        let (mut from, mut to) = (fraction_of(start), fraction_of(end));
        if cluster.right_to_left {
            (from, to) = (1.0 - to, 1.0 - from);
        }
        let width = cluster.right - cluster.left;
        Some((cluster.left + width * from, cluster.left + width * to))
    }

    fn clamp(&self, caret: Caret) -> Caret {
        Caret {
            offset: self.clamp_offset(caret.offset),
            ..caret
        }
    }

    /// `offset` limited to the text and moved back to a grapheme boundary.
    fn clamp_offset(&self, offset: usize) -> usize {
        let text = &*self.characters;
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let mut cursor = GraphemeCursor::new(offset, text.len(), true);
        match cursor.is_boundary(text, 0) {
            Ok(true) => offset,
            _ => cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0),
        }
    }
}

fn leading_edge(cluster: &Cluster) -> f64 {
    if cluster.right_to_left {
        cluster.right
    } else {
        cluster.left
    }
}

fn trailing_edge(cluster: &Cluster) -> f64 {
    if cluster.right_to_left {
        cluster.left
    } else {
        cluster.right
    }
}

/// Grapheme boundaries within `range` of `text`, including both ends.
fn grapheme_boundaries(text: &str, range: Range<usize>) -> Vec<usize> {
    let mut boundaries: Vec<usize> = text[range.clone()]
        .grapheme_indices(true)
        .map(|(offset, _)| range.start + offset)
        .collect();
    boundaries.push(range.end);
    boundaries
}

/// The ranges of words (segments containing letters or digits) in `text`.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.split_word_bound_indices()
        .filter(|(_, segment)| is_word(segment))
        .map(|(start, segment)| start..start + segment.len())
}

fn is_word(segment: &str) -> bool {
    segment.chars().any(char::is_alphanumeric)
}
