//! The pen tool, as in Figma: click to add corner points, click and drag
//! to add a smooth point with mirrored handles (alt drags the outgoing
//! handle alone), click the first point to close the path, shift keeps new
//! segments and handles at 45° steps, and enter or esc finishes the path.
//! Each point is one history entry. Vector edit mode's pen places points
//! with [`drag_handles`] too.

use gpui::{CursorStyle, Keystroke};
use misketch_core::geometry::{Point, Vec2};
use misketch_core::{HandleMode, HandleSide, NodeId, PointId, SubpathId};
use misketch_editor::Targets;
use misketch_editor::commands::{
    LayerDelete, SelectionSet, VectorAddPoint, VectorClose, VectorSetHandle, VectorSetPointMode,
    VectorStartPath,
};
use misketch_editor::snap::Segment;

use super::vector_edit::{constrain_to_45, marks};
use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::Overlay;
use crate::canvas::picking::Picker;

/// How close, in screen pixels, a click must come to the first point to
/// close the path.
const CLOSE_DISTANCE: f32 = 6.;
/// Pointer travel, in screen pixels, that turns a click into a handle drag.
const DRAG_THRESHOLD: f32 = 3.;

/// Follows a drag that began at `press` on the just-placed `point`: past
/// the drag threshold, the point gets handles toward the pointer, mirrored
/// on both sides, or with alt only the outgoing one (a broken point); shift
/// keeps them at 45° steps. Runs inside the gesture that placed the point.
pub(super) fn drag_handles(
    layer: NodeId,
    point: PointId,
    press: &Pointer,
    pointer: &Pointer,
    cx: &mut ToolContext,
) {
    if ((pointer.position - press.position).magnitude() as f32) < DRAG_THRESHOLD {
        return;
    }
    let mut handle: Vec2 = pointer.page - press.page;
    if pointer.modifiers.shift {
        handle = constrain_to_45(handle);
    }
    let mode = if pointer.modifiers.alt {
        HandleMode::Independent
    } else {
        HandleMode::Mirrored
    };
    cx.run(VectorSetPointMode {
        layer,
        points: vec![point],
        mode,
    });
    cx.run(VectorSetHandle {
        layer,
        point,
        side: HandleSide::Out,
        dx: handle.x,
        dy: handle.y,
    });
}

/// The pen tool. See the module documentation.
#[derive(Default)]
pub struct PenTool {
    path: Option<OpenPath>,
    /// The point placed by the press in progress, and where it was pressed.
    placing: Option<(PointId, Pointer)>,
    /// The latest pointer, for the preview segment.
    hover: Option<Point>,
}

/// The path being drawn.
struct OpenPath {
    layer: NodeId,
    subpath: SubpathId,
    first: Point,
    last: Point,
    points: usize,
}

impl PenTool {
    /// Ends the path being drawn: keeps it selected and returns to the move
    /// tool; a path with a single point is removed, as in Figma.
    fn finish(&mut self, cx: &mut ToolContext) {
        if let Some(path) = self.path.take() {
            if path.points < 2 {
                cx.run(LayerDelete {
                    layers: Targets::layers([path.layer]),
                });
            } else {
                cx.run(SelectionSet {
                    layers: vec![path.layer],
                });
            }
        }
        cx.finish();
    }

    /// Where the next point goes for a press at `pointer`: shift keeps the
    /// segment from the last point at a 45° step.
    fn next_point(&self, pointer: &Pointer) -> Point {
        match &self.path {
            Some(path) if pointer.modifiers.shift => {
                path.last + constrain_to_45(pointer.page - path.last)
            }
            _ => pointer.page,
        }
    }
}

impl Tool for PenTool {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let at = self.next_point(pointer);
        let near_first = self.path.as_ref().is_some_and(|path| {
            path.points > 1
                && (cx.projection().to_window(path.first) - pointer.position).magnitude() as f32
                    <= CLOSE_DISTANCE
        });
        cx.begin_gesture();
        if near_first && let Some(path) = &self.path {
            cx.run(VectorClose {
                layer: path.layer,
                subpath: path.subpath,
            });
            cx.end_gesture();
            self.finish(cx);
            return;
        }
        let added = match &self.path {
            Some(path) => cx.run(VectorAddPoint {
                layer: path.layer,
                subpath: path.subpath,
                x: at.x,
                y: at.y,
                handle_x: None,
                handle_y: None,
            }),
            None => {
                let page = cx.projection().page();
                let parent = Picker::new(cx.document(), page, &[], 0.0).drop_target(at, &[]);
                cx.run(VectorStartPath {
                    layer: None,
                    parent: (parent != page).then_some(parent),
                    x: at.x,
                    y: at.y,
                    path: None,
                })
            }
        };
        let Some(added) = added else {
            cx.cancel_gesture();
            return;
        };
        let path = self.path.get_or_insert(OpenPath {
            layer: added.layer,
            subpath: added.point.subpath_id(),
            first: at,
            last: at,
            points: 0,
        });
        path.last = at;
        path.points += 1;
        let mut press = *pointer;
        press.page = at;
        self.placing = Some((added.point, press));
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        self.hover = Some(self.next_point(pointer));
        let (Some((point, press)), Some(path)) = (self.placing, &self.path) else {
            return;
        };
        drag_handles(path.layer, point, &press, pointer, cx);
    }

    fn release(&mut self, _: &Pointer, cx: &mut ToolContext) {
        if self.placing.take().is_some() {
            cx.end_gesture();
        }
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        if self.placing.take().is_some() {
            cx.end_gesture();
        }
        self.finish(cx);
        true
    }

    fn is_busy(&self) -> bool {
        self.placing.is_some()
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        CursorStyle::Crosshair
    }

    fn overlay(&self, overlay: &mut Overlay, view: &ToolView) {
        overlay.handles = false;
        overlay.badge = None;
        let Some(path) = &self.path else {
            return;
        };
        overlay.selection = None;
        let document = view.editor.document();
        let Some(shape) = document.vector_shape_on_page(path.layer) else {
            return;
        };
        let last = shape
            .points()
            .filter(|(id, _)| id.subpath_id() == path.subpath)
            .map(|(id, _)| id)
            .last();
        let mut vector = marks(&shape, &last.into_iter().collect::<Vec<_>>());
        if self.placing.is_none() {
            vector.preview = self.hover.map(|hover| Segment {
                from: path.last,
                to: hover,
            });
        }
        overlay.vector = Some(vector);
    }

    fn key(&mut self, keystroke: &Keystroke, cx: &mut ToolContext) -> bool {
        match keystroke.key.as_str() {
            "enter" | "escape" => {
                self.finish(cx);
                true
            }
            _ => false,
        }
    }
}
