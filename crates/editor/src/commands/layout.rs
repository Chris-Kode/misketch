//! Auto layout, child sizing and constraints.

use kurbo::Rect;
use misketch_core::{LayoutMode, NodeId, NodeKind, Padding, Sizing};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{CreatedLayers, set_properties};
use crate::properties::{
    AutoLayoutArgs, ConstraintArgs, PaddingInput, Properties, SizingArgs, new_node,
};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Shortcut, Targets, geometry};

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
        let frames = if all_frames {
            layers
        } else {
            vec![wrap_in_frame(context, &layers)?]
        };
        for frame in &frames {
            add_auto_layout(context, *frame, self.direction, !all_frames);
        }
        context.select(frames.iter().copied());
        Ok(CreatedLayers { ids: frames })
    }
}

/// Wraps layers in a new frame without fill that fits them.
fn wrap_in_frame(context: &mut Context, layers: &[NodeId]) -> Result<NodeId, CommandError> {
    let document = context.document();
    let layers = geometry::in_document_order(document, &geometry::topmost(document, layers));
    let top = *layers.last().expect("targets are never empty");
    let parent = document.parent(top).expect("layers have parents");
    let index = document.index_in_parent(top).unwrap_or(usize::MAX) + 1;
    let mut frame = new_node(NodeKind::Frame);
    frame.fills.clear();
    frame.clips_content = false;
    context
        .edit(|edit| {
            let id = edit.insert(frame, parent, index)?;
            for layer in &layers {
                geometry::move_keeping_place(edit, *layer, id, usize::MAX);
            }
            geometry::fit_to_children(edit, id);
            Some(id)
        })
        .ok_or_else(|| CommandError::failed("The layers could not be wrapped in a frame."))
}

/// Turns on auto layout for `frame`, inferring direction, order, gap and
/// padding from how its children are placed now.
fn add_auto_layout(context: &mut Context, frame: NodeId, direction: Option<LayoutMode>, hug: bool) {
    let document = context.document();
    let Some(node) = document.node(frame) else {
        return;
    };
    let size = node.size;
    let children: Vec<(NodeId, Rect)> = node
        .children()
        .iter()
        .filter_map(|child| {
            let child_node = document.node(*child)?;
            Some((
                *child,
                child_node
                    .transform
                    .transform_rect_bbox(child_node.local_bounds()),
            ))
        })
        .collect();
    let direction = direction
        .filter(|direction| *direction != LayoutMode::None)
        .unwrap_or_else(|| guess_direction(&children));
    let horizontal = direction == LayoutMode::Horizontal;
    let start = |rect: &Rect| if horizontal { rect.x0 } else { rect.y0 };
    let end = |rect: &Rect| if horizontal { rect.x1 } else { rect.y1 };
    let mut ordered = children.clone();
    ordered.sort_by(|a, b| start(&a.1).total_cmp(&start(&b.1)));
    let gaps: Vec<f64> = ordered
        .windows(2)
        .map(|pair| start(&pair[1].1) - end(&pair[0].1))
        .collect();
    let gap = if gaps.is_empty() {
        10.0
    } else {
        (gaps.iter().sum::<f64>() / gaps.len() as f64)
            .max(0.0)
            .round()
    };
    let content = children
        .iter()
        .map(|(_, rect)| *rect)
        .reduce(|union, rect| union.union(rect));
    let padding = match content {
        Some(content) if !hug => Padding {
            top: content.y0.max(0.0).round(),
            right: (size.width - content.x1).max(0.0).round(),
            bottom: (size.height - content.y1).max(0.0).round(),
            left: content.x0.max(0.0).round(),
        },
        _ => Padding::default(),
    };
    context.edit(|edit| {
        for (index, (child, _)) in ordered.iter().enumerate() {
            edit.move_to(*child, frame, index);
        }
        edit.update(frame, |node| {
            node.layout.mode = direction;
            node.layout.gap = gap;
            node.layout.padding = padding;
            if hug {
                node.layout_item.width = Sizing::Hug;
                node.layout_item.height = Sizing::Hug;
            }
        });
    });
}

/// The direction children are spread along most.
fn guess_direction(children: &[(NodeId, Rect)]) -> LayoutMode {
    let spread = |center: fn(&Rect) -> f64| {
        let (low, high) = children.iter().fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(low, high), (_, rect)| (low.min(center(rect)), high.max(center(rect))),
        );
        high - low
    };
    if spread(|rect| rect.center().x) > spread(|rect| rect.center().y) {
        LayoutMode::Horizontal
    } else {
        LayoutMode::Vertical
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
    const DESCRIPTION: &'static str = "Turns off auto layout for frames; their children keep their current positions. Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("alt-shift-a")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            layout: Some(AutoLayoutArgs {
                direction: Some(LayoutMode::None),
                ..AutoLayoutArgs::default()
            }),
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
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
