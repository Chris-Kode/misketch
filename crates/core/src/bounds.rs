//! Page-space bounding boxes of nodes and selections.

use kurbo::Rect;

use crate::derived::{self, union};
use crate::{Document, NodeId};

impl Document {
    /// The page-space bounding box of everything node `id` draws: its fills
    /// and strokes (with their alignment and weight), its visible
    /// descendants, and its drop shadows (offset, blur and spread) and layer
    /// blurs. Anything a clipping ancestor or a mask hides is cut away.
    ///
    /// Frames, components and instances always include their box, which is
    /// also their export region. For a page, the bounds of everything on it.
    ///
    /// Returns `None` when nothing is drawn: the node does not exist, it or
    /// an ancestor is hidden, it is clipped away entirely, or it has nothing
    /// to draw (an empty group, a shape without paints).
    pub fn render_bounds(&self, id: NodeId) -> Option<Rect> {
        let page = self.page_of(id)?;
        let index = derived::page_index(self, page)?;
        let mut path: Vec<NodeId> = self
            .ancestors(id)
            .take_while(|ancestor| *ancestor != page)
            .collect();
        path.reverse();
        if id != page {
            path.push(id);
        }
        index.locate(path)?.render_bounds()
    }

    /// The tight page-space bounding box of the boxes of `ids` (each node's
    /// `(0, 0)`–`size` box, transformed): the selection box, and the
    /// rectangle to fit when zooming to a selection. Missing nodes, pages
    /// and the root are skipped; `None` if nothing is left.
    pub fn bounds_of(&self, ids: impl IntoIterator<Item = NodeId>) -> Option<Rect> {
        ids.into_iter()
            .filter(|id| self.page_of(*id).is_some_and(|page| page != *id))
            .map(|id| self.world_bounds(id))
            .fold(None, |bounds, next| union(bounds, Some(next)))
    }

    /// The union of [`Document::render_bounds`] over `ids`: everything the
    /// nodes draw, for zoom-to-fit and export areas. `None` if none of them
    /// draws anything.
    pub fn render_bounds_of(&self, ids: impl IntoIterator<Item = NodeId>) -> Option<Rect> {
        ids.into_iter()
            .map(|id| self.render_bounds(id))
            .fold(None, union)
    }
}
