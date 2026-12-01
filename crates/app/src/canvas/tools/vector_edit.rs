//! Vector edit mode, as in Figma: double-click a vector (or a shape, which
//! is converted first) to edit its points. Click selects a point, shift
//! adds to the selection, cmd-click bends a point between corner and
//! smooth, dragging moves points or handles (shift locks the axis), a click
//! on a segment inserts a point there, delete removes the selected points,
//! and esc, enter or a click away from the layer leaves the mode.

use gpui::{CursorStyle, Keystroke};
use misketch_core::geometry::{BezPath, Point, Vec2};
use misketch_core::{Document, HandleSide, NodeId, PointId, VectorShape, VectorTarget};
use misketch_editor::commands::{
    VectorBend, VectorDeletePoints, VectorInsertPoint, VectorMovePoints, VectorSetHandle,
};
use misketch_editor::snap::Segment;

use super::{Pointer, Tool, ToolContext, ToolView, command_held};
use crate::canvas::overlay::{Overlay, VectorMarks};

/// How far from a point, in screen pixels, a click still grabs it.
const PICK_DISTANCE: f32 = 6.;

/// Editing one vector layer's points.
pub struct VectorEditing {
    layer: NodeId,
    selected: Vec<PointId>,
    drag: Option<Drag>,
}

enum Drag {
    /// Moving the selected points; `applied` is the offset sent so far.
    Points { start: Point, applied: Vec2 },
    /// Placing one handle.
    Handle { point: PointId, side: HandleSide },
}

impl VectorEditing {
    /// Starts editing vector layer `layer` with no point selected.
    pub fn new(layer: NodeId) -> Self {
        Self {
            layer,
            selected: Vec::new(),
            drag: None,
        }
    }

    /// The layer being edited.
    pub fn layer(&self) -> NodeId {
        self.layer
    }

    fn shape(&self, document: &Document) -> Option<VectorShape> {
        document.vector_shape_on_page(self.layer)
    }

    fn begin(&self, cx: &mut ToolContext) {
        cx.begin_gesture();
    }
}

impl Tool for VectorEditing {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let tolerance = cx.projection().page_length(gpui::px(PICK_DISTANCE));
        let target = cx
            .document()
            .pick_vector(self.layer, pointer.page, tolerance, &self.selected);
        match target {
            Some(VectorTarget::Anchor { point }) if command_held(&pointer.modifiers) => {
                cx.run(VectorBend {
                    layer: self.layer,
                    points: vec![point],
                });
            }
            Some(VectorTarget::Anchor { point }) => {
                if pointer.modifiers.shift {
                    if let Some(index) = self.selected.iter().position(|id| *id == point) {
                        self.selected.remove(index);
                        return;
                    }
                    self.selected.push(point);
                } else if !self.selected.contains(&point) {
                    self.selected = vec![point];
                }
                self.begin(cx);
                self.drag = Some(Drag::Points {
                    start: pointer.page,
                    applied: Vec2::ZERO,
                });
            }
            Some(VectorTarget::Handle { point, side }) => {
                self.begin(cx);
                self.drag = Some(Drag::Handle { point, side });
            }
            Some(VectorTarget::Segment { start, t }) => {
                self.begin(cx);
                let inserted = cx.run(VectorInsertPoint {
                    layer: self.layer,
                    segment: start,
                    t,
                });
                if let Some(inserted) = inserted {
                    self.selected = vec![inserted.point];
                }
                self.drag = Some(Drag::Points {
                    start: pointer.page,
                    applied: Vec2::ZERO,
                });
            }
            None => {
                let inside = cx.document().node(self.layer).is_some_and(|node| {
                    let local = cx.document().page_to_local(self.layer, pointer.page);
                    node.local_bounds()
                        .inflate(tolerance, tolerance)
                        .contains(local)
                });
                if inside {
                    self.selected.clear();
                } else {
                    cx.stop_editing();
                }
            }
        }
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        match &mut self.drag {
            Some(Drag::Points { start, applied }) => {
                let mut offset = pointer.page - *start;
                if pointer.modifiers.shift {
                    if offset.x.abs() > offset.y.abs() {
                        offset.y = 0.0;
                    } else {
                        offset.x = 0.0;
                    }
                }
                let step = offset - *applied;
                if step != Vec2::ZERO && !self.selected.is_empty() {
                    *applied = offset;
                    cx.run(VectorMovePoints {
                        layer: self.layer,
                        points: self.selected.clone(),
                        dx: step.x,
                        dy: step.y,
                    });
                }
            }
            Some(Drag::Handle { point, side }) => {
                let (point, side) = (*point, *side);
                let Some(anchor) = self
                    .shape(cx.document())
                    .and_then(|shape| shape.anchor(point).map(|anchor| anchor.position))
                else {
                    return;
                };
                let mut offset = pointer.page - anchor;
                if pointer.modifiers.shift {
                    offset = constrain_to_45(offset);
                }
                cx.run(VectorSetHandle {
                    layer: self.layer,
                    point,
                    side,
                    dx: offset.x,
                    dy: offset.y,
                });
            }
            None => {}
        }
    }

    fn release(&mut self, _: &Pointer, cx: &mut ToolContext) {
        if self.drag.take().is_some() {
            cx.end_gesture();
        }
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        if self.drag.take().is_some() {
            cx.cancel_gesture();
        } else {
            cx.stop_editing();
        }
        true
    }

    fn is_busy(&self) -> bool {
        self.drag.is_some()
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        CursorStyle::Arrow
    }

    fn overlay(&self, overlay: &mut Overlay, view: &ToolView) {
        overlay.handles = false;
        overlay.badge = None;
        overlay.selection = None;
        overlay.members.clear();
        if let Some(shape) = self.shape(view.editor.document()) {
            overlay.vector = Some(marks(&shape, &self.selected));
        }
    }

    fn key(&mut self, keystroke: &Keystroke, cx: &mut ToolContext) -> bool {
        match keystroke.key.as_str() {
            "backspace" | "delete" if !self.selected.is_empty() => {
                cx.begin_gesture();
                cx.run(VectorDeletePoints {
                    layer: self.layer,
                    points: std::mem::take(&mut self.selected),
                });
                cx.end_gesture();
                true
            }
            "enter" | "escape" => {
                cx.stop_editing();
                true
            }
            _ => false,
        }
    }
}

/// The marks for a vector shape (page coordinates): its outline, every
/// anchor, and the handles of the `selected` points and their neighbors.
pub fn marks(shape: &VectorShape, selected: &[PointId]) -> VectorMarks {
    let shows_handles = |id: PointId| {
        selected.iter().any(|chosen| {
            chosen.subpath_id() == id.subpath_id() && chosen.index.abs_diff(id.index) <= 1
        })
    };
    let mut handles = Vec::new();
    let mut anchors = Vec::new();
    for (id, anchor) in shape.points() {
        anchors.push((anchor.position, selected.contains(&id)));
        if !shows_handles(id) {
            continue;
        }
        for offset in [anchor.handle_in, anchor.handle_out] {
            if offset != Vec2::ZERO {
                handles.push(Segment {
                    from: anchor.position,
                    to: anchor.position + offset,
                });
            }
        }
    }
    VectorMarks {
        path: shape.paths.iter().fold(BezPath::new(), |mut path, part| {
            path.extend(part.to_bez_path());
            path
        }),
        anchors,
        handles,
        preview: None,
    }
}

/// `offset` turned to the nearest 45° direction, keeping its length (shift
/// while placing a point or a handle).
pub fn constrain_to_45(offset: Vec2) -> Vec2 {
    if offset == Vec2::ZERO {
        return offset;
    }
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (offset.y.atan2(offset.x) / step).round() * step;
    Vec2::new(angle.cos(), angle.sin()) * offset.hypot()
}
