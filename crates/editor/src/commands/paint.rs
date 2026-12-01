//! Fill and stroke paint lists, and stroke settings.

use misketch_core::{ImageFilters, ImagePaint, ImageScaleMode, Node, Paint, PaintKind};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{set_properties, update_targets};
use crate::properties::{PaintInput, Properties, StrokeArgs};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, HostAction, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<FillSet>();
    registry.add::<FillAdd>();
    registry.add::<FillRemove>();
    registry.add::<FillMove>();
    registry.add::<FillSetImage>();
    registry.add::<FillSetVisible>();
    registry.add::<StrokeSet>();
    registry.add::<StrokeAdd>();
    registry.add::<StrokeRemove>();
    registry.add::<StrokeMove>();
    registry.add::<StrokeSetStyle>();
}

/// Which paint list of a layer a command edits.
#[derive(Clone, Copy)]
enum PaintList {
    Fills,
    Strokes,
}

impl PaintList {
    fn of(self, node: &mut Node) -> &mut Vec<Paint> {
        match self {
            PaintList::Fills => &mut node.fills,
            PaintList::Strokes => &mut node.strokes,
        }
    }
}

/// Edits one paint list of every targeted layer.
fn edit_paints(
    context: &mut Context,
    targets: &Targets,
    list: PaintList,
    change: impl Fn(&mut Vec<Paint>),
) -> Result<(), CommandError> {
    update_targets(context, targets, |node| change(list.of(node)))?;
    Ok(())
}

/// Replaces fills.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct FillSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The new fills, bottom first: hex colors such as `"#1F5EFF"` or paint
    /// objects. `[]` removes every fill.
    pub fills: Vec<PaintInput>,
}

impl Command for FillSet {
    type Output = ();
    const ID: &'static str = "fill.set";
    const LABEL: &'static str = "Set fills";
    const DESCRIPTION: &'static str =
        "Replaces the fills of layers (text color for text layers). Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            fills: Some(self.fills),
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}

/// Adds a fill on top.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct FillAdd {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The paint to add on top of the existing fills.
    pub paint: PaintInput,
}

impl Command for FillAdd {
    type Output = ();
    const ID: &'static str = "fill.add";
    const LABEL: &'static str = "Add fill";
    const DESCRIPTION: &'static str =
        "Adds a fill on top of the existing fills of layers. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let paint = self.paint.0;
        edit_paints(context, &self.layers, PaintList::Fills, |fills| {
            fills.push(paint.clone())
        })
    }
}

/// Removes a fill.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct FillRemove {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the fill in the list, 0 being the bottom one. Omit to
    /// remove the top fill.
    pub index: Option<usize>,
}

impl Command for FillRemove {
    type Output = ();
    const ID: &'static str = "fill.remove";
    const LABEL: &'static str = "Remove fill";
    const DESCRIPTION: &'static str = "Removes one fill (by default the top one) from layers; layers without that fill are skipped. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_paints(context, &self.layers, PaintList::Fills, |fills| {
            remove_at(fills, self.index)
        })
    }
}

/// Removes the paint at `index` (the top one if `None`), if there is one.
fn remove_at(paints: &mut Vec<Paint>, index: Option<usize>) {
    let index = index.or_else(|| paints.len().checked_sub(1));
    if let Some(index) = index.filter(|index| *index < paints.len()) {
        paints.remove(index);
    }
}

/// Reorders fills.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct FillMove {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Current position of the fill, 0 being the bottom.
    pub from: usize,
    /// New position of the fill, 0 being the bottom.
    pub to: usize,
}

impl Command for FillMove {
    type Output = ();
    const ID: &'static str = "fill.move";
    const LABEL: &'static str = "Reorder fills";
    const DESCRIPTION: &'static str =
        "Moves one fill to another position in the fill list of layers. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_paints(context, &self.layers, PaintList::Fills, |fills| {
            move_paint(fills, self.from, self.to);
        })
    }
}

/// Moves the paint at `from` to `to`, if there is one at `from`.
fn move_paint(paints: &mut Vec<Paint>, from: usize, to: usize) {
    if from < paints.len() {
        let paint = paints.remove(from);
        paints.insert(to.min(paints.len()), paint);
    }
}

/// Fills layers with an image.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct FillSetImage {
    /// Layers to fill. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The fill to replace, 0 being the bottom (one past the last adds
    /// one). Omit to replace all fills with the image.
    pub index: Option<usize>,
    /// The content hash of an image in the project's assets. Omit to ask
    /// the person to pick a file.
    pub asset: Option<String>,
    /// How the image fills the box: `fill` (cover, default), `fit`, `crop`
    /// or `tile`.
    pub scale_mode: Option<ImageScaleMode>,
}

impl Command for FillSetImage {
    type Output = ();
    const ID: &'static str = "fill.set_image";
    const LABEL: &'static str = "Set image fill";
    const DESCRIPTION: &'static str = "Fills layers with an image from the project's assets (replacing one fill, or all of them). Without `asset`, the person is asked to pick an image file. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let Some(asset) = self.asset else {
            context.host(HostAction::PickImageFill {
                layers,
                index: self.index,
            });
            return Ok(());
        };
        if context.assets().get(&asset).is_none() {
            return Err(CommandError::failed(format!(
                "There is no asset {asset}. Add the image with image.import first."
            )));
        }
        let paint = Paint::from(PaintKind::Image(ImagePaint {
            asset,
            mode: self.scale_mode.unwrap_or_default(),
            transform: None,
            scale: 1.0,
            quarter_turns: 0,
            filters: ImageFilters::default(),
        }));
        edit_paints(
            context,
            &Targets::layers(layers),
            PaintList::Fills,
            |fills| match self.index {
                Some(index) if index < fills.len() => fills[index] = paint.clone(),
                Some(_) => fills.push(paint.clone()),
                None => *fills = vec![paint.clone()],
            },
        )
    }
}

/// Shows or hides a fill.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct FillSetVisible {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the fill, 0 being the bottom. Omit for the top fill.
    pub index: Option<usize>,
    /// `true` shows, `false` hides. Omit to toggle.
    pub visible: Option<bool>,
}

impl Command for FillSetVisible {
    type Output = ();
    const ID: &'static str = "fill.set_visible";
    const LABEL: &'static str = "Show/hide fill";
    const DESCRIPTION: &'static str = "Shows or hides one fill of layers without removing it; without `visible` it toggles. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_paints(context, &self.layers, PaintList::Fills, |fills| {
            let index = self.index.or_else(|| fills.len().checked_sub(1));
            if let Some(paint) = index.and_then(|index| fills.get_mut(index)) {
                paint.visible = self.visible.unwrap_or(!paint.visible);
            }
        })
    }
}

/// Replaces stroke paints.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct StrokeSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The new stroke paints, bottom first. `[]` removes the stroke.
    pub strokes: Vec<PaintInput>,
    /// Stroke settings (weight, alignment, dashes, …) to change at the
    /// same time, as in layer.set. Omit to keep.
    pub stroke: Option<StrokeArgs>,
}

impl Command for StrokeSet {
    type Output = ();
    const ID: &'static str = "stroke.set";
    const LABEL: &'static str = "Set strokes";
    const DESCRIPTION: &'static str = "Replaces the stroke paints of layers, and optionally their stroke weight, alignment and other settings. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            strokes: Some(self.strokes),
            stroke: self.stroke,
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}

/// Adds a stroke paint.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StrokeAdd {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The paint to add on top of the existing stroke paints. Defaults to
    /// black.
    pub paint: Option<PaintInput>,
}

impl Command for StrokeAdd {
    type Output = ();
    const ID: &'static str = "stroke.add";
    const LABEL: &'static str = "Add stroke";
    const DESCRIPTION: &'static str =
        "Adds a stroke paint (black by default) on top of layers' stroke paints. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let paint = self.paint.map_or_else(
            || Paint::solid(misketch_core::Color::BLACK),
            |paint| paint.0,
        );
        edit_paints(context, &self.layers, PaintList::Strokes, |strokes| {
            strokes.push(paint.clone());
        })
    }
}

/// Removes a stroke paint.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct StrokeRemove {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the stroke paint, 0 being the bottom. Omit to remove the
    /// top one.
    pub index: Option<usize>,
}

impl Command for StrokeRemove {
    type Output = ();
    const ID: &'static str = "stroke.remove";
    const LABEL: &'static str = "Remove stroke";
    const DESCRIPTION: &'static str =
        "Removes one stroke paint (by default the top one) from layers. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_paints(context, &self.layers, PaintList::Strokes, |strokes| {
            remove_at(strokes, self.index);
        })
    }
}

/// Reorders stroke paints.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StrokeMove {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Current position of the stroke paint, 0 being the bottom.
    pub from: usize,
    /// New position of the stroke paint, 0 being the bottom.
    pub to: usize,
}

impl Command for StrokeMove {
    type Output = ();
    const ID: &'static str = "stroke.move";
    const LABEL: &'static str = "Reorder strokes";
    const DESCRIPTION: &'static str =
        "Moves one stroke paint to another position in the stroke list of layers. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        edit_paints(context, &self.layers, PaintList::Strokes, |strokes| {
            move_paint(strokes, self.from, self.to);
        })
    }
}

/// Changes stroke settings other than paints.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct StrokeSetStyle {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The settings to change; omitted ones keep their value.
    #[serde(flatten)]
    pub style: StrokeArgs,
}

impl Command for StrokeSetStyle {
    type Output = ();
    const ID: &'static str = "stroke.set_style";
    const LABEL: &'static str = "Set stroke style";
    const DESCRIPTION: &'static str = "Sets stroke weight, alignment, caps, joins, dashes, per-side weights and arrowheads of layers, keeping their stroke paints. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let properties = Properties {
            stroke: Some(self.style),
            ..Properties::default()
        };
        set_properties(context, &self.layers, &properties)
    }
}
