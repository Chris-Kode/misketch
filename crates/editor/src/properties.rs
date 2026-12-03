//! Friendly property arguments shared by every command that sets layer
//! properties: the general `layer.set`, the focused commands (`opacity.set`,
//! `stroke.style`, …) and the bulk `layer.create`. One implementation path
//! applies them all.

use std::borrow::Cow;
use std::collections::BTreeMap;

use kurbo::{Affine, BezPath, Point, Shape, Size};
use misketch_core::text::{self, AxisTag, FontFeature};
use misketch_core::{
    AutoLayout, BlendMode, Color, Constraint, CrossAlign, Effect, ExportSetting, FillRule,
    LayoutGrid, LayoutMode, LetterSpacing, LineHeight, MaskKind, Node, NodeKind, Padding, Paint,
    PrimaryAlign, SideWeights, Sizing, StrokeAlign, StrokeCap, StrokeJoin, StrokeMarker, TextAlign,
    TextAutoResize, TextCase, TextDecoration, TextStyle, TextVerticalAlign, VectorPath,
};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::CommandError;

/// A paint given either as a hex color (`"#1F5EFF"`, a solid paint) or as a
/// full paint object (solid, gradient or image).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct PaintInput(pub Paint);

impl From<Color> for PaintInput {
    fn from(color: Color) -> Self {
        Self(Paint::solid(color))
    }
}

impl From<Paint> for PaintInput {
    fn from(paint: Paint) -> Self {
        Self(paint)
    }
}

impl<'de> Deserialize<'de> for PaintInput {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let paint = match value {
            Value::String(hex) => Color::from_hex(&hex).map(Paint::solid).ok_or_else(|| {
                format!("`{hex}` is not a color; expected #RGB, #RRGGBB or #RRGGBBAA")
            }),
            other => Paint::deserialize(other).map_err(|error| error.to_string()),
        };
        paint.map(Self).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for PaintInput {
    fn schema_name() -> Cow<'static, str> {
        "PaintInput".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A hex color such as \"#1F5EFF\" for a solid paint, or a paint object.",
            "anyOf": [
                generator.subschema_for::<Color>(),
                {
                    "type": "object",
                    "description": PAINT_OBJECT,
                    "properties": { "type": { "enum": ["solid", "gradient", "image"] } },
                    "required": ["type"],
                    "additionalProperties": true
                }
            ]
        })
    }
}

/// The paint object grammar, written out for a language model: shorter
/// and clearer than the generated schema of [`Paint`].
const PAINT_OBJECT: &str = "Solid: {\"type\": \"solid\", \"color\": \"#RRGGBB\"}. Gradient: {\"type\": \"gradient\", \"gradient\": \"linear\" | \"radial\" | \"angular\" | \"diamond\", \"stops\": [{\"position\": 0, \"color\": \"#hex\"}, ...], \"start\": [x, y], \"end\": [x, y]}, points in the layer's unit square ([0, 0] top-left, [1, 1] bottom-right). Image: {\"type\": \"image\", \"asset\": \"<hash>\", \"mode\": \"fill\" | \"fit\" | \"crop\" | \"tile\"}. Any paint may add \"opacity\" (0 to 1), \"visible\" and \"blend_mode\".";

/// The effect object grammar, written out for a language model.
const EFFECT_OBJECT: &str = "Shadow: {\"type\": \"drop_shadow\" | \"inner_shadow\", \"color\": \"#RRGGBBAA\", \"x\": 0, \"y\": 4, \"blur\": 16, \"spread\": 0}. Blur: {\"type\": \"layer_blur\" | \"background_blur\", \"radius\": 8}; add \"progressive\": {\"start\": [0.5, 0], \"end\": [0.5, 1], \"start_radius\": 0} to ramp the radius from start_radius at start to radius at end (points in the layer's unit square). Noise: {\"type\": \"noise\", \"mode\": \"mono\" | \"duo\" | \"multi\", \"size\": 1, \"density\": 0.5, \"color\": \"#00000040\", \"second_color\": \"#FFFFFF40\" (duo), \"opacity\": 1 (multi)}. Texture: {\"type\": \"texture\", \"size\": 4, \"radius\": 2, \"clip_to_shape\": false}. Glass: {\"type\": \"glass\", \"light_angle\": 45, \"light_intensity\": 0.5, \"refraction\": 0.5, \"depth\": 12, \"dispersion\": 0, \"frost\": 0}. Every field but type is optional except a shadow's color and a blur's radius. Any effect may add \"visible\": false.";

/// The effect argument's schema: the written grammar, plus one branch per
/// shape of effect naming the fields it takes, so a misspelled field is
/// caught by the argument check (serde checks the values). The branches
/// are derived from [`Effect`]'s own schema, so they follow the model.
fn effect_object() -> Value {
    static BRANCHES: std::sync::LazyLock<Value> = std::sync::LazyLock::new(effect_branches);
    serde_json::json!({ "description": EFFECT_OBJECT, "oneOf": *BRANCHES })
}

fn effect_branches() -> Value {
    let schema = serde_json::to_value(schemars::schema_for!(Effect)).unwrap_or_default();
    let definitions = &schema["$defs"];
    let resolve = |value: &Value| -> Value {
        match value.get("$ref").and_then(Value::as_str) {
            Some(reference) => {
                let name = reference.rsplit('/').next().unwrap_or_default();
                definitions[name].clone()
            }
            None => Value::Null,
        }
    };
    // Effects of the same shape (drop and inner shadow, layer and
    // background blur) share one branch.
    let mut shapes: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for branch in schema["oneOf"].as_array().into_iter().flatten() {
        let Some(tag) = branch["properties"]["type"]["const"].as_str() else {
            continue;
        };
        let mut fields: Vec<String> = [branch.clone(), resolve(branch)]
            .iter()
            .filter_map(|part| part["properties"].as_object())
            .flat_map(|properties| properties.keys().cloned())
            .filter(|name| name != "type")
            .collect();
        fields.sort();
        fields.dedup();
        match shapes.iter_mut().find(|(_, known)| *known == fields) {
            Some((tags, _)) => tags.push(tag.to_owned()),
            None => shapes.push((vec![tag.to_owned()], fields)),
        }
    }
    shapes
        .into_iter()
        .map(|(tags, fields)| {
            let mut properties = serde_json::Map::new();
            properties.insert("type".into(), serde_json::json!({ "enum": tags }));
            for field in fields {
                properties.insert(field, serde_json::json!({}));
            }
            serde_json::json!({ "properties": properties, "additionalProperties": false })
        })
        .collect()
}

/// The schema of one [`Effect`] argument.
pub(crate) fn effect_schema(_: &mut SchemaGenerator) -> Schema {
    Schema::try_from(effect_object()).expect("an object is a schema")
}

/// The schema of an optional list of [`Effect`]s.
pub(crate) fn effects_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": ["array", "null"], "items": effect_object() })
}

/// Converts paint inputs to paints.
pub(crate) fn paints(inputs: &[PaintInput]) -> Vec<Paint> {
    inputs.iter().map(|input| input.0.clone()).collect()
}

/// Corner radius: one number for all corners, or four numbers for top-left,
/// top-right, bottom-right and bottom-left, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CornerRadius {
    /// The same radius on every corner.
    Uniform(f64),
    /// Top-left, top-right, bottom-right, bottom-left.
    Corners([f64; 4]),
}

impl CornerRadius {
    fn radii(self) -> [f64; 4] {
        match self {
            CornerRadius::Uniform(radius) => [radius.max(0.0); 4],
            CornerRadius::Corners(radii) => radii.map(|radius| radius.max(0.0)),
        }
    }
}

/// Padding: one number for all sides, or an object with `top`, `right`,
/// `bottom` and `left` (missing sides are 0).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PaddingInput {
    /// The same padding on every side.
    Uniform(f64),
    /// Each side.
    Sides(Padding),
}

/// Whether a layer masks the siblings above it, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskSetting {
    /// Not a mask.
    None,
    /// Masks by the layer's opacity.
    Alpha,
    /// Masks by the layer's outline, ignoring its fills.
    Vector,
    /// Masks by the layer's brightness.
    Luminance,
}

impl MaskSetting {
    fn kind(self) -> Option<MaskKind> {
        match self {
            MaskSetting::None => None,
            MaskSetting::Alpha => Some(MaskKind::Alpha),
            MaskSetting::Vector => Some(MaskKind::Vector),
            MaskSetting::Luminance => Some(MaskKind::Luminance),
        }
    }
}

/// Stroke settings other than paints. Omitted fields keep their value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StrokeArgs {
    /// Stroke width in pixels.
    pub weight: Option<f64>,
    /// Where the stroke sits relative to the outline.
    pub align: Option<StrokeAlign>,
    /// Shape of open ends.
    pub cap: Option<StrokeCap>,
    /// Shape of corners.
    pub join: Option<StrokeJoin>,
    /// Miter joins longer than this multiple of the weight become bevels.
    pub miter_limit: Option<f64>,
    /// Alternating dash and gap lengths in pixels, such as `[4, 4]`; `[]` for
    /// a solid stroke.
    pub dashes: Option<Vec<f64>>,
    /// Rectangles and frames only: per-side weights, or `null` to use
    /// `weight` on every side.
    pub sides: Option<Option<SideWeights>>,
    /// Decoration at the start of an open path, such as an arrowhead.
    pub start_marker: Option<StrokeMarker>,
    /// Decoration at the end of an open path, such as an arrowhead.
    pub end_marker: Option<StrokeMarker>,
}

/// Resizing constraints inside a frame without auto layout. Omitted axes
/// keep their value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConstraintArgs {
    /// Horizontal behavior: `min` (left), `max` (right), `center`,
    /// `stretch` (left and right) or `scale`.
    pub horizontal: Option<Constraint>,
    /// Vertical behavior: `min` (top), `max` (bottom), `center`, `stretch`
    /// (top and bottom) or `scale`.
    pub vertical: Option<Constraint>,
}

/// Auto layout settings of a container. Omitted fields keep their value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutoLayoutArgs {
    /// Flow direction; `none` turns auto layout off.
    pub direction: Option<LayoutMode>,
    /// Space between children along the direction, in pixels.
    pub gap: Option<f64>,
    /// Wrap children onto new lines (horizontal only).
    pub wrap: Option<bool>,
    /// Space between wrapped lines, in pixels.
    pub cross_gap: Option<f64>,
    /// Space between the container's edges and its children.
    pub padding: Option<PaddingInput>,
    /// Distribution along the direction: `min`, `center`, `max` or
    /// `space_between`.
    pub primary_align: Option<PrimaryAlign>,
    /// Alignment across the direction: `min`, `center`, `max` or `baseline`.
    pub cross_align: Option<CrossAlign>,
    /// Count the container's stroke as part of its padding.
    pub strokes_included: Option<bool>,
    /// Draw the first child on top instead of the last.
    pub first_on_top: Option<bool>,
    /// With wrapping: `packed` (lines `cross_gap` apart) or `space_between`
    /// (lines spread over the container's height).
    pub align_content: Option<misketch_core::AlignContent>,
}

/// How a layer sizes itself and takes part in its parent's auto layout.
/// Omitted fields keep their value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SizingArgs {
    /// `fixed`, `hug` (fit content) or `fill` (fill the auto layout parent).
    pub width: Option<Sizing>,
    /// `fixed`, `hug` (fit content) or `fill` (fill the auto layout parent).
    pub height: Option<Sizing>,
    /// Leave the parent's flow and keep an explicit position.
    pub absolute: Option<bool>,
    /// Lower bound for the width in pixels; `null` removes it.
    pub min_width: Option<Option<f64>>,
    /// Upper bound for the width in pixels; `null` removes it.
    pub max_width: Option<Option<f64>>,
    /// Lower bound for the height in pixels; `null` removes it.
    pub min_height: Option<Option<f64>>,
    /// Upper bound for the height in pixels; `null` removes it.
    pub max_height: Option<Option<f64>>,
}

/// Character styling. Omitted fields keep their value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextStyleArgs {
    /// Font family, such as `Inter`.
    pub font_family: Option<String>,
    /// Weight from 100 to 900; 400 is regular, 700 bold.
    pub font_weight: Option<u16>,
    /// Use the italic face.
    pub italic: Option<bool>,
    /// Font size in pixels.
    pub font_size: Option<f64>,
    /// Distance between baselines: `{"unit": "auto"}`, `{"unit": "px",
    /// "value": 24}` or `{"unit": "percent", "value": 150}`.
    pub line_height: Option<LineHeight>,
    /// Extra space between characters: `{"unit": "px", "value": 1}` or
    /// `{"unit": "percent", "value": -2}`.
    pub letter_spacing: Option<LetterSpacing>,
    /// Extra space after each paragraph, in pixels.
    pub paragraph_spacing: Option<f64>,
    /// `none`, `underline` or `strikethrough`.
    pub text_decoration: Option<TextDecoration>,
    /// Letter case on display: `original`, `upper`, `lower`, `title`,
    /// `small_caps` or `all_small_caps` (small caps need a font with
    /// `smcp`; see `text.font_features`).
    pub text_case: Option<TextCase>,
    /// OpenType features to turn on (`true`), off (`false`) or back to the
    /// font's default (`null`), by tag: `{"tnum": true, "liga": false,
    /// "ss01": true}`. Tags: liga, dlig, calt, tnum, pnum, lnum, onum,
    /// frac, sups, subs, ordn, zero, case, ss01–ss20. Turning on one of a
    /// pair (tnum/pnum, lnum/onum, sups/subs) turns the other off. Features
    /// not given keep their setting.
    pub features: Option<BTreeMap<FontFeature, Option<bool>>>,
    /// Variable font axis values by tag, or `null` to return an axis to its
    /// default: `{"wdth": 75, "opsz": 32}`. The weight axis follows
    /// `font_weight` unless `wght` is set. Axes not given keep their value;
    /// see `text.font_axes` for a family's axes and ranges.
    pub variations: Option<BTreeMap<AxisTag, Option<f64>>>,
    /// Indent of each paragraph's first line, in pixels.
    pub paragraph_indent: Option<f64>,
    /// Space between consecutive list items, in pixels.
    pub list_spacing: Option<f64>,
}

impl TextStyleArgs {
    /// Whether no field is set.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Assigns the set fields to `style`.
    pub(crate) fn apply(&self, style: &mut TextStyle) {
        set(&mut style.font_family, &self.font_family);
        set(
            &mut style.font_weight,
            &self.font_weight.map(|weight| weight.clamp(1, 1000)),
        );
        set(&mut style.italic, &self.italic);
        set(
            &mut style.font_size,
            &self.font_size.map(|size| size.max(1.0)),
        );
        set(&mut style.line_height, &self.line_height);
        set(&mut style.letter_spacing, &self.letter_spacing);
        set(&mut style.paragraph_spacing, &self.paragraph_spacing);
        set(&mut style.decoration, &self.text_decoration);
        set(&mut style.case, &self.text_case);
        for (feature, value) in self.features.iter().flatten() {
            text::set_feature(&mut style.features, *feature, *value);
        }
        for (axis, value) in self.variations.iter().flatten() {
            match value {
                Some(value) => style.variations.insert(*axis, *value),
                None => style.variations.remove(axis),
            };
        }
        set(
            &mut style.paragraph_indent,
            &self.paragraph_indent.map(|indent| indent.max(0.0)),
        );
        set(&mut style.list_spacing, &self.list_spacing);
    }
}

/// Arc settings of an ellipse. Omitted fields keep their value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArcArgs {
    /// Where the arc starts, in degrees clockwise from the positive x axis.
    pub start: Option<f64>,
    /// How far the arc extends, in degrees; 360 is the whole ellipse.
    pub sweep: Option<f64>,
    /// Radius of the hole as a fraction of the outer radius, 0 to 1.
    pub inner_radius: Option<f64>,
}

/// Every property a command can set on a layer. Every field is optional and
/// omitted fields keep their value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Properties {
    /// Layer name.
    pub name: Option<String>,
    /// Hidden layers are not drawn or exported.
    pub visible: Option<bool>,
    /// Locked layers cannot be selected on the canvas.
    pub locked: Option<bool>,
    /// X of the layer's origin (its top-left corner before rotation) in its
    /// parent's coordinates, in pixels.
    pub x: Option<f64>,
    /// Y of the layer's origin in its parent's coordinates, in pixels. Y
    /// points down.
    pub y: Option<f64>,
    /// Width in pixels.
    pub width: Option<f64>,
    /// Height in pixels.
    pub height: Option<f64>,
    /// Rotation in degrees, counterclockwise, around the layer's center.
    pub rotation: Option<f64>,
    /// Layer opacity from 0 to 1.
    pub opacity: Option<f64>,
    /// How the layer blends with what is beneath it.
    pub blend_mode: Option<BlendMode>,
    /// Fill paints, bottom first; `[]` removes all fills.
    pub fills: Option<Vec<PaintInput>>,
    /// Stroke paints, bottom first; `[]` removes the stroke.
    pub strokes: Option<Vec<PaintInput>>,
    /// Stroke weight, alignment, dashes, caps, joins and markers.
    pub stroke: Option<StrokeArgs>,
    /// Corner radius: a number, or `[top_left, top_right, bottom_right,
    /// bottom_left]`.
    pub corner_radius: Option<CornerRadius>,
    /// Corner smoothing from 0 (circular) to 1 (fully smoothed).
    pub corner_smoothing: Option<f64>,
    /// Shadows and blurs, applied in order; `[]` removes all effects.
    #[serde(default)]
    #[schemars(schema_with = "effects_schema")]
    pub effects: Option<Vec<Effect>>,
    /// Frames only: layout grids drawn over the content as a design aid,
    /// bottom first; `[]` removes them. Each is `{"type": "grid", "size":
    /// 8, "color": "#FF000019"}`, `{"type": "columns", "count": 12,
    /// "gutter": 20, "margin": 24, "color": "#FF000019"}` or the same with
    /// `rows`.
    pub layout_grids: Option<Vec<LayoutGrid>>,
    /// Frames only: which way content larger than the frame scrolls in a
    /// prototype: `none`, `vertical`, `horizontal` or `both`.
    pub overflow: Option<misketch_core::prototype::Overflow>,
    /// How the layer moves when its frame scrolls in a prototype:
    /// `scrolls`, `fixed` or `sticky`.
    pub scroll_position: Option<misketch_core::prototype::ScrollPosition>,
    /// Containers only: hide content outside the box.
    pub clips_content: Option<bool>,
    /// Use the layer as a mask for the siblings above it.
    pub mask: Option<MaskSetting>,
    /// Behavior when the parent frame is resized.
    pub constraints: Option<ConstraintArgs>,
    /// Containers only: auto layout settings.
    pub layout: Option<AutoLayoutArgs>,
    /// Sizing (fixed, hug, fill) and participation in the parent's auto
    /// layout.
    pub sizing: Option<SizingArgs>,
    /// Text layers only: the text. `\n` starts a new paragraph. Replacing
    /// the text removes range styles.
    pub characters: Option<String>,
    /// Text layers only: styling of the whole text.
    #[serde(flatten)]
    pub text_style: TextStyleArgs,
    /// Text layers only: horizontal alignment.
    pub text_align: Option<TextAlign>,
    /// Text layers only: vertical alignment inside the box.
    pub text_vertical_align: Option<TextVerticalAlign>,
    /// Text layers only: `width_and_height` (grow to fit), `height` (fixed
    /// width, wrap) or `fixed`.
    pub text_auto_resize: Option<TextAutoResize>,
    /// Text layers only: end with an ellipsis when the text does not fit.
    pub truncate: Option<bool>,
    /// Text layers only: with `truncate`, the most lines to show.
    pub max_lines: Option<Option<u32>>,
    /// Polygons and stars only: number of corners or points (3 or more).
    pub point_count: Option<u32>,
    /// Stars only: inner radius as a fraction of the outer radius.
    pub star_ratio: Option<f64>,
    /// Ellipses only: the part of the ellipse that is drawn.
    pub arc: Option<ArcArgs>,
    /// Vector layers only: SVG path data such as `M 0 0 L 24 12 L 0 24 Z`,
    /// in the layer's coordinates. Without `width` and `height`, the layer
    /// is fitted to the path.
    pub path: Option<String>,
    /// Vector layers only: `non_zero` or `even_odd`.
    pub fill_rule: Option<FillRule>,
    /// Saved export presets; `[]` removes them.
    pub export_settings: Option<Vec<ExportSetting>>,
}

impl Properties {
    /// Checks values that cannot be applied, before anything changes.
    ///
    /// # Errors
    ///
    /// Fails if the path data does not parse.
    pub(crate) fn validate(&self) -> Result<(), CommandError> {
        if let Some(path) = &self.path
            && BezPath::from_svg(path).is_err()
        {
            return Err(CommandError::failed(format!(
                "The path data `{path}` is not valid SVG path data. Use commands such as `M 0 0 L 10 0 C 10 5 5 10 0 10 Z`."
            )));
        }
        Ok(())
    }

    /// Assigns every set property to `node`. Values out of range are
    /// clamped; properties that do not apply to the node's kind are stored
    /// and have no effect.
    pub(crate) fn apply(&self, node: &mut Node) {
        set(&mut node.name, &self.name);
        set(&mut node.visible, &self.visible);
        set(&mut node.locked, &self.locked);
        set(
            &mut node.opacity,
            &self.opacity.map(|opacity| opacity.clamp(0.0, 1.0)),
        );
        set(&mut node.blend_mode, &self.blend_mode);
        if let Some(fills) = &self.fills {
            node.fills = paints(fills);
        }
        if let Some(strokes) = &self.strokes {
            node.strokes = paints(strokes);
        }
        if let Some(stroke) = &self.stroke {
            apply_stroke(stroke, node);
        }
        if let Some(radius) = self.corner_radius {
            node.corner_radii = radius.radii();
        }
        set(
            &mut node.corner_smoothing,
            &self.corner_smoothing.map(|value| value.clamp(0.0, 1.0)),
        );
        set(&mut node.effects, &self.effects);
        set(&mut node.layout_grids, &self.layout_grids);
        set(&mut node.overflow, &self.overflow);
        set(&mut node.scroll_position, &self.scroll_position);
        set(&mut node.clips_content, &self.clips_content);
        if let Some(mask) = self.mask {
            node.mask = mask.kind();
        }
        if let Some(constraints) = self.constraints {
            set(&mut node.constraints.horizontal, &constraints.horizontal);
            set(&mut node.constraints.vertical, &constraints.vertical);
        }
        if let Some(layout) = &self.layout {
            apply_layout(layout, &mut node.layout);
        }
        if let Some(sizing) = &self.sizing {
            apply_sizing(sizing, node);
        }
        self.apply_text(node);
        self.apply_shape(node);
        set(&mut node.export_settings, &self.export_settings);
        self.apply_geometry(node);
    }

    fn apply_text(&self, node: &mut Node) {
        let text = &mut node.text;
        if let Some(characters) = &self.characters {
            text.characters.clone_from(characters);
            text.spans.clear();
        }
        if !self.text_style.is_empty() {
            self.text_style.apply(&mut text.style);
            for span in &mut text.spans {
                self.text_style.apply(&mut span.style);
            }
        }
        set(&mut text.align, &self.text_align);
        set(&mut text.vertical_align, &self.text_vertical_align);
        set(&mut text.truncate, &self.truncate);
        set(&mut text.max_lines, &self.max_lines);
        if let Some(auto_resize) = self.text_auto_resize {
            text.auto_resize = auto_resize;
        } else if node.kind == NodeKind::Text && (self.width.is_some() || self.height.is_some()) {
            // As in Figma: giving a width fixes it and wraps; giving a
            // height too fixes both.
            text.auto_resize = if self.height.is_some() || text.auto_resize == TextAutoResize::Fixed
            {
                TextAutoResize::Fixed
            } else {
                TextAutoResize::Height
            };
        }
    }

    fn apply_shape(&self, node: &mut Node) {
        set(
            &mut node.point_count,
            &self.point_count.map(|count| count.max(3)),
        );
        set(
            &mut node.star_ratio,
            &self.star_ratio.map(|ratio| ratio.clamp(0.0, 1.0)),
        );
        if let Some(arc) = self.arc {
            set(&mut node.arc.start, &arc.start);
            set(
                &mut node.arc.sweep,
                &arc.sweep.map(|sweep| sweep.clamp(-360.0, 360.0)),
            );
            set(
                &mut node.arc.inner_radius,
                &arc.inner_radius.map(|ratio| ratio.clamp(0.0, 1.0)),
            );
        }
        if let Some(path) = &self.path {
            let fill_rule = self.fill_rule.unwrap_or_default();
            let mut curves = BezPath::from_svg(path).unwrap_or_default();
            if self.width.is_none() && self.height.is_none() && !curves.is_empty() {
                // Fit the layer to the path: move the path's top-left to
                // the layer's origin and the layer by the same amount.
                let bounds = curves.bounding_box();
                curves.apply_affine(Affine::translate(-bounds.origin().to_vec2()));
                let origin = node.transform * bounds.origin();
                node.set_position(origin);
                node.size = bounds.size();
            }
            node.vector.paths = vec![VectorPath {
                data: curves.to_svg(),
                fill_rule,
            }];
            // New path data replaces the geometry: no network regions remain.
            node.vector.regions = None;
        } else if let Some(fill_rule) = self.fill_rule {
            for path in &mut node.vector.paths {
                path.fill_rule = fill_rule;
            }
        }
    }

    /// Size first, then rotation around the new center, then position, so
    /// that `x` and `y` are exactly where the origin ends up.
    fn apply_geometry(&self, node: &mut Node) {
        if self.width.is_some() || self.height.is_some() {
            let height = if node.kind == NodeKind::Line {
                0.0
            } else {
                self.height.unwrap_or(node.size.height)
            };
            node.size = Size::new(
                self.width.unwrap_or(node.size.width).max(0.0),
                height.max(0.0),
            );
        }
        if let Some(rotation) = self.rotation {
            node.set_rotation(rotation);
        }
        if self.x.is_some() || self.y.is_some() {
            let position = node.position();
            node.set_position(Point::new(
                self.x.unwrap_or(position.x),
                self.y.unwrap_or(position.y),
            ));
        }
    }
}

/// Assigns `value` to `field` when it is set.
fn set<T: Clone>(field: &mut T, value: &Option<T>) {
    if let Some(value) = value {
        field.clone_from(value);
    }
}

fn apply_stroke(stroke: &StrokeArgs, node: &mut Node) {
    let style = &mut node.stroke;
    set(
        &mut style.weight,
        &stroke.weight.map(|weight| weight.max(0.0)),
    );
    set(&mut style.align, &stroke.align);
    set(&mut style.cap, &stroke.cap);
    set(&mut style.join, &stroke.join);
    set(
        &mut style.miter_limit,
        &stroke.miter_limit.map(|limit| limit.max(1.0)),
    );
    set(&mut style.dashes, &stroke.dashes);
    set(&mut style.side_weights, &stroke.sides);
    set(&mut style.start_marker, &stroke.start_marker);
    set(&mut style.end_marker, &stroke.end_marker);
}

fn apply_layout(args: &AutoLayoutArgs, layout: &mut AutoLayout) {
    set(&mut layout.mode, &args.direction);
    set(&mut layout.gap, &args.gap);
    set(&mut layout.wrap, &args.wrap);
    set(&mut layout.cross_gap, &args.cross_gap);
    if let Some(padding) = args.padding {
        layout.padding = match padding {
            PaddingInput::Uniform(value) => Padding::uniform(value),
            PaddingInput::Sides(sides) => sides,
        };
    }
    set(&mut layout.primary_align, &args.primary_align);
    set(&mut layout.cross_align, &args.cross_align);
    set(&mut layout.strokes_included, &args.strokes_included);
    set(&mut layout.first_on_top, &args.first_on_top);
    set(&mut layout.align_content, &args.align_content);
}

fn apply_sizing(args: &SizingArgs, node: &mut Node) {
    let item = &mut node.layout_item;
    set(&mut item.width, &args.width);
    set(&mut item.height, &args.height);
    set(&mut item.absolute, &args.absolute);
    set(&mut item.min_width, &args.min_width);
    set(&mut item.max_width, &args.max_width);
    set(&mut item.min_height, &args.min_height);
    set(&mut item.max_height, &args.max_height);
}

/// The defaults a new layer of `kind` gets, as in Figma: white frames and
/// sections, light grey shapes, black text and lines.
pub(crate) fn new_node(kind: NodeKind) -> Node {
    let mut node = Node::new(kind);
    node.size = Size::new(100.0, 100.0);
    match kind {
        NodeKind::Frame | NodeKind::Section | NodeKind::Component => {
            node.fills = vec![Paint::solid(Color::WHITE)];
        }
        NodeKind::Rectangle
        | NodeKind::Ellipse
        | NodeKind::Polygon
        | NodeKind::Star
        | NodeKind::Vector
        | NodeKind::Boolean => {
            node.fills = vec![Paint::solid(Color::rgb(0xD9, 0xD9, 0xD9))];
        }
        NodeKind::Text => {
            node.fills = vec![Paint::solid(Color::BLACK)];
            node.size = Size::ZERO;
        }
        NodeKind::Line => {
            node.strokes = vec![Paint::solid(Color::BLACK)];
            node.size = Size::new(100.0, 0.0);
        }
        NodeKind::Group => node.size = Size::ZERO,
        _ => {}
    }
    if kind == NodeKind::Frame {
        node.clips_content = true;
    }
    node
}
