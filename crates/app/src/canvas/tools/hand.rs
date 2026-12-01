//! The hand tool: drag to pan. Space-drag borrows it from any tool.

use gpui::{CursorStyle, Pixels, Point as ScreenPoint};

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::Overlay;
use crate::canvas::viewport::View;

/// Pans the view while the button is held.
#[derive(Default)]
pub struct HandTool {
    grab: Option<Grab>,
}

struct Grab {
    view: View,
    start: ScreenPoint<Pixels>,
}

impl Tool for HandTool {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        self.grab = Some(Grab {
            view: cx.projection().view(),
            start: pointer.position,
        });
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        if let Some(grab) = &self.grab {
            cx.set_view(grab.view.panned(pointer.position - grab.start));
        }
    }

    fn release(&mut self, _: &Pointer, _: &mut ToolContext) {
        self.grab = None;
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        match self.grab.take() {
            Some(grab) => {
                cx.set_view(grab.view);
                true
            }
            None => false,
        }
    }

    fn is_busy(&self) -> bool {
        self.grab.is_some()
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        if self.grab.is_some() {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::OpenHand
        }
    }

    fn overlay(&self, _: &mut Overlay, _: &ToolView) {}
}
