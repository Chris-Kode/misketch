//! The move tool, as in Figma: click to select (see [`crate::canvas::picking`]
//! for the rules), drag to move with smart guides and pixel snapping, drop
//! into another frame, reorder inside auto layout, marquee from empty
//! canvas, resize from the handles and rotate just outside the corners.
//! On a single selected shape, its knobs (corner radius, arc, point count,
//! star ratio; see [`crate::canvas::shape_handles`]) are dragged too. The
//! scale tool is this tool with handles that scale instead of resize.
//! Dragging into or within a grid auto layout targets a cell (placed with
//! `grid.place` on drop), and a selected grid shows its tracks.

use gpui::CursorStyle;
use misketch_core::geometry::{Affine, Point, Rect, Size, Vec2};
use misketch_core::{Document, NodeId, NodeKind};
use misketch_editor::commands::{
    GridPlace, LayerDuplicate, LayerMove, LayerMoveInto, LayerRotate, LayerSet, LayerSetBounds,
    SelectionAdd, SelectionClear, SelectionRemove, SelectionSet,
};
use misketch_editor::snap::{self, Segment, Snap};
use misketch_editor::{Properties, Targets};

use super::scale::ScaleDrag;
use super::{Pointer, Snapping, Tool, ToolContext, ToolView};
use crate::canvas::grid_layout::GridView;
use crate::canvas::measure;
use crate::canvas::overlay::{Badge, Overlay};
use crate::canvas::picking::Picker;
use crate::canvas::selection_box::{Grip, Handle, SelectionBox};
use crate::canvas::shape_handles::{self, Knob, KnobDrag};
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
    handles: HandleAction,
    grids: GridView,
}

/// What dragging a selection handle does.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HandleAction {
    /// Resizes the layers' boxes (the move tool).
    #[default]
    Resize,
    /// Scales the layers and everything in them (the scale tool).
    Scale,
}

impl MoveTool {
    /// The scale tool: the move tool whose handles scale the selection
    /// proportionally, contents included.
    pub fn scale() -> Self {
        Self {
            handles: HandleAction::Scale,
            ..Self::default()
        }
    }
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
    Scaling(ScaleDrag),
    Rotating(RotateDrag),
    Knob(KnobDrag),
    Marquee {
        start: Point,
        current: Point,
        base: Vec<NodeId>,
    },
}

/// What a press landed on.
enum PressTarget {
    Grip(Grip),
    Knob(NodeId, Knob),
    /// The selection (to move); `pick` is what a click without a drag
    /// selects on release.
    Layers {
        pick: Option<NodeId>,
    },
    /// Empty canvas between the layers of a selection of several: a drag
    /// moves them all, a click lets go of them.
    Between,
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
        let knob = (self.handles == HandleAction::Resize)
            .then(|| {
                shape_handles::knob_at(cx.document(), &selection, cx.projection(), pointer.position)
            })
            .flatten();
        let picker = Picker::new(cx.document(), page, &selection, tolerance);
        let target = if let Some((layer, knob)) = knob {
            PressTarget::Knob(layer, knob)
        } else if let Some(grip) = grip.filter(|_| !pointer.modifiers.shift) {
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
        } else if selection.len() > 1
            && SelectionBox::of(cx.document(), &selection)
                .is_some_and(|selected| selected.contains(pointer.page))
        {
            PressTarget::Between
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
                    let drag = match self.handles {
                        HandleAction::Resize => ResizeDrag::new(*handle, cx).map(State::Resizing),
                        HandleAction::Scale => ScaleDrag::new(*handle, cx).map(State::Scaling),
                    };
                    drag.unwrap_or_default()
                }
                PressTarget::Knob(layer, knob) => {
                    cx.begin_gesture();
                    KnobDrag::new(*layer, *knob, &start, cx.document())
                        .map(State::Knob)
                        .unwrap_or_default()
                }
                PressTarget::Grip(Grip::Rotate(_)) => {
                    cx.begin_gesture();
                    match RotateDrag::new(&start, cx) {
                        Some(drag) => State::Rotating(drag),
                        None => State::Idle,
                    }
                }
                PressTarget::Layers { .. } | PressTarget::Between => {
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
            State::Moving(drag) => drag.update(pointer, &self.grids, cx),
            State::Resizing(drag) => drag.update(pointer, cx),
            State::Scaling(drag) => drag.update(pointer, cx),
            State::Rotating(drag) => drag.update(pointer, cx),
            State::Knob(drag) => drag.update(pointer, cx),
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
            State::Pressed {
                target: PressTarget::Between,
                ..
            } => {
                cx.run(SelectionClear {});
            }
            State::Moving(drag) => {
                drag.drop(pointer, cx);
                cx.end_gesture();
            }
            State::Resizing(_) | State::Scaling(_) | State::Rotating(_) | State::Knob(_) => {
                cx.end_gesture()
            }
            State::Idle | State::Pressed { .. } | State::Marquee { .. } => {}
        }
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        match std::mem::take(&mut self.state) {
            State::Moving(_)
            | State::Resizing(_)
            | State::Scaling(_)
            | State::Rotating(_)
            | State::Knob(_) => {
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
            State::Scaling(drag) => drag.start_box().cursor(Grip::Resize(drag.handle())),
            State::Rotating(_) => CursorStyle::Crosshair,
            State::Knob(_) => CursorStyle::Arrow,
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
            State::Idle | State::Pressed { .. } | State::Resizing(_) | State::Scaling(_)
        );
        if matches!(self.state, State::Idle | State::Pressed { .. })
            && let [layer] = selection
        {
            overlay.grid_lines = self.grids.track_lines(document, *layer);
        }
        if self.handles == HandleAction::Resize
            && matches!(
                self.state,
                State::Idle | State::Pressed { .. } | State::Knob(_)
            )
            && let [layer] = selection
        {
            overlay.knobs = shape_handles::knobs(document, *layer, view.projection)
                .into_iter()
                .map(|(_, at)| at)
                .collect();
        }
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
                if let (Some(target), Some(cell)) = (drag.drop_target, drag.cell) {
                    overlay.grid_lines = self.grids.track_lines(document, target);
                    overlay.grid_cell = self.grids.cell_quad(document, target, cell);
                }
            }
            State::Resizing(drag) => {
                overlay.guides.clone_from(&drag.guides);
            }
            State::Scaling(drag) => {
                let size = drag.size();
                overlay.badge = Some(Badge {
                    text: format!("{} × {}", number(size.width), number(size.height)).into(),
                    anchor: bottom_of(overlay.selection.as_ref()),
                });
                return;
            }
            State::Knob(_) => {}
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
            edit_in_place(child, cx);
            return;
        }
        if let Some(layer) = picker
            .click(pointer.page)
            .or_else(|| picker.selected_at(pointer.page))
        {
            cx.run(SelectionSet {
                layers: vec![layer],
            });
            edit_in_place(layer, cx);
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

/// Double-click on a layer edits it in place: text gets a caret, vectors
/// and shapes (converted first) show their points.
fn edit_in_place(layer: NodeId, cx: &mut ToolContext) {
    let Some(kind) = cx.document().node(layer).map(|node| node.kind) else {
        return;
    };
    match kind {
        NodeKind::Text => cx.edit_text(layer),
        NodeKind::Vector
        | NodeKind::Rectangle
        | NodeKind::Ellipse
        | NodeKind::Line
        | NodeKind::Polygon
        | NodeKind::Star => cx.edit_vector(layer),
        _ => {}
    }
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
    snapping: Snapping,
    applied: Vec2,
    snap: Snap,
    /// The parent of the dragged layers when they all share one.
    parent: Option<NodeId>,
    drop_target: Option<NodeId>,
    insertion: Option<Segment>,
    /// The cell of a grid auto layout target the layers would land in.
    cell: Option<misketch_core::GridCell>,
    /// The document as the drag began. Drop targets are looked up in it:
    /// only the dragged layers move, and they are never their own target,
    /// so its hit testing index stays valid for the whole drag instead of
    /// catching up with every moved layer on every frame.
    origin: Box<Document>,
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
            candidates: layer_candidates(cx, &layers),
            snapping: cx.snapping(),
            layers,
            start: start.page,
            start_bounds,
            applied: Vec2::ZERO,
            snap: Snap::default(),
            parent,
            drop_target: None,
            insertion: None,
            cell: None,
            origin: Box::new(document.clone()),
        })
    }

    fn update(&mut self, pointer: &Pointer, grids: &GridView, cx: &mut ToolContext) {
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
        let to_pixels = if self.snapping.pixels {
            snap::snap_to_pixels(self.start_bounds + delta)
        } else {
            Vec2::ZERO
        };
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

        let target = Picker::new(&self.origin, projection.page(), &[], 0.0)
            .drop_target(pointer.page, &self.layers);
        self.drop_target = Some(target);
        self.insertion = None;
        self.cell = grids.cell_at(cx.document(), target, pointer.page);
        if self.cell.is_some() && self.parent == Some(target) {
            // Within a grid the layers keep their cell until the drop.
            self.snap = Snap::default();
            return;
        }
        let reorders =
            self.cell.is_none() && self.parent == Some(target) && flows(cx.document(), target);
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
        if let Some(cell) = self.cell {
            if self.parent != Some(target) {
                cx.run(LayerMoveInto {
                    layers: Targets::layers(self.layers.clone()),
                    parent: target,
                    index: None,
                });
            }
            cx.run(GridPlace {
                layers: Targets::layers(self.layers),
                column: Some(cell.column),
                row: Some(cell.row),
                column_span: None,
                row_span: None,
            });
            return;
        }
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

/// How far around the dragged layers, in screen pixels, siblings are
/// considered for snapping: what is farther is off screen or too far for a
/// guide to mean anything.
const SNAP_REACH: f32 = 240.;
/// Up to this many siblings are listed directly for snapping; more are
/// looked up near the layers in the page's spatial index, which visits
/// every nested layer in the area and so only pays off on huge pages.
const SIBLINGS_LISTED: usize = 4096;
/// At most this many siblings (the nearest) are snapped to, so a page with
/// tens of thousands of layers drags as lightly as a small one.
const SNAP_CANDIDATES: usize = 256;

/// What dragged layers can snap to: their parent and the siblings near
/// them, unless snapping to layers is off in preferences.
///
/// Siblings come from the page's spatial index around the layers rather
/// than from every child of the parent, which on a page with 50,000 layers
/// cost 30ms to gather and 5–8ms per frame to snap against.
fn layer_candidates(cx: &ToolContext, layers: &[NodeId]) -> Vec<Rect> {
    if !cx.snapping().layers {
        return Vec::new();
    }
    let document = cx.document();
    let Some(moving) = document.bounds_of(layers.iter().copied()) else {
        return Vec::new();
    };
    let page = cx.projection().page();
    let mut parents: Vec<NodeId> = layers
        .iter()
        .filter_map(|id| document.parent(*id))
        .collect();
    parents.sort();
    parents.dedup();
    let sibling_count: usize = parents
        .iter()
        .map(|parent| document.children(*parent).len())
        .sum();
    // Few siblings are cheaper to list than to look up in the page's
    // spatial index, which visits everything near the layers at any depth.
    let nearby: Vec<NodeId> = if sibling_count <= SIBLINGS_LISTED {
        parents
            .iter()
            .flat_map(|parent| document.children(*parent).iter().copied())
            .collect()
    } else {
        let reach = cx.projection().page_length(gpui::px(SNAP_REACH));
        document
            .nodes_in_rect(page, moving.inflate(reach, reach))
            .into_iter()
            .map(|hit| hit.id)
            .filter(|id| {
                document
                    .parent(*id)
                    .is_some_and(|parent| parents.contains(&parent))
            })
            .collect()
    };
    let mut siblings: Vec<Rect> = nearby
        .into_iter()
        .filter(|id| !layers.contains(id))
        .map(|id| document.world_bounds(id))
        .collect();
    let center = moving.center();
    siblings.sort_by(|a, b| {
        (a.center() - center)
            .hypot2()
            .total_cmp(&(b.center() - center).hypot2())
    });
    siblings.truncate(SNAP_CANDIDATES);
    siblings.extend(
        parents
            .iter()
            .filter(|parent| **parent != page)
            .map(|parent| document.world_bounds(*parent)),
    );
    siblings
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
    /// Local to parent.
    transform: Affine,
    size: Size,
}

/// Dragging a resize handle.
struct ResizeDrag {
    handle: Handle,
    start_box: SelectionBox,
    layers: Vec<ResizeStart>,
    candidates: Vec<Rect>,
    snapping: Snapping,
    guides: Vec<Segment>,
}

impl ResizeDrag {
    fn new(handle: Handle, cx: &ToolContext) -> Option<Self> {
        let selection = cx.selection();
        let document = cx.document();
        let start_box = SelectionBox::of(document, &selection)?;
        let layers = selection
            .iter()
            .filter_map(|layer| {
                let node = document.node(*layer)?;
                Some(ResizeStart {
                    layer: *layer,
                    transform: node.transform,
                    size: node.size,
                })
            })
            .collect();
        Some(Self {
            handle,
            start_box,
            candidates: layer_candidates(cx, &selection),
            snapping: cx.snapping(),
            layers,
            guides: Vec::new(),
        })
    }

    fn update(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let projection = *cx.projection();
        let local = self.start_box.transform.inverse() * pointer.page;
        let rect = self.resized(local, pointer);
        self.guides.clear();
        if is_page_aligned(self.start_box.transform) {
            let mut page = Rect::new(0.0, 0.0, 0.0, 0.0);
            let from = self.start_box.transform * Point::new(rect.x0, rect.y0);
            let to = self.start_box.transform * Point::new(rect.x1, rect.y1);
            (page.x0, page.y0, page.x1, page.y1) = (from.x, from.y, to.x, to.y);
            if !pointer.modifiers.shift {
                page = self.snap_edges(page, &projection);
            }
            cx.run(LayerSetBounds {
                layers: Targets::layers(self.layers.iter().map(|layer| layer.layer)),
                x: page.x0,
                y: page.y0,
                width: page.x1 - page.x0,
                height: page.y1 - page.y0,
            });
        } else {
            self.apply_rotated(rect, cx);
        }
    }

    /// The box with the dragged sides at `local` (box coordinates), honoring
    /// shift (keep proportions) and alt (from the center). A side dragged
    /// past the opposite one leaves the box inverted (negative width or
    /// height), which mirrors the layers, as in Figma.
    fn resized(&self, local: Point, pointer: &Pointer) -> Rect {
        let start = self.start_box.rect;
        let center = start.center();
        let (mut x0, mut y0, mut x1, mut y1) = (start.x0, start.y0, start.x1, start.y1);
        let alt = pointer.modifiers.alt;
        match self.handle.x {
            1 => x1 = local.x,
            -1 => x0 = local.x,
            _ => {}
        }
        match self.handle.y {
            1 => y1 = local.y,
            -1 => y0 = local.y,
            _ => {}
        }
        if alt {
            match self.handle.x {
                1 => x0 = 2.0 * center.x - x1,
                -1 => x1 = 2.0 * center.x - x0,
                _ => {}
            }
            match self.handle.y {
                1 => y0 = 2.0 * center.y - y1,
                -1 => y1 = 2.0 * center.y - y0,
                _ => {}
            }
        }
        let rect = Rect::new(x0, y0, x1, y1);
        if pointer.modifiers.shift && start.width() > 0.0 && start.height() > 0.0 {
            keep_proportions(start, rect, self.handle, alt)
        } else {
            rect
        }
    }

    /// Snaps the dragged sides of `page` (page coordinates, possibly
    /// inverted) to sibling edges and centers, then to whole pixels.
    fn snap_edges(&mut self, mut page: Rect, projection: &Projection) -> Rect {
        let threshold = projection.page_length(gpui::px(SNAP_DISTANCE));
        let (low_y, high_y) = (page.y0.min(page.y1), page.y0.max(page.y1));
        let (low_x, high_x) = (page.x0.min(page.x1), page.x0.max(page.x1));
        if self.handle.x != 0 {
            let x = if self.handle.x > 0 { page.x1 } else { page.x0 };
            let snap = snap::snap(Rect::new(x, low_y, x, high_y), &self.candidates, threshold);
            let moved = if snap.offset.x != 0.0 {
                self.guides.extend(
                    snap.guides
                        .iter()
                        .filter(|guide| guide.from.x == guide.to.x),
                );
                x + snap.offset.x
            } else if self.snapping.pixels {
                x.round()
            } else {
                x
            };
            if self.handle.x > 0 {
                page.x1 = moved;
            } else {
                page.x0 = moved;
            }
        }
        if self.handle.y != 0 {
            let y = if self.handle.y > 0 { page.y1 } else { page.y0 };
            let snap = snap::snap(Rect::new(low_x, y, high_x, y), &self.candidates, threshold);
            let moved = if snap.offset.y != 0.0 {
                self.guides.extend(
                    snap.guides
                        .iter()
                        .filter(|guide| guide.from.y == guide.to.y),
                );
                y + snap.offset.y
            } else if self.snapping.pixels {
                y.round()
            } else {
                y
            };
            if self.handle.y > 0 {
                page.y1 = moved;
            } else {
                page.y0 = moved;
            }
        }
        page
    }

    /// Resizes one rotated layer along its own axes to `rect` (its box
    /// coordinates). Page-space bounds cannot express this, so the layer's
    /// origin and size are set directly; sides do not cross here.
    fn apply_rotated(&self, rect: Rect, cx: &mut ToolContext) {
        let Some(layer) = self.layers.first() else {
            return;
        };
        let x0 = rect.x0.min(rect.x1);
        let y0 = rect.y0.min(rect.y1);
        let origin = layer.transform * Point::new(x0, y0);
        cx.run(LayerSet {
            layers: Targets::layers([layer.layer]),
            properties: Properties {
                x: Some(origin.x),
                y: Some(origin.y),
                width: Some(rect.width().abs().max(f64::EPSILON)),
                height: (layer.size.height > 0.0).then_some(rect.height().abs().max(f64::EPSILON)),
                ..Properties::default()
            },
        });
    }
}

/// `rect` grown so that it keeps `start`'s proportions, the way shift does
/// with a resize handle.
fn keep_proportions(start: Rect, rect: Rect, handle: Handle, from_center: bool) -> Rect {
    let scale_x = rect.width() / start.width();
    let scale_y = rect.height() / start.height();
    let scale = match (handle.x, handle.y) {
        (0, _) => scale_y.abs(),
        (_, 0) => scale_x.abs(),
        _ => scale_x.abs().max(scale_y.abs()),
    };
    // Keep the direction each side was dragged in, so crossing still flips.
    let width = start.width() * scale * if scale_x < 0.0 { -1.0 } else { 1.0 };
    let height = start.height() * scale * if scale_y < 0.0 { -1.0 } else { 1.0 };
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

/// Whether a transform keeps page axes and their directions (no rotation,
/// skew or mirroring), so box coordinates map to page coordinates edge for
/// edge.
fn is_page_aligned(transform: Affine) -> bool {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    b.abs() < 1e-9 && c.abs() < 1e-9 && a > 0.0 && d > 0.0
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
