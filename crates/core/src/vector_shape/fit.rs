//! Fitting cubic curves to sequences of points, after Philip Schneider's
//! "An Algorithm for Automatically Fitting Digitized Curves" (Graphics Gems,
//! 1990): least squares for the handle lengths with fixed end tangents,
//! Newton steps to improve the parameterization, and splitting at the worst
//! point when one curve is not enough.

use kurbo::{CubicBez, ParamCurve, ParamCurveDeriv, Point, Vec2};

/// Smooth curves through `points`, in order, that stay within `tolerance`
/// of every point. Consecutive curves share their end tangents. Fewer than
/// two distinct points give no curves.
pub(super) fn fit_curve(points: &[Point], tolerance: f64) -> Vec<CubicBez> {
    let mut distinct: Vec<Point> = Vec::with_capacity(points.len());
    for point in points {
        if distinct
            .last()
            .is_none_or(|last| last.distance(*point) > tolerance * 0.05)
        {
            distinct.push(*point);
        }
    }
    let mut curves = Vec::new();
    if distinct.len() < 2 {
        return curves;
    }
    let last = distinct.len() - 1;
    let start = direction(distinct[0], distinct[1]);
    let end = direction(distinct[last], distinct[last - 1]);
    fit_recursive(&distinct, start, end, tolerance * tolerance, &mut curves);
    curves
}

/// One cubic curve from the first to the last of `points` that follows them
/// as closely as one curve can. Its handles point along `start_handle` and
/// `end_handle` (relative to the end points) when those are not zero, and
/// along the first and last steps of the points otherwise.
pub(super) fn fit_through(points: &[Point], start_handle: Vec2, end_handle: Vec2) -> CubicBez {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return CubicBez::new(Point::ORIGIN, Point::ORIGIN, Point::ORIGIN, Point::ORIGIN);
    };
    if points.len() < 3 {
        return straight(*first, *last);
    }
    let start = if start_handle.hypot() > 0.0 {
        start_handle.normalize()
    } else {
        direction(points[0], points[1])
    };
    let end = if end_handle.hypot() > 0.0 {
        end_handle.normalize()
    } else {
        direction(points[points.len() - 1], points[points.len() - 2])
    };
    let mut parameters = chord_lengths(points);
    let mut curve = generate(points, &parameters, start, end);
    for _ in 0..4 {
        parameters = reparameterize(points, &parameters, curve);
        curve = generate(points, &parameters, start, end);
    }
    curve
}

fn fit_recursive(points: &[Point], start: Vec2, end: Vec2, error: f64, out: &mut Vec<CubicBez>) {
    let last = points.len() - 1;
    if points.len() == 2 {
        let length = points[0].distance(points[1]) / 3.0;
        out.push(CubicBez::new(
            points[0],
            points[0] + start * length,
            points[1] + end * length,
            points[1],
        ));
        return;
    }
    let mut parameters = chord_lengths(points);
    let mut curve = generate(points, &parameters, start, end);
    let (mut worst, mut split) = max_error(points, &parameters, curve);
    if worst < error {
        out.push(curve);
        return;
    }
    if worst < error * 4.0 {
        for _ in 0..8 {
            parameters = reparameterize(points, &parameters, curve);
            curve = generate(points, &parameters, start, end);
            (worst, split) = max_error(points, &parameters, curve);
            if worst < error {
                out.push(curve);
                return;
            }
        }
    }
    let split = split.clamp(1, last - 1);
    let mut center = points[split - 1] - points[split + 1];
    if center.hypot() < f64::EPSILON {
        let step = points[split] - points[split - 1];
        center = Vec2::new(-step.y, step.x);
    }
    let center = if center.hypot() > 0.0 {
        center.normalize()
    } else {
        start
    };
    fit_recursive(&points[..=split], start, center, error, out);
    fit_recursive(&points[split..], -center, end, error, out);
}

/// The least-squares cubic through the end points of `points` with handles
/// along `start` and `end`, for the given parameter of each point.
fn generate(points: &[Point], parameters: &[f64], start: Vec2, end: Vec2) -> CubicBez {
    let (first, last) = (points[0], points[points.len() - 1]);
    let mut c = [[0.0; 2]; 2];
    let mut x = [0.0; 2];
    for (point, &u) in points.iter().zip(parameters) {
        let a1 = start * (3.0 * u * (1.0 - u) * (1.0 - u));
        let a2 = end * (3.0 * u * u * (1.0 - u));
        c[0][0] += a1.dot(a1);
        c[0][1] += a1.dot(a2);
        c[1][1] += a2.dot(a2);
        let base = first.to_vec2() * ((1.0 - u).powi(3) + 3.0 * u * (1.0 - u).powi(2))
            + last.to_vec2() * (3.0 * u * u * (1.0 - u) + u.powi(3));
        let rest = point.to_vec2() - base;
        x[0] += a1.dot(rest);
        x[1] += a2.dot(rest);
    }
    c[1][0] = c[0][1];
    let determinant = c[0][0] * c[1][1] - c[1][0] * c[0][1];
    let (alpha_start, alpha_end) = if determinant.abs() > 1e-12 {
        (
            (x[0] * c[1][1] - x[1] * c[0][1]) / determinant,
            (c[0][0] * x[1] - c[1][0] * x[0]) / determinant,
        )
    } else {
        (0.0, 0.0)
    };
    let length = first.distance(last);
    let minimum = length * 1e-6;
    // Degenerate or backwards handles: fall back to a third of the chord.
    let (alpha_start, alpha_end) = if alpha_start < minimum || alpha_end < minimum {
        (length / 3.0, length / 3.0)
    } else {
        (alpha_start, alpha_end)
    };
    CubicBez::new(
        first,
        first + start * alpha_start,
        last + end * alpha_end,
        last,
    )
}

/// The squared distance of the point that strays furthest from `curve`, and
/// its index.
fn max_error(points: &[Point], parameters: &[f64], curve: CubicBez) -> (f64, usize) {
    let mut worst = (0.0, points.len() / 2);
    for (index, (point, &u)) in points.iter().zip(parameters).enumerate().skip(1) {
        let distance = curve.eval(u).distance_squared(*point);
        if distance >= worst.0 {
            worst = (distance, index);
        }
    }
    worst
}

/// Better parameters: one Newton step on each point's distance to `curve`.
fn reparameterize(points: &[Point], parameters: &[f64], curve: CubicBez) -> Vec<f64> {
    let first = curve.deriv();
    let second = first.deriv();
    points
        .iter()
        .zip(parameters)
        .map(|(point, &u)| {
            let difference = curve.eval(u) - *point;
            let d1 = first.eval(u).to_vec2();
            let d2 = second.eval(u).to_vec2();
            let numerator = difference.dot(d1);
            let denominator = d1.dot(d1) + difference.dot(d2);
            if denominator.abs() < 1e-12 {
                u
            } else {
                (u - numerator / denominator).clamp(0.0, 1.0)
            }
        })
        .collect()
}

/// Parameters proportional to distance along the polyline.
fn chord_lengths(points: &[Point]) -> Vec<f64> {
    let mut parameters = Vec::with_capacity(points.len());
    let mut total = 0.0;
    parameters.push(0.0);
    for pair in points.windows(2) {
        total += pair[0].distance(pair[1]);
        parameters.push(total);
    }
    if total > 0.0 {
        for parameter in &mut parameters {
            *parameter /= total;
        }
    }
    parameters
}

/// The unit direction from `from` toward `to`; zero if they coincide.
fn direction(from: Point, to: Point) -> Vec2 {
    let step = to - from;
    if step.hypot() > 0.0 {
        step.normalize()
    } else {
        Vec2::ZERO
    }
}

fn straight(from: Point, to: Point) -> CubicBez {
    CubicBez::new(from, from.lerp(to, 1.0 / 3.0), from.lerp(to, 2.0 / 3.0), to)
}
