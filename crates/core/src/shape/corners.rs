//! Rounded corners: rectangles with per-corner radii and corner smoothing,
//! and polygons with a uniform corner radius.

use kurbo::{Affine, Arc, BezPath, Point, Size, SvgArc, Vec2};

use super::CURVE_TOLERANCE;

/// A rectangle of `size` at the origin with corner radii in the order
/// top-left, top-right, bottom-right, bottom-left, and corner smoothing from
/// 0.0 (circular arcs) to 1.0 (Figma's fully smoothed "squircle" corners).
///
/// Radii that do not fit are reduced the way Figma does: each corner gets a
/// share of its two sides proportional to its radius, so a single large
/// corner can take up to the full shorter side while equal corners meet at
/// the middle. The path starts at the top-left and runs clockwise on screen.
pub(super) fn rounded_rect(size: Size, radii: [f64; 4], smoothing: f64) -> BezPath {
    let (width, height) = (size.width.max(0.0), size.height.max(0.0));
    let smoothing = smoothing.clamp(0.0, 1.0);
    let corners = distribute_radii(width, height, radii).map(|(radius, budget)| {
        let mut corner = SmoothCorner::new(radius, smoothing, budget);
        // Corners on a box with no area would only produce degenerate curves.
        if width == 0.0 || height == 0.0 {
            corner = SmoothCorner::SHARP;
        }
        corner
    });
    let [top_left, top_right, bottom_right, bottom_left] = corners;

    // Each corner is drawn in its own frame: walking clockwise, `along` points
    // down the edge that enters the corner and `across` down the edge leaving
    // it.
    let frames = [
        (top_right, Point::new(width, 0.0), Vec2::new(1.0, 0.0)),
        (bottom_right, Point::new(width, height), Vec2::new(0.0, 1.0)),
        (bottom_left, Point::new(0.0, height), Vec2::new(-1.0, 0.0)),
        (top_left, Point::ORIGIN, Vec2::new(0.0, -1.0)),
    ];
    let mut path = BezPath::new();
    path.move_to(Point::new(top_left.extent, 0.0));
    for (corner, vertex, along) in frames {
        let across = Vec2::new(-along.y, along.x);
        let start = vertex - along * corner.extent;
        let frame = Affine::new([along.x, along.y, across.x, across.y, start.x, start.y]);
        corner.append_to(&mut path, frame);
    }
    path.close_path();
    path
}

/// For each corner (top-left, top-right, bottom-right, bottom-left): the
/// radius that fits, and how much of each adjacent side the corner may use.
fn distribute_radii(width: f64, height: f64, radii: [f64; 4]) -> [(f64, f64); 4] {
    let mut radii = radii.map(|radius| if radius > 0.0 { radius } else { 0.0 });
    // Corner `i` meets corner `adjacent` along a side of length `side`.
    let neighbors = |corner: usize| -> [(usize, f64); 2] {
        match corner {
            0 => [(1, width), (3, height)],
            1 => [(0, width), (2, height)],
            2 => [(3, width), (1, height)],
            _ => [(2, width), (0, height)],
        }
    };
    let mut budgets: [Option<f64>; 4] = [None; 4];
    let mut order = [0, 1, 2, 3];
    order.sort_by(|a, b| radii[*b].total_cmp(&radii[*a]));
    for corner in order {
        let radius = radii[corner];
        let budget = neighbors(corner)
            .into_iter()
            .map(|(adjacent, side)| {
                let adjacent_radius = radii[adjacent];
                match budgets[adjacent] {
                    _ if radius == 0.0 && adjacent_radius == 0.0 => 0.0,
                    // The larger neighbor has already claimed its share.
                    Some(taken) => (side - taken).max(0.0),
                    None => radius / (radius + adjacent_radius) * side,
                }
            })
            .fold(f64::INFINITY, f64::min);
        budgets[corner] = Some(budget);
        radii[corner] = radius.min(budget);
    }
    std::array::from_fn(|corner| (radii[corner], budgets[corner].unwrap_or(0.0)))
}

/// One smoothed corner in its own frame: it starts at the origin heading
/// along +x and ends at `(extent, extent)` heading along +y, turning around a
/// circle of `radius` centered at `(extent - radius, radius)`.
///
/// This is the construction Figma uses for corner smoothing (as described by
/// its engineers and reproduced by the `figma-squircle` project): the circular
/// arc shrinks from 90° to 0° as smoothing grows, and two cubic curves ease
/// from each straight edge into it, starting up to `(1 + smoothing) × radius`
/// before the vertex.
#[derive(Clone, Copy, Debug)]
struct SmoothCorner {
    radius: f64,
    /// How far before the vertex the corner starts, along each edge.
    extent: f64,
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    /// Length of each leg of the circular arc's chord.
    arc_leg: f64,
}

impl SmoothCorner {
    const SHARP: Self = Self {
        radius: 0.0,
        extent: 0.0,
        a: 0.0,
        b: 0.0,
        c: 0.0,
        d: 0.0,
        arc_leg: 0.0,
    };

    /// A corner of `radius` with `smoothing` that may extend at most `budget`
    /// along each edge. When the smoothed curve would not fit, the easing
    /// curves are shortened rather than the smoothing reduced, which keeps
    /// the shape of the corner, as Figma does.
    fn new(radius: f64, smoothing: f64, budget: f64) -> Self {
        if radius <= 0.0 {
            return Self::SHARP;
        }
        let arc_degrees = 90.0 * (1.0 - smoothing);
        let arc_leg = (arc_degrees / 2.0).to_radians().sin() * radius * std::f64::consts::SQRT_2;
        let alpha = (90.0 - arc_degrees) / 2.0;
        let tangent_offset = radius * (alpha / 2.0).to_radians().tan();
        let beta = (45.0 * smoothing).to_radians();
        let c = tangent_offset * beta.cos();
        let d = c * beta.tan();
        let mut extent = (1.0 + smoothing) * radius;
        let mut b = (extent - arc_leg - c - d) / 3.0;
        let mut a = 2.0 * b;
        if extent > budget {
            let easing = (budget - d - arc_leg - c).max(0.0);
            b = b.min(easing - easing / 6.0);
            a = easing - b;
            extent = budget;
        }
        Self {
            radius,
            extent,
            a,
            b,
            c,
            d,
            arc_leg,
        }
    }

    /// Appends the corner, mapped through `frame`, to `path`, whose current
    /// point is somewhere before the corner on its incoming edge.
    fn append_to(&self, path: &mut BezPath, frame: Affine) {
        let point = |x: f64, y: f64| frame * Point::new(x, y);
        if self.radius <= 0.0 {
            path.line_to(point(0.0, 0.0));
            return;
        }
        let Self { a, b, c, d, .. } = *self;
        path.line_to(point(0.0, 0.0));
        path.curve_to(point(a, 0.0), point(a + b, 0.0), point(a + b + c, d));
        let arc_start = Point::new(a + b + c, d);
        let arc_end = arc_start + Vec2::new(self.arc_leg, self.arc_leg);
        if self.arc_leg > 0.0 {
            let arc = Arc::from_svg_arc(&SvgArc {
                from: arc_start,
                to: arc_end,
                radii: Vec2::new(self.radius, self.radius),
                x_rotation: 0.0,
                large_arc: false,
                sweep: true,
            });
            match arc {
                Some(arc) => {
                    for element in arc.append_iter(CURVE_TOLERANCE) {
                        path.push(frame * element);
                    }
                }
                None => path.line_to(frame * arc_end),
            }
        }
        let end_x = arc_end.x + d;
        path.curve_to(
            point(end_x, arc_end.y + c),
            point(end_x, arc_end.y + b + c),
            point(end_x, arc_end.y + a + b + c),
        );
    }
}

/// The closed polygon through `vertices` with every corner rounded by
/// `radius`. Radii that do not fit are reduced so that no two corners
/// overlap: each corner may use at most half of each adjacent edge.
pub(super) fn rounded_polygon(vertices: &[Point], radius: f64) -> BezPath {
    let mut path = BezPath::new();
    let count = vertices.len();
    if count < 3 || radius <= 0.0 {
        for (index, vertex) in vertices.iter().enumerate() {
            if index == 0 {
                path.move_to(*vertex);
            } else {
                path.line_to(*vertex);
            }
        }
        if count > 0 {
            path.close_path();
        }
        return path;
    }
    for index in 0..count {
        let previous = vertices[(index + count - 1) % count];
        let vertex = vertices[index];
        let next = vertices[(index + 1) % count];
        let (to_previous, to_next) = (previous - vertex, next - vertex);
        let (length_previous, length_next) = (to_previous.hypot(), to_next.hypot());
        let interior = if length_previous > 0.0 && length_next > 0.0 {
            (to_previous.dot(to_next) / (length_previous * length_next))
                .clamp(-1.0, 1.0)
                .acos()
        } else {
            0.0
        };
        let half_tan = (interior / 2.0).tan();
        // Straight-through and folded-back vertices have nothing to round.
        if !(1e-6..=std::f64::consts::PI - 1e-6).contains(&interior) {
            push_point(&mut path, vertex, index);
            continue;
        }
        let tangent_length = (radius / half_tan)
            .min(length_previous / 2.0)
            .min(length_next / 2.0);
        let corner_radius = tangent_length * half_tan;
        let arc_start = vertex + to_previous * (tangent_length / length_previous);
        let arc_end = vertex + to_next * (tangent_length / length_next);
        push_point(&mut path, arc_start, index);
        let turns_clockwise = (vertex - previous).cross(next - vertex) > 0.0;
        let arc = Arc::from_svg_arc(&SvgArc {
            from: arc_start,
            to: arc_end,
            radii: Vec2::new(corner_radius, corner_radius),
            x_rotation: 0.0,
            large_arc: false,
            sweep: turns_clockwise,
        });
        match arc {
            Some(arc) => path.extend(arc.append_iter(CURVE_TOLERANCE)),
            None => path.line_to(arc_end),
        }
    }
    path.close_path();
    path
}

fn push_point(path: &mut BezPath, point: Point, index: usize) {
    if index == 0 {
        path.move_to(point);
    } else {
        path.line_to(point);
    }
}
