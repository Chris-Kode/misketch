//! Position, size and rotation, and arranging layers relative to each
//! other: align, distribute, tidy up.

use kurbo::{Affine, Point, Rect, Size, Vec2};
use misketch_core::{Document, NodeId, NodeKind};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::set_properties;
use crate::registry::Registry;
use crate::{
    Category, Command, CommandError, CommandKind, Context, Properties, Shortcut, Targets, geometry,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<LayerMove>();
    registry.add::<LayerNudge>();
    registry.add::<LayerSetPosition>();
    registry.add::<LayerResize>();
    registry.add::<LayerRotate>();
    registry.add::<LayerSetBounds>();
    registry.add::<LayerAlign>();
    registry.add::<LayerDistribute>();
    registry.add::<LayerTidyUp>();
}

/// Moves layers by an offset on the page.
fn move_layers(context: &mut Context, targets: &Targets, delta: Vec2) -> Result<(), CommandError> {
    let layers = context.targets(targets)?;
    context.edit(|edit| edit.move_by(layers, delta));
    Ok(())
}

/// Moves layers by an offset.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerMove {
    /// Layers to move. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Horizontal offset in page pixels; positive moves right.
    #[serde(default)]
    pub dx: f64,
    /// Vertical offset in page pixels; positive moves down.
    #[serde(default)]
    pub dy: f64,
}

impl Command for LayerMove {
    type Output = ();
    const ID: &'static str = "layer.move";
    const LABEL: &'static str = "Move";
    const DESCRIPTION: &'static str = "Moves layers by an offset in page pixels, whatever their parent's rotation. Returns nothing. Dragging runs this in a gesture.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        move_layers(context, &self.layers, Vec2::new(self.dx, self.dy))
    }
}

/// A direction on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Toward smaller x.
    Left,
    /// Toward larger x.
    Right,
    /// Toward smaller y.
    Up,
    /// Toward larger y.
    Down,
}

/// Nudges layers a few pixels.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayerNudge {
    /// Layers to nudge. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Which way to nudge.
    pub direction: Direction,
    /// How far, in page pixels. Defaults to 1.
    pub distance: Option<f64>,
}

impl Command for LayerNudge {
    type Output = ();
    const ID: &'static str = "layer.nudge";
    const LABEL: &'static str = "Nudge";
    const DESCRIPTION: &'static str =
        "Moves layers 1 pixel (or `distance`) left, right, up or down. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[
        Shortcut::with("left", r#"{"direction":"left"}"#),
        Shortcut::with("right", r#"{"direction":"right"}"#),
        Shortcut::with("up", r#"{"direction":"up"}"#),
        Shortcut::with("down", r#"{"direction":"down"}"#),
        Shortcut::with("shift-left", r#"{"direction":"left","distance":10}"#),
        Shortcut::with("shift-right", r#"{"direction":"right","distance":10}"#),
        Shortcut::with("shift-up", r#"{"direction":"up","distance":10}"#),
        Shortcut::with("shift-down", r#"{"direction":"down","distance":10}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let distance = self.distance.unwrap_or(1.0);
        let delta = match self.direction {
            Direction::Left => Vec2::new(-distance, 0.0),
            Direction::Right => Vec2::new(distance, 0.0),
            Direction::Up => Vec2::new(0.0, -distance),
            Direction::Down => Vec2::new(0.0, distance),
        };
        move_layers(context, &self.layers, delta)
    }
}

/// Sets layers' positions.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSetPosition {
    /// Layers to place. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// X of the layer's origin in its parent's coordinates. Omit to keep.
    pub x: Option<f64>,
    /// Y of the layer's origin in its parent's coordinates. Omit to keep.
    pub y: Option<f64>,
}

impl Command for LayerSetPosition {
    type Output = ();
    const ID: &'static str = "layer.set_position";
    const LABEL: &'static str = "Set position";
    const DESCRIPTION: &'static str = "Sets the x and/or y of layers' origins (top-left before rotation) relative to their parents. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            x: self.x,
            y: self.y,
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}

/// Resizes layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerResize {
    /// Layers to resize. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// New width in pixels. Omit to keep.
    pub width: Option<f64>,
    /// New height in pixels. Omit to keep.
    pub height: Option<f64>,
}

impl Command for LayerResize {
    type Output = ();
    const ID: &'static str = "layer.resize";
    const LABEL: &'static str = "Resize";
    const DESCRIPTION: &'static str = "Sets the width and/or height of layers, keeping their origin (top-left) in place; children follow their constraints. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            width: self.width,
            height: self.height,
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}

/// Rotates layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerRotate {
    /// Layers to rotate. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Degrees to add to the current rotation; positive is counterclockwise.
    pub degrees: f64,
    /// X of the point to rotate around, in page coordinates. Omit `pivot_x`
    /// and `pivot_y` to rotate around the center of the layers' combined
    /// bounds (a single layer turns around its own center).
    pub pivot_x: Option<f64>,
    /// Y of the point to rotate around, in page coordinates.
    pub pivot_y: Option<f64>,
}

impl Command for LayerRotate {
    type Output = ();
    const ID: &'static str = "layer.rotate";
    const LABEL: &'static str = "Rotate";
    const DESCRIPTION: &'static str = "Rotates layers by `degrees` (counterclockwise) around a pivot: by default the center of their combined bounds, as when dragging a rotation handle (in a drag gesture the pivot stays where the gesture began). Set an absolute angle with layer.set `rotation`. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[
        Shortcut::with("shift-alt-left", r#"{"degrees":90}"#),
        Shortcut::with("shift-alt-right", r#"{"degrees":-90}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let pivot = match (self.pivot_x, self.pivot_y) {
            (None, None) => {
                let origin = context.gesture_origin();
                let center = match layers.as_slice() {
                    [single] => origin
                        .node(*single)
                        .map(|node| origin.world_transform(*single) * node.local_bounds().center()),
                    _ => origin
                        .bounds_of(layers.iter().copied())
                        .map(|bounds| bounds.center()),
                };
                center.unwrap_or_else(|| {
                    let document = context.document();
                    document
                        .bounds_of(layers.iter().copied())
                        .unwrap_or_default()
                        .center()
                })
            }
            (x, y) => Point::new(x.unwrap_or_default(), y.unwrap_or_default()),
        };
        context.edit(|edit| edit.rotate_around(layers, self.degrees, pivot));
        Ok(())
    }
}

/// Scales layers to new combined bounds.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayerSetBounds {
    /// Layers to resize. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The left edge of the new combined bounds, in page coordinates. With a
    /// negative `width`, the right edge.
    pub x: f64,
    /// The top edge of the new combined bounds, in page coordinates. With a
    /// negative `height`, the bottom edge.
    pub y: f64,
    /// The new combined width in pixels; negative mirrors the layers left to
    /// right.
    pub width: f64,
    /// The new combined height in pixels; negative mirrors the layers top to
    /// bottom.
    pub height: f64,
}

impl Command for LayerSetBounds {
    type Output = ();
    const ID: &'static str = "layer.set_bounds";
    const LABEL: &'static str = "Resize selection";
    const DESCRIPTION: &'static str = "Fits layers to new combined bounds in page coordinates, as dragging a selection handle does: each layer's box scales with the combined box and keeps its rotation, a negative width or height mirrors across the opposite edge, and children follow their constraints and auto layout. In a drag gesture every call starts from the bounds the gesture began with. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let origin = context.gesture_origin();
        let base = if layers.iter().all(|id| origin.contains(*id)) {
            origin
        } else {
            context.document()
        };
        let layers = geometry::topmost(base, &layers);
        let old = base
            .bounds_of(layers.iter().copied())
            .expect("targets are never empty");
        let target = Rect::new(self.x, self.y, self.x + self.width, self.y + self.height);
        let alone = layers.len() == 1;
        let placements: Vec<(NodeId, Size, Affine)> = layers
            .iter()
            .filter_map(|id| Some((*id, scaled_placement(base, *id, old, target, alone)?)))
            .map(|(id, (size, world))| (id, size, world))
            .collect();
        context.edit(|edit| {
            for (id, size, world) in placements {
                let parent = edit.parent(id).map(|parent| edit.world_transform(parent));
                edit.resize(id, size.to_rect());
                let local = parent.unwrap_or_default().inverse() * world;
                edit.update(id, |node| node.transform = local);
            }
        });
        Ok(())
    }
}

/// Where layer `id` of `document` goes when its selection's bounds `old`
/// become `target` (whose negative sides mirror): its new size and its new
/// page transform. Each layer keeps its rotation (mirrored when the target
/// mirrors) and its center follows the scaling. A lone layer is sized so
/// its rotated box fills `target` exactly; in a selection, each layer's
/// sides stretch by the selection's scale along them.
fn scaled_placement(
    document: &Document,
    id: NodeId,
    old: Rect,
    target: Rect,
    alone: bool,
) -> Option<(Size, Affine)> {
    let node = document.node(id)?;
    let ratio = |new: f64, old: f64| if old.abs() < 1e-9 { 1.0 } else { new / old };
    let (sx, sy) = (
        ratio(target.width(), old.width()),
        ratio(target.height(), old.height()),
    );
    let map = Affine::translate(target.origin().to_vec2())
        * Affine::scale_non_uniform(sx, sy)
        * Affine::translate(-old.origin().to_vec2());
    let world = document.world_transform(id);
    let [a, b, c, d, ..] = world.as_coeffs();
    let (along_x, along_y) = (Vec2::new(a, b), Vec2::new(c, d));
    let unit = |vector: Vec2| vector / vector.hypot().max(1e-9);
    let mirror = |vector: Vec2| Vec2::new(vector.x * sx.signum(), vector.y * sy.signum());
    let (x_axis, y_axis) = (unit(mirror(along_x)), unit(mirror(along_y)));
    let stretched = |vector: Vec2| Vec2::new(vector.x * sx, vector.y * sy).hypot();
    let mut size = Size::new(
        node.size.width * stretched(along_x),
        node.size.height * stretched(along_y),
    );
    if alone && let Some(exact) = filling_size(x_axis, target.size()) {
        size = exact;
    }
    let linear = Affine::new([x_axis.x, x_axis.y, y_axis.x, y_axis.y, 0.0, 0.0]);
    let center = map * (world * node.local_bounds().center());
    let origin = center - (linear * Point::new(size.width / 2.0, size.height / 2.0)).to_vec2();
    Some((size, Affine::translate(origin.to_vec2()) * linear))
}

/// The size of a box turned so its width runs along `x_axis` whose
/// axis-aligned bounds are `bounds`, or `None` near 45° where no single
/// answer exists (or when the bounds cannot be filled).
fn filling_size(x_axis: Vec2, bounds: Size) -> Option<Size> {
    let (cos, sin) = (x_axis.x.abs(), x_axis.y.abs());
    let determinant = cos * cos - sin * sin;
    if determinant.abs() < 0.05 {
        return None;
    }
    let (width, height) = (bounds.width.abs(), bounds.height.abs());
    let box_width = (width * cos - height * sin) / determinant;
    let box_height = (height * cos - width * sin) / determinant;
    (box_width > 0.0 && box_height > 0.0).then(|| Size::new(box_width, box_height))
}

/// An edge or center line to align to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    /// Left edges.
    Left,
    /// Horizontal centers.
    Center,
    /// Right edges.
    Right,
    /// Top edges.
    Top,
    /// Vertical centers.
    Middle,
    /// Bottom edges.
    Bottom,
}

/// Aligns layers.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayerAlign {
    /// Layers to align. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// What to line up.
    pub alignment: Alignment,
}

impl Command for LayerAlign {
    type Output = ();
    const ID: &'static str = "layer.align";
    const LABEL: &'static str = "Align";
    const DESCRIPTION: &'static str = "Aligns layers' edges or centers to the bounds of all of them; a single layer aligns to its parent frame. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[
        Shortcut::with("alt-a", r#"{"alignment":"left"}"#),
        Shortcut::with("alt-h", r#"{"alignment":"center"}"#),
        Shortcut::with("alt-d", r#"{"alignment":"right"}"#),
        Shortcut::with("alt-w", r#"{"alignment":"top"}"#),
        Shortcut::with("alt-v", r#"{"alignment":"middle"}"#),
        Shortcut::with("alt-s", r#"{"alignment":"bottom"}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let layers = geometry::topmost(document, &layers);
        let reference = match layers.as_slice() {
            [single] => document
                .parent(*single)
                .filter(|parent| document.node(*parent).is_some_and(|node| node.kind != NodeKind::Page))
                .map(|parent| document.world_bounds(parent))
                .ok_or_else(|| {
                    CommandError::failed(
                        "One top-level layer has nothing to align to. Select two or more layers, or a layer inside a frame.",
                    )
                })?,
            _ => document.bounds_of(layers.iter().copied()).expect("targets are never empty"),
        };
        let moves: Vec<(NodeId, Vec2)> = layers
            .iter()
            .map(|id| {
                (
                    *id,
                    alignment_offset(document.world_bounds(*id), reference, self.alignment),
                )
            })
            .collect();
        context.edit(|edit| {
            for (id, delta) in moves {
                edit.move_by([id], delta);
            }
        });
        Ok(())
    }
}

fn alignment_offset(bounds: Rect, reference: Rect, alignment: Alignment) -> Vec2 {
    match alignment {
        Alignment::Left => Vec2::new(reference.x0 - bounds.x0, 0.0),
        Alignment::Center => Vec2::new(reference.center().x - bounds.center().x, 0.0),
        Alignment::Right => Vec2::new(reference.x1 - bounds.x1, 0.0),
        Alignment::Top => Vec2::new(0.0, reference.y0 - bounds.y0),
        Alignment::Middle => Vec2::new(0.0, reference.center().y - bounds.center().y),
        Alignment::Bottom => Vec2::new(0.0, reference.y1 - bounds.y1),
    }
}

/// A direction to arrange layers along.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// Left to right.
    Horizontal,
    /// Top to bottom.
    Vertical,
}

impl Axis {
    fn start(self, rect: Rect) -> f64 {
        match self {
            Axis::Horizontal => rect.x0,
            Axis::Vertical => rect.y0,
        }
    }

    fn length(self, rect: Rect) -> f64 {
        match self {
            Axis::Horizontal => rect.width(),
            Axis::Vertical => rect.height(),
        }
    }

    fn vector(self, along: f64, across: f64) -> Vec2 {
        match self {
            Axis::Horizontal => Vec2::new(along, across),
            Axis::Vertical => Vec2::new(across, along),
        }
    }

    fn other(self) -> Self {
        match self {
            Axis::Horizontal => Axis::Vertical,
            Axis::Vertical => Axis::Horizontal,
        }
    }
}

/// Places layers one after another along `axis` with `gap` between them,
/// starting at `start`, optionally lining up their cross-axis starts.
fn lay_out(
    context: &mut Context,
    mut items: Vec<(NodeId, Rect)>,
    axis: Axis,
    start: f64,
    gap: f64,
    cross_start: Option<f64>,
) {
    items.sort_by(|a, b| axis.start(a.1).total_cmp(&axis.start(b.1)));
    let mut cursor = start;
    let moves: Vec<(NodeId, Vec2)> = items
        .into_iter()
        .map(|(id, bounds)| {
            let along = cursor - axis.start(bounds);
            let across = cross_start.map_or(0.0, |cross| cross - axis.other().start(bounds));
            cursor += axis.length(bounds) + gap;
            (id, axis.vector(along, across))
        })
        .collect();
    context.edit(|edit| {
        for (id, delta) in moves {
            edit.move_by([id], delta);
        }
    });
}

/// The targets (at least `minimum` of them, no layer inside another) with
/// their page bounds.
fn arranged(
    context: &Context,
    targets: &Targets,
    minimum: usize,
    action: &str,
) -> Result<Vec<(NodeId, Rect)>, CommandError> {
    let layers = context.targets(targets)?;
    let document = context.document();
    let layers = geometry::topmost(document, &layers);
    if layers.len() < minimum {
        return Err(CommandError::failed(format!(
            "{action} needs at least {minimum} layers; {} given. Select more layers.",
            layers.len()
        )));
    }
    Ok(layers
        .iter()
        .map(|id| (*id, document.world_bounds(*id)))
        .collect())
}

/// Spaces layers evenly.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayerDistribute {
    /// Layers to distribute, three or more. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Which spacing to even out.
    pub axis: Axis,
}

impl Command for LayerDistribute {
    type Output = ();
    const ID: &'static str = "layer.distribute";
    const LABEL: &'static str = "Distribute spacing";
    const DESCRIPTION: &'static str = "Moves the layers between the first and last so the gaps between all of them are equal along the axis. Needs three or more layers. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[
        Shortcut::with("alt-shift-h", r#"{"axis":"horizontal"}"#),
        Shortcut::with("alt-shift-v", r#"{"axis":"vertical"}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let items = arranged(context, &self.layers, 3, "Distributing")?;
        let axis = self.axis;
        let start = items
            .iter()
            .map(|(_, rect)| axis.start(*rect))
            .fold(f64::INFINITY, f64::min);
        let end = items
            .iter()
            .map(|(_, rect)| axis.start(*rect) + axis.length(*rect))
            .fold(f64::NEG_INFINITY, f64::max);
        let total: f64 = items.iter().map(|(_, rect)| axis.length(*rect)).sum();
        let gap = (end - start - total) / (items.len() - 1) as f64;
        lay_out(context, items, axis, start, gap, None);
        Ok(())
    }
}

/// Arranges layers in a tidy row or column.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerTidyUp {
    /// Layers to tidy, two or more. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerTidyUp {
    type Output = ();
    const ID: &'static str = "layer.tidy_up";
    const LABEL: &'static str = "Tidy up";
    const DESCRIPTION: &'static str = "Arranges layers in a row (or a column, whichever they are closer to) with equal whole-pixel gaps, aligned to the first layer's top (or left). Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("ctrl-alt-t")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let items = arranged(context, &self.layers, 2, "Tidying up")?;
        let spread = |axis: Axis| {
            let centers = items
                .iter()
                .map(|(_, rect)| axis.start(*rect) + axis.length(*rect) / 2.0);
            let (low, high) = centers
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), center| {
                    (low.min(center), high.max(center))
                });
            high - low
        };
        let axis = if spread(Axis::Horizontal) >= spread(Axis::Vertical) {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
        let mut sorted = items.clone();
        sorted.sort_by(|a, b| axis.start(a.1).total_cmp(&axis.start(b.1)));
        let gaps: Vec<f64> = sorted
            .windows(2)
            .map(|pair| axis.start(pair[1].1) - axis.start(pair[0].1) - axis.length(pair[0].1))
            .collect();
        let gap = (gaps.iter().sum::<f64>() / gaps.len() as f64)
            .max(0.0)
            .round();
        let start = axis.start(sorted[0].1);
        let cross = axis.other().start(sorted[0].1);
        lay_out(context, items, axis, start, gap, Some(cross));
        Ok(())
    }
}
