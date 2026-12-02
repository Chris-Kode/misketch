//! An editable view of a vector layer: paths made of subpaths made of anchor
//! points with handles, and every editing operation the pen tool, vector
//! edit mode and the agent's commands need.
//!
//! A vector layer stores compact SVG path data ([`VectorData`]). This view
//! converts to and from it without changing the geometry: lines, quadratic
//! and cubic curves come in; lines and cubic curves go out. Operations work
//! on the view in the layer's local coordinates and never fail: ids that do
//! not exist are ignored. Use [`crate::Edit::edit_vector`] to apply them to a
//! layer, which also refits the layer's box, and
//! [`crate::Document::vector_shape`] to read a layer's view (cached, so
//! nothing is parsed twice).

mod fit;
mod in_document;
mod network;
mod regions;

pub use regions::Region;

use kurbo::{
    Affine, BezPath, CubicBez, ParamCurve, ParamCurveNearest, PathEl, Point, Rect, Shape, Vec2,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::shape::{Outline, OutlinePath};
use crate::{FillRule, Node, NodeKind, RegionFill, VectorData, VectorPath};

/// A vector layer's geometry as editable anchor points, in the layer's
/// local coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VectorShape {
    /// The paths, each stored as one [`VectorPath`]. In a vector network
    /// they only provide segments; see [`VectorShape::regions`].
    pub paths: Vec<ShapePath>,
    /// `Some` for a vector network: how each region is filled. See
    /// [`VectorData::regions`].
    pub regions: Option<Vec<RegionFill>>,
}

/// Subpaths filled together with one fill rule, so that inner subpaths can
/// cut holes into outer ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapePath {
    /// Which enclosed regions are filled.
    pub fill_rule: FillRule,
    /// The subpaths.
    pub subpaths: Vec<Subpath>,
}

/// A chain of anchor points joined by straight or curved segments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subpath {
    /// The points in order. Segment `i` runs from anchor `i` to anchor
    /// `i + 1`; a closed subpath has one more segment, from the last anchor
    /// back to the first.
    pub anchors: Vec<Anchor>,
    /// Whether the last anchor connects back to the first.
    pub closed: bool,
}

/// One point of a path with its two handles. A segment is straight when the
/// handles at both of its ends are zero.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    /// Where the point is.
    pub position: Point,
    /// The handle shaping the segment that arrives here, relative to
    /// `position`; zero for none.
    pub handle_in: Vec2,
    /// The handle shaping the segment that leaves here, relative to
    /// `position`; zero for none.
    pub handle_out: Vec2,
    /// How moving one handle moves the other.
    pub mode: HandleMode,
}

/// How an anchor's two handles move together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HandleMode {
    /// Each handle moves on its own: a corner.
    #[default]
    Independent,
    /// The handles stay on one line through the point, each keeping its
    /// length: a smooth point with asymmetric curves.
    Aligned,
    /// The handles stay opposite and equally long: a symmetric smooth point.
    Mirrored,
}

/// Identifies a subpath: its path and its position in that path.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct SubpathId {
    /// Index into [`VectorShape::paths`].
    pub path: usize,
    /// Index into [`ShapePath::subpaths`].
    pub subpath: usize,
}

/// Identifies an anchor point. A point id also names the segment that
/// starts at that point.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct PointId {
    /// Index into [`VectorShape::paths`].
    pub path: usize,
    /// Index into [`ShapePath::subpaths`].
    pub subpath: usize,
    /// Index into [`Subpath::anchors`].
    pub index: usize,
}

/// One of an anchor's two handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HandleSide {
    /// The handle of the arriving segment.
    In,
    /// The handle of the leaving segment.
    Out,
}

/// What a pointer is over in vector edit mode, from [`VectorShape::pick`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VectorTarget {
    /// An anchor point.
    Anchor {
        /// The point.
        point: PointId,
    },
    /// The end of one of an anchor's handles.
    Handle {
        /// The anchor the handle belongs to.
        point: PointId,
        /// Which handle.
        side: HandleSide,
    },
    /// A segment, at curve parameter `t` (0 at its start, 1 at its end).
    Segment {
        /// The anchor the segment starts at.
        start: PointId,
        /// Where on the segment, from 0.0 to 1.0.
        t: f64,
    },
}

impl Anchor {
    /// A point without handles.
    pub fn corner(position: Point) -> Self {
        Self {
            position,
            handle_in: Vec2::ZERO,
            handle_out: Vec2::ZERO,
            mode: HandleMode::Independent,
        }
    }

    /// A smooth point whose outgoing handle is `handle_out` and whose
    /// incoming handle mirrors it: what a pen click-and-drag makes.
    pub fn smooth(position: Point, handle_out: Vec2) -> Self {
        Self {
            position,
            handle_in: -handle_out,
            handle_out,
            mode: HandleMode::Mirrored,
        }
    }

    /// Whether either handle is set.
    pub fn has_handles(&self) -> bool {
        self.handle_in != Vec2::ZERO || self.handle_out != Vec2::ZERO
    }

    fn handle(&self, side: HandleSide) -> Vec2 {
        match side {
            HandleSide::In => self.handle_in,
            HandleSide::Out => self.handle_out,
        }
    }

    /// The handle mode the handles already satisfy.
    fn inferred_mode(handle_in: Vec2, handle_out: Vec2) -> HandleMode {
        let (length_in, length_out) = (handle_in.hypot(), handle_out.hypot());
        if length_in < EPSILON || length_out < EPSILON {
            return HandleMode::Independent;
        }
        let opposite = handle_in.dot(handle_out) < 0.0
            && handle_in.cross(handle_out).abs() <= 1e-6 * length_in * length_out;
        match opposite {
            false => HandleMode::Independent,
            true if (length_in - length_out).abs() <= 1e-6 * length_in.max(length_out) => {
                HandleMode::Mirrored
            }
            true => HandleMode::Aligned,
        }
    }
}

impl Subpath {
    /// The subpath as curves: lines where both handles of a segment are
    /// zero, cubic curves otherwise.
    pub fn to_bez_path(&self) -> BezPath {
        let mut path = BezPath::new();
        let Some(first) = self.anchors.first() else {
            return path;
        };
        path.move_to(first.position);
        for pair in self.anchors.windows(2) {
            push_segment(&mut path, &pair[0], &pair[1]);
        }
        if self.closed {
            if let (Some(last), true) = (self.anchors.last(), self.anchors.len() > 1) {
                // A straight closing segment is what close-path draws anyway.
                if last.handle_out != Vec2::ZERO || first.handle_in != Vec2::ZERO {
                    push_segment(&mut path, last, first);
                }
            }
            path.close_path();
        }
        path
    }

    /// The number of segments.
    fn segment_count(&self) -> usize {
        match (self.anchors.len(), self.closed) {
            (0 | 1, _) => 0,
            (count, true) => count,
            (count, false) => count - 1,
        }
    }

    /// The anchor that segment `index` ends at.
    fn next_index(&self, index: usize) -> Option<usize> {
        (index < self.segment_count()).then(|| (index + 1) % self.anchors.len())
    }

    /// The anchor before `index` along the subpath, wrapping if closed.
    fn previous_index(&self, index: usize) -> Option<usize> {
        match index {
            0 if self.closed && self.anchors.len() > 1 => Some(self.anchors.len() - 1),
            0 => None,
            _ => Some(index - 1),
        }
    }

    fn segment(&self, index: usize) -> Option<CubicBez> {
        let end = self.next_index(index)?;
        Some(cubic(&self.anchors[index], &self.anchors[end]))
    }

    fn is_line(&self, index: usize) -> bool {
        self.next_index(index).is_some_and(|end| {
            self.anchors[index].handle_out == Vec2::ZERO
                && self.anchors[end].handle_in == Vec2::ZERO
        })
    }

    /// Reverses the direction of travel.
    fn reverse(&mut self) {
        self.anchors.reverse();
        for anchor in &mut self.anchors {
            std::mem::swap(&mut anchor.handle_in, &mut anchor.handle_out);
        }
    }

    /// Whether anchor `index` is an end of an open subpath.
    fn is_endpoint(&self, index: usize) -> bool {
        !self.closed && (index == 0 || index + 1 == self.anchors.len())
    }
}

impl VectorShape {
    /// The editable view of stored vector data. Unparseable path data
    /// yields an empty path.
    pub fn from_data(data: &VectorData) -> Self {
        Self {
            paths: data
                .paths
                .iter()
                .map(|path| ShapePath {
                    fill_rule: path.fill_rule,
                    subpaths: subpaths_of(&path.to_bez_path()),
                })
                .collect(),
            regions: data.regions.clone(),
        }
    }

    /// The editable view of an outline, keeping each path's fill rule.
    pub fn from_outline(outline: &Outline) -> Self {
        Self {
            paths: outline
                .paths
                .iter()
                .map(|path| ShapePath {
                    fill_rule: path.fill_rule,
                    subpaths: subpaths_of(&path.path),
                })
                .collect(),
            regions: None,
        }
    }

    /// A shape made of one open subpath that follows `points` (a pencil
    /// stroke, in order) within `tolerance`, using as few smooth curves as
    /// it can. Fewer than two distinct points give a single anchor or
    /// nothing.
    pub fn freehand(points: &[Point], tolerance: f64) -> Self {
        let curves = fit::fit_curve(points, tolerance.max(0.01));
        let mut anchors: Vec<Anchor> = Vec::with_capacity(curves.len() + 1);
        for curve in &curves {
            match anchors.last_mut() {
                Some(last) => {
                    last.handle_out = curve.p1 - curve.p0;
                    last.mode = Anchor::inferred_mode(last.handle_in, last.handle_out);
                    if last.mode == HandleMode::Independent && last.handle_in != Vec2::ZERO {
                        last.mode = HandleMode::Aligned;
                    }
                }
                None => anchors.push(Anchor {
                    handle_out: curve.p1 - curve.p0,
                    ..Anchor::corner(curve.p0)
                }),
            }
            anchors.push(Anchor {
                handle_in: curve.p2 - curve.p3,
                ..Anchor::corner(curve.p3)
            });
        }
        if anchors.is_empty()
            && let Some(point) = points.first()
        {
            anchors.push(Anchor::corner(*point));
        }
        if anchors.is_empty() {
            return Self::default();
        }
        Self {
            paths: vec![ShapePath {
                fill_rule: FillRule::NonZero,
                subpaths: vec![Subpath {
                    anchors,
                    closed: false,
                }],
            }],
            regions: None,
        }
    }

    /// The stored form: one [`VectorPath`] per path, as SVG path data.
    pub fn to_data(&self) -> VectorData {
        VectorData {
            paths: self
                .paths
                .iter()
                .map(|path| VectorPath {
                    data: path.to_bez_path().to_svg(),
                    fill_rule: path.fill_rule,
                })
                .collect(),
            regions: self.regions.clone(),
        }
    }

    /// The shape as an outline: one outline path per path, or for a vector
    /// network one per group of filled regions sharing their fills (each
    /// filled with the even-odd rule).
    pub fn to_outline(&self) -> Outline {
        if self.is_network() {
            return self.network_outline();
        }
        Outline {
            paths: self
                .paths
                .iter()
                .map(|path| OutlinePath {
                    path: path.to_bez_path(),
                    fill_rule: path.fill_rule,
                    fills: None,
                })
                .filter(|path| !path.path.elements().is_empty())
                .collect(),
        }
    }

    /// A vector layer drawing this shape where it is: the layer's box fits
    /// the geometry, and its transform places it so that the shape's
    /// coordinates become the coordinates of the layer's parent. The layer
    /// has no paints; set them before inserting it.
    pub fn into_node(mut self) -> Node {
        let origin = self.refit();
        let mut node = Node::new(NodeKind::Vector);
        node.transform = Affine::translate(origin.0);
        node.size = origin.1;
        node.vector = self.to_data();
        node
    }

    /// The exact bounding box of the curves, or `None` if there are none.
    /// Lone anchors count as points.
    pub fn bounding_box(&self) -> Option<Rect> {
        let mut bounds: Option<Rect> = None;
        for subpath in self.paths.iter().flat_map(|path| &path.subpaths) {
            let rect = if subpath.segment_count() == 0 {
                match subpath.anchors.first() {
                    Some(anchor) => Rect::from_points(anchor.position, anchor.position),
                    None => continue,
                }
            } else {
                subpath.to_bez_path().bounding_box()
            };
            bounds = Some(bounds.map_or(rect, |bounds| bounds.union(rect)));
        }
        bounds
    }

    /// The bounding box of the given anchor points (not their curves), for
    /// the transform box around a point selection.
    pub fn bounds_of_points(&self, points: &[PointId]) -> Option<Rect> {
        points
            .iter()
            .filter_map(|id| self.anchor(*id))
            .map(|anchor| Rect::from_points(anchor.position, anchor.position))
            .reduce(|union, rect| union.union(rect))
    }

    /// The shape mapped through `transform`, such as the layer's transform
    /// to page space for drawing overlays.
    pub fn transformed(&self, transform: Affine) -> Self {
        let linear = transform.with_translation(Vec2::ZERO);
        let map = |vector: Vec2| (linear * vector.to_point()).to_vec2();
        let mut shape = self.clone();
        for anchor in shape.anchors_mut() {
            anchor.position = transform * anchor.position;
            anchor.handle_in = map(anchor.handle_in);
            anchor.handle_out = map(anchor.handle_out);
        }
        for region in shape.regions.iter_mut().flatten() {
            let seed = transform * Point::new(region.seed[0], region.seed[1]);
            region.seed = [seed.x, seed.y];
        }
        shape
    }

    /// The anchor `id`, if it exists.
    pub fn anchor(&self, id: PointId) -> Option<&Anchor> {
        self.subpath(id.subpath_id())?.anchors.get(id.index)
    }

    /// The subpath `id`, if it exists.
    pub fn subpath(&self, id: SubpathId) -> Option<&Subpath> {
        self.paths.get(id.path)?.subpaths.get(id.subpath)
    }

    /// The segment starting at `start` as a cubic curve (straight segments
    /// have their control points on the line), if it exists.
    pub fn segment(&self, start: PointId) -> Option<CubicBez> {
        self.subpath(start.subpath_id())?.segment(start.index)
    }

    /// Every anchor with its id, in order.
    pub fn points(&self) -> impl Iterator<Item = (PointId, &Anchor)> + '_ {
        self.paths
            .iter()
            .enumerate()
            .flat_map(|(path, shape_path)| {
                shape_path
                    .subpaths
                    .iter()
                    .enumerate()
                    .flat_map(move |(subpath, sub)| {
                        sub.anchors.iter().enumerate().map(move |(index, anchor)| {
                            (
                                PointId {
                                    path,
                                    subpath,
                                    index,
                                },
                                anchor,
                            )
                        })
                    })
            })
    }

    /// What is under `point` within `tolerance` (same coordinates as the
    /// shape): an anchor first, then a handle, then a segment, the nearest
    /// of each kind. Only the handles that edit mode shows are considered:
    /// those of the `selected` points and of their neighbors.
    pub fn pick(&self, point: Point, tolerance: f64, selected: &[PointId]) -> Option<VectorTarget> {
        let within = |distance: f64| distance <= tolerance;
        let nearest_anchor = self
            .points()
            .map(|(id, anchor)| (id, anchor.position.distance(point)))
            .filter(|(_, distance)| within(*distance))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((point, _)) = nearest_anchor {
            return Some(VectorTarget::Anchor { point });
        }
        let mut handle_owners: Vec<PointId> = Vec::new();
        for id in selected {
            let Some(subpath) = self.subpath(id.subpath_id()) else {
                continue;
            };
            handle_owners.push(*id);
            let neighbors = [
                subpath.previous_index(id.index),
                subpath.next_index(id.index),
            ];
            handle_owners.extend(
                neighbors
                    .into_iter()
                    .flatten()
                    .map(|index| PointId { index, ..*id }),
            );
        }
        let nearest_handle = handle_owners
            .iter()
            .filter_map(|id| Some((*id, self.anchor(*id)?)))
            .flat_map(|(id, anchor)| {
                [HandleSide::In, HandleSide::Out]
                    .map(|side| (id, side, anchor.handle(side), anchor.position))
            })
            .filter(|(_, _, handle, _)| *handle != Vec2::ZERO)
            .map(|(id, side, handle, position)| (id, side, (position + handle).distance(point)))
            .filter(|(_, _, distance)| within(*distance))
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((point, side, _)) = nearest_handle {
            return Some(VectorTarget::Handle { point, side });
        }
        self.points()
            .filter_map(|(id, _)| {
                let segment = self.segment(id)?;
                let bounds = segment.bounding_box().inflate(tolerance, tolerance);
                if !bounds.contains(point) {
                    return None;
                }
                let nearest = segment.nearest(point, 1e-9);
                Some((id, nearest.t, nearest.distance_sq.sqrt()))
            })
            .filter(|(_, _, distance)| within(*distance))
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(start, t, _)| VectorTarget::Segment { start, t })
    }

    /// Starts a new subpath with one anchor, in path `path` (so it shares
    /// that path's fill rule and can cut holes in it) or, if `path` is
    /// `None` or does not exist, in a new path. Returns the new point.
    pub fn start_subpath(&mut self, path: Option<usize>, anchor: Anchor) -> PointId {
        let path = match path.filter(|path| *path < self.paths.len()) {
            Some(path) => path,
            None => {
                self.paths.push(ShapePath::default());
                self.paths.len() - 1
            }
        };
        let subpaths = &mut self.paths[path].subpaths;
        subpaths.push(Subpath {
            anchors: vec![anchor],
            closed: false,
        });
        PointId {
            path,
            subpath: subpaths.len() - 1,
            index: 0,
        }
    }

    /// Adds `anchor` after the last point of the open subpath `subpath`, as
    /// a pen click (a corner) or click-and-drag ([`Anchor::smooth`]) does.
    /// Returns the new point; `None` if the subpath is closed or missing.
    pub fn append(&mut self, subpath: SubpathId, anchor: Anchor) -> Option<PointId> {
        let sub = self.subpath_mut(subpath)?;
        if sub.closed {
            return None;
        }
        sub.anchors.push(anchor);
        Some(PointId {
            path: subpath.path,
            subpath: subpath.subpath,
            index: sub.anchors.len() - 1,
        })
    }

    /// Closes an open subpath with at least two points. If its last point
    /// sits on its first (the pen clicked the start point), the two become
    /// one point.
    pub fn close(&mut self, subpath: SubpathId) {
        let Some(sub) = self.subpath_mut(subpath) else {
            return;
        };
        if sub.closed || sub.anchors.len() < 2 {
            return;
        }
        merge_coincident_ends(sub);
        sub.closed = true;
    }

    /// Adds a point on the segment starting at `start`, at curve parameter
    /// `t` (clamped inside 0–1), splitting the curve exactly so the shape
    /// does not change. Returns the new point.
    pub fn insert_point(&mut self, start: PointId, t: f64) -> Option<PointId> {
        let sub = self.subpath_mut(start.subpath_id())?;
        let end = sub.next_index(start.index)?;
        let t = t.clamp(1e-6, 1.0 - 1e-6);
        let new = if sub.is_line(start.index) {
            let (from, to) = (sub.anchors[start.index].position, sub.anchors[end].position);
            Anchor::corner(from.lerp(to, t))
        } else {
            let curve = cubic(&sub.anchors[start.index], &sub.anchors[end]);
            let (left, right) = (curve.subsegment(0.0..t), curve.subsegment(t..1.0));
            sub.anchors[start.index].handle_out = left.p1 - left.p0;
            sub.anchors[end].handle_in = right.p2 - right.p3;
            let handle_in = left.p2 - left.p3;
            let handle_out = right.p1 - right.p0;
            Anchor {
                position: left.p3,
                handle_in,
                handle_out,
                mode: match Anchor::inferred_mode(handle_in, handle_out) {
                    HandleMode::Independent => HandleMode::Independent,
                    _ => HandleMode::Aligned,
                },
            }
        };
        let index = if end == 0 { sub.anchors.len() } else { end };
        sub.anchors.insert(index, new);
        Some(PointId { index, ..start })
    }

    /// Deletes points, keeping the path connected the way Figma does: the
    /// points on either side of a deleted run are joined by one curve that
    /// follows the removed segments as closely as it can (a straight line
    /// when they were all straight). Deleting the end of an open subpath
    /// shortens it; a subpath or path left empty disappears, which shifts
    /// the ids after it.
    pub fn delete_points(&mut self, points: &[PointId]) {
        let points = &self.with_coincident(points);
        let mut by_subpath: Vec<(SubpathId, Vec<usize>)> = Vec::new();
        for point in points {
            match by_subpath
                .iter_mut()
                .find(|(id, _)| *id == point.subpath_id())
            {
                Some((_, indices)) => indices.push(point.index),
                None => by_subpath.push((point.subpath_id(), vec![point.index])),
            }
        }
        for (id, indices) in &by_subpath {
            if let Some(sub) = self.subpath_mut(*id) {
                let mut deleted = vec![false; sub.anchors.len()];
                for index in indices {
                    if let Some(flag) = deleted.get_mut(*index) {
                        *flag = true;
                    }
                }
                heal(sub, &deleted);
            }
        }
        self.remove_empty();
    }

    /// Moves points (with their handles) by `delta`. Each point moves once
    /// even if listed twice. In a vector network, the anchors of other
    /// segments at the same points move along, so the network stays joined.
    pub fn move_points(&mut self, points: &[PointId], delta: Vec2) {
        let points = &self.with_coincident(points);
        let mut moved: Vec<PointId> = Vec::with_capacity(points.len());
        for point in points {
            if moved.contains(point) {
                continue;
            }
            if let Some(anchor) = self.anchor_mut(*point) {
                anchor.position += delta;
                moved.push(*point);
            }
        }
    }

    /// Sets one handle of a point to `offset` (relative to the point). The
    /// other handle follows the point's mode: mirrored handles stay opposite
    /// and equal, aligned ones stay opposite and keep their length.
    pub fn set_handle(&mut self, point: PointId, side: HandleSide, offset: Vec2) {
        let Some(anchor) = self.anchor_mut(point) else {
            return;
        };
        let (moved, other) = match side {
            HandleSide::In => (&mut anchor.handle_in, &mut anchor.handle_out),
            HandleSide::Out => (&mut anchor.handle_out, &mut anchor.handle_in),
        };
        *moved = offset;
        match anchor.mode {
            HandleMode::Independent => {}
            HandleMode::Mirrored => *other = -offset,
            HandleMode::Aligned => {
                let length = other.hypot();
                if offset.hypot() > EPSILON && length > EPSILON {
                    *other = -offset.normalize() * length;
                }
            }
        }
    }

    /// Changes how a point's handles move together, adjusting them to the
    /// new mode right away: aligned handles are put on one line (each
    /// keeping its length), mirrored ones also get their average length.
    pub fn set_mode(&mut self, point: PointId, mode: HandleMode) {
        let Some(anchor) = self.anchor_mut(point) else {
            return;
        };
        anchor.mode = mode;
        let (handle_in, handle_out) = (anchor.handle_in, anchor.handle_out);
        let direction = match (handle_in.hypot() > EPSILON, handle_out.hypot() > EPSILON) {
            (true, true) => (handle_out - handle_in).normalize(),
            (false, true) => handle_out.normalize(),
            (true, false) => -handle_in.normalize(),
            (false, false) => return,
        };
        match mode {
            HandleMode::Independent => {}
            HandleMode::Aligned => {
                anchor.handle_in = -direction * handle_in.hypot();
                anchor.handle_out = direction * handle_out.hypot();
            }
            HandleMode::Mirrored => {
                let lengths = [handle_in.hypot(), handle_out.hypot()];
                let length = if lengths.iter().all(|length| *length > EPSILON) {
                    (lengths[0] + lengths[1]) / 2.0
                } else {
                    lengths[0].max(lengths[1])
                };
                anchor.handle_in = -direction * length;
                anchor.handle_out = direction * length;
            }
        }
    }

    /// The bend tool: turns a smooth point into a sharp corner (removing its
    /// handles), or a corner into a smooth point whose handles follow the
    /// direction from its previous to its next point.
    pub fn bend(&mut self, point: PointId) {
        let Some(sub) = self.subpath_mut(point.subpath_id()) else {
            return;
        };
        let Some(anchor) = sub.anchors.get(point.index).copied() else {
            return;
        };
        if anchor.has_handles() {
            sub.anchors[point.index] = Anchor::corner(anchor.position);
            return;
        }
        let previous = sub
            .previous_index(point.index)
            .map(|index| sub.anchors[index].position);
        let next = sub
            .next_index(point.index)
            .map(|index| sub.anchors[index].position);
        let direction = match (previous, next) {
            (Some(previous), Some(next)) => next - previous,
            (None, Some(next)) => next - anchor.position,
            (Some(previous), None) => anchor.position - previous,
            (None, None) => return,
        };
        if direction.hypot() < EPSILON {
            return;
        }
        let direction = direction.normalize();
        let target = &mut sub.anchors[point.index];
        if let Some(previous) = previous {
            target.handle_in = -direction * (anchor.position.distance(previous) / 3.0);
        }
        if let Some(next) = next {
            target.handle_out = direction * (anchor.position.distance(next) / 3.0);
        }
        target.mode = HandleMode::Aligned;
    }

    /// Connects two ends of open subpaths: the two ends of one subpath close
    /// it; ends of different subpaths make one subpath (in `a`'s path), with
    /// a straight segment between them, or a single point if they coincide.
    /// Returns the resulting subpath; `None` if either point is not an end
    /// of an open subpath. Removing the joined subpath shifts later ids.
    pub fn join(&mut self, a: PointId, b: PointId) -> Option<SubpathId> {
        let (a_id, b_id) = (a.subpath_id(), b.subpath_id());
        let ends = |id: PointId| {
            self.subpath(id.subpath_id())
                .is_some_and(|sub| sub.is_endpoint(id.index))
        };
        if !ends(a) || !ends(b) || a == b {
            return None;
        }
        if a_id == b_id {
            let sub = self.subpath_mut(a_id)?;
            if a.index == b.index || sub.anchors.len() < 2 {
                return None;
            }
            merge_coincident_ends(sub);
            sub.closed = true;
            return Some(a_id);
        }
        let mut second = self.subpath(b_id)?.clone();
        if b.index != 0 {
            second.reverse();
        }
        {
            let first = self.subpath_mut(a_id)?;
            if a.index == 0 && first.anchors.len() > 1 {
                first.reverse();
            }
            let mut incoming = second.anchors.into_iter();
            if let (Some(last), Some(head)) =
                (first.anchors.last_mut(), incoming.as_slice().first())
                && last.position.distance(head.position) < EPSILON
            {
                last.handle_out = head.handle_out;
                last.mode = Anchor::inferred_mode(last.handle_in, last.handle_out);
                incoming.next();
            }
            first.anchors.extend(incoming);
        }
        self.paths[b_id.path].subpaths.remove(b_id.subpath);
        let mut joined = a_id;
        if b_id.path == a_id.path && b_id.subpath < a_id.subpath {
            joined.subpath -= 1;
        }
        if self.paths[b_id.path].subpaths.is_empty() {
            self.paths.remove(b_id.path);
            if b_id.path < joined.path {
                joined.path -= 1;
            }
        }
        Some(joined)
    }

    /// Cuts the path at a point: a closed subpath opens there (the point
    /// becomes both its ends); an open subpath splits in two, both keeping a
    /// copy of the point. Nothing happens at the end of an open subpath.
    pub fn break_at(&mut self, point: PointId) {
        let Some(sub) = self.subpath_mut(point.subpath_id()) else {
            return;
        };
        if point.index >= sub.anchors.len() || sub.is_endpoint(point.index) {
            return;
        }
        let at = sub.anchors[point.index];
        let start = Anchor {
            handle_in: Vec2::ZERO,
            mode: HandleMode::Independent,
            ..at
        };
        let end = Anchor {
            handle_out: Vec2::ZERO,
            mode: HandleMode::Independent,
            ..at
        };
        if sub.closed {
            sub.anchors.rotate_left(point.index);
            sub.anchors[0] = start;
            sub.anchors.push(end);
            sub.closed = false;
            return;
        }
        let mut tail = sub.anchors.split_off(point.index);
        sub.anchors.push(end);
        tail[0] = start;
        let subpaths = &mut self.paths[point.path].subpaths;
        subpaths.insert(
            point.subpath + 1,
            Subpath {
                anchors: tail,
                closed: false,
            },
        );
    }

    /// Reverses a subpath's direction (which end the pen continues from, and
    /// which way it winds).
    pub fn reverse(&mut self, subpath: SubpathId) {
        if let Some(sub) = self.subpath_mut(subpath) {
            sub.reverse();
        }
    }

    /// Sets how a path's enclosed regions are filled.
    pub fn set_fill_rule(&mut self, path: usize, fill_rule: FillRule) {
        if let Some(path) = self.paths.get_mut(path) {
            path.fill_rule = fill_rule;
        }
    }

    /// Moves the shape so its bounding box starts at the origin. Returns
    /// where it started and its size.
    pub(crate) fn refit(&mut self) -> (Vec2, kurbo::Size) {
        let Some(bounds) = self.bounding_box() else {
            return (Vec2::ZERO, kurbo::Size::ZERO);
        };
        let offset = bounds.origin().to_vec2();
        if offset != Vec2::ZERO {
            for anchor in self.anchors_mut() {
                anchor.position -= offset;
            }
            for region in self.regions.iter_mut().flatten() {
                region.seed = [region.seed[0] - offset.x, region.seed[1] - offset.y];
            }
        }
        (offset, bounds.size())
    }

    fn anchors_mut(&mut self) -> impl Iterator<Item = &mut Anchor> {
        self.paths
            .iter_mut()
            .flat_map(|path| &mut path.subpaths)
            .flat_map(|subpath| &mut subpath.anchors)
    }

    fn subpath_mut(&mut self, id: SubpathId) -> Option<&mut Subpath> {
        self.paths.get_mut(id.path)?.subpaths.get_mut(id.subpath)
    }

    fn anchor_mut(&mut self, id: PointId) -> Option<&mut Anchor> {
        self.subpath_mut(id.subpath_id())?.anchors.get_mut(id.index)
    }

    fn remove_empty(&mut self) {
        for path in &mut self.paths {
            path.subpaths.retain(|subpath| !subpath.anchors.is_empty());
        }
        self.paths.retain(|path| !path.subpaths.is_empty());
    }
}

impl ShapePath {
    /// All subpaths as one path.
    pub fn to_bez_path(&self) -> BezPath {
        let mut path = BezPath::new();
        for subpath in &self.subpaths {
            path.extend(subpath.to_bez_path());
        }
        path
    }
}

impl PointId {
    /// The subpath this point is on.
    pub fn subpath_id(self) -> SubpathId {
        SubpathId {
            path: self.path,
            subpath: self.subpath,
        }
    }
}

/// Distances below this are treated as zero, in local pixels.
const EPSILON: f64 = 1e-9;

fn cubic(from: &Anchor, to: &Anchor) -> CubicBez {
    CubicBez::new(
        from.position,
        from.position + from.handle_out,
        to.position + to.handle_in,
        to.position,
    )
}

fn push_segment(path: &mut BezPath, from: &Anchor, to: &Anchor) {
    if from.handle_out == Vec2::ZERO && to.handle_in == Vec2::ZERO {
        path.line_to(to.position);
    } else {
        path.curve_to(
            from.position + from.handle_out,
            to.position + to.handle_in,
            to.position,
        );
    }
}

/// When an open subpath's last point sits on its first, makes them one
/// point, as closing it is about to connect them anyway.
fn merge_coincident_ends(sub: &mut Subpath) {
    if sub.anchors.len() > 1 {
        let (first, last) = (sub.anchors[0], sub.anchors[sub.anchors.len() - 1]);
        if first.position.distance(last.position) < 1e-6 {
            sub.anchors[0].handle_in = last.handle_in;
            sub.anchors[0].mode = Anchor::inferred_mode(last.handle_in, first.handle_out);
            sub.anchors.pop();
        }
    }
}

/// The subpaths of a path, converting quadratic curves to cubic ones.
fn subpaths_of(path: &BezPath) -> Vec<Subpath> {
    let mut subpaths: Vec<Subpath> = Vec::new();
    let mut current: Option<Subpath> = None;
    let mut start = None;
    let finish = |current: &mut Option<Subpath>, subpaths: &mut Vec<Subpath>| {
        if let Some(mut subpath) = current.take() {
            for anchor in &mut subpath.anchors {
                anchor.mode = Anchor::inferred_mode(anchor.handle_in, anchor.handle_out);
            }
            subpaths.push(subpath);
        }
    };
    for element in path.elements() {
        // Drawing after a close-path continues from the subpath's start.
        if !matches!(element, PathEl::MoveTo(_) | PathEl::ClosePath)
            && current.is_none()
            && let Some(start) = start
        {
            current = Some(Subpath {
                anchors: vec![Anchor::corner(start)],
                closed: false,
            });
        }
        match *element {
            PathEl::MoveTo(point) => {
                finish(&mut current, &mut subpaths);
                start = Some(point);
                current = Some(Subpath {
                    anchors: vec![Anchor::corner(point)],
                    closed: false,
                });
            }
            PathEl::LineTo(point) => {
                if let Some(subpath) = &mut current {
                    subpath.anchors.push(Anchor::corner(point));
                }
            }
            PathEl::QuadTo(control, point) => {
                if let Some(subpath) = &mut current
                    && let Some(last) = subpath.anchors.last_mut()
                {
                    let from = last.position;
                    last.handle_out = (control - from) * (2.0 / 3.0);
                    subpath.anchors.push(Anchor {
                        handle_in: (control - point) * (2.0 / 3.0),
                        ..Anchor::corner(point)
                    });
                }
            }
            PathEl::CurveTo(control1, control2, point) => {
                if let Some(subpath) = &mut current
                    && let Some(last) = subpath.anchors.last_mut()
                {
                    last.handle_out = control1 - last.position;
                    subpath.anchors.push(Anchor {
                        handle_in: control2 - point,
                        ..Anchor::corner(point)
                    });
                }
            }
            PathEl::ClosePath => {
                if let Some(subpath) = &mut current {
                    merge_coincident_ends(subpath);
                    subpath.closed = true;
                }
                finish(&mut current, &mut subpaths);
            }
        }
    }
    finish(&mut current, &mut subpaths);
    subpaths
}

/// Removes the `deleted` anchors of `sub`, joining the kept points on either
/// side of each removed run with one curve fitted to the removed segments.
fn heal(sub: &mut Subpath, deleted: &[bool]) {
    let count = sub.anchors.len();
    let kept: Vec<usize> = (0..count).filter(|index| !deleted[*index]).collect();
    if kept.len() == count {
        return;
    }
    if kept.is_empty() {
        sub.anchors.clear();
        return;
    }
    // Consecutive kept points (wrapping around when closed) with deleted
    // points between them get a healed segment.
    let pairs = kept.len() - usize::from(!sub.closed);
    let mut healed: Vec<(usize, usize, CubicBez, bool)> = Vec::new();
    for pair in 0..pairs {
        let from = kept[pair];
        let to = kept[(pair + 1) % kept.len()];
        let gap = (to + count - from) % count;
        if gap <= 1 && kept.len() > 1 {
            continue;
        }
        let chain: Vec<usize> = (0..gap).map(|step| (from + step) % count).collect();
        let straight = chain.iter().all(|index| sub.is_line(*index));
        let samples: Vec<Point> = chain
            .iter()
            .filter_map(|index| sub.segment(*index))
            .enumerate()
            .flat_map(|(position, curve)| {
                let skip_start = usize::from(position > 0);
                (skip_start..=SAMPLES).map(move |step| curve.eval(step as f64 / SAMPLES as f64))
            })
            .collect();
        let curve = fit::fit_through(
            &samples,
            sub.anchors[from].handle_out,
            sub.anchors[to].handle_in,
        );
        healed.push((from, to, curve, straight));
    }
    for (from, to, curve, straight) in healed {
        let (start, end) = if straight {
            (Vec2::ZERO, Vec2::ZERO)
        } else {
            (curve.p1 - curve.p0, curve.p2 - curve.p3)
        };
        sub.anchors[from].handle_out = start;
        sub.anchors[to].handle_in = end;
        for index in [from, to] {
            let anchor = &mut sub.anchors[index];
            if Anchor::inferred_mode(anchor.handle_in, anchor.handle_out) == HandleMode::Independent
            {
                anchor.mode = HandleMode::Independent;
            }
        }
    }
    if !sub.closed {
        // Removed ends simply shorten an open subpath.
        if let (Some(first), Some(last)) = (kept.first(), kept.last()) {
            sub.anchors[*first].handle_in = Vec2::ZERO;
            sub.anchors[*last].handle_out = Vec2::ZERO;
        }
    }
    let mut index = 0;
    sub.anchors.retain(|_| {
        index += 1;
        !deleted[index - 1]
    });
    if sub.anchors.len() < 2 {
        sub.closed = false;
    }
}

/// How many points each removed segment is sampled at when healing.
const SAMPLES: usize = 12;
