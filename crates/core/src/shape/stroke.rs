//! What a layer's stroke covers: the stroked outline (with its alignment),
//! per-side rings on boxes, and arrowhead markers on open paths.

use kurbo::{
    BezPath, Cap, Ellipse, Join, PathEl, Point, Rect, RoundedRect, RoundedRectRadii, Shape, Stroke,
    Vec2,
};

use super::{CURVE_TOLERANCE, Outline, boolean, has_box_outline, is_closed};
use crate::{BooleanOp, FillRule, Node, StrokeAlign, StrokeCap, StrokeJoin, StrokeMarker};

/// A layer's stroke as drawable pieces in its local coordinates, from
/// [`super::stroke_geometry`]. Every piece is painted with the layer's stroke
/// paints; the layer's paints themselves are not consulted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrokeGeometry {
    /// The outline to stroke (all of the layer's outline paths merged), the
    /// width to stroke it with using the layer's caps, joins, miter limit and
    /// dashes, and the part of that stroke that is visible. `None` when the
    /// outline is not stroked (per-side weights, zero weight).
    pub outline: Option<OutlineStroke>,
    /// Regions to fill with the non-zero rule: per-side rings and filled
    /// arrowheads.
    pub fills: Vec<BezPath>,
    /// Open polylines to stroke with the layer's weight and caps, mitered and
    /// undashed: line arrowheads.
    pub lines: Vec<BezPath>,
}

/// How to stroke a layer's outline. See [`StrokeGeometry::outline`].
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineStroke {
    /// The path to stroke.
    pub path: BezPath,
    /// The stroke width: the weight, doubled for inside and outside strokes,
    /// whose other half is clipped away.
    pub width: f64,
    /// Which part of the stroked area is visible.
    pub clip: StrokeClip,
}

/// Which part of a stroked outline is visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StrokeClip {
    /// All of it.
    None,
    /// Only the part inside the filled outline.
    Inside,
    /// Only the part outside the filled outline.
    Outside,
}

impl StrokeGeometry {
    /// The stroke of `node`, whose outline is `outline`.
    pub(crate) fn of(node: &Node, outline: &Outline) -> Self {
        let style = &node.stroke;
        let mut merged = BezPath::new();
        for path in &outline.paths {
            merged.extend(path.path.iter());
        }
        if merged.segments().next().is_none() {
            return Self::default();
        }
        if let (Some(sides), true) = (style.side_weights, has_box_outline(node.kind)) {
            let weights = [sides.top, sides.right, sides.bottom, sides.left].map(|w| w.max(0.0));
            if weights.iter().all(|weight| *weight == 0.0) {
                return Self::default();
            }
            return Self {
                outline: None,
                fills: vec![side_ring(node, weights)],
                lines: Vec::new(),
            };
        }
        let weight = style.weight;
        if weight <= 0.0 {
            return Self::default();
        }
        let open = !is_closed(&merged) || node.kind == crate::NodeKind::Line;
        let (width, clip) = match (open, style.align) {
            (true, _) | (false, StrokeAlign::Center) => (weight, StrokeClip::None),
            (false, StrokeAlign::Inside) => (2.0 * weight, StrokeClip::Inside),
            (false, StrokeAlign::Outside) => (2.0 * weight, StrokeClip::Outside),
        };
        let mut geometry = Self {
            outline: None,
            fills: Vec::new(),
            lines: Vec::new(),
        };
        if open {
            if let Some((tip, direction)) = start_tangent(&merged) {
                geometry.add_marker(style.start_marker, tip, direction, weight);
            }
            if let Some((tip, direction)) = end_tangent(&merged) {
                geometry.add_marker(style.end_marker, tip, direction, weight);
            }
        }
        geometry.outline = Some(OutlineStroke {
            path: merged,
            width,
            clip,
        });
        geometry
    }

    /// The stroke of a vector network: every segment once, the layer's cap
    /// at points with one segment, joins where two meet, and at junctions of
    /// three or more, segments ending flush with corner joins filling the
    /// gaps wider than a half turn. Always centered on the segments.
    pub(crate) fn of_network(node: &Node, shape: &crate::VectorShape) -> Self {
        let weight = node.stroke.weight;
        if weight <= 0.0 {
            return Self::default();
        }
        let (chains, corners) = shape.network_strokes(weight * 2.0);
        let style = kurbo_stroke(node, weight);
        let mut region = BezPath::new();
        for (path, start_cap, end_cap) in chains {
            let mut chain_style = style.clone();
            if !start_cap {
                chain_style.start_cap = Cap::Butt;
            }
            if !end_cap {
                chain_style.end_cap = Cap::Butt;
            }
            let stroked = kurbo::stroke(&path, &chain_style, &Default::default(), CURVE_TOLERANCE);
            push_positive(&mut region, stroked);
        }
        let corner_style = style
            .with_caps(Cap::Butt)
            .with_dashes(0.0, std::iter::empty::<f64>());
        for corner in corners {
            let stroked =
                kurbo::stroke(&corner, &corner_style, &Default::default(), CURVE_TOLERANCE);
            push_positive(&mut region, stroked);
        }
        if region.elements().is_empty() {
            return Self::default();
        }
        Self {
            outline: None,
            fills: vec![region],
            lines: Vec::new(),
        }
    }

    /// Whether the stroke draws nothing.
    pub fn is_empty(&self) -> bool {
        self.outline.is_none() && self.fills.is_empty() && self.lines.is_empty()
    }

    /// The bounding box of everything the stroke covers. Dashes are ignored,
    /// which can only make the box larger.
    pub(crate) fn bounds(&self, node: &Node, fill_bounds: Option<Rect>) -> Option<Rect> {
        let mut bounds: Option<Rect> = None;
        let mut add = |rect: Rect| bounds = Some(bounds.map_or(rect, |bounds| bounds.union(rect)));
        if let Some(outline) = &self.outline {
            match outline.clip {
                // An inside stroke never leaves the filled outline.
                StrokeClip::Inside => {
                    if let Some(fill) = fill_bounds {
                        add(fill);
                    }
                }
                _ if is_smooth(node) => {
                    let reach = outline.width / 2.0;
                    add(outline.path.bounding_box().inflate(reach, reach));
                }
                // Expanding long paths would cost more than a frame while
                // points are dragged; their corners can at most stick out by
                // the miter (or square cap) length.
                _ if outline.path.elements().len() > EXACT_STROKE_BOUNDS_LIMIT => {
                    let miter = match node.stroke.join {
                        StrokeJoin::Miter => node.stroke.miter_limit.max(1.0),
                        _ => 1.0,
                    };
                    let cap = match node.stroke.cap {
                        StrokeCap::Square => std::f64::consts::SQRT_2,
                        _ => 1.0,
                    };
                    let reach = outline.width / 2.0 * miter.max(cap);
                    add(outline.path.bounding_box().inflate(reach, reach));
                }
                _ => {
                    let style = kurbo_stroke(node, outline.width)
                        .with_dashes(0.0, std::iter::empty::<f64>());
                    add(
                        kurbo::stroke(&outline.path, &style, &Default::default(), 0.1)
                            .bounding_box(),
                    );
                }
            }
        }
        for fill in &self.fills {
            add(fill.bounding_box());
        }
        let line_style = line_arrow_stroke(node);
        for line in &self.lines {
            add(kurbo::stroke(line, &line_style, &Default::default(), 0.1).bounding_box());
        }
        bounds
    }

    /// The area the stroke covers as a clean region (see `boolean`).
    /// `fill` is the layer's filled outline, which inside and outside strokes
    /// are clipped against.
    pub(crate) fn region(&self, node: &Node, fill: &Outline) -> BezPath {
        let mut parts = Vec::new();
        if let Some(outline) = &self.outline {
            let stroked = kurbo::stroke(
                &outline.path,
                &kurbo_stroke(node, outline.width),
                &Default::default(),
                CURVE_TOLERANCE,
            );
            let stroked = boolean::clean_region(&stroked, FillRule::NonZero);
            let fill_region = || {
                let regions = fill
                    .paths
                    .iter()
                    .map(|path| boolean::clean_region(&path.path, path.fill_rule))
                    .collect();
                boolean::combine(BooleanOp::Union, regions)
            };
            parts.push(match outline.clip {
                StrokeClip::None => stroked,
                StrokeClip::Inside => {
                    boolean::combine(BooleanOp::Intersect, vec![stroked, fill_region()])
                }
                StrokeClip::Outside => {
                    boolean::combine(BooleanOp::Subtract, vec![stroked, fill_region()])
                }
            });
        }
        for fill in &self.fills {
            parts.push(boolean::clean_region(fill, FillRule::NonZero));
        }
        let line_style = line_arrow_stroke(node);
        for line in &self.lines {
            let stroked = kurbo::stroke(line, &line_style, &Default::default(), CURVE_TOLERANCE);
            parts.push(boolean::clean_region(&stroked, FillRule::NonZero));
        }
        parts.retain(|part| !part.elements().is_empty());
        match parts.len() {
            0 => BezPath::new(),
            1 => parts.pop().unwrap_or_default(),
            _ => boolean::combine(BooleanOp::Union, parts),
        }
    }

    /// Whether `point` (local coordinates) is on the stroke, widened by
    /// `tolerance` local pixels. `inside_fill` tells whether the point is in
    /// the layer's filled outline, for aligned strokes.
    pub(crate) fn contains(
        &self,
        node: &Node,
        point: Point,
        tolerance: f64,
        inside_fill: impl Fn() -> bool,
    ) -> bool {
        if let Some(outline) = &self.outline {
            let reach = outline.width / 2.0 + tolerance;
            if let Some(distance) = distance_within(&outline.path, point, reach) {
                let hit = match outline.clip {
                    StrokeClip::None => true,
                    StrokeClip::Inside => distance <= tolerance || inside_fill(),
                    StrokeClip::Outside => distance <= tolerance || !inside_fill(),
                };
                if hit {
                    return true;
                }
            }
        }
        let widened = |path: &BezPath| distance_within(path, point, tolerance).is_some();
        if self
            .fills
            .iter()
            .any(|fill| fill.winding(point) != 0 || widened(fill))
        {
            return true;
        }
        let reach = node.stroke.weight.max(0.0) / 2.0 + tolerance;
        self.lines
            .iter()
            .any(|line| distance_within(line, point, reach).is_some())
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
                path = Ellipse::new(tip, (radius, radius), 0.0).to_path(CURVE_TOLERANCE);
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

/// Paths with more elements than this get conservative stroke bounds
/// instead of exact ones.
const EXACT_STROKE_BOUNDS_LIMIT: usize = 256;

/// How line arrowheads are stroked: the layer's weight and caps, with a
/// miter join at the tip and no dashes.
fn line_arrow_stroke(node: &Node) -> Stroke {
    kurbo_stroke(node, node.stroke.weight.max(0.0))
        .with_join(Join::Miter)
        .with_dashes(0.0, std::iter::empty::<f64>())
}

/// Adds a stroked piece to a region filled with the non-zero rule, turned so
/// that it adds coverage: pieces wound the other way would cancel where
/// they overlap.
fn push_positive(region: &mut BezPath, piece: BezPath) {
    let piece = if piece.area() < 0.0 {
        piece.reverse_subpaths()
    } else {
        piece
    };
    region.extend(piece);
}

/// Whether the node's outline has no corners for miters or caps to stick out
/// of, so its stroke is the outline grown by half the width.
fn is_smooth(node: &Node) -> bool {
    has_box_outline(node.kind)
        || (node.kind == crate::NodeKind::Ellipse && node.arc.sweep.abs() >= 360.0)
}

/// The node's stroke style at `width`, in kurbo's terms.
pub(crate) fn kurbo_stroke(node: &Node, width: f64) -> Stroke {
    let style = &node.stroke;
    let cap = match style.cap {
        StrokeCap::Butt => Cap::Butt,
        StrokeCap::Round => Cap::Round,
        StrokeCap::Square => Cap::Square,
    };
    let join = match style.join {
        StrokeJoin::Miter => Join::Miter,
        StrokeJoin::Bevel => Join::Bevel,
        StrokeJoin::Round => Join::Round,
    };
    let stroke = Stroke::new(width)
        .with_caps(cap)
        .with_join(join)
        .with_miter_limit(style.miter_limit.max(1.0));
    let dashes_valid =
        style.dashes.iter().all(|dash| *dash >= 0.0) && style.dashes.iter().sum::<f64>() > 0.0;
    if dashes_valid {
        stroke.with_dashes(0.0, &style.dashes)
    } else {
        stroke
    }
}

/// The distance from `point` to the nearest segment of `path`, if it is at
/// most `reach`.
pub(crate) fn distance_within(path: &BezPath, point: Point, reach: f64) -> Option<f64> {
    use kurbo::ParamCurveNearest;
    path.segments()
        .filter(|segment| {
            let bounds = segment.bounding_box().inflate(reach, reach);
            point.x >= bounds.x0
                && point.x <= bounds.x1
                && point.y >= bounds.y0
                && point.y <= bounds.y1
        })
        .map(|segment| segment.nearest(point, 1e-6).distance_sq.sqrt())
        .filter(|distance| *distance <= reach)
        .reduce(f64::min)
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
    let mut previous = Vec::new();
    for element in path.elements() {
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

/// The region covered by per-side strokes on a box: the box grown outward
/// and inward by each side's share of its weight, with corner radii grown
/// and shrunk to match, as a ring that fills with the non-zero rule.
fn side_ring(node: &Node, [top, right, bottom, left]: [f64; 4]) -> BezPath {
    let bounds = node.local_bounds();
    let (outset, inset) = match node.stroke.align {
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
    let [top_left, top_right, bottom_right, bottom_left] = node.corner_radii;
    let grow = |radius: f64, a: f64, b: f64, by: f64| {
        if radius > 0.0 {
            (radius + a.max(b) * by).max(0.0)
        } else {
            0.0
        }
    };
    let radii = |by: f64| {
        RoundedRectRadii::new(
            grow(top_left, top, left, by),
            grow(top_right, top, right, by),
            grow(bottom_right, bottom, right, by),
            grow(bottom_left, bottom, left, by),
        )
    };
    let mut ring = RoundedRect::from_rect(outer, radii(outset)).to_path(CURVE_TOLERANCE);
    if inner.width() > 0.0 && inner.height() > 0.0 {
        ring.extend(
            RoundedRect::from_rect(inner, radii(-inset))
                .to_path(CURVE_TOLERANCE)
                .reverse_subpaths(),
        );
    }
    ring
}
