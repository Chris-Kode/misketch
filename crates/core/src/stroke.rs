use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::is_default;

/// Where a stroke sits relative to the shape's outline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum StrokeAlign {
    #[default]
    Center,
    Inside,
    Outside,
}

/// The shape of a stroke's open ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum StrokeCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// The shape of a stroke's corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum StrokeJoin {
    #[default]
    Miter,
    Bevel,
    Round,
}

/// A decoration drawn at an open end of a stroked path, such as an arrowhead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum StrokeMarker {
    #[default]
    None,
    LineArrow,
    TriangleArrow,
    ReversedTriangle,
    CircleArrow,
    DiamondArrow,
}

/// Per-side stroke weights for rectangles and frames, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[allow(missing_docs)]
pub struct SideWeights {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

/// Everything about a layer's stroke except its paints.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct StrokeStyle {
    /// Stroke width in pixels.
    pub weight: f64,
    /// Where the stroke sits relative to the outline.
    #[serde(skip_serializing_if = "is_default")]
    pub align: StrokeAlign,
    /// Shape of open ends.
    #[serde(skip_serializing_if = "is_default")]
    pub cap: StrokeCap,
    /// Shape of corners.
    #[serde(skip_serializing_if = "is_default")]
    pub join: StrokeJoin,
    /// Miter joins longer than this multiple of the weight become bevels.
    pub miter_limit: f64,
    /// Alternating dash and gap lengths in pixels; empty means solid.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dashes: Vec<f64>,
    /// Rectangles and frames only: per-side weights that override `weight`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side_weights: Option<SideWeights>,
    /// Decoration at the start of an open path.
    #[serde(skip_serializing_if = "is_default")]
    pub start_marker: StrokeMarker,
    /// Decoration at the end of an open path.
    #[serde(skip_serializing_if = "is_default")]
    pub end_marker: StrokeMarker,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            weight: 1.0,
            align: StrokeAlign::default(),
            cap: StrokeCap::default(),
            join: StrokeJoin::default(),
            miter_limit: 4.0,
            dashes: Vec::new(),
            side_weights: None,
            start_marker: StrokeMarker::default(),
            end_marker: StrokeMarker::default(),
        }
    }
}
