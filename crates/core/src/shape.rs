//! The geometry of each kind of layer.
//!
//! [`outline`] is the path that fills fill, strokes stroke and hit tests test
//! against: rounded and smoothed rectangles, arcs and rings, rounded polygons
//! and stars, vector paths, glyphs, and the result of boolean groups.
//! [`flatten`] and [`outline_stroke`] turn a layer's geometry into vector
//! paths for the commands of the same names.
//!
//! Outlines are cached inside the document and recomputed only for layers
//! that changed, so calling these on every frame is cheap.

mod boolean;
mod corners;
mod stroke;

use std::f64::consts::{FRAC_PI_2, TAU};

use kurbo::{Affine, Arc, BezPath, Ellipse, PathEl, Point, Rect, Shape, Vec2};

use crate::{BooleanOp, Document, FillRule, Node, NodeId, NodeKind, Paint, VectorData, VectorPath};

pub(crate) use boolean::close_subpaths;
pub use stroke::{OutlineStroke, StrokeClip, StrokeGeometry};

/// A layer's outline in its local coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    /// The paths, each filled with its own rule. Most layers have one path;
    /// vector layers have one per [`VectorPath`]. Empty for layers that draw
    /// nothing themselves (groups, pages, slices).
    ///
    /// Paths may contain open subpaths (lines, open vector paths): strokes
    /// leave them open and fills treat them as closed.
    pub paths: Vec<OutlinePath>,
}

/// One path of an [`Outline`].
#[derive(Clone, Debug, PartialEq)]
pub struct OutlinePath {
    /// The path in the layer's local coordinates.
    pub path: BezPath,
    /// Which regions enclosed by the path are inside the shape.
    pub fill_rule: FillRule,
    /// Vector network regions with fills of their own; `None` (everything
    /// else) paints the path with the layer's fills.
    pub fills: Option<Vec<Paint>>,
}

impl Outline {
    /// Whether the outline has no segments at all.
    pub fn is_empty(&self) -> bool {
        self.paths
            .iter()
            .all(|path| path.path.segments().next().is_none())
    }

    /// The bounding box of every path, or `None` if the outline is empty.
    pub fn bounding_box(&self) -> Option<Rect> {
        self.paths
            .iter()
            .filter(|path| path.path.segments().next().is_some())
            .map(|path| path.path.bounding_box())
            .reduce(|union, bounds| union.union(bounds))
    }

    /// Whether `point` (in the same local coordinates) is inside the filled
    /// region of any path, treating open subpaths as closed.
    pub fn contains(&self, point: Point) -> bool {
        self.paths.iter().any(|path| {
            if is_closed(&path.path) {
                path.covers(point)
            } else {
                OutlinePath {
                    path: close_subpaths(&path.path),
                    fill_rule: path.fill_rule,
                    fills: None,
                }
                .covers(point)
            }
        })
    }

    fn single(path: BezPath, fill_rule: FillRule) -> Self {
        if path.elements().is_empty() {
            return Self::default();
        }
        Self {
            paths: vec![OutlinePath {
                path,
                fill_rule,
                fills: None,
            }],
        }
    }
}

impl OutlinePath {
    /// Whether `point` is inside, assuming every subpath is closed.
    pub(crate) fn covers(&self, point: Point) -> bool {
        let winding = self.path.winding(point);
        match self.fill_rule {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding % 2 != 0,
        }
    }
}

/// The outline of the node `id` in its local coordinates, from its kind, size
/// and shape properties. Empty if the node does not exist.
///
/// - Rectangles, frames, components and instances: a rectangle with
///   `corner_radii` (reduced the way Figma does when they do not fit) and
///   `corner_smoothing`.
/// - Ellipses: the arc, pie or ring described by `arc`.
/// - Polygons and stars: `point_count` corners filling the box, rounded by
///   `corner_radii[0]`.
/// - Lines: an open path along the local x axis, `size.width` long.
/// - Vectors: one outline path per vector path, keeping its fill rule.
/// - Text: the glyph outlines from [`crate::text::layout`].
/// - Boolean groups: the union, difference, intersection or exclusion of
///   their visible children's filled regions, as one non-zero path.
pub fn outline(document: &Document, id: NodeId) -> Outline {
    crate::derived::geometry(document, id)
        .map(|geometry| geometry.outline.clone())
        .unwrap_or_default()
}

/// The geometry of the node `id` and everything visible below it, as vector
/// paths in the node's local coordinates: what the "flatten" command turns a
/// selection into. Boolean groups contribute their combined result, not
/// their children. Empty if the node does not exist.
pub fn flatten(document: &Document, id: NodeId) -> VectorData {
    let mut paths = Vec::new();
    if let Some(node) = document.node(id) {
        flatten_into(document, node, Affine::IDENTITY, &mut paths);
    }
    VectorData {
        paths,
        regions: None,
    }
}

/// The area the node's stroke covers, as a single non-zero vector path in
/// the node's local coordinates: what the "outline stroke" command turns a
/// layer into. Honors weight, alignment, caps, joins, miter limit, dashes,
/// per-side weights and arrowhead markers. Empty if the node does not exist or its stroke has
/// no width; the node's stroke paints are not consulted.
pub fn outline_stroke(document: &Document, id: NodeId) -> VectorData {
    let Some((node, geometry)) = document
        .node(id)
        .zip(crate::derived::geometry(document, id))
    else {
        return VectorData::default();
    };
    let region = geometry.stroke.region(node, &geometry.fill);
    if region.elements().is_empty() {
        return VectorData::default();
    }
    VectorData {
        paths: vec![VectorPath::new(&region)],
        regions: None,
    }
}

/// The stroke of node `id` as drawable pieces in its local coordinates:
/// the stroked outline with its alignment, per-side rings, and arrowhead
/// markers. Rasterizers, hit tests, bounds and [`outline_stroke`] all agree
/// on this. Empty if the node does not exist or its stroke has no width;
/// the node's stroke paints are not consulted.
pub fn stroke_geometry(document: &Document, id: NodeId) -> StrokeGeometry {
    crate::derived::geometry(document, id)
        .map(|geometry| geometry.stroke.clone())
        .unwrap_or_default()
}

/// Flattening tolerance for curves that kurbo approximates, in pixels at 100%.
pub(crate) const CURVE_TOLERANCE: f64 = 0.01;

/// Computes a node's outline without consulting the cache.
pub(crate) fn compute_outline(document: &Document, node: &Node) -> Outline {
    let bounds = node.local_bounds();
    match node.kind {
        NodeKind::Frame
        | NodeKind::Section
        | NodeKind::Rectangle
        | NodeKind::Component
        | NodeKind::ComponentSet
        | NodeKind::Instance => Outline::single(
            corners::rounded_rect(node.size, node.corner_radii, node.corner_smoothing),
            FillRule::NonZero,
        ),
        NodeKind::Ellipse => Outline::single(ellipse(node), FillRule::NonZero),
        NodeKind::Line => {
            let mut path = BezPath::new();
            path.move_to(Point::ORIGIN);
            path.line_to(Point::new(node.size.width, 0.0));
            Outline::single(path, FillRule::NonZero)
        }
        NodeKind::Polygon => Outline::single(
            corners::rounded_polygon(
                &radial_vertices(bounds, node.point_count.max(3), 1.0),
                node.corner_radii[0],
            ),
            FillRule::NonZero,
        ),
        NodeKind::Star => Outline::single(
            corners::rounded_polygon(
                &radial_vertices(bounds, node.point_count.max(3) * 2, node.star_ratio),
                node.corner_radii[0],
            ),
            FillRule::NonZero,
        ),
        NodeKind::Vector => crate::VectorShape::from_data(&node.vector).to_outline(),
        NodeKind::Text => {
            let layout = crate::text::layout(&node.text, node.size);
            let glyphs = boolean::concatenate(layout.runs.iter().map(|run| run.outline.clone()));
            Outline::single(glyphs, FillRule::NonZero)
        }
        NodeKind::Boolean => {
            let operands = document
                .children(node.id())
                .iter()
                .filter_map(|child| document.node(*child))
                .filter(|child| child.visible)
                .map(|child| boolean::transform_region(&region(document, child), child.transform))
                .filter(|region| !region.elements().is_empty())
                .collect();
            Outline::single(
                boolean::combine(node.boolean_op, operands),
                FillRule::NonZero,
            )
        }
        NodeKind::Document | NodeKind::Page | NodeKind::Group | NodeKind::Slice => {
            Outline::default()
        }
    }
}

/// Whether the node's outline is its box (possibly with rounded corners), so
/// box arithmetic gives exact stroke bounds and per-side weights apply.
pub(crate) fn has_box_outline(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Frame
            | NodeKind::Section
            | NodeKind::Rectangle
            | NodeKind::Component
            | NodeKind::ComponentSet
            | NodeKind::Instance
    )
}

/// Whether every subpath of `path` ends with a close-path.
pub(crate) fn is_closed(path: &BezPath) -> bool {
    let mut open = false;
    for element in path.elements() {
        match element {
            PathEl::MoveTo(_) if open => return false,
            PathEl::MoveTo(_) => {}
            PathEl::ClosePath => open = false,
            _ => open = true,
        }
    }
    !open
}

/// The filled region of a node in its own coordinates, as a clean region
/// (see `boolean`): its outline's fill plus, for containers other than
/// boolean groups, the regions of its visible children. Lines have none.
fn region(document: &Document, node: &Node) -> BezPath {
    let Some(geometry) = crate::derived::geometry(document, node.id()) else {
        return BezPath::new();
    };
    let mut parts: Vec<BezPath> = match node.kind {
        NodeKind::Boolean => {
            // Already clean, and its children are consumed by it.
            return geometry
                .outline
                .paths
                .first()
                .map(|path| path.path.clone())
                .unwrap_or_default();
        }
        NodeKind::Line => Vec::new(),
        _ => geometry
            .outline
            .paths
            .iter()
            .map(|path| boolean::clean_region(&path.path, path.fill_rule))
            .collect(),
    };
    for child in document.children(node.id()) {
        if let Some(child) = document.node(*child).filter(|child| child.visible) {
            parts.push(boolean::transform_region(
                &region(document, child),
                child.transform,
            ));
        }
    }
    parts.retain(|part| !part.elements().is_empty());
    match parts.len() {
        0 => BezPath::new(),
        1 => parts.pop().unwrap_or_default(),
        _ => boolean::combine(BooleanOp::Union, parts),
    }
}

fn flatten_into(document: &Document, node: &Node, transform: Affine, out: &mut Vec<VectorPath>) {
    if let Some(geometry) = crate::derived::geometry(document, node.id()) {
        for path in &geometry.outline.paths {
            out.push(VectorPath {
                data: (transform * &path.path).to_svg(),
                fill_rule: path.fill_rule,
            });
        }
    }
    if node.kind == NodeKind::Boolean {
        return;
    }
    for child in document.children(node.id()) {
        if let Some(child) = document.node(*child).filter(|child| child.visible) {
            flatten_into(document, child, transform * child.transform, out);
        }
    }
}

/// The ellipse inscribed in the node's box, or the part of it that `arc`
/// describes: a pie when there is no inner radius, an arc of a ring
/// otherwise, and a full ring when the sweep is a whole turn.
fn ellipse(node: &Node) -> BezPath {
    let bounds = node.local_bounds();
    let center = bounds.center();
    let radii = Vec2::new(bounds.width() / 2.0, bounds.height() / 2.0);
    let sweep = node.arc.sweep.clamp(-360.0, 360.0).to_radians();
    let start = node.arc.start.to_radians();
    let inner = node.arc.inner_radius.clamp(0.0, 1.0);
    let inner_radii = radii * inner;
    if inner >= 1.0 || sweep == 0.0 {
        return BezPath::new();
    }
    let whole = sweep.abs() >= TAU;
    let outer_arc = Arc::new(center, radii, start, sweep, 0.0);
    let point_at =
        |radii: Vec2, angle: f64| center + Vec2::new(radii.x * angle.cos(), radii.y * angle.sin());

    if whole && inner == 0.0 {
        return Ellipse::from_rect(bounds).to_path(CURVE_TOLERANCE);
    }
    let mut path = BezPath::new();
    if whole {
        // The hole runs the other way so the non-zero rule leaves it empty.
        path.move_to(point_at(radii, start));
        path.extend(outer_arc.append_iter(CURVE_TOLERANCE));
        path.close_path();
        path.move_to(point_at(inner_radii, start));
        path.extend(Arc::new(center, inner_radii, start, -sweep, 0.0).append_iter(CURVE_TOLERANCE));
        path.close_path();
        return path;
    }
    if inner == 0.0 {
        path.move_to(center);
        path.line_to(point_at(radii, start));
        path.extend(outer_arc.append_iter(CURVE_TOLERANCE));
        path.close_path();
        return path;
    }
    path.move_to(point_at(radii, start));
    path.extend(outer_arc.append_iter(CURVE_TOLERANCE));
    path.line_to(point_at(inner_radii, start + sweep));
    path.extend(
        Arc::new(center, inner_radii, start + sweep, -sweep, 0.0).append_iter(CURVE_TOLERANCE),
    );
    path.close_path();
    path
}

/// `count` vertices around the box's center, the first at the top, with
/// every second vertex pulled toward the center by `alternate_ratio` (1.0
/// for a plain polygon). The vertices are then stretched to fill the box, as
/// Figma does, so a triangle's base sits on the bottom edge.
fn radial_vertices(bounds: Rect, count: u32, alternate_ratio: f64) -> Vec<Point> {
    let unit: Vec<Point> = (0..count)
        .map(|index| {
            let angle = TAU * f64::from(index) / f64::from(count) - FRAC_PI_2;
            let ratio = if index % 2 == 1 { alternate_ratio } else { 1.0 };
            Point::new(ratio * angle.cos(), ratio * angle.sin())
        })
        .collect();
    let extent = unit
        .iter()
        .fold(Rect::from_points(unit[0], unit[0]), |extent, point| {
            extent.union_pt(*point)
        });
    let scale = |value: f64, low: f64, size: f64| {
        if size > 0.0 {
            (value - low) / size
        } else {
            0.5
        }
    };
    unit.iter()
        .map(|point| {
            Point::new(
                bounds.x0 + scale(point.x, extent.x0, extent.width()) * bounds.width(),
                bounds.y0 + scale(point.y, extent.y0, extent.height()) * bounds.height(),
            )
        })
        .collect()
}
