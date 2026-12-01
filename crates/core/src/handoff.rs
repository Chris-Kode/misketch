//! Developer handoff: a frame's ready-for-dev status and notes pinned to
//! layers. Both live on the node, so they copy, paste and undo with it, and
//! neither is ever drawn or exported.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a design stands for developers, as in Figma's Dev Mode. Set on
/// top-level frames, components, component sets and sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DevStatus {
    /// No status.
    #[default]
    None,
    /// Ready to be built.
    ReadyForDev,
    /// Built.
    Completed,
}

/// A note for developers pinned to a layer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Annotation {
    /// The note.
    #[serde(default)]
    pub text: String,
    /// Properties of the layer the note points out; their current values
    /// are shown with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<AnnotatedProperty>,
}

/// A layer property an annotation can point out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnnotatedProperty {
    /// Width in pixels.
    Width,
    /// Height in pixels.
    Height,
    /// The fills.
    Fill,
    /// The stroke paints.
    Stroke,
    /// The stroke weight.
    StrokeWeight,
    /// Corner radii.
    CornerRadius,
    /// Layer opacity.
    Opacity,
    /// Shadows and blurs.
    Effects,
    /// Auto layout direction.
    Layout,
    /// Auto layout gap between items.
    Gap,
    /// Auto layout padding.
    Padding,
    /// Text font family.
    FontFamily,
    /// Text font size.
    FontSize,
    /// Text font weight.
    FontWeight,
    /// Text line height.
    LineHeight,
    /// Text letter spacing.
    LetterSpacing,
}
