//! Bringing in files from other tools as editable layers.

use kurbo::Point;
use misketch_core::NodeId;
use misketch_import::import_svg;
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{CreatedLayer, container, default_center};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ImportSvg>();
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
            let size = edit.node(id).map(|node| node.size).unwrap_or_default();
            let position = match (self.x, self.y) {
                (None, None) => Point::new(
                    (center.x - size.width / 2.0).round(),
                    (center.y - size.height / 2.0).round(),
                ),
                (x, y) => Point::new(x.unwrap_or_default(), y.unwrap_or_default()),
            };
            edit.update(id, |node| node.set_position(position));
            Ok(id)
        })?;
        context.select([id]);
        Ok(CreatedLayer { id })
    }
}
