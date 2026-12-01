//! Copy, cut and paste of layers and of their properties.

use kurbo::{Point, Vec2};
use misketch_core::{NodeId, NodeKind};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::{CreatedLayers, container};
use crate::clipboard::{apply_style, style_of};
use crate::registry::Registry;
use crate::{
    ActorKind, Category, Clipboard, Command, CommandError, CommandKind, Context, HostAction,
    Shortcut, Targets, geometry,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<ClipboardCopy>();
    registry.add::<ClipboardCut>();
    registry.add::<ClipboardPaste>();
    registry.add::<ClipboardPasteInPlace>();
    registry.add::<ClipboardCopyProperties>();
    registry.add::<ClipboardPasteProperties>();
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

/// The clipboard to paste: `content` if given (such as the system
/// clipboard's), otherwise the actor's own.
fn content_to_paste(
    context: &Context,
    content: Option<Clipboard>,
) -> Result<Clipboard, CommandError> {
    content
        .or_else(|| context.clipboard().cloned())
        .filter(|clipboard| !clipboard.layers.is_empty())
        .ok_or_else(|| CommandError::failed("The clipboard holds no layers. Copy layers first."))
}

/// Pastes `clipboard` into `parent` shifted by `offset` and selects the
/// new layers.
fn paste(
    context: &mut Context,
    clipboard: &Clipboard,
    parent: NodeId,
    offset: Vec2,
) -> CreatedLayers {
    let ids = context.edit(|edit| clipboard.paste(edit, parent, usize::MAX, offset));
    context.select(ids.iter().copied());
    CreatedLayers { ids }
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

/// Pastes layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ClipboardPaste {
    /// What to paste. Omit to paste your own clipboard.
    pub content: Option<Clipboard>,
    /// The frame, group, section or page to paste into. Defaults to the
    /// selected container, or the current page.
    pub parent: Option<NodeId>,
    /// Where the pasted layers' top-left corner goes, in page coordinates.
    /// Omit `x` and `y` to keep the original position when it is in view,
    /// or center the layers in the view (or in the container) otherwise.
    pub x: Option<f64>,
    /// See `x`.
    pub y: Option<f64>,
}

impl Command for ClipboardPaste {
    type Output = CreatedLayers;
    const ID: &'static str = "clipboard.paste";
    const LABEL: &'static str = "Paste";
    const DESCRIPTION: &'static str = "Pastes copied layers into a container or the page, at a point or a sensible default position, and selects them. Returns the new top-level ids.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-v")];

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let clipboard = content_to_paste(context, self.content)?;
        let parent = match self.parent {
            Some(parent) => container(context, Some(parent))?,
            None => selected_container(context).unwrap_or(context.actor().page),
        };
        let bounds = clipboard.bounds().unwrap_or_default();
        let document = context.document();
        let parent_bounds = document.world_bounds(parent);
        let is_page = document
            .node(parent)
            .is_some_and(|node| node.kind == NodeKind::Page);
        let visible = context.actor().viewport.visible_rect();
        let target = match (self.x, self.y) {
            (None, None) if is_page && visible.intersect(bounds).area() > 0.0 => bounds.origin(),
            (None, None) if is_page => visible.center() - bounds.size().to_vec2() / 2.0,
            (None, None) => parent_bounds.center() - bounds.size().to_vec2() / 2.0,
            (x, y) => Point::new(x.unwrap_or(bounds.x0), y.unwrap_or(bounds.y0)),
        };
        let offset = Point::new(target.x.round(), target.y.round()) - bounds.origin();
        Ok(paste(context, &clipboard, parent, offset))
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
    const DESCRIPTION: &'static str = "Pastes copied layers at exactly their original page position, into their original parent if it still exists (else the current page), and selects them. Returns the new top-level ids.";
    const CATEGORY: Category = Category::Clipboard;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-v")];

    fn run(self, context: &mut Context) -> Result<CreatedLayers, CommandError> {
        let clipboard = content_to_paste(context, self.content)?;
        let document = context.document();
        let page = context.actor().page;
        let original = clipboard.layers.first().and_then(|layer| layer.parent);
        let parent = original
            .filter(|parent| document.page_of(*parent) == Some(page))
            .filter(|parent| {
                document
                    .node(*parent)
                    .is_some_and(|node| node.kind.is_container())
            })
            .unwrap_or(page);
        Ok(paste(context, &clipboard, parent, Vec2::ZERO))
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
    const DESCRIPTION: &'static str = "Copies a layer's fills, strokes, effects, opacity, blend mode, corners and text style, for clipboard.paste_properties. Returns nothing.";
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
    const DESCRIPTION: &'static str = "Applies the properties copied with clipboard.copy_properties to layers (text style only to text layers). Returns nothing.";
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
