//! The graph a vector network's segments form: points join wherever anchors
//! coincide, and segments only meet at points (crossings without a point
//! are not joined, as in Figma). From the graph come the regions (its
//! bounded faces, curves included) and the chains strokes follow.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use kurbo::{BezPath, CubicBez, ParamCurve, ParamCurveArclen, PathEl, Point, Rect, Shape, Vec2};

use super::{PointId, VectorShape};

/// The points and segments of a shape, with every coincident anchor merged
/// into one point and every segment drawn twice kept once.
pub(super) struct Network {
    vertices: Vec<Vertex>,
    edges: Vec<Edge>,
    /// Outgoing half-edges at each vertex, by angle (see [`HalfEdge`]).
    around: Vec<Vec<HalfEdge>>,
}

struct Vertex {
    position: Point,
    /// Every anchor at this point.
    anchors: Vec<PointId>,
}

struct Edge {
    from: usize,
    to: usize,
    curve: CubicBez,
}

/// Edge `index / 2`, traversed forward (even) or backward (odd).
type HalfEdge = usize;

/// One bounded face of the network.
pub(super) struct Face {
    /// The face as a closed path to fill with the even-odd rule: its outer
    /// boundary and the outer boundaries of whatever lies inside it.
    pub outline: BezPath,
    /// The anchors on its boundary, sorted: its identity across edits that
    /// move points.
    pub boundary: Vec<PointId>,
    /// Where its boundary points are, sorted: its identity across edits that
    /// renumber points (deleting a segment, breaking a path).
    pub corners: Vec<(i64, i64)>,
    /// A point inside the face.
    pub seed: Point,
    /// Its area, for preferring the innermost face.
    pub area: f64,
}

/// A run of segments to stroke as one path.
pub(super) struct Chain {
    pub path: BezPath,
    /// Whether each end is a free end (one segment there), which gets the
    /// layer's cap; the end of a chain at a junction gets none.
    pub start_cap: bool,
    pub end_cap: bool,
}

impl Network {
    /// The network of `shape`'s segments.
    pub(super) fn of(shape: &VectorShape) -> Self {
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut by_position: HashMap<(i64, i64), usize> = HashMap::new();
        let mut vertex_of = |position: Point, anchor: PointId, vertices: &mut Vec<Vertex>| {
            let index = *by_position.entry(key(position)).or_insert_with(|| {
                vertices.push(Vertex {
                    position,
                    anchors: Vec::new(),
                });
                vertices.len() - 1
            });
            vertices[index].anchors.push(anchor);
            index
        };
        let mut edges = Vec::new();
        let mut seen: HashMap<[i64; 8], ()> = HashMap::new();
        for (id, anchor) in shape.points() {
            vertex_of(anchor.position, id, &mut vertices);
        }
        for (id, _) in shape.points() {
            let Some(curve) = shape.segment(id) else {
                continue;
            };
            let from = by_position[&key(curve.p0)];
            let to = by_position[&key(curve.p3)];
            let straight = shape
                .subpath(id.subpath_id())
                .is_some_and(|sub| sub.is_line(id.index));
            if from == to && straight {
                continue;
            }
            // The same segment drawn twice (in either direction) is one.
            let forward = [curve.p0, curve.p1, curve.p2, curve.p3];
            let backward = [curve.p3, curve.p2, curve.p1, curve.p0];
            let canonical = if key(curve.p0) <= key(curve.p3) {
                forward
            } else {
                backward
            };
            let identity: [i64; 8] = std::array::from_fn(|index| {
                let point = canonical[index / 2];
                let (x, y) = key(point);
                if index % 2 == 0 { x } else { y }
            });
            if seen.insert(identity, ()).is_some() {
                continue;
            }
            edges.push(Edge { from, to, curve });
        }
        let mut around: Vec<Vec<HalfEdge>> = vec![Vec::new(); vertices.len()];
        for (index, edge) in edges.iter().enumerate() {
            around[edge.from].push(2 * index);
            around[edge.to].push(2 * index + 1);
        }
        let mut network = Self {
            vertices,
            edges,
            around,
        };
        for vertex in 0..network.vertices.len() {
            let mut outgoing = std::mem::take(&mut network.around[vertex]);
            outgoing.sort_by(|a, b| {
                let (a, b) = (network.leaving(*a), network.leaving(*b));
                direction_key(a)
                    .partial_cmp(&direction_key(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            network.around[vertex] = outgoing;
        }
        network
    }

    /// The bounded faces, in a stable order (by boundary).
    pub(super) fn faces(&self) -> Vec<Face> {
        let mut visited = vec![false; self.edges.len() * 2];
        let mut cycles: Vec<Vec<HalfEdge>> = Vec::new();
        for start in 0..self.edges.len() * 2 {
            if visited[start] {
                continue;
            }
            let mut cycle = Vec::new();
            let mut half = start;
            while !visited[half] {
                visited[half] = true;
                cycle.push(half);
                half = self.next(half);
            }
            cycles.push(cycle);
        }
        let component = self.components();
        let mut faces: Vec<Face> = Vec::new();
        let mut face_components: Vec<usize> = Vec::new();
        // The outer boundary of each connected group of segments: a hole in
        // whichever face of another group it lies in.
        let mut outer: Vec<(usize, BezPath)> = Vec::new();
        for cycle in &cycles {
            let path = self.cycle_path(cycle);
            let area = path.area() * BOUNDED_SIGN;
            let group = component[self.origin(cycle[0])];
            if area > AREA_EPSILON {
                faces.push(Face {
                    boundary: self.boundary(cycle),
                    corners: self.corners(cycle),
                    seed: Point::ORIGIN,
                    area,
                    outline: path,
                });
                face_components.push(group);
            } else {
                outer.push((group, path));
            }
        }
        for (group, hole) in outer {
            let Some(probe) = first_point(&hole) else {
                continue;
            };
            let host = faces
                .iter_mut()
                .zip(&face_components)
                .filter(|(face, face_group)| {
                    **face_group != group && contains_even_odd(&face.outline, probe)
                })
                .map(|(face, _)| face)
                .min_by(|a, b| a.area.total_cmp(&b.area));
            if let Some(face) = host {
                face.outline.extend(hole.iter());
            }
        }
        faces.retain_mut(|face| match interior_point(&face.outline) {
            Some(seed) => {
                face.seed = seed;
                true
            }
            None => false,
        });
        faces.sort_by(|a, b| a.boundary.cmp(&b.boundary));
        faces
    }

    /// The chains to stroke and, at junctions of three or more segments,
    /// short corner pieces (two segment ends meeting at the junction) that
    /// give a clean join where the gap between two segments is wider than a
    /// half turn. `reach` is how far from the junction corner pieces extend.
    pub(super) fn strokes(&self, reach: f64) -> (Vec<Chain>, Vec<BezPath>) {
        let degree: Vec<usize> = self.around.iter().map(Vec::len).collect();
        let mut used = vec![false; self.edges.len()];
        let mut chains = Vec::new();
        for first in 0..self.edges.len() {
            if used[first] {
                continue;
            }
            used[first] = true;
            // Grow forward from the edge's end, then backward from its start,
            // through points where exactly two segments meet.
            let mut forward = vec![2 * first];
            let mut closed = false;
            loop {
                let end = self.target(*forward.last().unwrap_or(&(2 * first)));
                if degree[end] != 2 {
                    break;
                }
                let Some(&next) = self.around[end].iter().find(|half| !used[*half / 2]) else {
                    closed = end == self.origin(2 * first);
                    break;
                };
                used[next / 2] = true;
                forward.push(next);
            }
            let mut backward = Vec::new();
            if !closed {
                loop {
                    let start = self.origin(*backward.last().unwrap_or(&(2 * first)));
                    if degree[start] != 2 {
                        break;
                    }
                    let Some(&previous) = self.around[start].iter().find(|half| !used[*half / 2])
                    else {
                        break;
                    };
                    used[previous / 2] = true;
                    // Leaving `start` along `previous`; the chain arrives
                    // along its reverse.
                    backward.push(previous ^ 1);
                }
            }
            backward.reverse();
            backward.extend(forward);
            let halves = backward;
            let mut path = BezPath::new();
            path.move_to(self.vertices[self.origin(halves[0])].position);
            for half in &halves {
                let curve = self.curve(*half);
                path.curve_to(curve.p1, curve.p2, curve.p3);
            }
            if closed {
                path.close_path();
            }
            let start = self.origin(halves[0]);
            let end = self.target(*halves.last().unwrap_or(&halves[0]));
            chains.push(Chain {
                path,
                start_cap: !closed && degree[start] == 1,
                end_cap: !closed && degree[end] == 1,
            });
        }
        let mut corners = Vec::new();
        for (vertex, outgoing) in self.around.iter().enumerate() {
            if outgoing.len() < 3 {
                continue;
            }
            for (position, half) in outgoing.iter().enumerate() {
                let following = outgoing[(position + 1) % outgoing.len()];
                let gap =
                    (angle(self.leaving(following)) - angle(self.leaving(*half))).rem_euclid(TAU);
                if gap <= PI + 1e-6 {
                    continue;
                }
                let (a, b) = (self.piece(*half, reach), self.piece(following, reach));
                let mut corner = BezPath::new();
                corner.move_to(a.p3);
                corner.curve_to(a.p2, a.p1, self.vertices[vertex].position);
                corner.curve_to(b.p1, b.p2, b.p3);
                corners.push(corner);
            }
        }
        (chains, corners)
    }

    /// The connected group of each vertex, as the index of one of its
    /// vertices.
    fn components(&self) -> Vec<usize> {
        let mut parent: Vec<usize> = (0..self.vertices.len()).collect();
        fn root(parent: &mut [usize], mut vertex: usize) -> usize {
            while parent[vertex] != vertex {
                parent[vertex] = parent[parent[vertex]];
                vertex = parent[vertex];
            }
            vertex
        }
        for edge in &self.edges {
            let (a, b) = (root(&mut parent, edge.from), root(&mut parent, edge.to));
            parent[a] = b;
        }
        (0..self.vertices.len())
            .map(|vertex| root(&mut parent, vertex))
            .collect()
    }

    fn origin(&self, half: HalfEdge) -> usize {
        let edge = &self.edges[half / 2];
        if half.is_multiple_of(2) {
            edge.from
        } else {
            edge.to
        }
    }

    fn target(&self, half: HalfEdge) -> usize {
        self.origin(half ^ 1)
    }

    /// The half-edge's curve, oriented from its origin.
    fn curve(&self, half: HalfEdge) -> CubicBez {
        let curve = self.edges[half / 2].curve;
        if half.is_multiple_of(2) {
            curve
        } else {
            CubicBez::new(curve.p3, curve.p2, curve.p1, curve.p0)
        }
    }

    /// The first part of a half-edge, up to about `reach` from its origin.
    fn piece(&self, half: HalfEdge, reach: f64) -> CubicBez {
        let curve = self.curve(half);
        let length = curve.arclen(0.01).max(f64::EPSILON);
        curve.subsegment(0.0..(reach / length).clamp(0.0, 0.5))
    }

    /// Which way the half-edge leaves its origin.
    fn leaving(&self, half: HalfEdge) -> (Vec2, Vec2) {
        let curve = self.curve(half);
        let tangent = [curve.p1, curve.p2, curve.p3]
            .into_iter()
            .map(|point| point - curve.p0)
            .find(|step| step.hypot() > 1e-9)
            .unwrap_or(Vec2::ZERO);
        // Two segments leaving in one direction are told apart by where
        // they head next.
        (tangent, curve.eval(0.25) - curve.p0)
    }

    /// The half-edge after `half` around its face: at its target, turn to
    /// the neighbor just before its reverse in angular order.
    fn next(&self, half: HalfEdge) -> HalfEdge {
        let vertex = self.target(half);
        let outgoing = &self.around[vertex];
        let reverse = half ^ 1;
        let position = outgoing
            .iter()
            .position(|candidate| *candidate == reverse)
            .unwrap_or(0);
        outgoing[(position + outgoing.len() - 1) % outgoing.len()]
    }

    fn cycle_path(&self, cycle: &[HalfEdge]) -> BezPath {
        let mut path = BezPath::new();
        path.move_to(self.vertices[self.origin(cycle[0])].position);
        for half in cycle {
            let curve = self.curve(*half);
            path.curve_to(curve.p1, curve.p2, curve.p3);
        }
        path.close_path();
        path
    }

    fn corners(&self, cycle: &[HalfEdge]) -> Vec<(i64, i64)> {
        let mut corners: Vec<(i64, i64)> = cycle
            .iter()
            .map(|half| key(self.vertices[self.origin(*half)].position))
            .collect();
        corners.sort_unstable();
        corners.dedup();
        corners
    }

    fn boundary(&self, cycle: &[HalfEdge]) -> Vec<PointId> {
        let mut anchors: Vec<PointId> = cycle
            .iter()
            .flat_map(|half| self.vertices[self.origin(*half)].anchors.iter().copied())
            .collect();
        anchors.sort();
        anchors.dedup();
        anchors
    }
}

/// The sign of the area of a bounded face's cycle, as [`Network::next`]
/// traces it; the outer boundary of each group comes out with the other
/// sign.
const BOUNDED_SIGN: f64 = 1.0;

/// Faces smaller than this (in square pixels) are slivers, not regions.
const AREA_EPSILON: f64 = 1e-6;

/// Positions closer than a millionth of a pixel are the same point.
pub(super) fn key(point: Point) -> (i64, i64) {
    (
        (point.x * 1e6).round() as i64,
        (point.y * 1e6).round() as i64,
    )
}

fn angle(direction: (Vec2, Vec2)) -> f64 {
    direction.0.y.atan2(direction.0.x)
}

fn direction_key(direction: (Vec2, Vec2)) -> (f64, f64) {
    let (tangent, ahead) = direction;
    let base = tangent.y.atan2(tangent.x);
    // Within one tangent direction, order by which side the curve bends to.
    let bend = (ahead.y.atan2(ahead.x) - base + PI).rem_euclid(TAU) - PI;
    (round_angle(base), bend)
}

/// Angles equal up to rounding sort as equal, so the curve's bend decides.
fn round_angle(angle: f64) -> f64 {
    (angle * 1e9).round() / 1e9
}

fn first_point(path: &BezPath) -> Option<Point> {
    path.elements().iter().find_map(|element| match element {
        PathEl::MoveTo(point) => Some(*point),
        _ => None,
    })
}

/// Whether `point` is inside `path` under the even-odd rule.
pub(super) fn contains_even_odd(path: &BezPath, point: Point) -> bool {
    path.winding(point) % 2 != 0
}

/// A point well inside `path` (even-odd): the middle of the widest span
/// found on a few horizontal lines across it.
pub(super) fn interior_point(path: &BezPath) -> Option<Point> {
    let bounds: Rect = path.bounding_box();
    if bounds.height() <= 0.0 || bounds.width() <= 0.0 {
        return None;
    }
    let mut lines: Vec<(Point, Point)> = Vec::new();
    let mut start = Point::ORIGIN;
    let mut last = Point::ORIGIN;
    kurbo::flatten(path.iter(), 0.05, |element| match element {
        PathEl::MoveTo(point) => {
            start = point;
            last = point;
        }
        PathEl::LineTo(point) => {
            lines.push((last, point));
            last = point;
        }
        PathEl::ClosePath => {
            lines.push((last, start));
            last = start;
        }
        _ => {}
    });
    let mut best: Option<(f64, Point)> = None;
    for fraction in [0.5, 0.35, 0.65, 0.2, 0.8, 0.43, 0.57, 0.1, 0.9] {
        let y = bounds.y0 + bounds.height() * fraction;
        let mut crossings: Vec<f64> = lines
            .iter()
            .filter(|(a, b)| (a.y <= y) != (b.y <= y))
            .map(|(a, b)| a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x))
            .collect();
        crossings.sort_by(f64::total_cmp);
        for [enter, leave] in crossings.as_chunks::<2>().0 {
            let width = leave - enter;
            if best.is_none_or(|(widest, _)| width > widest) {
                best = Some((width, Point::new((enter + leave) / 2.0, y)));
            }
        }
    }
    best.map(|(_, point)| point)
        .filter(|point| contains_even_odd(path, *point))
}
