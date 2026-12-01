//! Auto layout, child sizing and constraints.

use misketch_core::{LayoutMode, NodeId, NodeKind};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{CreatedLayers, set_properties};
use crate::properties::{AutoLayoutArgs, ConstraintArgs, PaddingInput, Properties, SizingArgs};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Shortcut, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<AutoLayoutAdd>();
    registry.add::<AutoLayoutRemove>();
    registry.add::<AutoLayoutSet>();
    registry.add::<SizingSet>();
    registry.add::<ConstraintsSet>();
}

/// Adds auto layout.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct AutoLayoutAdd {
    /// Frames to give auto layout, or other layers to wrap in a new auto
    /// layout frame. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `horizontal` or `vertical`. Omit to follow how the content is
    /// arranged.
    pub direction: Option<LayoutMode>,
}

impl Command for AutoLayoutAdd {
    type Output = CreatedLayers;
    const ID: &'static str = "auto_layout.add";
    const LABEL: &'static str = "Add auto layout";
    const DESCRIPTION: &'static str = "Turns on auto layout for frames, keeping their content's order, spacing and padding as they look now; other layers are wrapped together in a new auto layout frame that hugs them. Selects and returns the auto layout frames.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("shift-a")];

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let all_frames = layers.iter().all(|id| {
            document
                .node(*id)
                .is_some_and(|node| matches!(node.kind, NodeKind::Frame | NodeKind::Component))
        });
        // Several frames each get auto layout; anything else is wrapped
        // together, as Figma's shift-A does.
        let groups: Vec<Vec<NodeId>> = if all_frames {
            layers.iter().map(|id| vec![*id]).collect()
        } else {
            vec![layers]
        };
        let direction = self
            .direction
            .filter(|direction| *direction != LayoutMode::None);
        let frames: Vec<NodeId> = context.edit(|edit| {
            groups
                .iter()
                .filter_map(|group| {
                    let frame = edit.add_auto_layout(group)?;
                    if let Some(direction) = direction {
                        edit.update(frame, |node| node.layout.mode = direction);
                    }
                    Some(frame)
                })
                .collect()
        });
        if frames.is_empty() {
            return Err(CommandError::failed(
                "Auto layout could not be added. Select a frame, or layers that share a parent.",
            ));
        }
        context.select(frames.iter().copied());
        Ok(CreatedLayers { ids: frames })
    }
}

/// Removes auto layout.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct AutoLayoutRemove {
    /// Frames to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for AutoLayoutRemove {
    type Output = ();
    const ID: &'static str = "auto_layout.remove";
    const LABEL: &'static str = "Remove auto layout";
    const DESCRIPTION: &'static str = "Turns off auto layout for frames; their children keep their current positions and sizes (hug and fill become fixed). Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("alt-shift-a")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        context.edit(|edit| {
            for id in layers {
                edit.remove_auto_layout(id);
            }
        });
        Ok(())
    }
}

/// Changes auto layout settings.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct AutoLayoutSet {
    /// Frames to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The settings to change; omitted ones keep their value.
    #[serde(flatten)]
    pub layout: AutoLayoutArgs,
}

impl Command for AutoLayoutSet {
    type Output = ();
    const ID: &'static str = "auto_layout.set";
    const LABEL: &'static str = "Set auto layout";
    const DESCRIPTION: &'static str = "Sets auto layout direction, gap, padding, alignment and wrapping of frames (setting a direction turns auto layout on). Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        if let Some(PaddingInput::Uniform(value)) = self.layout.padding
            && value < 0.0
        {
            return Err(CommandError::failed(
                "Padding cannot be negative. Use 0 or more pixels.",
            ));
        }
        let properties = Properties {
            layout: Some(self.layout),
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}

/// Changes how layers size themselves.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SizingSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The sizing to change; omitted fields keep their value.
    #[serde(flatten)]
    pub sizing: SizingArgs,
}

impl Command for SizingSet {
    type Output = ();
    const ID: &'static str = "sizing.set";
    const LABEL: &'static str = "Set resizing";
    const DESCRIPTION: &'static str = "Sets whether layers' width and height are fixed, hug their content or fill their auto layout parent, their min and max sizes, and whether they are absolutely positioned inside auto layout. Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            sizing: Some(self.sizing),
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}

/// Sets resizing constraints.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ConstraintsSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The constraints to change; an omitted axis keeps its value.
    #[serde(flatten)]
    pub constraints: ConstraintArgs,
}

impl Command for ConstraintsSet {
    type Output = ();
    const ID: &'static str = "constraints.set";
    const LABEL: &'static str = "Set constraints";
    const DESCRIPTION: &'static str = "Sets how layers move and resize when their parent frame (without auto layout) is resized. Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            constraints: Some(self.constraints),
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}
