//! Dragging a prototype connection out of a layer's connection handle:
//! a noodle follows the pointer, the frame (or, inside the source's own
//! screen, the layer) it would lead to is highlighted, and releasing over
//! one connects them with `prototype.connect`.

use gpui::CursorStyle;
use misketch_core::NodeId;
use misketch_core::geometry::Point;
use misketch_editor::commands::PrototypeConnect;

use super::{Pointer, Tool, ToolContext, ToolView, layer_quad};
use crate::canvas::overlay::Overlay;
use crate::canvas::picking::Picker;
use crate::canvas::prototype;

/// A connection being dragged from `source`.
pub struct ConnectTool {
    source: NodeId,
    pointer: Option<Point>,
    destination: Option<NodeId>,
}

impl ConnectTool {
    /// Starts dragging a connection from `source`.
    pub fn new(source: NodeId) -> Self {
        Self {
            source,
            pointer: None,
            destination: None,
        }
    }
}

impl Tool for ConnectTool {
    fn press(&mut self, pointer: &Pointer, _cx: &mut ToolContext) {
        self.pointer = Some(pointer.page);
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        self.pointer = Some(pointer.page);
        let document = cx.document();
        let selection = cx.selection();
        let picker = Picker::new(document, cx.projection().page(), &selection, 0.0);
        self.destination = picker
            .deepest(pointer.page)
            .and_then(|layer| prototype::destination(document, self.source, layer));
    }

    fn release(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        self.moved(pointer, cx);
        if let Some(destination) = self.destination.take() {
            cx.run(PrototypeConnect {
                source: self.source,
                destination,
                trigger: None,
                transition: None,
            });
        }
        self.pointer = None;
    }

    fn cancel(&mut self, _cx: &mut ToolContext) -> bool {
        self.pointer = None;
        self.destination = None;
        true
    }

    fn is_busy(&self) -> bool {
        self.pointer.is_some()
    }

    fn cursor(&self, _view: &ToolView) -> CursorStyle {
        CursorStyle::Crosshair
    }

    fn overlay(&self, overlay: &mut Overlay, view: &ToolView) {
        let document = view.editor.document();
        let source = document.world_bounds(self.source);
        let noodle = match (self.destination, self.pointer) {
            (Some(destination), _) => {
                overlay.drop_target = layer_quad(document, destination);
                prototype::noodle(source, document.world_bounds(destination), true)
            }
            (None, Some(pointer)) => prototype::noodle_to_point(source, pointer),
            (None, None) => return,
        };
        overlay.noodles.push(noodle);
        overlay.connection_handle = None;
    }
}
