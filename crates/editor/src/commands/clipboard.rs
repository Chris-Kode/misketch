//! Copy, cut and paste of layers and of their properties.

use kurbo::{Point, Rect, Size, Vec2};
use misketch_core::{Assets, Edit, ExportFormat, ExportSetting, NodeId, NodeKind};
use misketch_import::import_svg;
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{CreatedLayers, container};
use crate::build::insert_specs;
use crate::clipboard::{apply_style, style_of};
use crate::registry::Registry;
use crate::{
    ActorKind, Category, Clipboard, Command, CommandError, CommandKind, Context, HostAction,
    LayerKind, LayerSpec, Properties, Shortcut, Targets, geometry,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ClipboardCopy>();
    registry.add::<ClipboardCut>();
    registry.add::<ClipboardPaste>();
    registry.add::<ClipboardPasteInPlace>();
    registry.add::<ClipboardPasteOverSelection>();
    registry.add::<ClipboardPasteToReplace>();
    registry.add::<ClipboardCopyProperties>();
    registry.add::<ClipboardPasteProperties>();
    registry.add::<ClipboardCopyAs>();
}

/// Copies the targets to the actor's clipboard, and for a person to the
/// system clipboard too.
fn copy(context: &mut Context, targets: &Targets) -> Result<(), CommandError> {
    let layers = context.targets(targets)?;
    let copied = Clipboard::copy_layers(context.document(), &layers);
    let clipboard = context.clipboard_mut();
    clipboard.layers = copied;
    let content = clipboard.clone();
    if context.actor().kind == ActorKind::Human {
        context.host(HostAction::WriteClipboard { content });
    }
    Ok(())
}

/// What a paste inserts.
enum Pasting {
    /// Copied layers.
    Layers(Clipboard),
    /// Plain text, which becomes a text layer.
    Text(String),
    /// SVG markup, which is imported as layers.
    Svg(String),
}

impl Pasting {
    /// What to paste: `text` if given, else `content` (such as the system
    /// clipboard's layers), else the actor's own clipboard.
    fn choose(
        context: &Context,
        content: Option<Clipboard>,
        text: Option<String>,
    ) -> Result<Pasting, CommandError> {
        if let Some(text) = text {
            let trimmed = text.trim_start();
            let is_svg = trimmed.starts_with("<svg")
                || (trimmed.starts_with("<?xml") && trimmed.contains("<svg"));
            return match () {
                () if is_svg => Ok(Pasting::Svg(text)),
                () if text.trim().is_empty() => Err(CommandError::failed(
                    "The text to paste is empty. Give some text, or omit `text` to paste layers.",
                )),
                () => Ok(Pasting::Text(text)),
            };
        }
        content
            .or_else(|| context.clipboard().cloned())
            .filter(|clipboard| !clipboard.layers.is_empty())
            .map(Pasting::Layers)
            .ok_or_else(|| {
                CommandError::failed("The clipboard holds no layers. Copy layers first.")
            })
    }

    /// The page bounds the copied layers had, for layers.
    fn original_bounds(&self) -> Option<Rect> {
        match self {
            Pasting::Layers(clipboard) => clipboard.bounds(),
            Pasting::Text(_) | Pasting::Svg(_) => None,
        }
    }

    /// Inserts the content under `parent` at `index`, then moves it so its
    /// top-left corner lands where `place` puts it given the bounds it was
    /// inserted with (layers keep their copied position). Returns the new
    /// top-level ids.
    fn insert(
        &self,
        edit: &mut Edit,
        assets: &Assets,
        (parent, index): (NodeId, usize),
        place: impl FnOnce(Rect) -> Point,
    ) -> Result<Vec<NodeId>, CommandError> {
        let ids = match self {
            Pasting::Layers(clipboard) => clipboard.paste(edit, parent, index, Vec2::ZERO),
            Pasting::Text(text) => {
                let mut properties = Properties {
                    characters: Some(text.clone()),
                    ..Properties::default()
                };
                properties.x = Some(0.0);
                properties.y = Some(0.0);
                let spec = LayerSpec {
                    kind: LayerKind::Text,
                    key: None,
                    image: None,
                    properties,
                    children: Vec::new(),
                };
                insert_specs(edit, &[spec], parent, index, None)?.ids
            }
            Pasting::Svg(svg) => {
                let id = import_svg(edit, assets, svg, parent).map_err(|error| {
                    CommandError::failed(format!("The pasted SVG could not be read: {error}"))
                })?;
                edit.move_to(id, parent, index);
                vec![id]
            }
        };
        if let Some(bounds) = edit.bounds_of(ids.iter().copied()) {
            let target = place(bounds);
            let target = Point::new(target.x.round(), target.y.round());
            edit.move_by(ids.iter().copied(), target - bounds.origin());
        }
        Ok(ids)
    }
}

/// Inserts `pasting` at `destination` (a parent and index), placed by
/// `place`, and selects the new layers.
fn paste(
    context: &mut Context,
    pasting: &Pasting,
    destination: (NodeId, usize),
    place: impl FnOnce(Rect) -> Point,
) -> Result<CreatedLayers, CommandError> {
    let assets = context.assets().clone();
    let ids = context.edit(|edit| pasting.insert(edit, &assets, destination, place))?;
    context.select(ids.iter().copied());
    Ok(CreatedLayers { ids })
}

/// The container selected alone, which pasting goes into.
fn selected_container(context: &Context) -> Option<NodeId> {
    let document = context.document();
    match context.actor().selection.as_slice() {
        [single] => document
            .node(*single)
            .filter(|node| {
                matches!(
                    node.kind,
                    NodeKind::Frame | NodeKind::Section | NodeKind::Group | NodeKind::Component
                )
            })
            .map(|_| *single),
        _ => None,
    }
}

/// Just above the topmost selected layer, in its parent, or on top of the
/// page when nothing is selected or that parent is inside an instance.
fn above_selection(context: &Context) -> (NodeId, usize) {
    let document = context.document();
    let selection = geometry::in_document_order(document, &context.actor().selection);
    selection
        .last()
        .and_then(|top| {
            let parent = document.parent(*top)?;
            let index = document.index_in_parent(*top)?;
            document
                .instance_of(parent)
                .is_none()
                .then_some((parent, index + 1))
        })
        .unwrap_or((context.actor().page, usize::MAX))
}

/// Where pasted content goes without a position: the view on a page, the
/// container's bounds otherwise.
#[derive(Clone, Copy, Debug)]
struct PasteRegion {
    area: Rect,
    is_page: bool,
}

impl PasteRegion {
    /// The region for pasting into `parent`.
    fn of(context: &Context, parent: NodeId) -> Self {
        let document = context.document();
        let is_page = document
            .node(parent)
            .is_some_and(|node| node.kind == NodeKind::Page);
        let area = if is_page {
            context.actor().viewport.visible_rect()
        } else {
            document.world_bounds(parent)
        };
        Self { area, is_page }
    }

    /// The top-left corner for content of `size`: `original` when it is in
    /// view (on a page) or inside the container, otherwise centered.
    fn place(self, original: Option<Rect>, size: Size) -> Point {
        let keeps = |bounds: &Rect| {
            if self.is_page {
                self.area.intersect(*bounds).area() > 0.0
            } else {
                self.area.union(*bounds) == self.area
            }
        };
        match original.filter(keeps) {
            Some(bounds) => bounds.origin(),
            None => self.area.center() - size.to_vec2() / 2.0,
        }
    }
}

/// Copies layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardCopy {
    /// Layers to copy. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for ClipboardCopy {
    type Output = ();
    const ID: &'static str = "clipboard.copy";
    const LABEL: &'static str = "Copy";
    const DESCRIPTION: &'static str = "Copies layers, with everything inside them, to your own clipboard (an agent's copy never replaces the person's). Returns nothing.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::View;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-c")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        copy(context, &self.layers)
    }
}

/// Cuts layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardCut {
    /// Layers to cut. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for ClipboardCut {
    type Output = ();
    const ID: &'static str = "clipboard.cut";
    const LABEL: &'static str = "Cut";
    const DESCRIPTION: &'static str =
        "Copies layers to your clipboard and deletes them. Returns nothing.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-x")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        copy(context, &self.layers)?;
        let layers = context.targets(&self.layers)?;
        context.edit(|edit| {
            for id in layers {
                edit.remove(id);
            }
        });
        Ok(())
    }
}

/// Pastes layers, text or SVG.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardPaste {
    /// Layers to paste. Omit to paste your own clipboard.
    pub content: Option<Clipboard>,
    /// Plain text to paste instead of layers, such as the system
    /// clipboard's: SVG markup is imported as vector layers, other text
    /// becomes a text layer.
    pub text: Option<String>,
    /// The frame, group, section or page to paste into. Defaults to the
    /// selected container; with other layers selected, just above them in
    /// their parent; otherwise the current page.
    pub parent: Option<NodeId>,
    /// Where the pasted content's top-left corner goes, in page
    /// coordinates. Omit `x` and `y` to keep copied layers where they were
    /// when that is in view (or inside the container), and otherwise center
    /// the content in the view (or in the container).
    pub x: Option<f64>,
    /// See `x`.
    pub y: Option<f64>,
}

impl Command for ClipboardPaste {
    type Output = CreatedLayers;
    const ID: &'static str = "clipboard.paste";
    const LABEL: &'static str = "Paste";
    const DESCRIPTION: &'static str = "Pastes copied layers, plain text (as a text layer) or SVG markup (as vector layers) into the selected container, just above the selected layers, or onto the page, at a point or a sensible default position, and selects the result. Returns the new top-level ids.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-v")];

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let pasting = Pasting::choose(context, self.content, self.text)?;
        let destination = match self.parent {
            Some(parent) => (container(context, Some(parent))?, usize::MAX),
            None => match selected_container(context) {
                Some(parent) => (parent, usize::MAX),
                None => above_selection(context),
            },
        };
        let region = PasteRegion::of(context, destination.0);
        let original = pasting.original_bounds();
        let (x, y) = (self.x, self.y);
        paste(context, &pasting, destination, |bounds| match (x, y) {
            (None, None) => region.place(original, bounds.size()),
            (x, y) => Point::new(x.unwrap_or(bounds.x0), y.unwrap_or(bounds.y0)),
        })
    }
}

/// Pastes layers exactly where they were copied from.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardPasteInPlace {
    /// What to paste. Omit to paste your own clipboard.
    pub content: Option<Clipboard>,
}

impl Command for ClipboardPasteInPlace {
    type Output = CreatedLayers;
    const ID: &'static str = "clipboard.paste_in_place";
    const LABEL: &'static str = "Paste in place";
    const DESCRIPTION: &'static str = "Pastes copied layers at exactly their original page position, into their original parent if it is still on the current page (else onto the page), and selects them. Returns the new top-level ids.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let pasting = Pasting::choose(context, self.content, None)?;
        paste(
            context,
            &pasting,
            original_parent(context, &pasting),
            |bounds| bounds.origin(),
        )
    }
}

/// The parent copied layers came from, when it is still a container on the
/// actor's page, otherwise that page; on top either way.
fn original_parent(context: &Context, pasting: &Pasting) -> (NodeId, usize) {
    let document = context.document();
    let page = context.actor().page;
    let original = match pasting {
        Pasting::Layers(clipboard) => clipboard.layers.first().and_then(|layer| layer.parent),
        Pasting::Text(_) | Pasting::Svg(_) => None,
    };
    let parent = original
        .filter(|parent| document.page_of(*parent) == Some(page))
        .filter(|parent| {
            document
                .node(*parent)
                .is_some_and(|node| node.kind.is_container())
        })
        .filter(|parent| document.instance_of(*parent).is_none())
        .unwrap_or(page);
    (parent, usize::MAX)
}

/// Pastes centered over the selection.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardPasteOverSelection {
    /// Layers to paste. Omit to paste your own clipboard.
    pub content: Option<Clipboard>,
    /// Plain text or SVG markup to paste instead of layers, as with
    /// clipboard.paste.
    pub text: Option<String>,
}

impl Command for ClipboardPasteOverSelection {
    type Output = CreatedLayers;
    const ID: &'static str = "clipboard.paste_over_selection";
    const LABEL: &'static str = "Paste over selection";
    const DESCRIPTION: &'static str = "Pastes copied layers (or text or SVG) centered over the selected layers, just above them in their parent, and selects the result; with nothing selected, pastes in place. Returns the new top-level ids.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-v")];

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let pasting = Pasting::choose(context, self.content, self.text)?;
        let selection = context.actor().selection.clone();
        let Some(over) = context.document().bounds_of(selection) else {
            let destination = original_parent(context, &pasting);
            let region = PasteRegion::of(context, destination.0);
            let original = pasting.original_bounds();
            return paste(context, &pasting, destination, |bounds| {
                original.map_or_else(
                    || region.place(None, bounds.size()),
                    |copied| copied.origin(),
                )
            });
        };
        let destination = above_selection(context);
        paste(context, &pasting, destination, |bounds| {
            over.center() - bounds.size().to_vec2() / 2.0
        })
    }
}

/// Replaces layers with the clipboard.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardPasteToReplace {
    /// Layers to replace. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Layers to paste. Omit to paste your own clipboard.
    pub content: Option<Clipboard>,
    /// Plain text or SVG markup to paste instead of layers, as with
    /// clipboard.paste.
    pub text: Option<String>,
}

impl Command for ClipboardPasteToReplace {
    type Output = CreatedLayers;
    const ID: &'static str = "clipboard.paste_to_replace";
    const LABEL: &'static str = "Paste to replace";
    const DESCRIPTION: &'static str = "Replaces each layer with a copy of the clipboard (or of text or SVG), centered where the layer was and at its place in the layer order, and selects the copies. Returns the new top-level ids.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-r")];

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let pasting = Pasting::choose(context, self.content, self.text)?;
        let layers = context.targets(&self.layers)?;
        let layers = geometry::topmost(context.document(), &layers);
        let assets = context.assets().clone();
        let ids = context.edit(|edit| {
            let mut ids = Vec::new();
            for layer in layers {
                let (Some(parent), Some(index)) = (edit.parent(layer), edit.index_in_parent(layer))
                else {
                    continue;
                };
                if edit.instance_of(parent).is_some() {
                    continue;
                }
                let center = edit.world_bounds(layer).center();
                let pasted = pasting.insert(edit, &assets, (parent, index), |bounds| {
                    center - bounds.size().to_vec2() / 2.0
                })?;
                if !pasted.is_empty() {
                    edit.remove(layer);
                    ids.extend(pasted);
                }
            }
            Ok::<_, CommandError>(ids)
        })?;
        if ids.is_empty() {
            return Err(CommandError::failed(
                "Nothing was replaced: these layers are inside instances, or there is nothing to paste. Detach the instance or copy layers first.",
            ));
        }
        context.select(ids.iter().copied());
        Ok(CreatedLayers { ids })
    }
}

/// Copies a layer's visual properties.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardCopyProperties {
    /// The layer to copy from. Omit to use the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for ClipboardCopyProperties {
    type Output = ();
    const ID: &'static str = "clipboard.copy_properties";
    const LABEL: &'static str = "Copy properties";
    const DESCRIPTION: &'static str = "Copies a layer's fills, strokes, effects, opacity, blend mode, corners, layout grids and text style, with the styles they follow, for clipboard.paste_properties. Returns nothing.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::View;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-alt-c")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let targets = Targets(self.layer.map(|layer| vec![layer]));
        let layers = context.targets(&targets)?;
        let style = context
            .document()
            .node(layers[0])
            .map(style_of)
            .expect("targets exist");
        context.clipboard_mut().properties = Some(Box::new(style));
        Ok(())
    }
}

/// Pastes copied visual properties.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardPasteProperties {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for ClipboardPasteProperties {
    type Output = ();
    const ID: &'static str = "clipboard.paste_properties";
    const LABEL: &'static str = "Paste properties";
    const DESCRIPTION: &'static str = "Applies the properties copied with clipboard.copy_properties to layers, each only where the layer can have it: text style to text, corners to shapes with corners, layout grids to frames, fills and strokes not to groups. Returns nothing.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-alt-v")];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let style = context
            .clipboard()
            .and_then(|clipboard| clipboard.properties.clone())
            .ok_or_else(|| {
                CommandError::failed(
                    "No properties are copied. Run clipboard.copy_properties on a layer first.",
                )
            })?;
        let layers = context.targets(&self.layers)?;
        let layers = geometry::topmost(context.document(), &layers);
        context.edit(|edit| {
            for id in layers {
                edit.update(id, |node| apply_style(&style, node));
            }
        });
        Ok(())
    }
}

/// A format to copy layers as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CopyFormat {
    /// A PNG image.
    Png,
    /// SVG markup.
    Svg,
}

/// Copies layers as an image or SVG.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ClipboardCopyAs {
    /// Layers to copy. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `png` or `svg`.
    pub format: CopyFormat,
    /// PNG only: pixels per page pixel. Defaults to 2.
    pub scale: Option<f64>,
}

impl Command for ClipboardCopyAs {
    type Output = ();
    const ID: &'static str = "clipboard.copy_as";
    const LABEL: &'static str = "Copy as PNG or SVG";
    const DESCRIPTION: &'static str = "Puts layers on the system clipboard as a PNG image (several layers together, as they look on the canvas) or as SVG markup (one layer), for pasting into other apps. Returns nothing.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Host;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::with("cmd-shift-c", r#"{"format":"png"}"#)];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let renderer = context.renderer();
        let scale = self.scale.unwrap_or(2.0).clamp(0.01, 16.0);
        let (media_type, bytes) = match (self.format, layers.as_slice()) {
            (CopyFormat::Svg, [layer]) => {
                let setting = ExportSetting {
                    format: ExportFormat::Svg,
                    ..ExportSetting::default()
                };
                ("image/svg+xml", renderer.export(document, *layer, &setting))
            }
            (CopyFormat::Svg, _) => {
                return Err(CommandError::failed(
                    "SVG copies one layer at a time. Select one layer, or group the layers first.",
                ));
            }
            (CopyFormat::Png, [layer]) => (
                "image/png",
                renderer.render_node(document, *layer, scale).to_png(),
            ),
            (CopyFormat::Png, _) => {
                let area = document
                    .render_bounds_of(layers.iter().copied())
                    .ok_or_else(|| CommandError::failed("These layers draw nothing to copy."))?;
                let page = context.actor().page;
                (
                    "image/png",
                    renderer.render_area(document, page, area, scale).to_png(),
                )
            }
        };
        context.host(HostAction::WriteClipboardData {
            media_type: media_type.to_owned(),
            bytes,
        });
        Ok(())
    }
}
