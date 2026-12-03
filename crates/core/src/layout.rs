use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Color, is_default};

/// How one axis of a layer responds when its parent frame is resized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Constraint {
    /// Keep the distance to the parent's left or top edge.
    #[default]
    Min,
    /// Keep the offset from the parent's center.
    Center,
    /// Keep the distance to the parent's right or bottom edge.
    Max,
    /// Keep the distance to both edges, resizing the layer.
    Stretch,
    /// Keep position and size proportional to the parent.
    Scale,
}

/// A layer's resizing constraints inside a frame without auto layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Constraints {
    pub horizontal: Constraint,
    pub vertical: Constraint,
}

/// The direction an auto layout container arranges its children in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    /// No auto layout: children keep their own positions.
    #[default]
    None,
    /// Children flow left to right.
    Horizontal,
    /// Children flow top to bottom.
    Vertical,
    /// Children sit in the cells of a grid of column and row tracks (see
    /// [`GridLayout`]); `gap` separates columns and `cross_gap` rows,
    /// `primary_align` and `cross_align` place each child within its cell.
    Grid,
}

/// Distribution of children along the container's direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum PrimaryAlign {
    #[default]
    Min,
    Center,
    Max,
    /// Spread children so the gaps between them are equal; `gap` is ignored.
    SpaceBetween,
}

/// Alignment of children across the container's direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum CrossAlign {
    #[default]
    Min,
    Center,
    Max,
    /// Horizontal containers only: align text baselines.
    Baseline,
}

/// Space between a container's edges and its children, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[allow(missing_docs)]
pub struct Padding {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Padding {
    /// The same padding on all four sides.
    pub const fn uniform(value: f64) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }
}

/// A container's auto layout settings. With `mode` [`LayoutMode::None`] the
/// other fields have no effect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AutoLayout {
    /// Flow direction, or none.
    pub mode: LayoutMode,
    /// Horizontal containers with a fixed width only: wrap children onto new
    /// lines when they run out of room, as Figma does. Ignored otherwise.
    #[serde(skip_serializing_if = "is_default")]
    pub wrap: bool,
    /// Space between adjacent children along the direction, in pixels.
    pub gap: f64,
    /// Space between wrapped lines, in pixels.
    #[serde(skip_serializing_if = "is_default")]
    pub cross_gap: f64,
    /// Space between the container's edges and its children.
    #[serde(skip_serializing_if = "is_default")]
    pub padding: Padding,
    /// Distribution of children along the direction. With wrapping it
    /// applies to each line.
    #[serde(skip_serializing_if = "is_default")]
    pub primary_align: PrimaryAlign,
    /// Alignment of children across the direction. With wrapping it aligns
    /// the block of lines in the container and the children in each line.
    #[serde(skip_serializing_if = "is_default")]
    pub cross_align: CrossAlign,
    /// Count strokes in the layout: the container's own inner stroke adds to
    /// its padding, and each child's outer stroke adds to the room it takes.
    #[serde(skip_serializing_if = "is_default")]
    pub strokes_included: bool,
    /// Draw the first child on top instead of the last.
    #[serde(skip_serializing_if = "is_default")]
    pub first_on_top: bool,
    /// With wrapping: how wrapped lines share the container's height.
    #[serde(skip_serializing_if = "is_default")]
    pub align_content: AlignContent,
}

/// How the lines of a wrapping auto layout use room left across them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignContent {
    /// Lines sit together, `cross_gap` apart, placed by `cross_align`.
    #[default]
    Packed,
    /// The first line at the top, the last at the bottom, the room left
    /// shared between them (never less than `cross_gap`).
    SpaceBetween,
}

/// How a layer's width or height is decided.
///
/// The document keeps these consistent when it settles an edit: `Hug`
/// applies only to auto layout containers and text (for text it mirrors
/// [`crate::TextAutoResize`]), `Fill` only inside an auto layout parent, and
/// groups are always `Fixed` because their box follows their children.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sizing {
    /// The stored size.
    #[default]
    Fixed,
    /// Shrink to fit the content (auto layout containers and text).
    Hug,
    /// Grow to fill the auto layout parent.
    Fill,
}

/// How a layer takes part in its parent's auto layout, and how it sizes itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct LayoutItem {
    /// How the width is decided.
    #[serde(skip_serializing_if = "is_default")]
    pub width: Sizing,
    /// How the height is decided.
    #[serde(skip_serializing_if = "is_default")]
    pub height: Sizing,
    /// Leave the flow and keep an explicit position inside the container.
    #[serde(skip_serializing_if = "is_default")]
    pub absolute: bool,
    /// Lower bound for the width, in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_width: Option<f64>,
    /// Upper bound for the width, in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_width: Option<f64>,
    /// Lower bound for the height, in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_height: Option<f64>,
    /// Upper bound for the height, in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_height: Option<f64>,
}

/// A child's place in a grid, counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct GridCell {
    /// The first column it occupies.
    pub column: u32,
    /// The first row it occupies.
    pub row: u32,
    /// How many columns it spans, at least 1.
    #[serde(default = "one_track")]
    pub column_span: u32,
    /// How many rows it spans, at least 1.
    #[serde(default = "one_track")]
    pub row_span: u32,
}

impl GridCell {
    /// The single cell at `column`, `row`.
    pub fn at(column: u32, row: u32) -> Self {
        Self {
            column,
            row,
            column_span: 1,
            row_span: 1,
        }
    }
}

fn one_track() -> u32 {
    1
}

/// How wide a grid column or how tall a grid row is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Track {
    /// This many pixels.
    Fixed(f64),
    /// A share of the room fixed and hugging tracks leave, in proportion to
    /// this weight (`1.0` is one share). In a grid that hugs on this axis,
    /// shares are sized so each fits its content.
    Fill(f64),
    /// As large as the largest child in it.
    Hug,
}

/// A grid auto layout's tracks. Children placed beyond the last track (or
/// placed automatically when every cell is taken) add hugging tracks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct GridLayout {
    /// Column widths, left to right.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Track>,
    /// Row heights, top to bottom.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Track>,
}

/// A visual grid overlaid on a frame as a design aid. It is never exported.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayoutGrid {
    /// A uniform square grid.
    Grid {
        /// Cell size in pixels.
        size: f64,
        /// Line color.
        color: Color,
    },
    /// Vertical columns.
    Columns {
        /// Number of columns.
        count: u32,
        /// Space between columns, in pixels.
        gutter: f64,
        /// Space between the frame's edges and the outer columns, in pixels.
        margin: f64,
        /// Column fill color.
        color: Color,
    },
    /// Horizontal rows.
    Rows {
        /// Number of rows.
        count: u32,
        /// Space between rows, in pixels.
        gutter: f64,
        /// Space between the frame's edges and the outer rows, in pixels.
        margin: f64,
        /// Row fill color.
        color: Color,
    },
}

/// The axis a guide runs along.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GuideAxis {
    /// A vertical line at an x position.
    X,
    /// A horizontal line at a y position.
    Y,
}

/// A ruler guide on a page or frame, in that layer's local coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Guide {
    /// The axis the position is measured on.
    pub axis: GuideAxis,
    /// Offset along that axis, in pixels.
    pub position: f64,
}

mod auto_layout;
mod flow;
mod grid;
mod resize;
mod settle;
mod solver;

pub use grid::GridTracks;
pub(crate) use resize::constrained_box;
pub(crate) use settle::settle;
