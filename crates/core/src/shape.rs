//! The outline of each kind of layer: the path that fills fill, strokes
//! stroke and hit tests test against.

use std::f64::consts::{FRAC_PI_2, TAU};

use kurbo::{BezPath, Ellipse, Point, RoundedRect, RoundedRectRadii, Shape};

use crate::{Document, FillRule, Node, NodeId, NodeKind};

/// A layer's outline in its local coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    /// The path. Empty for layers that draw nothing themselves (groups,
    /// pages, slices) and for text, whose glyphs come from [`crate::text::layout`].
    pub path: BezPath,
    /// Which regions enclosed by the path are inside the shape.
    pub fill_rule: FillRule,
}

/// The outline of the node `id` in its local coordinates, from its kind, size
/// and shape properties. Empty if the node does not exist.
pub fn outline(document: &Document, id: NodeId) -> Outline {
    let Some(node) = document.node(id) else {
        return Outline::default();
    };
    let bounds = node.local_bounds();
    let mut fill_rule = FillRule::NonZero;
    let path = match node.kind {
        NodeKind::Frame
        | NodeKind::Section
        | NodeKind::Rectangle
        | NodeKind::Component
        | NodeKind::ComponentSet
        | NodeKind::Instance => {
            let [top_left, top_right, bottom_right, bottom_left] = node.corner_radii;
            let radii = RoundedRectRadii::new(top_left, top_right, bottom_right, bottom_left);
            RoundedRect::from_rect(bounds, radii).to_path(CURVE_TOLERANCE)
        }
        NodeKind::Ellipse => Ellipse::from_rect(bounds).to_path(CURVE_TOLERANCE),
        NodeKind::Line => {
            let mut path = BezPath::new();
            path.move_to(Point::ORIGIN);
            path.line_to(Point::new(node.size.width, 0.0));
            path
        }
        NodeKind::Polygon => radial_polygon(node, node.point_count.max(3), 1.0),
        NodeKind::Star => radial_polygon(node, node.point_count.max(3) * 2, node.star_ratio),
        NodeKind::Vector => {
            if let Some(first) = node.vector.paths.first() {
                fill_rule = first.fill_rule;
            }
            let mut path = BezPath::new();
            for vector_path in &node.vector.paths {
                path.extend(vector_path.to_bez_path());
            }
            path
        }
        NodeKind::Document
        | NodeKind::Page
        | NodeKind::Group
        | NodeKind::Boolean
        | NodeKind::Text
        | NodeKind::Slice => BezPath::new(),
    };
    Outline { path, fill_rule }
}

/// Flattening tolerance for curves that kurbo approximates, in pixels at 100%.
const CURVE_TOLERANCE: f64 = 0.01;

/// A closed polygon whose corners sit on the ellipse inscribed in the node's
/// box, starting at the top. Every second corner is pulled toward the center
/// by `alternate_ratio` (1.0 for a plain polygon).
fn radial_polygon(node: &Node, corners: u32, alternate_ratio: f64) -> BezPath {
    let center = node.local_bounds().center();
    let (radius_x, radius_y) = (node.size.width / 2.0, node.size.height / 2.0);
    let mut path = BezPath::new();
    for corner in 0..corners {
        let angle = TAU * f64::from(corner) / f64::from(corners) - FRAC_PI_2;
        let ratio = if corner % 2 == 1 {
            alternate_ratio
        } else {
            1.0
        };
        let point = Point::new(
            center.x + radius_x * ratio * angle.cos(),
            center.y + radius_y * ratio * angle.sin(),
        );
        if corner == 0 {
            path.move_to(point);
        } else {
            path.line_to(point);
        }
    }
    path.close_path();
    path
}
