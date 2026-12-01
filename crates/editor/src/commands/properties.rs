//! The general `layer.set` and the focused property commands that Figma
//! has as distinct actions. All go through one implementation path,
//! [`super::shared::set_properties`].

use misketch_core::BlendMode;
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{set_properties, update_targets};
use crate::properties::{CornerRadius, Properties};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Shortcut, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<LayerSet>();
    registry.add::<OpacitySet>();
    registry.add::<BlendModeSet>();
    registry.add::<CornerRadiusSet>();
}

/// Sets any properties of layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The properties to set; omitted ones keep their value.
    #[serde(flatten)]
    pub properties: Properties,
}

impl Command for LayerSet {
    type Output = ();
    const ID: &'static str = "layer.set";
    const LABEL: &'static str = "Set properties";
    const DESCRIPTION: &'static str = "Sets any properties of layers in one call: geometry, fills, strokes, effects, corners, auto layout, sizing, constraints, text and shape settings. Omitted properties keep their value. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        set_properties(context, &self.layers, &self.properties)
    }
}

/// Sets layer opacity.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct OpacitySet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Opacity from 0 (invisible) to 1 (opaque).
    pub opacity: f64,
}

impl Command for OpacitySet {
    type Output = ();
    const ID: &'static str = "opacity.set";
    const LABEL: &'static str = "Set opacity";
    const DESCRIPTION: &'static str =
        "Sets the opacity of whole layers, from 0 to 1. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[
        Shortcut::with("1", r#"{"opacity":0.1}"#),
        Shortcut::with("2", r#"{"opacity":0.2}"#),
        Shortcut::with("3", r#"{"opacity":0.3}"#),
        Shortcut::with("4", r#"{"opacity":0.4}"#),
        Shortcut::with("5", r#"{"opacity":0.5}"#),
        Shortcut::with("6", r#"{"opacity":0.6}"#),
        Shortcut::with("7", r#"{"opacity":0.7}"#),
        Shortcut::with("8", r#"{"opacity":0.8}"#),
        Shortcut::with("9", r#"{"opacity":0.9}"#),
        Shortcut::with("0", r#"{"opacity":1}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            opacity: Some(self.opacity),
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}

/// Sets how layers blend with what is beneath them.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct BlendModeSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The blend mode, such as `normal`, `multiply` or `pass_through`.
    pub blend_mode: BlendMode,
}

impl Command for BlendModeSet {
    type Output = ();
    const ID: &'static str = "blend_mode.set";
    const LABEL: &'static str = "Set blend mode";
    const DESCRIPTION: &'static str =
        "Sets how whole layers blend with what is beneath them. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            blend_mode: Some(self.blend_mode),
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}

/// One corner of a rectangle or frame.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    /// The top-left corner.
    TopLeft,
    /// The top-right corner.
    TopRight,
    /// The bottom-right corner.
    BottomRight,
    /// The bottom-left corner.
    BottomLeft,
}

/// Sets corner radii.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CornerRadiusSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// A radius in pixels for every corner, or `[top_left, top_right,
    /// bottom_right, bottom_left]`. With `corner`, a single number.
    pub radius: CornerRadius,
    /// Sets only this corner and keeps the others, as dragging one corner's
    /// radius handle does. Omit to set every corner.
    pub corner: Option<Corner>,
    /// Corner smoothing from 0 (circular) to 1 (fully smoothed). Omit to
    /// keep.
    pub smoothing: Option<f64>,
}

impl Command for CornerRadiusSet {
    type Output = ();
    const ID: &'static str = "corner_radius.set";
    const LABEL: &'static str = "Set corner radius";
    const DESCRIPTION: &'static str = "Sets the corner radius of rectangles and frames: every corner, each of four, or with `corner` just one (as dragging one corner's handle), and optionally corner smoothing. Absolute values, so a handle drag can send one per frame. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        if let Some(corner) = self.corner {
            let CornerRadius::Uniform(radius) = self.radius else {
                return Err(CommandError::failed(
                    "With `corner`, `radius` is one number: the radius of that corner.",
                ));
            };
            let smoothing = self.smoothing.map(|value| value.clamp(0.0, 1.0));
            update_targets(context, &self.layers, |node| {
                node.corner_radii[corner as usize] = radius.max(0.0);
                if let Some(smoothing) = smoothing {
                    node.corner_smoothing = smoothing;
                }
            })?;
            return Ok(());
        }
        let properties = Properties {
            corner_radius: Some(self.radius),
            corner_smoothing: self.smoothing,
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}
