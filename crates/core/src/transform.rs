//! Moving, resizing, rotating, flipping and reparenting layers in page
//! space, whatever their parents' transforms.

use std::collections::HashSet;

use kurbo::{Affine, Point, Size, Vec2};

use crate::{Document, Edit, NodeId, NodeKind, VectorPath};

impl Document {
    /// `point`, given in page coordinates, in the local coordinates of node
    /// `id` (where its box is `(0, 0)`–`size`). Pass the parent's id to get
    /// a position for [`crate::Node::set_position`]. Unchanged if the node
    /// does not exist or is collapsed to zero size by a transform.
    pub fn page_to_local(&self, id: NodeId, point: Point) -> Point {
        inverse(self.world_transform(id)).map_or(point, |inverse| inverse * point)
    }

    /// A page-space displacement (such as a pointer drag) expressed along
    /// node `id`'s own axes and units: for resizing a rotated or scaled
    /// layer by dragging. Unchanged if the node does not exist or is
    /// collapsed.
    pub fn page_vector_to_local(&self, id: NodeId, vector: Vec2) -> Vec2 {
        inverse(self.world_transform(id)).map_or(vector, |inverse| {
            (inverse.with_translation(Vec2::ZERO) * vector.to_point()).to_vec2()
        })
    }
}

impl Edit<'_> {
    /// Moves node `id` so that its local origin (the top-left corner of its
    /// box, rotated with it) lands on `position` in page coordinates.
    pub fn set_page_position(&mut self, id: NodeId, position: Point) {
        let current = self.world_transform(id) * Point::ORIGIN;
        self.transform_in_page(id, Affine::translate(position - current));
    }

    /// Moves every node in `ids` by `delta` in page coordinates, as a drag
    /// does. A node whose ancestor is also in `ids` moves only with that
    /// ancestor. Missing nodes, pages and the root are ignored.
    pub fn move_by(&mut self, ids: impl IntoIterator<Item = NodeId>, delta: Vec2) {
        for id in self.outermost(ids) {
            self.transform_in_page(id, Affine::translate(delta));
        }
    }

    /// Resizes node `id` to `size` (in its own units), keeping the point at
    /// `anchor` in place. `anchor` is a fraction of the box: `(0, 0)` keeps
    /// the top-left corner, `(1, 1)` the bottom-right, `(0.5, 0.5)` the
    /// center. A negative width or height flips the node across the anchor,
    /// as dragging a handle past the opposite edge does. Vector paths scale
    /// with the box; children follow their own constraints when the edit
    /// finishes.
    pub fn resize(&mut self, id: NodeId, size: Size, anchor: Point) {
        let Some(node) = self.node(id) else {
            return;
        };
        let old_size = node.size;
        let new_size = Size::new(size.width.abs(), size.height.abs());
        let mirror = Vec2::new(sign(size.width), sign(size.height));
        let old_anchor = Point::new(anchor.x * old_size.width, anchor.y * old_size.height);
        let flipped_fraction = |fraction: f64, sign: f64| {
            if sign < 0.0 { 1.0 - fraction } else { fraction }
        };
        let new_anchor = Point::new(
            flipped_fraction(anchor.x, mirror.x) * new_size.width,
            flipped_fraction(anchor.y, mirror.y) * new_size.height,
        );
        let refit = Affine::translate(old_anchor.to_vec2())
            * Affine::scale_non_uniform(mirror.x, mirror.y)
            * Affine::translate(-new_anchor.to_vec2());
        let path_scale = Affine::scale_non_uniform(
            ratio(new_size.width, old_size.width),
            ratio(new_size.height, old_size.height),
        );
        self.update(id, |node| {
            node.transform *= refit;
            node.size = new_size;
            if node.kind == NodeKind::Vector {
                for path in &mut node.vector.paths {
                    *path = VectorPath {
                        data: (path_scale * path.to_bez_path()).to_svg(),
                        fill_rule: path.fill_rule,
                    };
                }
            }
        });
    }

    /// Rotates every node in `ids` by `degrees` (positive is
    /// counterclockwise on screen) around `pivot`, in page coordinates. Each
    /// node turns and its position orbits the pivot. Nodes inside another
    /// node of `ids` move only with it.
    pub fn rotate_around(
        &mut self,
        ids: impl IntoIterator<Item = NodeId>,
        degrees: f64,
        pivot: Point,
    ) {
        let rotation = Affine::rotate_about(-degrees.to_radians(), pivot);
        for id in self.outermost(ids) {
            self.transform_in_page(id, rotation);
        }
    }

    /// Mirrors every node in `ids` left to right across the vertical center
    /// line of their combined bounds ([`Document::bounds_of`]), so the
    /// selection stays where it was.
    pub fn flip_horizontal(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        self.flip(ids, Vec2::new(-1.0, 1.0));
    }

    /// Mirrors every node in `ids` top to bottom across the horizontal
    /// center line of their combined bounds, so the selection stays where
    /// it was.
    pub fn flip_vertical(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        self.flip(ids, Vec2::new(1.0, -1.0));
    }

    /// Moves node `id` under `parent` at `index` (as [`Edit::move_to`] does)
    /// and adjusts its transform so it stays exactly where it was on the
    /// page. Does nothing if the move is not possible.
    pub fn reparent(&mut self, id: NodeId, parent: NodeId, index: usize) {
        let world = self.world_transform(id);
        self.move_to(id, parent, index);
        if self.parent(id) != Some(parent) {
            return;
        }
        if let Some(parent_inverse) = inverse(self.world_transform(parent)) {
            self.update(id, |node| node.transform = parent_inverse * world);
        }
    }

    fn flip(&mut self, ids: impl IntoIterator<Item = NodeId>, mirror: Vec2) {
        let ids = self.outermost(ids);
        let Some(bounds) = self.bounds_of(ids.iter().copied()) else {
            return;
        };
        let center = bounds.center().to_vec2();
        let flip = Affine::translate(center)
            * Affine::scale_non_uniform(mirror.x, mirror.y)
            * Affine::translate(-center);
        for id in ids {
            self.transform_in_page(id, flip);
        }
    }

    /// Applies `change`, a page-space transform, on top of node `id`'s
    /// placement on the page.
    fn transform_in_page(&mut self, id: NodeId, change: Affine) {
        let parent_world = self
            .parent(id)
            .map_or(Affine::IDENTITY, |parent| self.world_transform(parent));
        let Some(parent_inverse) = inverse(parent_world) else {
            return;
        };
        let in_parent = parent_inverse * change * parent_world;
        self.update(id, |node| node.transform = in_parent * node.transform);
    }

    /// The layers among `ids` that are not inside another one of them, in
    /// the given order, without duplicates.
    fn outermost(&self, ids: impl IntoIterator<Item = NodeId>) -> Vec<NodeId> {
        let ids: Vec<NodeId> = ids
            .into_iter()
            .filter(|id| self.page_of(*id).is_some_and(|page| page != *id))
            .collect();
        let set: HashSet<NodeId> = ids.iter().copied().collect();
        let mut seen = HashSet::with_capacity(ids.len());
        ids.into_iter()
            .filter(|id| !self.ancestors(*id).any(|ancestor| set.contains(&ancestor)))
            .filter(|id| seen.insert(*id))
            .collect()
    }
}

/// The inverse of `transform`, or `None` if it collapses the plane.
fn inverse(transform: Affine) -> Option<Affine> {
    (transform.determinant().abs() > f64::EPSILON).then(|| transform.inverse())
}

fn sign(value: f64) -> f64 {
    if value < 0.0 { -1.0 } else { 1.0 }
}

/// `new / old`, or 1.0 when the old size is zero and nothing can scale.
fn ratio(new: f64, old: f64) -> f64 {
    if old > 0.0 { new / old } else { 1.0 }
}
