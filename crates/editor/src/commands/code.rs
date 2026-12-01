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
    registry.add::<LayerSwiftUi>();
    registry.add::<LayerCompose>();
}

/// Code in a language other than CSS, as returned by [`LayerSwiftUi`] and
/// [`LayerCompose`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CodeSnippet {
    /// The code.
    pub code: String,
}

/// Reads a layer as SwiftUI.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerSwiftUi {
    /// The layer. Defaults to the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for LayerSwiftUi {
    type Output = CodeSnippet;
    const ID: &'static str = "layer.swiftui";
    const LABEL: &'static str = "Copy as SwiftUI";
    const DESCRIPTION: &'static str = "Writes SwiftUI for a layer and everything in it: auto layout as VStack/HStack with spacing, alignment and padding, other frames as ZStack with offsets, sizes, fills (solid and linear gradient), corner radius, stroke, one drop shadow, opacity, and text font, size, weight, color, line spacing and alignment. What SwiftUI cannot say exactly is left out with a comment. Returns `code`.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<CodeSnippet, CommandError> {
        let layer = one_layer(context, self.layer)?;
        context.note_read([layer]);
        Ok(CodeSnippet {
            code: crate::native::swiftui(context.document(), layer).expect("targets exist"),
        })
    }
}

/// Reads a layer as Jetpack Compose.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerCompose {
    /// The layer. Defaults to the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for LayerCompose {
    type Output = CodeSnippet;
    const ID: &'static str = "layer.compose";
    const LABEL: &'static str = "Copy as Compose";
    const DESCRIPTION: &'static str = "Writes Jetpack Compose for a layer and everything in it: auto layout as Column/Row (FlowRow when wrapping) with arrangement, alignment and padding, other frames as Box with offsets, sizes, fills (solid and straight linear gradients), corner shapes, border, opacity, and Text with color, size, weight, line height, letter spacing and alignment. Shadows and what Compose cannot say exactly are left out with a comment. Returns `code`.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<CodeSnippet, CommandError> {
        let layer = one_layer(context, self.layer)?;
        context.note_read([layer]);
        Ok(CodeSnippet {
            code: crate::native::compose(context.document(), layer).expect("targets exist"),
        })
    }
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
    const CATEGORY: Category = Category::Handoff;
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
    const CATEGORY: Category = Category::Handoff;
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
