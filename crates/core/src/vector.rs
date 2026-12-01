use kurbo::BezPath;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::is_default;

/// Which regions enclosed by a path count as inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// One path of a vector layer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VectorPath {
    /// SVG path data (`M 0 0 L 10 0 C … Z`) in the layer's local coordinates.
    pub data: String,
    /// Which enclosed regions are filled.
    #[serde(default, skip_serializing_if = "is_default")]
    pub fill_rule: FillRule,
}

impl VectorPath {
    /// A path with the non-zero fill rule.
    pub fn new(path: &BezPath) -> Self {
        Self {
            data: path.to_svg(),
            fill_rule: FillRule::default(),
        }
    }

    /// The path as curves. Path data that does not parse yields an empty path.
    pub fn to_bez_path(&self) -> BezPath {
        BezPath::from_svg(&self.data).unwrap_or_default()
    }
}

/// The geometry of a vector layer: its paths, in the layer's local coordinates.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct VectorData {
    /// The layer's paths; all share the layer's fills and strokes.
    pub paths: Vec<VectorPath>,
}
