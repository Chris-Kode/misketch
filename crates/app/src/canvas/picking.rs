//! Figma's selection rules: which layer a click, a double-click, a
//! cmd-click or a marquee selects, and which container a dragged layer
//! drops into. The document answers what is under a point; this module
//! decides what that means for selection.
//!
//! The rules, as in Figma:
//! - a click selects the outermost layer under the pointer, except that
//!   top-level frames (and sections) let clicks through to their children,
//!   so a top-level frame is selected by its title or by clicking an empty
//!   area inside it;
//! - children of the current selection's parent come first, so once inside
//!   a group a click picks its siblings;
//! - a double-click enters the selected container, picking its child under
//!   the pointer;
//! - a cmd-click selects the deepest layer;
//! - locked layers, and layers inside locked ones, are never picked;
//! - a marquee selects the layers it touches, except that a top-level frame
//!   must be fully enclosed (otherwise its touched children are selected).

use std::collections::HashMap;

use misketch_core::geometry::{Point, Rect};
use misketch_core::{Document, HitPart, NodeId, NodeKind};

/// Answers selection questions about one page as it is now.
pub struct Picker<'a> {
    document: &'a Document,
    page: NodeId,
    selection: &'a [NodeId],
    tolerance: f64,
}

impl<'a> Picker<'a> {
    /// A picker for `page` given the current `selection`. `tolerance` is how
    /// far from a thin stroke a click still hits it, in page pixels.
    pub fn new(
        document: &'a Document,
        page: NodeId,
        selection: &'a [NodeId],
        tolerance: f64,
    ) -> Self {
        Self {
            document,
            page,
            selection,
            tolerance,
        }
    }

    /// The layer a plain click at `point` selects, or `None` on empty canvas.
    pub fn click(&self, point: Point) -> Option<NodeId> {
        let chain = self.chain_at(point)?;
        if let Some(index) = self.sibling_index(&chain) {
            return Some(chain[index]);
        }
        let mut index = 0;
        while index + 1 < chain.len() && self.lets_clicks_through(chain[index]) {
            index += 1;
        }
        Some(chain[index])
    }

    /// The selected layer under `point` that a press should keep selected
    /// (so dragging it moves the whole selection), if any.
    pub fn selected_at(&self, point: Point) -> Option<NodeId> {
        let chain = self.chain_at(point)?;
        chain.into_iter().find(|id| self.selection.contains(id))
    }

    /// The deepest layer under `point` (cmd-click).
    pub fn deepest(&self, point: Point) -> Option<NodeId> {
        self.chain_at(point)?.last().copied()
    }

    /// The child of a selected container under `point`: what a double-click
    /// enters into. `None` if no selected layer under the point has a child
    /// there.
    pub fn enter(&self, point: Point) -> Option<NodeId> {
        let chain = self.chain_at(point)?;
        let selected = chain.iter().position(|id| self.selection.contains(id))?;
        chain.get(selected + 1).copied()
    }

    /// The layers a marquee over `rect` selects.
    pub fn marquee(&self, rect: Rect) -> Vec<NodeId> {
        let touched: HashMap<NodeId, bool> = self
            .document
            .nodes_in_rect(self.page, rect)
            .into_iter()
            .map(|hit| (hit.id, hit.enclosed))
            .collect();
        let mut picked = Vec::new();
        self.collect_marquee(self.page, &touched, &mut picked);
        picked
    }

    /// The container that layers in `moving` would drop into at `point`:
    /// the deepest frame or section under the pointer that is not one of
    /// them (nor inside one of them), or the page.
    pub fn drop_target(&self, point: Point, moving: &[NodeId]) -> NodeId {
        let document = self.document;
        let excluded = |id: NodeId| {
            moving.contains(&id) || moving.iter().any(|layer| document.is_ancestor(*layer, id))
        };
        document
            .hit_test(self.page, point, 0.0)
            .into_iter()
            .map(|hit| hit.id)
            .find(|id| {
                !excluded(*id)
                    && !self.is_locked(*id)
                    && document
                        .node(*id)
                        .is_some_and(|node| accepts_drops(node.kind))
            })
            .unwrap_or(self.page)
    }

    /// Whether `id` is a top-level frame: a frame directly on the page or in
    /// a section. These show a title and let clicks through to their
    /// children.
    pub fn is_top_level_frame(&self, id: NodeId) -> bool {
        let document = self.document;
        let Some(node) = document.node(id) else {
            return false;
        };
        is_frame_like(node.kind)
            && document.parent(id).is_some_and(|parent| {
                parent == self.page
                    || document
                        .node(parent)
                        .is_some_and(|parent| parent.kind == NodeKind::Section)
            })
    }

    /// Whether `id` or any of its ancestors is locked.
    pub fn is_locked(&self, id: NodeId) -> bool {
        std::iter::once(id)
            .chain(self.document.ancestors(id))
            .take_while(|ancestor| *ancestor != self.page)
            .any(|ancestor| self.document.node(ancestor).is_some_and(|node| node.locked))
    }

    /// The layers from the page's child down to the topmost pickable layer
    /// under `point`, or `None` if nothing pickable is there.
    fn chain_at(&self, point: Point) -> Option<Vec<NodeId>> {
        let document = self.document;
        let hit = document
            .hit_test(self.page, point, self.tolerance)
            .into_iter()
            .find(|hit| {
                let between_children = hit.part == HitPart::Box
                    && document.node(hit.id).is_some_and(|node| {
                        matches!(node.kind, NodeKind::Group | NodeKind::Boolean)
                    });
                hit.id != self.page && !between_children && !self.is_locked(hit.id)
            })?;
        let mut chain: Vec<NodeId> = std::iter::once(hit.id)
            .chain(document.ancestors(hit.id))
            .take_while(|id| *id != self.page)
            .collect();
        chain.reverse();
        Some(chain)
    }

    /// The position in `chain` of a sibling of the selection: the member
    /// right below the selection's parent.
    fn sibling_index(&self, chain: &[NodeId]) -> Option<usize> {
        self.selection
            .iter()
            .filter_map(|selected| self.document.parent(*selected))
            .filter(|parent| *parent != self.page)
            .filter_map(|parent| chain.iter().position(|id| *id == parent))
            .max()
            .map(|parent| parent + 1)
            .filter(|index| *index < chain.len())
    }

    fn lets_clicks_through(&self, id: NodeId) -> bool {
        self.document
            .node(id)
            .is_some_and(|node| node.kind == NodeKind::Section)
            || self.is_top_level_frame(id)
    }

    fn collect_marquee(
        &self,
        parent: NodeId,
        touched: &HashMap<NodeId, bool>,
        picked: &mut Vec<NodeId>,
    ) {
        for child in self.document.children(parent) {
            let Some(enclosed) = touched.get(child) else {
                continue;
            };
            if self.is_locked(*child) {
                continue;
            }
            if self.lets_clicks_through(*child) && !enclosed {
                self.collect_marquee(*child, touched, picked);
            } else {
                picked.push(*child);
            }
        }
    }
}

/// Frames and their component kinds: containers with their own box.
fn is_frame_like(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Frame | NodeKind::Component | NodeKind::ComponentSet
    )
}

/// Whether layers can be dropped into a node of this kind by dragging.
fn accepts_drops(kind: NodeKind) -> bool {
    is_frame_like(kind) || kind == NodeKind::Section
}
