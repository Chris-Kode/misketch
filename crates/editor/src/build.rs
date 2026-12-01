//! Building layer trees from compact descriptions: the bulk `layer.create`
//! command, every single-layer create command and paste all insert through
//! here.

use std::collections::BTreeMap;

use kurbo::Point;
use misketch_core::{
    Edit, ImagePaint, Node, NodeId, NodeKind, Paint, PaintKind, Sizing, StrokeMarker,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::properties::{Properties, new_node};
use crate::{CommandError, geometry};

/// What kind of layer to create.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayerKind {
    /// A container with its own box, fills and clipping; can use auto layout.
    Frame,
    /// A container whose box fits its children.
    Group,
    /// A labeled region for organizing top-level frames.
    Section,
    /// A rectangle.
    Rectangle,
    /// An ellipse, arc or ring.
    Ellipse,
    /// A straight line from the origin along the x axis, `width` long.
    Line,
    /// A line with an arrowhead at its end.
    Arrow,
    /// A regular polygon (`point_count` corners).
    Polygon,
    /// A star (`point_count` points).
    Star,
    /// Free-form paths from `path`.
    Vector,
    /// Text from `characters`.
    Text,
    /// A rectangle filled with the image asset `image`.
    Image,
    /// An export region that draws nothing.
    Slice,
}

impl LayerKind {
    fn node_kind(self) -> NodeKind {
        match self {
            LayerKind::Frame => NodeKind::Frame,
            LayerKind::Group => NodeKind::Group,
            LayerKind::Section => NodeKind::Section,
            LayerKind::Rectangle | LayerKind::Image => NodeKind::Rectangle,
            LayerKind::Ellipse => NodeKind::Ellipse,
            LayerKind::Line | LayerKind::Arrow => NodeKind::Line,
            LayerKind::Polygon => NodeKind::Polygon,
            LayerKind::Star => NodeKind::Star,
            LayerKind::Vector => NodeKind::Vector,
            LayerKind::Text => NodeKind::Text,
            LayerKind::Slice => NodeKind::Slice,
        }
    }

    fn name(self) -> &'static str {
        match self {
            LayerKind::Arrow => "Arrow",
            LayerKind::Image => "Image",
            other => other.node_kind().label(),
        }
    }
}

/// A layer to create, with its properties and children.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerSpec {
    /// What kind of layer to create.
    pub kind: LayerKind,
    /// A handle for this layer in the result's `keys`, so later calls can
    /// refer to it. Not stored in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Image layers only: the asset hash of the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Every other property. `x` and `y` are relative to the parent; omit
    /// them inside auto layout.
    #[serde(flatten)]
    pub properties: Properties,
    /// Layers inside this one, bottom first. Only frames, groups and
    /// sections hold children.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<LayerSpec>,
}

impl LayerSpec {
    /// A spec of the given kind with no properties set.
    pub fn new(kind: LayerKind) -> Self {
        Self {
            kind,
            key: None,
            image: None,
            properties: Properties::default(),
            children: Vec::new(),
        }
    }

    /// The node this spec describes, without children.
    fn node(&self) -> Node {
        let kind = self.kind.node_kind();
        let mut node = new_node(kind);
        node.name = match (&self.properties.characters, self.kind) {
            (Some(characters), LayerKind::Text) => text_name(characters),
            _ => self.kind.name().to_owned(),
        };
        match self.kind {
            LayerKind::Arrow => node.stroke.end_marker = StrokeMarker::LineArrow,
            LayerKind::Image => {
                node.fills = vec![Paint::from(PaintKind::Image(ImagePaint {
                    asset: self.image.clone().unwrap_or_default(),
                    mode: Default::default(),
                    transform: None,
                    scale: 1.0,
                    quarter_turns: 0,
                    filters: Default::default(),
                }))];
            }
            _ => {}
        }
        let properties = &self.properties;
        let auto_layout = properties
            .layout
            .and_then(|layout| layout.direction)
            .is_some_and(|direction| direction != misketch_core::LayoutMode::None);
        if auto_layout {
            // An auto layout container without a given size hugs its
            // content, as when Figma adds auto layout.
            if properties.width.is_none() {
                node.layout_item.width = Sizing::Hug;
            }
            if properties.height.is_none() {
                node.layout_item.height = Sizing::Hug;
            }
        }
        properties.apply(&mut node);
        node
    }

    fn validate(&self, path: &str) -> Result<(), CommandError> {
        let name = self.properties.name.as_deref().unwrap_or(self.kind.name());
        if !self.children.is_empty() && !self.kind.node_kind().is_container() {
            return Err(CommandError::failed(format!(
                "Layer `{name}` at {path} is a {} and cannot hold children. Use a frame or group as the parent.",
                self.kind.name().to_lowercase()
            )));
        }
        if self.kind == LayerKind::Image && self.image.is_none() {
            return Err(CommandError::failed(format!(
                "Image layer `{name}` at {path} has no `image`. Pass the asset hash of an imported image."
            )));
        }
        self.properties.validate()?;
        for (index, child) in self.children.iter().enumerate() {
            child.validate(&format!("{path}.children[{index}]"))?;
        }
        Ok(())
    }
}

/// A text layer's default name, as in Figma: its first line, shortened.
pub(crate) fn text_name(characters: &str) -> String {
    let line = characters.lines().next().unwrap_or_default().trim();
    if line.is_empty() {
        return "Text".to_owned();
    }
    line.chars().take(40).collect()
}

/// The ids of created layers.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Created {
    /// The top-level layers created, in the order given.
    pub ids: Vec<NodeId>,
    /// Each layer's id by its `key`, or by its name when it has no key and
    /// the name is used once.
    pub keys: BTreeMap<String, NodeId>,
}

/// Inserts `specs` under `parent` from `index` on, bottom first. Top-level
/// layers without a position are centered on `fallback_center`, given in
/// the parent's coordinates.
///
/// # Errors
///
/// Fails, before inserting anything, if a spec cannot be built.
pub(crate) fn insert_specs(
    edit: &mut Edit,
    specs: &[LayerSpec],
    parent: NodeId,
    index: usize,
    fallback_center: Option<Point>,
) -> Result<Created, CommandError> {
    for (position, spec) in specs.iter().enumerate() {
        spec.validate(&format!("layers[{position}]"))?;
    }
    let mut builder = Builder {
        edit,
        created: Created::default(),
        named: Vec::new(),
    };
    for (offset, spec) in specs.iter().enumerate() {
        let mut node = spec.node();
        if let Some(center) = fallback_center
            && spec.properties.x.is_none()
            && spec.properties.y.is_none()
        {
            node.set_position(Point::new(
                (center.x - node.size.width / 2.0).round(),
                (center.y - node.size.height / 2.0).round(),
            ));
        }
        let id = builder.insert(spec, node, parent, index.saturating_add(offset))?;
        builder.created.ids.push(id);
    }
    Ok(builder.finish())
}

/// Inserts one spec tree at a time, collecting ids for the result.
struct Builder<'e, 'd> {
    edit: &'e mut Edit<'d>,
    created: Created,
    /// Layers without a key, by name, to offer names used only once.
    named: Vec<(String, NodeId)>,
}

impl Builder<'_, '_> {
    fn insert(
        &mut self,
        spec: &LayerSpec,
        node: Node,
        parent: NodeId,
        index: usize,
    ) -> Result<NodeId, CommandError> {
        let name = node.name.clone();
        let id = self.edit.insert(node, parent, index).ok_or_else(|| {
            CommandError::failed(format!(
                "Layer {parent} no longer exists, so nothing could be created in it. Pick another parent."
            ))
        })?;
        match &spec.key {
            Some(key) => {
                self.created.keys.insert(key.clone(), id);
            }
            None => self.named.push((name, id)),
        }
        for child in &spec.children {
            self.insert(child, child.node(), id, usize::MAX)?;
        }
        if spec.kind == LayerKind::Group {
            geometry::fit_to_children(self.edit, id);
        }
        Ok(id)
    }

    fn finish(mut self) -> Created {
        let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
        for (name, _) in &self.named {
            *uses.entry(name).or_default() += 1;
        }
        for (name, id) in &self.named {
            if uses[name.as_str()] == 1 {
                self.created.keys.entry(name.clone()).or_insert(*id);
            }
        }
        self.created
    }
}
