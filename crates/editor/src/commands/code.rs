//! Code for developer handoff: a layer's CSS and its SVG markup.

use misketch_core::{ExportFormat, ExportSetting, NodeId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::css::LayerCss;
use crate::css::layer_css;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<LayerCssQuery>();
    registry.add::<LayerSvg>();
}

/// The layer a code query reads: `layer`, or the first selected one.
fn one_layer(context: &Context, layer: Option<NodeId>) -> Result<NodeId, CommandError> {
    let targets = Targets(layer.map(|layer| vec![layer]));
    Ok(context.targets(&targets)?[0])
}

/// Reads a layer's CSS.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerCssQuery {
    /// The layer. Defaults to the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for LayerCssQuery {
    type Output = LayerCss;
    const ID: &'static str = "layer.css";
    const LABEL: &'static str = "Copy as CSS";
    const DESCRIPTION: &'static str = "Writes CSS for a layer as a handoff panel shows it: position and size, flex properties from auto layout, background, border, radii, opacity, shadows and blurs, and typography for text; values bound to variables are written as `var(--name, value)`. Returns `css` (the declarations, starting with a comment naming the layer) and `variables` (each custom property used, with its value for this layer).";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<LayerCss, CommandError> {
        let layer = one_layer(context, self.layer)?;
        context.note_read([layer]);
        Ok(layer_css(context.document(), layer).expect("targets exist"))
    }
}

/// A layer's SVG markup, as returned by [`LayerSvg`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SvgMarkup {
    /// The SVG document.
    pub svg: String,
}

/// Reads a layer's SVG markup.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSvg {
    /// The layer. Defaults to the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for LayerSvg {
    type Output = SvgMarkup;
    const ID: &'static str = "layer.svg";
    const LABEL: &'static str = "Copy as SVG code";
    const DESCRIPTION: &'static str = "Exports a layer as SVG, as an SVG export would write it (text as outlines, effects as filters where SVG can express them). Returns `svg`, the markup as text.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<SvgMarkup, CommandError> {
        let layer = one_layer(context, self.layer)?;
        let setting = ExportSetting {
            format: ExportFormat::Svg,
            ..ExportSetting::default()
        };
        let bytes = context
            .renderer()
            .export(context.document(), layer, &setting);
        context.note_read([layer]);
        Ok(SvgMarkup {
            svg: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}
