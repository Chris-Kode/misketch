//! Conversions between the model's geometry (kurbo) and the rasterizer's
//! (tiny-skia), and small rectangle helpers.

use kurbo::{Affine, BezPath, PathEl, Rect, Shape};
use misketch_core::FillRule;

/// Flattening tolerance for shapes built here, in local pixels.
const TOLERANCE: f64 = 0.01;

/// Converts a kurbo path to a tiny-skia path; `None` if it encloses nothing
/// drawable (empty, or only move commands).
pub(crate) fn to_skia_path(path: &BezPath) -> Option<tiny_skia::Path> {
    let mut builder = tiny_skia::PathBuilder::new();
    for element in path.elements() {
        match *element {
            PathEl::MoveTo(p) => builder.move_to(p.x as f32, p.y as f32),
            PathEl::LineTo(p) => builder.line_to(p.x as f32, p.y as f32),
            PathEl::QuadTo(c, p) => builder.quad_to(c.x as f32, c.y as f32, p.x as f32, p.y as f32),
            PathEl::CurveTo(c1, c2, p) => builder.cubic_to(
                c1.x as f32,
                c1.y as f32,
                c2.x as f32,
                c2.y as f32,
                p.x as f32,
                p.y as f32,
            ),
            PathEl::ClosePath => builder.close(),
        }
    }
    builder.finish()
}

/// Converts a kurbo affine transform to tiny-skia's.
pub(crate) fn to_skia_transform(transform: Affine) -> tiny_skia::Transform {
    let [a, b, c, d, e, f] = transform.as_coeffs();
    tiny_skia::Transform::from_row(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32)
}

/// Converts a fill rule.
pub(crate) fn to_skia_fill_rule(rule: FillRule) -> tiny_skia::FillRule {
    match rule {
        FillRule::NonZero => tiny_skia::FillRule::Winding,
        FillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
    }
}

/// How much a transform scales lengths, at most (its largest singular value).
pub(crate) fn max_scale(transform: Affine) -> f64 {
    let [a, b, c, d, ..] = transform.as_coeffs();
    let sum = a * a + b * b + c * c + d * d;
    let det = a * d - b * c;
    let root = (sum * sum - 4.0 * det * det).max(0.0).sqrt();
    ((sum + root) / 2.0).sqrt()
}

/// The smallest rectangle containing both; an empty `Rect` acts as nothing.
pub(crate) fn union(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// A rectangle as a closed path.
pub(crate) fn rect_path(rect: Rect) -> BezPath {
    rect.to_path(TOLERANCE)
}

/// Whether two rectangles share some area.
pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}
