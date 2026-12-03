use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Color, default_one, default_true, is_default, is_one, is_true};

/// How a layer or paint combines with what is beneath it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum BlendMode {
    /// Layers only: children blend with what is beneath the layer instead of
    /// being composited in isolation first. Behaves as `Normal` for paints.
    #[default]
    PassThrough,
    Normal,
    Darken,
    Multiply,
    PlusDarker,
    ColorBurn,
    Lighten,
    Screen,
    PlusLighter,
    ColorDodge,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// One entry in a layer's fill or stroke list. Paints stack: the first paint
/// in the list is the bottom one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Paint {
    /// What the paint draws.
    #[serde(flatten)]
    pub kind: PaintKind,
    /// Hidden paints stay in the list but draw nothing.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
    /// Opacity from 0.0 to 1.0, multiplied with the color's own alpha.
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub opacity: f64,
    /// How this paint blends with the paints beneath it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub blend_mode: BlendMode,
}

impl Paint {
    /// A visible, fully opaque solid paint.
    pub fn solid(color: Color) -> Self {
        Self::from(PaintKind::Solid { color })
    }
}

impl From<PaintKind> for Paint {
    fn from(kind: PaintKind) -> Self {
        Self {
            kind,
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::default(),
        }
    }
}

/// What a [`Paint`] draws.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PaintKind {
    /// A single color.
    Solid {
        /// The color.
        color: Color,
    },
    /// A color gradient.
    Gradient(Gradient),
    /// An image from the project's assets.
    Image(ImagePaint),
}

/// The shape a gradient's color ramp follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum GradientKind {
    #[default]
    Linear,
    Radial,
    Angular,
    Diamond,
}

/// A gradient, positioned in the layer's unit square: `[0, 0]` is the layer's
/// top-left corner and `[1, 1]` its bottom-right, whatever the layer's size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Gradient {
    /// The ramp's shape.
    #[serde(default, rename = "gradient")]
    pub kind: GradientKind,
    /// Color stops, ordered by position.
    pub stops: Vec<GradientStop>,
    /// Where position 0.0 of the ramp sits (the center for radial, angular
    /// and diamond gradients), as `[x, y]` in the unit square.
    pub start: [f64; 2],
    /// Where position 1.0 of the ramp sits, as `[x, y]` in the unit square.
    pub end: [f64; 2],
    /// Radial, angular and diamond only: the extent perpendicular to
    /// `start → end`, as a multiple of that distance. 1.0 is a circle.
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub aspect: f64,
}

/// A color at a position along a gradient's ramp.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradientStop {
    /// Position along the ramp, 0.0 to 1.0.
    pub position: f64,
    /// Color at that position.
    pub color: Color,
}

/// How an image fills the layer's box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageScaleMode {
    /// Cover the box, cropping what overflows.
    #[default]
    Fill,
    /// Fit entirely inside the box.
    Fit,
    /// Show the region chosen by [`ImagePaint::transform`].
    Crop,
    /// Repeat at [`ImagePaint::scale`].
    Tile,
}

/// An image paint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImagePaint {
    /// The asset's content hash; the file lives in the project's `assets/`.
    pub asset: String,
    /// How the image fills the layer's box.
    #[serde(default, skip_serializing_if = "is_default")]
    pub mode: ImageScaleMode,
    /// Crop mode only: affine `[a, b, c, d, e, f]` mapping the layer's unit
    /// square into the image's unit square.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<[f64; 6]>,
    /// Tile mode only: size of one tile as a multiple of the image's pixel size.
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub scale: f64,
    /// Clockwise rotation in quarter turns, 0–3.
    #[serde(default, skip_serializing_if = "is_default")]
    pub quarter_turns: u8,
    /// Color adjustments applied to the image.
    #[serde(default, skip_serializing_if = "is_default")]
    pub filters: ImageFilters,
}

/// Image color adjustments, each from -1.0 to 1.0 with 0.0 meaning unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[allow(missing_docs)]
pub struct ImageFilters {
    pub exposure: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub temperature: f64,
    pub tint: f64,
    pub highlights: f64,
    pub shadows: f64,
}
