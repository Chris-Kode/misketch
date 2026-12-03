//! Text content, its styling, and text layout.
//!
//! [`TextData`] is what a text layer stores, with editing helpers that keep
//! its styled spans consistent ([`TextData::replace`],
//! [`TextData::update_style`], [`TextData::set_fills`],
//! [`TextData::style_in`]). [`layout`] turns it into positioned glyph
//! outlines for rendering and measuring, and the resulting [`TextLayout`]
//! answers caret and selection questions for in-place editing. Callers never
//! deal with fonts, shaping or line breaking; [`fonts`] lists what families
//! exist and registers more.
//!
//! All offsets are UTF-8 byte offsets into [`TextData::characters`].

mod caret;
mod editing;
mod engine;
pub mod fonts;
mod glyphs;
mod typography;

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use kurbo::{BezPath, Rect, Size};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Paint, is_default};

pub use caret::{Affinity, Caret, Movement};
pub use editing::{Mixed, RangeStyle};
pub use glyphs::{ColorGlyph, GlyphImage};
pub use typography::{
    AxisTag, FontAxis, FontFeature, InvalidAxisTag, LeadingTrim, ListKind, ListStyle,
    MAX_LIST_LEVEL, Paragraph, UnknownFeature, set_feature,
};

/// Distance between baselines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "unit", content = "value", rename_all = "snake_case")]
pub enum LineHeight {
    /// The font's own line spacing.
    #[default]
    Auto,
    /// An absolute height in pixels.
    Px(f64),
    /// A percentage of the font size; 100.0 means equal to the font size.
    Percent(f64),
}

/// Extra space between characters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "unit", content = "value", rename_all = "snake_case")]
pub enum LetterSpacing {
    /// An absolute amount in pixels.
    Px(f64),
    /// A percentage of the font size.
    Percent(f64),
}

impl Default for LetterSpacing {
    fn default() -> Self {
        LetterSpacing::Percent(0.0)
    }
}

/// A line drawn through or under text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum TextDecoration {
    #[default]
    None,
    Underline,
    Strikethrough,
}

/// A letter-case transformation applied when text is displayed. The stored
/// characters never change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextCase {
    /// As typed.
    #[default]
    Original,
    /// UPPER CASE.
    Upper,
    /// lower case.
    Lower,
    /// Title Case: the first letter of each word in upper case.
    Title,
    /// Lowercase letters as small capitals (the font's `smcp` feature).
    SmallCaps,
    /// Every letter as a small capital (`smcp` and `c2sc`).
    AllSmallCaps,
}

/// Horizontal alignment of lines inside the text box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justified,
}

/// Vertical alignment of the text block inside the text box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum TextVerticalAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

/// How a text layer's box follows its content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextAutoResize {
    /// The box grows in both directions; lines break only at newlines.
    #[default]
    WidthAndHeight,
    /// The width is fixed; the height follows the wrapped content.
    Height,
    /// Both width and height are fixed.
    Fixed,
}

/// Character-level styling.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TextStyle {
    /// Font family name, such as `Inter`.
    pub font_family: String,
    /// Weight from 100 (thin) to 900 (black); 400 is regular.
    pub font_weight: u16,
    /// Use the italic face.
    #[serde(skip_serializing_if = "is_default")]
    pub italic: bool,
    /// Font size in pixels.
    pub font_size: f64,
    /// Distance between baselines.
    #[serde(skip_serializing_if = "is_default")]
    pub line_height: LineHeight,
    /// Extra space between characters.
    #[serde(skip_serializing_if = "is_default")]
    pub letter_spacing: LetterSpacing,
    /// Extra space after each paragraph, in pixels.
    #[serde(skip_serializing_if = "is_default")]
    pub paragraph_spacing: f64,
    /// Underline or strikethrough.
    #[serde(skip_serializing_if = "is_default")]
    pub decoration: TextDecoration,
    /// Letter-case transformation applied on display.
    #[serde(skip_serializing_if = "is_default")]
    pub case: TextCase,
    /// OpenType features turned on (`true`) or off (`false`); features not
    /// listed keep the font's default. See [`set_feature`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<FontFeature, bool>,
    /// Values of variable font axes, by tag; axes the font lacks are ignored
    /// and values are clamped to each axis' range. A `wght` value here wins
    /// over `font_weight` (rounded to 1–1000): it sets the axis of a variable
    /// face and, in a family of static faces, picks the nearest one, exactly
    /// as `font_weight` would.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub variations: BTreeMap<AxisTag, f64>,
    /// Indent of the first line of each paragraph, in pixels (list items
    /// are indented by their level instead).
    #[serde(skip_serializing_if = "is_default")]
    pub paragraph_indent: f64,
    /// Extra space between consecutive list items, in pixels, used instead
    /// of `paragraph_spacing` between them.
    #[serde(skip_serializing_if = "is_default")]
    pub list_spacing: f64,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: "Inter".to_owned(),
            font_weight: 400,
            italic: false,
            font_size: 12.0,
            line_height: LineHeight::default(),
            letter_spacing: LetterSpacing::default(),
            paragraph_spacing: 0.0,
            decoration: TextDecoration::default(),
            case: TextCase::default(),
            features: BTreeMap::new(),
            variations: BTreeMap::new(),
            paragraph_indent: 0.0,
            list_spacing: 0.0,
        }
    }
}

/// A range of characters styled differently from the rest of the layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextSpan {
    /// First byte of the range in [`TextData::characters`] (UTF-8).
    pub start: usize,
    /// One past the last byte of the range.
    pub end: usize,
    /// The style of this range, replacing the layer's style.
    pub style: TextStyle,
    /// Fills for this range; `None` uses the layer's fills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fills: Option<Vec<Paint>>,
    /// The URL this range links to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The list the paragraphs starting in this range belong to. A
    /// paragraph takes the list of its first character (see
    /// [`TextData::paragraphs`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<ListStyle>,
}

/// The content and typography of a text layer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TextData {
    /// The text itself. `\n` starts a new paragraph.
    pub characters: String,
    /// The style of every character not covered by a span.
    pub style: TextStyle,
    /// Ranges with their own style, ordered and non-overlapping.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<TextSpan>,
    /// How the layer's box follows the content.
    #[serde(skip_serializing_if = "is_default")]
    pub auto_resize: TextAutoResize,
    /// Horizontal alignment of lines.
    #[serde(skip_serializing_if = "is_default")]
    pub align: TextAlign,
    /// Vertical alignment of the block inside the box.
    #[serde(skip_serializing_if = "is_default")]
    pub vertical_align: TextVerticalAlign,
    /// End the text with an ellipsis when it does not fit.
    #[serde(skip_serializing_if = "is_default")]
    pub truncate: bool,
    /// With `truncate`, the most lines to show; `None` fits the box height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u32>,
    /// Let punctuation that starts a line (quotes, dashes, brackets) hang
    /// into the margin so the letters align.
    #[serde(skip_serializing_if = "is_default")]
    pub hanging_punctuation: bool,
    /// Let list markers hang into the margin, so list text aligns with the
    /// paragraphs around it.
    #[serde(skip_serializing_if = "is_default")]
    pub hanging_list: bool,
    /// Measure the block from the first line's cap height to the last
    /// line's baseline instead of by full line boxes.
    #[serde(skip_serializing_if = "is_default")]
    pub leading_trim: LeadingTrim,
}

/// One laid-out line of text, in the layer's local coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLine {
    /// The bytes of [`TextData::characters`] shown on this line, without the
    /// line break that ends it. Consecutive lines of a paragraph share their
    /// boundary: a wrapped line ends where the next one starts.
    pub range: Range<usize>,
    /// The line's box: full line height, from the first glyph's origin to the
    /// last glyph's advance. Empty lines have zero width at the aligned
    /// position.
    pub bounds: Rect,
    /// The y coordinate of the baseline.
    pub baseline: f64,
    /// Extent of the line's fonts above the baseline, in pixels.
    ascent: f64,
    /// Extent of the line's fonts below the baseline, in pixels.
    descent: f64,
    /// Whether the line was broken to fit the width, so that the next line
    /// continues the same paragraph without a break character between them.
    wrapped: bool,
    /// Glyph clusters in visual order (left to right).
    clusters: Vec<Cluster>,
}

/// The smallest unit of text the shaper places: one or more characters drawn
/// by one or more glyphs.
#[derive(Clone, Debug, PartialEq)]
struct Cluster {
    /// The source bytes; empty for an ellipsis.
    source: Range<usize>,
    /// Horizontal extent in the layer's local coordinates.
    left: f64,
    right: f64,
    right_to_left: bool,
}

/// Glyph outlines that share the same fills.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    /// The outlines of the glyphs in the run, as one path in the layer's
    /// local coordinates. Fill with the non-zero rule. Underlines and
    /// strikethroughs come as runs of their own (glyph and line contours can
    /// wind in opposite directions, so sharing one path would punch holes).
    pub outline: BezPath,
    /// Index into [`TextData::spans`] of the span whose `fills` paint this
    /// run; `None` paints it with the layer's fills.
    pub span: Option<usize>,
}

/// A text layer laid out: line boxes for carets and selections, glyph
/// outlines and color glyphs for drawing.
///
/// Layouts are cached and shared (see [`layout`]); the caret and selection
/// methods live in this type too.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
    /// The size of the laid-out block, before alignment inside the box.
    pub size: Size,
    /// Lines from top to bottom. Always at least one, so that an empty text
    /// still has a line box to show a caret in. Lines hidden by truncation
    /// are not included.
    pub lines: Vec<TextLine>,
    /// Outlines to fill, in drawing order.
    pub runs: Vec<GlyphRun>,
    /// Glyphs with their own colors (emoji), drawn as images on top of the
    /// runs.
    pub color_glyphs: Vec<ColorGlyph>,
    /// The laid-out characters, for caret movement.
    characters: Arc<str>,
}

/// Lays out `text` inside a box of `box_size` pixels, honoring the text's
/// own `auto_resize` mode: the box width is ignored for
/// [`TextAutoResize::WidthAndHeight`], and the box height only matters for
/// vertical alignment and truncation of [`TextAutoResize::Fixed`] text.
///
/// Missing fonts fall back to the bundled default family, so this never fails.
/// Results are cached (keyed by content, style, the box dimensions that
/// matter and the set of fonts), so calling it again with the same input,
/// from any thread, is cheap.
pub fn layout(text: &TextData, box_size: Size) -> Arc<TextLayout> {
    engine::layout_cached(text, box_size)
}

/// The size a text layer should have so that its box fits its content, given
/// its current box size. Fixed dimensions are returned unchanged.
pub fn fitted_size(text: &TextData, box_size: Size) -> Size {
    match text.auto_resize {
        TextAutoResize::WidthAndHeight => layout(text, box_size).size,
        TextAutoResize::Height => Size::new(box_size.width, layout(text, box_size).size.height),
        TextAutoResize::Fixed => box_size,
    }
}
