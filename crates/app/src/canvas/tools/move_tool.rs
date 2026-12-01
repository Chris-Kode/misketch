//! The move tool, as in Figma: click to select (see [`crate::canvas::picking`]
//! for the rules), drag to move with smart guides and pixel snapping, drop
//! into another frame, reorder inside auto layout, marquee from empty
//! canvas, resize from the handles and rotate just outside the corners.

use gpui::CursorStyle;
use misketch_core::geometry::{Affine, Point, Rect, Size, Vec2};
use misketch_core::{Document, NodeId, NodeKind};
use misketch_editor::commands::{
    LayerDuplicate, LayerMove, LayerMoveInto, LayerRotate, LayerSet, SelectionAdd, SelectionClear,
    SelectionRemove, SelectionSet,
};
use misketch_editor::snap::{self, Segment, Snap};
use misketch_editor::{Properties, Targets};

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::measure;
use crate::canvas::overlay::{Badge, Overlay};
use crate::canvas::picking::Picker;
use crate::canvas::selection_box::{Grip, Handle, SelectionBox};
use crate::canvas::viewport::Projection;
use crate::theme::metrics;

/// How far the pointer travels, in screen pixels, before a press becomes a
/// drag. The 4px spacing step: below it, a click wobbles; above it, a drag
/// feels late.
const DRAG_THRESHOLD: f32 = 4.;
/// How close, in screen pixels, an edge must come to snap.
const SNAP_DISTANCE: f32 = 6.;
/// Rotation steps with shift held, in degrees.
const ROTATION_STEP: f64 = 15.;

/// The move tool. See the module documentation.
#[derive(Default)]
pub struct MoveTool {
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// The button is down but has not moved far enough to drag.
    Pressed {
        start: Pointer,
        target: PressTarget,
    },
    Moving(MoveDrag),
    Resizing(ResizeDrag),
    Rotating(RotateDrag),
    Marquee {
        start: Point,
        current: Point,
        base: Vec<NodeId>,
    },
}

/// What a press landed on.
enum PressTarget {
    Grip(Grip),
    /// The selection (to move); `pick` is what a click without a drag
    /// selects on release.
    Layers {
        pick: Option<NodeId>,
    },
    Empty,
}

impl Tool for MoveTool {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let selection = cx.selection();
        let page = cx.projection().page();
        let tolerance = cx.projection().page_length(metrics::SPACE_1);
        let grip = SelectionBox::of(cx.document(), &selection)
            .and_then(|selection| selection.grip_at(pointer.position, cx.projection()));
        if pointer.clicks >= 2 {
            self.double_click(pointer, &selection, cx);
            self.state = State::Pressed {
                start: *pointer,
                target: PressTarget::Layers { pick: None },
            };
            return;
        }
        let picker = Picker::new(cx.document(), page, &selection, tolerance);
        let target = if let Some(grip) = grip.filter(|_| !pointer.modifiers.shift) {
            PressTarget::Grip(grip)
        } else if super::command_held(&pointer.modifiers) || pointer.modifiers.shift {
            let picked = if super::command_held(&pointer.modifiers) {
                picker.deepest(pointer.page)
            } else {
                picker.click(pointer.page)
            };
            match picked {
                Some(layer) if pointer.modifiers.shift && selection.contains(&layer) => {
                    cx.run(SelectionRemove {
                        layers: vec![layer],
                    });
                    PressTarget::Empty
                }
                Some(layer) if pointer.modifiers.shift => {
                    cx.run(SelectionAdd {
                        layers: vec![layer],
                    });
                    PressTarget::Layers { pick: None }
                }
                Some(layer) => {
                    cx.run(SelectionSet {
                        layers: vec![layer],
                    });
                    PressTarget::Layers { pick: None }
                }
                None => PressTarget::Empty,
            }
        } else if picker.selected_at(pointer.page).is_some() {
            PressTarget::Layers {
                pick: picker.click(pointer.page),
            }
        } else if let Some(layer) = picker.click(pointer.page) {
            cx.run(SelectionSet {
                layers: vec![layer],
            });
            PressTarget::Layers { pick: None }
        } else {
            if !selection.is_empty() {
                cx.run(SelectionClear {});
            }
            PressTarget::Empty
        };
        self.state = State::Pressed {
            start: *pointer,
            target,
        };
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        if let State::Pressed { start, target } = &self.state {
            let travelled = (pointer.position - start.position).magnitude() as f32;
            if travelled < DRAG_THRESHOLD {
                return;
            }
            let start = *start;
            self.state = match target {
                PressTarget::Grip(Grip::Resize(handle)) => {
                    cx.begin_gesture();
                    match ResizeDrag::new(*handle, &start, cx) {
                        Some(drag) => State::Resizing(drag),
                        None => State::Idle,
                    }
                }
                PressTarget::Grip(Grip::Rotate(_)) => {
                    cx.begin_gesture();
                    match RotateDrag::new(&start, cx) {
                        Some(drag) => State::Rotating(drag),
                        None => State::Idle,
                    }
                }
                PressTarget::Layers { .. } => {
                    cx.begin_gesture();
                    if pointer.modifiers.alt {
                        cx.run(LayerDuplicate::default());
                    }
                    match MoveDrag::new(&start, cx) {
                        Some(drag) => State::Moving(drag),
                        None => State::Idle,
                    }
                }
                PressTarget::Empty => State::Marquee {
                    start: start.page,
                    current: start.page,
                    base: if start.modifiers.shift {
                        cx.selection()
                    } else {
                        Vec::new()
                    },
                },
            };
        }
        match &mut self.state {
            State::Moving(drag) => drag.update(pointer, cx),
            State::Resizing(drag) => drag.update(pointer, cx),
            State::Rotating(drag) => drag.update(pointer, cx),
            State::Marquee {
                start,
                current,
                base,
            } => {
                *current = pointer.page;
                let rect = Rect::from_points(*start, *current);
                let selection = cx.selection();
                let picker = Picker::new(cx.document(), cx.projection().page(), &selection, 0.0);
                let mut layers = base.clone();
                for layer in picker.marquee(rect) {
                    if !layers.contains(&layer) {
                        layers.push(layer);
                    }
                }
                if layers != selection {
                    cx.run(SelectionSet { layers });
                }
            }
            State::Idle | State::Pressed { .. } => {}
        }
    }

    fn release(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        match std::mem::take(&mut self.state) {
            State::Pressed {
                target: PressTarget::Layers { pick: Some(pick) },
                ..
            } => {
                if cx.selection() != [pick] {
                    cx.run(SelectionSet { layers: vec![pick] });
                }
            }
            State::Moving(drag) => {
                drag.drop(pointer, cx);
                cx.end_gesture();
            }
            State::Resizing(_) | State::Rotating(_) => cx.end_gesture(),
            State::Idle | State::Pressed { .. } | State::Marquee { .. } => {}
        }
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        match std::mem::take(&mut self.state) {
            State::Moving(_) | State::Resizing(_) | State::Rotating(_) => {
                cx.cancel_gesture();
                true
            }
            State::Marquee { base, .. } => {
                cx.run(SelectionSet { layers: base });
                true
            }
            State::Pressed { .. } => true,
            State::Idle => false,
        }
    }

    fn is_busy(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    fn cursor(&self, view: &ToolView) -> CursorStyle {
        let grip = |pointer: &Pointer| {
            let selection = SelectionBox::of(view.editor.document(), view.selection())?;
            let grip = selection.grip_at(pointer.position, view.projection)?;
            Some(selection.cursor(grip))
        };
        match &self.state {
            State::Resizing(drag) => drag.start_box.cursor(Grip::Resize(drag.handle)),
            State::Rotating(_) => CursorStyle::Crosshair,
            State::Idle | State::Pressed { .. } => view
                .pointer
                .as_ref()
                .and_then(grip)
                .unwrap_or(CursorStyle::Arrow),
            State::Moving(_) | State::Marquee { .. } => CursorStyle::Arrow,
        }
    }

    fn overlay(&self, overlay: &mut Overlay, view: &ToolView) {
        let document = view.editor.document();
        let selection = view.selection();
        overlay.handles = matches!(
            self.state,
            State::Idle | State::Pressed { .. } | State::Resizing(_)
        );
        match &self.state {
            State::Idle | State::Pressed { .. } => {
                if let Some(pointer) = &view.pointer {
                    let hover = hovered(document, view.projection, selection, pointer);
                    if let Some(hover) = hover.filter(|hover| !selection.contains(hover)) {
                        overlay.hover.extend(layer_quad(document, hover));
                        if pointer.modifiers.alt {
                            overlay.measures = measure::distances(document, selection, hover);
                        }
                    } else if pointer.modifiers.alt
                        && let Some(parent) =
                            selection_parent(document, selection, view.projection.page())
                    {
                        overlay.measures = measure::distances(document, selection, parent);
                    }
                }
            }
            State::Moving(drag) => {
                overlay.guides.clone_from(&drag.snap.guides);
                overlay.gaps.clone_from(&drag.snap.gaps);
                overlay.drop_target = drag
                    .drop_target
                    .filter(|target| Some(*target) != drag.parent)
                    .and_then(|target| layer_quad(document, target));
                overlay.insertion = drag.insertion;
            }
            State::Resizing(drag) => {
                overlay.guides.clone_from(&drag.guides);
            }
            State::Rotating(drag) => {
                overlay.badge = Some(Badge {
                    text: format!("{}°", number(drag.angle())).into(),
                    anchor: bottom_of(overlay.selection.as_ref()),
                });
                return;
            }
            State::Marquee { start, current, .. } => {
                overlay.marquee = Some(Rect::from_points(*start, *current));
            }
        }
        if let Some(selection) = &overlay.selection {
            let size = selection.rect.size();
            overlay.badge = Some(Badge {
                text: format!("{} × {}", number(size.width), number(size.height)).into(),
                anchor: bottom_of(Some(selection)),
            });
        }
    }
}

impl MoveTool {
    fn double_click(&mut self, pointer: &Pointer, selection: &[NodeId], cx: &mut ToolContext) {
        let page = cx.projection().page();
        let tolerance = cx.projection().page_length(metrics::SPACE_1);
        let picker = Picker::new(cx.document(), page, selection, tolerance);
        if let Some(child) = picker.enter(pointer.page) {
            cx.run(SelectionSet {
                layers: vec![child],
            });
            if is_text(cx.document(), child) {
                cx.edit_text(child);
            }
            return;
        }
        let picked = picker.click(pointer.page);
        if let Some(text) = picked
            .or_else(|| picker.selected_at(pointer.page))
            .filter(|layer| is_text(cx.document(), *layer))
        {
            cx.run(SelectionSet { layers: vec![text] });
            cx.edit_text(text);
        }
    }
}

/// What a click at the pointer would select, for the hover outline.
fn hovered(
    document: &Document,
    projection: &Projection,
    selection: &[NodeId],
    pointer: &Pointer,
) -> Option<NodeId> {
    let picker = Picker::new(
        document,
        projection.page(),
        selection,
        projection.page_length(metrics::SPACE_1),
    );
    if super::command_held(&pointer.modifiers) {
        picker.deepest(pointer.page)
    } else {
        picker.click(pointer.page)
    }
}

/// The parent the selection sits in, if it is not the page: what alt shows
/// distances to when nothing else is hovered.
fn selection_parent(document: &Document, selection: &[NodeId], page: NodeId) -> Option<NodeId> {
    let parent = document.parent(*selection.first()?)?;
    (parent != page).then_some(parent)
}

fn is_text(document: &Document, layer: NodeId) -> bool {
    document
        .node(layer)
        .is_some_and(|node| node.kind == NodeKind::Text)
}

/// The four page corners of a layer's own box.
pub fn layer_quad(document: &Document, layer: NodeId) -> Option<[Point; 4]> {
    SelectionBox::of(document, &[layer]).map(|bounds| bounds.corners())
}

/// The point under a box's lowest corner, centered: where its badge hangs.
fn bottom_of(selection: Option<&SelectionBox>) -> Point {
    let Some(selection) = selection else {
        return Point::ZERO;
    };
    let corners = selection.corners();
    let bottom = corners
        .iter()
        .map(|corner| corner.y)
        .fold(f64::NEG_INFINITY, f64::max);
    Point::new(selection.center().x, bottom)
}

/// A value for a badge: whole numbers bare, others to one decimal.
pub fn number(value: f64) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded:.1}")
    }
}

/// Dragging the selection.
struct MoveDrag {
    layers: Vec<NodeId>,
    start: Point,
    start_bounds: Rect,
    candidates: Vec<Rect>,
    applied: Vec2,
    snap: Snap,
    /// The parent of the dragged layers when they all share one.
    parent: Option<NodeId>,
    drop_target: Option<NodeId>,
    insertion: Option<Segment>,
}

impl MoveDrag {
    fn new(start: &Pointer, cx: &ToolContext) -> Option<Self> {
        let layers = cx.selection();
        let document = cx.document();
        let start_bounds = document.bounds_of(layers.iter().copied())?;
        let mut parents = layers.iter().filter_map(|layer| document.parent(*layer));
        let first = parents.next();
        let parent = first.filter(|first| parents.all(|other| other == *first));
        Some(Self {
            candidates: snap::candidates(document, &layers),
            layers,
            start: start.page,
            start_bounds,
            applied: Vec2::ZERO,
            snap: Snap::default(),
            parent,
            drop_target: None,
            insertion: None,
        })
    }

    fn update(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let projection = *cx.projection();
        let mut delta = pointer.page - self.start;
        if pointer.modifiers.shift {
            if delta.x.abs() > delta.y.abs() {
                delta.y = 0.0;
            } else {
                delta.x = 0.0;
            }
        }
        self.snap = snap::snap(
            self.start_bounds + delta,
            &self.candidates,
            projection.page_length(gpui::px(SNAP_DISTANCE)),
        );
        delta += self.snap.offset;
        let to_pixels = snap::snap_to_pixels(self.start_bounds + delta);
        if self.snap.offset.x == 0.0 {
            delta.x += to_pixels.x;
        }
        if self.snap.offset.y == 0.0 {
            delta.y += to_pixels.y;
        }
        if pointer.modifiers.shift {
            // Keep the constrained axis exactly still.
            let raw = pointer.page - self.start;
            if raw.x.abs() > raw.y.abs() {
                delta.y = 0.0;
            } else {
                delta.x = 0.0;
            }
        }

        let target = Picker::new(cx.document(), projection.page(), &[], 0.0)
            .drop_target(pointer.page, &self.layers);
        self.drop_target = Some(target);
        self.insertion = None;
        let reorders = self.parent == Some(target) && flows(cx.document(), target);
        if reorders {
            self.reorder(target, pointer.page, cx);
            return;
        }
        let step = delta - self.applied;
        if step != Vec2::ZERO {
            cx.run(LayerMove {
                layers: Targets::layers(self.layers.clone()),
                dx: step.x,
                dy: step.y,
            });
            self.applied = delta;
        }
    }

    /// Reorders the dragged layers inside an auto layout parent, live.
    fn reorder(&mut self, parent: NodeId, at: Point, cx: &mut ToolContext) {
        let document = cx.document();
        let index = document.flow_index_at(parent, at, &self.layers);
        let current = self
            .layers
            .first()
            .and_then(|layer| document.index_in_parent(*layer));
        let siblings_below = document
            .children(parent)
            .iter()
            .take(current.unwrap_or(0))
            .filter(|child| !self.layers.contains(child))
            .count();
        if current.is_some() && siblings_below != index {
            cx.run(LayerMoveInto {
                layers: Targets::layers(self.layers.clone()),
                parent,
                index: Some(index),
            });
        }
    }

    fn drop(self, pointer: &Pointer, cx: &mut ToolContext) {
        let Some(target) = self.drop_target else {
            return;
        };
        if self.parent == Some(target) {
            return;
        }
        let index = flows(cx.document(), target).then(|| {
            cx.document()
                .flow_index_at(target, pointer.page, &self.layers)
        });
        cx.run(LayerMoveInto {
            layers: Targets::layers(self.layers),
            parent: target,
            index,
        });
    }
}

/// Whether a container lays its children out (auto layout).
fn flows(document: &Document, container: NodeId) -> bool {
    document.node(container).is_some_and(|node| {
        node.layout.mode != misketch_core::LayoutMode::None
            && matches!(
                node.kind,
                NodeKind::Frame | NodeKind::Component | NodeKind::ComponentSet | NodeKind::Instance
            )
    })
}

/// One layer's state when a resize began.
struct ResizeStart {
    layer: NodeId,
    parent: NodeId,
    /// Local to parent.
    transform: Affine,
    size: Size,
    /// Page-aligned bounds.
    bounds: Rect,
}

/// Dragging a resize handle.
struct ResizeDrag {
    handle: Handle,
    start_box: SelectionBox,
    layers: Vec<ResizeStart>,
    candidates: Vec<Rect>,
    guides: Vec<Segment>,
}

impl ResizeDrag {
    fn new(handle: Handle, _start: &Pointer, cx: &ToolContext) -> Option<Self> {
        let selection = cx.selection();
        let document = cx.document();
        let start_box = SelectionBox::of(document, &selection)?;
        let layers = selection
            .iter()
            .filter_map(|layer| {
                let node = document.node(*layer)?;
                Some(ResizeStart {
                    layer: *layer,
                    parent: document.parent(*layer)?,
                    transform: node.transform,
                    size: node.size,
                    bounds: document.world_bounds(*layer),
                })
            })
            .collect();
        Some(Self {
            handle,
            start_box,
            candidates: snap::candidates(document, &selection),
            layers,
            guides: Vec::new(),
        })
    }

    fn update(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let projection = *cx.projection();
        let local = self.start_box.transform.inverse() * pointer.page;
        let mut rect = self.resized(local, pointer);
        self.guides.clear();
        if is_axis_aligned(self.start_box.transform) && !pointer.modifiers.shift {
            rect = self.snap_edges(rect, pointer, &projection);
        }
        self.apply(rect, cx);
    }

    /// The box with the dragged sides at `local` (box coordinates), honoring
    /// shift (keep proportions) and alt (from the center). Sides never cross:
    /// a box squeezed past its opposite side stays a hairline wide.
    fn resized(&self, local: Point, pointer: &Pointer) -> Rect {
        let start = self.start_box.rect;
        let center = start.center();
        let (mut x0, mut y0, mut x1, mut y1) = (start.x0, start.y0, start.x1, start.y1);
        let alt = pointer.modifiers.alt;
        match self.handle.x {
            1 => {
                x1 = local.x.max(x0);
                if alt {
                    x1 = local.x.max(center.x);
                    x0 = 2.0 * center.x - x1;
                }
            }
            -1 => {
                x0 = local.x.min(x1);
                if alt {
                    x0 = local.x.min(center.x);
                    x1 = 2.0 * center.x - x0;
                }
            }
            _ => {}
        }
        match self.handle.y {
            1 => {
                y1 = local.y.max(y0);
                if alt {
                    y1 = local.y.max(center.y);
                    y0 = 2.0 * center.y - y1;
                }
            }
            -1 => {
                y0 = local.y.min(y1);
                if alt {
                    y0 = local.y.min(center.y);
                    y1 = 2.0 * center.y - y0;
                }
            }
            _ => {}
        }
        let mut rect = Rect::new(x0, y0, x1, y1);
        if pointer.modifiers.shift && start.width() > 0.0 && start.height() > 0.0 {
            rect = keep_proportions(start, rect, self.handle, alt);
        }
        rect
    }

    /// Snaps the dragged sides of `rect` to sibling edges and centers, then
    /// to whole pixels.
    fn snap_edges(&mut self, rect: Rect, pointer: &Pointer, projection: &Projection) -> Rect {
        let threshold = projection.page_length(gpui::px(SNAP_DISTANCE));
        let page = self.start_box.transform.transform_rect_bbox(rect);
        let mut snapped = page;
        let _ = pointer;
        if self.handle.x != 0 {
            let x = if self.handle.x > 0 { page.x1 } else { page.x0 };
            let edge = Rect::new(x, page.y0, x, page.y1);
            let snap = snap::snap(edge, &self.candidates, threshold);
            let moved = if snap.offset.x != 0.0 {
                self.guides.extend(
                    snap.guides
                        .iter()
                        .filter(|guide| guide.from.x == guide.to.x),
                );
                x + snap.offset.x
            } else {
                x.round()
            };
            if self.handle.x > 0 {
                snapped.x1 = moved.max(snapped.x0);
            } else {
                snapped.x0 = moved.min(snapped.x1);
            }
        }
        if self.handle.y != 0 {
            let y = if self.handle.y > 0 { page.y1 } else { page.y0 };
            let edge = Rect::new(page.x0, y, page.x1, y);
            let snap = snap::snap(edge, &self.candidates, threshold);
            let moved = if snap.offset.y != 0.0 {
                self.guides.extend(
                    snap.guides
                        .iter()
                        .filter(|guide| guide.from.y == guide.to.y),
                );
                y + snap.offset.y
            } else {
                y.round()
            };
            if self.handle.y > 0 {
                snapped.y1 = moved.max(snapped.y0);
            } else {
                snapped.y0 = moved.min(snapped.y1);
            }
        }
        self.start_box
            .transform
            .inverse()
            .transform_rect_bbox(snapped)
    }

    /// Sets every layer to its share of `rect` (box coordinates).
    fn apply(&self, rect: Rect, cx: &mut ToolContext) {
        let start = self.start_box.rect;
        let scale_x = rect.width() / start.width().max(f64::EPSILON);
        let scale_y = rect.height() / start.height().max(f64::EPSILON);
        for layer in &self.layers {
            let (origin, size) = if self.layers.len() == 1 {
                (layer.transform * Point::new(rect.x0, rect.y0), rect.size())
            } else {
                // Several layers: each keeps its place within the selection
                // box, scaled with it.
                let map = |point: Point| {
                    Point::new(
                        rect.x0 + (point.x - start.x0) * scale_x,
                        rect.y0 + (point.y - start.y0) * scale_y,
                    )
                };
                let page_origin = map(layer.bounds.origin());
                let parent_from_page = cx.document().page_to_local(layer.parent, page_origin);
                let offset = layer.transform * Point::ZERO
                    - cx.document()
                        .page_to_local(layer.parent, layer.bounds.origin());
                (
                    parent_from_page + offset,
                    Size::new(layer.size.width * scale_x, layer.size.height * scale_y),
                )
            };
            cx.run(LayerSet {
                layers: Targets::layers([layer.layer]),
                properties: Properties {
                    x: Some(origin.x),
                    y: Some(origin.y),
                    width: Some(size.width.max(f64::EPSILON)),
                    height: (layer.size.height > 0.0).then_some(size.height.max(f64::EPSILON)),
                    ..Properties::default()
                },
            });
        }
    }
}

/// `rect` grown so that it keeps `start`'s proportions, the way shift does
/// with a resize handle.
fn keep_proportions(start: Rect, rect: Rect, handle: Handle, from_center: bool) -> Rect {
    let ratio = start.width() / start.height();
    let scale = match (handle.x, handle.y) {
        (0, _) => rect.height() / start.height(),
        (_, 0) => rect.width() / start.width(),
        _ => (rect.width() / start.width()).max(rect.height() / start.height()),
    };
    let width = start.height() * scale * ratio;
    let height = start.height() * scale;
    let center = start.center();
    let x0 = match handle.x {
        _ if from_center => center.x - width / 2.0,
        1 => rect.x0,
        -1 => rect.x1 - width,
        _ => center.x - width / 2.0,
    };
    let y0 = match handle.y {
        _ if from_center => center.y - height / 2.0,
        1 => rect.y0,
        -1 => rect.y1 - height,
        _ => center.y - height / 2.0,
    };
    Rect::new(x0, y0, x0 + width, y0 + height)
}

/// Whether a transform keeps page axes (no rotation or skew).
fn is_axis_aligned(transform: Affine) -> bool {
    let [_, b, c, _, _, _] = transform.as_coeffs();
    b.abs() < 1e-9 && c.abs() < 1e-9
}

/// Dragging a rotation zone.
struct RotateDrag {
    pivot: Point,
    start_angle: f64,
    start_rotation: f64,
    applied: f64,
}

impl RotateDrag {
    fn new(start: &Pointer, cx: &ToolContext) -> Option<Self> {
        let selection = cx.selection();
        let document = cx.document();
        let pivot = SelectionBox::of(document, &selection)?.center();
        let start_rotation = match selection.as_slice() {
            [single] => document.node(*single)?.rotation(),
            _ => 0.0,
        };
        Some(Self {
            pivot,
            start_angle: angle(pivot, start.page),
            start_rotation,
            applied: 0.0,
        })
    }

    fn update(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        // Screen y points down, so a counterclockwise turn (positive in the
        // document) decreases the pointer's angle.
        let mut turned = -(angle(self.pivot, pointer.page) - self.start_angle);
        if pointer.modifiers.shift {
            let total = self.start_rotation + turned;
            turned = (total / ROTATION_STEP).round() * ROTATION_STEP - self.start_rotation;
        }
        let step = turned - self.applied;
        if step.abs() > 1e-9 {
            cx.run(LayerRotate {
                layers: Targets::selection(),
                degrees: step,
                pivot_x: Some(self.pivot.x),
                pivot_y: Some(self.pivot.y),
            });
            self.applied = turned;
        }
    }

    /// The rotation shown in the badge.
    fn angle(&self) -> f64 {
        let total = self.start_rotation + self.applied;
        (total + 180.0).rem_euclid(360.0) - 180.0
    }
}

/// The angle of `point` around `pivot`, in degrees.
fn angle(pivot: Point, point: Point) -> f64 {
    let along = point - pivot;
    along.y.atan2(along.x).to_degrees()
}
