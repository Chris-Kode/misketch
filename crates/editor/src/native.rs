//! SwiftUI and Jetpack Compose code for a layer and everything in it.
//!
//! Both are written from one description of the layer tree ([`Element`]):
//! auto layout becomes stacks, other containers place their children by
//! offset, and each element carries its size, fill, corners, stroke, shadow
//! and opacity. Anything a language cannot say exactly is left out (with a
//! comment where it matters), never approximated into something wrong.

use std::fmt::Write as _;

use kurbo::Point;
use misketch_core::{
    Color, CrossAlign, Document, Effect, GradientKind, LayoutMode, LetterSpacing, LineHeight, Node,
    NodeId, NodeKind, Paint, PaintKind, PrimaryAlign, Sizing, StrokeAlign, TextAlign, TextCase,
    TextDecoration,
};

/// The SwiftUI view for layer `id` and its contents, or `None` if it does
/// not exist.
pub(crate) fn swiftui(document: &Document, id: NodeId) -> Option<String> {
    let element = Element::build(document, id, None)?;
    let mut out = Writer::default();
    out.line(0, &format!("// {}", element.name));
    swift::element(&element, &mut out, 0);
    Some(out.text)
}

/// The Jetpack Compose code for layer `id` and its contents, or `None` if
/// it does not exist.
pub(crate) fn compose(document: &Document, id: NodeId) -> Option<String> {
    let element = Element::build(document, id, None)?;
    let mut out = Writer::default();
    out.line(0, &format!("// {}", element.name));
    kotlin::element(&element, &mut out, 0, Scope::Free);
    Some(out.text)
}

#[derive(Default)]
struct Writer {
    text: String,
}

impl Writer {
    fn line(&mut self, indent: usize, line: &str) {
        let _ = writeln!(self.text, "{}{line}", "    ".repeat(indent));
    }
}

/// One layer as the code generators see it.
struct Element {
    name: String,
    content: Content,
    width: Extent,
    height: Extent,
    /// Where the element sits in a parent without auto layout.
    offset: Option<Point>,
    padding: [f64; 4],
    fill: Option<Fill>,
    radii: [f64; 4],
    stroke: Option<(Rgba, f64)>,
    shadow: Option<Shadow>,
    opacity: f64,
    clip: bool,
    /// Things the code cannot express, written as comments.
    notes: Vec<String>,
}

enum Content {
    Stack {
        vertical: bool,
        wrap: bool,
        spacing: f64,
        cross_spacing: f64,
        primary: PrimaryAlign,
        cross: CrossAlign,
        children: Vec<Element>,
    },
    Layers(Vec<Element>),
    Text(TextLook),
    Rectangle,
    Ellipse,
    /// A vector, image or other layer best exported as an asset.
    Asset,
}

/// How big an element is along one axis.
#[derive(Clone, Copy, PartialEq)]
enum Extent {
    Fixed(f64),
    /// Fills its auto layout parent along this axis.
    Fill,
    /// Fits its content.
    Hug,
}

#[derive(Clone, Copy)]
struct Rgba {
    color: Color,
    alpha: f64,
}

enum Fill {
    Solid(Rgba),
    Linear {
        stops: Vec<(f64, Rgba)>,
        start: [f64; 2],
        end: [f64; 2],
    },
}

struct Shadow {
    color: Rgba,
    x: f64,
    y: f64,
    blur: f64,
}

struct TextLook {
    text: String,
    family: String,
    size: f64,
    weight: u16,
    italic: bool,
    color: Option<Rgba>,
    line_height: Option<f64>,
    letter_spacing: f64,
    align: TextAlign,
    case: TextCase,
    decoration: TextDecoration,
}

impl Element {
    /// The element for layer `id`; `parent_flow` is the parent's auto layout
    /// direction when the layer takes part in it.
    fn build(document: &Document, id: NodeId, parent_flow: Option<LayoutMode>) -> Option<Self> {
        let node = document.node(id)?;
        let mut notes = Vec::new();
        let extent = |sizing: Sizing, size: f64, hugs: bool| match sizing {
            Sizing::Fill if parent_flow.is_some() => Extent::Fill,
            Sizing::Hug if hugs => Extent::Hug,
            _ => Extent::Fixed(size),
        };
        let hugs = node.layout.mode != LayoutMode::None || node.kind == NodeKind::Text;
        let visible_children = || {
            document
                .children(id)
                .iter()
                .copied()
                .filter(|child| document.node(*child).is_some_and(|child| child.visible))
        };
        let content = match node.kind {
            NodeKind::Text => Content::Text(text_look(node)),
            NodeKind::Rectangle => Content::Rectangle,
            NodeKind::Ellipse if node.arc.sweep.abs() >= 360.0 && node.arc.inner_radius == 0.0 => {
                Content::Ellipse
            }
            kind if kind.is_container() && kind != NodeKind::Boolean => {
                if node.layout.mode != LayoutMode::None {
                    let mut children = Vec::new();
                    for child in visible_children() {
                        let item = document.node(child)?;
                        if item.layout_item.absolute {
                            notes.push(format!(
                                "\"{}\" is placed absolutely inside the stack: add it as an overlay.",
                                item.name
                            ));
                            continue;
                        }
                        children.extend(Element::build(document, child, Some(node.layout.mode)));
                    }
                    Content::Stack {
                        vertical: node.layout.mode == LayoutMode::Vertical,
                        wrap: node.layout.wrap,
                        spacing: node.layout.gap,
                        cross_spacing: node.layout.cross_gap,
                        primary: node.layout.primary_align,
                        cross: node.layout.cross_align,
                        children,
                    }
                } else {
                    let origin = document.world_transform(id).inverse();
                    let children = visible_children()
                        .filter_map(|child| {
                            let mut element = Element::build(document, child, None)?;
                            let bounds = origin.transform_rect_bbox(document.world_bounds(child));
                            element.offset = Some(bounds.origin());
                            Some(element)
                        })
                        .collect();
                    Content::Layers(children)
                }
            }
            _ => Content::Asset,
        };
        if matches!(content, Content::Asset) {
            notes.push(format!(
                "\"{}\" is a {}: export it as an asset (layer.svg) and show it here.",
                node.name,
                node.kind.label().to_lowercase()
            ));
        }
        if node.rotation().abs() > 0.005 {
            notes.push(format!("Rotated {}°.", round(node.rotation())));
        }
        let padding = node.layout.padding;
        // Text colors its glyphs; an asset brings its own look.
        let painted = !matches!(content, Content::Text(_) | Content::Asset);
        Some(Self {
            name: node.name.clone(),
            width: extent(node.layout_item.width, node.size.width, hugs),
            height: extent(node.layout_item.height, node.size.height, hugs),
            offset: None,
            padding: if node.layout.mode != LayoutMode::None {
                [padding.top, padding.right, padding.bottom, padding.left]
            } else {
                [0.0; 4]
            },
            fill: painted.then(|| fill(&node.fills, &mut notes)).flatten(),
            radii: if matches!(content, Content::Ellipse | Content::Asset) {
                [0.0; 4]
            } else {
                node.corner_radii
            },
            stroke: painted.then(|| stroke(node, &mut notes)).flatten(),
            shadow: shadow(&node.effects, &mut notes),
            opacity: node.opacity,
            clip: node.clips_content && node.kind.is_container(),
            notes,
            content,
        })
    }

    fn uniform_radius(&self) -> Option<f64> {
        let [a, b, c, d] = self.radii;
        (a == b && b == c && c == d).then_some(a)
    }
}

fn text_look(node: &Node) -> TextLook {
    let style = &node.text.style;
    let color = node
        .fills
        .iter()
        .filter(|paint| paint.visible)
        .collect::<Vec<_>>();
    let color = match color.as_slice() {
        [paint] => match &paint.kind {
            PaintKind::Solid { color } => Some(Rgba {
                color: *color,
                alpha: f64::from(color.a) / 255.0 * paint.opacity,
            }),
            _ => None,
        },
        _ => None,
    };
    TextLook {
        text: node.text.characters.clone(),
        family: style.font_family.clone(),
        size: style.font_size,
        weight: style.font_weight,
        italic: style.italic,
        color,
        line_height: match style.line_height {
            LineHeight::Auto => None,
            LineHeight::Px(value) => Some(value),
            LineHeight::Percent(value) => Some(style.font_size * value / 100.0),
        },
        letter_spacing: match style.letter_spacing {
            LetterSpacing::Px(value) => value,
            LetterSpacing::Percent(value) => style.font_size * value / 100.0,
        },
        align: node.text.align,
        case: style.case,
        decoration: style.decoration,
    }
}

/// The one visible fill, when it is a solid color or a linear gradient.
fn fill(paints: &[Paint], notes: &mut Vec<String>) -> Option<Fill> {
    let visible: Vec<&Paint> = paints.iter().filter(|paint| paint.visible).collect();
    match visible.as_slice() {
        [] => None,
        [paint] => match &paint.kind {
            PaintKind::Solid { color } => Some(Fill::Solid(Rgba {
                color: *color,
                alpha: f64::from(color.a) / 255.0 * paint.opacity,
            })),
            PaintKind::Gradient(gradient) if gradient.kind == GradientKind::Linear => {
                Some(Fill::Linear {
                    stops: gradient
                        .stops
                        .iter()
                        .map(|stop| {
                            let alpha = f64::from(stop.color.a) / 255.0 * paint.opacity;
                            (
                                stop.position,
                                Rgba {
                                    color: stop.color,
                                    alpha,
                                },
                            )
                        })
                        .collect(),
                    start: gradient.start,
                    end: gradient.end,
                })
            }
            _ => {
                notes.push("The fill is an image or a non-linear gradient: add it by hand.".into());
                None
            }
        },
        _ => {
            notes.push(format!(
                "{} fills are stacked: combine them by hand.",
                visible.len()
            ));
            None
        }
    }
}

/// The stroke, when it is one solid paint inside the box (other alignments
/// change the layer's outer size and are noted instead).
fn stroke(node: &Node, notes: &mut Vec<String>) -> Option<(Rgba, f64)> {
    let visible: Vec<&Paint> = node.strokes.iter().filter(|paint| paint.visible).collect();
    let [paint] = visible.as_slice() else {
        if !visible.is_empty() {
            notes.push("Several strokes: add them by hand.".into());
        }
        return None;
    };
    let PaintKind::Solid { color } = &paint.kind else {
        notes.push("The stroke is not a solid color: add it by hand.".into());
        return None;
    };
    if node.stroke.side_weights.is_some() || !node.stroke.dashes.is_empty() {
        notes.push("The stroke has per-side weights or dashes: add it by hand.".into());
        return None;
    }
    if node.stroke.align != StrokeAlign::Inside && node.kind != NodeKind::Text {
        notes.push(format!(
            "The stroke is drawn {} the edge; the code draws it inside.",
            if node.stroke.align == StrokeAlign::Center {
                "centered on"
            } else {
                "outside"
            }
        ));
    }
    Some((
        Rgba {
            color: *color,
            alpha: f64::from(color.a) / 255.0 * paint.opacity,
        },
        node.stroke.weight,
    ))
}

/// The drop shadow, when there is exactly one and it has no spread.
fn shadow(effects: &[Effect], notes: &mut Vec<String>) -> Option<Shadow> {
    let visible: Vec<&Effect> = effects
        .iter()
        .filter(|effect| effect.is_visible())
        .collect();
    match visible.as_slice() {
        [] => None,
        [Effect::DropShadow(shadow)] if shadow.spread == 0.0 => Some(Shadow {
            color: Rgba {
                color: shadow.color,
                alpha: f64::from(shadow.color.a) / 255.0,
            },
            x: shadow.x,
            y: shadow.y,
            blur: shadow.blur,
        }),
        _ => {
            notes.push(
                "Effects other than one drop shadow without spread: add them by hand.".into(),
            );
            None
        }
    }
}

/// A number with at most two decimals, as code writes it.
fn round(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{rounded}")
}

/// SwiftUI.
mod swift {
    use super::*;

    pub(super) fn element(element: &Element, out: &mut Writer, indent: usize) {
        for note in &element.notes {
            out.line(indent, &format!("// {note}"));
        }
        match &element.content {
            Content::Stack {
                vertical,
                wrap,
                spacing,
                primary,
                cross,
                children,
                ..
            } => {
                if *wrap {
                    out.line(indent, "// Wraps onto more lines: SwiftUI stacks do not wrap; use a custom Layout.");
                }
                let alignment = match (vertical, cross) {
                    (true, CrossAlign::Min) => ".leading",
                    (true, CrossAlign::Max) => ".trailing",
                    (false, CrossAlign::Min) => ".top",
                    (false, CrossAlign::Max) => ".bottom",
                    (false, CrossAlign::Baseline) => ".firstTextBaseline",
                    _ => ".center",
                };
                let stack = if *vertical { "VStack" } else { "HStack" };
                // Spacers only matter when the stack is larger than its items.
                let fixed = if *vertical {
                    element.height != Extent::Hug
                } else {
                    element.width != Extent::Hug
                };
                let spacing = if *primary == PrimaryAlign::SpaceBetween {
                    "0".to_owned()
                } else {
                    round(*spacing)
                };
                out.line(
                    indent,
                    &format!("{stack}(alignment: {alignment}, spacing: {spacing}) {{"),
                );
                let spacer = |out: &mut Writer| out.line(indent + 1, "Spacer(minLength: 0)");
                if fixed && matches!(primary, PrimaryAlign::Center | PrimaryAlign::Max) {
                    spacer(out);
                }
                for (index, child) in children.iter().enumerate() {
                    if index > 0 && fixed && *primary == PrimaryAlign::SpaceBetween {
                        spacer(out);
                    }
                    self::element(child, out, indent + 1);
                }
                if fixed && *primary == PrimaryAlign::Center {
                    spacer(out);
                }
                out.line(indent, "}");
            }
            Content::Layers(children) => {
                out.line(indent, "ZStack(alignment: .topLeading) {");
                for child in children {
                    self::element(child, out, indent + 1);
                }
                out.line(indent, "}");
            }
            Content::Text(text) => {
                out.line(indent, &format!("Text({})", string(&text.text)));
                text_modifiers(text, out, indent + 1);
            }
            Content::Rectangle | Content::Ellipse => {
                let shape = if matches!(element.content, Content::Ellipse) {
                    "Ellipse()".to_owned()
                } else {
                    shape(element)
                };
                out.line(indent, &shape);
                if let Some(fill) = &element.fill {
                    out.line(indent + 1, &format!(".fill({})", paint(fill)));
                }
            }
            Content::Asset => out.line(indent, "Color.clear"),
        }
        modifiers(element, out, indent + 1);
    }

    fn text_modifiers(text: &TextLook, out: &mut Writer, indent: usize) {
        out.line(
            indent,
            &format!(
                ".font(.custom({}, size: {}))",
                string(&text.family),
                round(text.size)
            ),
        );
        out.line(indent, &format!(".fontWeight({})", weight(text.weight)));
        if text.italic {
            out.line(indent, ".italic()");
        }
        if let Some(color) = text.color {
            out.line(indent, &format!(".foregroundStyle({})", self::color(color)));
        }
        if let Some(line_height) = text.line_height
            && line_height > text.size * 1.2
        {
            // SwiftUI adds this space between lines on top of the font's own
            // line height, which is about 1.2 times its size.
            out.line(
                indent,
                &format!(".lineSpacing({})", round(line_height - text.size * 1.2)),
            );
        }
        if text.letter_spacing != 0.0 {
            out.line(indent, &format!(".kerning({})", round(text.letter_spacing)));
        }
        let align = match text.align {
            TextAlign::Center => Some(".center"),
            TextAlign::Right => Some(".trailing"),
            _ => None,
        };
        if let Some(align) = align {
            out.line(indent, &format!(".multilineTextAlignment({align})"));
        }
        match text.case {
            TextCase::Upper => out.line(indent, ".textCase(.uppercase)"),
            TextCase::Lower => out.line(indent, ".textCase(.lowercase)"),
            _ => {}
        }
        match text.decoration {
            TextDecoration::Underline => out.line(indent, ".underline()"),
            TextDecoration::Strikethrough => out.line(indent, ".strikethrough()"),
            TextDecoration::None => {}
        }
    }

    fn modifiers(element: &Element, out: &mut Writer, indent: usize) {
        let [top, right, bottom, left] = element.padding;
        if element.padding.iter().any(|side| *side != 0.0) {
            out.line(
                indent,
                &format!(
                    ".padding(EdgeInsets(top: {}, leading: {}, bottom: {}, trailing: {}))",
                    round(top),
                    round(left),
                    round(bottom),
                    round(right)
                ),
            );
        }
        let mut frame = Vec::new();
        match element.width {
            Extent::Fixed(width) => frame.push(format!("width: {}", round(width))),
            Extent::Fill => frame.push("maxWidth: .infinity".to_owned()),
            Extent::Hug => {}
        }
        match element.height {
            Extent::Fixed(height) => frame.push(format!("height: {}", round(height))),
            Extent::Fill => frame.push("maxHeight: .infinity".to_owned()),
            Extent::Hug => {}
        }
        if matches!(element.content, Content::Text(_)) && !frame.is_empty() {
            frame.push("alignment: .topLeading".to_owned());
        }
        if !frame.is_empty() {
            out.line(indent, &format!(".frame({})", frame.join(", ")));
        }
        let is_shape = matches!(element.content, Content::Rectangle | Content::Ellipse);
        if !is_shape && let Some(fill) = &element.fill {
            out.line(
                indent,
                &format!(".background({}, in: {})", paint(fill), shape(element)),
            );
        }
        let rounded = element.radii.iter().any(|radius| *radius > 0.0);
        if element.clip || (rounded && matches!(element.content, Content::Asset)) {
            out.line(indent, &format!(".clipShape({})", shape(element)));
        }
        if let Some((color, weight)) = element.stroke {
            let outline = if matches!(element.content, Content::Ellipse) {
                "Ellipse()".to_owned()
            } else {
                shape(element)
            };
            out.line(
                indent,
                &format!(
                    ".overlay({outline}.strokeBorder({}, lineWidth: {}))",
                    self::color(color),
                    round(weight)
                ),
            );
        }
        if let Some(shadow) = &element.shadow {
            out.line(
                indent,
                &format!(
                    ".shadow(color: {}, radius: {}, x: {}, y: {})",
                    color(shadow.color),
                    round(shadow.blur / 2.0),
                    round(shadow.x),
                    round(shadow.y)
                ),
            );
        }
        if element.opacity < 1.0 {
            out.line(indent, &format!(".opacity({})", round(element.opacity)));
        }
        if let Some(offset) = element.offset
            && (offset.x != 0.0 || offset.y != 0.0)
        {
            out.line(
                indent,
                &format!(".offset(x: {}, y: {})", round(offset.x), round(offset.y)),
            );
        }
    }

    fn shape(element: &Element) -> String {
        match element.uniform_radius() {
            Some(radius) if radius > 0.0 => {
                format!("RoundedRectangle(cornerRadius: {})", round(radius))
            }
            Some(_) => "Rectangle()".to_owned(),
            None => {
                let [top_left, top_right, bottom_right, bottom_left] = element.radii;
                format!(
                    "UnevenRoundedRectangle(topLeadingRadius: {}, bottomLeadingRadius: {}, bottomTrailingRadius: {}, topTrailingRadius: {})",
                    round(top_left),
                    round(bottom_left),
                    round(bottom_right),
                    round(top_right)
                )
            }
        }
    }

    fn paint(fill: &Fill) -> String {
        match fill {
            Fill::Solid(color) => self::color(*color),
            Fill::Linear { stops, start, end } => {
                let stops: Vec<String> = stops
                    .iter()
                    .map(|(position, color)| {
                        format!(
                            ".init(color: {}, location: {})",
                            self::color(*color),
                            round(*position)
                        )
                    })
                    .collect();
                format!(
                    "LinearGradient(stops: [{}], startPoint: UnitPoint(x: {}, y: {}), endPoint: UnitPoint(x: {}, y: {}))",
                    stops.join(", "),
                    round(start[0]),
                    round(start[1]),
                    round(end[0]),
                    round(end[1])
                )
            }
        }
    }

    fn color(rgba: Rgba) -> String {
        let channel = |value: u8| (f64::from(value) / 255.0 * 1000.0).round() / 1000.0;
        let Rgba { color, alpha } = rgba;
        let base = format!(
            "red: {}, green: {}, blue: {}",
            channel(color.r),
            channel(color.g),
            channel(color.b)
        );
        if alpha < 0.999 {
            format!("Color({base}, opacity: {})", round(alpha))
        } else {
            format!("Color({base})")
        }
    }

    fn weight(weight: u16) -> &'static str {
        match weight {
            0..=149 => ".ultraLight",
            150..=249 => ".thin",
            250..=349 => ".light",
            350..=449 => ".regular",
            450..=549 => ".medium",
            550..=649 => ".semibold",
            650..=749 => ".bold",
            750..=849 => ".heavy",
            _ => ".black",
        }
    }

    fn string(text: &str) -> String {
        let escaped = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        format!("\"{escaped}\"")
    }
}

/// Which layout scope a Compose element is written in, for modifiers only
/// that scope has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Free,
    Row,
    Column,
}

/// Jetpack Compose.
mod kotlin {
    use super::*;

    pub(super) fn element(element: &Element, out: &mut Writer, indent: usize, scope: Scope) {
        for note in &element.notes {
            out.line(indent, &format!("// {note}"));
        }
        if let Some(shadow) = &element.shadow {
            out.line(
                indent,
                &format!(
                    "// Drop shadow {} x {} y {} blur {}: Compose shadows are elevation-based; add it by hand.",
                    color(shadow.color),
                    round(shadow.x),
                    round(shadow.y),
                    round(shadow.blur)
                ),
            );
        }
        let modifier = modifier(element, scope);
        match &element.content {
            Content::Stack {
                vertical,
                wrap,
                spacing,
                cross_spacing,
                primary,
                cross,
                children,
            } => {
                let main = |alignment: &str| match primary {
                    PrimaryAlign::SpaceBetween => "Arrangement.SpaceBetween".to_owned(),
                    _ => format!("Arrangement.spacedBy({}.dp, {alignment})", round(*spacing)),
                };
                let (name, arrangement, alignment, child_scope) = if *vertical {
                    let along = match primary {
                        PrimaryAlign::Center => "Alignment.CenterVertically",
                        PrimaryAlign::Max => "Alignment.Bottom",
                        _ => "Alignment.Top",
                    };
                    let across = match cross {
                        CrossAlign::Center => "Alignment.CenterHorizontally",
                        CrossAlign::Max => "Alignment.End",
                        _ => "Alignment.Start",
                    };
                    (
                        if *wrap { "FlowColumn" } else { "Column" },
                        format!("verticalArrangement = {}", main(along)),
                        format!("horizontalAlignment = {across}"),
                        Scope::Column,
                    )
                } else {
                    let along = match primary {
                        PrimaryAlign::Center => "Alignment.CenterHorizontally",
                        PrimaryAlign::Max => "Alignment.End",
                        _ => "Alignment.Start",
                    };
                    let across = match cross {
                        CrossAlign::Center => "Alignment.CenterVertically",
                        CrossAlign::Max => "Alignment.Bottom",
                        _ => "Alignment.Top",
                    };
                    (
                        if *wrap { "FlowRow" } else { "Row" },
                        format!("horizontalArrangement = {}", main(along)),
                        format!("verticalAlignment = {across}"),
                        Scope::Row,
                    )
                };
                if *cross == CrossAlign::Baseline && !*vertical {
                    out.line(indent, "// Items align on their text baselines: add Modifier.alignByBaseline() to them.");
                }
                out.line(indent, &format!("{name}("));
                write_modifier_argument(&modifier, out, indent + 1);
                out.line(indent + 1, &format!("{arrangement},"));
                if *wrap {
                    let cross_arrangement = if *vertical {
                        "horizontalArrangement"
                    } else {
                        "verticalArrangement"
                    };
                    out.line(
                        indent + 1,
                        &format!(
                            "{cross_arrangement} = Arrangement.spacedBy({}.dp),",
                            round(*cross_spacing)
                        ),
                    );
                } else {
                    out.line(indent + 1, &format!("{alignment},"));
                }
                out.line(indent, ") {");
                for child in children {
                    self::element(child, out, indent + 1, child_scope);
                }
                out.line(indent, "}");
            }
            Content::Layers(children) => {
                out.line(indent, "Box(");
                write_modifier_argument(&modifier, out, indent + 1);
                out.line(indent, ") {");
                for child in children {
                    self::element(child, out, indent + 1, Scope::Free);
                }
                out.line(indent, "}");
            }
            Content::Text(text) => {
                out.line(indent, "Text(");
                out.line(
                    indent + 1,
                    &format!("text = {},", string(&text.text, text.case)),
                );
                if modifier.len() > 1 {
                    write_modifier_argument(&modifier, out, indent + 1);
                }
                if let Some(color) = text.color {
                    out.line(indent + 1, &format!("color = {},", self::color(color)));
                }
                out.line(indent + 1, &format!("fontSize = {}.sp,", round(text.size)));
                out.line(
                    indent + 1,
                    &format!("fontWeight = FontWeight.W{},", weight(text.weight)),
                );
                if text.italic {
                    out.line(indent + 1, "fontStyle = FontStyle.Italic,");
                }
                out.line(
                    indent + 1,
                    &format!(
                        "// Font family: {} (add it to your font resources)",
                        text.family
                    ),
                );
                if let Some(line_height) = text.line_height {
                    out.line(
                        indent + 1,
                        &format!("lineHeight = {}.sp,", round(line_height)),
                    );
                }
                if text.letter_spacing != 0.0 {
                    out.line(
                        indent + 1,
                        &format!("letterSpacing = {}.sp,", round(text.letter_spacing)),
                    );
                }
                let align = match text.align {
                    TextAlign::Left => "TextAlign.Start",
                    TextAlign::Center => "TextAlign.Center",
                    TextAlign::Right => "TextAlign.End",
                    TextAlign::Justified => "TextAlign.Justify",
                };
                out.line(indent + 1, &format!("textAlign = {align},"));
                match text.decoration {
                    TextDecoration::Underline => {
                        out.line(indent + 1, "textDecoration = TextDecoration.Underline,")
                    }
                    TextDecoration::Strikethrough => {
                        out.line(indent + 1, "textDecoration = TextDecoration.LineThrough,")
                    }
                    TextDecoration::None => {}
                }
                out.line(indent, ")");
            }
            Content::Ellipse => {
                out.line(indent, &format!("Canvas({}) {{", modifier.join("")));
                match &element.fill {
                    Some(Fill::Solid(color)) => out.line(
                        indent + 1,
                        &format!("drawOval(color = {})", self::color(*color)),
                    ),
                    Some(fill) => match brush(fill) {
                        Some(brush) => out.line(indent + 1, &format!("drawOval(brush = {brush})")),
                        None => out.line(indent + 1, "// A diagonal gradient: add it by hand."),
                    },
                    None => {}
                }
                out.line(indent, "}");
            }
            Content::Rectangle | Content::Asset => {
                out.line(indent, &format!("Box({})", modifier.join("")));
            }
        }
    }

    fn write_modifier_argument(modifier: &[String], out: &mut Writer, indent: usize) {
        if modifier.len() <= 1 {
            out.line(indent, &format!("modifier = {},", modifier.join("")));
            return;
        }
        out.line(indent, &format!("modifier = {}", modifier[0]));
        let last = modifier.len() - 1;
        for (index, part) in modifier.iter().enumerate().skip(1) {
            let comma = if index == last { "," } else { "" };
            out.line(indent + 1, &format!("{part}{comma}"));
        }
    }

    /// The modifier chain, one call per entry after `Modifier`.
    fn modifier(element: &Element, scope: Scope) -> Vec<String> {
        let mut parts = vec!["Modifier".to_owned()];
        if let Some(offset) = element.offset
            && (offset.x != 0.0 || offset.y != 0.0)
        {
            parts.push(format!(
                ".offset(x = {}.dp, y = {}.dp)",
                round(offset.x),
                round(offset.y)
            ));
        }
        match (element.width, scope) {
            (Extent::Fixed(width), _) => parts.push(format!(".width({}.dp)", round(width))),
            (Extent::Fill, Scope::Row) => parts.push(".weight(1f)".to_owned()),
            (Extent::Fill, _) => parts.push(".fillMaxWidth()".to_owned()),
            (Extent::Hug, _) => {}
        }
        match (element.height, scope) {
            (Extent::Fixed(height), _) => parts.push(format!(".height({}.dp)", round(height))),
            (Extent::Fill, Scope::Column) => parts.push(".weight(1f)".to_owned()),
            (Extent::Fill, _) => parts.push(".fillMaxHeight()".to_owned()),
            (Extent::Hug, _) => {}
        }
        if element.opacity < 1.0 {
            parts.push(format!(".alpha({}f)", round(element.opacity)));
        }
        let shape = shape(element);
        if element.clip {
            parts.push(format!(".clip({shape})"));
        }
        if !matches!(element.content, Content::Ellipse) {
            match &element.fill {
                Some(Fill::Solid(color)) => {
                    parts.push(format!(".background({}, {shape})", self::color(*color)))
                }
                Some(fill) => {
                    if let Some(brush) = brush(fill) {
                        parts.push(format!(".background({brush}, {shape})"));
                    }
                }
                None => {}
            }
        }
        if let Some((color, weight)) = element.stroke {
            parts.push(format!(
                ".border({}.dp, {}, {shape})",
                round(weight),
                self::color(color)
            ));
        }
        let [top, right, bottom, left] = element.padding;
        if element.padding.iter().any(|side| *side != 0.0) {
            parts.push(format!(
                ".padding(start = {}.dp, top = {}.dp, end = {}.dp, bottom = {}.dp)",
                round(left),
                round(top),
                round(right),
                round(bottom)
            ));
        }
        parts
    }

    fn shape(element: &Element) -> String {
        if matches!(element.content, Content::Ellipse) {
            return "CircleShape".to_owned();
        }
        match element.uniform_radius() {
            Some(radius) if radius > 0.0 => format!("RoundedCornerShape({}.dp)", round(radius)),
            Some(_) => "RectangleShape".to_owned(),
            None => {
                let [top_left, top_right, bottom_right, bottom_left] = element.radii;
                format!(
                    "RoundedCornerShape(topStart = {}.dp, topEnd = {}.dp, bottomEnd = {}.dp, bottomStart = {}.dp)",
                    round(top_left),
                    round(top_right),
                    round(bottom_right),
                    round(bottom_left)
                )
            }
        }
    }

    /// A brush for a linear gradient that runs straight across or down;
    /// other angles need pixel sizes Compose code does not have here.
    fn brush(fill: &Fill) -> Option<String> {
        let Fill::Linear { stops, start, end } = fill else {
            return None;
        };
        let stops: Vec<String> = stops
            .iter()
            .map(|(position, color)| format!("{}f to {}", round(*position), self::color(*color)))
            .collect();
        let stops = stops.join(", ");
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        if close(start[1], end[1]) && close(start[0], 0.0) && close(end[0], 1.0) {
            Some(format!("Brush.horizontalGradient({stops})"))
        } else if close(start[0], end[0]) && close(start[1], 0.0) && close(end[1], 1.0) {
            Some(format!("Brush.verticalGradient({stops})"))
        } else {
            None
        }
    }

    fn color(rgba: Rgba) -> String {
        let alpha = (rgba.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        let Color { r, g, b, .. } = rgba.color;
        format!("Color(0x{alpha:02X}{r:02X}{g:02X}{b:02X})")
    }

    fn weight(weight: u16) -> u16 {
        (weight.clamp(100, 900) + 50) / 100 * 100
    }

    fn string(text: &str, case: TextCase) -> String {
        let text = match case {
            TextCase::Upper => text.to_uppercase(),
            TextCase::Lower => text.to_lowercase(),
            _ => text.to_owned(),
        };
        let escaped = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('\n', "\\n");
        format!("\"{escaped}\"")
    }
}
