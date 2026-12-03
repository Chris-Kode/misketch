//! Changing what the acting actor has selected.

use misketch_core::{Document, NodeId, NodeKind, TextStyle};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Shortcut};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<SelectionSet>();
    registry.add::<SelectionAdd>();
    registry.add::<SelectionRemove>();
    registry.add::<SelectionClear>();
    registry.add::<SelectionAll>();
    registry.add::<SelectionInvert>();
    registry.add::<SelectionParent>();
    registry.add::<SelectionChildren>();
    registry.add::<SelectionNext>();
    registry.add::<SelectionPrevious>();
    registry.add::<SelectionSame>();
}

/// The selection after a selection command, as `{"selection": [ids]}`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SelectionResult {
    /// The selected layers.
    pub selection: Vec<NodeId>,
}

fn select(context: &mut Context, layers: Vec<NodeId>) -> SelectionResult {
    context.select(layers);
    SelectionResult {
        selection: context.actor().selection.clone(),
    }
}

/// The layers next to the selection: the children of the first selected
/// layer's parent, or the page's top-level layers if nothing is selected.
fn sibling_scope(context: &Context) -> Vec<NodeId> {
    let document = context.document();
    let actor = context.actor();
    let parent = actor
        .selection
        .first()
        .and_then(|first| document.parent(*first))
        .unwrap_or(actor.page);
    document.children(parent).to_vec()
}

/// Replaces the selection.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionSet {
    /// The layers to select. They must be on one page; the actor switches
    /// to that page. `[]` clears the selection.
    pub layers: Vec<NodeId>,
}

impl Command for SelectionSet {
    type Output = SelectionResult;
    const ID: &'static str = "selection.set";
    const LABEL: &'static str = "Select layers";
    const DESCRIPTION: &'static str = "Replaces your selection with the given layers (switching to their page). Commands without explicit `layers` then act on them. Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        Ok(select(context, self.layers))
    }
}

/// Adds layers to the selection.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionAdd {
    /// The layers to add.
    pub layers: Vec<NodeId>,
}

impl Command for SelectionAdd {
    type Output = SelectionResult;
    const ID: &'static str = "selection.add";
    const LABEL: &'static str = "Add to selection";
    const DESCRIPTION: &'static str = "Adds layers to your selection; layers on another page than the current selection are skipped. Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let mut layers = context.actor().selection.clone();
        layers.extend(self.layers);
        Ok(select(context, layers))
    }
}

/// Removes layers from the selection.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionRemove {
    /// The layers to deselect.
    pub layers: Vec<NodeId>,
}

impl Command for SelectionRemove {
    type Output = SelectionResult;
    const ID: &'static str = "selection.remove";
    const LABEL: &'static str = "Remove from selection";
    const DESCRIPTION: &'static str = "Removes layers from your selection. Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let mut layers = context.actor().selection.clone();
        layers.retain(|id| !self.layers.contains(id));
        Ok(select(context, layers))
    }
}

/// Clears the selection.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionClear {}

impl Command for SelectionClear {
    type Output = SelectionResult;
    const ID: &'static str = "selection.clear";
    const LABEL: &'static str = "Deselect all";
    const DESCRIPTION: &'static str = "Clears your selection. Returns the (empty) selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("escape")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        Ok(select(context, Vec::new()))
    }
}

/// Selects every layer next to the selection.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionAll {}

impl Command for SelectionAll {
    type Output = SelectionResult;
    const ID: &'static str = "selection.all";
    const LABEL: &'static str = "Select all";
    const DESCRIPTION: &'static str = "Selects all layers in the same container as the current selection, or all top-level layers of the page if nothing is selected. Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-a")];

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let layers = sibling_scope(context);
        Ok(select(context, layers))
    }
}

/// Selects the layers next to the selection that are not selected.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionInvert {}

impl Command for SelectionInvert {
    type Output = SelectionResult;
    const ID: &'static str = "selection.invert";
    const LABEL: &'static str = "Select inverse";
    const DESCRIPTION: &'static str = "Selects the layers in the same container as the selection that are not selected, and deselects the others. Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-a")];

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let selected = context.actor().selection.clone();
        let mut layers = sibling_scope(context);
        layers.retain(|id| !selected.contains(id));
        Ok(select(context, layers))
    }
}

/// Selects the parents of the selected layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionParent {}

impl Command for SelectionParent {
    type Output = SelectionResult;
    const ID: &'static str = "selection.parent";
    const LABEL: &'static str = "Select parent";
    const DESCRIPTION: &'static str = "Replaces each selected layer with its parent container (top-level layers stay selected). Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("shift-enter")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let document = context.document();
        let layers = context
            .actor()
            .selection
            .iter()
            .map(|id| match document.parent(*id) {
                Some(parent)
                    if document
                        .node(parent)
                        .is_some_and(|node| node.kind != NodeKind::Page) =>
                {
                    parent
                }
                _ => *id,
            })
            .collect();
        Ok(select(context, layers))
    }
}

/// Selects the children of the selected layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionChildren {}

impl Command for SelectionChildren {
    type Output = SelectionResult;
    const ID: &'static str = "selection.children";
    const LABEL: &'static str = "Select children";
    const DESCRIPTION: &'static str = "Replaces each selected container with its children (layers without children stay selected). Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("enter")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let document = context.document();
        let layers = context
            .actor()
            .selection
            .iter()
            .flat_map(|id| match document.children(*id) {
                [] => vec![*id],
                children => children.to_vec(),
            })
            .collect();
        Ok(select(context, layers))
    }
}

/// Selects the next sibling of each selected layer.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionNext {}

impl Command for SelectionNext {
    type Output = SelectionResult;
    const ID: &'static str = "selection.next";
    const LABEL: &'static str = "Select next sibling";
    const DESCRIPTION: &'static str = "Replaces each selected layer with the sibling above it, wrapping to the bottom. Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("tab")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let layers = step_siblings(context, 1);
        Ok(select(context, layers))
    }
}

/// Selects the previous sibling of each selected layer.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionPrevious {}

impl Command for SelectionPrevious {
    type Output = SelectionResult;
    const ID: &'static str = "selection.previous";
    const LABEL: &'static str = "Select previous sibling";
    const DESCRIPTION: &'static str = "Replaces each selected layer with the sibling below it, wrapping to the top. Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("shift-tab")];

    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let layers = step_siblings(context, -1);
        Ok(select(context, layers))
    }
}

/// Each selected layer's sibling `step` places up the stack, wrapping.
fn step_siblings(context: &Context, step: isize) -> Vec<NodeId> {
    let document = context.document();
    context
        .actor()
        .selection
        .iter()
        .filter_map(|id| {
            let siblings = document.children(document.parent(*id)?);
            let index = document.index_in_parent(*id)? as isize;
            let next = (index + step).rem_euclid(siblings.len() as isize);
            siblings.get(next as usize).copied()
        })
        .collect()
}

/// What [`SelectionSame`] compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SameProperty {
    /// The same fill style, or the same fills when there is no style.
    Fill,
    /// The same stroke style, or the same stroke paints.
    Stroke,
    /// The same effect style, or the same effects.
    Effect,
    /// Text layers with the same text style, or the same base text
    /// properties when there is no style.
    TextStyle,
    /// Text layers using any font (family, weight and italic) the reference
    /// uses.
    Font,
    /// The same layer kind: rectangle, text, frame and so on.
    Kind,
    /// Instances of the same component, and the component itself.
    Component,
}

/// Selects layers that share a property with a reference layer.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct SelectionSame {
    /// What the layers must share.
    pub property: SameProperty,
    /// The reference layer. Defaults to the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for SelectionSame {
    type Output = SelectionResult;
    const ID: &'static str = "selection.same";
    const LABEL: &'static str = "Select matching layers";
    const DESCRIPTION: &'static str = "Selects every layer on the current page that shares `property` with a reference layer (by default the first selected): its fill, stroke, effect or text style (or the same values where no style is used), a font it uses, its kind, or its component. Returns the selection.";
    const CATEGORY: Category = Category::Select;
    const KIND: CommandKind = CommandKind::View;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        let reference = self
            .layer
            .or_else(|| context.actor().selection.first().copied())
            .ok_or_else(|| {
                CommandError::failed("Nothing to match. Select a layer or give `layer`.")
            })?;
        let document = context.document();
        if !document.contains(reference) {
            return Err(CommandError::failed(format!(
                "Layer {reference} does not exist. Read the page with layer.tree for current ids."
            )));
        }
        let wanted = matching_keys(document, reference, self.property);
        if wanted.is_empty() {
            return Err(CommandError::failed(format!(
                "Layer {reference} has no {} to match. Pick a layer that has one.",
                describe_property(self.property)
            )));
        }
        let page = document.page_of(reference).unwrap_or(context.actor().page);
        let layers: Vec<NodeId> = document
            .descendants(page)
            .filter(|id| {
                matching_keys(document, *id, self.property)
                    .iter()
                    .any(|key| wanted.contains(key))
            })
            .collect();
        Ok(select(context, layers))
    }
}

/// How the property reads in an error message.
fn describe_property(property: SameProperty) -> &'static str {
    match property {
        SameProperty::Fill => "fill",
        SameProperty::Stroke => "stroke",
        SameProperty::Effect => "effect",
        SameProperty::TextStyle => "text style",
        SameProperty::Font => "font",
        SameProperty::Kind => "kind",
        SameProperty::Component => "component",
    }
}

/// The values of `property` on layer `id` that another layer must share
/// one of to match; empty when the layer has nothing to match on.
fn matching_keys(document: &Document, id: NodeId, property: SameProperty) -> Vec<Value> {
    let Some(node) = document.node(id) else {
        return Vec::new();
    };
    let styled = |style: Option<misketch_core::StyleId>, values: Value, empty: bool| match style {
        Some(style) => vec![json!({ "style": style })],
        None if empty => Vec::new(),
        None => vec![values],
    };
    let is_text = node.kind == NodeKind::Text;
    match property {
        SameProperty::Fill => styled(node.fill_style, json!(node.fills), node.fills.is_empty()),
        SameProperty::Stroke => styled(
            node.stroke_style,
            json!(node.strokes),
            node.strokes.is_empty(),
        ),
        SameProperty::Effect => styled(
            node.effect_style,
            json!(node.effects),
            node.effects.is_empty(),
        ),
        SameProperty::TextStyle => styled(node.text_style, json!(node.text.style), !is_text),
        SameProperty::Font if is_text => {
            let font =
                |style: &TextStyle| json!([style.font_family, style.font_weight, style.italic]);
            let mut fonts = vec![font(&node.text.style)];
            for span in &node.text.spans {
                let span_font = font(&span.style);
                if !fonts.contains(&span_font) {
                    fonts.push(span_font);
                }
            }
            fonts
        }
        SameProperty::Font => Vec::new(),
        SameProperty::Kind => vec![json!(node.kind)],
        SameProperty::Component => match node.kind {
            NodeKind::Instance => node.component.map(|main| json!(main)).into_iter().collect(),
            NodeKind::Component => vec![json!(id)],
            _ => Vec::new(),
        },
    }
}
