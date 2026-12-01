//! Reading the file. Queries return compact JSON and record nothing.

use misketch_core::{NodeId, NodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::describe;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<DocumentSummary>();
    registry.add::<PageList>();
    registry.add::<LayerTree>();
    registry.add::<LayerGet>();
    registry.add::<LayerFind>();
    registry.add::<SelectionGet>();
    registry.add::<HistoryList>();
}

/// Describes the whole file briefly.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct DocumentSummary {}

impl Command for DocumentSummary {
    type Output = Value;
    const ID: &'static str = "document.summary";
    const LABEL: &'static str = "Describe file";
    const DESCRIPTION: &'static str = "Returns an overview of the file: pages with layer counts, who is in the file (id, name, kind, role, page, selection, status), your own actor id, and history size. Start here.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let document = context.document();
        let pages: Vec<Value> = document
            .canvas_pages()
            .iter()
            .filter_map(|page| {
                let node = document.node(*page)?;
                Some(json!({
                    "id": page,
                    "name": node.name,
                    "top_level_layers": node.children().len(),
                    "layers": document.descendants(*page).count(),
                }))
            })
            .collect();
        let actors: Vec<Value> = context
            .actors()
            .map(|actor| {
                json!({
                    "id": actor.id,
                    "name": actor.name,
                    "kind": actor.kind,
                    "role": actor.role,
                    "page": actor.page,
                    "selection": actor.selection,
                    "status": actor.status,
                })
            })
            .collect();
        let history = context.history();
        Ok(json!({
            "pages": pages,
            "you": context.actor().id,
            "current_page": context.actor().page,
            "actors": actors,
            "history_entries": history.entries().len(),
        }))
    }
}

/// Lists pages.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PageList {}

impl Command for PageList {
    type Output = Value;
    const ID: &'static str = "page.list";
    const LABEL: &'static str = "List pages";
    const DESCRIPTION: &'static str = "Returns the pages in order, each with its id, name, number of top-level layers and whether you are on it.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let document = context.document();
        let current = context.actor().page;
        let pages: Vec<Value> = document
            .canvas_pages()
            .iter()
            .filter_map(|page| {
                let node = document.node(*page)?;
                Some(json!({
                    "id": page,
                    "name": node.name,
                    "top_level_layers": node.children().len(),
                    "current": *page == current,
                }))
            })
            .collect();
        Ok(Value::Array(pages))
    }
}

/// Reads a subtree as an outline.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerTree {
    /// The layer or page to start from. Defaults to the current page.
    pub layer: Option<NodeId>,
    /// How many levels of children to include. Defaults to 3; deeper
    /// layers show only `child_count`.
    pub depth: Option<usize>,
}

impl Command for LayerTree {
    type Output = Value;
    const ID: &'static str = "layer.tree";
    const LABEL: &'static str = "Read layer tree";
    const DESCRIPTION: &'static str = "Returns a compact outline of a page or layer and its descendants: id, kind, name, box ([x, y, width, height] in page coordinates), hidden/locked flags, text excerpts and auto layout direction, to a depth. Use it to find ids; use layer.get for full properties.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let root = self.layer.unwrap_or(context.actor().page);
        let depth = self.depth.unwrap_or(3);
        let document = context.document();
        let outline = describe::outline(document, root, depth).ok_or_else(|| {
            CommandError::failed(format!(
                "Layer {root} does not exist. Start from a page id from page.list."
            ))
        })?;
        let read: Vec<NodeId> = within_depth(document, root, depth);
        context.note_read(read);
        Ok(outline)
    }
}

/// The layers below `root` at most `depth` levels down.
fn within_depth(document: &misketch_core::Document, root: NodeId, depth: usize) -> Vec<NodeId> {
    document
        .descendants(root)
        .filter(|id| {
            document
                .ancestors(*id)
                .take_while(|ancestor| *ancestor != root)
                .count()
                < depth.max(1)
        })
        .collect()
}

/// Reads layers' full properties.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerGet {
    /// Layers to read. Omit to read the selection.
    #[serde(default)]
    pub layers: Targets,
}

impl Command for LayerGet {
    type Output = Vec<Value>;
    const ID: &'static str = "layer.get";
    const LABEL: &'static str = "Read layer properties";
    const DESCRIPTION: &'static str = "Returns every non-default property of layers as compact JSON, with x, y, width, height and rotation relative to the parent, bounds in page coordinates, parent and children ids.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<Vec<Value>, CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let properties = layers
            .iter()
            .filter_map(|id| describe::properties(document, *id))
            .collect();
        context.note_read(layers);
        Ok(properties)
    }
}

/// Searches for layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayerFind {
    /// Search below this layer or page. Defaults to the current page.
    pub within: Option<NodeId>,
    /// Text the layer name contains, ignoring case.
    pub name: Option<String>,
    /// The kind of layer, such as `text` or `frame`.
    pub kind: Option<NodeKind>,
    /// Text a text layer's content contains, ignoring case.
    pub text: Option<String>,
    /// The most matches to return. Defaults to 50.
    pub limit: Option<usize>,
}

impl Command for LayerFind {
    type Output = Value;
    const ID: &'static str = "layer.find";
    const LABEL: &'static str = "Find layers";
    const DESCRIPTION: &'static str = "Finds layers below a page or layer by name, kind and/or text content (all given criteria must match). Returns matches as id, kind, name and box, and whether more matched than the limit.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let within = self.within.unwrap_or(context.actor().page);
        let document = context.document();
        if !document.contains(within) {
            return Err(CommandError::failed(format!(
                "Layer {within} does not exist. Search a page id from page.list."
            )));
        }
        let name = self.name.map(|name| name.to_lowercase());
        let text = self.text.map(|text| text.to_lowercase());
        let limit = self.limit.unwrap_or(50);
        let (found, more) = {
            let mut matching = document.descendants(within).filter(|id| {
                let Some(node) = document.node(*id) else {
                    return false;
                };
                name.as_ref()
                    .is_none_or(|name| node.name.to_lowercase().contains(name))
                    && self.kind.is_none_or(|kind| node.kind == kind)
                    && text.as_ref().is_none_or(|text| {
                        node.kind == NodeKind::Text
                            && node.text.characters.to_lowercase().contains(text)
                    })
            });
            let found: Vec<NodeId> = matching.by_ref().take(limit).collect();
            (found, matching.next().is_some())
        };
        let matches: Vec<Value> = found
            .iter()
            .filter_map(|id| describe::brief(document, *id))
            .collect();
        context.note_read(found);
        Ok(json!({ "matches": matches, "more": more }))
    }
}

/// Reads the selection.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct SelectionGet {}

impl Command for SelectionGet {
    type Output = Value;
    const ID: &'static str = "selection.get";
    const LABEL: &'static str = "Read selection";
    const DESCRIPTION: &'static str =
        "Returns your current page and selected layers (id, kind, name, box).";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let document = context.document();
        let actor = context.actor();
        let layers: Vec<Value> = actor
            .selection
            .iter()
            .filter_map(|id| describe::brief(document, *id))
            .collect();
        Ok(json!({ "page": actor.page, "layers": layers }))
    }
}

/// Reads recent history.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct HistoryList {
    /// The most entries to return, newest last. Defaults to 30.
    pub limit: Option<usize>,
}

impl Command for HistoryList {
    type Output = Value;
    const ID: &'static str = "history.list";
    const LABEL: &'static str = "Read history";
    const DESCRIPTION: &'static str = "Returns recent history entries (id, actor, command, label, time in ms, run, undone) oldest first, and the runs they belong to (id, actor, request, outcome, reverted).";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let history = context.history();
        let limit = self.limit.unwrap_or(30);
        let entries: Vec<_> = history.entries().rev().take(limit).collect();
        let mut runs: Vec<_> = entries.iter().filter_map(|entry| entry.run).collect();
        runs.sort();
        runs.dedup();
        let runs: Vec<_> = runs
            .into_iter()
            .filter_map(|run| history.run(run))
            .collect();
        let entries: Vec<_> = entries.into_iter().rev().collect();
        Ok(json!({ "entries": entries, "runs": runs }))
    }
}
