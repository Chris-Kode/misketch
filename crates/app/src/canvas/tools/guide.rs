//! Placing ruler guides: drag one out of a ruler, drag an existing guide
//! to move it, or drag it back onto its ruler to remove it. The canvas
//! borrows this tool for the length of one drag, as it does the hand.

use gpui::CursorStyle;
use misketch_core::GuideAxis;
use misketch_editor::commands::{GuideAdd, GuideMove, GuideRemove};

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::Overlay;
use crate::canvas::rulers::ruler_at;

/// One guide drag.
pub struct GuideTool {
    axis: GuideAxis,
    /// The guide being moved; `None` while a new one is dragged out.
    index: Option<usize>,
    /// Where the guide is now, in page coordinates.
    position: Option<f64>,
}

impl GuideTool {
    /// Drags a new guide out of the ruler that makes `axis` guides.
    pub fn new_guide(axis: GuideAxis) -> Self {
        Self {
            axis,
            index: None,
            position: None,
        }
    }

    /// Drags the page's guide `index`, which runs along `axis`.
    pub fn existing(axis: GuideAxis, index: usize) -> Self {
        Self {
            axis,
            index: Some(index),
            position: None,
        }
    }

    /// The guide being placed and where, for drawing a new one.
    pub fn dragged(&self) -> Option<(GuideAxis, f64)> {
        match (self.index, self.position) {
            (None, Some(position)) => Some((self.axis, position)),
            _ => None,
        }
    }

    fn along(&self, pointer: &Pointer) -> f64 {
        let at = match self.axis {
            GuideAxis::X => pointer.page.x,
            GuideAxis::Y => pointer.page.y,
        };
        at.round()
    }
}

impl Tool for GuideTool {
    fn press(&mut self, _: &Pointer, cx: &mut ToolContext) {
        if self.index.is_some() {
            cx.begin_gesture();
        }
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let position = self.along(pointer);
        self.position = Some(position);
        if let Some(index) = self.index {
            cx.run(GuideMove {
                layer: None,
                index,
                position,
            });
        }
    }

    fn release(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let on_ruler = ruler_at(cx.projection(), pointer.position) == Some(self.axis);
        match self.index {
            Some(index) => {
                if on_ruler {
                    cx.run(GuideRemove {
                        layer: None,
                        index: Some(index),
                    });
                }
                cx.end_gesture();
            }
            None if !on_ruler && cx.projection().region().contains(&pointer.position) => {
                cx.run(GuideAdd {
                    layer: None,
                    axis: self.axis,
                    position: self.along(pointer),
                });
            }
            None => {}
        }
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        if self.index.is_some() {
            cx.cancel_gesture();
        }
        true
    }

    fn is_busy(&self) -> bool {
        true
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        guide_cursor(self.axis)
    }

    fn overlay(&self, _: &mut Overlay, _: &ToolView) {}
}

/// The cursor over a guide running along `axis`.
pub fn guide_cursor(axis: GuideAxis) -> CursorStyle {
    match axis {
        GuideAxis::X => CursorStyle::ResizeLeftRight,
        GuideAxis::Y => CursorStyle::ResizeUpDown,
    }
}
