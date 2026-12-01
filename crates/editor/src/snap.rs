//! Smart guides: where moving or resized bounds should snap, and the guide
//! lines and equal-spacing marks to draw while they do. Pure functions; the
//! move and resize tools call them on every pointer move.

use kurbo::{Point, Rect, Vec2};
use misketch_core::{Document, NodeId, NodeKind};

/// A snapped move: the offset to add to the moving bounds, and what to
/// draw (DESIGN.md §8: 1px `--danger` lines).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
    /// Add this to the moving bounds; zero on an axis that did not snap.
    pub offset: Vec2,
    /// Alignment guides between the snapped bounds and the layers they line
    /// up with, in page coordinates.
    pub guides: Vec<Segment>,
    /// Gaps of equal size around the snapped bounds, in page coordinates.
    /// All gaps on one axis have the same length.
    pub gaps: Vec<Segment>,
}

/// A line segment in page coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    /// One end.
    pub from: Point,
    /// The other end.
    pub to: Point,
}

/// Snaps `moving` (page-space bounds) to the edges, centers and spacing of
/// `candidates`, if any is within `threshold` page pixels on an axis.
/// Each axis snaps independently to its nearest target.
///
/// To snap a resize, pass the dragged edge as a zero-width (or
/// zero-height) rectangle.
pub fn snap(moving: Rect, candidates: &[Rect], threshold: f64) -> Snap {
    let x = snap_axis(moving, candidates, threshold, Axis::X);
    let y = snap_axis(moving, candidates, threshold, Axis::Y);
    let offset = Vec2::new(x.unwrap_or(0.0), y.unwrap_or(0.0));
    let snapped = moving + offset;
    let mut result = Snap {
        offset,
        ..Snap::default()
    };
    for (axis, snapped_axis) in [(Axis::X, x.is_some()), (Axis::Y, y.is_some())] {
        if snapped_axis {
            result.guides.extend(guides(snapped, candidates, axis));
            result.gaps.extend(equal_gaps(snapped, candidates, axis));
        }
    }
    result
}

/// The offset that puts the top-left corner of `bounds` on whole pixels,
/// for pixel-grid snapping. Apply it after [`snap`] on axes that did not
/// snap to a layer.
pub fn snap_to_pixels(bounds: Rect) -> Vec2 {
    Vec2::new(bounds.x0.round() - bounds.x0, bounds.y0.round() - bounds.y0)
}

/// The page-space bounds that layers being moved can snap to: their
/// visible siblings and their parent (unless the parent is the page).
/// The moving layers themselves are excluded.
pub fn candidates(document: &Document, moving: &[NodeId]) -> Vec<Rect> {
    let mut parents: Vec<NodeId> = moving
        .iter()
        .filter_map(|id| document.parent(*id))
        .collect();
    parents.sort();
    parents.dedup();
    let mut bounds = Vec::new();
    for parent in parents {
        if document
            .node(parent)
            .is_some_and(|node| node.kind != NodeKind::Page)
        {
            bounds.push(document.world_bounds(parent));
        }
        bounds.extend(
            document
                .children(parent)
                .iter()
                .filter(|sibling| !moving.contains(sibling))
                .filter(|sibling| document.node(**sibling).is_some_and(|node| node.visible))
                .map(|sibling| document.world_bounds(*sibling)),
        );
    }
    bounds
}

/// Below this, two positions are the same.
const EPSILON: f64 = 0.01;

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    X,
    Y,
}

/// A rectangle seen along one axis: its extent on the axis and across it.
#[derive(Clone, Copy)]
struct Spans {
    along: (f64, f64),
    across: (f64, f64),
}

impl Axis {
    fn spans(self, rect: Rect) -> Spans {
        match self {
            Axis::X => Spans {
                along: (rect.x0, rect.x1),
                across: (rect.y0, rect.y1),
            },
            Axis::Y => Spans {
                along: (rect.y0, rect.y1),
                across: (rect.x0, rect.x1),
            },
        }
    }

    /// A segment at `along` on this axis, spanning `across`.
    fn line(self, along: f64, across: (f64, f64)) -> Segment {
        match self {
            Axis::X => Segment {
                from: Point::new(along, across.0),
                to: Point::new(along, across.1),
            },
            Axis::Y => Segment {
                from: Point::new(across.0, along),
                to: Point::new(across.1, along),
            },
        }
    }

    /// A segment along this axis from `start` to `end`, at `across`.
    fn gap(self, start: f64, end: f64, across: f64) -> Segment {
        match self {
            Axis::X => Segment {
                from: Point::new(start, across),
                to: Point::new(end, across),
            },
            Axis::Y => Segment {
                from: Point::new(across, start),
                to: Point::new(across, end),
            },
        }
    }
}

fn anchors((min, max): (f64, f64)) -> [f64; 3] {
    [min, (min + max) / 2.0, max]
}

fn overlaps(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// The nearest snapping offset on one axis within `threshold`.
fn snap_axis(moving: Rect, candidates: &[Rect], threshold: f64, axis: Axis) -> Option<f64> {
    let spans = axis.spans(moving);
    let mut deltas = Vec::new();
    for candidate in candidates {
        let target = axis.spans(*candidate);
        for from in anchors(spans.along) {
            for to in anchors(target.along) {
                deltas.push(to - from);
            }
        }
    }
    deltas.extend(spacing_deltas(moving, candidates, axis));
    deltas
        .into_iter()
        .filter(|delta| delta.abs() <= threshold)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
}

/// Candidates in the same row (or column) as `moving`, split into those
/// before and after it along the axis, nearest first.
fn neighbors(moving: Rect, candidates: &[Rect], axis: Axis) -> (Vec<Spans>, Vec<Spans>) {
    let spans = axis.spans(moving);
    let center = (spans.along.0 + spans.along.1) / 2.0;
    let mut before = Vec::new();
    let mut after = Vec::new();
    for candidate in candidates {
        let target = axis.spans(*candidate);
        if !overlaps(target.across, spans.across) {
            continue;
        }
        if target.along.1 <= center {
            before.push(target);
        } else if target.along.0 >= center {
            after.push(target);
        }
    }
    before.sort_by(|a, b| b.along.1.total_cmp(&a.along.1));
    after.sort_by(|a, b| a.along.0.total_cmp(&b.along.0));
    (before, after)
}

/// Offsets that would make the gaps around `moving` equal: centered
/// between its nearest neighbors, or repeating the gap between a neighbor
/// and the layer beyond it.
fn spacing_deltas(moving: Rect, candidates: &[Rect], axis: Axis) -> Vec<f64> {
    let spans = axis.spans(moving);
    let size = spans.along.1 - spans.along.0;
    let (before, after) = neighbors(moving, candidates, axis);
    let mut deltas = Vec::new();
    if let (Some(previous), Some(next)) = (before.first(), after.first()) {
        let gap = (next.along.0 - previous.along.1 - size) / 2.0;
        if gap >= 0.0 {
            deltas.push(previous.along.1 + gap - spans.along.0);
        }
    }
    if let [nearest, beyond, ..] = before.as_slice() {
        let gap = nearest.along.0 - beyond.along.1;
        if gap > 0.0 {
            deltas.push(nearest.along.1 + gap - spans.along.0);
        }
    }
    if let [nearest, beyond, ..] = after.as_slice() {
        let gap = beyond.along.0 - nearest.along.1;
        if gap > 0.0 {
            deltas.push(nearest.along.0 - gap - spans.along.1);
        }
    }
    deltas
}

/// Guide lines for every edge or center of `snapped` that lines up with a
/// candidate's, spanning both rectangles.
fn guides(snapped: Rect, candidates: &[Rect], axis: Axis) -> Vec<Segment> {
    let spans = axis.spans(snapped);
    let mut lines = Vec::new();
    for candidate in candidates {
        let target = axis.spans(*candidate);
        for from in anchors(spans.along) {
            if anchors(target.along)
                .iter()
                .any(|to| (to - from).abs() < EPSILON)
            {
                let across = (
                    spans.across.0.min(target.across.0),
                    spans.across.1.max(target.across.1),
                );
                lines.push(axis.line(from, across));
            }
        }
    }
    lines
}

/// Gap marks when `snapped` sits at equal distance from its neighbors, or
/// at the same distance as a neighbor from the layer beyond it.
fn equal_gaps(snapped: Rect, candidates: &[Rect], axis: Axis) -> Vec<Segment> {
    let spans = axis.spans(snapped);
    let (before, after) = neighbors(snapped, candidates, axis);
    let mark = |first: Spans, second: Spans| {
        let low = first.across.0.max(second.across.0);
        let high = first.across.1.min(second.across.1);
        axis.gap(first.along.1, second.along.0, (low + high) / 2.0)
    };
    let gap_before = before
        .first()
        .map(|previous| spans.along.0 - previous.along.1);
    let gap_after = after.first().map(|next| next.along.0 - spans.along.1);
    let mut marks = Vec::new();
    if let (Some(previous), Some(next), Some(a), Some(b)) =
        (before.first(), after.first(), gap_before, gap_after)
        && a > 0.0
        && (a - b).abs() < EPSILON
    {
        marks.push(mark(*previous, spans));
        marks.push(mark(spans, *next));
    }
    if let ([nearest, beyond, ..], Some(gap)) = (before.as_slice(), gap_before)
        && gap > 0.0
        && (nearest.along.0 - beyond.along.1 - gap).abs() < EPSILON
    {
        marks.push(mark(*beyond, *nearest));
        marks.push(mark(*nearest, spans));
    }
    if let ([nearest, beyond, ..], Some(gap)) = (after.as_slice(), gap_after)
        && gap > 0.0
        && (beyond.along.0 - nearest.along.1 - gap).abs() < EPSILON
    {
        marks.push(mark(spans, *nearest));
        marks.push(mark(*nearest, *beyond));
    }
    marks
}
