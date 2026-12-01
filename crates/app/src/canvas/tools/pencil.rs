//! The pencil: drag to draw a freehand stroke. The stroke previews as a
//! hairline while drawing and becomes one smoothed vector layer
//! (`vector.pencil`) on release; the tool then returns to move.

use gpui::CursorStyle;
use misketch_core::geometry::{BezPath, Point};
use misketch_editor::commands::VectorPencil;

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::{Overlay, VectorMarks};
use crate::canvas::picking::Picker;

/// Freehand points closer than this, in screen pixels, are skipped: they
/// add nothing the smoothing would keep.
const MIN_STEP: f64 = 1.5;

/// The pencil tool.
#[derive(Default)]
pub struct PencilTool {
    stroke: Vec<Point>,
}

impl Tool for PencilTool {
    fn press(&mut self, pointer: &Pointer, _: &mut ToolContext) {
        self.stroke = vec![pointer.page];
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let Some(last) = self.stroke.last() else {
            return;
        };
        if (pointer.page - *last).hypot() * cx.projection().zoom() >= MIN_STEP {
            self.stroke.push(pointer.page);
        }
    }

    fn release(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let mut stroke = std::mem::take(&mut self.stroke);
        if stroke.is_empty() {
            return;
        }
        stroke.push(pointer.page);
        if stroke.len() > 2 {
            let page = cx.projection().page();
            let parent = Picker::new(cx.document(), page, &[], 0.0).drop_target(stroke[0], &[]);
            cx.run(VectorPencil {
                points: stroke.iter().map(|point| [point.x, point.y]).collect(),
                parent: (parent != page).then_some(parent),
                tolerance: Some(cx.projection().page_length(gpui::px(1.))),
            });
        }
        cx.finish();
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        self.stroke.clear();
        cx.finish();
        true
    }

    fn is_busy(&self) -> bool {
        !self.stroke.is_empty()
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        CursorStyle::Crosshair
    }

    fn overlay(&self, overlay: &mut Overlay, _: &ToolView) {
        overlay.handles = false;
        let mut points = self.stroke.iter();
        let Some(first) = points.next() else {
            return;
        };
        let mut path = BezPath::new();
        path.move_to(*first);
        points.for_each(|point| path.line_to(*point));
        overlay.vector = Some(VectorMarks {
            path,
            ..VectorMarks::default()
        });
    }
}
