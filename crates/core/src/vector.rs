use kurbo::{Affine, BezPath, Point};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Paint, is_default};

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
///
/// Without `regions` (every file written before vector networks), each path
/// is filled with its fill rule and stroked as written. With `regions`, the
/// layer is a vector network: its paths only provide segments, which meet
/// wherever their points coincide, and what is filled is decided per region
/// (each enclosed face of those segments).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct VectorData {
    /// The layer's paths; all share the layer's fills and strokes.
    pub paths: Vec<VectorPath>,
    /// Vector networks only: how each region is filled. See
    /// [`crate::VectorShape::regions`] for the regions themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub regions: Option<Vec<RegionFill>>,
}

/// How one region of a vector network is filled.
///
/// A region is found by `seed`, a point inside it; editing keeps seeds inside
/// their faces, so fills stay where they were given while points move.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RegionFill {
    /// Identifies the region across edits.
    pub id: u32,
    /// A point inside the region, `[x, y]` in the layer's local coordinates.
    pub seed: [f64; 2],
    /// Whether the region is filled at all.
    #[serde(
        default = "crate::default_true",
        skip_serializing_if = "crate::is_true"
    )]
    pub filled: bool,
    /// The region's own fills; `None` uses the layer's fills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fills: Option<Vec<Paint>>,
}

impl VectorData {
    /// Maps the geometry through `transform` (local coordinates to local
    /// coordinates), region seeds included.
    pub fn transform(&mut self, transform: Affine) {
        for path in &mut self.paths {
            let mut curves = path.to_bez_path();
            curves.apply_affine(transform);
            path.data = curves.to_svg();
        }
        for region in self.regions.iter_mut().flatten() {
            let seed = transform * Point::new(region.seed[0], region.seed[1]);
            region.seed = [seed.x, seed.y];
        }
    }
}
