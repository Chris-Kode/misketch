//! The comment tool (`C`): a click pins a new comment there, on the frame
//! under the pointer if there is one, and opens its composer. The tool
//! stays active for the next comment, as in Figma.

use gpui::CursorStyle;

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::comments::CommentTarget;
use crate::canvas::overlay::Overlay;
use crate::canvas::picking::Picker;

/// The comment tool.
#[derive(Default)]
pub struct CommentTool;

impl Tool for CommentTool {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let page = cx.projection().page();
        let frame = Picker::new(cx.document(), page, &[], 0.0).drop_target(pointer.page, &[]);
        cx.open_comment(CommentTarget::Draft {
            at: pointer.page,
            layer: (frame != page).then_some(frame),
        });
    }

    fn moved(&mut self, _: &Pointer, _: &mut ToolContext) {}

    fn release(&mut self, _: &Pointer, _: &mut ToolContext) {}

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        cx.finish();
        true
    }

    fn is_busy(&self) -> bool {
        false
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        CursorStyle::Crosshair
    }

    fn overlay(&self, overlay: &mut Overlay, _: &ToolView) {
        overlay.handles = false;
        overlay.badge = None;
    }
}
