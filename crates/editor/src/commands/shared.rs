//! Steps several commands share: inserting layer trees where an actor
//! works, and setting properties on targets.

use kurbo::{Point, Size};
use misketch_core::{Node, NodeId, NodeKind};

use crate::build::{Created, LayerSpec, insert_specs};
use crate::properties::Properties;
use crate::{CommandError, Context, Targets, geometry};

/// Resolves the container new layers go into: `parent` if given (it must
/// be a page or a container), otherwise the actor's page.
///
/// # Errors
///
/// Fails if `parent` does not exist or cannot hold layers.
pub(crate) fn container(context: &Context, parent: Option<NodeId>) -> Result<NodeId, CommandError> {
    let Some(parent) = parent else {
        return Ok(context.actor().page);
    };
    match context.document().node(parent) {
        Some(node) if node.kind != NodeKind::Document && node.kind.is_container() => Ok(parent),
        Some(node) => Err(CommandError::failed(format!(
            "Layer {parent} is a {} and cannot hold layers. Pass a frame, group, section or page as `parent`.",
            node.kind.label().to_lowercase()
        ))),
        None => Err(CommandError::failed(format!(
            "Layer {parent} does not exist. Read the page with layer.tree to get current ids."
        ))),
    }
}

/// Where layers without a position go in `parent`, in its coordinates: the
/// center of the actor's view on a page, the center of a container
/// otherwise.
pub(crate) fn default_center(context: &Context, parent: NodeId) -> Point {
    let document = context.document();
    match document.node(parent) {
        Some(node) if node.kind == NodeKind::Page => {
            document.page_to_local(parent, context.actor().viewport.center)
        }
        Some(node) => node.local_bounds().center(),
        None => Point::ZERO,
    }
}

/// Inserts layer trees into `parent` (default: the actor's page) at `index`
/// (default: on top) and selects the top-level layers created.
///
/// # Errors
///
/// Fails if the parent cannot hold layers or a spec cannot be built.
pub(crate) fn create_layers(
    context: &mut Context,
    parent: Option<NodeId>,
    index: Option<usize>,
    specs: &[LayerSpec],
) -> Result<Created, CommandError> {
    let parent = container(context, parent)?;
    let center = default_center(context, parent);
    let index = index.unwrap_or(usize::MAX);
    let created = context.edit(|edit| insert_specs(edit, specs, parent, index, Some(center)))?;
    context.select(created.ids.iter().copied());
    Ok(created)
}

/// Sets `properties` on the targeted layers. A new width or height goes
/// through [`misketch_core::Edit::resize`], so children follow their
/// constraints and auto layout, as when dragging a handle.
///
/// # Errors
///
/// Fails if no target exists or a value cannot be applied.
pub(crate) fn set_properties(
    context: &mut Context,
    targets: &Targets,
    properties: &Properties,
) -> Result<(), CommandError> {
    properties.validate()?;
    let layers = context.targets(targets)?;
    let (width, height) = (properties.width, properties.height);
    let rest = Properties {
        width: None,
        height: None,
        ..properties.clone()
    };
    context.edit(|edit| {
        for id in layers {
            edit.update(id, |node| rest.apply(node));
            let Some(size) = edit.node(id).map(|node| node.size) else {
                continue;
            };
            if width.is_some() || height.is_some() {
                let size = Size::new(width.unwrap_or(size.width), height.unwrap_or(size.height));
                edit.resize(id, size.to_rect());
            }
        }
    });
    Ok(())
}

/// Changes each targeted layer with `change`.
///
/// # Errors
///
/// Fails if no target exists.
pub(crate) fn update_targets(
    context: &mut Context,
    targets: &Targets,
    mut change: impl FnMut(&mut Node),
) -> Result<Vec<NodeId>, CommandError> {
    let layers = context.targets(targets)?;
    context.edit(|edit| {
        for id in &layers {
            edit.update(*id, &mut change);
        }
    });
    Ok(layers)
}

/// Puts `layers` into `wrapper`, inserted where the topmost of them was,
/// keeping where each appears on the page, and sizes the wrapper to fit
/// them (core keeps a group fitted from then on). Returns the wrapper's id.
///
/// # Errors
///
/// Fails if `layers` is empty or they have no parent.
pub(crate) fn wrap(
    context: &mut Context,
    layers: &[NodeId],
    mut wrapper: Node,
) -> Result<NodeId, CommandError> {
    let document = context.document();
    let layers = geometry::in_document_order(document, &geometry::topmost(document, layers));
    let placement = layers.last().and_then(|top| {
        let parent = document.parent(*top)?;
        let bounds = document.bounds_of(layers.iter().copied())?;
        Some((parent, document.index_in_parent(*top)? + 1, bounds))
    });
    let (parent, index, bounds) = placement
        .ok_or_else(|| CommandError::failed("There are no layers to wrap. Select layers first."))?;
    wrapper.set_position(document.page_to_local(parent, bounds.origin()));
    wrapper.size = bounds.size();
    context
        .edit(|edit| {
            let id = edit.insert(wrapper, parent, index)?;
            for layer in &layers {
                edit.reparent(*layer, id, usize::MAX);
            }
            Some(id)
        })
        .ok_or_else(|| CommandError::failed("The layers could not be wrapped."))
}

/// A JSON result holding one id: `{"id": 12}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CreatedLayer {
    /// The new layer's id.
    pub id: NodeId,
}

/// A JSON result holding several ids: `{"ids": [12, 13]}`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CreatedLayers {
    /// The layers' ids, in order.
    pub ids: Vec<NodeId>,
}
