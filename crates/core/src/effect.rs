use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{BlendMode, Color, default_one, default_true, is_default, is_one, is_true};

/// A visual effect on a layer. Effects apply in list order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Effect {
    /// A shadow behind the layer.
    DropShadow(Shadow),
    /// A shadow inside the layer's shape.
    InnerShadow(Shadow),
    /// Blurs the layer itself.
    LayerBlur(Blur),
    /// Blurs what is behind the layer, visible through translucent fills.
    BackgroundBlur(Blur),
    /// Sprinkles grain over the layer's painted area.
    Noise(Noise),
    /// Roughens the layer's edges, as if printed on textured paper.
    Texture(Texture),
    /// Turns the layer into glass that refracts and frosts what is behind it.
    Glass(Glass),
}

impl Effect {
    /// Whether the effect is drawn.
    pub fn is_visible(&self) -> bool {
        match self {
            Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => shadow.visible,
            Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => blur.visible,
            Effect::Noise(noise) => noise.visible,
            Effect::Texture(texture) => texture.visible,
            Effect::Glass(glass) => glass.visible,
        }
    }

    /// Shows or hides the effect.
    pub fn set_visible(&mut self, visible: bool) {
        match self {
            Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => shadow.visible = visible,
            Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => blur.visible = visible,
            Effect::Noise(noise) => noise.visible = visible,
            Effect::Texture(texture) => texture.visible = visible,
            Effect::Glass(glass) => glass.visible = visible,
        }
    }

    /// Whether the effect reads what is drawn behind the layer.
    pub fn reads_backdrop(&self) -> bool {
        matches!(self, Effect::BackgroundBlur(_) | Effect::Glass(_))
    }

    /// Scales every length of the effect (offsets, radii, sizes) by
    /// `factor`, as when the layer is scaled.
    pub fn scale(&mut self, factor: f64) {
        match self {
            Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => {
                shadow.x *= factor;
                shadow.y *= factor;
                shadow.blur *= factor;
                shadow.spread *= factor;
            }
            Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => {
                blur.radius *= factor;
                if let Some(ramp) = &mut blur.progressive {
                    ramp.start_radius *= factor;
                }
            }
            Effect::Noise(noise) => noise.size *= factor,
            Effect::Texture(texture) => {
                texture.size *= factor;
                texture.radius *= factor;
            }
            Effect::Glass(glass) => {
                glass.depth *= factor;
                glass.frost *= factor;
            }
        }
    }
}

/// Parameters of a drop or inner shadow, in pixels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Shadow {
    /// Shadow color, including its alpha.
    pub color: Color,
    /// Horizontal offset; positive moves the shadow right.
    #[serde(default)]
    pub x: f64,
    /// Vertical offset; positive moves the shadow down.
    #[serde(default)]
    pub y: f64,
    /// Blur radius.
    #[serde(default)]
    pub blur: f64,
    /// Grows (positive) or shrinks (negative) the shadow's shape before blurring.
    #[serde(default, skip_serializing_if = "is_default")]
    pub spread: f64,
    /// Hidden effects stay in the list but draw nothing.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
    /// How the shadow blends with what is beneath it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub blend_mode: BlendMode,
    /// Drop shadows only: draw the shadow under the layer's own translucent
    /// areas instead of cutting it out there.
    #[serde(default, skip_serializing_if = "is_default")]
    pub show_behind: bool,
}

/// Parameters of a layer or background blur.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Blur {
    /// Blur radius in pixels; for a progressive blur, the radius at its end.
    pub radius: f64,
    /// Hidden effects stay in the list but draw nothing.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
    /// Makes the radius ramp across the layer instead of being uniform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progressive: Option<BlurRamp>,
}

impl Blur {
    /// The largest radius the blur reaches anywhere, in pixels.
    pub fn largest_radius(&self) -> f64 {
        let start = self
            .progressive
            .as_ref()
            .map_or(0.0, |ramp| ramp.start_radius);
        self.radius.max(start).max(0.0)
    }
}

/// Where a progressive blur goes from its start radius to its full radius.
/// Points are in the layer's unit square: `[0, 0]` is its top-left corner
/// and `[1, 1]` its bottom-right. Before `start` the radius is
/// `start_radius`; past `end` it is the blur's radius.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlurRamp {
    /// Where the ramp begins, as `[x, y]` in the unit square.
    pub start: [f64; 2],
    /// Where the ramp reaches the full radius, as `[x, y]` in the unit square.
    pub end: [f64; 2],
    /// Blur radius at `start`, in pixels.
    #[serde(default, skip_serializing_if = "is_default")]
    pub start_radius: f64,
}

impl Default for BlurRamp {
    /// From no blur at the top to the full radius at the bottom.
    fn default() -> Self {
        Self {
            start: [0.5, 0.0],
            end: [0.5, 1.0],
            start_radius: 0.0,
        }
    }
}

/// How noise grains are colored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoiseMode {
    /// Grains of one color.
    #[default]
    Mono,
    /// Grains of two colors, half each.
    Duo,
    /// Grains of random colors.
    Multi,
}

/// Grain sprinkled over the layer's painted area.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Noise {
    /// How grains are colored.
    #[serde(default, skip_serializing_if = "is_default")]
    pub mode: NoiseMode,
    /// Size of one grain, in pixels.
    #[serde(default = "default_grain", skip_serializing_if = "is_default_grain")]
    pub size: f64,
    /// Fraction of grain positions that carry a grain, 0.0 to 1.0.
    #[serde(
        default = "default_density",
        skip_serializing_if = "is_default_density"
    )]
    pub density: f64,
    /// Grain color (mono), or the first of the two (duo). Its alpha is the
    /// grains' opacity.
    #[serde(
        default = "default_grain_color",
        skip_serializing_if = "is_default_grain_color"
    )]
    pub color: Color,
    /// Duo only: the second grain color.
    #[serde(
        default = "default_second_grain_color",
        skip_serializing_if = "is_default_second_grain_color"
    )]
    pub second_color: Color,
    /// Multi only: the opacity of the colored grains, 0.0 to 1.0.
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub opacity: f64,
    /// Hidden effects stay in the list but draw nothing.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
}

impl Default for Noise {
    fn default() -> Self {
        Self {
            mode: NoiseMode::default(),
            size: default_grain(),
            density: default_density(),
            color: default_grain_color(),
            second_color: default_second_grain_color(),
            opacity: 1.0,
            visible: true,
        }
    }
}

/// Roughened edges: the layer is displaced by a smooth random field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Texture {
    /// Size of the texture's features, in pixels.
    #[serde(
        default = "default_texture_size",
        skip_serializing_if = "is_default_texture_size"
    )]
    pub size: f64,
    /// How far edges move, at most, in pixels.
    #[serde(
        default = "default_texture_radius",
        skip_serializing_if = "is_default_texture_radius"
    )]
    pub radius: f64,
    /// Keep the roughened layer inside its original shape.
    #[serde(default, skip_serializing_if = "is_default")]
    pub clip_to_shape: bool,
    /// Hidden effects stay in the list but draw nothing.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
}

impl Default for Texture {
    fn default() -> Self {
        Self {
            size: default_texture_size(),
            radius: default_texture_radius(),
            clip_to_shape: false,
            visible: true,
        }
    }
}

/// Glass: what is behind the layer shows through its shape, refracted at its
/// rounded edges, frosted, split into colors and lit from one side. The
/// layer's own fills are drawn over it, usually translucent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Glass {
    /// Direction the light comes from, in degrees: 0 from the right, 90
    /// from the top (counterclockwise, like rotation).
    #[serde(
        default = "default_light_angle",
        skip_serializing_if = "is_default_light_angle"
    )]
    pub light_angle: f64,
    /// Strength of the highlight on edges facing the light, 0.0 to 1.0.
    #[serde(default = "default_light", skip_serializing_if = "is_default_light")]
    pub light_intensity: f64,
    /// How strongly edges bend what is behind them, 0.0 to 1.0.
    #[serde(
        default = "default_refraction",
        skip_serializing_if = "is_default_refraction"
    )]
    pub refraction: f64,
    /// Width of the rounded edge, in pixels.
    #[serde(default = "default_depth", skip_serializing_if = "is_default_depth")]
    pub depth: f64,
    /// How much refraction separates colors, 0.0 to 1.0.
    #[serde(default, skip_serializing_if = "is_default")]
    pub dispersion: f64,
    /// Blur radius of what is seen through the glass, in pixels.
    #[serde(default, skip_serializing_if = "is_default")]
    pub frost: f64,
    /// Hidden effects stay in the list but draw nothing.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            light_angle: default_light_angle(),
            light_intensity: default_light(),
            refraction: default_refraction(),
            depth: default_depth(),
            dispersion: 0.0,
            frost: 0.0,
            visible: true,
        }
    }
}

/// Declares a default value with its serde helpers.
macro_rules! defaults {
    ($($value:ident, $is:ident: $ty:ty = $default:expr;)*) => {
        $(
            fn $value() -> $ty {
                $default
            }

            fn $is(value: &$ty) -> bool {
                *value == $default
            }
        )*
    };
}

defaults! {
    default_grain, is_default_grain: f64 = 1.0;
    default_density, is_default_density: f64 = 0.5;
    default_grain_color, is_default_grain_color: Color = Color::rgba(0, 0, 0, 64);
    default_second_grain_color, is_default_second_grain_color: Color = Color::rgba(255, 255, 255, 64);
    default_texture_size, is_default_texture_size: f64 = 4.0;
    default_texture_radius, is_default_texture_radius: f64 = 2.0;
    default_light_angle, is_default_light_angle: f64 = 45.0;
    default_light, is_default_light: f64 = 0.5;
    default_refraction, is_default_refraction: f64 = 0.5;
    default_depth, is_default_depth: f64 = 12.0;
}
