//! Vector edit mode, as in Figma: double-click a vector (or a shape, which
//! is converted first) to edit its points, with three tools of its own:
//!
//! - **Move** (`V`): click selects a point or a segment, shift adds points,
//!   cmd-click bends a point between corner and smooth, dragging moves
//!   points, segments or handles (shift locks the axis), Delete removes the
//!   selected points, or the selected segment keeping its points.
//! - **Pen** (`P`): a click on a segment adds a point there; a click on a
//!   point starts drawing from it (a branch, making the layer a vector
//!   network); while drawing, a click on empty canvas adds a point, a click
//!   on the start point closes the path and a click on any other point
//!   connects to it and stops. A click on empty canvas while not drawing
//!   starts a new path in the layer. Esc stops drawing.
//! - **Paint bucket** (`B`): the region under the pointer is highlighted;
//!   a click fills or empties it.
//!
//! Esc (when nothing is being drawn), Enter or a click away from the layer
//! leaves the mode. Every click or drag is one history entry.
//!
//! A shape is converted inside a gesture that stays open: the first edit
//! continues it (one history entry, whose undo gives the shape back), and
//! leaving without an edit cancels it, so looking at a rectangle's points
//! leaves no trace.

use std::cell::RefCell;

use gpui::{CursorStyle, Keystroke};
use misketch_core::geometry::{BezPath, Point, Shape as _, Vec2};
use misketch_core::{
    Document, HandleSide, NodeId, NodeKind, PointId, Region, VectorShape, VectorTarget,
};
use misketch_editor::Targets;
use misketch_editor::commands::{
    VectorAddPoint, VectorBend, VectorBranch, VectorClose, VectorConnect, VectorConvert,
    VectorDeletePoints, VectorDeleteSegment, VectorFillRegion, VectorInsertPoint, VectorMovePoints,
    VectorSetHandle, VectorStartPath,
};
use misketch_editor::snap::Segment;

use super::{Pointer, Tool, ToolContext, ToolView, command_held};
use crate::canvas::overlay::{Overlay, VectorMarks};

/// How far from a point, in screen pixels, a click still grabs it.
const PICK_DISTANCE: f32 = 6.;

/// The tools of vector edit mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditTool {
    /// Select and move points, segments and handles.
    #[default]
    Move,
    /// Add points, branch and connect.
    Pen,
    /// Fill and empty regions.
    PaintBucket,
}

/// Editing one vector layer's points.
pub struct VectorEditing {
    layer: NodeId,
    tool: EditTool,
    selected: Vec<PointId>,
    /// The selected segment, by the point it starts at.
    segment: Option<PointId>,
    drag: Option<Drag>,
    /// The pen's next segment starts here.
    pen: Option<PenFrom>,
    /// The point the pen press in progress placed, and the press: dragging
    /// gives it handles until release (one gesture, one entry).
    placing: Option<(PointId, Pointer)>,
    /// The latest pointer on the page, for previews and the region hover.
    hover: Option<Point>,
    /// The layer's regions (page coordinates) at a document revision.
    regions: RefCell<Option<(u64, Vec<Region>)>>,
    /// The document revision right after converting a shape on entry, while
    /// that conversion's gesture is still open (no edit yet).
    converted_at: Option<u64>,
}

/// Where the pen draws from.
#[derive(Clone, Copy)]
struct PenFrom {
    point: PointId,
    /// Whether `point` ends the open subpath being drawn (the next click
    /// extends it) rather than an existing point (the next click branches).
    extends: bool,
}

enum Drag {
    /// Moving points; `applied` is the offset sent so far.
    Points {
        points: Vec<PointId>,
        start: Point,
        applied: Vec2,
    },
    /// Placing one handle.
    Handle { point: PointId, side: HandleSide },
}

impl VectorEditing {
    /// Starts editing the points of `layer`, a vector or a shape (which is
    /// converted, to be kept only if a point is edited), with the move tool
    /// and nothing selected. Leave with [`VectorEditing::leave`].
    pub fn enter(layer: NodeId, cx: &mut ToolContext) -> Self {
        let is_shape = cx.document().node(layer).is_some_and(|node| {
            matches!(
                node.kind,
                NodeKind::Rectangle
                    | NodeKind::Ellipse
                    | NodeKind::Line
                    | NodeKind::Polygon
                    | NodeKind::Star
            )
        });
        let converted_at = is_shape.then(|| {
            cx.begin_gesture();
            cx.run(VectorConvert {
                layers: Targets::layers([layer]),
            });
            cx.document().revision()
        });
        Self {
            layer,
            tool: EditTool::Move,
            selected: Vec::new(),
            segment: None,
            drag: None,
            pen: None,
            placing: None,
            hover: None,
            regions: RefCell::new(None),
            converted_at,
        }
    }

    /// Ends editing. A shape converted on entry and not edited since goes
    /// back to the shape with no history entry; if anything else changed
    /// the file in the meantime, the conversion is kept with it.
    pub fn leave(self, cx: &mut ToolContext) {
        if let Some(revision) = self.converted_at {
            if cx.document().revision() == revision {
                cx.cancel_gesture();
            } else {
                cx.end_gesture();
            }
        }
    }

    /// The layer being edited.
    pub fn layer(&self) -> NodeId {
        self.layer
    }

    /// Switches the mode's tool (`V`, `P`, `B`), ending any path being drawn.
    pub fn set_tool(&mut self, tool: EditTool) {
        self.tool = tool;
        self.pen = None;
    }

    fn shape(&self, document: &Document) -> Option<VectorShape> {
        document.vector_shape_on_page(self.layer)
    }

    /// Opens the gesture an edit runs in: the one still open from
    /// converting a shape on entry, or a new one.
    fn begin(&mut self, cx: &mut ToolContext) {
        if self.converted_at.take().is_none() {
            cx.begin_gesture();
        }
    }

    /// The region under `point` (page coordinates): the smallest one
    /// containing it. Regions are worked out once per document revision.
    fn region_at(&self, document: &Document, point: Point) -> Option<BezPath> {
        let mut cache = self.regions.borrow_mut();
        let current = cache
            .as_ref()
            .is_some_and(|(revision, _)| *revision == document.revision());
        if !current {
            let regions = self
                .shape(document)
                .map(|shape| shape.regions())
                .unwrap_or_default();
            *cache = Some((document.revision(), regions));
        }
        cache
            .as_ref()?
            .1
            .iter()
            .filter(|region| region.outline.winding(point) % 2 != 0)
            .min_by(|a, b| a.outline.area().abs().total_cmp(&b.outline.area().abs()))
            .map(|region| region.outline.clone())
    }

    /// The two points of the segment starting at `start`.
    fn segment_points(shape: &VectorShape, start: PointId) -> Vec<PointId> {
        let Some(subpath) = shape.subpath(start.subpath_id()) else {
            return Vec::new();
        };
        let next = if start.index + 1 < subpath.anchors.len() {
            start.index + 1
        } else if subpath.closed {
            0
        } else {
            return vec![start];
        };
        vec![
            start,
            PointId {
                index: next,
                ..start
            },
        ]
    }

    fn press_move(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let tolerance = cx.projection().page_length(gpui::px(PICK_DISTANCE));
        let target = cx
            .document()
            .pick_vector(self.layer, pointer.page, tolerance, &self.selected);
        match target {
            Some(VectorTarget::Anchor { point }) if command_held(&pointer.modifiers) => {
                self.begin(cx);
                cx.run(VectorBend {
                    layer: self.layer,
                    points: vec![point],
                });
                cx.end_gesture();
            }
            Some(VectorTarget::Anchor { point }) => {
                self.segment = None;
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
                    points: self.selected.clone(),
                    start: pointer.page,
                    applied: Vec2::ZERO,
                });
            }
            Some(VectorTarget::Handle { point, side }) => {
                self.begin(cx);
                self.drag = Some(Drag::Handle { point, side });
            }
            Some(VectorTarget::Segment { start, .. }) => {
                self.selected.clear();
                self.segment = Some(start);
                let points = self
                    .shape(cx.document())
                    .map(|shape| Self::segment_points(&shape, start))
                    .unwrap_or_default();
                self.begin(cx);
                self.drag = Some(Drag::Points {
                    points,
                    start: pointer.page,
                    applied: Vec2::ZERO,
                });
            }
            None => self.press_away(pointer, cx),
        }
    }

    /// A press on nothing of the layer: inside its box clears the selection,
    /// outside leaves the mode.
    fn press_away(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let tolerance = cx.projection().page_length(gpui::px(PICK_DISTANCE));
        let inside = cx.document().node(self.layer).is_some_and(|node| {
            let local = cx.document().page_to_local(self.layer, pointer.page);
            node.local_bounds()
                .inflate(tolerance, tolerance)
                .contains(local)
        });
        if inside {
            self.selected.clear();
            self.segment = None;
        } else {
            cx.stop_editing();
        }
    }

    fn press_pen(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let tolerance = cx.projection().page_length(gpui::px(PICK_DISTANCE));
        let target = cx
            .document()
            .pick_vector(self.layer, pointer.page, tolerance, &[]);
        let at = pointer.page;
        // Picking the point to draw from changes nothing yet.
        if let (None, Some(VectorTarget::Anchor { point })) = (self.pen, target) {
            self.pen = Some(PenFrom {
                point,
                extends: false,
            });
            return;
        }
        self.begin(cx);
        match (self.pen, target) {
            // Drawing, onto an existing point: close or connect, and stop.
            (Some(from), Some(VectorTarget::Anchor { point })) => {
                if from.extends && point.subpath_id() == from.point.subpath_id() && point.index == 0
                {
                    cx.run(VectorClose {
                        layer: self.layer,
                        subpath: point.subpath_id(),
                    });
                } else if point != from.point {
                    cx.run(VectorConnect {
                        layer: self.layer,
                        a: from.point,
                        b: point,
                    });
                }
                self.pen = None;
            }
            // Drawing, onto anything else: a new point.
            (Some(from), _) => {
                let added = if from.extends {
                    cx.run(VectorAddPoint {
                        layer: self.layer,
                        subpath: from.point.subpath_id(),
                        x: at.x,
                        y: at.y,
                        handle_x: None,
                        handle_y: None,
                    })
                } else {
                    cx.run(VectorBranch {
                        layer: self.layer,
                        point: from.point,
                        x: at.x,
                        y: at.y,
                        handle_x: None,
                        handle_y: None,
                    })
                };
                self.pen = added.map(|added| PenFrom {
                    point: added.point,
                    extends: true,
                });
                if let Some(pen) = self.pen {
                    self.placing = Some((pen.point, *pointer));
                    return;
                }
            }
            // Not drawing, on a segment: a point there.
            (None, Some(VectorTarget::Segment { start, t })) => {
                let inserted = cx.run(VectorInsertPoint {
                    layer: self.layer,
                    segment: start,
                    t,
                });
                if let Some(inserted) = inserted {
                    self.selected = vec![inserted.point];
                }
            }
            // Not drawing, on empty canvas: a new path in the layer.
            (None, _) => {
                let started = cx.run(VectorStartPath {
                    layer: Some(self.layer),
                    parent: None,
                    x: at.x,
                    y: at.y,
                    path: None,
                });
                self.pen = started.map(|started| PenFrom {
                    point: started.point,
                    extends: true,
                });
                if let Some(pen) = self.pen {
                    self.placing = Some((pen.point, *pointer));
                    return;
                }
            }
        }
        cx.end_gesture();
    }

    fn press_bucket(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        if self.region_at(cx.document(), pointer.page).is_none() {
            self.press_away(pointer, cx);
            return;
        }
        self.begin(cx);
        cx.run(VectorFillRegion {
            layer: self.layer,
            region: None,
            point: Some([pointer.page.x, pointer.page.y]),
            filled: None,
            fills: None,
        });
        cx.end_gesture();
    }
}

impl Tool for VectorEditing {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        match self.tool {
            EditTool::Move => self.press_move(pointer, cx),
            EditTool::Pen => self.press_pen(pointer, cx),
            EditTool::PaintBucket => self.press_bucket(pointer, cx),
        }
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        self.hover = Some(pointer.page);
        if let Some((point, press)) = self.placing {
            super::pen::drag_handles(self.layer, point, &press, pointer, cx);
            return;
        }
        match &mut self.drag {
            Some(Drag::Points {
                points,
                start,
                applied,
            }) => {
                let mut offset = pointer.page - *start;
                if pointer.modifiers.shift {
                    if offset.x.abs() > offset.y.abs() {
                        offset.y = 0.0;
                    } else {
                        offset.x = 0.0;
                    }
                }
                let step = offset - *applied;
                if step != Vec2::ZERO && !points.is_empty() {
                    *applied = offset;
                    cx.run(VectorMovePoints {
                        layer: self.layer,
                        points: points.clone(),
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
        if self.drag.take().is_some() || self.placing.take().is_some() {
            cx.end_gesture();
        }
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        if self.placing.take().is_some() {
            // Esc while dragging out handles keeps the point, as the pen does.
            cx.end_gesture();
            return true;
        }
        if self.drag.take().is_some() {
            cx.cancel_gesture();
            // Cancelling the first edit also undoes the conversion it
            // continued: the layer is a shape again.
            let still_vector = cx
                .document()
                .node(self.layer)
                .is_some_and(|node| node.kind == NodeKind::Vector);
            if !still_vector {
                cx.stop_editing();
            }
        } else if self.pen.take().is_none() {
            cx.stop_editing();
        }
        true
    }

    fn is_busy(&self) -> bool {
        self.drag.is_some() || self.placing.is_some()
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        match self.tool {
            EditTool::Move => CursorStyle::Arrow,
            EditTool::Pen | EditTool::PaintBucket => CursorStyle::Crosshair,
        }
    }

    fn overlay(&self, overlay: &mut Overlay, view: &ToolView) {
        overlay.handles = false;
        overlay.badge = None;
        overlay.selection = None;
        overlay.members.clear();
        let document = view.editor.document();
        let Some(shape) = self.shape(document) else {
            return;
        };
        let mut vector = marks(&shape, &self.selected);
        let hover = view.pointer.map(|pointer| pointer.page);
        match self.tool {
            EditTool::Move => {
                overlay.segment =
                    self.segment
                        .and_then(|start| shape.segment(start))
                        .map(|curve| {
                            let mut path = BezPath::new();
                            path.move_to(curve.p0);
                            path.curve_to(curve.p1, curve.p2, curve.p3);
                            path
                        });
            }
            EditTool::Pen => {
                if let (Some(from), Some(hover)) = (self.pen, hover)
                    && self.placing.is_none()
                    && let Some(start) = shape.anchor(from.point)
                {
                    // The preview snaps to a point it would connect to.
                    let tolerance = view.projection.page_length(gpui::px(PICK_DISTANCE));
                    let to = match shape.pick(hover, tolerance, &[]) {
                        Some(VectorTarget::Anchor { point }) => {
                            shape.anchor(point).map_or(hover, |anchor| anchor.position)
                        }
                        _ => hover,
                    };
                    vector.preview = Some(Segment {
                        from: start.position,
                        to,
                    });
                    if to != hover {
                        vector.anchors.push((to, true));
                    }
                }
            }
            EditTool::PaintBucket => {
                overlay.region = hover.and_then(|hover| self.region_at(document, hover));
            }
        }
        overlay.vector = Some(vector);
    }

    fn key(&mut self, keystroke: &Keystroke, cx: &mut ToolContext) -> bool {
        match keystroke.key.as_str() {
            "backspace" | "delete" if !self.selected.is_empty() => {
                self.begin(cx);
                cx.run(VectorDeletePoints {
                    layer: self.layer,
                    points: std::mem::take(&mut self.selected),
                });
                cx.end_gesture();
                true
            }
            "backspace" | "delete" if self.segment.is_some() => {
                if let Some(segment) = self.segment.take() {
                    self.begin(cx);
                    cx.run(VectorDeleteSegment {
                        layer: self.layer,
                        segment,
                    });
                    cx.end_gesture();
                }
                true
            }
            "escape" if self.pen.is_some() => {
                self.pen = None;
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
    let mut anchors: Vec<(Point, bool)> = Vec::new();
    for (id, anchor) in shape.points() {
        // Points at one spot (a junction of a vector network) show as one.
        let chosen = selected.contains(&id);
        match anchors
            .iter_mut()
            .find(|(at, _)| at.distance(anchor.position) < 1e-6)
        {
            Some((_, shown)) => *shown |= chosen,
            None => anchors.push((anchor.position, chosen)),
        }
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
