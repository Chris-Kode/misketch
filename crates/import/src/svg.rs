//! SVG → layers.
//!
//! `usvg` does the hard part of SVG (CSS, `use`, units, shapes to paths); this
//! module maps its simplified tree onto misketch nodes, keeping groups, names,
//! paints and strokes editable.

use std::sync::{Arc, LazyLock};

use kurbo::{Affine, BezPath, Point, Rect, Shape, Size, Vec2};
use misketch_core::text::{self, LetterSpacing, TextAlign, TextData, TextStyle};
use misketch_core::{
    Assets, BlendMode, Color, Edit, FillRule, Gradient, GradientKind, GradientStop, ImagePaint,
    ImageScaleMode, MaskKind, Node, NodeId, NodeKind, Paint, PaintKind, StrokeCap, StrokeJoin,
    VectorPath,
};
use usvg::tiny_skia_path::PathSegment;

use crate::ImportError;

/// Adds the drawing in `svg` under `parent` as a frame the size of the SVG,
/// placed at the parent's origin, and returns the frame's id.
///
/// Groups, paths, images and text become layers named after their SVG ids.
/// Fills, strokes, gradients, opacity, blend modes, clip paths and masks are
/// kept. Patterns and filters have no equivalent yet and are dropped. Images
/// embedded in the SVG are stored in `assets`; images it only links to are
/// left out.
///
/// # Errors
///
/// Fails if `svg` is not valid SVG or `parent` does not exist.
pub fn import_svg(
    edit: &mut Edit<'_>,
    assets: &Assets,
    svg: &str,
    parent: NodeId,
) -> Result<NodeId, ImportError> {
    let mut options = usvg::Options::default();
    // usvg would read a linked path from this machine, and an SVG may come
    // from anyone: it must not pull the person's files into the design.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    if svg.contains("<text") {
        options.fontdb = SYSTEM_FONTS.clone();
    }
    let tree = usvg::Tree::from_str(svg, &options)
        .map_err(|error| ImportError::InvalidSvg(error.to_string()))?;

    let mut frame = Node::new(NodeKind::Frame);
    frame.name = "SVG".to_owned();
    frame.size = Size::new(
        f64::from(tree.size().width()),
        f64::from(tree.size().height()),
    );
    frame.clips_content = true;
    let frame = edit
        .append(frame, parent)
        .ok_or(ImportError::MissingParent)?;

    let mut importer = Importer { edit, assets };
    importer.add_children(tree.root(), frame, Vec2::ZERO);
    Ok(frame)
}

/// usvg drops text it cannot measure, so it needs fonts even though the text
/// is imported as editable text layers rather than outlines. Loading the
/// system fonts takes a moment, so it happens once, on the first SVG that
/// contains text.
static SYSTEM_FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_system_fonts();
    Arc::new(fonts)
});

struct Importer<'a, 'b> {
    edit: &'a mut Edit<'b>,
    assets: &'a Assets,
}

impl Importer<'_, '_> {
    /// Adds the children of `group` under `parent`, whose local origin sits
    /// at `origin` in the group's coordinates.
    fn add_children(&mut self, group: &usvg::Group, parent: NodeId, origin: Vec2) {
        for child in group.children() {
            match child {
                usvg::Node::Group(group) => self.add_group(group, parent, origin),
                usvg::Node::Path(path) => self.add_path(path, parent, origin),
                usvg::Node::Image(image) => self.add_image(image, parent, origin),
                usvg::Node::Text(text) => self.add_text(text, parent, origin),
            }
        }
    }

    fn add_group(&mut self, group: &usvg::Group, parent: NodeId, origin: Vec2) {
        let Some(bounds) = content_bounds(group) else {
            return;
        };
        let mut node = Node::new(NodeKind::Group);
        name_after(&mut node, group.id());
        node.transform = Affine::translate(-origin)
            * affine(group.transform())
            * Affine::translate(bounds.origin().to_vec2());
        node.size = bounds.size();
        node.opacity = fraction(group.opacity().get());
        node.blend_mode = blend_mode(group.blend_mode());
        let Some(id) = self.edit.append(node, parent) else {
            return;
        };
        let origin = bounds.origin().to_vec2();

        // A mask layer hides the siblings above it, so clips and masks go in
        // first.
        if let Some(clip) = group.clip_path() {
            self.add_clip(clip, id, origin);
        }
        if let Some(mask) = group.mask() {
            self.add_mask(mask, id, origin);
        }
        self.add_children(group, id, origin);
    }

    fn add_clip(&mut self, clip: &usvg::ClipPath, parent: NodeId, origin: Vec2) {
        let mut outline = BezPath::new();
        collect_outlines(clip.root(), affine(clip.transform()), &mut outline);
        let mut node = vector_node(&outline, FillRule::NonZero, origin);
        node.name = "Clip".to_owned();
        node.fills = vec![Paint::solid(Color::BLACK)];
        node.mask = Some(MaskKind::Vector);
        self.edit.append(node, parent);
    }

    fn add_mask(&mut self, mask: &usvg::Mask, parent: NodeId, origin: Vec2) {
        let before = self.edit.children(parent).len();
        self.add_group(mask.root(), parent, origin);
        let Some(&added) = self.edit.children(parent).get(before) else {
            return;
        };
        let kind = match mask.kind() {
            usvg::MaskType::Luminance => MaskKind::Luminance,
            usvg::MaskType::Alpha => MaskKind::Alpha,
        };
        self.edit.update(added, |node| {
            node.name = "Mask".to_owned();
            node.mask = Some(kind);
        });
    }

    fn add_path(&mut self, path: &usvg::Path, parent: NodeId, origin: Vec2) {
        let outline = bez_path(path.data());
        let bounds = outline.bounding_box();
        let fill_rule = match path.fill().map(usvg::Fill::rule) {
            Some(usvg::FillRule::EvenOdd) => FillRule::EvenOdd,
            _ => FillRule::NonZero,
        };
        let mut node = vector_node(&outline, fill_rule, origin);
        name_after(&mut node, path.id());
        node.visible = path.is_visible();
        if let Some(fill) = path.fill() {
            node.fills
                .extend(paint(fill.paint(), fill.opacity().get(), bounds));
        }
        if let Some(stroke) = path.stroke() {
            node.strokes
                .extend(paint(stroke.paint(), stroke.opacity().get(), bounds));
            node.stroke.weight = f64::from(stroke.width().get());
            node.stroke.miter_limit = f64::from(stroke.miterlimit().get());
            node.stroke.cap = match stroke.linecap() {
                usvg::LineCap::Butt => StrokeCap::Butt,
                usvg::LineCap::Round => StrokeCap::Round,
                usvg::LineCap::Square => StrokeCap::Square,
            };
            node.stroke.join = match stroke.linejoin() {
                usvg::LineJoin::Bevel => StrokeJoin::Bevel,
                usvg::LineJoin::Round => StrokeJoin::Round,
                _ => StrokeJoin::Miter,
            };
            node.stroke.dashes = stroke
                .dasharray()
                .unwrap_or_default()
                .iter()
                .map(|dash| f64::from(*dash))
                .collect();
        }
        self.edit.append(node, parent);
    }

    fn add_image(&mut self, image: &usvg::Image, parent: NodeId, origin: Vec2) {
        let bytes = match image.kind() {
            usvg::ImageKind::JPEG(bytes)
            | usvg::ImageKind::PNG(bytes)
            | usvg::ImageKind::GIF(bytes)
            | usvg::ImageKind::WEBP(bytes) => bytes,
            // Nested SVG documents are rare; skipped until someone needs them.
            usvg::ImageKind::SVG(_) => return,
        };
        let mut node = Node::new(NodeKind::Rectangle);
        name_after(&mut node, image.id());
        if image.id().is_empty() {
            node.name = "Image".to_owned();
        }
        node.visible = image.is_visible();
        node.transform = Affine::translate(-origin);
        node.size = Size::new(
            f64::from(image.size().width()),
            f64::from(image.size().height()),
        );
        node.fills = vec![Paint::from(PaintKind::Image(ImagePaint {
            asset: self.assets.insert(bytes),
            mode: ImageScaleMode::Fill,
            transform: None,
            scale: 1.0,
            quarter_turns: 0,
            filters: Default::default(),
        }))];
        self.edit.append(node, parent);
    }

    fn add_text(&mut self, svg_text: &usvg::Text, parent: NodeId, origin: Vec2) {
        for chunk in svg_text.chunks() {
            let Some(span) = chunk.spans().first() else {
                continue;
            };
            let font_size = f64::from(span.font_size().get());
            let family = span
                .font()
                .families()
                .iter()
                .find_map(|family| match family {
                    usvg::FontFamily::Named(name) => Some(name.clone()),
                    _ => None,
                });
            let data = TextData {
                characters: chunk.text().to_owned(),
                style: TextStyle {
                    font_family: family.unwrap_or_else(|| TextStyle::default().font_family),
                    font_weight: span.font().weight(),
                    italic: span.font().style() != usvg::FontStyle::Normal,
                    font_size,
                    letter_spacing: LetterSpacing::Px(f64::from(span.letter_spacing())),
                    ..TextStyle::default()
                },
                align: match chunk.anchor() {
                    usvg::TextAnchor::Start => TextAlign::Left,
                    usvg::TextAnchor::Middle => TextAlign::Center,
                    usvg::TextAnchor::End => TextAlign::Right,
                },
                ..TextData::default()
            };

            // SVG positions text by its baseline and anchor; a text layer is
            // positioned by the top-left corner of its box.
            let layout = text::layout(&data, Size::ZERO);
            let baseline = layout
                .lines
                .first()
                .map_or(font_size * FALLBACK_ASCENT, |line| line.baseline);
            let anchor_shift = match data.align {
                TextAlign::Center => layout.size.width / 2.0,
                TextAlign::Right => layout.size.width,
                _ => 0.0,
            };
            let anchor = Point::new(
                f64::from(chunk.x().unwrap_or(0.0)),
                f64::from(chunk.y().unwrap_or(0.0)),
            );

            let mut node = Node::new(NodeKind::Text);
            node.name = chunk.text().chars().take(40).collect();
            node.transform =
                Affine::translate(anchor.to_vec2() - origin - Vec2::new(anchor_shift, baseline));
            node.size = layout.size;
            if let Some(fill) = span.fill() {
                let bounds = Rect::from_origin_size(Point::ORIGIN, layout.size);
                node.fills
                    .extend(paint(fill.paint(), fill.opacity().get(), bounds));
            }
            node.text = data;
            self.edit.append(node, parent);
        }
    }
}

/// Where the baseline of the first line sits below the top of a text box, as
/// a fraction of the font size, when the real font metrics are not available.
const FALLBACK_ASCENT: f64 = 0.97;

/// A vector node holding `outline`, positioned under a parent whose local
/// origin sits at `origin` in the outline's coordinates.
fn vector_node(outline: &BezPath, fill_rule: FillRule, origin: Vec2) -> Node {
    let bounds = outline.bounding_box();
    let mut local = outline.clone();
    local.apply_affine(Affine::translate(-bounds.origin().to_vec2()));
    let mut node = Node::new(NodeKind::Vector);
    node.transform = Affine::translate(bounds.origin().to_vec2() - origin);
    node.size = bounds.size();
    node.vector.paths = vec![VectorPath {
        data: local.to_svg(),
        fill_rule,
    }];
    node
}

fn name_after(node: &mut Node, id: &str) {
    if !id.is_empty() {
        node.name = id.to_owned();
    }
}

/// The bounds of everything in `group`, in the group's own coordinates.
/// `None` if the group draws nothing.
fn content_bounds(group: &usvg::Group) -> Option<Rect> {
    group
        .children()
        .iter()
        .filter_map(|child| match child {
            usvg::Node::Group(child) => {
                Some(affine(child.transform()).transform_rect_bbox(content_bounds(child)?))
            }
            usvg::Node::Path(path) => Some(bez_path(path.data()).bounding_box()),
            usvg::Node::Image(image) => Some(Rect::new(
                0.0,
                0.0,
                f64::from(image.size().width()),
                f64::from(image.size().height()),
            )),
            usvg::Node::Text(text) => Some(rect(text.bounding_box())),
        })
        .reduce(|bounds, child| bounds.union(child))
}

/// Appends the outline of every path in `group` to `outline`, with
/// `transform` and the transforms of nested groups applied.
fn collect_outlines(group: &usvg::Group, transform: Affine, outline: &mut BezPath) {
    for child in group.children() {
        match child {
            usvg::Node::Group(child) => {
                collect_outlines(child, transform * affine(child.transform()), outline);
            }
            usvg::Node::Path(path) => {
                let mut path = bez_path(path.data());
                path.apply_affine(transform);
                outline.extend(path);
            }
            usvg::Node::Image(_) | usvg::Node::Text(_) => {}
        }
    }
}

/// Converts an SVG paint for a shape whose geometry has the given `bounds`
/// (gradients are stored relative to the layer's box). Patterns are dropped.
fn paint(paint: &usvg::Paint, opacity: f32, bounds: Rect) -> Option<Paint> {
    let to_unit = |point: Point| {
        [
            (point.x - bounds.x0) / bounds.width().max(f64::EPSILON),
            (point.y - bounds.y0) / bounds.height().max(f64::EPSILON),
        ]
    };
    let kind = match paint {
        usvg::Paint::Color(color) => PaintKind::Solid {
            color: Color::rgb(color.red, color.green, color.blue),
        },
        usvg::Paint::LinearGradient(gradient) => {
            let transform = affine(gradient.transform());
            let start = transform * point(gradient.x1(), gradient.y1());
            let end = transform * point(gradient.x2(), gradient.y2());
            PaintKind::Gradient(Gradient {
                kind: GradientKind::Linear,
                stops: stops(gradient.stops()),
                start: to_unit(start),
                end: to_unit(end),
                aspect: 1.0,
            })
        }
        usvg::Paint::RadialGradient(gradient) => {
            let transform = affine(gradient.transform());
            let radius = f64::from(gradient.r().get());
            let center = point(gradient.cx(), gradient.cy());
            let start = transform * center;
            let end = transform * (center + Vec2::new(radius, 0.0));
            let side = transform * (center + Vec2::new(0.0, radius));
            PaintKind::Gradient(Gradient {
                kind: GradientKind::Radial,
                stops: stops(gradient.stops()),
                start: to_unit(start),
                end: to_unit(end),
                aspect: (side - start).hypot() / (end - start).hypot().max(f64::EPSILON),
            })
        }
        usvg::Paint::Pattern(_) => return None,
    };
    Some(Paint {
        opacity: fraction(opacity),
        ..Paint::from(kind)
    })
}

fn stops(stops: &[usvg::Stop]) -> Vec<GradientStop> {
    stops
        .iter()
        .map(|stop| {
            let color = stop.color();
            let alpha = (stop.opacity().get() * 255.0).round() as u8;
            GradientStop {
                position: fraction(stop.offset().get()),
                color: Color::rgba(color.red, color.green, color.blue, alpha),
            }
        })
        .collect()
}

fn blend_mode(mode: usvg::BlendMode) -> BlendMode {
    match mode {
        usvg::BlendMode::Normal => BlendMode::PassThrough,
        usvg::BlendMode::Multiply => BlendMode::Multiply,
        usvg::BlendMode::Screen => BlendMode::Screen,
        usvg::BlendMode::Overlay => BlendMode::Overlay,
        usvg::BlendMode::Darken => BlendMode::Darken,
        usvg::BlendMode::Lighten => BlendMode::Lighten,
        usvg::BlendMode::ColorDodge => BlendMode::ColorDodge,
        usvg::BlendMode::ColorBurn => BlendMode::ColorBurn,
        usvg::BlendMode::HardLight => BlendMode::HardLight,
        usvg::BlendMode::SoftLight => BlendMode::SoftLight,
        usvg::BlendMode::Difference => BlendMode::Difference,
        usvg::BlendMode::Exclusion => BlendMode::Exclusion,
        usvg::BlendMode::Hue => BlendMode::Hue,
        usvg::BlendMode::Saturation => BlendMode::Saturation,
        usvg::BlendMode::Color => BlendMode::Color,
        usvg::BlendMode::Luminosity => BlendMode::Luminosity,
        usvg::BlendMode::PlusLighter => BlendMode::PlusLighter,
    }
}

/// A 0–1 value without the noise of widening an `f32` (0.8 stays 0.8).
fn fraction(value: f32) -> f64 {
    (f64::from(value) * 1e6).round() / 1e6
}

fn affine(transform: usvg::Transform) -> Affine {
    Affine::new([
        f64::from(transform.sx),
        f64::from(transform.ky),
        f64::from(transform.kx),
        f64::from(transform.sy),
        f64::from(transform.tx),
        f64::from(transform.ty),
    ])
}

fn point(x: f32, y: f32) -> Point {
    Point::new(f64::from(x), f64::from(y))
}

fn rect(rect: usvg::Rect) -> Rect {
    Rect::new(
        f64::from(rect.left()),
        f64::from(rect.top()),
        f64::from(rect.right()),
        f64::from(rect.bottom()),
    )
}

fn bez_path(path: &usvg::tiny_skia_path::Path) -> BezPath {
    let at =
        |point: usvg::tiny_skia_path::Point| Point::new(f64::from(point.x), f64::from(point.y));
    let mut bez = BezPath::new();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(to) => bez.move_to(at(to)),
            PathSegment::LineTo(to) => bez.line_to(at(to)),
            PathSegment::QuadTo(control, to) => bez.quad_to(at(control), at(to)),
            PathSegment::CubicTo(first, second, to) => bez.curve_to(at(first), at(second), at(to)),
            PathSegment::Close => bez.close_path(),
        }
    }
    bez
}
