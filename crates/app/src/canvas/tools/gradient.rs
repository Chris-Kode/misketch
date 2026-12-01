//! On-canvas gradient handles for the paint whose popover is open in the
//! inspector: the ramp's start and end, and for radial, angular and diamond
//! gradients the aspect handle across it. Dragging one edits the fill
//! through `fill.set`, one call per frame inside a gesture. The canvas
//! borrows this tool for the length of one drag, as it does the hand.

use gpui::{CursorStyle, Pixels, Point as ScreenPoint};
use misketch_core::geometry::{Affine, BezPath, Point, Vec2};
use misketch_core::{Document, Gradient, GradientKind, NodeId, PaintKind};
use misketch_editor::commands::FillSet;
use misketch_editor::snap::Segment;
use misketch_editor::{PaintInput, Targets};

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::{Overlay, VectorMarks};
use crate::canvas::viewport::Projection;
use crate::theme::metrics;

/// Which handle of a gradient.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradientHandle {
    /// Position 0.0 of the ramp (the center of round gradients).
    Start,
    /// Position 1.0 of the ramp.
    End,
    /// The extent across the ramp (round gradients only).
    Aspect,
}

/// A fill of a layer: the layer and the fill's index.
pub type EditedPaint = (NodeId, usize);

/// The gradient of `paint`, with the map from the layer's unit square to the
/// page, if that fill is a gradient.
fn gradient_of(document: &Document, (layer, index): EditedPaint) -> Option<(Gradient, Affine)> {
    let node = document.node(layer)?;
    let PaintKind::Gradient(gradient) = &node.fills.get(index)?.kind else {
        return None;
    };
    let unit = Affine::scale_non_uniform(node.size.width, node.size.height);
    Some((gradient.clone(), document.world_transform(layer) * unit))
}

/// The page positions of a gradient's handles (unit square through `map`).
fn handle_points(gradient: &Gradient, map: Affine) -> [(GradientHandle, Option<Point>); 3] {
    let start = Point::new(gradient.start[0], gradient.start[1]);
    let end = Point::new(gradient.end[0], gradient.end[1]);
    let aspect = (gradient.kind != GradientKind::Linear).then(|| {
        let along = end - start;
        start + Vec2::new(-along.y, along.x) * gradient.aspect
    });
    [
        (GradientHandle::Start, Some(map * start)),
        (GradientHandle::End, Some(map * end)),
        (GradientHandle::Aspect, aspect.map(|point| map * point)),
    ]
}

/// The handle of `paint`'s gradient under a window position, if any.
pub fn handle_at(
    document: &Document,
    paint: EditedPaint,
    projection: &Projection,
    position: ScreenPoint<Pixels>,
) -> Option<GradientHandle> {
    let (gradient, map) = gradient_of(document, paint)?;
    handle_points(&gradient, map)
        .into_iter()
        .filter_map(|(handle, point)| Some((handle, point?)))
        .find(|(_, point)| {
            (projection.to_window(*point) - position).magnitude() <= f64::from(metrics::HANDLE)
        })
        .map(|(handle, _)| handle)
}

/// The marks for `paint`'s gradient: the ramp line, its ends as points and
/// the aspect handle, if the fill is a gradient.
pub fn marks(document: &Document, paint: EditedPaint) -> Option<VectorMarks> {
    let (gradient, map) = gradient_of(document, paint)?;
    let [(_, start), (_, end), (_, aspect)] = handle_points(&gradient, map);
    let (start, end) = (start?, end?);
    let mut path = BezPath::new();
    path.move_to(start);
    path.line_to(end);
    Some(VectorMarks {
        path,
        anchors: vec![(start, true), (end, false)],
        handles: aspect
            .map(|aspect| Segment {
                from: start,
                to: aspect,
            })
            .into_iter()
            .collect(),
        preview: None,
    })
}

/// One drag of a gradient handle.
pub struct GradientTool {
    paint: EditedPaint,
    handle: GradientHandle,
}

impl GradientTool {
    /// Drags `handle` of `paint`'s gradient.
    pub fn new(paint: EditedPaint, handle: GradientHandle) -> Self {
        Self { paint, handle }
    }
}

impl Tool for GradientTool {
    fn press(&mut self, _: &Pointer, cx: &mut ToolContext) {
        cx.begin_gesture();
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let document = cx.document();
        let Some((mut gradient, map)) = gradient_of(document, self.paint) else {
            return;
        };
        let Some(fills) = document.node(self.paint.0).map(|node| node.fills.clone()) else {
            return;
        };
        let unit = map.inverse() * pointer.page;
        let start = Point::new(gradient.start[0], gradient.start[1]);
        let end = Point::new(gradient.end[0], gradient.end[1]);
        match self.handle {
            GradientHandle::Start => gradient.start = [unit.x, unit.y],
            GradientHandle::End => gradient.end = [unit.x, unit.y],
            GradientHandle::Aspect => {
                let along = end - start;
                let length = along.hypot2();
                if length > 0.0 {
                    let across = Vec2::new(-along.y, along.x);
                    gradient.aspect = ((unit - start).dot(across) / length).abs().max(0.01);
                }
            }
        }
        let mut fills: Vec<PaintInput> = fills.into_iter().map(PaintInput::from).collect();
        if let Some(fill) = fills.get_mut(self.paint.1) {
            fill.0.kind = PaintKind::Gradient(gradient);
        }
        cx.run(FillSet {
            layers: Targets::layers([self.paint.0]),
            fills,
        });
    }

    fn release(&mut self, _: &Pointer, cx: &mut ToolContext) {
        cx.end_gesture();
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        cx.cancel_gesture();
        true
    }

    fn is_busy(&self) -> bool {
        true
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        CursorStyle::Crosshair
    }

    fn overlay(&self, _: &mut Overlay, _: &ToolView) {}
}
