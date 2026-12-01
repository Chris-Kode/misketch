use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{BlendMode, Color, default_true, is_default, is_true};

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
}

impl Effect {
    /// Whether the effect is drawn.
    pub fn is_visible(&self) -> bool {
        match self {
            Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => shadow.visible,
            Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => blur.visible,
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Blur {
    /// Blur radius in pixels.
    pub radius: f64,
    /// Hidden effects stay in the list but draw nothing.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
}
