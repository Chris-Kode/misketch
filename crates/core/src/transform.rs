//! Moving, resizing, rotating, flipping and reparenting layers in page
//! space, whatever their parents' transforms.

use kurbo::{Affine, Point, Vec2};

use crate::lineage::IdSet;
use crate::{Document, Edit, NodeId, NodePatch};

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
        let ids = self.outermost(ids);
        self.transform_all_in_page(&ids, Affine::translate(delta));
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
        let ids = self.outermost(ids);
        self.transform_all_in_page(&ids, rotation);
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
        self.transform_all_in_page(&ids, flip);
    }

    /// Applies `change`, a page-space transform, on top of node `id`'s
    /// placement on the page.
    fn transform_in_page(&mut self, id: NodeId, change: Affine) {
        self.transform_all_in_page(&[id], change);
    }

    /// Applies `change` on top of the placement of each of `ids`, none of
    /// which may be inside another (see [`Edit::outermost`]): moving one then
    /// never moves another's parent, so each parent's page transform is
    /// worked out once however many of its children move.
    fn transform_all_in_page(&mut self, ids: &[NodeId], change: Affine) {
        // A parent's page transform and its inverse; `None` when collapsed.
        type Placement = Option<(Affine, Affine)>;
        let mut parents: Vec<(Option<NodeId>, Placement)> = Vec::new();
        for id in ids {
            let parent = self.parent(*id);
            let placement = match parents.iter().find(|(known, _)| *known == parent) {
                Some((_, placement)) => *placement,
                None => {
                    let world =
                        parent.map_or(Affine::IDENTITY, |parent| self.world_transform(parent));
                    let placement = inverse(world).map(|inverse| (world, inverse));
                    parents.push((parent, placement));
                    placement
                }
            };
            let Some((parent_world, parent_inverse)) = placement else {
                continue;
            };
            let Some(current) = self.node(*id).map(|node| node.transform) else {
                continue;
            };
            // Assigned directly: a drag moves many layers on every frame, and
            // `update` would copy and compare each whole node for one field.
            let moved = parent_inverse * change * parent_world * current;
            let mut patch = NodePatch::default();
            if moved != current {
                patch.transform = Some(moved);
            }
            self.patch(*id, patch);
        }
    }

    /// The layers among `ids` that are not inside another one of them, in
    /// the given order, without duplicates.
    fn outermost(&self, ids: impl IntoIterator<Item = NodeId>) -> Vec<NodeId> {
        let root = self.root();
        // Layers only: pages and the root have no placement to change.
        let ids: Vec<NodeId> = ids
            .into_iter()
            .filter(|id| {
                let mut ancestors = self.ancestors(*id);
                ancestors.next().is_some_and(|parent| parent != root)
            })
            .collect();
        let set: IdSet = ids.iter().copied().collect();
        let mut seen = IdSet::with_capacity_and_hasher(ids.len(), Default::default());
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
