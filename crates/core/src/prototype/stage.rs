//! Assembling what a prototype player shows into one document.

use std::collections::HashMap;

use kurbo::{Affine, Point, Size, Vec2};

use super::ScrollPosition;
use crate::{Color, Document, Node, NodeId, NodeKind, Paint, PaintKind};

/// What a player shows at one moment: a screen of `size` filled with
/// `background`, with items drawn on it bottom first.
#[derive(Clone, Debug)]
pub struct Stage<'a> {
    /// The screen's size in pixels.
    pub size: Size,
    /// The color behind everything.
    pub background: Color,
    /// What to draw, bottom first.
    pub items: Vec<StageItem<'a>>,
}

/// One thing drawn on a [`Stage`].
#[derive(Clone, Debug)]
pub enum StageItem<'a> {
    /// A layer (usually a frame) with everything in it.
    Layer {
        /// The document it is in.
        document: &'a Document,
        /// The layer.
        node: NodeId,
        /// Where its top-left corner goes on the screen.
        position: Point,
        /// Its opacity on top of its own, 0 to 1.
        opacity: f64,
        /// How far each scrolling frame inside it (by id in `document`) is
        /// scrolled, in pixels. Layers that scroll move by it, fixed layers
        /// stay and are drawn on top, sticky layers stop at the frame's
        /// top-left edge.
        scroll: Option<&'a HashMap<NodeId, Vec2>>,
    },
    /// A color over the whole screen, such as an overlay's dimmed
    /// background.
    Dim {
        /// The color, usually translucent.
        color: Color,
    },
}

/// A [`Stage`] as a document: draw `screen` of `document`. Also maps what
/// is drawn back to where it came from, for hit-testing.
#[derive(Clone, Debug)]
pub struct Staged {
    /// The temporary document.
    pub document: Document,
    /// The screen frame in it.
    pub screen: NodeId,
    page: NodeId,
    origins: HashMap<NodeId, (usize, NodeId)>,
}

impl Staged {
    /// The layers under `point` (screen coordinates), topmost first, as
    /// (index of the stage item, layer id in that item's document). Dims and
    /// the screen itself are not listed.
    pub fn layers_at(&self, point: Point) -> Vec<(usize, NodeId)> {
        self.document
            .hit_test(self.page, point, 0.0)
            .into_iter()
            .filter_map(|hit| self.origins.get(&hit.id).copied())
            .collect()
    }

    /// Where a staged layer came from: (stage item index, layer id in that
    /// item's document).
    pub fn source(&self, staged: NodeId) -> Option<(usize, NodeId)> {
        self.origins.get(&staged).copied()
    }
}

/// Builds the document that draws `stage`.
pub fn stage(stage: &Stage) -> Staged {
    let mut builder = Builder {
        nodes: Vec::new(),
        origins: HashMap::new(),
        next_id: 3,
    };
    let mut root = Node::new(NodeKind::Document);
    root.id = NodeId(0);
    root.children = vec![NodeId(1)];
    let mut page = Node::new(NodeKind::Page);
    page.id = NodeId(1);
    page.children = vec![NodeId(2)];
    let mut screen = Node::new(NodeKind::Frame);
    screen.id = NodeId(2);
    screen.name = "Screen".to_owned();
    screen.size = stage.size;
    screen.clips_content = true;
    screen.fills = vec![solid(stage.background)];
    let mut library = None;
    for (index, item) in stage.items.iter().enumerate() {
        match item {
            StageItem::Layer {
                document,
                node,
                position,
                opacity,
                scroll,
            } => {
                library.get_or_insert_with(|| document.library().clone());
                let copy = builder.copy(document, *node, index, scroll.unwrap_or(&HashMap::new()));
                if let Some(copied) = builder.nodes.iter_mut().find(|node| node.id == copy) {
                    copied.transform = copied.transform.with_translation(position.to_vec2());
                    copied.opacity *= opacity.clamp(0.0, 1.0);
                }
                screen.children.push(copy);
            }
            StageItem::Dim { color } => {
                let id = builder.fresh_id();
                let mut dim = Node::new(NodeKind::Rectangle);
                dim.id = id;
                dim.size = stage.size;
                dim.fills = vec![solid(*color)];
                builder.nodes.push(dim);
                screen.children.push(id);
            }
        }
    }
    let mut nodes = builder.nodes;
    nodes.extend([root, page, screen]);
    let mut document = Document::from_nodes(nodes).expect("the stage has one root and unique ids");
    if let Some(library) = library {
        document.set_library(library);
    }
    Staged {
        document,
        screen: NodeId(2),
        page: NodeId(1),
        origins: builder.origins,
    }
}

fn solid(color: Color) -> Paint {
    Paint {
        kind: PaintKind::Solid { color },
        visible: true,
        opacity: 1.0,
        blend_mode: Default::default(),
    }
}

struct Builder {
    nodes: Vec<Node>,
    origins: HashMap<NodeId, (usize, NodeId)>,
    next_id: u64,
}

impl Builder {
    fn fresh_id(&mut self) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Copies `id` of `document` and everything in it with fresh ids,
    /// applying scroll offsets, and returns the copy's id.
    fn copy(
        &mut self,
        document: &Document,
        id: NodeId,
        item: usize,
        scroll: &HashMap<NodeId, Vec2>,
    ) -> NodeId {
        let copy = self.fresh_id();
        self.origins.insert(copy, (item, id));
        let mut node = document.node(id).cloned().unwrap_or_default();
        node.id = copy;
        let offset = scroll.get(&id).copied().unwrap_or(Vec2::ZERO);
        let mut moving = Vec::new();
        let mut fixed = Vec::new();
        for child in document.children(id).to_vec() {
            let child_copy = self.copy(document, child, item, scroll);
            let Some(child_node) = self
                .nodes
                .iter_mut()
                .rev()
                .find(|node| node.id == child_copy)
            else {
                continue;
            };
            if offset == Vec2::ZERO {
                moving.push(child_copy);
                continue;
            }
            let position = child_node.transform.translation();
            let shifted = match child_node.scroll_position {
                ScrollPosition::Scrolls => position - offset,
                ScrollPosition::Fixed => position,
                ScrollPosition::Sticky => Vec2::new(
                    (position.x - offset.x).max(position.x.min(0.0)),
                    (position.y - offset.y).max(position.y.min(0.0)),
                ),
            };
            child_node.transform = Affine::translate(shifted - position) * child_node.transform;
            if child_node.scroll_position == ScrollPosition::Fixed {
                fixed.push(child_copy);
            } else {
                moving.push(child_copy);
            }
        }
        moving.extend(fixed);
        node.children = moving;
        self.nodes.push(node);
        copy
    }
}
