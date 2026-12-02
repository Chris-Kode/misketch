//! Vector editing: the pen tool, vector edit mode, the pencil and the agent
//! share these commands. Positions and offsets are in page coordinates and
//! are converted to the layer's own coordinates here; points are named by
//! their `{path, subpath, index}` id, which stays valid while the layer's box
//! refits after each edit.

use kurbo::{Point, Vec2};
use misketch_core::{
    Anchor, Color, FillRule, HandleMode, HandleSide, NodeId, NodeKind, Paint, PointId, SubpathId,
    VectorShape,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::shared::{CreatedLayer, container};
use crate::PaintInput;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<VectorGet>();
    registry.add::<VectorStartPath>();
    registry.add::<VectorAddPoint>();
    registry.add::<VectorClose>();
    registry.add::<VectorInsertPoint>();
    registry.add::<VectorDeletePoints>();
    registry.add::<VectorMovePoints>();
    registry.add::<VectorSetHandle>();
    registry.add::<VectorSetPointMode>();
    registry.add::<VectorBend>();
    registry.add::<VectorJoin>();
    registry.add::<VectorBreak>();
    registry.add::<VectorReverse>();
    registry.add::<VectorSetFillRule>();
    registry.add::<VectorPencil>();
    registry.add::<VectorConnect>();
    registry.add::<VectorBranch>();
    registry.add::<VectorDeleteSegment>();
    registry.add::<VectorRegions>();
    registry.add::<VectorFillRegion>();
}

/// A point a command added: the layer and the point's id.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct VectorPoint {
    /// The vector layer.
    pub layer: NodeId,
    /// The point.
    pub point: PointId,
}

/// Edits vector layer `layer` with `change`, which receives the shape and
/// a converter from page to local coordinates.
///
/// # Errors
///
/// Fails if `layer` is not a vector layer.
fn edit_vector<R>(
    context: &mut Context,
    layer: NodeId,
    change: impl FnOnce(&mut VectorShape, &Local) -> R,
) -> Result<R, CommandError> {
    let document = context.document();
    if document.node(layer).map(|node| node.kind) != Some(NodeKind::Vector) {
        return Err(CommandError::failed(format!(
            "Layer {layer} is not a vector layer. Convert shapes with vector.convert first."
        )));
    }
    let local = Local {
        to_local: document.world_transform(layer).inverse(),
    };
    context
        .edit(|edit| edit.edit_vector(layer, |shape| change(shape, &local)))
        .ok_or_else(|| CommandError::failed("The vector layer could not be edited."))
}

/// Converts page coordinates to a layer's local ones.
struct Local {
    to_local: kurbo::Affine,
}

impl Local {
    fn point(&self, x: f64, y: f64) -> Point {
        self.to_local * Point::new(x, y)
    }

    fn vector(&self, x: f64, y: f64) -> Vec2 {
        (self.to_local.with_translation(Vec2::ZERO) * Point::new(x, y)).to_vec2()
    }
}

/// Reads a vector layer's points.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorGet {
    /// The vector layer.
    pub layer: NodeId,
}

impl Command for VectorGet {
    type Output = Value;
    const ID: &'static str = "vector.get";
    const LABEL: &'static str = "Read vector points";
    const DESCRIPTION: &'static str = "Returns a vector layer's paths, subpaths and points in page coordinates: each point's id ({path, subpath, index}), position, handles (relative to the point) and handle mode, and whether each subpath is closed.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let shape = context
            .document()
            .vector_shape_on_page(self.layer)
            .ok_or_else(|| {
                CommandError::failed(format!("Layer {} is not a vector layer.", self.layer))
            })?;
        let paths: Vec<Value> = shape
            .paths
            .iter()
            .enumerate()
            .map(|(path, shape_path)| {
                let subpaths: Vec<Value> = shape_path
                    .subpaths
                    .iter()
                    .enumerate()
                    .map(|(subpath, sub)| {
                        let points: Vec<Value> = sub
                            .anchors
                            .iter()
                            .enumerate()
                            .map(|(index, anchor)| {
                                json!({
                                    "id": PointId { path, subpath, index },
                                    "position": [anchor.position.x, anchor.position.y],
                                    "in": [anchor.handle_in.x, anchor.handle_in.y],
                                    "out": [anchor.handle_out.x, anchor.handle_out.y],
                                    "mode": anchor.mode,
                                })
                            })
                            .collect();
                        json!({ "closed": sub.closed, "points": points })
                    })
                    .collect();
                json!({ "fill_rule": shape_path.fill_rule, "subpaths": subpaths })
            })
            .collect();
        context.note_read([self.layer]);
        Ok(crate::describe::rounded(json!({
            "layer": self.layer,
            "network": shape.is_network(),
            "paths": paths,
        })))
    }
}

/// Starts a path.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorStartPath {
    /// The vector layer to add a subpath to. Omit to create a new vector
    /// layer (black 1px stroke, no fill, as the pen tool does).
    pub layer: Option<NodeId>,
    /// For a new layer: the container to put it in. Defaults to the current
    /// page.
    pub parent: Option<NodeId>,
    /// The first point's x in page coordinates.
    pub x: f64,
    /// The first point's y in page coordinates.
    pub y: f64,
    /// Add the subpath to this path (sharing its fill rule, so it can cut a
    /// hole) instead of a new path.
    pub path: Option<usize>,
}

impl Command for VectorStartPath {
    type Output = VectorPoint;
    const ID: &'static str = "vector.start_path";
    const LABEL: &'static str = "Start path";
    const DESCRIPTION: &'static str = "Starts a subpath with one point, in an existing vector layer or a new one (the pen tool's first click). Returns the layer and the point; continue with vector.add_point using the point's path and subpath.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<VectorPoint, CommandError> {
        let layer = match self.layer {
            Some(layer) => layer,
            None => {
                let parent = container(context, self.parent)?;
                let position = context
                    .document()
                    .page_to_local(parent, Point::new(self.x, self.y));
                let mut node = misketch_core::Node::new(NodeKind::Vector);
                node.size = kurbo::Size::ZERO;
                node.set_position(position);
                node.strokes = vec![Paint::solid(Color::BLACK)];
                let layer = context
                    .edit(|edit| edit.append(node, parent))
                    .ok_or_else(|| {
                        CommandError::failed("The vector layer could not be created.")
                    })?;
                context.select([layer]);
                layer
            }
        };
        let point = edit_vector(context, layer, |shape, local| {
            shape.start_subpath(self.path, Anchor::corner(local.point(self.x, self.y)))
        })?;
        Ok(VectorPoint { layer, point })
    }
}

/// Adds a point at the end of an open subpath.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorAddPoint {
    /// The vector layer.
    pub layer: NodeId,
    /// The open subpath to extend, `{path, subpath}`.
    pub subpath: SubpathId,
    /// The new point's x in page coordinates.
    pub x: f64,
    /// The new point's y in page coordinates.
    pub y: f64,
    /// Outgoing handle x offset from the point, in page pixels, for a
    /// smooth point (a pen drag); omit both for a corner.
    pub handle_x: Option<f64>,
    /// Outgoing handle y offset from the point, in page pixels.
    pub handle_y: Option<f64>,
}

impl Command for VectorAddPoint {
    type Output = VectorPoint;
    const ID: &'static str = "vector.add_point";
    const LABEL: &'static str = "Add point";
    const DESCRIPTION: &'static str = "Adds a point after the last point of an open subpath: a corner, or a smooth point with mirrored handles when a handle is given (pen click or click-and-drag). Returns the point.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<VectorPoint, CommandError> {
        let layer = self.layer;
        let point = edit_vector(context, layer, |shape, local| {
            let position = local.point(self.x, self.y);
            let anchor = match (self.handle_x, self.handle_y) {
                (None, None) => Anchor::corner(position),
                (x, y) => {
                    Anchor::smooth(position, local.vector(x.unwrap_or(0.0), y.unwrap_or(0.0)))
                }
            };
            shape.append(self.subpath, anchor)
        })?
        .ok_or_else(|| {
            CommandError::failed(
                "That subpath is closed or does not exist. Read the layer with vector.get.",
            )
        })?;
        Ok(VectorPoint { layer, point })
    }
}

/// Closes a subpath.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorClose {
    /// The vector layer.
    pub layer: NodeId,
    /// The subpath to close, `{path, subpath}`.
    pub subpath: SubpathId,
}

impl Command for VectorClose {
    type Output = ();
    const ID: &'static str = "vector.close";
    const LABEL: &'static str = "Close path";
    const DESCRIPTION: &'static str = "Connects an open subpath's last point back to its first (merging them if they coincide). Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, _| shape.close(self.subpath))
    }
}

/// Inserts a point on a segment.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorInsertPoint {
    /// The vector layer.
    pub layer: NodeId,
    /// The point the segment starts at.
    pub segment: PointId,
    /// Where on the segment, from 0 (its start) to 1 (its end).
    pub t: f64,
}

impl Command for VectorInsertPoint {
    type Output = VectorPoint;
    const ID: &'static str = "vector.insert_point";
    const LABEL: &'static str = "Insert point";
    const DESCRIPTION: &'static str = "Splits a segment with a new point without changing the shape. Returns the new point (later points of the subpath shift by one).";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<VectorPoint, CommandError> {
        let layer = self.layer;
        let point = edit_vector(context, layer, |shape, _| {
            shape.insert_point(self.segment, self.t)
        })?
        .ok_or_else(|| {
            CommandError::failed("That segment does not exist. Read the layer with vector.get.")
        })?;
        Ok(VectorPoint { layer, point })
    }
}

/// Deletes points.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorDeletePoints {
    /// The vector layer.
    pub layer: NodeId,
    /// The points to delete.
    pub points: Vec<PointId>,
}

impl Command for VectorDeletePoints {
    type Output = ();
    const ID: &'static str = "vector.delete_points";
    const LABEL: &'static str = "Delete points";
    const DESCRIPTION: &'static str = "Deletes points, joining their neighbors with a curve that follows the removed segments; empty subpaths disappear (later ids shift). Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, _| {
            shape.delete_points(&self.points)
        })
    }
}

/// Moves points.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorMovePoints {
    /// The vector layer.
    pub layer: NodeId,
    /// The points to move, with their handles.
    pub points: Vec<PointId>,
    /// Horizontal offset in page pixels.
    #[serde(default)]
    pub dx: f64,
    /// Vertical offset in page pixels.
    #[serde(default)]
    pub dy: f64,
}

impl Command for VectorMovePoints {
    type Output = ();
    const ID: &'static str = "vector.move_points";
    const LABEL: &'static str = "Move points";
    const DESCRIPTION: &'static str = "Moves points (with their handles) by an offset in page pixels; dragging points sends one call per frame inside a gesture. Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, local| {
            shape.move_points(&self.points, local.vector(self.dx, self.dy));
        })
    }
}

/// Sets a handle.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorSetHandle {
    /// The vector layer.
    pub layer: NodeId,
    /// The point whose handle changes.
    pub point: PointId,
    /// `in` (arriving segment) or `out` (leaving segment).
    pub side: HandleSide,
    /// The handle's x offset from the point, in page pixels.
    pub dx: f64,
    /// The handle's y offset from the point, in page pixels.
    pub dy: f64,
}

impl Command for VectorSetHandle {
    type Output = ();
    const ID: &'static str = "vector.set_handle";
    const LABEL: &'static str = "Set handle";
    const DESCRIPTION: &'static str = "Places one handle of a point (relative to the point, in page pixels); the other handle follows the point's mode. Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, local| {
            shape.set_handle(self.point, self.side, local.vector(self.dx, self.dy));
        })
    }
}

/// Sets how a point's handles move together.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorSetPointMode {
    /// The vector layer.
    pub layer: NodeId,
    /// The points to change.
    pub points: Vec<PointId>,
    /// `independent` (corner), `aligned` or `mirrored`.
    pub mode: HandleMode,
}

impl Command for VectorSetPointMode {
    type Output = ();
    const ID: &'static str = "vector.set_point_mode";
    const LABEL: &'static str = "Set point mode";
    const DESCRIPTION: &'static str = "Sets whether points' handles move independently, stay aligned, or stay mirrored, adjusting them right away. Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, _| {
            for point in &self.points {
                shape.set_mode(*point, self.mode);
            }
        })
    }
}

/// Toggles a point between corner and smooth.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorBend {
    /// The vector layer.
    pub layer: NodeId,
    /// The points to bend.
    pub points: Vec<PointId>,
}

impl Command for VectorBend {
    type Output = ();
    const ID: &'static str = "vector.bend";
    const LABEL: &'static str = "Bend point";
    const DESCRIPTION: &'static str = "Turns corner points into smooth ones and smooth points into corners, as the bend tool does. Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, _| {
            for point in &self.points {
                shape.bend(*point);
            }
        })
    }
}

/// Joins two path ends.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorJoin {
    /// The vector layer.
    pub layer: NodeId,
    /// An end point of an open subpath.
    pub a: PointId,
    /// Another end point (of the same subpath to close it).
    pub b: PointId,
}

impl Command for VectorJoin {
    type Output = SubpathId;
    const ID: &'static str = "vector.join";
    const LABEL: &'static str = "Join points";
    const DESCRIPTION: &'static str = "Connects two ends of open subpaths with a straight segment (closing a subpath if both are its ends). Returns the resulting subpath; later subpath ids may shift.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<SubpathId, CommandError> {
        edit_vector(context, self.layer, |shape, _| shape.join(self.a, self.b))?.ok_or_else(|| {
            CommandError::failed(
                "Both points must be ends of open subpaths. Read the layer with vector.get.",
            )
        })
    }
}

/// Breaks a path at a point.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorBreak {
    /// The vector layer.
    pub layer: NodeId,
    /// The point to break at.
    pub point: PointId,
}

impl Command for VectorBreak {
    type Output = ();
    const ID: &'static str = "vector.break";
    const LABEL: &'static str = "Break path";
    const DESCRIPTION: &'static str = "Cuts a subpath at a point: a closed subpath opens there, an open one splits in two. Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, _| shape.break_at(self.point))
    }
}

/// Reverses a subpath.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorReverse {
    /// The vector layer.
    pub layer: NodeId,
    /// The subpath, `{path, subpath}`.
    pub subpath: SubpathId,
}

impl Command for VectorReverse {
    type Output = ();
    const ID: &'static str = "vector.reverse";
    const LABEL: &'static str = "Reverse path";
    const DESCRIPTION: &'static str = "Reverses a subpath's direction (which end the start arrowhead is at, and how it cuts holes). Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, _| shape.reverse(self.subpath))
    }
}

/// Sets a path's fill rule.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorSetFillRule {
    /// The vector layer.
    pub layer: NodeId,
    /// The path's index.
    pub path: usize,
    /// `non_zero` or `even_odd`.
    pub fill_rule: FillRule,
}

impl Command for VectorSetFillRule {
    type Output = ();
    const ID: &'static str = "vector.set_fill_rule";
    const LABEL: &'static str = "Set fill rule";
    const DESCRIPTION: &'static str = "Sets which regions of a path are filled: non-zero or even-odd (holes where subpaths overlap). Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, _| {
            shape.set_fill_rule(self.path, self.fill_rule)
        })
    }
}

/// Draws a freehand stroke.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorPencil {
    /// The stroke's points in order, `[[x, y], ...]` in page coordinates.
    pub points: Vec<[f64; 2]>,
    /// The container to draw in. Defaults to the current page.
    pub parent: Option<NodeId>,
    /// How far the smoothed curve may stray from the points, in page
    /// pixels. Defaults to 1.
    pub tolerance: Option<f64>,
}

impl Command for VectorPencil {
    type Output = CreatedLayer;
    const ID: &'static str = "vector.pencil";
    const LABEL: &'static str = "Draw with pencil";
    const DESCRIPTION: &'static str = "Creates a vector layer with a black 2px stroke following freehand points, smoothed into a few curves, and selects it. Returns its id.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        if self.points.len() < 2 {
            return Err(CommandError::failed(
                "A pencil stroke needs at least two points.",
            ));
        }
        let parent = container(context, self.parent)?;
        let document = context.document();
        let points: Vec<Point> = self
            .points
            .iter()
            .map(|[x, y]| document.page_to_local(parent, Point::new(*x, *y)))
            .collect();
        let mut node = VectorShape::freehand(&points, self.tolerance.unwrap_or(1.0)).into_node();
        node.name = "Pencil".to_owned();
        node.strokes = vec![Paint::solid(Color::BLACK)];
        node.stroke.weight = 2.0;
        node.stroke.cap = misketch_core::StrokeCap::Round;
        node.stroke.join = misketch_core::StrokeJoin::Round;
        let id = context
            .edit(|edit| edit.append(node, parent))
            .ok_or_else(|| CommandError::failed("The drawing could not be added."))?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}

/// Connects two existing points with a segment.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorConnect {
    /// The vector layer.
    pub layer: NodeId,
    /// One point, anywhere in the layer (not only a path end).
    pub a: PointId,
    /// The other point.
    pub b: PointId,
}

impl Command for VectorConnect {
    type Output = SubpathId;
    const ID: &'static str = "vector.connect";
    const LABEL: &'static str = "Connect points";
    const DESCRIPTION: &'static str = "Adds a straight segment between two existing points of a vector layer, which may be anywhere (mid-path points make junctions). Makes the layer a vector network: segments meet wherever points coincide and enclosed areas become regions (see vector.regions). Returns the new segment's subpath.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<SubpathId, CommandError> {
        edit_vector(context, self.layer, |shape, _| shape.connect(self.a, self.b))?.ok_or_else(
            || {
                CommandError::failed(
                    "Both points must exist and be at different places. Read the layer with vector.get.",
                )
            },
        )
    }
}

/// Starts a segment from an existing point.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorBranch {
    /// The vector layer.
    pub layer: NodeId,
    /// The existing point to start from (any point, not only a path end).
    pub point: PointId,
    /// The new end point's x in page coordinates.
    pub x: f64,
    /// The new end point's y in page coordinates.
    pub y: f64,
    /// Outgoing handle x offset of the new point, in page pixels, for a
    /// smooth point; omit both for a corner.
    pub handle_x: Option<f64>,
    /// Outgoing handle y offset of the new point, in page pixels.
    pub handle_y: Option<f64>,
}

impl Command for VectorBranch {
    type Output = VectorPoint;
    const ID: &'static str = "vector.branch";
    const LABEL: &'static str = "Branch from point";
    const DESCRIPTION: &'static str = "Draws a new segment from an existing point to a new one, as the pen does when it starts on a point of the edited layer (a branch at a mid-path point). Makes the layer a vector network. Returns the new end point; continue with vector.add_point on its subpath.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<VectorPoint, CommandError> {
        let layer = self.layer;
        let point = edit_vector(context, layer, |shape, local| {
            let position = local.point(self.x, self.y);
            let anchor = match (self.handle_x, self.handle_y) {
                (None, None) => Anchor::corner(position),
                (x, y) => {
                    Anchor::smooth(position, local.vector(x.unwrap_or(0.0), y.unwrap_or(0.0)))
                }
            };
            shape.branch(self.point, anchor)
        })?
        .ok_or_else(|| {
            CommandError::failed("That point does not exist. Read the layer with vector.get.")
        })?;
        Ok(VectorPoint { layer, point })
    }
}

/// Deletes a segment, keeping its points.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorDeleteSegment {
    /// The vector layer.
    pub layer: NodeId,
    /// The point the segment starts at (as vector.get and segment picks
    /// name segments).
    pub segment: PointId,
}

impl Command for VectorDeleteSegment {
    type Output = ();
    const ID: &'static str = "vector.delete_segment";
    const LABEL: &'static str = "Delete segment";
    const DESCRIPTION: &'static str = "Removes one segment and keeps its points: a closed subpath opens there, an open one splits in two (later subpath ids shift). Makes the layer a vector network. Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_vector(context, self.layer, |shape, _| {
            shape.delete_segment(self.segment)
        })
    }
}

/// Lists a vector layer's regions.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorRegions {
    /// The vector layer.
    pub layer: NodeId,
}

impl Command for VectorRegions {
    type Output = Value;
    const ID: &'static str = "vector.regions";
    const LABEL: &'static str = "Read vector regions";
    const DESCRIPTION: &'static str = "Returns the regions of a vector layer (the areas its segments enclose), in page coordinates: each region's id, bounds [x, y, width, height], `filled` (the region's own on/off switch), `fills` (its own fills; null means it inherits the layer's), `paints` (the visible paints that actually paint it, resolved from its own fills or the layer's; [] means nothing shows, e.g. switched off or the layer has no visible fill) and its outline as SVG path data. For a layer that is not a network yet, lists the regions it would have, filled as it looks now. Use with vector.fill_region.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let document = context.document();
        let shape = document.vector_shape(self.layer).ok_or_else(|| {
            CommandError::failed(format!("Layer {} is not a vector layer.", self.layer))
        })?;
        let to_page = document.world_transform(self.layer);
        let layer_fills = document
            .node(self.layer)
            .map(|node| node.fills.clone())
            .unwrap_or_default();
        let regions: Vec<Value> = shape
            .regions()
            .into_iter()
            .map(|region| {
                use kurbo::Shape as _;
                let outline = to_page * region.outline;
                let bounds = outline.bounding_box();
                json!({
                    "id": region.id,
                    "bounds": [bounds.x0, bounds.y0, bounds.width(), bounds.height()],
                    "filled": region.filled,
                    "fills": region.fills,
                    "paints": effective_paints(region.filled, region.fills.as_deref(), &layer_fills),
                    "path": outline.to_svg(),
                })
            })
            .collect();
        let network = shape.is_network();
        context.note_read([self.layer]);
        Ok(crate::describe::rounded(json!({
            "layer": self.layer,
            "network": network,
            "regions": regions,
        })))
    }
}

/// Fills or empties a region: the paint bucket.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VectorFillRegion {
    /// The vector layer.
    pub layer: NodeId,
    /// The region's id, from vector.regions. Give this or `point`.
    pub region: Option<u32>,
    /// A point `[x, y]` in page coordinates: the region under it.
    pub point: Option<[f64; 2]>,
    /// Fill (true) or empty (false) the region. Omit both this and `fills`
    /// to toggle, as a paint bucket click does.
    pub filled: Option<bool>,
    /// The region's own fills (hex colors or paint objects, as fill.set
    /// takes them); `null` returns it to the layer's fills. Giving fills also
    /// fills the region unless `filled` is false.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<Vec<PaintInput>>")]
    pub fills: Option<Option<Vec<PaintInput>>>,
}

/// Reads a field that may be absent (outer `None`), `null` (`Some(None)`)
/// or a value.
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::deserialize(deserializer)?))
}

/// What vector.fill_region did.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilledRegion {
    /// The region.
    pub region: u32,
    /// Whether it is now switched on.
    pub filled: bool,
    /// The visible paints that now actually paint it: its own fills or the
    /// layer's; empty when it is switched off or nothing visible paints it.
    pub paints: Vec<Paint>,
}

/// The visible paints that actually paint a region: none when it is
/// switched off, else its own fills or, without them, the layer's.
fn effective_paints(filled: bool, own: Option<&[Paint]>, layer: &[Paint]) -> Vec<Paint> {
    if !filled {
        return Vec::new();
    }
    own.unwrap_or(layer)
        .iter()
        .filter(|paint| paint.visible)
        .cloned()
        .collect()
}

impl Command for VectorFillRegion {
    type Output = FilledRegion;
    const ID: &'static str = "vector.fill_region";
    const LABEL: &'static str = "Fill region";
    const DESCRIPTION: &'static str = "The paint bucket: fills or empties one region of a vector layer, picked by id or by a page point inside it, optionally with fills of its own. Without `filled` or `fills` it toggles the region. Makes the layer a vector network. Returns the region's id, `filled` (its on/off switch) and `paints` (the visible paints that now actually paint it, from its own fills or the layer's; [] when nothing shows).";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<FilledRegion, CommandError> {
        let document = context.document();
        let region = match (self.region, self.point) {
            (Some(region), _) => region,
            (None, Some([x, y])) => {
                let shape = document.vector_shape(self.layer).ok_or_else(|| {
                    CommandError::failed(format!("Layer {} is not a vector layer.", self.layer))
                })?;
                let local = document.page_to_local(self.layer, Point::new(x, y));
                shape.region_at(local).ok_or_else(|| {
                    CommandError::failed(
                        "No region of the layer is under that point. List them with vector.regions.",
                    )
                })?
            }
            (None, None) => {
                return Err(CommandError::failed("Give a region id or a point."));
            }
        };
        edit_vector(context, self.layer, |shape, _| {
            let fill = shape.region_fill_mut(region)?;
            match (&self.filled, &self.fills) {
                (None, None) => fill.filled = !fill.filled,
                (filled, fills) => {
                    if let Some(fills) = fills {
                        fill.fills = fills
                            .as_ref()
                            .map(|fills| fills.iter().map(|paint| paint.0.clone()).collect());
                    }
                    fill.filled = filled.unwrap_or(true);
                }
            }
            Some((fill.filled, fill.fills.clone()))
        })?
        .ok_or_else(|| {
            CommandError::failed(format!(
                "Layer {} has no region {region}. List them with vector.regions.",
                self.layer
            ))
        })
        .map(|(filled, own)| {
            let layer_fills = context
                .document()
                .node(self.layer)
                .map(|node| node.fills.clone())
                .unwrap_or_default();
            FilledRegion {
                region,
                filled,
                paints: effective_paints(filled, own.as_deref(), &layer_fills),
            }
        })
    }
}
