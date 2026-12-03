//! Vector networks: segments that meet wherever their points coincide, the
//! regions they enclose, and how each region is filled.
//!
//! A shape becomes a network on the first operation that needs one
//! (connecting points, branching, deleting a segment, filling a region);
//! until then it keeps the fill rules and strokes of plain paths, so files
//! from before networks draw exactly as they did.

use kurbo::{BezPath, Point, Rect, Shape};

use super::network::{Network, contains_even_odd, key};
use super::{Anchor, PointId, SubpathId, Vec2, VectorShape};
use crate::shape::{Outline, OutlinePath};
use crate::{FillRule, Paint, RegionFill};

/// One region of a vector layer: an enclosed face of its segments, in the
/// layer's local coordinates. From [`VectorShape::regions`].
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// Identifies the region across edits (fills stay with it while points
    /// move).
    pub id: u32,
    /// The region's area: a closed path to fill with the even-odd rule.
    pub outline: BezPath,
    /// Its bounding box.
    pub bounds: Rect,
    /// Whether it is filled.
    pub filled: bool,
    /// Its own fills; `None` uses the layer's fills.
    pub fills: Option<Vec<Paint>>,
}

impl VectorShape {
    /// Whether the shape is a vector network (see [`crate::VectorData`]).
    pub fn is_network(&self) -> bool {
        self.regions.is_some()
    }

    /// The regions: the faces enclosed by the shape's segments. For a shape
    /// that is not a network yet, these are the regions it would have, filled
    /// where its paths fill today, with the ids it would get.
    pub fn regions(&self) -> Vec<Region> {
        let faces = Network::of(self).faces();
        match &self.regions {
            None => {
                let legacy = self.plain_outline();
                faces
                    .into_iter()
                    .enumerate()
                    .map(|(index, face)| Region {
                        id: index as u32,
                        bounds: face.outline.bounding_box(),
                        filled: legacy.contains(face.seed),
                        fills: None,
                        outline: face.outline,
                    })
                    .collect()
            }
            Some(stored) => {
                let mut next_id = stored.iter().map(|region| region.id + 1).max().unwrap_or(0);
                faces
                    .into_iter()
                    .map(|face| {
                        let fill = stored
                            .iter()
                            .find(|region| contains_even_odd(&face.outline, seed_of(region)));
                        let id = fill.map_or_else(
                            || {
                                next_id += 1;
                                next_id - 1
                            },
                            |fill| fill.id,
                        );
                        Region {
                            id,
                            bounds: face.outline.bounding_box(),
                            filled: fill.is_none_or(|fill| fill.filled),
                            fills: fill.and_then(|fill| fill.fills.clone()),
                            outline: face.outline,
                        }
                    })
                    .collect()
            }
        }
    }

    /// The id of the region under `point` (local coordinates), filled or
    /// not: what the paint bucket acts on.
    pub fn region_at(&self, point: Point) -> Option<u32> {
        self.regions()
            .into_iter()
            .filter(|region| contains_even_odd(&region.outline, point))
            .min_by(|a, b| a.outline.area().abs().total_cmp(&b.outline.area().abs()))
            .map(|region| region.id)
    }

    /// Makes the shape a vector network, filling each region where its
    /// paths filled it, so nothing changes on screen except open paths,
    /// which a network does not fill. Does nothing if it already is one.
    pub fn make_network(&mut self) {
        if self.is_network() {
            return;
        }
        let regions = self
            .regions()
            .into_iter()
            .zip(Network::of(self).faces())
            .map(|(region, face)| RegionFill {
                id: region.id,
                seed: [face.seed.x, face.seed.y],
                filled: region.filled,
                fills: None,
            })
            .collect();
        self.regions = Some(regions);
    }

    /// How region `id` is filled, to change it (the paint bucket). Makes the
    /// shape a network first. `None` if there is no such region.
    pub fn region_fill_mut(&mut self, id: u32) -> Option<&mut RegionFill> {
        self.make_network();
        let regions = self.regions();
        let region = regions.iter().find(|region| region.id == id)?;
        let stored = self.regions.get_or_insert_with(Vec::new);
        if !stored.iter().any(|fill| fill.id == id) {
            let seed = super::network::interior_point(&region.outline)?;
            stored.push(RegionFill {
                id,
                seed: [seed.x, seed.y],
                filled: region.filled,
                fills: region.fills.clone(),
            });
        }
        stored.iter_mut().find(|fill| fill.id == id)
    }

    /// Adds a straight segment between two existing points (which may be
    /// anywhere in the network, not only path ends). Makes the shape a
    /// network. Returns the new segment's subpath; `None` if a point is
    /// missing or both are at the same place.
    pub fn connect(&mut self, a: PointId, b: PointId) -> Option<SubpathId> {
        let (from, to) = (self.anchor(a)?.position, self.anchor(b)?.position);
        if key(from) == key(to) {
            return None;
        }
        self.make_network();
        let subpaths = &mut self.paths.get_mut(a.path)?.subpaths;
        subpaths.push(super::Subpath {
            anchors: vec![Anchor::corner(from), Anchor::corner(to)],
            closed: false,
        });
        Some(SubpathId {
            path: a.path,
            subpath: subpaths.len() - 1,
        })
    }

    /// Starts a new segment at an existing point, ending at `anchor`: a
    /// branch, or the pen continuing from any point of the network. Makes
    /// the shape a network. Returns the new end point, whose subpath the pen
    /// can extend with [`VectorShape::append`].
    pub fn branch(&mut self, from: PointId, anchor: Anchor) -> Option<PointId> {
        let start = self.anchor(from)?.position;
        self.make_network();
        let subpaths = &mut self.paths.get_mut(from.path)?.subpaths;
        subpaths.push(super::Subpath {
            anchors: vec![Anchor::corner(start), anchor],
            closed: false,
        });
        Some(PointId {
            path: from.path,
            subpath: subpaths.len() - 1,
            index: 1,
        })
    }

    /// Removes the segment that starts at `start`, keeping its points: a
    /// closed subpath opens there, an open one splits in two. Makes the
    /// shape a network.
    pub fn delete_segment(&mut self, start: PointId) {
        let Some(sub) = self.subpath(start.subpath_id()) else {
            return;
        };
        if sub.next_index(start.index).is_none() {
            return;
        }
        self.make_network();
        let Some(sub) = self.subpath_mut(start.subpath_id()) else {
            return;
        };
        if sub.closed {
            sub.anchors.rotate_left(start.index + 1);
            sub.closed = false;
            if let Some(first) = sub.anchors.first_mut() {
                first.handle_in = Vec2::ZERO;
            }
            if let Some(last) = sub.anchors.last_mut() {
                last.handle_out = Vec2::ZERO;
            }
            return;
        }
        let mut tail = sub.anchors.split_off(start.index + 1);
        if let Some(last) = sub.anchors.last_mut() {
            last.handle_out = Vec2::ZERO;
        }
        if let Some(first) = tail.first_mut() {
            first.handle_in = Vec2::ZERO;
        }
        self.paths[start.path].subpaths.insert(
            start.subpath + 1,
            super::Subpath {
                anchors: tail,
                closed: false,
            },
        );
    }

    /// After an edit turned `before` into `self`, carries each region's fill
    /// over to the face it became: the face with mostly the same boundary
    /// points, or else the face its seed point is now in. New faces take the
    /// fill of the region they were cut from (closed loops drawn in empty
    /// space are filled). Plain shapes are left alone.
    pub(crate) fn reconcile_regions(&mut self, before: &VectorShape) {
        let Some(regions) = self.regions.take() else {
            return;
        };
        let old_faces = Network::of(before).faces();
        let new_faces = Network::of(self).faces();
        let old_face_of: Vec<Option<usize>> = regions
            .iter()
            .map(|region| {
                old_faces
                    .iter()
                    .position(|face| contains_even_odd(&face.outline, seed_of(region)))
            })
            .collect();
        let mut claimed = vec![false; new_faces.len()];
        let mut kept = Vec::with_capacity(new_faces.len());
        for (region, old_face) in regions.iter().zip(&old_face_of) {
            let by_boundary = old_face.and_then(|old| {
                new_faces
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !claimed[*index])
                    .map(|(index, face)| {
                        let old = &old_faces[old];
                        let score = similarity(&old.boundary, &face.boundary)
                            .max(similarity(&old.corners, &face.corners));
                        (index, score)
                    })
                    .filter(|(_, score)| *score >= 0.5)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(index, _)| index)
            });
            let by_seed = || {
                new_faces
                    .iter()
                    .enumerate()
                    .find(|(index, face)| {
                        !claimed[*index] && contains_even_odd(&face.outline, seed_of(region))
                    })
                    .map(|(index, _)| index)
            };
            if let Some(index) = by_boundary.or_else(by_seed) {
                claimed[index] = true;
                let seed = new_faces[index].seed;
                kept.push(RegionFill {
                    seed: [seed.x, seed.y],
                    ..region.clone()
                });
            }
        }
        let mut next_id = regions
            .iter()
            .map(|region| region.id + 1)
            .max()
            .unwrap_or(0);
        for (index, face) in new_faces.iter().enumerate() {
            if claimed[index] {
                continue;
            }
            let parent = regions.iter().zip(&old_face_of).find(|(_, old)| {
                old.is_some_and(|old| contains_even_odd(&old_faces[old].outline, face.seed))
            });
            kept.push(RegionFill {
                id: next_id,
                seed: [face.seed.x, face.seed.y],
                filled: parent.is_none_or(|(region, _)| region.filled),
                fills: parent.and_then(|(region, _)| region.fills.clone()),
            });
            next_id += 1;
        }
        self.regions = Some(kept);
    }

    /// The filled regions, one outline path per set of fills.
    pub(super) fn network_outline(&self) -> Outline {
        let mut groups: Vec<OutlinePath> = Vec::new();
        for region in self.regions().into_iter().filter(|region| region.filled) {
            match groups.iter_mut().find(|group| group.fills == region.fills) {
                Some(group) => group.path.extend(region.outline.iter()),
                None => groups.push(OutlinePath {
                    path: region.outline,
                    fill_rule: FillRule::EvenOdd,
                    fills: region.fills,
                }),
            }
        }
        Outline { paths: groups }
    }

    /// For a vector network: the chains its stroke follows, each with
    /// whether its start and end get the layer's cap, and the corner pieces
    /// that join segments at junctions. `reach` is how far corner pieces
    /// extend from their junction.
    pub(crate) fn network_strokes(&self, reach: f64) -> (Vec<(BezPath, bool, bool)>, Vec<BezPath>) {
        let (chains, corners) = Network::of(self).strokes(reach);
        let chains = chains
            .into_iter()
            .map(|chain| (chain.path, chain.start_cap, chain.end_cap))
            .collect();
        (chains, corners)
    }

    /// `points` and, in a network, every other anchor at the same places.
    pub(super) fn with_coincident(&self, points: &[PointId]) -> Vec<PointId> {
        if !self.is_network() {
            return points.to_vec();
        }
        let places: std::collections::HashSet<(i64, i64)> = points
            .iter()
            .filter_map(|id| self.anchor(*id))
            .map(|anchor| key(anchor.position))
            .collect();
        let mut all: Vec<PointId> = self
            .points()
            .filter(|(_, anchor)| places.contains(&key(anchor.position)))
            .map(|(id, _)| id)
            .collect();
        all.extend(points.iter().filter(|id| self.anchor(**id).is_none()));
        all
    }

    /// The outline the shape had as plain paths: every path with its fill
    /// rule.
    fn plain_outline(&self) -> Outline {
        Outline {
            paths: self
                .paths
                .iter()
                .map(|path| OutlinePath {
                    path: path.to_bez_path(),
                    fill_rule: path.fill_rule,
                    fills: None,
                })
                .collect(),
        }
    }
}

fn seed_of(region: &RegionFill) -> Point {
    Point::new(region.seed[0], region.seed[1])
}

/// How alike two sorted boundaries are: shared points over all points.
fn similarity<T: Ord>(a: &[T], b: &[T]) -> f64 {
    let (mut i, mut j, mut shared) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let total = a.len() + b.len() - shared;
    if total == 0 {
        0.0
    } else {
        shared as f64 / total as f64
    }
}
