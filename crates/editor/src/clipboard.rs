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
/// fills, strokes, effects, opacity, blend mode, corners, layout grids and
/// text style, with the styles they follow.
pub(crate) fn style_of(node: &Node) -> NodePatch {
    let is_text = node.kind == NodeKind::Text;
    NodePatch {
        fills: Some(node.fills.clone()),
        fill_style: Some(node.fill_style),
        strokes: Some(node.strokes.clone()),
        stroke_style: Some(node.stroke_style),
        stroke: Some(node.stroke.clone()),
        effects: Some(node.effects.clone()),
        effect_style: Some(node.effect_style),
        opacity: Some(node.opacity),
        blend_mode: Some(node.blend_mode),
        corner_radii: has_corners(node.kind).then_some(node.corner_radii),
        corner_smoothing: has_corners(node.kind).then_some(node.corner_smoothing),
        layout_grids: has_grids(node.kind).then(|| node.layout_grids.clone()),
        grid_style: has_grids(node.kind).then_some(node.grid_style),
        text: is_text.then(|| node.text.clone()),
        text_style: is_text.then_some(node.text_style),
        ..NodePatch::default()
    }
}

/// Applies copied visual properties to `node`, as Figma's paste properties
/// does: each property reaches only layers that can have it. Groups take
/// only opacity, blend mode and effects; lines take no fills; corners reach
/// shapes with corners; layout grids reach frames; text style reaches text
/// layers, whose characters stay.
pub(crate) fn apply_style(style: &NodePatch, node: &mut Node) {
    let mut style = style.clone();
    if let Some(text) = style.text.take()
        && node.kind == NodeKind::Text
    {
        node.text.style = text.style;
        node.text.spans.clear();
        node.text.align = text.align;
        node.text.vertical_align = text.vertical_align;
    } else {
        style.text_style = None;
    }
    if !has_corners(node.kind) {
        style.corner_radii = None;
        style.corner_smoothing = None;
    }
    if !has_grids(node.kind) {
        style.layout_grids = None;
        style.grid_style = None;
    }
    if matches!(node.kind, NodeKind::Group | NodeKind::Line) {
        style.fills = None;
        style.fill_style = None;
    }
    if node.kind == NodeKind::Group {
        style.strokes = None;
        style.stroke_style = None;
        style.stroke = None;
    }
    node.apply(&style);
}

/// Whether layers of `kind` have corner radii.
fn has_corners(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Frame
            | NodeKind::Component
            | NodeKind::Instance
            | NodeKind::Rectangle
            | NodeKind::Polygon
            | NodeKind::Star
            | NodeKind::Section
    )
}

/// Whether layers of `kind` have layout grids.
fn has_grids(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Frame | NodeKind::Component | NodeKind::Instance
    )
}
