//! HTML and React for a layer and everything in it.
//!
//! Both are written from one tree of elements, each carrying the declarations
//! the handoff CSS shows, adjusted where a whole tree needs more than one
//! layer's CSS says: containing blocks, flex items that must not shrink, text
//! that must not wrap where it did not. Shapes CSS cannot draw become SVG
//! images. HTML keeps the declarations in a style sheet; React turns them
//! into Tailwind classes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::Range;
use std::path::PathBuf;

use base64::Engine;
use misketch_core::text::ListKind;
use misketch_core::{
    Assets, Document, ExportFormat, ExportSetting, LayoutMode, Node, NodeId, NodeKind, PaintKind,
    Sizing, StrokeAlign, TextAutoResize, TextData, TextDecoration, TextStyle, TextVerticalAlign,
};
use misketch_render::Renderer;
use serde::Serialize;

use crate::css::{self, css_color, number, px};

/// A layer tree as code, with what the code points at.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WebCode {
    /// The HTML document or the React component.
    pub code: String,
    /// Image files the code refers to, to be copied beside it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<CodeImage>,
    /// Each CSS custom property used, with its value.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, String>,
}

/// One image file code refers to.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CodeImage {
    /// Where the code expects it, relative to the code.
    pub path: String,
    /// The file in the project, if it is on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<PathBuf>,
    /// The image's hash in the project's assets.
    pub asset: String,
}

/// Which code to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebFormat {
    Html,
    React,
}

/// Writes layer `id` and its contents, or `None` if it does not exist.
pub(crate) fn write(
    document: &Document,
    assets: &Assets,
    renderer: &Renderer,
    id: NodeId,
    format: WebFormat,
) -> Option<WebCode> {
    let name = document.node(id)?.name.clone();
    let mut tree = Tree {
        document,
        assets,
        renderer,
        images: BTreeMap::new(),
        variables: BTreeMap::new(),
        notes: BTreeSet::new(),
    };
    let root = tree.element(id, None);
    let code = match format {
        WebFormat::Html => html(&name, root.as_ref(), &tree),
        WebFormat::React => react(&name, root.as_ref(), &tree),
    };
    Some(WebCode {
        code,
        images: tree.images.into_values().collect(),
        variables: tree.variables,
    })
}

/// A file name for the code of a layer named `name`.
pub(crate) fn file_name(name: &str, format: WebFormat) -> String {
    match format {
        WebFormat::Html => format!("{}.html", slug(name)),
        WebFormat::React => format!("{}.jsx", component_name(name)),
    }
}

type Style = Vec<(&'static str, String)>;

struct Element {
    tag: &'static str,
    name: String,
    style: Style,
    body: Body,
}

enum Body {
    Children(Vec<Element>),
    Text(Vec<Run>),
    /// A picture drawn by misketch, placed inside the element's box.
    Image {
        source: String,
        style: Style,
    },
}

/// Characters sharing one style.
struct Run {
    text: String,
    style: Style,
    link: Option<String>,
}

struct Tree<'a> {
    document: &'a Document,
    assets: &'a Assets,
    renderer: &'a Renderer,
    images: BTreeMap<String, CodeImage>,
    variables: BTreeMap<String, String>,
    /// Things the code cannot express.
    notes: BTreeSet<String>,
}

impl Tree<'_> {
    /// The element for layer `id`, whose parent is `parent` within the
    /// exported tree; `None` for layers that draw nothing.
    fn element(&mut self, id: NodeId, parent: Option<&Node>) -> Option<Element> {
        let document = self.document;
        let node = document.node(id)?;
        if !node.visible || node.kind == NodeKind::Slice {
            return None;
        }
        if node.mask.is_some() {
            self.notes
                .insert(format!("The mask \"{}\" is not applied.", node.name));
            return None;
        }
        let declarations = css::declarations(document, self.assets, id)?;
        self.variables.extend(declarations.variables);
        let mut style = declarations.list;
        for (property, value) in &mut style {
            if *property == "font-family" {
                value.push_str(", sans-serif");
            }
        }
        let flows = parent.is_some_and(|parent| {
            parent.layout.mode != LayoutMode::None && !node.layout_item.absolute
        });
        if parent.is_none() {
            remove(&mut style, &["position", "left", "top"]);
        }
        if flows && !style.iter().any(|(property, _)| *property == "flex") {
            style.push(("flex-shrink", "0".to_owned()));
        }
        if is_drawing(node) || is_icon(document, node) {
            return Some(self.drawing(node, parent, style));
        }
        self.note_images(node);
        if node.kind == NodeKind::Text {
            adjust_text(node, flows, &mut style);
            return Some(text_element(node, style));
        }
        if node.kind == NodeKind::Ellipse {
            style.push(("border-radius", "50%".to_owned()));
        }
        keep_stroke_out_of_layout(node, &mut style);
        if node.overflow.horizontal() || node.overflow.vertical() {
            set(&mut style, "overflow", "auto".to_owned());
        }
        if node.layout.mode != LayoutMode::None && node.layout_item.width == Sizing::Hug && !flows {
            style.push(("width", "fit-content".to_owned()));
        }
        let children: Vec<Element> = node
            .children()
            .iter()
            .filter_map(|child| self.element(*child, Some(node)))
            .collect();
        let anchors = children
            .iter()
            .any(|child| value(&child.style, "position") == Some("absolute"));
        if anchors && value(&style, "position").is_none() {
            style.push(("position", "relative".to_owned()));
        }
        Some(Element {
            tag: "div",
            name: node.name.clone(),
            style,
            body: Body::Children(children),
        })
    }

    /// A layer CSS cannot draw: a box where the layer is, holding misketch's
    /// own SVG of it, which already has its rotation, paints and effects.
    fn drawing(&mut self, node: &Node, parent: Option<&Node>, mut style: Style) -> Element {
        let id = node.id();
        let box_ = self.document.world_bounds(id);
        let drawn = self.document.render_bounds(id).unwrap_or(box_);
        let setting = ExportSetting {
            format: ExportFormat::Svg,
            ..ExportSetting::default()
        };
        let svg = self.renderer.export(self.document, id, &setting);
        style.retain(|(property, _)| {
            matches!(
                *property,
                "position" | "flex" | "align-self" | "flex-shrink"
            )
        });
        if value(&style, "position") == Some("absolute")
            && let Some(parent) = parent
        {
            let origin = self.document.world_bounds(parent.id()).origin();
            style.push(("left", px(box_.x0 - origin.x)));
            style.push(("top", px(box_.y0 - origin.y)));
        } else {
            style.push(("position", "relative".to_owned()));
        }
        style.push(("width", px(box_.width())));
        style.push(("height", px(box_.height())));
        let source = format!(
            "data:image/svg+xml;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(svg)
        );
        Element {
            tag: "div",
            name: node.name.clone(),
            style,
            body: Body::Image {
                source,
                style: vec![
                    ("position", "absolute".to_owned()),
                    ("left", px(drawn.x0 - box_.x0)),
                    ("top", px(drawn.y0 - box_.y0)),
                    ("width", px(drawn.width().ceil())),
                    ("height", px(drawn.height().ceil())),
                    ("max-width", "none".to_owned()),
                ],
            },
        }
    }

    fn note_images(&mut self, node: &Node) {
        if node.kind == NodeKind::Text {
            return;
        }
        for paint in node.fills.iter().filter(|paint| paint.visible) {
            if let PaintKind::Image(image) = &paint.kind {
                let path = css::asset_path(self.assets, &image.asset);
                self.images.insert(
                    path.clone(),
                    CodeImage {
                        path,
                        source: self.assets.path(&image.asset),
                        asset: image.asset.clone(),
                    },
                );
            }
        }
    }
}

/// Whether CSS boxes cannot draw `node`.
fn is_drawing(node: &Node) -> bool {
    match node.kind {
        NodeKind::Vector
        | NodeKind::Line
        | NodeKind::Polygon
        | NodeKind::Star
        | NodeKind::Boolean => true,
        NodeKind::Ellipse => node.arc.sweep.abs() < 360.0 || node.arc.inner_radius > 0.0,
        _ => false,
    }
}

/// Whether `node` only groups shapes CSS cannot draw, so that one picture
/// says more than a box per path.
fn is_icon(document: &Document, node: &Node) -> bool {
    matches!(node.kind, NodeKind::Frame | NodeKind::Group)
        && node.layout.mode == LayoutMode::None
        && !node.children().is_empty()
        && node.children().iter().all(|child| {
            document
                .node(*child)
                .is_some_and(|child| is_drawing(child) || is_icon(document, child))
        })
}

/// A browser's font metrics differ a little from misketch's, so text keeps
/// only the dimensions its layer holds fixed.
fn adjust_text(node: &Node, flows: bool, style: &mut Style) {
    let fills = flows && node.layout_item.width == Sizing::Fill;
    match node.text.auto_resize {
        TextAutoResize::WidthAndHeight if !fills => {
            remove(style, &["width", "height"]);
            style.push(("white-space", "pre".to_owned()));
        }
        TextAutoResize::Fixed => style.push(("white-space", "pre-wrap".to_owned())),
        _ => {
            remove(style, &["height"]);
            style.push(("white-space", "pre-wrap".to_owned()));
        }
    }
    match node.text.vertical_align {
        TextVerticalAlign::Top => {}
        TextVerticalAlign::Center => style.push(("align-content", "center".to_owned())),
        TextVerticalAlign::Bottom => style.push(("align-content", "end".to_owned())),
    }
}

/// An inside stroke is drawn over a frame in misketch; a CSS border would
/// push the content in, so it becomes an outline.
fn keep_stroke_out_of_layout(node: &Node, style: &mut Style) {
    if node.stroke.align != StrokeAlign::Inside
        || node.stroke.side_weights.is_some()
        || node.layout.strokes_included
    {
        return;
    }
    if let Some(index) = style.iter().position(|(property, _)| *property == "border") {
        let (_, border) = style.remove(index);
        style.push(("outline", border));
        style.push(("outline-offset", px(-node.stroke.weight)));
    }
}

/// A text layer as an element: a paragraph of runs, or a list with one item
/// per paragraph when every paragraph is an item of the same kind of list.
fn text_element(node: &Node, mut style: Style) -> Element {
    let text = &node.text;
    let paragraphs = text.paragraphs();
    let every = |kind: ListKind| {
        paragraphs
            .iter()
            .all(|paragraph| paragraph.list.is_some_and(|list| list.kind == kind))
    };
    let list = if every(ListKind::Bulleted) {
        Some(("ul", "disc"))
    } else if every(ListKind::Numbered) {
        Some(("ol", "decimal"))
    } else {
        None
    };
    let Some((tag, marker)) = list else {
        return Element {
            tag: "p",
            name: node.name.clone(),
            style,
            body: Body::Text(runs(text, 0..text.characters.len())),
        };
    };
    style.push(("list-style-position", "inside".to_owned()));
    style.push(("list-style-type", marker.to_owned()));
    let items = paragraphs
        .into_iter()
        .map(|paragraph| Element {
            tag: "li",
            name: "item".to_owned(),
            style: paragraph
                .list
                .filter(|list| list.level > 0)
                .map(|list| ("margin-left", px(f64::from(list.level) * 24.0)))
                .into_iter()
                .collect(),
            body: Body::Text(runs(text, paragraph.range)),
        })
        .collect();
    Element {
        tag,
        name: node.name.clone(),
        style,
        body: Body::Children(items),
    }
}

/// The characters in `range`, split where their style changes.
fn runs(text: &TextData, range: Range<usize>) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut at = range.start;
    let mut push = |from: usize, to: usize, style: Style, link: Option<String>| {
        if let Some(characters) = text
            .characters
            .get(from..to)
            .filter(|part| !part.is_empty())
        {
            runs.push(Run {
                text: characters.to_owned(),
                style,
                link,
            });
        }
    };
    for span in &text.spans {
        let start = span.start.clamp(at, range.end);
        let end = span.end.clamp(at, range.end);
        if start >= end {
            continue;
        }
        push(at, start, Vec::new(), None);
        let mut style = difference(&text.style, &span.style);
        if let Some(PaintKind::Solid { color }) = span
            .fills
            .as_ref()
            .and_then(|fills| fills.iter().find(|paint| paint.visible))
            .map(|paint| &paint.kind)
        {
            style.push(("color", css_color(*color, 1.0)));
        }
        push(start, end, style, span.link.clone());
        at = end;
    }
    push(at, range.end, Vec::new(), None);
    runs
}

/// What a span's style changes from the layer's.
fn difference(base: &TextStyle, span: &TextStyle) -> Style {
    let mut style = Vec::new();
    if span.font_family != base.font_family {
        style.push((
            "font-family",
            format!("\"{}\", sans-serif", span.font_family),
        ));
    }
    if span.font_size != base.font_size {
        style.push(("font-size", px(span.font_size)));
    }
    if span.font_weight != base.font_weight {
        style.push(("font-weight", span.font_weight.to_string()));
    }
    if span.italic != base.italic {
        let italic = if span.italic { "italic" } else { "normal" };
        style.push(("font-style", italic.to_owned()));
    }
    if span.decoration != base.decoration {
        let line = match span.decoration {
            TextDecoration::None => "none",
            TextDecoration::Underline => "underline",
            TextDecoration::Strikethrough => "line-through",
        };
        style.push(("text-decoration-line", line.to_owned()));
    }
    style
}

fn value<'a>(style: &'a Style, property: &str) -> Option<&'a str> {
    style
        .iter()
        .find(|(name, _)| *name == property)
        .map(|(_, value)| value.as_str())
}

fn set(style: &mut Style, property: &'static str, to: String) {
    remove(style, &[property]);
    style.push((property, to));
}

fn remove(style: &mut Style, properties: &[&str]) {
    style.retain(|(property, _)| !properties.contains(property));
}

/// Escapes text for HTML content and double-quoted attributes.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Only addresses that cannot run code become links.
fn safe_link(link: &str) -> Option<&str> {
    let lower = link.trim().to_lowercase();
    let scheme = lower.split(['/', '?', '#']).next().unwrap_or_default();
    let allowed = !scheme.contains(':')
        || ["http:", "https:", "mailto:", "tel:"]
            .iter()
            .any(|prefix| lower.starts_with(prefix));
    allowed.then(|| link.trim())
}

/// A CSS class name for a layer name.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 32 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    match slug.chars().next() {
        None => "layer".to_owned(),
        Some(first) if first.is_ascii_digit() => format!("layer-{slug}"),
        Some(_) => slug.to_owned(),
    }
}

/// A React component name for a layer name.
fn component_name(name: &str) -> String {
    slug(name)
        .split('-')
        .map(|word| {
            let mut characters = word.chars();
            characters.next().map_or_else(String::new, |first| {
                first.to_ascii_uppercase().to_string() + characters.as_str()
            })
        })
        .collect()
}

/// The class names of a style sheet: layers with the same name and the same
/// declarations share one.
#[derive(Default)]
struct Sheet {
    rules: Vec<(String, String)>,
}

impl Sheet {
    fn class(&mut self, name: &str, style: &Style) -> String {
        let body: String = style
            .iter()
            .map(|(property, value)| format!("      {property}: {value};\n"))
            .collect();
        let base = slug(name);
        let mut class = base.clone();
        let mut number = 2;
        loop {
            match self.rules.iter().find(|(known, _)| *known == class) {
                Some((_, known)) if *known == body => return class,
                Some(_) => {
                    class = format!("{base}-{number}");
                    number += 1;
                }
                None => break,
            }
        }
        self.rules.push((class.clone(), body));
        class
    }
}

fn html(name: &str, root: Option<&Element>, tree: &Tree) -> String {
    let mut sheet = Sheet::default();
    let mut body = String::new();
    if let Some(root) = root {
        html_element(root, &mut sheet, &mut body, 1);
    }
    let mut out = String::from("<!doctype html>\n<html lang=\"en\">\n<head>\n");
    out.push_str("  <meta charset=\"utf-8\">\n");
    out.push_str("  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    let _ = writeln!(out, "  <title>{}</title>", escape(name));
    for note in &tree.notes {
        let _ = writeln!(out, "  <!-- {} -->", note.replace("--", "- -"));
    }
    out.push_str("  <style>\n");
    if !tree.variables.is_empty() {
        out.push_str("    :root {\n");
        for (name, value) in &tree.variables {
            let _ = writeln!(out, "      {name}: {value};");
        }
        out.push_str("    }\n");
    }
    out.push_str("    * { box-sizing: border-box; margin: 0; padding: 0; }\n");
    out.push_str("    img { display: block; }\n");
    for (class, rules) in &sheet.rules {
        // `</style>` inside a value (a font name, say) must not end the sheet.
        let _ = write!(
            out,
            "    .{class} {{\n{}    }}\n",
            rules.replace("</", "<\\/")
        );
    }
    out.push_str("  </style>\n</head>\n<body>\n");
    out.push_str(&body);
    out.push_str("</body>\n</html>\n");
    out
}

fn html_element(element: &Element, sheet: &mut Sheet, out: &mut String, depth: usize) {
    let indent = "  ".repeat(depth);
    let tag = element.tag;
    let class = if element.style.is_empty() {
        String::new()
    } else {
        format!(" class=\"{}\"", sheet.class(&element.name, &element.style))
    };
    let _ = write!(out, "{indent}<{tag}{class}>");
    match &element.body {
        Body::Children(children) if children.is_empty() => {}
        Body::Children(children) => {
            out.push('\n');
            for child in children {
                html_element(child, sheet, out, depth + 1);
            }
            out.push_str(&indent);
        }
        // On one line: the white space inside is the text's own.
        Body::Text(runs) => {
            for run in runs {
                let text = escape(&run.text).replace('\n', "<br>");
                let class = if run.style.is_empty() {
                    String::new()
                } else {
                    format!(" class=\"{}\"", sheet.class("span", &run.style))
                };
                match run.link.as_deref().and_then(safe_link) {
                    Some(link) => {
                        let _ = write!(out, "<a href=\"{}\"{class}>{text}</a>", escape(link));
                    }
                    None if run.style.is_empty() => out.push_str(&text),
                    None => {
                        let _ = write!(out, "<span{class}>{text}</span>");
                    }
                }
            }
        }
        Body::Image { source, style } => {
            let class = sheet.class("drawing", style);
            let _ = write!(out, "<img class=\"{class}\" src=\"{source}\" alt=\"\">");
        }
    }
    let _ = writeln!(out, "</{tag}>");
}

fn react(name: &str, root: Option<&Element>, tree: &Tree) -> String {
    let component = component_name(name);
    let mut out = format!(
        "// {}: Tailwind CSS classes, written by misketch.\n",
        name.replace(['\n', '\r'], " ")
    );
    for note in &tree.notes {
        let _ = writeln!(out, "// {}", note.replace(['\n', '\r'], " "));
    }
    for (name, value) in &tree.variables {
        let _ = writeln!(out, "// {name}: {value}");
    }
    let _ = writeln!(out, "export default function {component}() {{");
    match root {
        Some(root) => {
            out.push_str("  return (\n");
            jsx_element(root, &mut out, 2);
            out.push_str("  );\n");
        }
        None => out.push_str("  return null;\n"),
    }
    out.push_str("}\n");
    out
}

fn jsx_element(element: &Element, out: &mut String, depth: usize) {
    let indent = "  ".repeat(depth);
    let tag = element.tag;
    let class = class_name(&element.style);
    match &element.body {
        Body::Children(children) if children.is_empty() => {
            let _ = writeln!(out, "{indent}<{tag}{class} />");
        }
        Body::Children(children) => {
            let _ = writeln!(out, "{indent}<{tag}{class}>");
            for child in children {
                jsx_element(child, out, depth + 1);
            }
            let _ = writeln!(out, "{indent}</{tag}>");
        }
        Body::Text(runs) => {
            let _ = write!(out, "{indent}<{tag}{class}>");
            for run in runs {
                // A string expression keeps every character as it is.
                let text = format!("{{{}}}", literal(&run.text));
                let class = class_name(&run.style);
                match run.link.as_deref().and_then(safe_link) {
                    Some(link) => {
                        let _ = write!(out, "<a href={{{}}}{class}>{text}</a>", literal(link));
                    }
                    None if run.style.is_empty() => out.push_str(&text),
                    None => {
                        let _ = write!(out, "<span{class}>{text}</span>");
                    }
                }
            }
            let _ = writeln!(out, "</{tag}>");
        }
        Body::Image { source, style } => {
            let _ = writeln!(out, "{indent}<{tag}{class}>");
            let _ = writeln!(
                out,
                "{indent}  <img{} src=\"{source}\" alt=\"\" />",
                class_name(style)
            );
            let _ = writeln!(out, "{indent}</{tag}>");
        }
    }
}

/// A JavaScript string literal.
fn literal(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

fn class_name(style: &Style) -> String {
    if style.is_empty() {
        return String::new();
    }
    let classes: Vec<String> = style
        .iter()
        .filter_map(|(property, value)| tailwind(property, value))
        .collect();
    format!(" className=\"{}\"", classes.join(" "))
}

/// The Tailwind class for a declaration: a named utility where one says the
/// same in every Tailwind version, an arbitrary value otherwise. `None`
/// when Tailwind's base styles already say it.
fn tailwind(property: &str, value: &str) -> Option<String> {
    let named = |class: &str| Some(class.to_owned());
    match (property, value) {
        ("box-sizing", _) | ("flex-direction", "row") | ("font-style", "normal") => None,
        ("display", "flex") => named("flex"),
        ("display", "none") => named("hidden"),
        ("flex-direction", "column") => named("flex-col"),
        ("flex-wrap", "wrap") => named("flex-wrap"),
        ("justify-content", _) => Some(format!(
            "justify-{}",
            match value {
                "center" => "center",
                "flex-end" => "end",
                "space-between" => "between",
                _ => "start",
            }
        )),
        ("align-items", _) => Some(format!("items-{}", value.trim_start_matches("flex-"))),
        ("align-self", "stretch") => named("self-stretch"),
        ("flex", "1 0 0") => named("grow shrink-0 basis-0"),
        ("flex-shrink", "0") => named("shrink-0"),
        ("position", _) => named(value),
        ("overflow", _) => Some(format!("overflow-{value}")),
        ("white-space", _) => Some(format!("whitespace-{value}")),
        ("text-align", _) => Some(format!("text-{value}")),
        ("font-style", "italic") => named("italic"),
        ("font-weight", "400") => named("font-normal"),
        ("font-weight", "500") => named("font-medium"),
        ("font-weight", "600") => named("font-semibold"),
        ("font-weight", "700") => named("font-bold"),
        ("text-transform", "uppercase" | "lowercase" | "capitalize") => named(value),
        ("text-decoration-line", "underline" | "line-through") => named(value),
        ("border-radius", "50%") => named("rounded-full"),
        ("width", "fit-content") => named("w-fit"),
        ("width", _) => Some(length("w", value)),
        ("height", _) => Some(length("h", value)),
        ("min-width", _) => Some(length("min-w", value)),
        ("min-height", _) => Some(length("min-h", value)),
        ("max-width", "none") => named("max-w-none"),
        ("max-width", _) => Some(length("max-w", value)),
        ("max-height", _) => Some(length("max-h", value)),
        ("left", _) => Some(length("left", value)),
        ("top", _) => Some(length("top", value)),
        ("margin-left", _) => Some(length("ml", value)),
        ("gap", _) => Some(length("gap", value)),
        ("row-gap", _) => Some(length("gap-y", value)),
        ("column-gap", _) => Some(length("gap-x", value)),
        ("padding", _) => Some(padding(value)),
        ("border-radius", _) if !value.contains(' ') => Some(arbitrary("rounded", value)),
        ("background", _) if is_color(value) => Some(arbitrary("bg", value)),
        // A variable in `text-[…]` could be a size or a color.
        ("color", _) if value.starts_with("var(") => {
            Some(format!("text-[color:{}]", escaped(value)))
        }
        ("color", _) => Some(arbitrary("text", value)),
        ("font-size", _) if value.starts_with("var(") => {
            Some(format!("text-[length:{}]", escaped(value)))
        }
        ("font-size", _) => Some(arbitrary("text", value)),
        ("line-height", _) => Some(arbitrary("leading", value)),
        ("letter-spacing", _) => Some(arbitrary("tracking", value)),
        ("opacity", _) => Some(arbitrary("opacity", value)),
        ("box-shadow", _) => Some(arbitrary("shadow", value)),
        _ => Some(format!("[{property}:{}]", escaped(value))),
    }
}

/// An arbitrary value as Tailwind reads it inside brackets: spaces are
/// written as underscores.
fn escaped(value: &str) -> String {
    value
        .replace('_', "\\_")
        .replace(", ", ",")
        .replace(' ', "_")
        .replace('"', "'")
}

fn arbitrary(utility: &str, value: &str) -> String {
    format!("{utility}-[{}]", escaped(value))
}

/// Whether a background value is one color.
fn is_color(value: &str) -> bool {
    value.starts_with('#')
        || value.starts_with("rgb")
        || (value.starts_with("var(") && !value.contains("gradient") && !value.contains("url("))
}

/// The step of Tailwind's spacing scale for a length, if every version of
/// Tailwind has it.
fn step(value: &str) -> Option<String> {
    const STEPS: &[f64] = &[
        0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0,
        14.0, 16.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 44.0, 48.0, 52.0, 56.0, 60.0, 64.0, 72.0,
        80.0, 96.0,
    ];
    let pixels: f64 = value.strip_suffix("px")?.parse().ok()?;
    let step = pixels / 4.0;
    STEPS.contains(&step).then(|| number(step))
}

fn length(utility: &str, value: &str) -> String {
    match step(value) {
        Some(step) => format!("{utility}-{step}"),
        None => arbitrary(utility, value),
    }
}

fn padding(value: &str) -> String {
    // `var(…)` holds spaces of its own, so it is not split into sides.
    if value.contains('(') {
        return format!("[padding:{}]", escaped(value));
    }
    match value.split(' ').collect::<Vec<_>>().as_slice() {
        [all] => length("p", all),
        [block, inline] => format!("{} {}", length("py", block), length("px", inline)),
        [top, right, bottom, left] => [
            length("pt", top),
            length("pr", right),
            length("pb", bottom),
            length("pl", left),
        ]
        .join(" "),
        _ => format!("[padding:{}]", escaped(value)),
    }
}
