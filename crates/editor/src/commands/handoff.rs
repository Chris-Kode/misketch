//! Developer handoff: ready-for-dev status, annotations and measuring the
//! distance between layers.

use kurbo::Rect;
use misketch_core::prototype::screen_of;
use misketch_core::{
    AnnotatedProperty, Annotation, DevStatus, Document, LayoutMode, Node, NodeId, NodeKind,
    PaintKind,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::shared::update_targets;
use crate::describe::rounded;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<DevStatusSet>();
    registry.add::<DevStatusList>();
    registry.add::<AnnotationAdd>();
    registry.add::<AnnotationSet>();
    registry.add::<AnnotationRemove>();
    registry.add::<AnnotationList>();
    registry.add::<LayerMeasure>();
}

/// Whether layer `id` can carry a ready-for-dev status: a top-level frame,
/// component, component set or section.
fn takes_status(document: &Document, id: NodeId) -> bool {
    document.node(id).is_some_and(|node| {
        matches!(
            node.kind,
            NodeKind::Section | NodeKind::Component | NodeKind::ComponentSet
        ) || screen_of(document, id) == Some(id)
    })
}

/// Marks designs as ready for development.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct DevStatusSet {
    /// Frames, components, component sets or sections. Omit to use the
    /// selection.
    #[serde(default)]
    pub layers: Targets,
    /// `ready_for_dev`, `completed`, or `none` to clear.
    pub status: DevStatus,
}

impl Command for DevStatusSet {
    type Output = ();
    const ID: &'static str = "dev_status.set";
    const LABEL: &'static str = "Set dev status";
    const DESCRIPTION: &'static str = "Marks top-level frames, components, component sets or sections as ready for dev, completed, or neither; other layers are skipped. Returns nothing.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let eligible: Vec<NodeId> = layers
            .into_iter()
            .filter(|id| takes_status(context.document(), *id))
            .collect();
        if eligible.is_empty() {
            return Err(CommandError::failed(
                "A dev status goes on top-level frames, components and sections. Select one of those.",
            ));
        }
        update_targets(context, &Targets(Some(eligible)), |node| {
            node.dev_status = self.status
        })?;
        Ok(())
    }
}

/// A layer with a dev status, as listed by [`DevStatusList`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StatusEntry {
    /// The layer.
    pub id: NodeId,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: NodeKind,
    /// Its status.
    pub status: DevStatus,
}

/// Lists layers by dev status.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct DevStatusList {
    /// The page. Defaults to the current page.
    pub page: Option<NodeId>,
    /// Only this status. Omit for every layer with a status.
    pub status: Option<DevStatus>,
}

impl Command for DevStatusList {
    type Output = Vec<StatusEntry>;
    const ID: &'static str = "dev_status.list";
    const LABEL: &'static str = "Show ready for dev";
    const DESCRIPTION: &'static str = "Lists the layers on a page that have a dev status (or only those with `status`), in layer order. Returns each one's id, name, kind and status.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<StatusEntry>, CommandError> {
        let page = page_argument(context, self.page)?;
        let document = context.document();
        Ok(document
            .descendants(page)
            .filter_map(|id| {
                let node = document.node(id)?;
                let wanted = match self.status {
                    Some(status) => node.dev_status == status,
                    None => node.dev_status != DevStatus::None,
                };
                wanted.then(|| StatusEntry {
                    id,
                    name: node.name.clone(),
                    kind: node.kind,
                    status: node.dev_status,
                })
            })
            .collect())
    }
}

/// `page` if it is a page, else the actor's current page.
fn page_argument(context: &Context, page: Option<NodeId>) -> Result<NodeId, CommandError> {
    let Some(page) = page else {
        return Ok(context.actor().page);
    };
    match context.document().node(page) {
        Some(node) if node.kind == NodeKind::Page => Ok(page),
        _ => Err(CommandError::failed(format!(
            "Layer {page} is not a page. Read page.list for page ids."
        ))),
    }
}

/// Pins a note for developers to layers.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct AnnotationAdd {
    /// Layers to annotate. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The note.
    #[serde(default)]
    pub text: String,
    /// Properties to point out, shown with their current values: `width`,
    /// `height`, `fill`, `stroke`, `stroke_weight`, `corner_radius`,
    /// `opacity`, `effects`, `layout`, `gap`, `padding`, `font_family`,
    /// `font_size`, `font_weight`, `line_height`, `letter_spacing`.
    #[serde(default)]
    pub properties: Vec<AnnotatedProperty>,
}

impl Command for AnnotationAdd {
    type Output = ();
    const ID: &'static str = "annotation.add";
    const LABEL: &'static str = "Add annotation";
    const DESCRIPTION: &'static str = "Pins a note for developers to layers, with optional properties whose current values are shown with it (never drawn or exported). Returns nothing.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        if self.text.trim().is_empty() && self.properties.is_empty() {
            return Err(CommandError::failed(
                "The annotation is empty. Give a `text`, `properties` or both.",
            ));
        }
        let annotation = Annotation {
            text: self.text,
            properties: self.properties,
        };
        update_targets(context, &self.layers, |node| {
            node.annotations.push(annotation.clone())
        })?;
        Ok(())
    }
}

/// Changes an annotation.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct AnnotationSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the annotation in the layer's list, from 0.
    pub index: usize,
    /// The new note. Omit to keep.
    pub text: Option<String>,
    /// The new properties to point out. Omit to keep.
    pub properties: Option<Vec<AnnotatedProperty>>,
}

impl Command for AnnotationSet {
    type Output = ();
    const ID: &'static str = "annotation.set";
    const LABEL: &'static str = "Edit annotation";
    const DESCRIPTION: &'static str = "Replaces the text and/or the pointed-out properties of one annotation of layers, by its position (annotation.list shows it); layers with fewer annotations are skipped. Returns nothing.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| {
            if let Some(annotation) = node.annotations.get_mut(self.index) {
                if let Some(text) = &self.text {
                    annotation.text = text.clone();
                }
                if let Some(properties) = &self.properties {
                    annotation.properties = properties.clone();
                }
            }
        })?;
        Ok(())
    }
}

/// Removes annotations.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct AnnotationRemove {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the annotation to remove, from 0. Omit to remove all of
    /// the layers' annotations.
    pub index: Option<usize>,
}

impl Command for AnnotationRemove {
    type Output = ();
    const ID: &'static str = "annotation.remove";
    const LABEL: &'static str = "Remove annotation";
    const DESCRIPTION: &'static str =
        "Removes one annotation of layers by position, or all of them. Returns nothing.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| match self.index {
            Some(index) if index < node.annotations.len() => {
                node.annotations.remove(index);
            }
            Some(_) => {}
            None => node.annotations.clear(),
        })?;
        Ok(())
    }
}

/// An annotation with its layer and resolved values, as listed by
/// [`AnnotationList`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AnnotationEntry {
    /// The annotated layer.
    pub layer: NodeId,
    /// Its name.
    pub layer_name: String,
    /// The annotation's position in the layer's list.
    pub index: usize,
    /// The note.
    pub text: String,
    /// Each pointed-out property with its current value; properties the
    /// layer does not have (a font size on a frame) are left out.
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub values: serde_json::Map<String, Value>,
    /// The layer's box `[x, y, width, height]` in page coordinates, for
    /// placing the pin.
    pub bounds: [f64; 4],
}

/// Lists annotations.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct AnnotationList {
    /// Only this layer's annotations.
    pub layer: Option<NodeId>,
    /// Or every annotation on this page. Defaults to the current page.
    pub page: Option<NodeId>,
}

impl Command for AnnotationList {
    type Output = Vec<AnnotationEntry>;
    const ID: &'static str = "annotation.list";
    const LABEL: &'static str = "Show annotations";
    const DESCRIPTION: &'static str = "Lists the annotations of a layer, or of every layer on a page, in layer order. Returns each one's layer, layer name, position, text, the current values of its pointed-out properties, and the layer's page box.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<AnnotationEntry>, CommandError> {
        let layers: Vec<NodeId> = match self.layer {
            Some(layer) => {
                context.targets(&Targets(Some(vec![layer])))?;
                vec![layer]
            }
            None => {
                let page = page_argument(context, self.page)?;
                context.document().descendants(page).collect()
            }
        };
        let document = context.document();
        let mut entries = Vec::new();
        for layer in layers {
            let Some(node) = document
                .node(layer)
                .filter(|node| !node.annotations.is_empty())
            else {
                continue;
            };
            let bounds = document.world_bounds(layer);
            for (index, annotation) in node.annotations.iter().enumerate() {
                let values = annotation
                    .properties
                    .iter()
                    .filter_map(|property| {
                        let name = serde_json::to_value(property)
                            .ok()
                            .and_then(|value| value.as_str().map(str::to_owned))?;
                        let value = property_value(node, *property);
                        (!value.is_null()).then(|| (name, rounded(value)))
                    })
                    .collect();
                entries.push(AnnotationEntry {
                    layer,
                    layer_name: node.name.clone(),
                    index,
                    text: annotation.text.clone(),
                    values,
                    bounds: box_array(bounds),
                });
            }
        }
        Ok(entries)
    }
}

fn box_array(rect: Rect) -> [f64; 4] {
    [rect.x0, rect.y0, rect.width(), rect.height()].map(|value| (value * 100.0).round() / 100.0)
}

/// The current value of `property` on `node`, as JSON.
fn property_value(node: &Node, property: AnnotatedProperty) -> Value {
    let paints = |paints: &[misketch_core::Paint]| {
        Value::Array(
            paints
                .iter()
                .filter(|paint| paint.visible)
                .map(|paint| match &paint.kind {
                    PaintKind::Solid { color } if paint.opacity >= 1.0 => json!(color),
                    _ => json!(paint),
                })
                .collect(),
        )
    };
    let style = &node.text.style;
    let is_text = node.kind == NodeKind::Text;
    match property {
        AnnotatedProperty::Width => json!(node.size.width),
        AnnotatedProperty::Height => json!(node.size.height),
        AnnotatedProperty::Fill => paints(&node.fills),
        AnnotatedProperty::Stroke => paints(&node.strokes),
        AnnotatedProperty::StrokeWeight => json!(node.stroke.weight),
        AnnotatedProperty::CornerRadius => {
            let [a, b, c, d] = node.corner_radii;
            if a == b && b == c && c == d {
                json!(a)
            } else {
                json!(node.corner_radii)
            }
        }
        AnnotatedProperty::Opacity => json!(node.opacity),
        AnnotatedProperty::Effects => json!(node.effects),
        AnnotatedProperty::Layout => json!(node.layout.mode),
        AnnotatedProperty::Gap if node.layout.mode != LayoutMode::None => json!(node.layout.gap),
        AnnotatedProperty::Padding if node.layout.mode != LayoutMode::None => {
            json!(node.layout.padding)
        }
        AnnotatedProperty::FontFamily if is_text => json!(style.font_family),
        AnnotatedProperty::FontSize if is_text => json!(style.font_size),
        AnnotatedProperty::FontWeight if is_text => json!(style.font_weight),
        AnnotatedProperty::LineHeight if is_text => json!(style.line_height),
        AnnotatedProperty::LetterSpacing if is_text => json!(style.letter_spacing),
        _ => Value::Null,
    }
}

/// Measures between two layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerMeasure {
    /// The layer to measure from. Defaults to the first selected layer.
    pub from: Option<NodeId>,
    /// The layer to measure to. Defaults to `from`'s parent, as holding the
    /// measure key over empty space does.
    pub to: Option<NodeId>,
}

/// Distances between two layers, as returned by [`LayerMeasure`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Measurement {
    /// The `from` layer's page box `[x, y, width, height]`.
    pub from: [f64; 4],
    /// The `to` layer's page box.
    pub to: [f64; 4],
    /// `inside` (from is within to), `contains` (to is within from),
    /// `overlapping` or `apart`.
    pub relation: &'static str,
    /// From `from`'s left edge to the nearest vertical edge of `to` to its
    /// left, when there is one; likewise for `right`, `top` and `bottom`.
    /// When `from` contains `to`, measured inward to `to`'s same side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<f64>,
    /// See `left`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<f64>,
    /// See `left`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<f64>,
    /// See `left`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f64>,
    /// The width and height of the area both cover, when they overlap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlap: Option<[f64; 2]>,
}

impl Command for LayerMeasure {
    type Output = Measurement;
    const ID: &'static str = "layer.measure";
    const LABEL: &'static str = "Measure distance";
    const DESCRIPTION: &'static str = "Measures between two layers as holding the measure key does: for each side of `from`, the distance to the nearest edge of `to` beyond it (inside a container, the distances to its edges; apart, the gaps). Returns both page boxes, their relation (inside, contains, overlapping or apart), `left`, `right`, `top` and `bottom` where there is an edge to measure to, and the overlap size.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<Measurement, CommandError> {
        let from = context.targets(&Targets(self.from.map(|id| vec![id])))?[0];
        let document = context.document();
        let to = match self.to {
            Some(to) => {
                context.targets(&Targets(Some(vec![to])))?;
                to
            }
            None => document
                .parent(from)
                .filter(|parent| {
                    document
                        .node(*parent)
                        .is_some_and(|node| node.kind != NodeKind::Page)
                })
                .ok_or_else(|| {
                    CommandError::failed(format!(
                        "Layer {from} is directly on the page, so there is nothing to measure to. Give `to`."
                    ))
                })?,
        };
        let (a, b) = (document.world_bounds(from), document.world_bounds(to));
        let contains = |outer: Rect, inner: Rect| outer.union(inner) == outer;
        let intersection = a.intersect(b);
        let overlaps = intersection.width() > 0.0 && intersection.height() > 0.0;
        let relation = if contains(b, a) {
            "inside"
        } else if contains(a, b) {
            "contains"
        } else if overlaps {
            "overlapping"
        } else {
            "apart"
        };
        if relation == "contains" {
            // Measured inward, from each side of `a` to the same side of `b`.
            let distance = |value: f64| Some((value * 100.0).round() / 100.0);
            return Ok(Measurement {
                from: box_array(a),
                to: box_array(b),
                relation,
                left: distance(b.x0 - a.x0),
                right: distance(a.x1 - b.x1),
                top: distance(b.y0 - a.y0),
                bottom: distance(a.y1 - b.y1),
                overlap: Some([b.width(), b.height()].map(|value| (value * 100.0).round() / 100.0)),
            });
        }
        // The nearest edge of `b` at or beyond each side of `a`.
        let beyond_left = [b.x0, b.x1]
            .into_iter()
            .filter(|x| *x <= a.x0)
            .map(|x| a.x0 - x);
        let beyond_right = [b.x0, b.x1]
            .into_iter()
            .filter(|x| *x >= a.x1)
            .map(|x| x - a.x1);
        let beyond_top = [b.y0, b.y1]
            .into_iter()
            .filter(|y| *y <= a.y0)
            .map(|y| a.y0 - y);
        let beyond_bottom = [b.y0, b.y1]
            .into_iter()
            .filter(|y| *y >= a.y1)
            .map(|y| y - a.y1);
        let nearest = |distances: &mut dyn Iterator<Item = f64>| {
            distances
                .reduce(f64::min)
                .map(|distance| (distance * 100.0).round() / 100.0)
        };
        Ok(Measurement {
            from: box_array(a),
            to: box_array(b),
            relation,
            left: nearest(&mut beyond_left.into_iter()),
            right: nearest(&mut beyond_right.into_iter()),
            top: nearest(&mut beyond_top.into_iter()),
            bottom: nearest(&mut beyond_bottom.into_iter()),
            overlap: overlaps
                .then(|| box_array(intersection))
                .map(|[_, _, w, h]| [w, h]),
        })
    }
}
