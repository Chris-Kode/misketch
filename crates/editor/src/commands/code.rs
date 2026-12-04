//! Code for developer handoff: a layer as CSS, SVG, HTML, React, SwiftUI or
//! Compose.

use std::path::PathBuf;

use misketch_core::{ExportFormat, ExportSetting, NodeId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::css::LayerCss;
use crate::css::layer_css;
use crate::registry::Registry;
use crate::web::{self, WebCode, WebFormat};
use crate::{
    Category, Command, CommandError, CommandKind, Context, ExportFile, HostAction, Targets,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<LayerCssQuery>();
    registry.add::<LayerSvg>();
    registry.add::<LayerSwiftUi>();
    registry.add::<LayerCompose>();
    registry.add::<LayerHtml>();
    registry.add::<LayerReact>();
    registry.add::<CodeExport>();
}

/// Reads a layer as an HTML document.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerHtml {
    /// The layer. Defaults to the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for LayerHtml {
    type Output = WebCode;
    const ID: &'static str = "layer.html";
    const LABEL: &'static str = "Copy as HTML";
    const DESCRIPTION: &'static str = "Writes one HTML document, with its style sheet, for a layer and everything in it: auto layout as flexbox, other containers with absolute positions, bound variables as custom properties, shapes CSS cannot draw as inline SVG images. Returns `code`, `variables` and `images` (files the code refers to: copy each `source` to `path` beside the HTML).";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<WebCode, CommandError> {
        web_code(context, self.layer, WebFormat::Html)
    }
}

/// Reads a layer as a React component styled with Tailwind.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerReact {
    /// The layer. Defaults to the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for LayerReact {
    type Output = WebCode;
    const ID: &'static str = "layer.react";
    const LABEL: &'static str = "Copy as React";
    const DESCRIPTION: &'static str = "Writes a React component (JSX) with Tailwind CSS classes for a layer and everything in it: auto layout as flexbox, other containers with absolute positions, bound variables as `var(--name, value)`. Returns `code`, `variables` and `images` (files the code refers to: copy each `source` to `path`). Adapt it to the codebase's own components and tokens before using it.";
    const CATEGORY: Category = Category::Handoff;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<WebCode, CommandError> {
        web_code(context, self.layer, WebFormat::React)
    }
}

fn web_code(
    context: &mut Context,
    layer: Option<NodeId>,
    format: WebFormat,
) -> Result<WebCode, CommandError> {
    let layer = one_layer(context, layer)?;
    context.note_read([layer]);
    Ok(write_web(context, layer, format))
}

fn write_web(context: &Context, layer: NodeId, format: WebFormat) -> WebCode {
    web::write(
        context.document(),
        context.assets(),
        context.renderer(),
        layer,
        format,
    )
    .expect("targets exist")
}

/// The kind of files [`CodeExport`] writes.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CodeFormat {
    /// An HTML document.
    #[default]
    Html,
    /// A React component with Tailwind classes.
    React,
}

/// Writes layers as code files.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct CodeExport {
    /// Layers to write, one file each. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `html` (the default) or `react`.
    #[serde(default)]
    pub format: CodeFormat,
    /// Folder to write to. Defaults to the project's `exports/` folder.
    pub path: Option<PathBuf>,
}

impl Command for CodeExport {
    type Output = Vec<String>;
    const ID: &'static str = "code.export";
    const LABEL: &'static str = "Export code";
    const DESCRIPTION: &'static str = "Has the application write each layer as an HTML or React file, with the images it refers to in `assets/`, to a folder. Returns the file names.";
    const CATEGORY: Category = Category::Export;
    const KIND: CommandKind = CommandKind::Host;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<Vec<String>, CommandError> {
        let layers = context.targets(&self.layers)?;
        let format = match self.format {
            CodeFormat::Html => WebFormat::Html,
            CodeFormat::React => WebFormat::React,
        };
        let mut files: Vec<ExportFile> = Vec::new();
        for layer in layers {
            let written = write_web(context, layer, format);
            let name = context
                .document()
                .node(layer)
                .map(|node| node.name.clone())
                .unwrap_or_default();
            files.push(ExportFile {
                name: web::file_name(&name, format),
                bytes: written.code.into_bytes(),
            });
            for image in written.images {
                if files.iter().any(|file| file.name == image.path) {
                    continue;
                }
                if let Some(bytes) = context.assets().get(&image.asset) {
                    files.push(ExportFile {
                        name: image.path,
                        bytes: bytes.to_vec(),
                    });
                }
            }
        }
        let names = files.iter().map(|file| file.name.clone()).collect();
        context.host(HostAction::WriteFiles {
            folder: self.path,
            files,
        });
        Ok(names)
    }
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
        Ok(layer_css(context.document(), context.assets(), layer).expect("targets exist"))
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
