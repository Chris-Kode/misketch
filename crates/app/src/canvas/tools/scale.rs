//! Dragging a handle with the scale tool: the selection scales as a whole
//! (sizes, strokes, radii, text and spacing together) through `layer.scale`,
//! keeping the opposite handle in place, or the center with alt.

use misketch_core::geometry::Size;
use misketch_editor::Targets;
use misketch_editor::commands::LayerScale;

use super::{Pointer, ToolContext};
use crate::canvas::selection_box::{Handle, SelectionBox};

/// The smallest factor a drag reaches, so the selection never collapses.
const MIN_FACTOR: f64 = 0.01;

/// A scale-tool handle being dragged.
pub struct ScaleDrag {
    handle: Handle,
    start_box: SelectionBox,
    pixels: bool,
    factor: f64,
}

impl ScaleDrag {
    /// Starts dragging `handle` of your selection.
    pub fn new(handle: Handle, cx: &ToolContext) -> Option<Self> {
        Some(Self {
            handle,
            start_box: SelectionBox::of(cx.document(), &cx.selection())?,
            pixels: cx.snapping().pixels,
            factor: 1.0,
        })
    }

    /// The handle being dragged.
    pub fn handle(&self) -> Handle {
        self.handle
    }

    /// The selection's box as the drag began.
    pub fn start_box(&self) -> &SelectionBox {
        &self.start_box
    }

    /// The selection's size now, for the badge.
    pub fn size(&self) -> Size {
        let start = self.start_box.rect.size();
        Size::new(start.width * self.factor, start.height * self.factor)
    }

    /// Follows the pointer: one `layer.scale` with the total factor since the
    /// drag began.
    pub fn update(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let rect = self.start_box.rect;
        let anchor = if pointer.modifiers.alt {
            rect.center()
        } else {
            self.start_box.transform.inverse() * self.start_box.handle_point(opposite(self.handle))
        };
        let grabbed = self.start_box.transform.inverse() * self.start_box.handle_point(self.handle);
        let reach = grabbed - anchor;
        let along = self.start_box.transform.inverse() * pointer.page - anchor;
        let mut factor = (along.dot(reach) / reach.hypot2().max(f64::EPSILON)).max(MIN_FACTOR);
        if self.pixels {
            factor = whole_pixels(factor, rect.size());
        }
        if (factor - self.factor).abs() < 1e-9 {
            return;
        }
        self.factor = factor;
        let anchor = self.start_box.transform * anchor;
        cx.run(LayerScale {
            layers: Targets::selection(),
            factor,
            anchor_x: Some(anchor.x),
            anchor_y: Some(anchor.y),
        });
    }
}

fn opposite(handle: Handle) -> Handle {
    Handle {
        x: -handle.x,
        y: -handle.y,
    }
}

/// The factor nearest `factor` that makes the longer side a whole number of
/// pixels.
fn whole_pixels(factor: f64, size: Size) -> f64 {
    let longer = size.width.max(size.height);
    if longer <= 0.0 {
        return factor;
    }
    ((longer * factor).round().max(1.0) / longer).max(MIN_FACTOR)
}
