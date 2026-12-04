//! Bringing in files from other tools as editable layers.

use base64::Engine;
use kurbo::Point;
use misketch_core::{Edit, NodeId, NodeKind};
use misketch_import::{import_page, import_svg};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{CreatedLayer, container, create_layers, default_center};
use crate::build::{LayerKind, LayerSpec};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ImportSvg>();
    registry.add::<ImageImport>();
    registry.add::<ImportWeb>();
}

/// Imports SVG as layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ImportSvg {
    /// The SVG document's text.
    pub svg: String,
    /// The frame, group, section or page to import into. Defaults to the
    /// current page.
    pub parent: Option<NodeId>,
    /// X of the imported frame in the parent's coordinates. Omit `x` and `y`
    /// to center it in the view (or in the parent container).
    pub x: Option<f64>,
    /// Y of the imported frame in the parent's coordinates.
    pub y: Option<f64>,
}

impl Command for ImportSvg {
    type Output = CreatedLayer;
    const ID: &'static str = "import.svg";
    const LABEL: &'static str = "Import SVG";
    const DESCRIPTION: &'static str = "Turns SVG markup into editable layers (paths, groups, text, images, gradients) inside a new frame the size of the SVG, and selects it. Returns the frame's id. Good for icons and illustrations.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let parent = container(context, self.parent)?;
        let center = default_center(context, parent);
        let assets = context.assets().clone();
        let id = context.edit(|edit| {
            let id = import_svg(edit, &assets, &self.svg, parent)
                .map_err(|error| CommandError::failed(error.to_string()))?;
            place(edit, id, center, self.x, self.y);
            Ok(id)
        })?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}

/// Puts the imported layer at `x`, `y`, or centers it on `center` when
/// neither is given.
fn place(edit: &mut Edit, id: NodeId, center: Point, x: Option<f64>, y: Option<f64>) {
    let size = edit.node(id).map(|node| node.size).unwrap_or_default();
    let position = match (x, y) {
        (None, None) => Point::new(
            (center.x - size.width / 2.0).round(),
            (center.y - size.height / 2.0).round(),
        ),
        (x, y) => Point::new(x.unwrap_or_default(), y.unwrap_or_default()),
    };
    edit.update(id, |node| node.set_position(position));
}

/// The room between a page's content and what is put beside it.
const BESIDE_GAP: f64 = 80.0;

/// Where something large goes without covering anything: right of what is on
/// the page `parent`, level with its top. `None` if `parent` is not a page
/// with content.
fn beside_page_content(context: &Context, parent: NodeId) -> Option<Point> {
    let document = context.document();
    if document.node(parent)?.kind != NodeKind::Page {
        return None;
    }
    let content = document.bounds_of(document.children(parent).iter().copied())?;
    Some(Point::new(
        (content.x1 + BESIDE_GAP).round(),
        content.y0.round(),
    ))
}

/// Imports a captured web page as layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ImportWeb {
    /// The page as misketch captured it.
    pub capture: String,
    /// The frame, group, section or page to import into. Defaults to the
    /// current page.
    pub parent: Option<NodeId>,
    /// X of the imported frame in the parent's coordinates. Omit `x` and `y`
    /// to put it beside what is on the page (or center it in the parent
    /// container, or in the view of an empty page).
    pub x: Option<f64>,
    /// Y of the imported frame in the parent's coordinates.
    pub y: Option<f64>,
}

impl Command for ImportWeb {
    type Output = CreatedLayer;
    const ID: &'static str = "import.web";
    const LABEL: &'static str = "Import web page";
    const DESCRIPTION: &'static str = "Turns a rendered web page into editable layers inside a new frame the size of the page, and selects it: boxes as frames with their fills, borders, radii and shadows, text as text layers, images and inline SVG, with auto layout where children are evenly stacked. Returns the frame's id. Check the result with canvas.screenshot.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let parent = container(context, self.parent)?;
        let center = default_center(context, parent);
        let beside = beside_page_content(context, parent);
        let (x, y) = match (self.x, self.y, beside) {
            (None, None, Some(free)) => (Some(free.x), Some(free.y)),
            (x, y, _) => (x, y),
        };
        let assets = context.assets().clone();
        let id = context.edit(|edit| {
            let id = import_page(edit, &assets, &self.capture, parent)
                .map_err(|error| CommandError::failed(error.to_string()))?;
            place(edit, id, center, x, y);
            Ok(id)
        })?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}

/// Places an image at its natural size.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ImageImport {
    /// The content hash of an image already in the project's assets.
    pub asset: Option<String>,
    /// Or the image file itself (PNG, JPG, WebP, GIF, BMP), base64-encoded;
    /// it is added to the project's assets.
    pub data: Option<String>,
    /// The frame, group, section or page to place it in. Defaults to the
    /// current page.
    pub parent: Option<NodeId>,
    /// X of the image's top-left corner in page coordinates. Omit `x` and
    /// `y` to center it in your view.
    pub x: Option<f64>,
    /// Y of the image's top-left corner in page coordinates.
    pub y: Option<f64>,
    /// Scale it down to at most this width in pixels, keeping its
    /// proportions.
    pub max_width: Option<f64>,
}

impl Command for ImageImport {
    type Output = CreatedLayer;
    const ID: &'static str = "image.import";
    const LABEL: &'static str = "Import image";
    const DESCRIPTION: &'static str = "Places an image (an asset hash, or the file as base64) as a rectangle with an image fill at the image's natural size, at a point or in the middle of your view, and selects it. Returns its id.";
    const CATEGORY: Category = Category::Create;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let assets = context.assets().clone();
        let hash = match (self.asset, self.data) {
            (Some(hash), None) => hash,
            (None, Some(data)) => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data.trim())
                    .map_err(|error| {
                        CommandError::failed(format!(
                            "`data` is not base64: {error}. Encode the file's bytes as base64."
                        ))
                    })?;
                assets.insert(&bytes)
            }
            _ => return Err(CommandError::failed("Give either `asset` or `data`.")),
        };
        let bytes = assets.get(&hash).ok_or_else(|| {
            CommandError::failed(format!(
                "There is no asset {hash}. Pass `data` to add the image."
            ))
        })?;
        let (width, height) = image::ImageReader::new(std::io::Cursor::new(&bytes[..]))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok())
            .ok_or_else(|| {
                CommandError::failed(
                    "This is not an image misketch can read. Use PNG, JPG, WebP, GIF or BMP.",
                )
            })?;
        let (mut width, mut height) = (f64::from(width), f64::from(height));
        if let Some(max) = self.max_width.filter(|max| *max > 0.0 && width > *max) {
            height *= max / width;
            width = max;
        }
        let parent = container(context, self.parent)?;
        let document = context.document();
        let center = default_center(context, parent);
        let position = match (self.x, self.y) {
            (None, None) => Point::new(
                (center.x - width / 2.0).round(),
                (center.y - height / 2.0).round(),
            ),
            (x, y) => document.page_to_local(
                parent,
                Point::new(x.unwrap_or_default(), y.unwrap_or_default()),
            ),
        };
        let mut spec = LayerSpec::new(LayerKind::Image);
        spec.image = Some(hash);
        spec.properties.x = Some(position.x);
        spec.properties.y = Some(position.y);
        spec.properties.width = Some(width);
        spec.properties.height = Some(height);
        let created = create_layers(context, Some(parent), None, &[spec])?;
        Ok(CreatedLayer { id: created.ids[0] })
    }
}
