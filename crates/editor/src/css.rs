//! CSS for a layer, as a developer handoff panel shows it: box, flex
//! layout, colors, borders, radii, shadows and typography, with bound
//! variables written as custom properties.

use std::collections::BTreeMap;

use misketch_core::{
    Assets, BlendMode, BoundProperty, Color, CrossAlign, Document, Effect, GradientKind,
    LayoutMode, LetterSpacing, LineHeight, Node, NodeId, NodeKind, Paint, PaintKind, PrimaryAlign,
    Sizing, StrokeAlign, TextAlign, TextCase, TextDecoration, VariableValue,
};

/// A layer's CSS: declarations, and the custom properties they use with
/// their values for this layer.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct LayerCss {
    /// `property: value;` lines, starting with a comment naming the layer.
    pub css: String,
    /// Each custom property used, such as `--brand-primary`, with its value.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, String>,
}

/// The CSS for layer `id`, or `None` if it does not exist.
pub(crate) fn layer_css(document: &Document, assets: &Assets, id: NodeId) -> Option<LayerCss> {
    let name = document.node(id)?.name.replace("*/", "* /");
    let declarations = declarations(document, assets, id)?;
    let mut lines = vec![format!("/* {name} */")];
    lines.extend(
        declarations
            .list
            .iter()
            .map(|(property, value)| format!("{property}: {value};")),
    );
    if declarations.mixed_text {
        lines.push("/* Parts of this text have their own style. */".to_owned());
    }
    Some(LayerCss {
        css: lines.join("\n"),
        variables: declarations.variables,
    })
}

/// A layer's CSS as data, for writers that build on it.
pub(crate) struct Declarations {
    /// Property and value, in the order they are written.
    pub(crate) list: Vec<(&'static str, String)>,
    /// Each custom property used, with its value for this layer.
    pub(crate) variables: BTreeMap<String, String>,
    /// Parts of the layer's text are styled differently from `list`.
    pub(crate) mixed_text: bool,
}

/// The declarations for layer `id`, or `None` if it does not exist.
pub(crate) fn declarations(
    document: &Document,
    assets: &Assets,
    id: NodeId,
) -> Option<Declarations> {
    let node = document.node(id)?;
    let mut writer = Writer {
        document,
        assets,
        id,
        node,
        list: Vec::new(),
        variables: BTreeMap::new(),
    };
    writer.write_box();
    writer.write_layout();
    writer.write_appearance();
    if node.kind == NodeKind::Text {
        writer.write_text();
    } else {
        writer.write_background();
        writer.write_border();
    }
    writer.write_effects();
    Some(Declarations {
        list: writer.list,
        variables: writer.variables,
        mixed_text: node.kind == NodeKind::Text && !node.text.spans.is_empty(),
    })
}

/// Where code written for a project refers to the image asset `hash`,
/// relative to the code.
pub(crate) fn asset_path(assets: &Assets, hash: &str) -> String {
    let file = assets.path(hash).and_then(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    });
    format!("assets/{}", file.as_deref().unwrap_or(hash))
}

struct Writer<'a> {
    document: &'a Document,
    assets: &'a Assets,
    id: NodeId,
    node: &'a Node,
    list: Vec<(&'static str, String)>,
    variables: BTreeMap<String, String>,
}

impl Writer<'_> {
    fn declare(&mut self, property: &'static str, value: impl AsRef<str>) {
        self.list.push((property, value.as_ref().to_owned()));
    }

    /// `value`, or `var(--name, value)` when `property` is bound to a
    /// variable.
    fn bound(&mut self, property: BoundProperty, value: String) -> String {
        let Some(variable) = self.node.bindings.get(&property).copied() else {
            return value;
        };
        let library = self.document.library();
        let Some(name) = library
            .variable(variable)
            .map(|variable| custom_property(&variable.name))
        else {
            return value;
        };
        let resolved = self
            .document
            .resolve_variable(variable, self.id)
            .map_or_else(|| value.clone(), |resolved| variable_value(&resolved));
        self.variables.insert(name.clone(), resolved);
        format!("var({name}, {value})")
    }

    fn parent(&self) -> Option<&Node> {
        self.document
            .parent(self.id)
            .and_then(|parent| self.document.node(parent))
    }

    fn write_box(&mut self) {
        let node = self.node;
        if !node.visible {
            self.declare("display", "none");
        }
        let parent = self.parent();
        let parent_kind = parent.map(|parent| parent.kind);
        let parent_flow = parent
            .map(|parent| parent.layout.mode)
            .filter(|mode| *mode != LayoutMode::None && !node.layout_item.absolute);
        let on_page = matches!(parent_kind, Some(NodeKind::Page | NodeKind::Document));
        if parent_flow.is_none() && !on_page {
            let position = node.position();
            self.declare("position", "absolute");
            self.declare("left", px(position.x));
            self.declare("top", px(position.y));
        }
        let item = node.layout_item;
        let horizontal = parent_flow == Some(LayoutMode::Horizontal);
        let width = self.bound(BoundProperty::Width, px(node.size.width));
        let height = self.bound(BoundProperty::Height, px(node.size.height));
        match (item.width, parent_flow) {
            (Sizing::Fill, Some(_)) if horizontal => self.declare("flex", "1 0 0"),
            (Sizing::Fill, Some(_)) => self.declare("align-self", "stretch"),
            (Sizing::Hug, _) => {}
            _ => self.declare("width", width),
        }
        match (item.height, parent_flow) {
            (Sizing::Fill, Some(_)) if !horizontal => self.declare("flex", "1 0 0"),
            (Sizing::Fill, Some(_)) => self.declare("align-self", "stretch"),
            (Sizing::Hug, _) => {}
            _ => self.declare("height", height),
        }
        for (property, value) in [
            ("min-width", item.min_width),
            ("max-width", item.max_width),
            ("min-height", item.min_height),
            ("max-height", item.max_height),
        ] {
            if let Some(value) = value {
                self.declare(property, px(value));
            }
        }
        let rotation = node.rotation();
        if rotation.abs() > 0.005 {
            // CSS turns clockwise; layers turn counterclockwise.
            self.declare("transform", format!("rotate({}deg)", number(-rotation)));
        }
    }

    fn write_layout(&mut self) {
        let layout = self.node.layout;
        if layout.mode == LayoutMode::None {
            return;
        }
        self.declare("display", "flex");
        let direction = match layout.mode {
            LayoutMode::Vertical => "column",
            _ => "row",
        };
        self.declare("flex-direction", direction);
        if layout.wrap {
            self.declare("flex-wrap", "wrap");
        }
        let justify = match layout.primary_align {
            PrimaryAlign::Min => "flex-start",
            PrimaryAlign::Center => "center",
            PrimaryAlign::Max => "flex-end",
            PrimaryAlign::SpaceBetween => "space-between",
        };
        self.declare("justify-content", justify);
        let align = match layout.cross_align {
            CrossAlign::Min => "flex-start",
            CrossAlign::Center => "center",
            CrossAlign::Max => "flex-end",
            CrossAlign::Baseline => "baseline",
        };
        self.declare("align-items", align);
        let gap = self.bound(BoundProperty::Gap, px(layout.gap));
        if layout.wrap {
            let cross = self.bound(BoundProperty::CrossGap, px(layout.cross_gap));
            let (row, column) = match layout.mode {
                LayoutMode::Vertical => (gap, cross),
                _ => (cross, gap),
            };
            self.declare("row-gap", row);
            self.declare("column-gap", column);
        } else if layout.gap != 0.0 && layout.primary_align != PrimaryAlign::SpaceBetween {
            self.declare("gap", gap);
        }
        let padding = layout.padding;
        let sides = [padding.top, padding.right, padding.bottom, padding.left];
        if sides.iter().any(|side| *side != 0.0) {
            let sides: Vec<String> = sides
                .iter()
                .enumerate()
                .map(|(index, side)| self.bound(BoundProperty::Padding(index), px(*side)))
                .collect();
            self.declare("padding", shorthand(&sides));
        }
    }

    fn write_appearance(&mut self) {
        let node = self.node;
        if node.corner_radii.iter().any(|radius| *radius > 0.0) {
            let radii: Vec<String> = node
                .corner_radii
                .iter()
                .enumerate()
                .map(|(index, radius)| self.bound(BoundProperty::CornerRadius(index), px(*radius)))
                .collect();
            self.declare("border-radius", shorthand(&radii));
        }
        if node.opacity < 1.0 || node.bindings.contains_key(&BoundProperty::Opacity) {
            let opacity = self.bound(BoundProperty::Opacity, number(node.opacity));
            self.declare("opacity", opacity);
        }
        if let Some(mode) = blend_mode(node.blend_mode) {
            self.declare("mix-blend-mode", mode);
        }
        if node.clips_content && node.kind.is_container() && node.kind != NodeKind::Group {
            self.declare("overflow", "hidden");
        }
    }

    fn write_background(&mut self) {
        let fills: Vec<(usize, Paint)> = self
            .node
            .fills
            .iter()
            .cloned()
            .enumerate()
            .filter(|(_, paint)| paint.visible)
            .collect();
        match fills.as_slice() {
            [] => {}
            [(index, paint)] => {
                let value = match &paint.kind {
                    PaintKind::Solid { color } => self.bound(
                        BoundProperty::FillColor { paint: *index },
                        css_color(*color, paint.opacity),
                    ),
                    _ => paint_image(self.assets, paint),
                };
                self.declare("background", value);
            }
            several => {
                // CSS lists the top layer first; a color layer becomes a
                // flat gradient so it can stack.
                let layers: Vec<String> = several
                    .iter()
                    .rev()
                    .map(|(index, paint)| match &paint.kind {
                        PaintKind::Solid { color } => {
                            let color = self.bound(
                                BoundProperty::FillColor { paint: *index },
                                css_color(*color, paint.opacity),
                            );
                            format!("linear-gradient(0deg, {color} 0%, {color} 100%)")
                        }
                        _ => paint_image(self.assets, paint),
                    })
                    .collect();
                self.declare("background", layers.join(", "));
            }
        }
    }

    fn write_border(&mut self) {
        let node = self.node;
        let Some((index, paint)) = node
            .strokes
            .iter()
            .enumerate()
            .find(|(_, paint)| paint.visible)
        else {
            return;
        };
        let color = match &paint.kind {
            PaintKind::Solid { color } => self.bound(
                BoundProperty::StrokeColor { paint: index },
                css_color(*color, paint.opacity),
            ),
            PaintKind::Gradient(gradient) => gradient.stops.first().map_or_else(
                || "currentColor".to_owned(),
                |stop| css_color(stop.color, paint.opacity),
            ),
            PaintKind::Image(_) => "currentColor".to_owned(),
        };
        let stroke = &node.stroke;
        let weight = self.bound(BoundProperty::StrokeWeight, px(stroke.weight));
        let style = if stroke.dashes.is_empty() {
            "solid"
        } else {
            "dashed"
        };
        match stroke.align {
            StrokeAlign::Inside => {
                if let Some(sides) = &stroke.side_weights {
                    self.declare("border-style", style);
                    self.declare("border-color", &color);
                    let widths = [sides.top, sides.right, sides.bottom, sides.left].map(px);
                    self.declare("border-width", shorthand(&widths));
                } else {
                    self.declare("border", format!("{weight} {style} {color}"));
                }
                self.declare("box-sizing", "border-box");
            }
            StrokeAlign::Center | StrokeAlign::Outside => {
                self.declare("outline", format!("{weight} {style} {color}"));
                let offset = if stroke.align == StrokeAlign::Center {
                    -stroke.weight / 2.0
                } else {
                    0.0
                };
                self.declare("outline-offset", px(offset));
            }
        }
    }

    fn write_effects(&mut self) {
        let is_text = self.node.kind == NodeKind::Text;
        let mut shadows = Vec::new();
        for (index, effect) in self.node.effects.iter().enumerate() {
            if !effect.is_visible() {
                continue;
            }
            match effect {
                Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => {
                    let inset = matches!(effect, Effect::InnerShadow(_));
                    let color = self.bound(
                        BoundProperty::EffectColor { effect: index },
                        css_color(shadow.color, 1.0),
                    );
                    let spread = if is_text {
                        String::new()
                    } else {
                        format!(" {}", px(shadow.spread))
                    };
                    shadows.push(format!(
                        "{}{} {} {}{spread} {color}",
                        if inset { "inset " } else { "" },
                        px(shadow.x),
                        px(shadow.y),
                        px(shadow.blur),
                    ));
                }
                Effect::LayerBlur(blur) => {
                    self.declare("filter", format!("blur({})", px(blur.radius / 2.0)));
                }
                Effect::BackgroundBlur(blur) => {
                    self.declare(
                        "backdrop-filter",
                        format!("blur({})", px(blur.radius / 2.0)),
                    );
                }
                // CSS has no declaration for these; they export as images.
                Effect::Noise(_) | Effect::Texture(_) | Effect::Glass(_) => {}
            }
        }
        if !shadows.is_empty() {
            let property = if is_text { "text-shadow" } else { "box-shadow" };
            self.declare(property, shadows.join(", "));
        }
    }

    fn write_text(&mut self) {
        let node = self.node;
        if let Some((index, paint)) = node
            .fills
            .iter()
            .enumerate()
            .find(|(_, paint)| paint.visible)
            && let PaintKind::Solid { color } = &paint.kind
        {
            let color = self.bound(
                BoundProperty::FillColor { paint: index },
                css_color(*color, paint.opacity),
            );
            self.declare("color", color);
        }
        let style = &node.text.style;
        self.declare("font-family", format!("\"{}\"", style.font_family));
        let size = self.bound(BoundProperty::FontSize, px(style.font_size));
        self.declare("font-size", size);
        self.declare("font-style", if style.italic { "italic" } else { "normal" });
        let weight = self.bound(BoundProperty::FontWeight, style.font_weight.to_string());
        self.declare("font-weight", weight);
        let line_height = match style.line_height {
            LineHeight::Auto => "normal".to_owned(),
            LineHeight::Px(value) => px(value),
            LineHeight::Percent(value) => format!("{}%", number(value)),
        };
        let line_height = self.bound(BoundProperty::LineHeight, line_height);
        self.declare("line-height", line_height);
        let spacing = match style.letter_spacing {
            LetterSpacing::Px(value) => px(value),
            LetterSpacing::Percent(value) => format!("{}em", number(value / 100.0)),
        };
        if spacing != "0px" && spacing != "0em" {
            let spacing = self.bound(BoundProperty::LetterSpacing, spacing);
            self.declare("letter-spacing", spacing);
        }
        let align = match node.text.align {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
            TextAlign::Justified => "justify",
        };
        self.declare("text-align", align);
        match style.case {
            TextCase::Original => {}
            TextCase::Upper => self.declare("text-transform", "uppercase"),
            TextCase::Lower => self.declare("text-transform", "lowercase"),
            TextCase::Title => self.declare("text-transform", "capitalize"),
            TextCase::SmallCaps => self.declare("font-variant-caps", "small-caps"),
            TextCase::AllSmallCaps => self.declare("font-variant-caps", "all-small-caps"),
        }
        match style.decoration {
            TextDecoration::None => {}
            TextDecoration::Underline => self.declare("text-decoration-line", "underline"),
            TextDecoration::Strikethrough => self.declare("text-decoration-line", "line-through"),
        }
    }
}

/// A CSS custom property name for a variable name: `Colors/Brand primary`
/// becomes `--colors-brand-primary`.
pub(crate) fn custom_property(name: &str) -> String {
    let mut property = String::from("--");
    let mut dash = false;
    for character in name.chars() {
        if character.is_alphanumeric() {
            if dash && property.len() > 2 {
                property.push('-');
            }
            dash = false;
            property.extend(character.to_lowercase());
        } else {
            dash = true;
        }
    }
    property
}

fn variable_value(value: &VariableValue) -> String {
    match value {
        VariableValue::Color(color) => css_color(*color, 1.0),
        VariableValue::Number(number_value) => number(*number_value),
        VariableValue::String(text) => format!("\"{}\"", text.replace('"', "\\\"")),
        VariableValue::Boolean(flag) => flag.to_string(),
        VariableValue::Alias(_) => String::new(),
    }
}

/// A number with at most two decimals and no trailing zeros.
pub(crate) fn number(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{rounded}")
}

pub(crate) fn px(value: f64) -> String {
    format!("{}px", number(value))
}

/// The shortest CSS form of four side values (top, right, bottom, left or
/// the four corners).
fn shorthand(values: &[String]) -> String {
    match values {
        [a, b, c, d] if a == b && b == c && c == d => a.clone(),
        [a, b, c, d] if a == c && b == d => format!("{a} {b}"),
        [a, b, c, d] => format!("{a} {b} {c} {d}"),
        other => other.join(" "),
    }
}

pub(crate) fn css_color(color: Color, opacity: f64) -> String {
    let alpha = f64::from(color.a) / 255.0 * opacity.clamp(0.0, 1.0);
    if alpha >= 0.999 {
        format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b)
    } else {
        format!(
            "rgba({}, {}, {}, {})",
            color.r,
            color.g,
            color.b,
            number(alpha)
        )
    }
}

/// A gradient or image paint as a CSS background layer.
fn paint_image(assets: &Assets, paint: &Paint) -> String {
    match &paint.kind {
        PaintKind::Solid { color } => css_color(*color, paint.opacity),
        PaintKind::Gradient(gradient) => {
            let stops: Vec<String> = gradient
                .stops
                .iter()
                .map(|stop| {
                    format!(
                        "{} {}%",
                        css_color(stop.color, paint.opacity),
                        number(stop.position * 100.0)
                    )
                })
                .collect();
            let stops = stops.join(", ");
            let [x0, y0] = gradient.start;
            let [x1, y1] = gradient.end;
            let center = format!("{}% {}%", number(x0 * 100.0), number(y0 * 100.0));
            // CSS angles start at the top and turn clockwise.
            let angle = (x1 - x0).atan2(-(y1 - y0)).to_degrees();
            match gradient.kind {
                GradientKind::Linear => {
                    format!("linear-gradient({}deg, {stops})", number(angle))
                }
                GradientKind::Angular => {
                    format!(
                        "conic-gradient(from {}deg at {center}, {stops})",
                        number(angle)
                    )
                }
                GradientKind::Radial | GradientKind::Diamond => {
                    let radius = (x1 - x0).hypot(y1 - y0) * 100.0;
                    format!(
                        "radial-gradient({}% {}% at {center}, {stops})",
                        number(radius),
                        number(radius * gradient.aspect),
                    )
                }
            }
        }
        PaintKind::Image(image) => {
            let size = match image.mode {
                misketch_core::ImageScaleMode::Fit => "contain",
                misketch_core::ImageScaleMode::Tile => "auto",
                _ => "cover",
            };
            let repeat = if image.mode == misketch_core::ImageScaleMode::Tile {
                "repeat"
            } else {
                "no-repeat"
            };
            let path = asset_path(assets, &image.asset);
            format!("url(\"{path}\") 50% / {size} {repeat}")
        }
    }
}

fn blend_mode(mode: BlendMode) -> Option<String> {
    let value = serde_json::to_value(mode).ok()?;
    let name = value.as_str()?;
    match name {
        "pass_through" | "normal" => None,
        other => Some(other.replace('_', "-")),
    }
}
