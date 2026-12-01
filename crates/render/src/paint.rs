//! Turns a model [`Paint`] into something the rasterizer can fill with:
//! solid colors, native linear and radial gradients, angular and diamond
//! gradients evaluated per pixel, and image patterns sampled from the right
//! mipmap level.

use std::f64::consts::TAU;
use std::sync::Arc;

use kurbo::{Affine, BezPath, Point, Rect, Size, Vec2};
use misketch_core::{
    BlendMode, Color, Gradient, GradientKind, ImagePaint, ImageScaleMode, Paint, PaintKind,
};
use tiny_skia::{FilterQuality, IntRect, Pixmap, Shader, SpreadMode};

use crate::geometry::{rect_path, to_skia_transform};
use crate::images::{Decoded, ImageCache};

/// What a paint fills with, ready for the rasterizer.
pub(crate) struct Source {
    fill: Fill,
    /// Only the inside of this region (surface pixels) receives the paint:
    /// an image that does not cover the whole layer.
    pub limit: Option<BezPath>,
}

enum Fill {
    Shader(Shader<'static>),
    Owned {
        pixmap: Pixmap,
        transform: tiny_skia::Transform,
    },
    Image {
        image: Arc<Decoded>,
        level: usize,
        transform: tiny_skia::Transform,
        quality: FilterQuality,
        spread: SpreadMode,
        opacity: f32,
    },
}

impl Source {
    /// The shader to fill with.
    pub(crate) fn shader(&self) -> Shader<'_> {
        match &self.fill {
            Fill::Shader(shader) => shader.clone(),
            Fill::Owned { pixmap, transform } => tiny_skia::Pattern::new(
                pixmap.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Nearest,
                1.0,
                *transform,
            ),
            Fill::Image {
                image,
                level,
                transform,
                quality,
                spread,
                opacity,
            } => tiny_skia::Pattern::new(
                image.levels[*level].as_ref(),
                *spread,
                *quality,
                *opacity,
                *transform,
            ),
        }
    }
}

/// Where to draw: maps the layer's local coordinates to surface pixels, and
/// the surface pixels the drawing can touch.
#[derive(Clone, Copy)]
pub(crate) struct Placement {
    /// Layer-local coordinates to surface pixels.
    pub to_surface: Affine,
    /// The layer's box size, which positions gradients and images.
    pub size: Size,
    /// Surface pixels that may be painted.
    pub area: IntRect,
}

/// The fill source for `paint` with the layer's `opacity` folded in, or
/// `None` when the paint draws nothing (hidden, transparent, degenerate, or
/// a missing image).
pub(crate) fn source(
    paint: &Paint,
    placement: Placement,
    opacity: f64,
    images: &ImageCache,
) -> Option<Source> {
    let opacity = paint.opacity * opacity;
    if !paint.visible || opacity <= 0.0 {
        return None;
    }
    match &paint.kind {
        PaintKind::Solid { color } => {
            let color = skia_color(*color, opacity);
            (color.alpha() > 0.0).then_some(Source {
                fill: Fill::Shader(Shader::SolidColor(color)),
                limit: None,
            })
        }
        PaintKind::Gradient(gradient) => gradient_source(gradient, placement, opacity),
        PaintKind::Image(image) => image_source(image, placement, opacity, images),
    }
}

/// The rasterizer's blend mode for a model blend mode. `PlusDarker` has no
/// rasterizer equivalent and is composited by [`plus_darker`].
pub(crate) fn skia_blend(mode: BlendMode) -> tiny_skia::BlendMode {
    use tiny_skia::BlendMode as Skia;
    match mode {
        BlendMode::PassThrough | BlendMode::Normal | BlendMode::PlusDarker => Skia::SourceOver,
        BlendMode::Darken => Skia::Darken,
        BlendMode::Multiply => Skia::Multiply,
        BlendMode::ColorBurn => Skia::ColorBurn,
        BlendMode::Lighten => Skia::Lighten,
        BlendMode::Screen => Skia::Screen,
        BlendMode::PlusLighter => Skia::Plus,
        BlendMode::ColorDodge => Skia::ColorDodge,
        BlendMode::Overlay => Skia::Overlay,
        BlendMode::SoftLight => Skia::SoftLight,
        BlendMode::HardLight => Skia::HardLight,
        BlendMode::Difference => Skia::Difference,
        BlendMode::Exclusion => Skia::Exclusion,
        BlendMode::Hue => Skia::Hue,
        BlendMode::Saturation => Skia::Saturation,
        BlendMode::Color => Skia::Color,
        BlendMode::Luminosity => Skia::Luminosity,
    }
}

/// Composites premultiplied `source` onto `target` (same size) with the
/// plus-darker rule: the sum of both colors minus one, never below black.
pub(crate) fn plus_darker(target: &mut Pixmap, source: &Pixmap) {
    for (target, source) in target
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(source.data().as_chunks::<4>().0)
    {
        let source_alpha = i32::from(source[3]);
        if source_alpha == 0 {
            continue;
        }
        let target_alpha = i32::from(target[3]);
        let alpha = source_alpha + target_alpha - (source_alpha * target_alpha + 127) / 255;
        for channel in 0..3 {
            let value = alpha
                - (source_alpha - i32::from(source[channel]))
                - (target_alpha - i32::from(target[channel]));
            target[channel] = value.clamp(0, alpha) as u8;
        }
        target[3] = alpha as u8;
    }
}

/// A straight-alpha model color with an extra opacity, for the rasterizer.
pub(crate) fn skia_color(color: Color, opacity: f64) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(
        color.r,
        color.g,
        color.b,
        (f64::from(color.a) * opacity.clamp(0.0, 1.0)).round() as u8,
    )
}

/// Maps the gradient's own space to layer-local coordinates: `(0, 0)` is the
/// start, `(1, 0)` the end, and `(0, 1)` the perpendicular extent set by the
/// aspect, all positioned in the layer's unit square.
pub(crate) fn gradient_space(gradient: &Gradient, size: Size) -> Option<Affine> {
    let start = Vec2::new(gradient.start[0], gradient.start[1]);
    let end = Vec2::new(gradient.end[0], gradient.end[1]);
    let axis = end - start;
    let across = Vec2::new(-axis.y, axis.x) * gradient.aspect;
    let unit = Affine::new([axis.x, axis.y, across.x, across.y, start.x, start.y]);
    let space = Affine::scale_non_uniform(size.width, size.height) * unit;
    (space.determinant().abs() > 1e-12).then_some(space)
}

/// Gradient stops sorted by position, with the paint opacity applied.
fn sorted_stops(gradient: &Gradient, opacity: f64) -> Vec<(f32, tiny_skia::Color)> {
    let mut stops: Vec<_> = gradient
        .stops
        .iter()
        .map(|stop| {
            (
                stop.position.clamp(0.0, 1.0) as f32,
                skia_color(stop.color, opacity),
            )
        })
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    stops
}

fn gradient_source(gradient: &Gradient, placement: Placement, opacity: f64) -> Option<Source> {
    let stops = sorted_stops(gradient, opacity);
    if stops.is_empty() {
        return None;
    }
    if stops.len() == 1 {
        return Some(Source {
            fill: Fill::Shader(Shader::SolidColor(stops[0].1)),
            limit: None,
        });
    }
    let skia_stops = || {
        stops
            .iter()
            .map(|(position, color)| tiny_skia::GradientStop::new(*position, *color))
            .collect()
    };
    let fill = match gradient.kind {
        GradientKind::Linear => {
            let space = linear_space(gradient, placement.size)?;
            Fill::Shader(tiny_skia::LinearGradient::new(
                tiny_skia::Point::from_xy(0.0, 0.0),
                tiny_skia::Point::from_xy(1.0, 0.0),
                skia_stops(),
                SpreadMode::Pad,
                to_skia_transform(placement.to_surface * space),
            )?)
        }
        GradientKind::Radial => {
            let space = gradient_space(gradient, placement.size)?;
            Fill::Shader(tiny_skia::RadialGradient::new(
                tiny_skia::Point::from_xy(0.0, 0.0),
                tiny_skia::Point::from_xy(0.0, 0.0),
                1.0,
                skia_stops(),
                SpreadMode::Pad,
                to_skia_transform(placement.to_surface * space),
            )?)
        }
        GradientKind::Angular | GradientKind::Diamond => {
            let space = gradient_space(gradient, placement.size)?;
            let ramp = Ramp::new(&stops);
            let (pixmap, transform) = evaluate(
                gradient.kind,
                &ramp,
                placement.to_surface * space,
                placement.area,
            )?;
            Fill::Owned { pixmap, transform }
        }
    };
    Some(Source { fill, limit: None })
}

/// A linear gradient's space: `(0, 0)` at the start and `(1, 0)` at the end.
/// The perpendicular axis does not matter, so a unit perpendicular keeps the
/// transform invertible whatever the aspect.
fn linear_space(gradient: &Gradient, size: Size) -> Option<Affine> {
    let start = Vec2::new(
        gradient.start[0] * size.width,
        gradient.start[1] * size.height,
    );
    let end = Vec2::new(gradient.end[0] * size.width, gradient.end[1] * size.height);
    let axis = end - start;
    if axis.hypot() < 1e-9 {
        return None;
    }
    let across = Vec2::new(-axis.y, axis.x);
    Some(Affine::new([
        axis.x, axis.y, across.x, across.y, start.x, start.y,
    ]))
}

/// Gradient colors precomputed at fine steps, premultiplied.
pub(crate) struct Ramp {
    colors: Vec<[f32; 4]>,
}

impl Ramp {
    const STEPS: usize = 1024;

    /// The ramp through `stops` (sorted, straight alpha), interpolated in
    /// straight alpha like the native gradients.
    pub(crate) fn new(stops: &[(f32, tiny_skia::Color)]) -> Self {
        let colors = (0..Self::STEPS)
            .map(|step| {
                let t = step as f32 / (Self::STEPS - 1) as f32;
                let after = stops
                    .iter()
                    .position(|(position, _)| *position >= t)
                    .unwrap_or(stops.len());
                let color = if after == 0 {
                    stops[0].1
                } else if after == stops.len() {
                    stops[stops.len() - 1].1
                } else {
                    let (p0, c0) = stops[after - 1];
                    let (p1, c1) = stops[after];
                    let f = if p1 > p0 { (t - p0) / (p1 - p0) } else { 1.0 };
                    let mix = |a: f32, b: f32| a + (b - a) * f;
                    tiny_skia::Color::from_rgba(
                        mix(c0.red(), c1.red()),
                        mix(c0.green(), c1.green()),
                        mix(c0.blue(), c1.blue()),
                        mix(c0.alpha(), c1.alpha()),
                    )
                    .unwrap_or(c0)
                };
                let alpha = color.alpha();
                [
                    color.red() * alpha,
                    color.green() * alpha,
                    color.blue() * alpha,
                    alpha,
                ]
            })
            .collect();
        Self { colors }
    }

    /// The premultiplied color at `t` (clamped to 0–1).
    pub(crate) fn at(&self, t: f64) -> [f32; 4] {
        let index = (t.clamp(0.0, 1.0) * (Self::STEPS - 1) as f64).round() as usize;
        self.colors[index]
    }
}

/// Where along the ramp a point of gradient space falls.
pub(crate) fn ramp_position(kind: GradientKind, point: Point) -> f64 {
    match kind {
        GradientKind::Angular => {
            let angle = point.y.atan2(point.x);
            (if angle < 0.0 { angle + TAU } else { angle }) / TAU
        }
        GradientKind::Diamond => point.x.abs() + point.y.abs(),
        GradientKind::Radial => point.to_vec2().hypot(),
        GradientKind::Linear => point.x,
    }
}

/// Evaluates an angular or diamond gradient for every pixel of `area`,
/// supersampling where the color changes abruptly (the angular seam and
/// center) so edges stay smooth.
fn evaluate(
    kind: GradientKind,
    ramp: &Ramp,
    space_to_surface: Affine,
    area: IntRect,
) -> Option<(Pixmap, tiny_skia::Transform)> {
    let to_space = space_to_surface.inverse();
    let mut pixmap = Pixmap::new(area.width(), area.height())?;
    // Gradient-space distance covered by one pixel, to know when a pixel
    // straddles the seam.
    let pixel = 1.0 / crate::geometry::max_scale(space_to_surface).max(1e-9);
    let sample = |x: f64, y: f64| ramp.at(ramp_position(kind, to_space * Point::new(x, y)));
    let width = area.width() as usize;
    for (index, out) in pixmap.pixels_mut().iter_mut().enumerate() {
        let x = f64::from(area.x()) + (index % width) as f64 + 0.5;
        let y = f64::from(area.y()) + (index / width) as f64 + 0.5;
        let center = to_space * Point::new(x, y);
        let needs_supersampling = kind == GradientKind::Angular
            && (center.to_vec2().hypot() < pixel * 2.0
                || (center.x > 0.0 && center.y.abs() < pixel * 1.5));
        let color = if needs_supersampling {
            let mut sum = [0.0f32; 4];
            for sy in 0..4 {
                for sx in 0..4 {
                    let c = sample(
                        x - 0.375 + 0.25 * f64::from(sx),
                        y - 0.375 + 0.25 * f64::from(sy),
                    );
                    for channel in 0..4 {
                        sum[channel] += c[channel] / 16.0;
                    }
                }
            }
            sum
        } else {
            ramp.at(ramp_position(kind, center))
        };
        let [r, g, b, a] = color.map(|value| (value * 255.0 + 0.5).clamp(0.0, 255.0) as u8);
        if let Some(premultiplied) =
            tiny_skia::PremultipliedColorU8::from_rgba(r.min(a), g.min(a), b.min(a), a)
        {
            *out = premultiplied;
        }
    }
    Some((
        pixmap,
        tiny_skia::Transform::from_translate(area.x() as f32, area.y() as f32),
    ))
}

/// Maps the image's pixel coordinates (as stored, before rotation) to the
/// layer's local coordinates, following the paint's scale mode.
pub(crate) fn image_placement(paint: &ImagePaint, image_size: Size, layer: Size) -> Affine {
    let (width, height) = (image_size.width, image_size.height);
    let turns = paint.quarter_turns % 4;
    let rotation = match turns {
        1 => Affine::new([0.0, 1.0, -1.0, 0.0, height, 0.0]),
        2 => Affine::new([-1.0, 0.0, 0.0, -1.0, width, height]),
        3 => Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, width]),
        _ => Affine::IDENTITY,
    };
    let (shown_width, shown_height) = if turns % 2 == 1 {
        (height, width)
    } else {
        (width, height)
    };
    let placed = match paint.mode {
        ImageScaleMode::Fill | ImageScaleMode::Fit => {
            let scale_x = layer.width / shown_width;
            let scale_y = layer.height / shown_height;
            let scale = if paint.mode == ImageScaleMode::Fill {
                scale_x.max(scale_y)
            } else {
                scale_x.min(scale_y)
            };
            Affine::translate(Vec2::new(
                (layer.width - shown_width * scale) / 2.0,
                (layer.height - shown_height * scale) / 2.0,
            )) * Affine::scale(scale)
        }
        ImageScaleMode::Crop => {
            let crop = paint.transform.map(Affine::new).unwrap_or(Affine::IDENTITY);
            let layer_from_unit_image = if crop.determinant().abs() > 1e-12 {
                crop.inverse()
            } else {
                Affine::IDENTITY
            };
            Affine::scale_non_uniform(layer.width, layer.height)
                * layer_from_unit_image
                * Affine::scale_non_uniform(1.0 / shown_width, 1.0 / shown_height)
        }
        ImageScaleMode::Tile => Affine::scale(if paint.scale > 0.0 { paint.scale } else { 1.0 }),
    };
    placed * rotation
}

fn image_source(
    paint: &ImagePaint,
    placement: Placement,
    opacity: f64,
    images: &ImageCache,
) -> Option<Source> {
    let image = images.get(&paint.asset, &paint.filters)?;
    let image_size = Size::new(f64::from(image.width()), f64::from(image.height()));
    let to_layer = image_placement(paint, image_size, placement.size);
    let to_surface = placement.to_surface * to_layer;
    let density = to_surface.determinant().abs().sqrt();
    if !density.is_finite() || density == 0.0 {
        return None;
    }
    let level = image.level_for(density);
    let level_pixmap = &image.levels[level];
    let level_scale = Affine::scale_non_uniform(
        image_size.width / f64::from(level_pixmap.width()),
        image_size.height / f64::from(level_pixmap.height()),
    );
    let level_density = density * f64::from(1u32 << level);
    let quality = if level_density > 1.0 + 1e-6 {
        FilterQuality::Bicubic
    } else {
        FilterQuality::Bilinear
    };
    let (spread, limit) = match paint.mode {
        ImageScaleMode::Tile => (SpreadMode::Repeat, None),
        ImageScaleMode::Fill => (SpreadMode::Pad, None),
        ImageScaleMode::Fit | ImageScaleMode::Crop => {
            let mut quad = rect_path(Rect::from_origin_size(Point::ORIGIN, image_size));
            quad.apply_affine(to_surface);
            (SpreadMode::Pad, Some(quad))
        }
    };
    Some(Source {
        fill: Fill::Image {
            transform: to_skia_transform(to_surface * level_scale),
            image,
            level,
            quality,
            spread,
            opacity: opacity as f32,
        },
        limit,
    })
}
