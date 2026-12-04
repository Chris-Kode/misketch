//! A captured page → layers.
//!
//! `snapshot.js` has already asked the browser for every measurement, so this
//! module only builds nodes: boxes become frames, words become text, pictures
//! become image fills, and a frame whose children are evenly stacked gets
//! auto layout that puts them exactly where they were.

use std::collections::BTreeMap;

use base64::Engine;
use kurbo::{Point, Size};
use misketch_core::text::{self, LetterSpacing, LineHeight, TextAlign, TextData, TextStyle};
use misketch_core::{
    Assets, AutoLayout, Color, CrossAlign, Edit, Effect, Gradient, GradientKind, GradientStop,
    ImagePaint, ImageScaleMode, LayoutMode, Node, NodeId, NodeKind, Padding, Paint, PaintKind,
    Shadow, SideWeights, StrokeAlign, TextAutoResize, TextCase, TextDecoration,
};
use serde::Deserialize;

use crate::{ImportError, import_svg};

/// How far apart two measurements may be and still count as the same.
const SNAP: f64 = 1.0;

/// Adds the page in `captured` (the result of [`crate::capture_page`]) under
/// `parent` as a frame the size of the page, placed at the parent's origin,
/// and returns the frame's id.
///
/// Boxes become frames named after their elements, with their backgrounds,
/// gradients, borders, corner radii, shadows and clipping; text stays
/// editable text; images are stored in `assets`; inline SVG becomes vector
/// layers. Frames whose children are evenly stacked get auto layout. Wrapper
/// elements that draw nothing are left out.
///
/// # Errors
///
/// Fails if `captured` is not a captured page or `parent` does not exist.
pub fn import_page(
    edit: &mut Edit<'_>,
    assets: &Assets,
    captured: &str,
    parent: NodeId,
) -> Result<NodeId, ImportError> {
    let page: Page = serde_json::from_str(captured)
        .map_err(|error| ImportError::InvalidPage(error.to_string()))?;
    let mut frame = Node::new(NodeKind::Frame);
    frame.name = if page.title.trim().is_empty() {
        page.url.clone()
    } else {
        page.title.trim().chars().take(80).collect()
    };
    frame.size = Size::new(page.width.max(1.0), page.height.max(1.0));
    frame.clips_content = true;
    frame.fills = vec![Paint::solid(page.background.unwrap_or(Color::WHITE))];
    let frame = edit
        .append(frame, parent)
        .ok_or(ImportError::MissingParent)?;

    let mut builder = Builder {
        edit,
        assets,
        images: &page.images,
    };
    for element in &page.elements {
        builder.add(element, frame, Point::ORIGIN);
    }
    Ok(frame)
}

#[derive(Deserialize)]
struct Page {
    url: String,
    title: String,
    width: f64,
    height: f64,
    background: Option<Color>,
    elements: Vec<Element>,
    /// Image files by their address, base64-encoded.
    #[serde(default)]
    images: BTreeMap<String, String>,
}

/// One element, in page coordinates.
#[derive(Deserialize)]
struct Element {
    name: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    #[serde(default)]
    fill: Option<Color>,
    #[serde(default)]
    gradient: Option<PageGradient>,
    #[serde(default)]
    image: Option<PageImage>,
    #[serde(default)]
    border: Option<Border>,
    #[serde(default)]
    radius: Option<[f64; 4]>,
    #[serde(default)]
    shadows: Vec<PageShadow>,
    #[serde(default = "opaque")]
    opacity: f64,
    #[serde(default)]
    clip: bool,
    #[serde(default)]
    svg: Option<String>,
    #[serde(default)]
    text: Option<PageText>,
    #[serde(default)]
    children: Vec<Element>,
}

fn opaque() -> f64 {
    1.0
}

#[derive(Deserialize)]
struct PageGradient {
    radial: bool,
    /// CSS degrees: 0 points up, clockwise.
    angle: f64,
    stops: Vec<(f64, Color)>,
}

#[derive(Deserialize)]
struct PageImage {
    source: String,
    fit: String,
}

#[derive(Deserialize)]
struct Border {
    /// Top, right, bottom, left.
    widths: [f64; 4],
    color: Color,
}

#[derive(Deserialize)]
struct PageShadow {
    x: f64,
    y: f64,
    blur: f64,
    spread: f64,
    color: Color,
    inset: bool,
}

#[derive(Deserialize)]
struct PageText {
    characters: String,
    lines: u32,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    family: String,
    size: f64,
    weight: u16,
    italic: bool,
    color: Option<Color>,
    line_height: Option<f64>,
    letter_spacing: f64,
    align: String,
    underline: bool,
    strikethrough: bool,
    transform: String,
}

impl Element {
    /// Whether the element draws anything of its own box.
    fn has_box(&self) -> bool {
        self.fill.is_some()
            || self.gradient.is_some()
            || self.image.is_some()
            || self.border.is_some()
            || !self.shadows.is_empty()
            || self.opacity < 1.0
    }
}

struct Builder<'a, 'b> {
    edit: &'a mut Edit<'b>,
    assets: &'a Assets,
    images: &'a BTreeMap<String, String>,
}

impl Builder<'_, '_> {
    /// Adds `element` to `parent`, whose top left corner is at `origin` on
    /// the page.
    fn add(&mut self, element: &Element, parent: NodeId, origin: Point) {
        let position = Point::new(
            (element.x - origin.x).round(),
            (element.y - origin.y).round(),
        );
        if let Some(svg) = &element.svg {
            self.add_drawing(element, svg, parent, position);
            return;
        }
        // An SVG file shown as a picture becomes vector layers too.
        if let Some(svg) = element
            .image
            .as_ref()
            .filter(|_| element.children.is_empty() && element.text.is_none())
            .and_then(|image| self.svg_at(&image.source))
        {
            self.add_drawing(element, &svg, parent, position);
            return;
        }
        if !element.has_box() && element.children.is_empty() {
            if let Some(text) = &element.text {
                self.add_text(text, parent, origin);
            }
            return;
        }
        // A wrapper that draws nothing only adds depth.
        if !element.has_box()
            && !element.clip
            && element.text.is_none()
            && element.children.len() == 1
        {
            self.add(&element.children[0], parent, origin);
            return;
        }
        let leaf = element.children.is_empty() && element.text.is_none();
        let mut node = Node::new(if leaf {
            NodeKind::Rectangle
        } else {
            NodeKind::Frame
        });
        node.name = element.name.clone();
        node.set_position(position);
        node.size = Size::new(element.w.round().max(1.0), element.h.round().max(1.0));
        self.paint_box(element, &mut node);
        let Some(id) = self.edit.append(node, parent) else {
            return;
        };
        let inner = Point::new(element.x, element.y);
        if let Some(text) = &element.text {
            self.add_text(text, id, inner);
        }
        for child in &element.children {
            self.add(child, id, inner);
        }
        self.stack(id);
    }

    fn paint_box(&self, element: &Element, node: &mut Node) {
        if let Some(fill) = element.fill {
            node.fills.push(Paint::solid(fill));
        } else if node.kind == NodeKind::Frame {
            node.fills.clear();
        }
        if let Some(gradient) = &element.gradient {
            node.fills.push(gradient_paint(gradient));
        }
        if let Some(image) = &element.image
            && let Some(asset) = self.store(&image.source)
        {
            let mode = if image.fit == "contain" {
                ImageScaleMode::Fit
            } else {
                ImageScaleMode::Fill
            };
            node.fills.push(Paint::from(PaintKind::Image(ImagePaint {
                asset,
                mode,
                transform: None,
                scale: 1.0,
                quarter_turns: 0,
                filters: Default::default(),
            })));
        }
        if let Some(border) = &element.border {
            let [top, right, bottom, left] = border.widths;
            node.strokes = vec![Paint::solid(border.color)];
            node.stroke.align = StrokeAlign::Inside;
            node.stroke.weight = border.widths.into_iter().fold(0.0, f64::max);
            if border.widths.iter().any(|width| *width != top) {
                node.stroke.side_weights = Some(SideWeights {
                    top,
                    right,
                    bottom,
                    left,
                });
            }
        }
        if let Some(radius) = element.radius {
            node.corner_radii = radius.map(|radius| radius.max(0.0).round());
        }
        node.effects = element.shadows.iter().map(shadow_effect).collect();
        node.opacity = element.opacity.clamp(0.0, 1.0);
        node.clips_content = node.kind == NodeKind::Frame && element.clip;
    }

    fn add_drawing(&mut self, element: &Element, svg: &str, parent: NodeId, position: Point) {
        // A drawing the SVG reader cannot read is left out rather than
        // failing the whole page.
        let Ok(id) = import_svg(self.edit, self.assets, svg, parent) else {
            return;
        };
        // A file has its own size; the page shows it at the element's.
        if let Some(size) = self.edit.node(id).map(|node| node.size) {
            let factor = (element.w / size.width).min(element.h / size.height);
            if factor.is_finite() && (factor - 1.0).abs() > 0.01 {
                self.edit.scale(id, factor, Point::ORIGIN);
            }
        }
        let name = element.name.clone();
        let opacity = element.opacity.clamp(0.0, 1.0);
        self.edit.update(id, |node| {
            node.name = name;
            node.opacity = opacity;
            node.set_position(position);
        });
    }

    fn add_text(&mut self, text: &PageText, parent: NodeId, origin: Point) {
        let data = text_data(text);
        let mut node = Node::new(NodeKind::Text);
        node.name = data
            .characters
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(40)
            .collect();
        node.fills = vec![Paint::solid(text.color.unwrap_or(Color::BLACK))];
        let (mut x, mut y) = (text.x - origin.x, text.y - origin.y);
        let size = if text.lines <= 1 {
            text::layout(&data, Size::ZERO).size
        } else {
            let wrapped = Size::new(text.w.ceil(), text.h);
            Size::new(wrapped.width, text::layout(&data, wrapped).size.height)
        };
        // The browser measured the letters, not the line boxes around them,
        // and with its own fonts: center on what it measured, and keep the
        // edge the alignment anchors.
        y += (text.h - size.height) / 2.0;
        x += match data.align {
            TextAlign::Center => (text.w - size.width) / 2.0,
            TextAlign::Right => text.w - size.width,
            _ => 0.0,
        };
        node.set_position(Point::new(x.round(), y.round()));
        node.size = size;
        node.text = data;
        self.edit.append(node, parent);
    }

    /// The file at `source`; `None` if the browser could not give it.
    fn file(&self, source: &str) -> Option<Vec<u8>> {
        let data = match source.strip_prefix("data:") {
            Some(inline) => {
                let (kind, data) = inline.split_once(',')?;
                if !kind.ends_with(";base64") {
                    return Some(percent_decoded(data));
                }
                data
            }
            None => self.images.get(source)?,
        };
        base64::engine::general_purpose::STANDARD.decode(data).ok()
    }

    /// The text of the SVG document at `source`, if that is what it is.
    fn svg_at(&self, source: &str) -> Option<String> {
        let text = String::from_utf8(self.file(source)?).ok()?;
        let start = text.trim_start_matches('\u{feff}').trim_start();
        ["<svg", "<?xml", "<!--"]
            .iter()
            .any(|opening| start.starts_with(opening))
            .then_some(text)
    }

    /// The hash of the image at `source`, stored in the project.
    fn store(&self, source: &str) -> Option<String> {
        let bytes = self.file(source)?;
        // Only the formats image fills can draw.
        let raster = [b"\x89PNG".as_slice(), b"\xFF\xD8", b"GIF8", b"RIFF", b"BM"]
            .iter()
            .any(|signature| bytes.starts_with(signature));
        raster.then(|| self.assets.insert(&bytes))
    }

    /// Gives frame `id` auto layout when that puts every child where it
    /// already is.
    fn stack(&mut self, id: NodeId) {
        let Some(frame) = self.edit.node(id) else {
            return;
        };
        let size = frame.size;
        let boxes: Vec<(Point, Size)> = self
            .edit
            .children(id)
            .iter()
            .filter_map(|child| self.edit.node(*child))
            .map(|child| (child.position(), child.size))
            .collect();
        let found = [LayoutMode::Vertical, LayoutMode::Horizontal]
            .into_iter()
            .find_map(|mode| stacking(mode, size, &boxes));
        if let Some(layout) = found {
            self.edit.update(id, |node| node.layout = layout);
        }
    }
}

/// The auto layout along `mode` that places children where `boxes` are
/// inside a frame of `size`, if there is one.
fn stacking(mode: LayoutMode, size: Size, boxes: &[(Point, Size)]) -> Option<AutoLayout> {
    if boxes.len() < 2 {
        return None;
    }
    let vertical = mode == LayoutMode::Vertical;
    // Each box as (start, length) along the stack and across it.
    let along = |(position, size): &(Point, Size)| {
        if vertical {
            (position.y, size.height)
        } else {
            (position.x, size.width)
        }
    };
    let across = |(position, size): &(Point, Size)| {
        if vertical {
            (position.x, size.width)
        } else {
            (position.y, size.height)
        }
    };
    let (main, cross) = if vertical {
        (size.height, size.width)
    } else {
        (size.width, size.height)
    };

    let gaps: Vec<f64> = boxes
        .windows(2)
        .map(|pair| {
            let (start, length) = along(&pair[0]);
            along(&pair[1]).0 - start - length
        })
        .collect();
    let gap = (gaps.iter().sum::<f64>() / gaps.len() as f64).round();
    if gap < 0.0 || gaps.iter().any(|each| (each - gap).abs() > SNAP) {
        return None;
    }
    let start = along(boxes.first()?).0;
    let last = along(boxes.last()?);
    let end = main - last.0 - last.1;
    if start < -SNAP || end < -SNAP {
        return None;
    }

    let spans: Vec<(f64, f64)> = boxes.iter().map(across).collect();
    let same = |of: fn(&(f64, f64)) -> f64| {
        spans
            .iter()
            .all(|span| (of(span) - of(&spans[0])).abs() <= SNAP)
    };
    let first = spans.iter().map(|span| span.0).fold(f64::MAX, f64::min);
    let furthest = spans
        .iter()
        .map(|span| span.0 + span.1)
        .fold(f64::MIN, f64::max);
    let (cross_align, before, after) = if same(|span| span.0) {
        (CrossAlign::Min, first, (cross - furthest).max(0.0))
    } else if same(|span| span.0 + span.1 / 2.0)
        && (spans[0].0 + spans[0].1 / 2.0 - cross / 2.0).abs() <= SNAP
    {
        (CrossAlign::Center, first.max(0.0), first.max(0.0))
    } else if same(|span| span.0 + span.1) {
        (CrossAlign::Max, first.max(0.0), cross - furthest)
    } else {
        return None;
    };
    if before < -SNAP || after < -SNAP {
        return None;
    }

    let [start, mut end, mut before, mut after] =
        [start, end, before, after].map(|value| value.max(0.0).round());
    // The frame keeps its size, so padding on the far side only has to not get
    // in the way: no wider than the near side's reads as intended.
    end = end.min(start);
    match cross_align {
        CrossAlign::Max => before = before.min(after),
        _ => after = after.min(before),
    }
    let padding = if vertical {
        Padding {
            top: start,
            right: after,
            bottom: end,
            left: before,
        }
    } else {
        Padding {
            top: before,
            right: end,
            bottom: after,
            left: start,
        }
    };
    Some(AutoLayout {
        mode,
        gap,
        padding,
        cross_align,
        ..AutoLayout::default()
    })
}

/// A data address's text with its `%XX` escapes read.
fn percent_decoded(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let escaped = (byte == b'%')
            .then(|| after.get(..2))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        match escaped {
            Some(decoded) => {
                bytes.push(decoded);
                rest = &after[2..];
            }
            None => {
                bytes.push(byte);
                rest = after;
            }
        }
    }
    bytes
}

fn text_data(text: &PageText) -> TextData {
    // The browser's names for "whatever the system uses" name no font.
    let generic = [
        "system-ui",
        "-apple-system",
        "blinkmacsystemfont",
        "ui-sans-serif",
        "sans-serif",
    ]
    .contains(&text.family.to_lowercase().as_str());
    let family = if generic {
        TextStyle::default().font_family
    } else {
        text.family.clone()
    };
    TextData {
        characters: text.characters.clone(),
        style: TextStyle {
            font_family: family,
            font_weight: text.weight.clamp(1, 1000),
            italic: text.italic,
            font_size: text.size.max(1.0),
            line_height: text.line_height.map_or(LineHeight::Auto, LineHeight::Px),
            letter_spacing: LetterSpacing::Px(text.letter_spacing),
            decoration: if text.underline {
                TextDecoration::Underline
            } else if text.strikethrough {
                TextDecoration::Strikethrough
            } else {
                TextDecoration::None
            },
            case: match text.transform.as_str() {
                "uppercase" => TextCase::Upper,
                "lowercase" => TextCase::Lower,
                "capitalize" => TextCase::Title,
                _ => TextCase::Original,
            },
            ..TextStyle::default()
        },
        auto_resize: if text.lines <= 1 {
            TextAutoResize::WidthAndHeight
        } else {
            TextAutoResize::Height
        },
        align: match text.align.as_str() {
            "center" => TextAlign::Center,
            "right" | "end" => TextAlign::Right,
            "justify" => TextAlign::Justified,
            _ => TextAlign::Left,
        },
        ..TextData::default()
    }
}

fn gradient_paint(gradient: &PageGradient) -> Paint {
    let stops = gradient
        .stops
        .iter()
        .map(|(position, color)| GradientStop {
            position: position.clamp(0.0, 1.0),
            color: *color,
        })
        .collect();
    let (kind, start, end) = if gradient.radial {
        (GradientKind::Radial, [0.5, 0.5], [1.0, 0.5])
    } else {
        // The ramp runs through the center of the unit square, long enough to
        // reach the corners it points at.
        let radians = gradient.angle.to_radians();
        let (x, y) = (radians.sin(), -radians.cos());
        let half = (x.abs() + y.abs()) / 2.0;
        (
            GradientKind::Linear,
            [0.5 - x * half, 0.5 - y * half],
            [0.5 + x * half, 0.5 + y * half],
        )
    };
    Paint::from(PaintKind::Gradient(Gradient {
        kind,
        stops,
        start,
        end,
        aspect: 1.0,
    }))
}

fn shadow_effect(shadow: &PageShadow) -> Effect {
    let drawn = Shadow {
        color: shadow.color,
        x: shadow.x,
        y: shadow.y,
        blur: shadow.blur.max(0.0),
        spread: shadow.spread,
        visible: true,
        blend_mode: Default::default(),
        show_behind: false,
    };
    if shadow.inset {
        Effect::InnerShadow(drawn)
    } else {
        Effect::DropShadow(drawn)
    }
}
