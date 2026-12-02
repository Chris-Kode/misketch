//! Settling: after an edit, bring every derived value it could have affected
//! up to date (layout sizing rules, text boxes, group bounds, auto layout).

use std::collections::{BTreeMap, BinaryHeap, HashSet};

use kurbo::Affine;

use super::solver::{Solver, fits_children, flows, footprint, same, same_size};
use crate::touch::{Origin, Touch, Touched};
use crate::{
    CrossAlign, Document, Edit, LayoutMode, NodeId, NodeKind, Sizing, TextAlign, TextAutoResize,
    text,
};

/// The kinds of properties a patch changed, as far as layout is concerned.
#[derive(Clone, Copy, Debug, Default)]
struct Fields {
    /// Anything that can change a box or a layout.
    geometry: bool,
    /// `layout_item`.
    item: bool,
    /// `text`.
    text: bool,
    /// `layout` or `kind`: whether and how the node lays out its children.
    container: bool,
    /// Something other than where the node sits: its own box, or what it
    /// holds, may need settling. A move alone only concerns the parent.
    inner: bool,
}

impl Fields {
    fn of(names: &[&str]) -> Self {
        let mut fields = Fields::default();
        for name in names {
            match *name {
                "layout_item" => fields.item = true,
                "text" => fields.text = true,
                "layout" | "kind" | "grid" => fields.container = true,
                "transform" => {
                    fields.geometry = true;
                    continue;
                }
                "size" | "visible" | "stroke" | "strokes" | "grid_cell" => {}
                _ => continue,
            }
            fields.geometry = true;
            fields.inner = true;
        }
        fields
    }
}

/// Which side wins when a text node's `layout_item` sizing and its
/// `auto_resize` mode disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Precedence {
    LayoutItem,
    AutoResize,
}

/// Settles everything that `touches` could have affected, recording the
/// changes in `edit`. Runs after component sync and library resolution (see
/// [`Edit::finish`]), so it sees instances and resolved values as they now
/// are.
pub(crate) fn settle(edit: &mut Edit<'_>, touches: Vec<Touch>) {
    if touches.is_empty() {
        return;
    }
    edit.with_origin(Origin::Settled, |edit| Solver::new(edit).settle(touches));
}

impl Solver<'_, '_> {
    fn settle(&mut self, touches: Vec<Touch>) {
        let mut queue = Queue::default();
        let mut normalize: BTreeMap<NodeId, Precedence> = BTreeMap::new();
        // Nodes whose own sizing or layout the edit changed.
        let mut explicit: HashSet<NodeId> = HashSet::new();
        // A node's `layout_item` wins over its text's auto-resize mode when
        // any operation in the edit changed it.
        let note = |normalize: &mut BTreeMap<NodeId, Precedence>, id, item_changed: bool| {
            let entry = normalize.entry(id).or_insert(Precedence::AutoResize);
            if item_changed {
                *entry = Precedence::LayoutItem;
            }
        };
        for touch in touches {
            match touch.what {
                Touched::Placed { id, old_parent } => {
                    note(&mut normalize, id, false);
                    queue.push(self.edit, id);
                    queue.push_parent(self.edit, id);
                    if let Some(old_parent) = old_parent {
                        queue.push(self.edit, old_parent);
                    }
                }
                Touched::Removed { parent } => {
                    if let Some(parent) = parent {
                        queue.push(self.edit, parent);
                    }
                }
                Touched::Patched { id, fields } => {
                    let fields = Fields::of(&fields);
                    if !fields.geometry {
                        continue;
                    }
                    if fields.item || fields.text || fields.container {
                        note(&mut normalize, id, fields.item);
                    }
                    if fields.item || fields.container {
                        explicit.insert(id);
                        for child in self.edit.children(id) {
                            note(&mut normalize, *child, false);
                        }
                    }
                    if fields.inner {
                        queue.push(self.edit, id);
                    }
                    queue.push_parent(self.edit, id);
                }
            }
        }
        for (id, precedence) in &normalize {
            self.normalize(*id, *precedence);
        }
        for id in normalize.keys() {
            self.resolve_fill_in_hug(*id, &explicit);
        }
        while let Some(id) = queue.pop() {
            self.settle_node(id, &mut queue);
        }
    }

    /// Brings one node's derived box or layout up to date, and queues its
    /// parent when the result can affect it. Children are always settled
    /// before their parents.
    fn settle_node(&mut self, id: NodeId, queue: &mut Queue) {
        let Some(node) = self.node(id) else { return };
        let (kind, old_size, old_transform) = (node.kind, node.size, node.transform);
        if fits_children(kind) {
            if node.children().is_empty() {
                let parent = self.edit.parent(id);
                self.edit.remove_unchecked(id);
                if let Some(parent) = parent {
                    queue.push(self.edit, parent);
                }
                return;
            }
            self.fit_to_children(id);
        } else if kind == NodeKind::Text {
            if self.in_flow(id) {
                queue.push_parent(self.edit, id);
                return;
            }
            self.fit_text(id);
        } else if flows(node) {
            let hugs =
                node.layout_item.width == Sizing::Hug || node.layout_item.height == Sizing::Hug;
            if self.in_flow(id) && (hugs || self.parent_aligns_baselines(id)) {
                // The parent decides this container's size from its content,
                // so it lays out both, in one pass.
                self.pending.insert(id);
                queue.push_parent(self.edit, id);
                return;
            }
            let extent = Self::own_extent(node);
            self.measured.clear();
            self.lay_out(id, extent);
        } else {
            return;
        }
        let Some(node) = self.node(id) else { return };
        if !same_size(node.size, old_size) || node.transform != old_transform {
            queue.push_parent(self.edit, id);
        }
    }

    fn parent_aligns_baselines(&self, id: NodeId) -> bool {
        self.edit
            .parent(id)
            .and_then(|parent| self.node(parent))
            .is_some_and(|parent| {
                parent.layout.mode == LayoutMode::Horizontal
                    && parent.layout.cross_align == CrossAlign::Baseline
            })
    }

    /// Makes a group's (or boolean node's) box the bounds of its children
    /// without moving them on the page.
    fn fit_to_children(&mut self, id: NodeId) {
        let Some(node) = self.node(id) else { return };
        let bounds = node
            .children()
            .iter()
            .filter_map(|child| self.node(*child))
            .map(footprint)
            .reduce(|union, rect| union.union(rect));
        let Some(bounds) = bounds else { return };
        let shift = bounds.origin().to_vec2();
        if same(shift.x, 0.0) && same(shift.y, 0.0) && same_size(bounds.size(), node.size) {
            return;
        }
        let transform = node.transform * Affine::translate(shift);
        let children = node.children().to_vec();
        self.set_box(id, bounds.size(), transform);
        for child in children {
            let Some(child_node) = self.node(child) else {
                continue;
            };
            let moved = Affine::translate(-shift) * child_node.transform;
            let size = child_node.size;
            self.set_box(child, size, moved);
        }
    }

    /// Fits a text box to its characters according to its auto-resize mode,
    /// keeping the edge (or center) its horizontal alignment names in place.
    fn fit_text(&mut self, id: NodeId) {
        let Some(node) = self.node(id) else { return };
        let fitted = text::fitted_size(&node.text, node.size);
        if same_size(fitted, node.size) {
            return;
        }
        let growth = node.size.width - fitted.width;
        let shift = match node.text.align {
            TextAlign::Center => growth / 2.0,
            TextAlign::Right => growth,
            TextAlign::Left | TextAlign::Justified => 0.0,
        };
        let transform = node.transform * Affine::translate((shift, 0.0));
        self.set_box(id, fitted, transform);
    }

    /// Resolves a child that fills its auto layout parent along an axis on
    /// which the parent hugs its content (the primary axis, or the cross
    /// axis when every child fills it), as Figma does: when the edit changed
    /// the parent's sizing or layout, the child becomes fixed on that axis;
    /// otherwise the parent does, keeping its current size.
    fn resolve_fill_in_hug(&mut self, id: NodeId, explicit: &HashSet<NodeId>) {
        let Some(node) = self.node(id) else { return };
        let Some(parent_id) = self.edit.parent(id) else {
            return;
        };
        let Some(parent) = self.node(parent_id).filter(|parent| flows(parent)) else {
            return;
        };
        // A grid sizes fill tracks to their content when it hugs.
        if node.layout_item.absolute || parent.layout.mode == LayoutMode::Grid {
            return;
        }
        let primary = usize::from(parent.layout.mode == LayoutMode::Vertical);
        let sizing = |item: crate::LayoutItem, axis: usize| {
            if axis == 0 { item.width } else { item.height }
        };
        let conflicts: Vec<usize> = [0, 1]
            .into_iter()
            .filter(|axis| {
                sizing(node.layout_item, *axis) == Sizing::Fill
                    && sizing(parent.layout_item, *axis) == Sizing::Hug
                    && (*axis == primary
                        || parent.children().iter().all(|child| {
                            self.node(*child).is_none_or(|child| {
                                !child.visible
                                    || child.layout_item.absolute
                                    || sizing(child.layout_item, *axis) == Sizing::Fill
                            })
                        }))
            })
            .collect();
        if conflicts.is_empty() {
            return;
        }
        let target = if explicit.contains(&parent_id) {
            id
        } else {
            parent_id
        };
        self.edit.update(target, |node| {
            for axis in &conflicts {
                if *axis == 0 {
                    node.layout_item.width = Sizing::Fixed;
                } else {
                    node.layout_item.height = Sizing::Fixed;
                }
            }
        });
    }

    /// Repairs a node's sizing settings so they make sense where it is: fill
    /// only inside auto layout, hug only for auto layout containers and text,
    /// groups always fixed, and text sizing in step with its auto-resize mode.
    fn normalize(&mut self, id: NodeId, precedence: Precedence) {
        let Some(node) = self.node(id) else { return };
        if matches!(node.kind, NodeKind::Document | NodeKind::Page) {
            return;
        }
        let parent_flows = self
            .edit
            .parent(id)
            .and_then(|parent| self.node(parent))
            .is_some_and(flows);
        let mut item = node.layout_item;
        let mut auto_resize = node.text.auto_resize;
        let unfill = |sizing: &mut Sizing| {
            if *sizing == Sizing::Fill {
                *sizing = Sizing::Fixed;
            }
        };
        let unhug = |sizing: &mut Sizing| {
            if *sizing == Sizing::Hug {
                *sizing = Sizing::Fixed;
            }
        };
        if !parent_flows {
            unfill(&mut item.width);
            unfill(&mut item.height);
            item.absolute = false;
        }
        if node.kind == NodeKind::Text {
            match precedence {
                Precedence::LayoutItem => {
                    auto_resize = if item.width == Sizing::Hug {
                        item.height = Sizing::Hug;
                        TextAutoResize::WidthAndHeight
                    } else if item.height == Sizing::Hug {
                        TextAutoResize::Height
                    } else {
                        TextAutoResize::Fixed
                    };
                }
                // Filling the parent survives: the mode gives way instead.
                Precedence::AutoResize if item.height == Sizing::Fill => {
                    unhug(&mut item.width);
                    auto_resize = TextAutoResize::Fixed;
                }
                Precedence::AutoResize if item.width == Sizing::Fill => {
                    if auto_resize == TextAutoResize::WidthAndHeight {
                        auto_resize = TextAutoResize::Height;
                    }
                    if auto_resize == TextAutoResize::Height {
                        item.height = Sizing::Hug;
                    } else {
                        unhug(&mut item.height);
                    }
                }
                Precedence::AutoResize => match auto_resize {
                    TextAutoResize::WidthAndHeight => {
                        item.width = Sizing::Hug;
                        item.height = Sizing::Hug;
                    }
                    TextAutoResize::Height => {
                        unhug(&mut item.width);
                        item.height = Sizing::Hug;
                    }
                    TextAutoResize::Fixed => {
                        unhug(&mut item.width);
                        unhug(&mut item.height);
                    }
                },
            }
        } else if fits_children(node.kind) {
            item.width = Sizing::Fixed;
            item.height = Sizing::Fixed;
        } else if !flows(node) {
            unhug(&mut item.width);
            unhug(&mut item.height);
        }
        if item != node.layout_item || auto_resize != node.text.auto_resize {
            self.edit.update(id, |node| {
                node.layout_item = item;
                node.text.auto_resize = auto_resize;
            });
        }
    }
}

/// Nodes waiting to be settled, deepest first so children settle before
/// their parents. A node is settled at most once per edit.
#[derive(Default)]
struct Queue {
    heap: BinaryHeap<(usize, NodeId)>,
    seen: HashSet<NodeId>,
}

impl Queue {
    fn push(&mut self, document: &Document, id: NodeId) {
        if document.contains(id) && self.seen.insert(id) {
            self.heap.push((document.ancestors(id).count(), id));
        }
    }

    fn push_parent(&mut self, document: &Document, id: NodeId) {
        if let Some(parent) = document.parent(id) {
            self.push(document, parent);
        }
    }

    fn pop(&mut self) -> Option<NodeId> {
        self.heap.pop().map(|(_, id)| id)
    }
}
