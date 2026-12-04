//! Vector export: writes a node as SVG with the same semantics as the
//! rasterizer (paints, aligned strokes, clips, masks, effects as filters,
//! text as outlines), and converts that SVG to PDF.
//!
//! What SVG cannot express natively is approximated: angular and diamond
//! gradients are embedded as images, and background blurs are omitted.

use std::collections::HashMap;
use std::fmt::Write as _;

use kurbo::{Affine, BezPath, Rect, Size, Vec2};
use misketch_core::{
    BlendMode, Color, Effect, FillRule, GradientKind, ImageScaleMode, MaskKind, Node, NodeId,
    NodeKind, Paint, PaintKind, StrokeCap, StrokeJoin, StrokeStyle,
};

use crate::draw::{Painter, Surface, round_out};
use crate::geometry::rect_path;
use crate::paint::{Ramp, gradient_space, image_placement, ramp_position, skia_color};
use crate::scene::{
    Entry, Region, blur_extent, blur_sigma, drawing_order, draws_children, paint_groups,
};
use misketch_core::shape::StrokeClip;

/// The SVG document for `root`, covering `bounds` (page coordinates) and
/// sized at the painter's zoom. `None` bounds give an empty one-pixel SVG.
pub(crate) fn write(painter: &Painter, root: NodeId, bounds: Option<Rect>) -> String {
    let Some(bounds) = bounds.filter(|bounds| bounds.width() > 0.0 && bounds.height() > 0.0) else {
        return r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1" viewBox="0 0 1 1"/>"#.to_owned();
    };
    let mut writer = Writer {
        painter,
        defs: String::new(),
        next_id: 0,
        images: HashMap::new(),
    };
    let mut body = String::new();
    let parent = painter
        .document
        .parent(root)
        .map_or(Affine::IDENTITY, |parent| {
            painter.document.world_transform(parent)
        });
    writer.write_node(&mut body, root, parent);
    // The view box is in page coordinates, while a layer's transform is
    // relative to its parent.
    if parent != Affine::IDENTITY {
        body = format!(r#"<g transform="{}">{body}</g>"#, matrix(parent));
    }
    let zoom = painter.zoom;
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{}" height="{}" viewBox="{} {} {} {}" fill="none">"#,
        number((bounds.width() * zoom).ceil()),
        number((bounds.height() * zoom).ceil()),
        number(bounds.x0),
        number(bounds.y0),
        number(bounds.width()),
        number(bounds.height()),
    );
    if !writer.defs.is_empty() {
        let _ = write!(svg, "<defs>{}</defs>", writer.defs);
    }
    svg.push_str(&body);
    svg.push_str("</svg>");
    svg
}

/// Converts SVG markup written by [`write`] to a one-page PDF of the same
/// size. Should the conversion fail, the page is left empty.
pub(crate) fn to_pdf(markup: &str) -> Vec<u8> {
    let converted = usvg::Tree::from_str(markup, &usvg::Options::default())
        .ok()
        .and_then(|tree| {
            svg2pdf::to_pdf(
                &tree,
                svg2pdf::ConversionOptions::default(),
                svg2pdf::PageOptions::default(),
            )
            .ok()
        });
    converted.unwrap_or_else(|| {
        let empty = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
        usvg::Tree::from_str(empty, &usvg::Options::default())
            .ok()
            .and_then(|tree| svg2pdf::to_pdf(&tree, Default::default(), Default::default()).ok())
            .unwrap_or_default()
    })
}

struct Writer<'a> {
    painter: &'a Painter<'a>,
    defs: String,
    next_id: usize,
    /// Embedded image definitions by asset and filters.
    images: HashMap<String, (String, Size)>,
}

/// Whether a paint stack fills a shape or strokes its outline.
enum Mark<'a> {
    Fill(FillRule),
    Stroke {
        width: f64,
        style: &'a StrokeStyle,
        dashed: bool,
    },
}

impl Writer<'_> {
    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }

    fn write_node(&mut self, out: &mut String, id: NodeId, parent_to_page: Affine) {
        let document = self.painter.document;
        let (Some(node), Some(entry)) = (document.node(id), self.painter.scene.get(id)) else {
            return;
        };
        if !node.visible
            || node.opacity <= 0.0
            || node.kind == NodeKind::Slice
            || entry.bounds.is_none()
        {
            return;
        }
        let to_page = parent_to_page * node.transform;
        if needs_raster(node) {
            self.write_raster(out, id, parent_to_page);
            return;
        }
        let _ = write!(out, r#"<g transform="{}""#, matrix(node.transform));
        if node.opacity < 1.0 {
            let _ = write!(out, r#" opacity="{}""#, number(node.opacity));
        }
        let mut style = String::new();
        if let Some(mode) = css_blend(node.blend_mode) {
            let _ = write!(style, "mix-blend-mode:{mode};");
        }
        if node.blend_mode == BlendMode::Normal && draws_children(node) {
            style.push_str("isolation:isolate;");
        }
        if !style.is_empty() {
            let _ = write!(out, r#" style="{style}""#);
        }
        if let Some(filter) = self.effects_filter(node, entry, to_page) {
            let _ = write!(out, r#" filter="url(#{filter})""#);
        }
        out.push('>');
        self.write_content(out, id, node, entry, to_page);
        out.push_str("</g>");
    }

    /// The node drawn by the rasterizer, embedded as an image at twice the
    /// export scale, for effects SVG cannot express.
    fn write_raster(&mut self, out: &mut String, id: NodeId, parent_to_page: Affine) {
        let painter = self.painter;
        let Some(bounds) = painter.scene.page_bounds(painter.document, id) else {
            return;
        };
        let scale = (painter.zoom * 2.0).clamp(1.0, 8.0);
        let Some(rect) = round_out(bounds.scale_from_origin(scale)) else {
            return;
        };
        let Some(mut surface) = Surface::new(rect) else {
            return;
        };
        let raster = Painter::new(painter.document, painter.scene, painter.images, scale);
        raster.draw_root(id, Affine::scale(scale), &mut surface);
        let png = crate::Image::from_pixmap(surface.pixmap).to_png();
        let placed = parent_to_page.inverse();
        let _ = write!(
            out,
            r#"<image transform="{}" x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" xlink:href="data:image/png;base64,{}"/>"#,
            matrix(placed),
            number(f64::from(rect.x()) / scale),
            number(f64::from(rect.y()) / scale),
            number(f64::from(rect.width()) / scale),
            number(f64::from(rect.height()) / scale),
            base64(&png)
        );
    }

    fn write_content(
        &mut self,
        out: &mut String,
        id: NodeId,
        node: &Node,
        entry: &Entry,
        to_page: Affine,
    ) {
        let shape = &entry.shape;
        let region = entry.bounds.unwrap_or_default();
        if node.kind == NodeKind::Text {
            for run in &shape.runs {
                let paints = run
                    .span
                    .and_then(|span| node.text.spans.get(span))
                    .and_then(|span| span.fills.as_deref())
                    .unwrap_or(&node.fills);
                self.write_painted(
                    out,
                    &run.outline,
                    paints,
                    node.size,
                    region,
                    Mark::Fill(FillRule::NonZero),
                );
            }
            self.write_color_glyphs(out, &shape.color_glyphs);
        } else {
            for (paints, regions) in paint_groups(&shape.regions, &node.fills) {
                self.write_fills(out, &regions, paints, node.size, region);
            }
        }

        if draws_children(node) && !self.painter.document.children(id).is_empty() {
            if node.clips_content {
                let limit = self.limit_to(&shape.regions, region);
                let _ = write!(out, "<g {limit}>");
                self.write_children(out, id, to_page);
                out.push_str("</g>");
            } else {
                self.write_children(out, id, to_page);
            }
        }

        let stroke = &shape.stroke;
        if let Some(outline) = &stroke.outline {
            let (width, kind) = (outline.width, outline.clip);
            let mark = Mark::Stroke {
                width,
                style: &node.stroke,
                dashed: true,
            };
            match kind {
                StrokeClip::None => {
                    self.write_painted(out, &outline.path, &node.strokes, node.size, region, mark)
                }
                StrokeClip::Inside => {
                    let limit = self.limit_to(&shape.regions, region);
                    let _ = write!(out, "<g {limit}>");
                    self.write_painted(out, &outline.path, &node.strokes, node.size, region, mark);
                    out.push_str("</g>");
                }
                StrokeClip::Outside => {
                    let mask = self.id("m");
                    let _ = write!(
                        self.defs,
                        r#"<mask id="{mask}" maskUnits="userSpaceOnUse" {}><path d="{}" fill="white"/>{}</mask>"#,
                        region_attributes(region),
                        rect_path(region).to_svg(),
                        region_paths(&shape.regions, "fill=\"black\""),
                    );
                    let _ = write!(out, r#"<g mask="url(#{mask})">"#);
                    self.write_painted(out, &outline.path, &node.strokes, node.size, region, mark);
                    out.push_str("</g>");
                }
            }
        }
        for line in &stroke.lines {
            let mark = Mark::Stroke {
                width: node.stroke.weight,
                style: &node.stroke,
                dashed: false,
            };
            self.write_painted(out, line, &node.strokes, node.size, region, mark);
        }
        for fill in &stroke.fills {
            self.write_painted(
                out,
                fill,
                &node.strokes,
                node.size,
                region,
                Mark::Fill(FillRule::NonZero),
            );
        }
    }

    fn write_children(&mut self, out: &mut String, parent: NodeId, to_page: Affine) {
        let document = self.painter.document;
        let children = drawing_order(document, parent);
        let mask_of = |id: NodeId| {
            document
                .node(id)
                .filter(|node| node.visible)
                .and_then(|node| node.mask)
        };
        let mut index = 0;
        while index < children.len() {
            let child = children[index];
            let Some(kind) = mask_of(child) else {
                self.write_node(out, child, to_page);
                index += 1;
                continue;
            };
            let end = children[index + 1..]
                .iter()
                .position(|sibling| mask_of(*sibling).is_some())
                .map_or(children.len(), |offset| index + 1 + offset);
            let mask = self.id("m");
            let region = self
                .painter
                .scene
                .get(parent)
                .and_then(|entry| entry.bounds)
                .unwrap_or_default();
            let mut content = String::new();
            match kind {
                MaskKind::Vector => self.write_silhouette(&mut content, child),
                MaskKind::Alpha | MaskKind::Luminance => {
                    self.write_node(&mut content, child, to_page)
                }
            }
            let mask_type = if kind == MaskKind::Luminance {
                "luminance"
            } else {
                "alpha"
            };
            let _ = write!(
                self.defs,
                r#"<mask id="{mask}" mask-type="{mask_type}" maskUnits="userSpaceOnUse" {}>{content}</mask>"#,
                region_attributes(region),
            );
            let _ = write!(out, r#"<g mask="url(#{mask})">"#);
            for sibling in &children[index + 1..end] {
                self.write_node(out, *sibling, to_page);
            }
            out.push_str("</g>");
            index = end;
        }
    }

    fn write_silhouette(&mut self, out: &mut String, id: NodeId) {
        let document = self.painter.document;
        let (Some(node), Some(entry)) = (document.node(id), self.painter.scene.get(id)) else {
            return;
        };
        if !node.visible {
            return;
        }
        let _ = write!(out, r#"<g transform="{}">"#, matrix(node.transform));
        out.push_str(&region_paths(&entry.shape.regions, "fill=\"white\""));
        if draws_children(node) {
            for child in document.children(id) {
                self.write_silhouette(out, *child);
            }
        }
        out.push_str("</g>");
    }

    /// Fills a shape's regions with one paint stack. Several paths with their
    /// own rules paint their bounding box once through their union, so
    /// overlaps are not painted twice.
    fn write_fills(
        &mut self,
        out: &mut String,
        regions: &[Region],
        paints: &[Paint],
        size: kurbo::Size,
        region: Rect,
    ) {
        match regions {
            [] => {}
            [path] => {
                self.write_painted(
                    out,
                    &path.outline,
                    paints,
                    size,
                    region,
                    Mark::Fill(path.rule),
                );
            }
            regions => {
                use kurbo::Shape as _;
                let clip = self.area_mask(regions, region);
                let _ = write!(out, r#"<g mask="url(#{clip})">"#);
                let bounds = regions
                    .iter()
                    .map(|path| path.outline.bounding_box())
                    .reduce(|a, b| a.union(b))
                    .unwrap_or_default();
                let area = rect_path(bounds);
                self.write_painted(
                    out,
                    &area,
                    paints,
                    size,
                    region,
                    Mark::Fill(FillRule::NonZero),
                );
                out.push_str("</g>");
            }
        }
    }

    /// Writes `path` once per visible paint, bottom first.
    fn write_painted(
        &mut self,
        out: &mut String,
        path: &BezPath,
        paints: &[Paint],
        size: Size,
        region: Rect,
        mark: Mark,
    ) {
        if path.elements().is_empty() {
            return;
        }
        let d = path.to_svg();
        for paint in paints
            .iter()
            .filter(|paint| paint.visible && paint.opacity > 0.0)
        {
            let blend = css_blend(paint.blend_mode)
                .map(|mode| format!(r#" style="mix-blend-mode:{mode}""#))
                .unwrap_or_default();
            let native = match &paint.kind {
                PaintKind::Solid { color } => Some((hex(*color), color.opacity() * paint.opacity)),
                PaintKind::Gradient(gradient) => match gradient.kind {
                    GradientKind::Linear | GradientKind::Radial => self
                        .gradient(gradient, size, paint.opacity)
                        .map(|id| (format!("url(#{id})"), 1.0)),
                    GradientKind::Angular | GradientKind::Diamond => None,
                },
                PaintKind::Image(image) if image.mode == ImageScaleMode::Tile => self
                    .image_pattern(image, size)
                    .map(|id| (format!("url(#{id})"), paint.opacity)),
                PaintKind::Image(_) => None,
            };
            match native {
                Some((value, opacity)) => {
                    let _ = write!(out, r#"<path d="{d}"{blend} "#);
                    write_mark(out, &mark, &value, opacity);
                    out.push_str("/>");
                }
                None => {
                    // Paints SVG cannot express are drawn as an image
                    // seen through the shape.
                    let Some(content) = self.raster_paint(paint, size, region) else {
                        continue;
                    };
                    let mask = self.id("m");
                    let mut shape = format!(r#"<path d="{d}" "#);
                    write_mark(&mut shape, &mark, "white", 1.0);
                    shape.push_str("/>");
                    let _ = write!(
                        self.defs,
                        r#"<mask id="{mask}" maskUnits="userSpaceOnUse" {}>{shape}</mask>"#,
                        region_attributes(region)
                    );
                    let _ = write!(out, r#"<g mask="url(#{mask})"{blend}>{content}</g>"#);
                }
            }
        }
    }

    /// Emoji and other color glyphs, embedded as images rasterized at
    /// twice the export scale.
    fn write_color_glyphs(&mut self, out: &mut String, glyphs: &[misketch_core::text::ColorGlyph]) {
        let scale = (self.painter.zoom * 2.0).max(1.0);
        for glyph in glyphs {
            let Some(image) = glyph.rasterize(scale) else {
                continue;
            };
            let Some(size) = tiny_skia::IntSize::from_wh(image.width, image.height) else {
                continue;
            };
            let Some(pixmap) = tiny_skia::Pixmap::from_vec(image.rgba.to_vec(), size) else {
                continue;
            };
            let png = crate::Image::from_pixmap(pixmap).to_png();
            let _ = write!(
                out,
                r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" xlink:href="data:image/png;base64,{}"/>"#,
                number(image.bounds.x0),
                number(image.bounds.y0),
                number(image.bounds.width()),
                number(image.bounds.height()),
                base64(&png)
            );
        }
    }

    fn gradient(
        &mut self,
        gradient: &misketch_core::Gradient,
        size: Size,
        opacity: f64,
    ) -> Option<String> {
        let mut stops: Vec<_> = gradient.stops.clone();
        stops.sort_by(|a, b| a.position.total_cmp(&b.position));
        if stops.is_empty() {
            return None;
        }
        let id = self.id("g");
        let stop_markup: String = stops
            .iter()
            .map(|stop| {
                format!(
                    r#"<stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#,
                    number(stop.position.clamp(0.0, 1.0)),
                    hex(stop.color),
                    number(stop.color.opacity() * opacity)
                )
            })
            .collect();
        match gradient.kind {
            GradientKind::Linear => {
                let start = (
                    gradient.start[0] * size.width,
                    gradient.start[1] * size.height,
                );
                let end = (gradient.end[0] * size.width, gradient.end[1] * size.height);
                let _ = write!(
                    self.defs,
                    r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}">{stop_markup}</linearGradient>"#,
                    number(start.0),
                    number(start.1),
                    number(end.0),
                    number(end.1)
                );
            }
            _ => {
                let space = gradient_space(gradient, size)?;
                let _ = write!(
                    self.defs,
                    r#"<radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="0" cy="0" r="1" gradientTransform="{}">{stop_markup}</radialGradient>"#,
                    matrix(space)
                );
            }
        }
        Some(id)
    }

    /// The id of an embedded image element for the paint's asset (with its
    /// filters applied), and the image's pixel size.
    fn embedded_image(&mut self, paint: &misketch_core::ImagePaint) -> Option<(String, Size)> {
        let key = format!("{}{:?}", paint.asset, paint.filters);
        if let Some(found) = self.images.get(&key) {
            return Some(found.clone());
        }
        let decoded = self.painter.images.get(&paint.asset, &paint.filters)?;
        let full = &decoded.levels[0];
        let image = crate::Image::from_pixmap(full.clone());
        let id = self.id("i");
        let size = Size::new(f64::from(full.width()), f64::from(full.height()));
        let _ = write!(
            self.defs,
            r#"<image id="{id}" width="{}" height="{}" preserveAspectRatio="none" xlink:href="data:image/png;base64,{}"/>"#,
            full.width(),
            full.height(),
            base64(&image.to_png())
        );
        self.images.insert(key, (id.clone(), size));
        Some((id, size))
    }

    fn image_pattern(&mut self, paint: &misketch_core::ImagePaint, size: Size) -> Option<String> {
        let (image, image_size) = self.embedded_image(paint)?;
        let placement = image_placement(paint, image_size, size);
        let id = self.id("p");
        let _ = write!(
            self.defs,
            r##"<pattern id="{id}" patternUnits="userSpaceOnUse" width="{}" height="{}" patternTransform="{}"><use xlink:href="#{image}"/></pattern>"##,
            number(image_size.width),
            number(image_size.height),
            matrix(placement)
        );
        Some(id)
    }

    /// Markup drawing a paint across `region` (local coordinates) for paints
    /// without an SVG equivalent: placed images and angular or diamond
    /// gradients, rasterized at twice the export scale.
    fn raster_paint(&mut self, paint: &Paint, size: Size, region: Rect) -> Option<String> {
        match &paint.kind {
            PaintKind::Image(image) => {
                let (id, image_size) = self.embedded_image(image)?;
                let placement = image_placement(image, image_size, size);
                let mut markup = format!(
                    r##"<use xlink:href="#{id}" transform="{}""##,
                    matrix(placement)
                );
                if paint.opacity < 1.0 {
                    let _ = write!(markup, r#" opacity="{}""#, number(paint.opacity));
                }
                markup.push_str("/>");
                Some(markup)
            }
            PaintKind::Gradient(gradient) => {
                let space = gradient_space(gradient, size)?;
                let mut stops: Vec<_> = gradient
                    .stops
                    .iter()
                    .map(|stop| {
                        (
                            stop.position.clamp(0.0, 1.0) as f32,
                            skia_color(stop.color, paint.opacity),
                        )
                    })
                    .collect();
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                if stops.is_empty() {
                    return None;
                }
                let ramp = Ramp::new(&stops);
                let resolution = (self.painter.zoom * 2.0).clamp(0.25, 8.0);
                let pixels = round_out(Rect::from_origin_size(
                    (0.0, 0.0),
                    region.size() * resolution,
                ))?;
                let (width, height) = (pixels.width().min(4096), pixels.height().min(4096));
                let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
                let to_space = space.inverse();
                let step = Vec2::new(
                    region.width() / f64::from(width),
                    region.height() / f64::from(height),
                );
                for (index, out) in pixmap.pixels_mut().iter_mut().enumerate() {
                    let x = region.x0 + ((index % width as usize) as f64 + 0.5) * step.x;
                    let y = region.y0 + ((index / width as usize) as f64 + 0.5) * step.y;
                    let color = ramp.at(ramp_position(
                        gradient.kind,
                        to_space * kurbo::Point::new(x, y),
                    ));
                    let [r, g, b, a] =
                        color.map(|value| (value * 255.0 + 0.5).clamp(0.0, 255.0) as u8);
                    if let Some(color) =
                        tiny_skia::PremultipliedColorU8::from_rgba(r.min(a), g.min(a), b.min(a), a)
                    {
                        *out = color;
                    }
                }
                let png = crate::Image::from_pixmap(pixmap).to_png();
                Some(format!(
                    r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" xlink:href="data:image/png;base64,{}"/>"#,
                    number(region.x0),
                    number(region.y0),
                    number(region.width()),
                    number(region.height()),
                    base64(&png)
                ))
            }
            PaintKind::Solid { .. } => None,
        }
    }

    /// A mask showing the union of `regions` (each with its own fill rule)
    /// within `area`. Masks, unlike clip paths, combine rules reliably
    /// across SVG renderers.
    fn area_mask(&mut self, regions: &[Region], area: Rect) -> String {
        let id = self.id("m");
        let _ = write!(
            self.defs,
            r#"<mask id="{id}" maskUnits="userSpaceOnUse" {}>{}</mask>"#,
            region_attributes(area),
            region_paths(regions, "fill=\"white\"")
        );
        id
    }

    /// The attribute that limits an element to the union of `regions`.
    fn limit_to(&mut self, regions: &[Region], area: Rect) -> String {
        match regions {
            [_] => format!(r#"clip-path="url(#{})""#, self.clip_path(regions)),
            _ => format!(r#"mask="url(#{})""#, self.area_mask(regions, area)),
        }
    }

    fn clip_path(&mut self, regions: &[Region]) -> String {
        let id = self.id("c");
        let paths: String = regions
            .iter()
            .map(|region| {
                format!(
                    r#"<path d="{}" clip-rule="{}"/>"#,
                    region.outline.to_svg(),
                    fill_rule(region.rule)
                )
            })
            .collect();
        let _ = write!(self.defs, r#"<clipPath id="{id}">{paths}</clipPath>"#);
        id
    }

    /// A filter for the node's shadows and layer blur, in its local
    /// coordinates. Background blurs have no SVG equivalent and are omitted.
    fn effects_filter(&mut self, node: &Node, entry: &Entry, to_page: Affine) -> Option<String> {
        let effects: Vec<&Effect> = node
            .effects
            .iter()
            .filter(|effect| {
                effect.is_visible()
                    && matches!(
                        effect,
                        Effect::DropShadow(_) | Effect::InnerShadow(_) | Effect::LayerBlur(_)
                    )
            })
            .collect();
        if effects.is_empty() {
            return None;
        }
        // Inner shadows read the transparent area around the shape, so the
        // filter region extends past everything the node paints.
        let margin = effects
            .iter()
            .map(|effect| match effect {
                Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => {
                    shadow.x.abs().max(shadow.y.abs())
                        + shadow.spread.abs()
                        + blur_extent(shadow.blur)
                }
                Effect::LayerBlur(blur) => blur_extent(blur.radius),
                _ => 0.0,
            })
            .fold(0.0, f64::max)
            + 2.0;
        let region = entry.bounds?.inflate(margin, margin);
        let id = self.id("f");
        // Shadow offsets point in page directions whatever the rotation.
        let to_local = Affine::new({
            let [a, b, c, d, ..] = to_page.as_coeffs();
            [a, b, c, d, 0.0, 0.0]
        })
        .inverse();
        let mut primitives = String::new();
        let mut layers = Vec::new();
        for (index, effect) in effects.iter().enumerate() {
            let (Effect::DropShadow(shadow) | Effect::InnerShadow(shadow)) = effect else {
                continue;
            };
            let inner = matches!(effect, Effect::InnerShadow(_));
            let offset = to_local * kurbo::Point::new(shadow.x, shadow.y);
            let mut source = "SourceAlpha".to_owned();
            if inner {
                let _ = write!(
                    primitives,
                    r#"<feComponentTransfer in="SourceAlpha" result="inv{index}"><feFuncA type="table" tableValues="1 0"/></feComponentTransfer>"#
                );
                source = format!("inv{index}");
            }
            if shadow.spread != 0.0 {
                let operator = if shadow.spread > 0.0 {
                    "dilate"
                } else {
                    "erode"
                };
                let _ = write!(
                    primitives,
                    r#"<feMorphology in="{source}" operator="{operator}" radius="{}" result="spread{index}"/>"#,
                    number(shadow.spread.abs())
                );
                source = format!("spread{index}");
            }
            let _ = write!(
                primitives,
                r#"<feOffset in="{source}" dx="{}" dy="{}" result="offset{index}"/><feGaussianBlur in="offset{index}" stdDeviation="{}" result="blur{index}"/><feFlood flood-color="{}" flood-opacity="{}"/><feComposite in2="blur{index}" operator="in" result="shadow{index}"/>"#,
                number(offset.x),
                number(offset.y),
                number(blur_sigma(shadow.blur)),
                hex(shadow.color),
                number(shadow.color.opacity()),
            );
            if inner {
                let _ = write!(
                    primitives,
                    r#"<feComposite in="shadow{index}" in2="SourceAlpha" operator="in" result="shadow{index}"/>"#
                );
            } else if !shadow.show_behind {
                let _ = write!(
                    primitives,
                    r#"<feComposite in="shadow{index}" in2="SourceAlpha" operator="out" result="shadow{index}"/>"#
                );
            }
            layers.push((inner, format!("shadow{index}")));
        }
        primitives.push_str(r#"<feMerge result="merged">"#);
        for (_, layer) in layers.iter().filter(|(inner, _)| !inner) {
            let _ = write!(primitives, r#"<feMergeNode in="{layer}"/>"#);
        }
        primitives.push_str(r#"<feMergeNode in="SourceGraphic"/>"#);
        for (_, layer) in layers.iter().filter(|(inner, _)| *inner) {
            let _ = write!(primitives, r#"<feMergeNode in="{layer}"/>"#);
        }
        primitives.push_str("</feMerge>");
        for effect in &effects {
            if let Effect::LayerBlur(blur) = effect {
                let _ = write!(
                    primitives,
                    r#"<feGaussianBlur in="merged" stdDeviation="{}" result="merged"/>"#,
                    number(blur_sigma(blur.radius))
                );
            }
        }
        let _ = write!(
            self.defs,
            r#"<filter id="{id}" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB" {}>{primitives}</filter>"#,
            region_attributes(region)
        );
        Some(id)
    }
}

fn write_mark(out: &mut String, mark: &Mark, value: &str, opacity: f64) {
    match mark {
        Mark::Fill(rule) => {
            let _ = write!(out, r#"fill="{value}" fill-rule="{}""#, fill_rule(*rule));
            if opacity < 1.0 {
                let _ = write!(out, r#" fill-opacity="{}""#, number(opacity));
            }
        }
        Mark::Stroke {
            width,
            style,
            dashed,
        } => {
            let _ = write!(
                out,
                r#"fill="none" stroke="{value}" stroke-width="{}" stroke-linecap="{}" stroke-linejoin="{}" stroke-miterlimit="{}""#,
                number(*width),
                match style.cap {
                    StrokeCap::Butt => "butt",
                    StrokeCap::Round => "round",
                    StrokeCap::Square => "square",
                },
                match style.join {
                    StrokeJoin::Miter => "miter",
                    StrokeJoin::Bevel => "bevel",
                    StrokeJoin::Round => "round",
                },
                number(style.miter_limit.max(1.0)),
            );
            if *dashed && !style.dashes.is_empty() && style.dashes.iter().sum::<f64>() > 0.0 {
                let dashes: Vec<String> = style
                    .dashes
                    .iter()
                    .map(|dash| number(dash.max(0.0)))
                    .collect();
                let _ = write!(out, r#" stroke-dasharray="{}""#, dashes.join(" "));
            }
            if opacity < 1.0 {
                let _ = write!(out, r#" stroke-opacity="{}""#, number(opacity));
            }
        }
    }
}

/// Whether a node has effects SVG cannot express, so it is embedded as an
/// image: noise, texture, glass and progressive layer blurs.
fn needs_raster(node: &Node) -> bool {
    node.effects
        .iter()
        .filter(|effect| effect.is_visible())
        .any(|effect| match effect {
            Effect::Noise(_) | Effect::Texture(_) | Effect::Glass(_) => true,
            Effect::LayerBlur(blur) => blur.progressive.is_some(),
            _ => false,
        })
}

fn region_attributes(region: Rect) -> String {
    format!(
        r#"x="{}" y="{}" width="{}" height="{}""#,
        number(region.x0),
        number(region.y0),
        number(region.width().max(1.0)),
        number(region.height().max(1.0))
    )
}

fn css_blend(mode: BlendMode) -> Option<&'static str> {
    Some(match mode {
        BlendMode::PassThrough | BlendMode::Normal => return None,
        BlendMode::Darken => "darken",
        BlendMode::Multiply => "multiply",
        BlendMode::PlusDarker => "plus-darker",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::Lighten => "lighten",
        BlendMode::Screen => "screen",
        BlendMode::PlusLighter => "plus-lighter",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::Overlay => "overlay",
        BlendMode::SoftLight => "soft-light",
        BlendMode::HardLight => "hard-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    })
}

/// One `<path>` per region with its own fill rule and `attributes`.
fn region_paths(regions: &[Region], attributes: &str) -> String {
    regions
        .iter()
        .map(|region| {
            format!(
                r#"<path d="{}" {attributes} fill-rule="{}"/>"#,
                region.outline.to_svg(),
                fill_rule(region.rule)
            )
        })
        .collect()
}

fn fill_rule(rule: FillRule) -> &'static str {
    match rule {
        FillRule::NonZero => "nonzero",
        FillRule::EvenOdd => "evenodd",
    }
}

fn hex(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

fn matrix(transform: Affine) -> String {
    let [a, b, c, d, e, f] = transform.as_coeffs().map(number);
    format!("matrix({a} {b} {c} {d} {e} {f})")
}

/// A number with at most four decimals and no trailing zeros.
fn number(value: f64) -> String {
    let value = if value.is_finite() { value } else { 0.0 };
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" | "" => "0".to_owned(),
        text => text.to_owned(),
    }
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let triple = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(ALPHABET[((triple >> (18 - 6 * index)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}
