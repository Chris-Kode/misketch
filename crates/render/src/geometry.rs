//! Conversions between the model's geometry (kurbo) and the rasterizer's
//! (tiny-skia), and the geometry of strokes: alignment, per-side weights and
//! end markers, shared by the rasterizer and the SVG writer.

use kurbo::{
    Affine, BezPath, Ellipse, ParamCurve, PathEl, Point, Rect, RoundedRect, RoundedRectRadii,
    Shape, Vec2,
};
use misketch_core::{FillRule, Node, NodeKind, StrokeAlign, StrokeMarker};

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

/// Whether the path has a subpath that is not closed. Open paths ignore
/// stroke alignment and can carry end markers.
pub(crate) fn is_open(path: &BezPath) -> bool {
    let mut open = false;
    for element in path.elements() {
        match element {
            PathEl::MoveTo(_) => {
                if open {
                    return true;
                }
                open = true;
            }
            PathEl::ClosePath => open = false,
            _ => {}
        }
    }
    open
}

/// Where a stroke of the outline is visible relative to the filled area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StrokeClip {
    /// The whole stroke.
    None,
    /// Only the part inside the outline.
    Inside,
    /// Only the part outside the outline.
    Outside,
}

/// A layer's stroke turned into drawable pieces, in local coordinates. Every
/// piece is painted with the layer's stroke paints.
#[derive(Clone, Debug, Default)]
pub(crate) struct StrokeGeometry {
    /// Stroke the outline with this width (doubled for inside and outside
    /// strokes, which are then clipped).
    pub outline: Option<(f64, StrokeClip)>,
    /// Regions to fill with the non-zero rule: per-side rings, markers.
    pub fills: Vec<BezPath>,
    /// Open polylines to stroke with the stroke's weight: line arrows.
    pub lines: Vec<BezPath>,
}

impl StrokeGeometry {
    /// The stroke of `node` whose outline is `outline`. Empty when the layer
    /// has no visible stroke paint or a zero weight.
    pub(crate) fn of(node: &Node, outline: &BezPath) -> Self {
        let style = &node.stroke;
        let has_paint = node.strokes.iter().any(|paint| paint.visible);
        if !has_paint || outline.elements().is_empty() {
            return Self::default();
        }
        let has_box = matches!(
            node.kind,
            NodeKind::Rectangle
                | NodeKind::Frame
                | NodeKind::Section
                | NodeKind::Component
                | NodeKind::ComponentSet
                | NodeKind::Instance
        );
        if let (Some(sides), true) = (style.side_weights, has_box) {
            let weights = [sides.top, sides.right, sides.bottom, sides.left].map(|w| w.max(0.0));
            if weights.iter().all(|w| *w == 0.0) {
                return Self::default();
            }
            return Self {
                outline: None,
                fills: vec![side_ring(node, weights, style.align)],
                lines: Vec::new(),
            };
        }
        let weight = style.weight;
        if weight <= 0.0 {
            return Self::default();
        }
        let open = is_open(outline);
        let outline_stroke = match (open, style.align) {
            (true, _) | (false, StrokeAlign::Center) => (weight, StrokeClip::None),
            (false, StrokeAlign::Inside) => (weight * 2.0, StrokeClip::Inside),
            (false, StrokeAlign::Outside) => (weight * 2.0, StrokeClip::Outside),
        };
        let mut geometry = Self {
            outline: Some(outline_stroke),
            fills: Vec::new(),
            lines: Vec::new(),
        };
        if open {
            if let Some((tip, direction)) = start_tangent(outline) {
                geometry.add_marker(style.start_marker, tip, direction, weight);
            }
            if let Some((tip, direction)) = end_tangent(outline) {
                geometry.add_marker(style.end_marker, tip, direction, weight);
            }
        }
        geometry
    }

    /// Whether there is nothing to draw.
    pub(crate) fn is_empty(&self) -> bool {
        self.outline.is_none() && self.fills.is_empty() && self.lines.is_empty()
    }

    /// How far the stroke reaches outside the outline, in local pixels.
    pub(crate) fn reach(node: &Node) -> f64 {
        let style = &node.stroke;
        if !node.strokes.iter().any(|paint| paint.visible) {
            return 0.0;
        }
        let weight = match style.side_weights {
            Some(sides) => sides.top.max(sides.right).max(sides.bottom).max(sides.left),
            None => style.weight,
        }
        .max(0.0);
        let extent = match style.align {
            StrokeAlign::Inside => weight / 2.0,
            StrokeAlign::Center => weight / 2.0,
            StrokeAlign::Outside => weight,
        };
        let miter = match style.join {
            misketch_core::StrokeJoin::Miter => style.miter_limit.max(1.0),
            _ => 1.0,
        };
        let markers =
            if style.start_marker != StrokeMarker::None || style.end_marker != StrokeMarker::None {
                marker_length(weight) * 1.5
            } else {
                0.0
            };
        (extent * miter * std::f64::consts::SQRT_2).max(markers)
    }

    fn add_marker(&mut self, marker: StrokeMarker, tip: Point, direction: Vec2, weight: f64) {
        let length = marker_length(weight);
        let forward = direction;
        let side = Vec2::new(-forward.y, forward.x);
        let mut path = BezPath::new();
        match marker {
            StrokeMarker::None => return,
            StrokeMarker::LineArrow => {
                let back = forward * length;
                let spread = side * length;
                path.move_to(tip - back + spread);
                path.line_to(tip);
                path.line_to(tip - back - spread);
                self.lines.push(path);
                return;
            }
            StrokeMarker::TriangleArrow => {
                let point = tip + forward * (length * 0.5);
                let base = tip - forward * (length * 0.5);
                path.move_to(point);
                path.line_to(base + side * (length * 0.55));
                path.line_to(base - side * (length * 0.55));
                path.close_path();
            }
            StrokeMarker::ReversedTriangle => {
                let point = tip - forward * length;
                path.move_to(point);
                path.line_to(tip + side * (length * 0.55));
                path.line_to(tip - side * (length * 0.55));
                path.close_path();
            }
            StrokeMarker::CircleArrow => {
                let radius = length * 0.4;
                path = Ellipse::new(tip, (radius, radius), 0.0).to_path(TOLERANCE);
            }
            StrokeMarker::DiamondArrow => {
                let half = length * 0.5;
                path.move_to(tip + forward * half);
                path.line_to(tip + side * half);
                path.line_to(tip - forward * half);
                path.line_to(tip - side * half);
                path.close_path();
            }
        }
        self.fills.push(path);
    }
}

/// The length of an arrowhead for a stroke of `weight`.
fn marker_length(weight: f64) -> f64 {
    weight * 2.5 + 4.0
}

/// The first point of the path and the unit direction pointing away from the
/// path there.
fn start_tangent(path: &BezPath) -> Option<(Point, Vec2)> {
    let mut elements = path.elements().iter();
    let PathEl::MoveTo(start) = *elements.next()? else {
        return None;
    };
    for element in elements {
        let toward = match *element {
            PathEl::LineTo(p) => [p, p, p],
            PathEl::QuadTo(c, p) => [c, p, p],
            PathEl::CurveTo(c1, c2, p) => [c1, c2, p],
            _ => return None,
        };
        if let Some(other) = toward.into_iter().find(|p| p.distance(start) > 1e-9) {
            return Some((start, (start - other).normalize()));
        }
    }
    None
}

/// The last point of the path's last subpath and the unit direction pointing
/// away from the path there.
fn end_tangent(path: &BezPath) -> Option<(Point, Vec2)> {
    let elements = path.elements();
    let mut previous = Vec::new();
    for element in elements {
        match *element {
            PathEl::MoveTo(p) => {
                previous.clear();
                previous.push(p);
            }
            PathEl::LineTo(p) => previous.push(p),
            PathEl::QuadTo(c, p) => previous.extend([c, p]),
            PathEl::CurveTo(c1, c2, p) => previous.extend([c1, c2, p]),
            PathEl::ClosePath => previous.clear(),
        }
    }
    let end = *previous.last()?;
    let other = previous.iter().rev().find(|p| p.distance(end) > 1e-9)?;
    Some((end, (end - *other).normalize()))
}

/// The region covered by per-side strokes on a box, as an even-odd ring
/// expressed with opposite windings so it also fills with non-zero.
fn side_ring(node: &Node, [top, right, bottom, left]: [f64; 4], align: StrokeAlign) -> BezPath {
    let bounds = node.local_bounds();
    let (outset, inset) = match align {
        StrokeAlign::Inside => (0.0, 1.0),
        StrokeAlign::Center => (0.5, 0.5),
        StrokeAlign::Outside => (1.0, 0.0),
    };
    let outer = Rect::new(
        bounds.x0 - left * outset,
        bounds.y0 - top * outset,
        bounds.x1 + right * outset,
        bounds.y1 + bottom * outset,
    );
    let inner = Rect::new(
        bounds.x0 + left * inset,
        bounds.y0 + top * inset,
        bounds.x1 - right * inset,
        bounds.y1 - bottom * inset,
    );
    let [tl, tr, br, bl] = node.corner_radii;
    let grow = |radius: f64, a: f64, b: f64, by: f64| {
        if radius > 0.0 {
            (radius + a.max(b) * by).max(0.0)
        } else {
            0.0
        }
    };
    let outer_radii = RoundedRectRadii::new(
        grow(tl, top, left, outset),
        grow(tr, top, right, outset),
        grow(br, bottom, right, outset),
        grow(bl, bottom, left, outset),
    );
    let inner_radii = RoundedRectRadii::new(
        grow(tl, top, left, -inset),
        grow(tr, top, right, -inset),
        grow(br, bottom, right, -inset),
        grow(bl, bottom, left, -inset),
    );
    let mut ring = RoundedRect::from_rect(outer, outer_radii).to_path(TOLERANCE);
    if inner.width() > 0.0 && inner.height() > 0.0 {
        ring.extend(reversed(
            &RoundedRect::from_rect(inner, inner_radii).to_path(TOLERANCE),
        ));
    }
    ring
}

/// The same closed subpaths traversed in the opposite direction.
fn reversed(path: &BezPath) -> BezPath {
    let segments: Vec<_> = path.segments().collect();
    let mut out = BezPath::new();
    let Some(last) = segments.last() else {
        return out;
    };
    out.move_to(last.end());
    for segment in segments.iter().rev() {
        match segment.reverse() {
            kurbo::PathSeg::Line(line) => out.line_to(line.p1),
            kurbo::PathSeg::Quad(quad) => out.quad_to(quad.p1, quad.p2),
            kurbo::PathSeg::Cubic(cubic) => out.curve_to(cubic.p1, cubic.p2, cubic.p3),
        }
    }
    out.close_path();
    out
}

/// A rectangle as a closed path.
pub(crate) fn rect_path(rect: Rect) -> BezPath {
    rect.to_path(TOLERANCE)
}

/// Whether two rectangles share some area.
pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}
