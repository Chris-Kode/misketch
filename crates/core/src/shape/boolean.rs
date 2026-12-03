//! Path booleans on filled regions.
//!
//! Every region handled here is *clean*: closed, non-self-intersecting
//! contours whose outer boundaries run clockwise on screen and whose holes
//! run counterclockwise, so the non-zero rule fills exactly the region and
//! concatenating clean regions never cancels coverage. The sweep itself is
//! `linesweeper`, which keeps Bézier curves instead of flattening them.

use kurbo::{Affine, BezPath, PathEl};
use linesweeper::{BinaryOp, FillRule as SweepRule};

use crate::{BooleanOp, FillRule};

/// The region `path` fills under `fill_rule`, as a clean region. Open
/// subpaths are closed first, as filling them would.
pub(crate) fn clean_region(path: &BezPath, fill_rule: FillRule) -> BezPath {
    let rule = match fill_rule {
        FillRule::NonZero => SweepRule::NonZero,
        FillRule::EvenOdd => SweepRule::EvenOdd,
    };
    sweep(
        &close_subpaths(path),
        &BezPath::new(),
        rule,
        BinaryOp::Union,
    )
}

/// Combines clean regions, bottom first, the way Figma's boolean groups do:
/// union and exclude treat all operands alike, subtract removes every other
/// operand from the first, intersect keeps what all share. Returns a clean
/// region.
pub(crate) fn combine(op: BooleanOp, operands: Vec<BezPath>) -> BezPath {
    let mut operands = operands.into_iter();
    let Some(first) = operands.next() else {
        return BezPath::new();
    };
    match op {
        // Clean regions have winding 1 inside, so the winding of their
        // concatenation counts how many cover a point.
        BooleanOp::Union => {
            let all = concatenate(std::iter::once(first).chain(operands));
            sweep(&all, &BezPath::new(), SweepRule::NonZero, BinaryOp::Union)
        }
        BooleanOp::Exclude => {
            let all = concatenate(std::iter::once(first).chain(operands));
            sweep(&all, &BezPath::new(), SweepRule::EvenOdd, BinaryOp::Union)
        }
        BooleanOp::Subtract => {
            let rest = concatenate(operands);
            sweep(&first, &rest, SweepRule::NonZero, BinaryOp::Difference)
        }
        BooleanOp::Intersect => operands.fold(first, |kept, next| {
            sweep(&kept, &next, SweepRule::NonZero, BinaryOp::Intersection)
        }),
    }
}

/// A clean region moved by `transform`. Mirroring transforms reverse the
/// contours' direction, so they are reversed back to keep the region clean.
pub(crate) fn transform_region(region: &BezPath, transform: Affine) -> BezPath {
    let mut moved = transform * region;
    if transform.determinant() < 0.0 {
        moved = moved.reverse_subpaths();
    }
    moved
}

/// Concatenates paths into one.
pub(crate) fn concatenate(paths: impl IntoIterator<Item = BezPath>) -> BezPath {
    let mut all = BezPath::new();
    for path in paths {
        all.extend(path);
    }
    all
}

/// `path` with every subpath closed and lone move-tos dropped.
pub(crate) fn close_subpaths(path: &BezPath) -> BezPath {
    let mut closed = BezPath::new();
    let mut open = false;
    // Drawing after a close-path continues from the subpath's start.
    let mut start = None;
    for element in path.elements() {
        match element {
            PathEl::MoveTo(point) => {
                if open {
                    closed.close_path();
                    open = false;
                }
                start = Some(*point);
            }
            PathEl::ClosePath => {
                if open {
                    closed.close_path();
                    open = false;
                }
            }
            drawing => {
                let Some(start) = start else { continue };
                if !open {
                    closed.move_to(start);
                }
                closed.push(*drawing);
                open = true;
            }
        }
    }
    if open {
        closed.close_path();
    }
    closed
}

/// Runs the sweep. Inputs the sweep cannot handle (infinite or NaN
/// coordinates) produce an empty region rather than an error, since such
/// shapes draw nothing either.
fn sweep(a: &BezPath, b: &BezPath, rule: SweepRule, op: BinaryOp) -> BezPath {
    if a.elements().is_empty() && b.elements().is_empty() {
        return BezPath::new();
    }
    match linesweeper::binary_op(a, b, rule, op) {
        Ok(contours) => close_subpaths(&concatenate(
            contours.contours().map(|contour| contour.path.clone()),
        )),
        Err(_) => BezPath::new(),
    }
}
