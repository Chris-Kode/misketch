//! Editing a [`TextData`]: replacing characters and restyling ranges while
//! keeping `spans` ordered, non-overlapping and minimal.

use std::ops::Range;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use super::{
    AxisTag, FontFeature, LetterSpacing, LineHeight, ListKind, ListStyle, MAX_LIST_LEVEL,
    Paragraph, TextCase, TextData, TextDecoration, TextSpan, TextStyle, fonts,
};
use crate::Paint;

/// A property's value over a range of text: the same everywhere, or varying.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mixed<T> {
    /// Every character in the range has this value.
    Same(T),
    /// The value varies within the range.
    Mixed,
}

impl<T: PartialEq + Clone> Mixed<T> {
    fn merge(&mut self, value: &T) {
        if matches!(self, Mixed::Same(current) if current != value) {
            *self = Mixed::Mixed;
        }
    }
}

/// The style of a range of text, property by property, as the inspector
/// shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[allow(missing_docs)]
pub struct RangeStyle {
    pub font_family: Mixed<String>,
    pub font_weight: Mixed<u16>,
    pub italic: Mixed<bool>,
    pub font_size: Mixed<f64>,
    pub line_height: Mixed<LineHeight>,
    pub letter_spacing: Mixed<LetterSpacing>,
    pub paragraph_spacing: Mixed<f64>,
    pub decoration: Mixed<TextDecoration>,
    pub case: Mixed<TextCase>,
    pub features: Mixed<BTreeMap<FontFeature, bool>>,
    pub variations: Mixed<BTreeMap<AxisTag, f64>>,
    pub paragraph_indent: Mixed<f64>,
    pub list_spacing: Mixed<f64>,
    /// The range's own fills; `Same(None)` means the layer's fills.
    pub fills: Mixed<Option<Vec<Paint>>>,
    /// The link over the range; `Same(None)` means no link.
    pub link: Mixed<Option<String>>,
    /// The list settings of the characters in the range.
    pub list: Mixed<Option<ListStyle>>,
}

impl RangeStyle {
    fn of(segment: &Segment) -> Self {
        let style = &segment.style;
        Self {
            font_family: Mixed::Same(style.font_family.clone()),
            font_weight: Mixed::Same(style.font_weight),
            italic: Mixed::Same(style.italic),
            font_size: Mixed::Same(style.font_size),
            line_height: Mixed::Same(style.line_height),
            letter_spacing: Mixed::Same(style.letter_spacing),
            paragraph_spacing: Mixed::Same(style.paragraph_spacing),
            decoration: Mixed::Same(style.decoration),
            case: Mixed::Same(style.case),
            features: Mixed::Same(style.features.clone()),
            variations: Mixed::Same(style.variations.clone()),
            paragraph_indent: Mixed::Same(style.paragraph_indent),
            list_spacing: Mixed::Same(style.list_spacing),
            fills: Mixed::Same(segment.fills.clone()),
            link: Mixed::Same(segment.link.clone()),
            list: Mixed::Same(segment.list),
        }
    }

    fn merge(&mut self, segment: &Segment) {
        let style = &segment.style;
        self.font_family.merge(&style.font_family);
        self.font_weight.merge(&style.font_weight);
        self.italic.merge(&style.italic);
        self.font_size.merge(&style.font_size);
        self.line_height.merge(&style.line_height);
        self.letter_spacing.merge(&style.letter_spacing);
        self.paragraph_spacing.merge(&style.paragraph_spacing);
        self.decoration.merge(&style.decoration);
        self.case.merge(&style.case);
        self.features.merge(&style.features);
        self.variations.merge(&style.variations);
        self.paragraph_indent.merge(&style.paragraph_indent);
        self.list_spacing.merge(&style.list_spacing);
        self.fills.merge(&segment.fills);
        self.link.merge(&segment.link);
        self.list.merge(&segment.list);
    }
}

/// A maximal range of characters drawn with one span's style (or the base
/// style), as layout sees it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StyleRun {
    pub range: Range<usize>,
    /// Index into [`TextData::spans`]; `None` for the base style.
    pub span: Option<usize>,
}

/// One styled piece of the text, in a form that is easy to cut and merge.
#[derive(Clone, Debug, PartialEq)]
struct Segment {
    range: Range<usize>,
    style: TextStyle,
    fills: Option<Vec<Paint>>,
    link: Option<String>,
    list: Option<ListStyle>,
}

impl Segment {
    /// Whether `other` is formatted exactly like this segment.
    fn formatted_like(&self, other: &Segment) -> bool {
        self.style == other.style
            && self.fills == other.fills
            && self.link == other.link
            && self.list == other.list
    }

    /// Whether the segment carries anything beyond its style.
    fn has_range_data(&self) -> bool {
        self.fills.is_some() || self.link.is_some() || self.list.is_some()
    }
}

impl TextData {
    /// Replaces the characters in `range` with `text` and returns the range
    /// the new text occupies. Inserted text takes the style (and fills) of
    /// the first replaced character or, when inserting at a caret, of the
    /// character before it, as in Figma. Spans after the edit move with
    /// their characters.
    ///
    /// The range is clamped to the text and widened to character boundaries,
    /// so any range is accepted.
    pub fn replace(&mut self, range: Range<usize>, text: &str) -> Range<usize> {
        let range = self.clamp(range);
        let inserted = range.start..range.start + text.len();
        let template = self.insertion_segment(range.clone());
        let delta = text.len() as isize - range.len() as isize;
        let shift = |offset: usize| (offset as isize + delta) as usize;

        let mut segments = Vec::new();
        for segment in self.segments() {
            if segment.range.start < range.start {
                segments.push(Segment {
                    range: segment.range.start..segment.range.end.min(range.start),
                    ..segment.clone()
                });
            }
            if segment.range.end > range.end {
                segments.push(Segment {
                    range: shift(segment.range.start.max(range.end))..shift(segment.range.end),
                    ..segment
                });
            }
        }
        segments.push(Segment {
            range: inserted.clone(),
            ..template
        });
        segments.sort_by_key(|segment| segment.range.start);

        self.characters.replace_range(range, text);
        self.set_segments(segments);
        inserted
    }

    /// Changes the style of the characters in `range` with `change`, which
    /// receives each distinct style in the range, splitting and merging
    /// spans as needed. Changing the whole text changes the base style.
    /// With empty characters, `change` applies to the base style (what typed
    /// text will use); an empty range of non-empty text changes nothing.
    pub fn update_style(&mut self, range: Range<usize>, mut change: impl FnMut(&mut TextStyle)) {
        if self.characters.is_empty() {
            change(&mut self.style);
            return;
        }
        self.edit_segments(range, |segment| change(&mut segment.style));
    }

    /// Paints the characters in `range` with `fills`; `None` returns them to
    /// the layer's fills.
    pub fn set_fills(&mut self, range: Range<usize>, fills: Option<Vec<Paint>>) {
        self.edit_segments(range, |segment| segment.fills = fills.clone());
    }

    /// Links the characters in `range` to `url`, or with `None` removes
    /// their link. The link is drawn with the range's own style.
    pub fn set_link(&mut self, range: Range<usize>, url: Option<String>) {
        self.edit_segments(range, |segment| segment.link = url.clone());
    }

    /// The URL linked from the character at `offset` (the one after a caret
    /// placed there), if any. Offsets out of range have no link.
    pub fn link_at(&self, offset: usize) -> Option<&str> {
        let run = self
            .style_runs()
            .into_iter()
            .find(|run| run.range.contains(&offset))?;
        self.spans.get(run.span?)?.link.as_deref()
    }

    /// The text's paragraphs, in order. A text always has at least one; a
    /// trailing `\n` starts an empty last paragraph. Each paragraph's list
    /// settings are those of its first character, which for an empty
    /// paragraph is the `\n` ending it (for an empty last paragraph, the one
    /// before it, so a new line typed after a list item continues the list).
    pub fn paragraphs(&self) -> Vec<Paragraph> {
        let segments = self.segments();
        // A paragraph's first character; an empty last paragraph has none,
        // so the line break before it stands in.
        let list_at = |offset: usize| {
            let probe = offset.min(self.characters.len().saturating_sub(1));
            segments
                .iter()
                .find(|segment| segment.range.contains(&probe))
                .and_then(|segment| segment.list)
        };
        let mut paragraphs = Vec::new();
        let mut start = 0;
        for (index, character) in self.characters.char_indices() {
            if character == '\n' {
                paragraphs.push(Paragraph {
                    range: start..index,
                    list: list_at(start),
                });
                start = index + 1;
            }
        }
        let end = self.characters.len();
        paragraphs.push(Paragraph {
            range: start..end,
            list: list_at(start),
        });
        paragraphs
    }

    /// Makes every paragraph that `range` touches a list item of `kind`
    /// (keeping each one's level), or with `None` a plain paragraph again.
    /// Typing Enter at the end of a list item continues the list, since the
    /// new paragraph takes the list of the character before it.
    pub fn set_list(&mut self, range: Range<usize>, kind: Option<ListKind>) {
        for paragraph in self.paragraphs_touching(range) {
            let level = self
                .paragraphs()
                .into_iter()
                .find(|candidate| candidate.range.start == paragraph.start)
                .and_then(|candidate| candidate.list)
                .map_or(0, |list| list.level);
            let list = kind.map(|kind| ListStyle { kind, level });
            self.set_paragraph_list(paragraph, list);
        }
    }

    /// What Enter does: replaces `range` with a paragraph break and returns
    /// the caret offset after it. The new paragraph continues the list the
    /// caret was in (it takes the style of the text before it). Enter in an
    /// empty list item instead leaves the list one level (an outdent for a
    /// nested item, a plain paragraph at level 0) and the caret stays.
    pub fn break_paragraph(&mut self, range: Range<usize>) -> usize {
        let range = self.clamp(range);
        if range.is_empty()
            && let Some(paragraph) = self.paragraph_at(range.start)
            && paragraph.range.is_empty()
            && paragraph.list.is_some()
        {
            self.leave_list(range.start);
            return range.start;
        }
        self.replace(range, "\n").end
    }

    /// Starts a list when the text typed at the beginning of a plain
    /// paragraph, up to `caret`, is a list marker: `- `, `* ` or `• ` start
    /// a bulleted list, `1. ` or `1) ` a numbered one. Call it after typing
    /// a space. Removes the marker, makes the paragraph a list item and
    /// returns the new caret offset; `None` (nothing changed) otherwise.
    ///
    /// A list needs a character to live on: when removing the marker
    /// empties the whole text, the paragraph stays plain.
    pub fn start_list_from_marker(&mut self, caret: usize) -> Option<usize> {
        let paragraph = self.paragraph_at(caret)?;
        if paragraph.list.is_some() || caret < paragraph.range.start {
            return None;
        }
        let kind = match &self.characters[paragraph.range.start..caret] {
            "- " | "* " | "• " => ListKind::Bulleted,
            "1. " | "1) " => ListKind::Numbered,
            _ => return None,
        };
        let start = paragraph.range.start;
        self.replace(start..caret, "");
        self.set_list(start..start, Some(kind));
        Some(start)
    }

    /// What Backspace at the start of a list item does: leaves the list one
    /// level (outdent, or a plain paragraph at level 0) instead of deleting
    /// the line break before it. Returns whether it applied; when it did not
    /// (the caret is not at the start of a list item), delete as usual.
    pub fn leave_list_at_start(&mut self, caret: usize) -> bool {
        let Some(paragraph) = self.paragraph_at(caret) else {
            return false;
        };
        if paragraph.range.start != caret || paragraph.list.is_none() {
            return false;
        }
        self.leave_list(caret);
        true
    }

    /// The paragraph containing `offset` (at its end included).
    fn paragraph_at(&self, offset: usize) -> Option<Paragraph> {
        self.paragraphs()
            .into_iter()
            .find(|paragraph| paragraph.range.start <= offset && offset <= paragraph.range.end)
    }

    /// Moves the list item at `offset` one level out, or out of the list.
    fn leave_list(&mut self, offset: usize) {
        match self
            .paragraph_at(offset)
            .and_then(|paragraph| paragraph.list)
        {
            Some(list) if list.level > 0 => self.change_list_level(offset..offset, -1),
            Some(_) => self.set_list(offset..offset, None),
            None => {}
        }
    }

    /// Changes the nesting level of the list items `range` touches by
    /// `delta` (Tab is `+1`, Shift-Tab `-1`), between 0 and
    /// [`MAX_LIST_LEVEL`]. Plain paragraphs are left alone.
    pub fn change_list_level(&mut self, range: Range<usize>, delta: i32) {
        for paragraph in self.paragraphs_touching(range) {
            let current = self
                .paragraphs()
                .into_iter()
                .find(|candidate| candidate.range.start == paragraph.start)
                .and_then(|candidate| candidate.list);
            if let Some(mut list) = current {
                list.level = (i64::from(list.level) + i64::from(delta))
                    .clamp(0, i64::from(MAX_LIST_LEVEL)) as u32;
                self.set_paragraph_list(paragraph, Some(list));
            }
        }
    }

    /// The ranges of the paragraphs `range` touches, each including the
    /// `\n` that ends it (so its list setting covers the whole paragraph).
    fn paragraphs_touching(&self, range: Range<usize>) -> Vec<Range<usize>> {
        let range = self.clamp(range);
        self.paragraphs()
            .into_iter()
            .filter(|paragraph| {
                paragraph.range.start <= range.end && range.start <= paragraph.range.end
            })
            .map(|paragraph| {
                let end = (paragraph.range.end + 1).min(self.characters.len());
                paragraph.range.start..end
            })
            .collect()
    }

    /// Sets the list of one paragraph. An empty last paragraph has no
    /// characters to carry the setting, so its list comes from the line
    /// break before it.
    fn set_paragraph_list(&mut self, paragraph: Range<usize>, list: Option<ListStyle>) {
        let range = if paragraph.is_empty() {
            paragraph.start.saturating_sub(1)..paragraph.start
        } else {
            paragraph
        };
        self.edit_segments(range, |segment| segment.list = list);
    }

    /// The style of the characters in `range`, property by property. An
    /// empty range answers with the style text typed there would get.
    pub fn style_in(&self, range: Range<usize>) -> RangeStyle {
        let range = self.clamp(range);
        if range.is_empty() {
            return RangeStyle::of(&self.insertion_segment(range));
        }
        let mut segments = self
            .segments()
            .into_iter()
            .filter(|segment| segment.range.start < range.end && segment.range.end > range.start);
        let first = segments
            .next()
            .expect("a non-empty range touches a segment");
        let mut style = RangeStyle::of(&first);
        for segment in segments {
            style.merge(&segment);
        }
        style
    }

    /// The font families this text uses that are not available, sorted and
    /// without duplicates. Those characters are drawn with the default
    /// family ([`fonts::DEFAULT_FAMILY`]) until the family is installed or
    /// registered.
    pub fn missing_fonts(&self) -> Vec<String> {
        let mut missing: Vec<String> = std::iter::once(&self.style)
            .chain(self.spans.iter().map(|span| &span.style))
            .map(|style| style.font_family.clone())
            .filter(|family| !fonts::is_available(family))
            .collect();
        missing.sort();
        missing.dedup();
        missing
    }

    /// The text split into maximal styled runs that cover every character,
    /// tolerating spans that are out of range, overlapping or not on
    /// character boundaries.
    pub(super) fn style_runs(&self) -> Vec<StyleRun> {
        let length = self.characters.len();
        let mut runs = Vec::new();
        let mut covered = 0;
        for (index, span) in self.spans.iter().enumerate() {
            let start = self.floor_boundary(span.start).max(covered);
            let end = self.ceil_boundary(span.end.min(length));
            if end <= start {
                continue;
            }
            if start > covered {
                runs.push(StyleRun {
                    range: covered..start,
                    span: None,
                });
            }
            runs.push(StyleRun {
                range: start..end,
                span: Some(index),
            });
            covered = end;
        }
        if covered < length {
            runs.push(StyleRun {
                range: covered..length,
                span: None,
            });
        }
        runs
    }

    /// The style of a run.
    pub(super) fn style_of(&self, span: Option<usize>) -> &TextStyle {
        span.and_then(|index| self.spans.get(index))
            .map_or(&self.style, |span| &span.style)
    }

    fn insertion_segment(&self, range: Range<usize>) -> Segment {
        let probe = if range.is_empty() {
            range.start.saturating_sub(1)
        } else {
            range.start
        };
        let segments = self.segments();
        segments
            .iter()
            .find(|segment| segment.range.contains(&probe))
            .or(segments.last())
            .cloned()
            .unwrap_or_else(|| Segment {
                range: 0..0,
                style: self.style.clone(),
                fills: None,
                link: None,
                list: None,
            })
    }

    fn edit_segments(&mut self, range: Range<usize>, mut change: impl FnMut(&mut Segment)) {
        let range = self.clamp(range);
        if range.is_empty() {
            return;
        }
        let mut segments = Vec::new();
        for segment in self.segments() {
            let inside = segment.range.start.max(range.start)..segment.range.end.min(range.end);
            if inside.is_empty() {
                segments.push(segment);
                continue;
            }
            if segment.range.start < inside.start {
                segments.push(Segment {
                    range: segment.range.start..inside.start,
                    ..segment.clone()
                });
            }
            let mut changed = Segment {
                range: inside.clone(),
                ..segment.clone()
            };
            change(&mut changed);
            segments.push(changed);
            if inside.end < segment.range.end {
                segments.push(Segment {
                    range: inside.end..segment.range.end,
                    ..segment
                });
            }
        }
        self.set_segments(segments);
    }

    fn segments(&self) -> Vec<Segment> {
        self.style_runs()
            .into_iter()
            .map(|run| {
                let span = run.span.map(|index| &self.spans[index]);
                Segment {
                    range: run.range,
                    style: span.map_or_else(|| self.style.clone(), |span| span.style.clone()),
                    fills: span.and_then(|span| span.fills.clone()),
                    link: span.and_then(|span| span.link.clone()),
                    list: span.and_then(|span| span.list),
                }
            })
            .collect()
    }

    /// Stores ordered segments covering the text as spans: neighbors with
    /// equal styling merge, a style shared by every character becomes the
    /// base style, and segments that match the base disappear.
    fn set_segments(&mut self, segments: Vec<Segment>) {
        let mut merged: Vec<Segment> = Vec::new();
        for segment in segments
            .into_iter()
            .filter(|segment| !segment.range.is_empty())
        {
            match merged.last_mut() {
                Some(last)
                    if last.range.end == segment.range.start && last.formatted_like(&segment) =>
                {
                    last.range.end = segment.range.end;
                }
                _ => merged.push(segment),
            }
        }
        if let Some(first) = merged.first()
            && merged.iter().all(|segment| segment.style == first.style)
        {
            self.style = first.style.clone();
        }
        self.spans = merged
            .into_iter()
            .filter(|segment| segment.style != self.style || segment.has_range_data())
            .map(|segment| TextSpan {
                start: segment.range.start,
                end: segment.range.end,
                style: segment.style,
                fills: segment.fills,
                link: segment.link,
                list: segment.list,
            })
            .collect();
    }

    /// `range` limited to the text, widened to character boundaries.
    fn clamp(&self, range: Range<usize>) -> Range<usize> {
        let length = self.characters.len();
        let start = self.floor_boundary(range.start.min(length));
        let end = self.ceil_boundary(range.end.clamp(start, length));
        start..end
    }

    fn floor_boundary(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.characters.len());
        while !self.characters.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    fn ceil_boundary(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.characters.len());
        while !self.characters.is_char_boundary(offset) {
            offset += 1;
        }
        offset
    }
}
