//! Boolean groups, flattening, outlining strokes and turning shapes into
//! editable vectors.

use misketch_core::shape::{flatten, outline_stroke};
use misketch_core::{BooleanOp, Node, NodeId, NodeKind, VectorShape};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{CreatedLayer, CreatedLayers, wrap};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Shortcut, Targets, geometry};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<BooleanCreate>();
    registry.add::<BooleanSetOperation>();
    registry.add::<LayerFlatten>();
    registry.add::<StrokeOutline>();
    registry.add::<VectorConvert>();
}

/// Combines layers into a boolean group.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct BooleanCreate {
    /// Layers to combine, two or more. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `union`, `subtract` (everything above the bottom layer is cut out of
    /// it), `intersect` or `exclude`.
    pub operation: BooleanOp,
}

impl Command for BooleanCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "boolean.create";
    const LABEL: &'static str = "Boolean operation";
    const DESCRIPTION: &'static str = "Combines layers into a boolean group (union, subtract, intersect or exclude) that draws the combined shape with the bottom layer's fills, strokes and effects; the layers stay editable inside it. Selects and returns the group.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[
        Shortcut::with("alt-shift-u", r#"{"operation":"union"}"#),
        Shortcut::with("alt-shift-s", r#"{"operation":"subtract"}"#),
        Shortcut::with("alt-shift-i", r#"{"operation":"intersect"}"#),
        Shortcut::with("alt-shift-e", r#"{"operation":"exclude"}"#),
    ];

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let layers = geometry::in_document_order(document, &geometry::topmost(document, &layers));
        let bottom = document.node(layers[0]).expect("targets exist");
        let mut group = Node::new(NodeKind::Boolean);
        group.boolean_op = self.operation;
        group.name = match self.operation {
            BooleanOp::Union => "Union",
            BooleanOp::Subtract => "Subtract",
            BooleanOp::Intersect => "Intersect",
            BooleanOp::Exclude => "Exclude",
        }
        .to_owned();
        group.fills.clone_from(&bottom.fills);
        group.strokes.clone_from(&bottom.strokes);
        group.stroke = bottom.stroke.clone();
        group.effects.clone_from(&bottom.effects);
        let id = wrap(context, &layers, group)?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}

/// Changes a boolean group's operation.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct BooleanSetOperation {
    /// Boolean groups to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `union`, `subtract`, `intersect` or `exclude`.
    pub operation: BooleanOp,
}

impl Command for BooleanSetOperation {
    type Output = ();
    const ID: &'static str = "boolean.set_operation";
    const LABEL: &'static str = "Change boolean operation";
    const DESCRIPTION: &'static str =
        "Changes how boolean groups combine their layers. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let booleans: Vec<NodeId> = layers
            .into_iter()
            .filter(|id| {
                document
                    .node(*id)
                    .is_some_and(|node| node.kind == NodeKind::Boolean)
            })
            .collect();
        if booleans.is_empty() {
            return Err(CommandError::failed(
                "None of these layers is a boolean group. Create one with boolean.create.",
            ));
        }
        context.edit(|edit| {
            for id in booleans {
                edit.update(id, |node| node.boolean_op = self.operation);
            }
        });
        Ok(())
    }
}

/// Flattens layers into one vector.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerFlatten {
    /// Layers to flatten. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerFlatten {
    type Output = CreatedLayer;
    const ID: &'static str = "layer.flatten";
    const LABEL: &'static str = "Flatten";
    const DESCRIPTION: &'static str = "Replaces layers (with everything inside them, boolean groups by their result) with one vector layer drawing the same geometry, styled like the bottom layer. Selects and returns the vector.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-e")];

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let layers = geometry::in_document_order(document, &geometry::topmost(document, &layers));
        let top = *layers.last().expect("targets are never empty");
        let parent = document.parent(top).expect("layers have parents");
        let index = document.index_in_parent(top).unwrap_or(usize::MAX) + 1;
        let to_parent = document.world_transform(parent).inverse();
        let mut shape = VectorShape::default();
        for id in &layers {
            let local = to_parent * document.world_transform(*id);
            let part = VectorShape::from_data(&flatten(document, *id)).transformed(local);
            shape.paths.extend(part.paths);
        }
        let bottom = document.node(layers[0]).expect("targets exist");
        let mut vector = shape.into_node();
        vector.name = bottom.name.clone();
        vector.fills.clone_from(&bottom.fills);
        vector.strokes.clone_from(&bottom.strokes);
        vector.stroke = bottom.stroke.clone();
        vector.effects.clone_from(&bottom.effects);
        vector.opacity = bottom.opacity;
        let id = context
            .edit(|edit| {
                let id = edit.insert(vector, parent, index)?;
                for layer in &layers {
                    edit.remove(*layer);
                }
                Some(id)
            })
            .ok_or_else(|| CommandError::failed("The layers could not be flattened."))?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}

/// Turns strokes into filled shapes.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct StrokeOutline {
    /// Layers whose strokes to outline. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for StrokeOutline {
    type Output = CreatedLayers;
    const ID: &'static str = "stroke.outline";
    const LABEL: &'static str = "Outline stroke";
    const DESCRIPTION: &'static str = "Turns each layer's stroke into a vector layer filled with the stroke's paints, placed just above it; the original keeps its fills but loses its stroke (and is deleted if it had no fills). Selects and returns the new vectors.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-alt-o")];

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let outlines: Vec<(NodeId, Node)> = layers
            .iter()
            .filter_map(|id| {
                let node = document.node(*id)?;
                let data = outline_stroke(document, *id);
                if node.strokes.is_empty() || data.paths.is_empty() {
                    return None;
                }
                let mut vector = VectorShape::from_data(&data)
                    .transformed(node.transform)
                    .into_node();
                vector.name = format!("{} stroke", node.name);
                vector.fills.clone_from(&node.strokes);
                vector.opacity = node.opacity;
                Some((*id, vector))
            })
            .collect();
        if outlines.is_empty() {
            return Err(CommandError::failed(
                "None of these layers has a visible stroke to outline.",
            ));
        }
        let ids: Vec<NodeId> = context.edit(|edit| {
            outlines
                .into_iter()
                .filter_map(|(original, vector)| {
                    let parent = edit.parent(original)?;
                    let index = edit.index_in_parent(original)? + 1;
                    let id = edit.insert(vector, parent, index)?;
                    if edit
                        .node(original)
                        .is_some_and(|node| node.fills.is_empty())
                    {
                        edit.remove(original);
                    } else {
                        edit.update(original, |node| node.strokes.clear());
                    }
                    Some(id)
                })
                .collect()
        });
        context.select(ids.iter().copied());
        Ok(CreatedLayers { ids })
    }
}

/// Converts shapes into editable vectors.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct VectorConvert {
    /// Rectangles, ellipses, polygons, stars or lines to convert. Omit to
    /// use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for VectorConvert {
    type Output = ();
    const ID: &'static str = "vector.convert";
    const LABEL: &'static str = "Convert to vector";
    const DESCRIPTION: &'static str = "Turns rectangles, ellipses, polygons, stars and lines into vector layers with the same look, so their points can be edited with the vector.* commands. Returns nothing.";
    const CATEGORY: Category = Category::Vector;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let converted = context.edit(|edit| {
            layers
                .iter()
                .filter(|id| edit.convert_to_vector(**id))
                .count()
        });
        if converted == 0 {
            return Err(CommandError::failed(
                "None of these layers is a shape that can become a vector.",
            ));
        }
        Ok(())
    }
}
