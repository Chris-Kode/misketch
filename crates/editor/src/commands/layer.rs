//! Structure of the layer tree: renaming, deleting, duplicating, grouping,
//! visibility, locking, stacking order, reparenting and flipping.

use kurbo::Affine;
use misketch_core::{Node, NodeId, NodeKind};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{CreatedLayer, CreatedLayers, container, update_targets};
use crate::properties::{MaskSetting, new_node};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Shortcut, Targets, geometry};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<LayerRename>();
    registry.add::<LayerDelete>();
    registry.add::<LayerDuplicate>();
    registry.add::<LayerGroup>();
    registry.add::<LayerFrame>();
    registry.add::<LayerUngroup>();
    registry.add::<LayerSetVisible>();
    registry.add::<LayerSetLocked>();
    registry.add::<LayerBringForward>();
    registry.add::<LayerSendBackward>();
    registry.add::<LayerBringToFront>();
    registry.add::<LayerSendToBack>();
    registry.add::<LayerMoveInto>();
    registry.add::<LayerFlipHorizontal>();
    registry.add::<LayerFlipVertical>();
    registry.add::<LayerSetMask>();
    registry.add::<LayerSetClip>();
}

/// Renames layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerRename {
    /// Layers to rename. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The new name. `{n}` is replaced by each layer's position in the
    /// list, from 1, to number several layers at once.
    pub name: String,
}

impl Command for LayerRename {
    type Output = ();
    const ID: &'static str = "layer.rename";
    const LABEL: &'static str = "Rename layer";
    const DESCRIPTION: &'static str = "Renames layers; `{n}` in the name numbers them in order (`Card {n}` gives Card 1, Card 2, …). Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-r")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        context.edit(|edit| {
            for (position, id) in layers.into_iter().enumerate() {
                let name = self.name.replace("{n}", &(position + 1).to_string());
                edit.update(id, |node| node.name = name);
            }
        });
        Ok(())
    }
}

/// Deletes layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerDelete {
    /// Layers to delete, with everything inside them. Omit to use the
    /// selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerDelete {
    type Output = ();
    const ID: &'static str = "layer.delete";
    const LABEL: &'static str = "Delete";
    const DESCRIPTION: &'static str =
        "Deletes layers and everything inside them. Returns nothing. Use page.delete for pages.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("delete"), Shortcut::new("backspace")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        context.edit(|edit| {
            for id in layers {
                edit.remove(id);
            }
        });
        Ok(())
    }
}

/// Duplicates layers in place.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerDuplicate {
    /// Layers to duplicate. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerDuplicate {
    type Output = CreatedLayers;
    const ID: &'static str = "layer.duplicate";
    const LABEL: &'static str = "Duplicate";
    const DESCRIPTION: &'static str = "Duplicates layers (with everything inside them) in place, each just above its original, and selects the copies. Returns the copies' ids in order.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-d")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let layers = context.targets(&self.layers)?;
        let source = context.document().clone();
        let layers = geometry::in_document_order(&source, &geometry::topmost(&source, &layers));
        let ids: Vec<NodeId> = context.edit(|edit| {
            layers
                .iter()
                .filter_map(|id| {
                    let parent = edit.parent(*id)?;
                    let index = edit.index_in_parent(*id)? + 1;
                    edit.copy_from(&source, *id, parent, index)
                })
                .collect()
        });
        context.select(ids.iter().copied());
        Ok(CreatedLayers { ids })
    }
}

/// Wraps the targets in a new container of `kind`, placed where the
/// topmost target was, and selects it.
fn wrap(
    context: &mut Context,
    targets: &Targets,
    wrapper: Node,
) -> Result<CreatedLayer, CommandError> {
    let layers = context.targets(targets)?;
    let document = context.document();
    let layers = geometry::in_document_order(document, &geometry::topmost(document, &layers));
    let top = *layers.last().expect("targets are never empty");
    let parent = document.parent(top).expect("layers have parents");
    let index = document.index_in_parent(top).unwrap_or(usize::MAX) + 1;
    let id = context.edit(|edit| {
        let id = edit.insert(wrapper, parent, index)?;
        for layer in &layers {
            geometry::move_keeping_place(edit, *layer, id, usize::MAX);
        }
        geometry::fit_to_children(edit, id);
        Some(id)
    });
    let id = id.ok_or_else(|| CommandError::failed("The layers could not be wrapped."))?;
    context.select([id]);
    Ok(CreatedLayer { id })
}

/// Groups layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerGroup {
    /// Layers to group. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerGroup {
    type Output = CreatedLayer;
    const ID: &'static str = "layer.group";
    const LABEL: &'static str = "Group selection";
    const DESCRIPTION: &'static str = "Puts layers into a new group (whose box fits them) where the topmost one was, and selects the group. Returns the group's id.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-g")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        wrap(context, &self.layers, new_node(NodeKind::Group))
    }
}

/// Puts layers into a new frame.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerFrame {
    /// Layers to frame. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerFrame {
    type Output = CreatedLayer;
    const ID: &'static str = "layer.frame";
    const LABEL: &'static str = "Frame selection";
    const DESCRIPTION: &'static str = "Puts layers into a new frame without fill, sized to fit them, where the topmost one was, and selects the frame. Returns the frame's id.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-alt-g")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let mut frame = new_node(NodeKind::Frame);
        frame.fills.clear();
        frame.clips_content = false;
        wrap(context, &self.layers, frame)
    }
}

/// Ungroups groups and removes frames, keeping their content.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerUngroup {
    /// Groups, frames or sections to dissolve. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerUngroup {
    type Output = CreatedLayers;
    const ID: &'static str = "layer.ungroup";
    const LABEL: &'static str = "Ungroup";
    const DESCRIPTION: &'static str = "Dissolves groups, frames or sections: their children move to the parent in place, and the containers are deleted. Selects and returns the released layers.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-g")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let containers: Vec<NodeId> = layers
            .into_iter()
            .filter(|id| {
                document
                    .node(*id)
                    .is_some_and(|node| node.kind.is_container() && !node.children().is_empty())
            })
            .collect();
        if containers.is_empty() {
            return Err(CommandError::failed(
                "None of these layers is a group or frame with content. Select a group to ungroup.",
            ));
        }
        let released = context.edit(|edit| {
            let mut released = Vec::new();
            for container in containers {
                let (Some(parent), Some(index)) =
                    (edit.parent(container), edit.index_in_parent(container))
                else {
                    continue;
                };
                let children = edit.children(container).to_vec();
                for (offset, child) in children.iter().enumerate() {
                    geometry::move_keeping_place(edit, *child, parent, index + offset);
                }
                edit.remove(container);
                released.extend(children);
            }
            released
        });
        context.select(released.iter().copied());
        Ok(CreatedLayers { ids: released })
    }
}

/// The new value of a boolean property set on several layers: `value` if
/// given, otherwise the opposite of the first layer's (as Figma toggles a
/// mixed selection).
fn toggled(
    context: &Context,
    layers: &[NodeId],
    value: Option<bool>,
    read: impl Fn(&Node) -> bool,
) -> bool {
    value.unwrap_or_else(|| {
        !layers
            .first()
            .and_then(|id| context.document().node(*id))
            .is_some_and(read)
    })
}

/// Shows or hides layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSetVisible {
    /// Layers to show or hide. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `true` shows, `false` hides. Omit to toggle.
    pub visible: Option<bool>,
}

impl Command for LayerSetVisible {
    type Output = ();
    const ID: &'static str = "layer.set_visible";
    const LABEL: &'static str = "Show/hide";
    const DESCRIPTION: &'static str =
        "Shows or hides layers; without `visible` it toggles. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-h")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let visible = toggled(context, &layers, self.visible, |node| node.visible);
        update_targets(context, &Targets::layers(layers), |node| {
            node.visible = visible
        })?;
        Ok(())
    }
}

/// Locks or unlocks layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSetLocked {
    /// Layers to lock or unlock. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `true` locks, `false` unlocks. Omit to toggle.
    pub locked: Option<bool>,
}

impl Command for LayerSetLocked {
    type Output = ();
    const ID: &'static str = "layer.set_locked";
    const LABEL: &'static str = "Lock/unlock";
    const DESCRIPTION: &'static str = "Locks or unlocks layers (locked layers cannot be selected on the canvas); without `locked` it toggles. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-l")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let locked = toggled(context, &layers, self.locked, |node| node.locked);
        update_targets(context, &Targets::layers(layers), |node| {
            node.locked = locked
        })?;
        Ok(())
    }
}

/// How a reorder command rearranges siblings.
#[derive(Clone, Copy)]
enum Reorder {
    Forward,
    Backward,
    ToFront,
    ToBack,
}

/// Restacks the targets among their siblings, keeping their relative order.
fn restack(context: &mut Context, targets: &Targets, reorder: Reorder) -> Result<(), CommandError> {
    let layers = context.targets(targets)?;
    let document = context.document();
    let mut parents: Vec<NodeId> = layers
        .iter()
        .filter_map(|id| document.parent(*id))
        .collect();
    parents.sort();
    parents.dedup();
    let orders: Vec<(NodeId, Vec<NodeId>)> = parents
        .into_iter()
        .map(|parent| {
            let mut order = document.children(parent).to_vec();
            let moving = |id: &NodeId| layers.contains(id);
            match reorder {
                Reorder::Forward => {
                    for index in (0..order.len().saturating_sub(1)).rev() {
                        if moving(&order[index]) && !moving(&order[index + 1]) {
                            order.swap(index, index + 1);
                        }
                    }
                }
                Reorder::Backward => {
                    for index in 1..order.len() {
                        if moving(&order[index]) && !moving(&order[index - 1]) {
                            order.swap(index - 1, index);
                        }
                    }
                }
                Reorder::ToFront => order.sort_by_key(|id| moving(id)),
                Reorder::ToBack => order.sort_by_key(|id| !moving(id)),
            }
            (parent, order)
        })
        .collect();
    context.edit(|edit| {
        for (parent, order) in orders {
            for (index, id) in order.into_iter().enumerate() {
                edit.move_to(id, parent, index);
            }
        }
    });
    Ok(())
}

/// Moves layers one step up the stack.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerBringForward {
    /// Layers to move. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerBringForward {
    type Output = ();
    const ID: &'static str = "layer.bring_forward";
    const LABEL: &'static str = "Bring forward";
    const DESCRIPTION: &'static str =
        "Moves each layer one step up among its siblings (drawn later, on top). Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-]")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        restack(context, &self.layers, Reorder::Forward)
    }
}

/// Moves layers one step down the stack.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSendBackward {
    /// Layers to move. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerSendBackward {
    type Output = ();
    const ID: &'static str = "layer.send_backward";
    const LABEL: &'static str = "Send backward";
    const DESCRIPTION: &'static str =
        "Moves each layer one step down among its siblings. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-[")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        restack(context, &self.layers, Reorder::Backward)
    }
}

/// Moves layers to the top of the stack.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerBringToFront {
    /// Layers to move. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerBringToFront {
    type Output = ();
    const ID: &'static str = "layer.bring_to_front";
    const LABEL: &'static str = "Bring to front";
    const DESCRIPTION: &'static str =
        "Moves layers above all their siblings, keeping their order. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("]")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        restack(context, &self.layers, Reorder::ToFront)
    }
}

/// Moves layers to the bottom of the stack.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSendToBack {
    /// Layers to move. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerSendToBack {
    type Output = ();
    const ID: &'static str = "layer.send_to_back";
    const LABEL: &'static str = "Send to back";
    const DESCRIPTION: &'static str =
        "Moves layers below all their siblings, keeping their order. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("[")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        restack(context, &self.layers, Reorder::ToBack)
    }
}

/// Moves layers into another container.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayerMoveInto {
    /// Layers to move. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The frame, group, section or page to move them into.
    pub parent: NodeId,
    /// Position among the new parent's children, 0 being the bottom.
    /// Defaults to the top.
    pub index: Option<usize>,
}

impl Command for LayerMoveInto {
    type Output = ();
    const ID: &'static str = "layer.move_into";
    const LABEL: &'static str = "Move into";
    const DESCRIPTION: &'static str = "Moves layers into another frame, group, section or page at a stacking position, keeping where they appear on the canvas (inside auto layout, the parent places them). Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let parent = container(context, Some(self.parent))?;
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        if let Some(inside) = layers
            .iter()
            .find(|id| **id == parent || document.is_ancestor(**id, parent))
        {
            return Err(CommandError::failed(format!(
                "Layer {parent} is inside layer {inside}, so {inside} cannot move into it. Pick a parent outside the layers being moved."
            )));
        }
        let layers = geometry::in_document_order(document, &geometry::topmost(document, &layers));
        let index = self.index.unwrap_or(usize::MAX);
        context.edit(|edit| {
            for (offset, id) in layers.iter().enumerate() {
                geometry::move_keeping_place(edit, *id, parent, index.saturating_add(offset));
            }
        });
        context.select(layers);
        Ok(())
    }
}

/// Mirrors a layer's box onto itself: `scale` is `(-1, 1)` for a
/// horizontal flip and `(1, -1)` for a vertical one.
fn flip(context: &mut Context, targets: &Targets, scale: (f64, f64)) -> Result<(), CommandError> {
    update_targets(context, targets, |node| {
        let (width, height) = (node.size.width, node.size.height);
        let mirror = Affine::new([
            scale.0,
            0.0,
            0.0,
            scale.1,
            if scale.0 < 0.0 { width } else { 0.0 },
            if scale.1 < 0.0 { height } else { 0.0 },
        ]);
        node.transform *= mirror;
    })?;
    Ok(())
}

/// Flips layers horizontally.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerFlipHorizontal {
    /// Layers to flip. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerFlipHorizontal {
    type Output = ();
    const ID: &'static str = "layer.flip_horizontal";
    const LABEL: &'static str = "Flip horizontal";
    const DESCRIPTION: &'static str =
        "Mirrors each layer left to right within its own box. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("shift-h")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        flip(context, &self.layers, (-1.0, 1.0))
    }
}

/// Flips layers vertically.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerFlipVertical {
    /// Layers to flip. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerFlipVertical {
    type Output = ();
    const ID: &'static str = "layer.flip_vertical";
    const LABEL: &'static str = "Flip vertical";
    const DESCRIPTION: &'static str =
        "Mirrors each layer top to bottom within its own box. Returns nothing.";
    const CATEGORY: Category = Category::Arrange;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("shift-v")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        flip(context, &self.layers, (1.0, -1.0))
    }
}

/// Uses layers as masks.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSetMask {
    /// Layers to make masks or plain layers. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// How the layer masks the siblings above it, or `none`. Omit to toggle
    /// an alpha mask.
    pub mask: Option<MaskSetting>,
}

impl Command for LayerSetMask {
    type Output = ();
    const ID: &'static str = "layer.set_mask";
    const LABEL: &'static str = "Use as mask";
    const DESCRIPTION: &'static str = "Makes layers masks for the siblings above them (alpha, vector or luminance), or plain layers again with `none`; without `mask` it toggles an alpha mask. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-alt-m")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let mask = self.mask.unwrap_or_else(|| {
            if toggled(context, &layers, None, |node| node.mask.is_some()) {
                MaskSetting::Alpha
            } else {
                MaskSetting::None
            }
        });
        let properties = crate::Properties {
            mask: Some(mask),
            ..Default::default()
        };
        super::shared::set_properties(context, &Targets::layers(layers), &properties)
    }
}

/// Turns clipping of a container's content on or off.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSetClip {
    /// Frames to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `true` hides content outside the frame's box. Omit to toggle.
    pub clip: Option<bool>,
}

impl Command for LayerSetClip {
    type Output = ();
    const ID: &'static str = "layer.set_clip";
    const LABEL: &'static str = "Clip content";
    const DESCRIPTION: &'static str = "Sets whether frames hide content outside their box; without `clip` it toggles. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let clip = toggled(context, &layers, self.clip, |node| node.clips_content);
        update_targets(context, &Targets::layers(layers), |node| {
            if node.kind.is_container() {
                node.clips_content = clip;
            }
        })?;
        Ok(())
    }
}
