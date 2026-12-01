//! Which nodes are under a point or inside a rectangle on a page.
//!
//! Both queries report geometry only. Selection rules (skipping locked
//! layers, selecting a group instead of its child, frames needing to be
//! fully enclosed by a marquee) belong to the editor, which gets enough
//! information here to apply them.

use kurbo::{Line, ParamCurve, ParamCurveNearest, Point, Rect, Shape};

use crate::page_index::{Located, Placed, Role};
use crate::shape::{OutlinePath, is_closed, side_weight_ring};
use crate::{Document, NodeId, NodeKind, StrokeAlign, derived};

/// A node under a point, from [`Document::hit_test`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The node.
    pub id: NodeId,
    /// What part of it is under the point.
    pub part: HitPart,
}

/// What part of a node is under a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HitPart {
    /// The node's stroke, widened by the tolerance.
    Stroke,
    /// The inside of the node's outline where it has a visible fill; for
    /// text, anywhere in the text box. Children of boolean groups and masks
    /// count as filled, since their shape is what they contribute.
    Fill,
    /// Inside the node's box but on nothing it draws: an empty frame, a
    /// group between its children, a shape without fills.
    Box,
}

/// A node touched by a rectangle, from [`Document::nodes_in_rect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectHit {
    /// The node.
    pub id: NodeId,
    /// Whether the node's box (and outline) lies entirely inside the
    /// rectangle.
    pub enclosed: bool,
}

impl Document {
    /// The nodes on `page` under `point` (page coordinates), topmost first,
    /// each with the part that was hit.
    ///
    /// Hidden nodes, and anything outside a clipping frame or mask above it,
    /// are never hit. Fills are hit inside the real outline; strokes within
    /// their width (honoring alignment) plus `tolerance`, which is in page
    /// pixels and lets thin strokes and lines be grabbed (pass the desired
    /// screen distance divided by the zoom). Ancestors are listed after
    /// their descendants, including those only hit on their box.
    ///
    /// Empty if `page` is not a page. Fast enough to call on every pointer
    /// move: nodes are rejected by bounding box first and geometry is cached.
    pub fn hit_test(&self, page: NodeId, point: Point, tolerance: f64) -> Vec<Hit> {
        let mut hits = Vec::new();
        if let Some(index) = derived::page_index(self, page) {
            let tolerance = tolerance.max(0.0);
            for (child, mask) in index.page().children().rev() {
                collect_hits(child, mask, point, tolerance, &mut hits);
            }
        }
        hits
    }

    /// The nodes on `page` whose geometry touches `rect` (page coordinates),
    /// topmost first: for a marquee selection.
    ///
    /// A node touches the rectangle when its outline (its box, for text) or
    /// the region it encloses overlaps it; a group when any of its children
    /// does. Parts hidden by a clipping frame or mask are left out, using
    /// the clips' bounding boxes. Every depth is listed, so the editor can
    /// pick the level it selects at; [`RectHit::enclosed`] tells whether the
    /// node is entirely inside.
    pub fn nodes_in_rect(&self, page: NodeId, rect: Rect) -> Vec<RectHit> {
        let mut hits = Vec::new();
        if let Some(index) = derived::page_index(self, page) {
            let rect = rect.abs();
            for (child, _) in index.page().children().rev() {
                collect_touching(child, rect, &mut hits);
            }
        }
        hits
    }
}

/// Appends the hits in `located`'s subtree, topmost first. `mask` is the
/// mask sibling that clips it, if any.
fn collect_hits(
    located: Located,
    mask: Option<Located>,
    point: Point,
    tolerance: f64,
    hits: &mut Vec<Hit>,
) {
    let near = |bounds: Option<Rect>| {
        bounds.is_some_and(|bounds| contains(bounds.inflate(tolerance, tolerance), point))
    };
    if !near(located.subtree_reach()) || mask.is_some_and(|mask| !mask.clip_contains(point)) {
        return;
    }
    if !located.placed.clips() || located.clip_contains(point) {
        for (child, mask) in located.children().rev() {
            collect_hits(child, mask, point, tolerance, hits);
        }
    }
    if near(located.own_reach())
        && let Some(part) = part_at(located, point, tolerance)
    {
        hits.push(Hit {
            id: located.placed.node.id(),
            part,
        });
    }
}

/// Appends the nodes in `located`'s subtree that touch `rect`, topmost
/// first, and returns whether the node itself does.
fn collect_touching(located: Located, rect: Rect, hits: &mut Vec<RectHit>) -> bool {
    if !located
        .subtree_reach()
        .is_some_and(|bounds| overlaps(bounds, rect))
    {
        return false;
    }
    let mut child_touches = false;
    for (child, _) in located.children().rev() {
        child_touches |= collect_touching(child, rect, hits);
    }
    let touches = if located.placed.node.kind == NodeKind::Group {
        child_touches
    } else {
        outline_touches(located, rect)
    };
    if touches {
        hits.push(RectHit {
            id: located.placed.node.id(),
            enclosed: encloses(rect, located),
        });
    }
    touches
}

/// The part of `located` under `point`, ignoring clips.
fn part_at(located: Located, point: Point, tolerance: f64) -> Option<HitPart> {
    let local = located.to_local(point)?;
    let tolerance = tolerance / located.scale();
    let placed = located.placed;
    let node = &placed.node;
    let fill_hit = || {
        placed
            .geometry
            .fill
            .paths
            .iter()
            .any(|path| path.covers(local))
    };
    let box_hit = || contains(node.local_bounds(), local);
    if placed.role != Role::Layer {
        return if fill_hit() {
            Some(HitPart::Fill)
        } else {
            box_hit().then_some(HitPart::Box)
        };
    }
    if node.strokes.iter().any(|paint| paint.visible) && on_stroke(placed, local, tolerance) {
        return Some(HitPart::Stroke);
    }
    let filled = node.kind == NodeKind::Text || node.fills.iter().any(|paint| paint.visible);
    if filled && fill_hit() {
        return Some(HitPart::Fill);
    }
    box_hit().then_some(HitPart::Box)
}

/// Whether `local` is on the node's stroke, widened by `tolerance` (both in
/// local units).
fn on_stroke(placed: &Placed, local: Point, tolerance: f64) -> bool {
    let node = &placed.node;
    if let Some((outer, inner)) = side_weight_ring(node) {
        return contains(outer.inflate(tolerance, tolerance), local)
            && !contains(inner.inset(tolerance), local);
    }
    let weight = node.stroke.weight;
    if weight <= 0.0 {
        return false;
    }
    placed.geometry.outline.paths.iter().any(|path| {
        let closed = node.kind != NodeKind::Line && is_closed(&path.path);
        let align = if closed {
            node.stroke.align
        } else {
            StrokeAlign::Center
        };
        let reach = match align {
            StrokeAlign::Center => weight / 2.0,
            StrokeAlign::Inside | StrokeAlign::Outside => weight,
        } + tolerance;
        let Some(distance) = distance_within(path, local, reach) else {
            return false;
        };
        match align {
            StrokeAlign::Center => true,
            StrokeAlign::Inside => distance <= tolerance || path.covers(local),
            StrokeAlign::Outside => distance <= tolerance || !path.covers(local),
        }
    })
}

/// The distance from `point` to the nearest segment of `path`, if it is at
/// most `reach`.
fn distance_within(path: &OutlinePath, point: Point, reach: f64) -> Option<f64> {
    path.path
        .segments()
        .filter(|segment| contains(segment.bounding_box().inflate(reach, reach), point))
        .map(|segment| segment.nearest(point, 1e-6).distance_sq.sqrt())
        .filter(|distance| *distance <= reach)
        .reduce(f64::min)
}

/// Whether the node's outline, or the region it encloses, overlaps `rect`
/// (page coordinates) inside the node's clips.
fn outline_touches(located: Located, rect: Rect) -> bool {
    let rect = match located.clip_bounds {
        Some(clip) if !overlaps(rect, clip) => return false,
        Some(clip) => rect.intersect(clip),
        None => rect,
    };
    if located.to_local(Point::ORIGIN).is_none() {
        return false;
    }
    let from_page = located.to_page.inverse();
    if !located
        .own_reach()
        .is_some_and(|bounds| overlaps(bounds, rect))
    {
        return false;
    }
    let corners = [
        Point::new(rect.x0, rect.y0),
        Point::new(rect.x1, rect.y0),
        Point::new(rect.x1, rect.y1),
        Point::new(rect.x0, rect.y1),
    ]
    .map(|corner| from_page * corner);
    let edges: [Line; 4] =
        std::array::from_fn(|side| Line::new(corners[side], corners[(side + 1) % 4]));
    let in_quad = |point: Point| {
        let signs = edges.map(|edge| (edge.p1 - edge.p0).cross(point - edge.p0));
        signs.iter().all(|sign| *sign >= 0.0) || signs.iter().all(|sign| *sign <= 0.0)
    };
    let geometry = &located.placed.geometry;
    // Lines have no region, only their curve; text is its box.
    let curves: &[OutlinePath] = if located.placed.node.kind == NodeKind::Line {
        &geometry.outline.paths
    } else {
        &geometry.fill.paths
    };
    let touches_curve = curves.iter().any(|path| {
        path.path.segments().any(|segment| {
            in_quad(segment.start())
                || edges
                    .iter()
                    .any(|edge| !segment.intersect_line(*edge).is_empty())
        })
    });
    touches_curve
        || geometry
            .fill
            .paths
            .iter()
            .any(|path| path.covers(corners[0]))
}

/// Whether the node's box and outline lie inside `rect`.
fn encloses(rect: Rect, located: Located) -> bool {
    let bounds = located.placed.geometry.shape_bounds;
    [
        Point::new(bounds.x0, bounds.y0),
        Point::new(bounds.x1, bounds.y0),
        Point::new(bounds.x1, bounds.y1),
        Point::new(bounds.x0, bounds.y1),
    ]
    .into_iter()
    .all(|corner| contains(rect, located.to_page * corner))
}

/// Whether `point` is inside `rect`, edges included.
fn contains(rect: Rect, point: Point) -> bool {
    point.x >= rect.x0 && point.x <= rect.x1 && point.y >= rect.y0 && point.y <= rect.y1
}

/// Whether two rectangles overlap or touch.
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}
