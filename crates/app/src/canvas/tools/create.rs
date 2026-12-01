//! Shape tools (frame, section, rectangle, ellipse, line, arrow, polygon,
//! star), as in Figma: drag to draw with a live size badge, shift for a
//! square, circle or 15° line, alt to draw from the center, click to place
//! a default-size shape. The new layer goes into the frame under the
//! pointer, and the tool returns to move afterwards.

use gpui::CursorStyle;
use misketch_core::NodeId;
use misketch_core::geometry::{Point, Rect, Vec2};
use misketch_editor::commands::{
    ArrowCreate, EllipseCreate, FrameCreate, LayerSet, LineCreate, Placement, PolygonCreate,
    RectangleCreate, SectionCreate, StarCreate,
};
use misketch_editor::{Properties, Targets};

use super::move_tool::number;
use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::{Badge, Overlay};
use crate::canvas::picking::Picker;
use crate::toolbar::Tool as ToolKind;

/// The size of a shape placed by a click, in page pixels (Figma's default).
const DEFAULT_SIZE: f64 = 100.;
/// Line angles snap to multiples of this with shift, in degrees.
const LINE_STEP: f64 = 15.;
/// Pointer travel, in screen pixels, that turns a press into a drag.
const DRAG_THRESHOLD: f32 = 4.;

/// Draws one kind of shape.
pub struct ShapeTool {
    kind: ToolKind,
    drawing: Option<Drawing>,
}

struct Drawing {
    start: Pointer,
    parent: NodeId,
    layer: Option<NodeId>,
    /// The shape's page box (or, for lines, from start to end).
    shape: Rect,
    /// Whether to keep the shape on whole pixels (preferences).
    pixels: bool,
}

impl ShapeTool {
    /// A tool drawing `kind` (one of the shape tools of the toolbar).
    pub fn new(kind: ToolKind) -> Self {
        Self {
            kind,
            drawing: None,
        }
    }

    fn is_line(&self) -> bool {
        matches!(self.kind, ToolKind::Line | ToolKind::Arrow)
    }

    /// The box (or line) from the press to `pointer`, with shift and alt.
    fn shape(&self, start: Point, pointer: &Pointer, pixels: bool) -> Rect {
        let mut end = pointer.page;
        let mut delta = end - start;
        if pointer.modifiers.shift {
            if self.is_line() {
                let length = delta.hypot();
                let angle = delta.y.atan2(delta.x).to_degrees();
                let snapped = ((angle / LINE_STEP).round() * LINE_STEP).to_radians();
                delta = Vec2::new(snapped.cos(), snapped.sin()) * length;
            } else {
                let side = delta.x.abs().max(delta.y.abs());
                delta = Vec2::new(side.copysign(delta.x), side.copysign(delta.y));
            }
            end = start + delta;
        }
        let begin = if pointer.modifiers.alt {
            start - delta
        } else {
            start
        };
        if self.is_line() {
            return Rect::new(begin.x, begin.y, end.x, end.y);
        }
        let rect = Rect::from_points(begin, end);
        if !pixels {
            return rect;
        }
        // Whole pixels, as Figma draws with the pixel grid on.
        Rect::new(
            rect.x0.round(),
            rect.y0.round(),
            rect.x1.round(),
            rect.y1.round(),
        )
    }

    /// Creates the layer in `parent` at `rect` (page) and returns its id.
    fn create(&self, parent: NodeId, rect: Rect, cx: &mut ToolContext) -> Option<NodeId> {
        let page = cx.projection().page();
        let origin = cx
            .document()
            .page_to_local(parent, Point::new(rect.x0, rect.y0));
        let length = if self.is_line() {
            (Point::new(rect.x1, rect.y1) - origin).hypot()
        } else {
            rect.width()
        };
        let placement = Placement {
            parent: (parent != page).then_some(parent),
            x: Some(origin.x),
            y: Some(origin.y),
            width: Some(length.max(1.0)),
            height: (!self.is_line()).then_some(rect.height().max(1.0)),
            ..Placement::default()
        };
        let created = match self.kind {
            ToolKind::Frame => cx.run(FrameCreate {
                placement,
                ..Default::default()
            }),
            ToolKind::Section => cx.run(SectionCreate { placement }),
            ToolKind::Ellipse => cx.run(EllipseCreate {
                placement,
                ..Default::default()
            }),
            ToolKind::Line => cx.run(LineCreate {
                placement,
                ..Default::default()
            }),
            ToolKind::Arrow => cx.run(ArrowCreate {
                placement,
                ..Default::default()
            }),
            ToolKind::Polygon => cx.run(PolygonCreate {
                placement,
                ..Default::default()
            }),
            ToolKind::Star => cx.run(StarCreate {
                placement,
                ..Default::default()
            }),
            _ => cx.run(RectangleCreate {
                placement,
                ..Default::default()
            }),
        };
        created.map(|created| created.id)
    }

    /// Moves and resizes the drawn layer to `rect` (page).
    fn reshape(&self, layer: NodeId, parent: NodeId, rect: Rect, cx: &mut ToolContext) {
        let document = cx.document();
        let properties = if self.is_line() {
            let start = Point::new(rect.x0, rect.y0);
            let end = Point::new(rect.x1, rect.y1);
            let origin = document.page_to_local(parent, start);
            let along = document.page_to_local(parent, end) - origin;
            Properties {
                x: Some(origin.x),
                y: Some(origin.y),
                width: Some(along.hypot().max(1.0)),
                rotation: Some(-along.y.atan2(along.x).to_degrees()),
                ..Properties::default()
            }
        } else {
            let origin = document.page_to_local(parent, rect.origin());
            Properties {
                x: Some(origin.x),
                y: Some(origin.y),
                width: Some(rect.width().max(1.0)),
                height: Some(rect.height().max(1.0)),
                ..Properties::default()
            }
        };
        cx.run(LayerSet {
            layers: Targets::layers([layer]),
            properties,
        });
    }
}

impl Tool for ShapeTool {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let page = cx.projection().page();
        let mut start = *pointer;
        let pixels = cx.snapping().pixels;
        if !self.is_line() && pixels {
            start.page = Point::new(start.page.x.round(), start.page.y.round());
        }
        let parent = Picker::new(cx.document(), page, &[], 0.0).drop_target(start.page, &[]);
        self.drawing = Some(Drawing {
            start,
            parent,
            layer: None,
            shape: Rect::from_origin_size(start.page, (0.0, 0.0)),
            pixels,
        });
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let Some(drawing) = &self.drawing else {
            return;
        };
        let travelled = (pointer.position - drawing.start.position).magnitude() as f32;
        if drawing.layer.is_none() && travelled < DRAG_THRESHOLD {
            return;
        }
        let shape = self.shape(drawing.start.page, pointer, drawing.pixels);
        let (parent, layer) = (drawing.parent, drawing.layer);
        let layer = match layer {
            Some(layer) => {
                self.reshape(layer, parent, shape, cx);
                Some(layer)
            }
            None => {
                cx.begin_gesture();
                self.create(parent, shape, cx)
            }
        };
        if let Some(drawing) = &mut self.drawing {
            drawing.layer = layer;
            drawing.shape = shape;
        }
    }

    fn release(&mut self, _: &Pointer, cx: &mut ToolContext) {
        let Some(drawing) = self.drawing.take() else {
            return;
        };
        if drawing.layer.is_some() {
            cx.end_gesture();
        } else {
            let origin = drawing.start.page;
            let rect = if self.is_line() {
                Rect::new(origin.x, origin.y, origin.x + DEFAULT_SIZE, origin.y)
            } else {
                Rect::from_origin_size(origin, (DEFAULT_SIZE, DEFAULT_SIZE))
            };
            self.create(drawing.parent, rect, cx);
        }
        cx.finish();
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        match self.drawing.take() {
            Some(drawing) => {
                if drawing.layer.is_some() {
                    cx.cancel_gesture();
                }
                true
            }
            None => {
                cx.finish();
                true
            }
        }
    }

    fn is_busy(&self) -> bool {
        self.drawing.is_some()
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        CursorStyle::Crosshair
    }

    fn overlay(&self, overlay: &mut Overlay, _: &ToolView) {
        overlay.handles = false;
        let Some(drawing) = self
            .drawing
            .as_ref()
            .filter(|drawing| drawing.layer.is_some())
        else {
            return;
        };
        let shape = drawing.shape;
        let text = if self.is_line() {
            number((Point::new(shape.x1, shape.y1) - Point::new(shape.x0, shape.y0)).hypot())
        } else {
            format!("{} × {}", number(shape.width()), number(shape.height()))
        };
        overlay.badge = Some(Badge {
            text: text.into(),
            anchor: Point::new((shape.x0 + shape.x1) / 2.0, shape.y0.max(shape.y1)),
        });
    }
}
