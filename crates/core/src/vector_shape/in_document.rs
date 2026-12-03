//! Vector layers in a document: reading their editable view, editing it,
//! and turning other shapes into vector layers.

use std::sync::Arc;

use kurbo::{Affine, Point};

use super::{PointId, VectorShape, VectorTarget};
use crate::{ArcData, Document, Edit, NodeId, NodeKind, derived, shape};

impl Document {
    /// The editable view of vector layer `id`, in its local coordinates;
    /// `None` if the node is not a vector layer. Cached: repeated calls, and
    /// calls right after [`Edit::edit_vector`], do not parse anything.
    pub fn vector_shape(&self, id: NodeId) -> Option<Arc<VectorShape>> {
        derived::geometry(self, id)?.vector.clone()
    }

    /// The editable view of vector layer `id` in page coordinates: where to
    /// draw its points, handles and segments in edit mode.
    pub fn vector_shape_on_page(&self, id: NodeId) -> Option<VectorShape> {
        Some(self.vector_shape(id)?.transformed(self.world_transform(id)))
    }

    /// What of vector layer `id` is under `point` (page coordinates) within
    /// `tolerance` page pixels: see [`VectorShape::pick`]. `selected` are the
    /// points whose handles (and their neighbors') are showing. Picks in the
    /// layer's own coordinates, so nothing is copied; under a non-uniform
    /// scale the tolerance is its average.
    pub fn pick_vector(
        &self,
        id: NodeId,
        point: Point,
        tolerance: f64,
        selected: &[PointId],
    ) -> Option<VectorTarget> {
        let shape = self.vector_shape(id)?;
        let transform = self.world_transform(id);
        let scale = transform.determinant().abs().sqrt();
        if scale <= f64::EPSILON {
            return None;
        }
        shape.pick(transform.inverse() * point, tolerance / scale, selected)
    }
}

impl Edit<'_> {
    /// Edits vector layer `id` through its editable view and returns what
    /// `change` returns; `None` (and nothing happens) if the node is not a
    /// vector layer.
    ///
    /// Afterwards the layer's box fits its geometry again without anything
    /// moving on the page: the path data is shifted so its bounding box
    /// starts at the local origin and the transform makes up for it, so
    /// rotated and flipped layers stay put too. Point ids are unaffected by
    /// that shift. The view written here is cached, so dragging points on
    /// large paths does not parse the path data back.
    pub fn edit_vector<R>(
        &mut self,
        id: NodeId,
        change: impl FnOnce(&mut VectorShape) -> R,
    ) -> Option<R> {
        let before = self.vector_shape(id)?;
        let mut vector = (*before).clone();
        let result = change(&mut vector);
        vector.reconcile_regions(&before);
        let (offset, size) = vector.refit();
        let data = vector.to_data();
        self.update(id, |node| {
            node.transform *= Affine::translate(offset);
            node.size = size;
            node.vector = data;
        });
        derived::seed_vector(self, id, Arc::new(vector));
        Some(result)
    }

    /// Turns a rectangle, ellipse, polygon, star or line into a vector layer
    /// with the same appearance, ready for vector edit mode: its outline
    /// becomes editable paths and its shape properties (corner radii, arc,
    /// points) are reset. Per-side stroke weights become one weight, the
    /// largest. Vector layers are left as they are. Returns whether the node
    /// is now a vector layer.
    pub fn convert_to_vector(&mut self, id: NodeId) -> bool {
        let Some(node) = self.node(id) else {
            return false;
        };
        match node.kind {
            NodeKind::Vector => return true,
            NodeKind::Rectangle
            | NodeKind::Ellipse
            | NodeKind::Polygon
            | NodeKind::Star
            | NodeKind::Line => {}
            _ => return false,
        }
        let data = VectorShape::from_outline(&shape::outline(self, id)).to_data();
        self.update(id, |node| {
            node.kind = NodeKind::Vector;
            node.vector = data;
            node.corner_radii = [0.0; 4];
            node.corner_smoothing = 0.0;
            node.arc = ArcData::default();
            if let Some(sides) = node.stroke.side_weights.take() {
                node.stroke.weight = sides.top.max(sides.right).max(sides.bottom).max(sides.left);
            }
        });
        self.edit_vector(id, |_| ());
        true
    }
}
