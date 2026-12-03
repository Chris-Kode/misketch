//! Creating layers: one command per layer kind, and `layer.create` for a
//! whole tree at once.

use misketch_core::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::shared::{CreatedLayer, create_layers};
use crate::build::{Created, LayerKind, LayerSpec};
use crate::properties::{CornerRadius, PaintInput, Properties};
use crate::registry::{self, Registry};
use crate::{Category, Command, CommandError, CommandKind, Context};
use misketch_core::Color;

pub(super) fn register(registry: &mut Registry) {
    registry.add::<LayerCreate>();
    registry.add::<FrameCreate>();
    registry.add::<SectionCreate>();
    registry.add::<RectangleCreate>();
    registry.add::<EllipseCreate>();
    registry.add::<LineCreate>();
    registry.add::<ArrowCreate>();
    registry.add::<PolygonCreate>();
    registry.add::<StarCreate>();
    registry.add::<TextCreate>();
    registry.add::<VectorCreate>();
    registry.add::<ImageCreate>();
}

/// Where a new layer goes and how big it is. Shared by the single-layer
/// create commands.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct Placement {
    /// The frame, group, section or page to create the layer in. Defaults
    /// to the current page.
    pub parent: Option<NodeId>,
    /// Position among the parent's children, 0 being the bottom. Defaults
    /// to the top.
    pub index: Option<usize>,
    /// X in the parent's coordinates, in pixels. Omit `x` and `y` to center
    /// the layer in the view (or in the parent container).
    pub x: Option<f64>,
    /// Y in the parent's coordinates, in pixels.
    pub y: Option<f64>,
    /// Width in pixels. Defaults to 100 (text grows to fit).
    pub width: Option<f64>,
    /// Height in pixels. Defaults to 100 (text grows to fit).
    pub height: Option<f64>,
    /// Layer name. Defaults to the kind, such as `Rectangle`.
    pub name: Option<String>,
}

impl Placement {
    /// A spec of `kind` at this placement, with `properties` on top.
    fn spec(&self, kind: LayerKind, properties: Properties) -> LayerSpec {
        let mut spec = LayerSpec::new(kind);
        spec.properties = Properties {
            name: self.name.clone(),
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            ..properties
        };
        spec
    }

    /// Creates one layer here and selects it.
    fn create(&self, context: &mut Context, spec: LayerSpec) -> Result<CreatedLayer, CommandError> {
        let created = create_layers(context, self.parent, self.index, &[spec])?;
        Ok(CreatedLayer { id: created.ids[0] })
    }
}

/// Solid paints from hex colors.
fn solid(colors: Option<Vec<Color>>) -> Option<Vec<PaintInput>> {
    colors.map(|colors| colors.into_iter().map(PaintInput::from).collect())
}

/// Creates a tree of layers in one call.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayerCreate {
    /// The layers to create, bottom first. Each has a `kind`, any
    /// properties, an optional `key`, and `children` for containers.
    pub layers: Vec<LayerSpec>,
    /// The frame, group, section or page to create them in. Defaults to the
    /// current page.
    pub parent: Option<NodeId>,
    /// Position among the parent's children, 0 being the bottom. Defaults
    /// to the top.
    pub index: Option<usize>,
}

impl LayerCreate {
    /// `arguments` as the command reads them, once the whole tree is known to
    /// build: it fails as running them would for arguments or a spec that
    /// cannot be built, without touching a document. For a host that builds
    /// the tree a layer at a time and must refuse it as a whole.
    ///
    /// # Errors
    ///
    /// As running the command, except for what depends on the document (a
    /// parent that is not there).
    pub fn checked(arguments: Value) -> Result<Value, CommandError> {
        let invalid = |reason: String| CommandError::InvalidArguments {
            command: Self::ID,
            reason,
        };
        let command = registry::find(Self::ID)
            .ok_or_else(|| CommandError::UnknownCommand(Self::ID.to_owned()))?;
        let arguments = registry::check_arguments(command, arguments)?;
        let tree = Self::deserialize(&arguments).map_err(|error| invalid(error.to_string()))?;
        tree.check()?;
        Ok(arguments)
    }

    fn check(&self) -> Result<(), CommandError> {
        if self.layers.is_empty() {
            return Err(CommandError::failed(
                "`layers` is empty. Describe at least one layer to create.",
            ));
        }
        for (index, spec) in self.layers.iter().enumerate() {
            spec.validate(&format!("layers[{index}]"))?;
        }
        Ok(())
    }
}

impl Command for LayerCreate {
    type Output = Created;
    const ID: &'static str = "layer.create";
    const LABEL: &'static str = "Create layers";
    const DESCRIPTION: &'static str = "Creates a whole tree of layers (for example a section of a screen) in one call: each layer has a kind, any properties and nested children. Returns the top-level ids and a map from each layer's key (or unique name) to its id. Prefer this over many single create calls.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<Created, CommandError> {
        self.check()?;
        create_layers(context, self.parent, self.index, &self.layers)
    }
}

/// Creates a frame.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct FrameCreate {
    /// Where the frame goes and its size.
    #[serde(flatten)]
    pub placement: Placement,
    /// Fill colors as hex, bottom first; defaults to white. `[]` for none.
    pub fills: Option<Vec<Color>>,
}

impl Command for FrameCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "frame.create";
    const LABEL: &'static str = "Create frame";
    const DESCRIPTION: &'static str = "Creates a frame (a container that clips its content and can use auto layout) and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let properties = Properties {
            fills: solid(self.fills),
            ..Properties::default()
        };
        let spec = self.placement.spec(LayerKind::Frame, properties);
        self.placement.create(context, spec)
    }
}

/// Creates a section.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SectionCreate {
    /// Where the section goes and its size.
    #[serde(flatten)]
    pub placement: Placement,
}

impl Command for SectionCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "section.create";
    const LABEL: &'static str = "Create section";
    const DESCRIPTION: &'static str = "Creates a section, a labeled region for organizing top-level frames, and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let spec = self
            .placement
            .spec(LayerKind::Section, Properties::default());
        self.placement.create(context, spec)
    }
}

/// Creates a rectangle.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct RectangleCreate {
    /// Where the rectangle goes and its size.
    #[serde(flatten)]
    pub placement: Placement,
    /// Fill colors as hex, bottom first; defaults to light grey.
    pub fills: Option<Vec<Color>>,
    /// Corner radius: a number, or four for each corner.
    pub corner_radius: Option<CornerRadius>,
}

impl Command for RectangleCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "rectangle.create";
    const LABEL: &'static str = "Create rectangle";
    const DESCRIPTION: &'static str = "Creates a rectangle and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let properties = Properties {
            fills: solid(self.fills),
            corner_radius: self.corner_radius,
            ..Properties::default()
        };
        let spec = self.placement.spec(LayerKind::Rectangle, properties);
        self.placement.create(context, spec)
    }
}

/// Creates an ellipse.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct EllipseCreate {
    /// Where the ellipse goes and its size.
    #[serde(flatten)]
    pub placement: Placement,
    /// Fill colors as hex, bottom first; defaults to light grey.
    pub fills: Option<Vec<Color>>,
}

impl Command for EllipseCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "ellipse.create";
    const LABEL: &'static str = "Create ellipse";
    const DESCRIPTION: &'static str =
        "Creates an ellipse fitting the given box and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let properties = Properties {
            fills: solid(self.fills),
            ..Properties::default()
        };
        let spec = self.placement.spec(LayerKind::Ellipse, properties);
        self.placement.create(context, spec)
    }
}

/// Creates a line.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LineCreate {
    /// Where the line starts (`x`, `y`) and its length (`width`). Rotate it
    /// with `rotation` in layer.set.
    #[serde(flatten)]
    pub placement: Placement,
    /// Stroke colors as hex; defaults to black.
    pub strokes: Option<Vec<Color>>,
}

impl Command for LineCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "line.create";
    const LABEL: &'static str = "Create line";
    const DESCRIPTION: &'static str = "Creates a horizontal line starting at x, y and `width` pixels long, and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let properties = Properties {
            strokes: solid(self.strokes),
            ..Properties::default()
        };
        let spec = self.placement.spec(LayerKind::Line, properties);
        self.placement.create(context, spec)
    }
}

/// Creates an arrow.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ArrowCreate {
    /// Where the arrow starts (`x`, `y`) and its length (`width`).
    #[serde(flatten)]
    pub placement: Placement,
    /// Stroke colors as hex; defaults to black.
    pub strokes: Option<Vec<Color>>,
}

impl Command for ArrowCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "arrow.create";
    const LABEL: &'static str = "Create arrow";
    const DESCRIPTION: &'static str = "Creates a horizontal line with an arrowhead at its end, starting at x, y and `width` pixels long, and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let properties = Properties {
            strokes: solid(self.strokes),
            ..Properties::default()
        };
        let spec = self.placement.spec(LayerKind::Arrow, properties);
        self.placement.create(context, spec)
    }
}

/// Creates a regular polygon.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PolygonCreate {
    /// Where the polygon goes and its size.
    #[serde(flatten)]
    pub placement: Placement,
    /// Number of corners, 3 or more. Defaults to 3.
    pub point_count: Option<u32>,
    /// Fill colors as hex, bottom first; defaults to light grey.
    pub fills: Option<Vec<Color>>,
}

impl Command for PolygonCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "polygon.create";
    const LABEL: &'static str = "Create polygon";
    const DESCRIPTION: &'static str =
        "Creates a regular polygon fitting the given box and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let properties = Properties {
            fills: solid(self.fills),
            point_count: Some(self.point_count.unwrap_or(3)),
            ..Properties::default()
        };
        let spec = self.placement.spec(LayerKind::Polygon, properties);
        self.placement.create(context, spec)
    }
}

/// Creates a star.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct StarCreate {
    /// Where the star goes and its size.
    #[serde(flatten)]
    pub placement: Placement,
    /// Number of points, 3 or more. Defaults to 5.
    pub point_count: Option<u32>,
    /// Inner radius as a fraction of the outer radius. Defaults to 0.382.
    pub star_ratio: Option<f64>,
    /// Fill colors as hex, bottom first; defaults to light grey.
    pub fills: Option<Vec<Color>>,
}

impl Command for StarCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "star.create";
    const LABEL: &'static str = "Create star";
    const DESCRIPTION: &'static str =
        "Creates a star fitting the given box and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let properties = Properties {
            fills: solid(self.fills),
            point_count: self.point_count,
            star_ratio: self.star_ratio,
            ..Properties::default()
        };
        let spec = self.placement.spec(LayerKind::Star, properties);
        self.placement.create(context, spec)
    }
}

/// Creates a text layer.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TextCreate {
    /// Where the text goes. Without `width` the box grows to fit the text;
    /// with `width` the text wraps.
    #[serde(flatten)]
    pub placement: Placement,
    /// The text. `\n` starts a new paragraph.
    pub characters: String,
    /// Font size in pixels. Defaults to 12.
    pub font_size: Option<f64>,
    /// Font family. Defaults to Inter.
    pub font_family: Option<String>,
    /// Weight from 100 to 900. Defaults to 400.
    pub font_weight: Option<u16>,
    /// Text colors as hex; defaults to black.
    pub fills: Option<Vec<Color>>,
}

impl Command for TextCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "text.create";
    const LABEL: &'static str = "Create text";
    const DESCRIPTION: &'static str = "Creates a text layer, named after its text, and selects it. Returns its id. Style it further with text.set_style.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let mut properties = Properties {
            fills: solid(self.fills),
            ..Properties::default()
        };
        properties.text_style.font_size = self.font_size;
        properties.text_style.font_family = self.font_family;
        properties.text_style.font_weight = self.font_weight;
        properties.characters = Some(self.characters);
        let spec = self.placement.spec(LayerKind::Text, properties);
        self.placement.create(context, spec)
    }
}

/// Creates a vector layer from SVG path data.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct VectorCreate {
    /// Where the vector goes. Without `width` and `height` the layer fits
    /// the path, placed at `x`, `y` plus the path's own offset.
    #[serde(flatten)]
    pub placement: Placement,
    /// SVG path data, such as `M 0 0 L 24 12 L 0 24 Z`.
    pub path: String,
    /// Fill colors as hex, bottom first; defaults to light grey. `[]` for none.
    pub fills: Option<Vec<Color>>,
    /// Stroke colors as hex; defaults to none.
    pub strokes: Option<Vec<Color>>,
}

impl Command for VectorCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "vector.create";
    const LABEL: &'static str = "Create vector";
    const DESCRIPTION: &'static str =
        "Creates a vector layer from SVG path data and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let properties = Properties {
            path: Some(self.path),
            fills: solid(self.fills),
            strokes: solid(self.strokes),
            ..Properties::default()
        };
        let spec = self.placement.spec(LayerKind::Vector, properties);
        self.placement.create(context, spec)
    }
}

/// Creates a layer showing an image asset.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ImageCreate {
    /// Where the image goes and its size.
    #[serde(flatten)]
    pub placement: Placement,
    /// The content hash of an image already in the project's assets.
    pub image: String,
}

impl Command for ImageCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "image.create";
    const LABEL: &'static str = "Create image";
    const DESCRIPTION: &'static str = "Creates a rectangle filled with an image from the project's assets, and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let mut spec = self.placement.spec(LayerKind::Image, Properties::default());
        spec.image = Some(self.image);
        self.placement.create(context, spec)
    }
}
