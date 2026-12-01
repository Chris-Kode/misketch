//! Shape knobs on your single selected shape, as in Figma: a corner-radius
//! dot inside each corner of rectangles and frames, the start, end and
//! inner-radius dots of an ellipse's arc, and the point-count and
//! star-ratio dots of polygons and stars. They show only when the shape is
//! at least [`metrics::SHAPE_KNOBS_MIN`] on screen. Dragging one sends one
//! command per frame inside a gesture.

use misketch_core::geometry::{Affine, Point, Vec2};
use misketch_core::{Document, NodeId, NodeKind};
use misketch_editor::commands::{Corner, CornerRadiusSet, LayerSet};
use misketch_editor::{ArcArgs, CornerRadius, Properties, Targets};

use super::tools::{Pointer, ToolContext};
use super::viewport::Projection;
use crate::theme::metrics;

/// Pointer travel, in screen pixels, per step of a polygon's point count.
const POINT_STEP: f32 = 12.;
/// The most points a polygon or star gets from dragging.
const MAX_POINTS: u32 = 60;

/// One knob of a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    /// The radius of a corner: top-left, top-right, bottom-right,
    /// bottom-left.
    Radius(usize),
    /// Where an ellipse's arc starts.
    ArcStart,
    /// Where an ellipse's arc ends.
    ArcEnd,
    /// An ellipse's inner radius (a ring).
    ArcRatio,
    /// A polygon's or star's number of points.
    PointCount,
    /// How deep a star's inner points sit.
    StarRatio,
}

/// The knobs of `layer` and where they are on the page, or none when the
/// shape has none or is too small on screen.
pub fn knobs(document: &Document, layer: NodeId, projection: &Projection) -> Vec<(Knob, Point)> {
    let Some(node) = document.node(layer) else {
        return Vec::new();
    };
    let size = node.size;
    let on_screen = |length: f64| length * projection.zoom() >= f64::from(metrics::SHAPE_KNOBS_MIN);
    if !on_screen(size.width) || !on_screen(size.height) {
        return Vec::new();
    }
    let to_page = document.world_transform(layer);
    let inset = projection.page_length(metrics::KNOB_INSET);
    let local: Vec<(Knob, Point)> = match node.kind {
        NodeKind::Rectangle | NodeKind::Frame | NodeKind::Component | NodeKind::Instance => (0..4)
            .map(|corner| {
                let depth = node.corner_radii[corner]
                    .max(inset)
                    .min(size.width.min(size.height) / 2.0);
                (
                    Knob::Radius(corner),
                    corner_point(size.width, size.height, corner, depth),
                )
            })
            .collect(),
        NodeKind::Ellipse => {
            let ellipse = Ellipse::of(size.width, size.height);
            let arc = node.arc;
            // On the rim, inset so they clear the side resize handles.
            vec![
                (Knob::ArcStart, ellipse.inside(arc.start, inset)),
                (Knob::ArcEnd, ellipse.inside(arc.start + arc.sweep, inset)),
                (Knob::ArcRatio, ellipse.at(arc.start, arc.inner_radius)),
            ]
        }
        NodeKind::Polygon | NodeKind::Star => {
            let ellipse = Ellipse::of(size.width, size.height);
            // Inside the top point, clear of the top resize handle.
            let mut knobs = vec![(Knob::PointCount, ellipse.inside(-90.0, inset))];
            if node.kind == NodeKind::Star {
                let between = -90.0 + 180.0 / f64::from(node.point_count.max(3));
                knobs.push((Knob::StarRatio, ellipse.at(between, node.star_ratio)));
            }
            knobs
        }
        _ => Vec::new(),
    };
    local
        .into_iter()
        .map(|(knob, point)| (knob, to_page * point))
        .collect()
}

/// The knob of your single selected shape under a window position.
pub fn knob_at(
    document: &Document,
    selection: &[NodeId],
    projection: &Projection,
    position: gpui::Point<gpui::Pixels>,
) -> Option<(NodeId, Knob)> {
    let [layer] = selection else {
        return None;
    };
    knobs(document, *layer, projection)
        .into_iter()
        .find(|(_, at)| {
            (projection.to_window(*at) - position).magnitude() <= f64::from(metrics::HANDLE)
        })
        .map(|(knob, _)| (*layer, knob))
}

/// A knob being dragged.
pub struct KnobDrag {
    layer: NodeId,
    knob: Knob,
    /// Page to the layer's own coordinates, as the drag began.
    to_local: Affine,
    width: f64,
    height: f64,
    start: Pointer,
    point_count: u32,
    arc_start: f64,
    arc_end: f64,
}

impl KnobDrag {
    /// Starts dragging `knob` of `layer` from `start`.
    pub fn new(layer: NodeId, knob: Knob, start: &Pointer, document: &Document) -> Option<Self> {
        let node = document.node(layer)?;
        Some(Self {
            layer,
            knob,
            to_local: document.world_transform(layer).inverse(),
            width: node.size.width,
            height: node.size.height,
            start: *start,
            point_count: node.point_count,
            arc_start: node.arc.start,
            arc_end: node.arc.start + node.arc.sweep,
        })
    }

    /// Follows the pointer: one command for the knob's property.
    pub fn update(&self, pointer: &Pointer, cx: &mut ToolContext) {
        let local = self.to_local * pointer.page;
        let ellipse = Ellipse::of(self.width, self.height);
        let layers = Targets::layers([self.layer]);
        match self.knob {
            Knob::Radius(corner) => {
                let radius = radius_at(self.width, self.height, corner, local);
                cx.run(CornerRadiusSet {
                    layers,
                    radius: CornerRadius::Uniform(radius),
                    corner: pointer.modifiers.alt.then(|| corner_name(corner)),
                    smoothing: None,
                });
            }
            Knob::ArcStart | Knob::ArcEnd | Knob::ArcRatio => {
                let (angle, distance) = ellipse.angle_of(local);
                let arc = match self.knob {
                    // The other end stays where it is.
                    Knob::ArcStart => ArcArgs {
                        start: Some(angle),
                        sweep: Some(sweep_between(angle, self.arc_end)),
                        ..ArcArgs::default()
                    },
                    Knob::ArcEnd => ArcArgs {
                        sweep: Some(sweep_between(self.arc_start, angle)),
                        ..ArcArgs::default()
                    },
                    _ => ArcArgs {
                        inner_radius: Some(distance.clamp(0.0, 0.99)),
                        ..ArcArgs::default()
                    },
                };
                set(
                    cx,
                    layers,
                    Properties {
                        arc: Some(arc),
                        ..Properties::default()
                    },
                );
            }
            Knob::PointCount => {
                let travel =
                    f64::from(pointer.position.y - self.start.position.y) / f64::from(POINT_STEP);
                let count = (i64::from(self.point_count) + travel.round() as i64)
                    .clamp(3, i64::from(MAX_POINTS)) as u32;
                set(
                    cx,
                    layers,
                    Properties {
                        point_count: Some(count),
                        ..Properties::default()
                    },
                );
            }
            Knob::StarRatio => {
                let (_, distance) = ellipse.angle_of(local);
                set(
                    cx,
                    layers,
                    Properties {
                        star_ratio: Some(distance.clamp(0.01, 1.0)),
                        ..Properties::default()
                    },
                );
            }
        }
    }
}

fn set(cx: &mut ToolContext, layers: Targets, properties: Properties) {
    cx.run(LayerSet { layers, properties });
}

/// The point `depth` inside `corner` along its diagonal.
fn corner_point(width: f64, height: f64, corner: usize, depth: f64) -> Point {
    match corner {
        0 => Point::new(depth, depth),
        1 => Point::new(width - depth, depth),
        2 => Point::new(width - depth, height - depth),
        _ => Point::new(depth, height - depth),
    }
}

/// The radius a corner knob dragged to `local` sets: how far along the
/// corner's diagonal the pointer is, at most half the shorter side.
fn radius_at(width: f64, height: f64, corner: usize, local: Point) -> f64 {
    let inward = match corner {
        0 => Vec2::new(local.x, local.y),
        1 => Vec2::new(width - local.x, local.y),
        2 => Vec2::new(width - local.x, height - local.y),
        _ => Vec2::new(local.x, height - local.y),
    };
    ((inward.x + inward.y) / 2.0)
        .clamp(0.0, width.min(height) / 2.0)
        .round()
}

fn corner_name(corner: usize) -> Corner {
    match corner {
        0 => Corner::TopLeft,
        1 => Corner::TopRight,
        2 => Corner::BottomRight,
        _ => Corner::BottomLeft,
    }
}

/// The clockwise sweep from `start` to `end`, in degrees: above 0, at most
/// 360 (ends that meet close the ellipse).
fn sweep_between(start: f64, end: f64) -> f64 {
    let sweep = (end - start).rem_euclid(360.0);
    if sweep < 0.5 { 360.0 } else { sweep }
}

/// The ellipse inscribed in a layer's box, for arc and polygon knobs.
struct Ellipse {
    center: Point,
    radii: Vec2,
}

impl Ellipse {
    fn of(width: f64, height: f64) -> Self {
        Self {
            center: Point::new(width / 2.0, height / 2.0),
            radii: Vec2::new(width / 2.0, height / 2.0),
        }
    }

    /// The point at `degrees` (clockwise from the positive x axis) and
    /// `fraction` of the way from the center to the rim.
    fn at(&self, degrees: f64, fraction: f64) -> Point {
        let angle = degrees.to_radians();
        self.center
            + Vec2::new(
                angle.cos() * self.radii.x * fraction,
                angle.sin() * self.radii.y * fraction,
            )
    }

    /// The point on the rim at `degrees`, moved `inset` toward the center.
    fn inside(&self, degrees: f64, inset: f64) -> Point {
        let rim = self.at(degrees, 1.0);
        let toward_center = self.center - rim;
        let length = toward_center.hypot();
        if length <= inset {
            return self.center;
        }
        rim + toward_center * (inset / length)
    }

    /// The angle (degrees, clockwise from the positive x axis, 0 to 360) of
    /// `point` and its distance from the center as a fraction of the rim.
    fn angle_of(&self, point: Point) -> (f64, f64) {
        let offset = point - self.center;
        let normalized = Vec2::new(
            offset.x / self.radii.x.max(f64::EPSILON),
            offset.y / self.radii.y.max(f64::EPSILON),
        );
        (
            normalized
                .y
                .atan2(normalized.x)
                .to_degrees()
                .rem_euclid(360.0),
            normalized.hypot(),
        )
    }
}
