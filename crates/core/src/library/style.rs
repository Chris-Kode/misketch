//! Styles: named, reusable values that nodes reference per slot.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Effect, LayoutGrid, Node, Paint, TextStyle};

/// A named, reusable value, as in Figma's styles. Names use `/` for
/// grouping, such as `Brand/Primary`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Style {
    /// The style's name; `/` separates groups.
    pub name: String,
    /// Documentation shown wherever the style is offered.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// What the style holds. Its kind never changes after creation.
    pub value: StyleValue,
}

/// The value of a style.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StyleValue {
    /// Paints, usable for fills or strokes.
    Paint {
        /// The paints, bottom first.
        paints: Vec<Paint>,
    },
    /// Typography for text layers.
    Text {
        /// The typography.
        style: TextStyle,
    },
    /// Shadows and blurs.
    Effect {
        /// The effects, applied in order.
        effects: Vec<Effect>,
    },
    /// Layout grids for frames.
    Grid {
        /// The grids.
        grids: Vec<LayoutGrid>,
    },
}

impl StyleValue {
    /// What kind of value this is.
    pub fn kind(&self) -> StyleKind {
        match self {
            StyleValue::Paint { .. } => StyleKind::Paint,
            StyleValue::Text { .. } => StyleKind::Text,
            StyleValue::Effect { .. } => StyleKind::Effect,
            StyleValue::Grid { .. } => StyleKind::Grid,
        }
    }
}

/// The kinds of style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum StyleKind {
    Paint,
    Text,
    Effect,
    Grid,
}

/// A property of a node that a style can provide.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StyleSlot {
    /// `fills`, from a paint style.
    Fills,
    /// `strokes`, from a paint style.
    Strokes,
    /// The typography of every character in `text`, from a text style.
    Text,
    /// `effects`, from an effect style.
    Effects,
    /// `layout_grids`, from a grid style.
    Grids,
}

impl StyleSlot {
    /// Every slot.
    pub const ALL: [StyleSlot; 5] = [
        StyleSlot::Fills,
        StyleSlot::Strokes,
        StyleSlot::Text,
        StyleSlot::Effects,
        StyleSlot::Grids,
    ];

    /// The kind of style this slot accepts.
    pub fn kind(self) -> StyleKind {
        match self {
            StyleSlot::Fills | StyleSlot::Strokes => StyleKind::Paint,
            StyleSlot::Text => StyleKind::Text,
            StyleSlot::Effects => StyleKind::Effect,
            StyleSlot::Grids => StyleKind::Grid,
        }
    }

    /// The style a node references in this slot.
    pub fn of(self, node: &Node) -> Option<super::StyleId> {
        match self {
            StyleSlot::Fills => node.fill_style,
            StyleSlot::Strokes => node.stroke_style,
            StyleSlot::Text => node.text_style,
            StyleSlot::Effects => node.effect_style,
            StyleSlot::Grids => node.grid_style,
        }
    }

    pub(crate) fn set(self, node: &mut Node, style: Option<super::StyleId>) {
        match self {
            StyleSlot::Fills => node.fill_style = style,
            StyleSlot::Strokes => node.stroke_style = style,
            StyleSlot::Text => node.text_style = style,
            StyleSlot::Effects => node.effect_style = style,
            StyleSlot::Grids => node.grid_style = style,
        }
    }

    /// The name of the node field that references the style.
    pub(crate) fn reference_field(self) -> &'static str {
        match self {
            StyleSlot::Fills => "fill_style",
            StyleSlot::Strokes => "stroke_style",
            StyleSlot::Text => "text_style",
            StyleSlot::Effects => "effect_style",
            StyleSlot::Grids => "grid_style",
        }
    }

    /// The name of the node field that holds the styled value.
    pub(crate) fn value_field(self) -> &'static str {
        match self {
            StyleSlot::Fills => "fills",
            StyleSlot::Strokes => "strokes",
            StyleSlot::Text => "text",
            StyleSlot::Effects => "effects",
            StyleSlot::Grids => "layout_grids",
        }
    }

    /// The node's current value in this slot, as a style value.
    pub(crate) fn read(self, node: &Node) -> StyleValue {
        match self {
            StyleSlot::Fills => StyleValue::Paint {
                paints: node.fills.clone(),
            },
            StyleSlot::Strokes => StyleValue::Paint {
                paints: node.strokes.clone(),
            },
            StyleSlot::Text => StyleValue::Text {
                style: node.text.style.clone(),
            },
            StyleSlot::Effects => StyleValue::Effect {
                effects: node.effects.clone(),
            },
            StyleSlot::Grids => StyleValue::Grid {
                grids: node.layout_grids.clone(),
            },
        }
    }

    /// Whether the node shows exactly `value` in this slot.
    pub(crate) fn matches(self, node: &Node, value: &StyleValue) -> bool {
        match (self, value) {
            (StyleSlot::Fills, StyleValue::Paint { paints }) => node.fills == *paints,
            (StyleSlot::Strokes, StyleValue::Paint { paints }) => node.strokes == *paints,
            (StyleSlot::Text, StyleValue::Text { style }) => {
                node.text.style == *style && node.text.spans.iter().all(|span| span.style == *style)
            }
            (StyleSlot::Effects, StyleValue::Effect { effects }) => node.effects == *effects,
            (StyleSlot::Grids, StyleValue::Grid { grids }) => node.layout_grids == *grids,
            _ => false,
        }
    }

    /// Gives the node `value` in this slot; a value of another kind changes
    /// nothing. Text styles apply to every character, keeping per-range
    /// fills.
    pub(crate) fn write(self, node: &mut Node, value: &StyleValue) {
        match (self, value) {
            (StyleSlot::Fills, StyleValue::Paint { paints }) => node.fills = paints.clone(),
            (StyleSlot::Strokes, StyleValue::Paint { paints }) => node.strokes = paints.clone(),
            (StyleSlot::Text, StyleValue::Text { style }) => {
                let length = node.text.characters.len();
                node.text
                    .update_style(0..length, |current| *current = style.clone());
            }
            (StyleSlot::Effects, StyleValue::Effect { effects }) => node.effects = effects.clone(),
            (StyleSlot::Grids, StyleValue::Grid { grids }) => node.layout_grids = grids.clone(),
            _ => {}
        }
    }
}
