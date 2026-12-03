//! Your selection's box and its grips: the eight resize handles and the
//! rotation zones just outside the corners. The painter and the move tool
//! both ask this module where the grips are, so what you see is exactly
//! what you can grab.

use gpui::{CursorStyle, Pixels, Point as ScreenPoint};
use misketch_core::Document;
use misketch_core::NodeId;
use misketch_core::geometry::{Affine, Point, Rect, Vec2};

use super::viewport::Projection;
use crate::theme::metrics;

/// One of the eight resize handles, by the side of the box it moves on each
/// axis: -1 for the left (top) edge, 1 for the right (bottom) edge, 0 for
/// neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    /// Horizontal side: -1, 0 or 1.
    pub x: i8,
    /// Vertical side: -1, 0 or 1.
    pub y: i8,
}

impl Handle {
    const ALL: [Handle; 8] = [
        Handle { x: -1, y: -1 },
        Handle { x: 0, y: -1 },
        Handle { x: 1, y: -1 },
        Handle { x: 1, y: 0 },
        Handle { x: 1, y: 1 },
        Handle { x: 0, y: 1 },
        Handle { x: -1, y: 1 },
        Handle { x: -1, y: 0 },
    ];

    fn is_corner(self) -> bool {
        self.x != 0 && self.y != 0
    }
}

/// What the pointer can grab on your selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    /// A resize handle.
    Resize(Handle),
    /// The rotation zone outside a corner.
    Rotate(Handle),
}

/// Your selection's box: one layer's own (possibly rotated) box, or the
/// page-aligned bounds of several layers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionBox {
    /// Maps the box's local coordinates to the page.
    pub transform: Affine,
    /// The box in its local coordinates.
    pub rect: Rect,
}

impl SelectionBox {
    /// The box of `selection`, or `None` if nothing is selected.
    pub fn of(document: &Document, selection: &[NodeId]) -> Option<Self> {
        match selection {
            [] => None,
            [single] => {
                let node = document.node(*single)?;
                Some(Self {
                    transform: document.world_transform(*single),
                    rect: node.local_bounds(),
                })
            }
            several => Some(Self {
                transform: Affine::IDENTITY,
                rect: document.bounds_of(several.iter().copied())?,
            }),
        }
    }

    /// Whether the page point `point` lies in the box.
    pub fn contains(&self, point: Point) -> bool {
        self.rect.contains(self.transform.inverse() * point)
    }

    /// The four corners on the page, clockwise from the top-left.
    pub fn corners(&self) -> [Point; 4] {
        let r = self.rect;
        [
            Point::new(r.x0, r.y0),
            Point::new(r.x1, r.y0),
            Point::new(r.x1, r.y1),
            Point::new(r.x0, r.y1),
        ]
        .map(|corner| self.transform * corner)
    }

    /// The page point a handle sits on.
    pub fn handle_point(&self, handle: Handle) -> Point {
        self.transform * self.local_handle_point(handle)
    }

    /// The box's center on the page.
    pub fn center(&self) -> Point {
        self.transform * self.rect.center()
    }

    /// The handles to draw and grab at this zoom: corners always, sides
    /// only when the box is large enough on screen that they do not crowd
    /// the corners; just the two ends for a line.
    pub fn handles(&self, projection: &Projection) -> Vec<Handle> {
        let width = self.screen_length(Vec2::new(self.rect.width(), 0.0), projection);
        let height = self.screen_length(Vec2::new(0.0, self.rect.height()), projection);
        let crowded = f64::from(metrics::HANDLE) * 3.0;
        if self.rect.height() <= f64::EPSILON {
            return vec![Handle { x: -1, y: 0 }, Handle { x: 1, y: 0 }];
        }
        Handle::ALL
            .into_iter()
            .filter(|handle| {
                handle.is_corner()
                    || (handle.x == 0 && width > crowded)
                    || (handle.y == 0 && height > crowded)
            })
            .collect()
    }

    /// What the pointer at `position` (window coordinates) would grab.
    /// Handles win over rotation zones; rotation zones lie just outside the
    /// corners and not over the box itself.
    pub fn grip_at(&self, position: ScreenPoint<Pixels>, projection: &Projection) -> Option<Grip> {
        let handles = self.handles(projection);
        let reach = f64::from(metrics::HANDLE);
        let distance = |handle: &Handle| {
            let at = projection.to_window(self.handle_point(*handle));
            (at - position).magnitude()
        };
        if let Some(handle) = handles
            .iter()
            .filter(|handle| distance(handle) <= reach)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        {
            return Some(Grip::Resize(*handle));
        }
        let page = projection.to_page(position);
        let inside = self.rect.contains(self.transform.inverse() * page);
        if inside {
            return None;
        }
        handles
            .into_iter()
            .filter(|handle| handle.is_corner())
            .find(|handle| distance(handle) <= reach * 3.0)
            .map(Grip::Rotate)
    }

    /// The cursor for a grip: resize arrows turned with the box, or the
    /// rotation cursor.
    pub fn cursor(&self, grip: Grip) -> CursorStyle {
        match grip {
            Grip::Resize(handle) => {
                let direction = self.transform.as_coeffs();
                let along = Vec2::new(
                    direction[0] * f64::from(handle.x) + direction[2] * f64::from(handle.y),
                    direction[1] * f64::from(handle.x) + direction[3] * f64::from(handle.y),
                );
                resize_cursor(along)
            }
            // GPUI has no rotation cursor; the crosshair is the closest
            // system cursor that reads as "turn around this point".
            Grip::Rotate(_) => CursorStyle::Crosshair,
        }
    }

    fn local_handle_point(&self, handle: Handle) -> Point {
        let r = self.rect;
        let pick = |side: i8, low: f64, high: f64| match side {
            -1 => low,
            1 => high,
            _ => (low + high) / 2.0,
        };
        Point::new(pick(handle.x, r.x0, r.x1), pick(handle.y, r.y0, r.y1))
    }

    fn screen_length(&self, local: Vec2, projection: &Projection) -> f64 {
        let along = self.transform * local.to_point() - self.transform * Point::ZERO;
        along.hypot() * projection.zoom()
    }
}

/// The double-headed resize cursor closest to `direction` (page axes, y
/// down).
pub fn resize_cursor(direction: Vec2) -> CursorStyle {
    // Fold the angle into a half turn, then pick the nearest of the four
    // cursor axes, 45° apart.
    let angle = direction
        .y
        .atan2(direction.x)
        .to_degrees()
        .rem_euclid(180.0);
    match ((angle + 22.5) / 45.0).floor() as i32 % 4 {
        0 => CursorStyle::ResizeLeftRight,
        1 => CursorStyle::ResizeUpLeftDownRight,
        2 => CursorStyle::ResizeUpDown,
        _ => CursorStyle::ResizeUpRightDownLeft,
    }
}
