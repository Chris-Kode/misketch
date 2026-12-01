//! Which nodes are under a point or inside a rectangle on a page.
//!
//! Both queries report geometry only. Selection rules (skipping locked
//! layers, selecting a group instead of its child, frames needing to be
//! fully enclosed by a marquee) belong to the editor, which gets enough
//! information here to apply them.

use kurbo::{Line, ParamCurve, Point, Rect};

use crate::page_index::{Located, Placed, Role};
use crate::shape::OutlinePath;
use crate::{Document, NodeId, NodeKind, derived};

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
            let page = index.page();
            if let Some(area) = point_area(page, point, tolerance) {
                for (child, mask) in page.children_within(area).rev() {
                    collect_hits(child, mask, point, tolerance, &mut hits);
                }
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
            let page = index.page();
            if let Some(area) = rect_area(page, rect) {
                for (child, _) in page.children_within(area).rev() {
                    collect_touching(child, rect, &mut hits);
                }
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
    if (!located.placed.clips() || located.clip_contains(point))
        && let Some(area) = point_area(located, point, tolerance)
    {
        for (child, mask) in located.children_within(area).rev() {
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
    if let Some(area) = rect_area(located, rect) {
        for (child, _) in located.children_within(area).rev() {
            child_touches |= collect_touching(child, rect, hits);
        }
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
    let fill = &placed.geometry.fill;
    placed
        .geometry
        .stroke
        .contains(&placed.node, local, tolerance, || {
            fill.paths.iter().any(|path| path.covers(local))
        })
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

/// The square around `point` (page coordinates) widened by `tolerance` page
/// pixels, in `located`'s local coordinates: where its children can be hit.
fn point_area(located: Located, point: Point, tolerance: f64) -> Option<Rect> {
    let local = located.to_local(point)?;
    let tolerance = tolerance / located.scale();
    Some(Rect::from_center_size(
        local,
        (2.0 * tolerance, 2.0 * tolerance),
    ))
}

/// The box around `rect` (page coordinates) in `located`'s local
/// coordinates.
fn rect_area(located: Located, rect: Rect) -> Option<Rect> {
    located.to_local(Point::ORIGIN)?;
    Some(located.to_page.inverse().transform_rect_bbox(rect))
}

/// Whether `point` is inside `rect`, edges included.
fn contains(rect: Rect, point: Point) -> bool {
    point.x >= rect.x0 && point.x <= rect.x1 && point.y >= rect.y0 && point.y <= rect.y1
}

/// Whether two rectangles overlap or touch.
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}
