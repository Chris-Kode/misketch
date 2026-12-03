//! The node properties a variable can be bound to.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{StyleSlot, VariableKind, VariableValue};
use crate::{Color, Effect, Node, Paint, PaintKind};

/// A node property that can take its value from a variable.
///
/// Written as a path such as `width`, `fills/0/color`,
/// `fills/0/stops/1/color`, `corner_radius/top_left`, `padding/left`,
/// `font_size` or `effects/0/blur` (see [`BoundProperty::from_str`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BoundProperty {
    /// The color of a solid fill paint.
    FillColor {
        /// Index in `fills`.
        paint: usize,
    },
    /// The color of a gradient fill's stop.
    FillStopColor {
        /// Index in `fills`.
        paint: usize,
        /// Index in the gradient's stops.
        stop: usize,
    },
    /// The color of a solid stroke paint.
    StrokeColor {
        /// Index in `strokes`.
        paint: usize,
    },
    /// The color of a gradient stroke's stop.
    StrokeStopColor {
        /// Index in `strokes`.
        paint: usize,
        /// Index in the gradient's stops.
        stop: usize,
    },
    /// Width of the node's box.
    Width,
    /// Height of the node's box.
    Height,
    /// One corner radius: 0 top-left, 1 top-right, 2 bottom-right,
    /// 3 bottom-left.
    CornerRadius(usize),
    /// Layer opacity.
    Opacity,
    /// Layer visibility.
    Visible,
    /// Auto layout gap between children.
    Gap,
    /// Auto layout gap between wrapped rows.
    CrossGap,
    /// Auto layout padding: 0 top, 1 right, 2 bottom, 3 left.
    Padding(usize),
    /// Stroke weight.
    StrokeWeight,
    /// The characters of a text layer.
    Characters,
    /// Font size of every character.
    FontSize,
    /// Font weight of every character.
    FontWeight,
    /// Line height of every character, in pixels.
    LineHeight,
    /// Letter spacing of every character, in pixels.
    LetterSpacing,
    /// Paragraph spacing, in pixels.
    ParagraphSpacing,
    /// The color of a shadow.
    EffectColor {
        /// Index in `effects`.
        effect: usize,
    },
    /// The horizontal offset of a shadow.
    EffectX {
        /// Index in `effects`.
        effect: usize,
    },
    /// The vertical offset of a shadow.
    EffectY {
        /// Index in `effects`.
        effect: usize,
    },
    /// The blur radius of a shadow or blur.
    EffectBlur {
        /// Index in `effects`.
        effect: usize,
    },
    /// The spread of a shadow.
    EffectSpread {
        /// Index in `effects`.
        effect: usize,
    },
}

const CORNERS: [&str; 4] = ["top_left", "top_right", "bottom_right", "bottom_left"];
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

impl BoundProperty {
    /// The type of variable this property accepts.
    pub fn kind(self) -> VariableKind {
        use BoundProperty::*;
        match self {
            FillColor { .. }
            | FillStopColor { .. }
            | StrokeColor { .. }
            | StrokeStopColor { .. }
            | EffectColor { .. } => VariableKind::Color,
            Visible => VariableKind::Boolean,
            Characters => VariableKind::String,
            _ => VariableKind::Number,
        }
    }

    /// The style slot that provides this property, if any. A node takes a
    /// property from a style or from a variable, never both.
    pub fn slot(self) -> Option<StyleSlot> {
        use BoundProperty::*;
        match self {
            FillColor { .. } | FillStopColor { .. } => Some(StyleSlot::Fills),
            StrokeColor { .. } | StrokeStopColor { .. } => Some(StyleSlot::Strokes),
            FontSize | FontWeight | LineHeight | LetterSpacing | ParagraphSpacing => {
                Some(StyleSlot::Text)
            }
            EffectColor { .. }
            | EffectX { .. }
            | EffectY { .. }
            | EffectBlur { .. }
            | EffectSpread { .. } => Some(StyleSlot::Effects),
            _ => None,
        }
    }

    /// The name of the node field that holds this property.
    pub(crate) fn field(self) -> &'static str {
        use BoundProperty::*;
        match self {
            FillColor { .. } | FillStopColor { .. } => "fills",
            StrokeColor { .. } | StrokeStopColor { .. } => "strokes",
            Width | Height => "size",
            CornerRadius(_) => "corner_radii",
            Opacity => "opacity",
            Visible => "visible",
            Gap | CrossGap | Padding(_) => "layout",
            StrokeWeight => "stroke",
            Characters | FontSize | FontWeight | LineHeight | LetterSpacing | ParagraphSpacing => {
                "text"
            }
            EffectColor { .. }
            | EffectX { .. }
            | EffectY { .. }
            | EffectBlur { .. }
            | EffectSpread { .. } => "effects",
        }
    }

    /// The property's current value on `node`, or `None` if the node has no
    /// such property (a paint index out of range, a gradient where a solid
    /// color is expected).
    pub fn read(self, node: &Node) -> Option<VariableValue> {
        use BoundProperty::*;
        let number = |value: f64| Some(VariableValue::Number(value));
        match self {
            FillColor { paint } => solid_color(node.fills.get(paint)?),
            FillStopColor { paint, stop } => stop_color(node.fills.get(paint)?, stop),
            StrokeColor { paint } => solid_color(node.strokes.get(paint)?),
            StrokeStopColor { paint, stop } => stop_color(node.strokes.get(paint)?, stop),
            Width => number(node.size.width),
            Height => number(node.size.height),
            CornerRadius(corner) => number(*node.corner_radii.get(corner)?),
            Opacity => number(node.opacity),
            Visible => Some(VariableValue::Boolean(node.visible)),
            Gap => number(node.layout.gap),
            CrossGap => number(node.layout.cross_gap),
            Padding(side) => number(*padding(&node.layout.padding).get(side)?),
            StrokeWeight => number(node.stroke.weight),
            Characters => Some(VariableValue::String(node.text.characters.clone())),
            FontSize => number(node.text.style.font_size),
            FontWeight => number(f64::from(node.text.style.font_weight)),
            LineHeight => match node.text.style.line_height {
                crate::LineHeight::Px(pixels) => number(pixels),
                _ => None,
            },
            LetterSpacing => match node.text.style.letter_spacing {
                crate::LetterSpacing::Px(pixels) => number(pixels),
                _ => None,
            },
            ParagraphSpacing => number(node.text.style.paragraph_spacing),
            EffectColor { effect } => match node.effects.get(effect)? {
                Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => {
                    Some(VariableValue::Color(shadow.color))
                }
                _ => None,
            },
            EffectX { effect } => shadow_number(node, effect, |shadow| shadow.x),
            EffectY { effect } => shadow_number(node, effect, |shadow| shadow.y),
            EffectSpread { effect } => shadow_number(node, effect, |shadow| shadow.spread),
            EffectBlur { effect } => match node.effects.get(effect)? {
                Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => number(shadow.blur),
                Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => number(blur.radius),
                Effect::Glass(glass) => number(glass.frost),
                Effect::Noise(_) | Effect::Texture(_) => None,
            },
        }
    }

    /// Gives the property `value` on `node`. A value of the wrong type, or a
    /// property the node does not have, changes nothing.
    pub(crate) fn write(self, node: &mut Node, value: &VariableValue) {
        use BoundProperty::*;
        match (self, value) {
            (FillColor { paint }, VariableValue::Color(color)) => {
                set_solid(node.fills.get_mut(paint), *color)
            }
            (FillStopColor { paint, stop }, VariableValue::Color(color)) => {
                set_stop(node.fills.get_mut(paint), stop, *color)
            }
            (StrokeColor { paint }, VariableValue::Color(color)) => {
                set_solid(node.strokes.get_mut(paint), *color)
            }
            (StrokeStopColor { paint, stop }, VariableValue::Color(color)) => {
                set_stop(node.strokes.get_mut(paint), stop, *color)
            }
            (Visible, VariableValue::Boolean(visible)) => node.visible = *visible,
            (Characters, VariableValue::String(characters)) => {
                let length = node.text.characters.len();
                node.text.replace(0..length, characters);
            }
            (EffectColor { effect }, VariableValue::Color(color)) => {
                if let Some(Effect::DropShadow(shadow) | Effect::InnerShadow(shadow)) =
                    node.effects.get_mut(effect)
                {
                    shadow.color = *color;
                }
            }
            (property, VariableValue::Number(number)) => property.write_number(node, *number),
            _ => {}
        }
    }

    fn write_number(self, node: &mut Node, value: f64) {
        use BoundProperty::*;
        let whole_text = |node: &mut Node, change: &dyn Fn(&mut crate::TextStyle)| {
            let length = node.text.characters.len();
            node.text.update_style(0..length, change);
        };
        match self {
            Width => node.size.width = value.max(0.0),
            Height => node.size.height = value.max(0.0),
            CornerRadius(corner) => {
                if let Some(radius) = node.corner_radii.get_mut(corner) {
                    *radius = value.max(0.0);
                }
            }
            Opacity => node.opacity = value.clamp(0.0, 1.0),
            Gap => node.layout.gap = value,
            CrossGap => node.layout.cross_gap = value,
            Padding(side) => {
                let padding = &mut node.layout.padding;
                match side {
                    0 => padding.top = value,
                    1 => padding.right = value,
                    2 => padding.bottom = value,
                    3 => padding.left = value,
                    _ => {}
                }
            }
            StrokeWeight => node.stroke.weight = value.max(0.0),
            FontSize => whole_text(node, &|style| style.font_size = value.max(0.0)),
            FontWeight => whole_text(node, &|style| {
                style.font_weight = value.round().clamp(1.0, 1000.0) as u16
            }),
            LineHeight => whole_text(node, &|style| {
                style.line_height = crate::LineHeight::Px(value)
            }),
            LetterSpacing => whole_text(node, &|style| {
                style.letter_spacing = crate::LetterSpacing::Px(value)
            }),
            ParagraphSpacing => whole_text(node, &|style| style.paragraph_spacing = value),
            EffectX { effect } => set_shadow(node, effect, |shadow| shadow.x = value),
            EffectY { effect } => set_shadow(node, effect, |shadow| shadow.y = value),
            EffectSpread { effect } => set_shadow(node, effect, |shadow| shadow.spread = value),
            EffectBlur { effect } => match node.effects.get_mut(effect) {
                Some(Effect::DropShadow(shadow) | Effect::InnerShadow(shadow)) => {
                    shadow.blur = value.max(0.0)
                }
                Some(Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur)) => {
                    blur.radius = value.max(0.0)
                }
                Some(Effect::Glass(glass)) => glass.frost = value.max(0.0),
                Some(Effect::Noise(_) | Effect::Texture(_)) | None => {}
            },
            _ => {}
        }
    }
}

fn padding(padding: &crate::Padding) -> [f64; 4] {
    [padding.top, padding.right, padding.bottom, padding.left]
}

fn solid_color(paint: &Paint) -> Option<VariableValue> {
    match &paint.kind {
        PaintKind::Solid { color } => Some(VariableValue::Color(*color)),
        _ => None,
    }
}

fn stop_color(paint: &Paint, stop: usize) -> Option<VariableValue> {
    match &paint.kind {
        PaintKind::Gradient(gradient) => {
            Some(VariableValue::Color(gradient.stops.get(stop)?.color))
        }
        _ => None,
    }
}

fn set_solid(paint: Option<&mut Paint>, color: Color) {
    if let Some(Paint {
        kind: PaintKind::Solid { color: current },
        ..
    }) = paint
    {
        *current = color;
    }
}

fn set_stop(paint: Option<&mut Paint>, stop: usize, color: Color) {
    if let Some(Paint {
        kind: PaintKind::Gradient(gradient),
        ..
    }) = paint
        && let Some(stop) = gradient.stops.get_mut(stop)
    {
        stop.color = color;
    }
}

fn shadow_number(
    node: &Node,
    effect: usize,
    read: impl Fn(&crate::Shadow) -> f64,
) -> Option<VariableValue> {
    match node.effects.get(effect)? {
        Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => {
            Some(VariableValue::Number(read(shadow)))
        }
        _ => None,
    }
}

fn set_shadow(node: &mut Node, effect: usize, change: impl FnOnce(&mut crate::Shadow)) {
    if let Some(Effect::DropShadow(shadow) | Effect::InnerShadow(shadow)) =
        node.effects.get_mut(effect)
    {
        change(shadow);
    }
}

impl fmt::Display for BoundProperty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use BoundProperty::*;
        match self {
            FillColor { paint } => write!(f, "fills/{paint}/color"),
            FillStopColor { paint, stop } => write!(f, "fills/{paint}/stops/{stop}/color"),
            StrokeColor { paint } => write!(f, "strokes/{paint}/color"),
            StrokeStopColor { paint, stop } => write!(f, "strokes/{paint}/stops/{stop}/color"),
            Width => f.write_str("width"),
            Height => f.write_str("height"),
            CornerRadius(corner) => write!(
                f,
                "corner_radius/{}",
                CORNERS.get(*corner).copied().unwrap_or("top_left")
            ),
            Opacity => f.write_str("opacity"),
            Visible => f.write_str("visible"),
            Gap => f.write_str("gap"),
            CrossGap => f.write_str("cross_gap"),
            Padding(side) => write!(f, "padding/{}", SIDES.get(*side).copied().unwrap_or("top")),
            StrokeWeight => f.write_str("stroke_weight"),
            Characters => f.write_str("characters"),
            FontSize => f.write_str("font_size"),
            FontWeight => f.write_str("font_weight"),
            LineHeight => f.write_str("line_height"),
            LetterSpacing => f.write_str("letter_spacing"),
            ParagraphSpacing => f.write_str("paragraph_spacing"),
            EffectColor { effect } => write!(f, "effects/{effect}/color"),
            EffectX { effect } => write!(f, "effects/{effect}/x"),
            EffectY { effect } => write!(f, "effects/{effect}/y"),
            EffectBlur { effect } => write!(f, "effects/{effect}/blur"),
            EffectSpread { effect } => write!(f, "effects/{effect}/spread"),
        }
    }
}

/// A property path that names no bindable property.
#[derive(Debug, thiserror::Error)]
#[error("`{0}` is not a property a variable can be bound to")]
pub struct UnknownProperty(String);

impl FromStr for BoundProperty {
    type Err = UnknownProperty;

    /// Parses the paths written by `Display`: `fills/<i>/color`,
    /// `fills/<i>/stops/<j>/color` (and the same for `strokes`), `width`,
    /// `height`, `corner_radius/<top_left|top_right|bottom_right|bottom_left>`,
    /// `opacity`, `visible`, `gap`, `cross_gap`,
    /// `padding/<top|right|bottom|left>`, `stroke_weight`, `characters`,
    /// `font_size`, `font_weight`, `line_height`, `letter_spacing`,
    /// `paragraph_spacing`, `effects/<i>/<color|x|y|blur|spread>`.
    fn from_str(path: &str) -> Result<Self, Self::Err> {
        use BoundProperty::*;
        let unknown = || UnknownProperty(path.to_owned());
        let parts: Vec<&str> = path.split('/').collect();
        let index = |part: &str| part.parse::<usize>().map_err(|_| unknown());
        Ok(match parts.as_slice() {
            ["fills", paint, "color"] => FillColor {
                paint: index(paint)?,
            },
            ["fills", paint, "stops", stop, "color"] => FillStopColor {
                paint: index(paint)?,
                stop: index(stop)?,
            },
            ["strokes", paint, "color"] => StrokeColor {
                paint: index(paint)?,
            },
            ["strokes", paint, "stops", stop, "color"] => StrokeStopColor {
                paint: index(paint)?,
                stop: index(stop)?,
            },
            ["width"] => Width,
            ["height"] => Height,
            ["corner_radius", corner] => CornerRadius(
                CORNERS
                    .iter()
                    .position(|name| name == corner)
                    .ok_or_else(unknown)?,
            ),
            ["opacity"] => Opacity,
            ["visible"] => Visible,
            ["gap"] => Gap,
            ["cross_gap"] => CrossGap,
            ["padding", side] => Padding(
                SIDES
                    .iter()
                    .position(|name| name == side)
                    .ok_or_else(unknown)?,
            ),
            ["stroke_weight"] => StrokeWeight,
            ["characters"] => Characters,
            ["font_size"] => FontSize,
            ["font_weight"] => FontWeight,
            ["line_height"] => LineHeight,
            ["letter_spacing"] => LetterSpacing,
            ["paragraph_spacing"] => ParagraphSpacing,
            ["effects", effect, field] => {
                let effect = index(effect)?;
                match *field {
                    "color" => EffectColor { effect },
                    "x" => EffectX { effect },
                    "y" => EffectY { effect },
                    "blur" => EffectBlur { effect },
                    "spread" => EffectSpread { effect },
                    _ => return Err(unknown()),
                }
            }
            _ => return Err(unknown()),
        })
    }
}

impl Serialize for BoundProperty {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for BoundProperty {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let path = Cow::<str>::deserialize(deserializer)?;
        path.parse().map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for BoundProperty {
    fn schema_name() -> Cow<'static, str> {
        "BoundProperty".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "description": "A bindable node property: fills/<i>/color, fills/<i>/stops/<j>/color, strokes/<i>/color, strokes/<i>/stops/<j>/color, width, height, corner_radius/<top_left|top_right|bottom_right|bottom_left>, opacity, visible, gap, cross_gap, padding/<top|right|bottom|left>, stroke_weight, characters, font_size, font_weight, line_height, letter_spacing, paragraph_spacing, effects/<i>/<color|x|y|blur|spread>",
        })
    }
}
