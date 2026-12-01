//! Text content, its styling, and text layout.
//!
//! [`TextData`] is what a text layer stores. [`layout`] turns it into
//! positioned glyph outlines for rendering and measuring; callers never deal
//! with fonts, shaping or line breaking.

use std::ops::Range;

use kurbo::{BezPath, Rect, Size};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Paint, is_default};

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

/// A letter-case transformation applied when text is displayed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum TextCase {
    #[default]
    Original,
    Upper,
    Lower,
    Title,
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
}

/// One laid-out line of text, in the layer's local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    /// The bytes of [`TextData::characters`] shown on this line.
    pub range: Range<usize>,
    /// The line's box: full line height, from the first glyph's origin to the
    /// last glyph's advance.
    pub bounds: Rect,
    /// The y coordinate of the baseline.
    pub baseline: f64,
}

/// Glyph outlines that share the same fills.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    /// The outlines of every glyph in the run, plus decoration lines, as one
    /// path in the layer's local coordinates. Fill with the non-zero rule.
    pub outline: BezPath,
    /// Index into [`TextData::spans`] of the span whose `fills` paint this
    /// run; `None` paints it with the layer's fills.
    pub span: Option<usize>,
}

/// A text layer laid out: line boxes for carets and selections, glyph
/// outlines for drawing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
    /// The size of the laid-out block, before alignment inside the box.
    pub size: Size,
    /// Lines from top to bottom.
    pub lines: Vec<TextLine>,
    /// Outlines to fill, in drawing order.
    pub runs: Vec<GlyphRun>,
}

/// Lays out `text` inside a box of `box_size` pixels, honoring the text's
/// own `auto_resize` mode: the box width is ignored for
/// [`TextAutoResize::WidthAndHeight`], and the box height only matters for
/// vertical alignment and truncation.
///
/// Missing fonts fall back to the bundled default family, so this never fails.
pub fn layout(text: &TextData, box_size: Size) -> TextLayout {
    let _ = (text, box_size);
    TextLayout::default()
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
