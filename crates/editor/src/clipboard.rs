//! Copied layers and properties: a serializable value the client can also
//! put on the system clipboard.

use std::borrow::Cow;

use kurbo::{Affine, Rect, Vec2};
use misketch_core::{Document, Edit, Node, NodeId, NodeKind, NodePatch};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

use crate::geometry;

/// What an actor copied. Each actor has its own clipboard, so an agent's
/// copy never replaces the person's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Clipboard {
    /// Copied layers, bottom first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<CopiedLayer>,
    /// Copied visual properties, for paste properties.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<Box<NodePatch>>,
}

/// One copied layer and everything below it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CopiedLayer {
    /// The layer it was copied from.
    pub source: NodeId,
    /// The parent it was copied from.
    pub parent: Option<NodeId>,
    /// Every property. A top-level layer's transform is in page
    /// coordinates; its children's are relative to it.
    pub properties: NodePatch,
    /// The layers below it, bottom first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<CopiedLayer>,
}

impl JsonSchema for Clipboard {
    fn schema_name() -> Cow<'static, str> {
        "Clipboard".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "description": "Clipboard content as produced by clipboard.copy, for example read back from the system clipboard."
        })
    }
}

impl Clipboard {
    /// Copies layers (and what is below them) from `document`.
    pub(crate) fn copy_layers(document: &Document, layers: &[NodeId]) -> Vec<CopiedLayer> {
        let layers = geometry::topmost(document, layers);
        geometry::in_document_order(document, &layers)
            .into_iter()
            .filter_map(|id| {
                let mut copied = copy_layer(document, id)?;
                copied.properties.transform = Some(document.world_transform(id));
                Some(copied)
            })
            .collect()
    }

    /// The page-space bounds of the copied layers.
    pub(crate) fn bounds(&self) -> Option<Rect> {
        self.layers
            .iter()
            .map(|layer| {
                let node = layer.node();
                node.transform.transform_rect_bbox(node.local_bounds())
            })
            .reduce(|union, rect| union.union(rect))
    }

    /// Inserts the copied layers under `parent` from `index` on, shifted by
    /// `offset` in page space, and returns the new top-level ids.
    pub(crate) fn paste(
        &self,
        edit: &mut Edit,
        parent: NodeId,
        index: usize,
        offset: Vec2,
    ) -> Vec<NodeId> {
        let to_parent = edit.world_transform(parent).inverse();
        let mut ids = Vec::new();
        for (position, layer) in self.layers.iter().enumerate() {
            let mut node = layer.node();
            node.transform = to_parent * Affine::translate(offset) * node.transform;
            if let Some(id) = insert(edit, layer, node, parent, index.saturating_add(position)) {
                ids.push(id);
            }
        }
        ids
    }
}

impl CopiedLayer {
    fn node(&self) -> Node {
        let mut node = Node::default();
        node.apply(&self.properties);
        node
    }
}

fn copy_layer(document: &Document, id: NodeId) -> Option<CopiedLayer> {
    let node = document.node(id)?;
    if matches!(node.kind, NodeKind::Document | NodeKind::Page) {
        return None;
    }
    Some(CopiedLayer {
        source: id,
        parent: node.parent(),
        properties: Node::default().diff(node),
        children: node
            .children()
            .iter()
            .filter_map(|child| copy_layer(document, *child))
            .collect(),
    })
}

fn insert(
    edit: &mut Edit,
    layer: &CopiedLayer,
    node: Node,
    parent: NodeId,
    index: usize,
) -> Option<NodeId> {
    let id = edit.insert(node, parent, index)?;
    for child in &layer.children {
        insert(edit, child, child.node(), id, usize::MAX);
    }
    Some(id)
}

/// The visual properties of `node` that paste properties carries over:
/// fills, strokes, effects, opacity, blend mode, corners and text style.
pub(crate) fn style_of(node: &Node) -> NodePatch {
    NodePatch {
        fills: Some(node.fills.clone()),
        strokes: Some(node.strokes.clone()),
        stroke: Some(node.stroke.clone()),
        effects: Some(node.effects.clone()),
        opacity: Some(node.opacity),
        blend_mode: Some(node.blend_mode),
        corner_radii: Some(node.corner_radii),
        corner_smoothing: Some(node.corner_smoothing),
        text: (node.kind == NodeKind::Text).then(|| node.text.clone()),
        ..NodePatch::default()
    }
}

/// Applies copied visual properties to `node`. Text style only reaches text
/// layers, and their characters stay.
pub(crate) fn apply_style(style: &NodePatch, node: &mut Node) {
    let mut style = style.clone();
    if let Some(text) = style.text.take()
        && node.kind == NodeKind::Text
    {
        node.text.style = text.style;
        node.text.spans.clear();
        node.text.align = text.align;
        node.text.vertical_align = text.vertical_align;
    }
    node.apply(&style);
}
