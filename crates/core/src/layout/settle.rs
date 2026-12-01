//! Settling: after an edit, bring every derived value it could have affected
//! up to date (layout sizing rules, text boxes, group bounds, auto layout).

use std::collections::{BTreeMap, BinaryHeap, HashSet};

use kurbo::Affine;

use super::solver::{Solver, fits_children, flows, footprint, same, same_size};
use crate::{
    CrossAlign, Document, Edit, LayoutMode, NodeId, NodeKind, Op, Sizing, TextAlign,
    TextAutoResize, text,
};

/// What one recorded operation touched, as far as layout is concerned.
#[derive(Debug)]
pub(crate) enum Touch {
    /// A node was inserted or moved; `old_parent` is where a moved node was.
    Placed {
        id: NodeId,
        old_parent: Option<NodeId>,
    },
    /// A node was removed from `parent`.
    Removed { parent: Option<NodeId> },
    /// Properties of a node changed.
    Patched { id: NodeId, fields: Fields },
}

impl Touch {
    /// Describes `op`, which has just been applied; `old_parent` is the
    /// parent its node had before.
    pub(crate) fn new(op: &Op, old_parent: Option<NodeId>) -> Self {
        match op {
            Op::Insert { node, .. } => Touch::Placed {
                id: node.id(),
                old_parent: None,
            },
            Op::Move { id, .. } => Touch::Placed {
                id: *id,
                old_parent,
            },
            Op::Remove { .. } => Touch::Removed { parent: old_parent },
            // Library operations change no node; their consequences arrive
            // as `Resolve` operations.
            Op::Style { .. }
            | Op::StyleOrder { .. }
            | Op::Collection { .. }
            | Op::CollectionOrder { .. }
            | Op::Variable { .. } => Touch::Removed { parent: None },
            Op::Patch { id, patch } | Op::Resolve { id, patch } => {
                let mut fields = Fields::default();
                for field in patch.fields() {
                    match field {
                        "layout_item" => fields.item = true,
                        "text" => fields.text = true,
                        "layout" | "kind" => fields.container = true,
                        "transform" | "size" | "visible" | "stroke" | "strokes" => {}
                        _ => continue,
                    }
                    fields.geometry = true;
                }
                Touch::Patched { id: *id, fields }
            }
        }
    }
}

/// The kinds of properties a patch changed.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Fields {
    /// Anything that can change a box or a layout.
    geometry: bool,
    /// `layout_item`.
    item: bool,
    /// `text`.
    text: bool,
    /// `layout` or `kind`: whether and how the node lays out its children.
    container: bool,
}

/// Which side wins when a text node's `layout_item` sizing and its
/// `auto_resize` mode disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Precedence {
    LayoutItem,
    AutoResize,
}

/// Settles everything that `touches` could have affected, recording the
/// changes in `edit`.
pub(crate) fn settle(edit: &mut Edit<'_>, touches: Vec<Touch>) {
    if !touches.is_empty() {
        Solver::new(edit).settle(touches);
    }
}

impl Solver<'_, '_> {
    fn settle(&mut self, touches: Vec<Touch>) {
        let mut queue = Queue::default();
        let mut normalize: BTreeMap<NodeId, Precedence> = BTreeMap::new();
        // A node's `layout_item` wins over its text's auto-resize mode when
        // any operation in the edit changed it.
        let note = |normalize: &mut BTreeMap<NodeId, Precedence>, id, item_changed: bool| {
            let entry = normalize.entry(id).or_insert(Precedence::AutoResize);
            if item_changed {
                *entry = Precedence::LayoutItem;
            }
        };
        for touch in touches {
            match touch {
                Touch::Placed { id, old_parent } => {
                    note(&mut normalize, id, false);
                    queue.push(self.edit, id);
                    queue.push_parent(self.edit, id);
                    if let Some(old_parent) = old_parent {
                        queue.push(self.edit, old_parent);
                    }
                }
                Touch::Removed { parent } => {
                    if let Some(parent) = parent {
                        queue.push(self.edit, parent);
                    }
                }
                Touch::Patched { id, fields } => {
                    if !fields.geometry {
                        continue;
                    }
                    if fields.item || fields.text || fields.container {
                        note(&mut normalize, id, fields.item);
                    }
                    if fields.container {
                        for child in self.edit.children(id) {
                            note(&mut normalize, *child, false);
                        }
                    }
                    queue.push(self.edit, id);
                    queue.push_parent(self.edit, id);
                }
            }
        }
        for (id, precedence) in normalize {
            self.normalize(id, precedence);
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
                self.edit.remove(id);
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
