//! Pages: creating, renaming, duplicating, deleting, reordering and
//! switching.

use misketch_core::{Color, Node, NodeId, NodeKind, Paint};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::CreatedLayer;
use crate::editor::framed_page;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<PageCreate>();
    registry.add::<PageRename>();
    registry.add::<PageDuplicate>();
    registry.add::<PageDelete>();
    registry.add::<PageMove>();
    registry.add::<PageSwitch>();
    registry.add::<PageSetBackground>();
}

/// The page to act on: `page` if given, otherwise the actor's current page.
///
/// # Errors
///
/// Fails if `page` is not a page.
fn page_or_current(context: &Context, page: Option<NodeId>) -> Result<NodeId, CommandError> {
    let page = page.unwrap_or(context.actor().page);
    match context.document().node(page) {
        Some(node) if node.kind == NodeKind::Page && !node.library_page => Ok(page),
        _ => Err(CommandError::failed(format!(
            "{page} is not a page. List pages with page.list to get their ids."
        ))),
    }
}

/// Switches the actor to `page`, framing its content.
fn switch_to(context: &mut Context, page: NodeId) {
    let viewport = framed_page(context.document(), page, context.actor().viewport);
    let actor = context.actor_mut();
    if actor.page != page {
        actor.page = page;
        actor.selection.clear();
        actor.viewport = viewport;
        actor.following = None;
    }
}

/// Adds a page.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PageCreate {
    /// The page name. Defaults to `Page N`.
    pub name: Option<String>,
}

impl Command for PageCreate {
    type Output = CreatedLayer;
    const ID: &'static str = "page.create";
    const LABEL: &'static str = "Add page";
    const DESCRIPTION: &'static str =
        "Adds a page after the last one and switches to it. Returns its id.";
    const CATEGORY: Category = Category::Page;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let mut page = Node::new(NodeKind::Page);
        page.name = self
            .name
            .unwrap_or_else(|| format!("Page {}", context.document().canvas_pages().len() + 1));
        let root = context.document().root();
        let id = context
            .edit(|edit| edit.append(page, root))
            .ok_or_else(|| CommandError::failed("The page could not be added."))?;
        switch_to(context, id);
        Ok(CreatedLayer { id })
    }
}

/// Renames a page.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PageRename {
    /// The page to rename. Defaults to the current page.
    pub page: Option<NodeId>,
    /// The new name.
    pub name: String,
}

impl Command for PageRename {
    type Output = ();
    const ID: &'static str = "page.rename";
    const LABEL: &'static str = "Rename page";
    const DESCRIPTION: &'static str =
        "Renames a page (by default the current one). Returns nothing.";
    const CATEGORY: Category = Category::Page;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_or_current(context, self.page)?;
        context.edit(|edit| edit.update(page, |node| node.name = self.name));
        Ok(())
    }
}

/// Duplicates a page.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PageDuplicate {
    /// The page to duplicate. Defaults to the current page.
    pub page: Option<NodeId>,
}

impl Command for PageDuplicate {
    type Output = CreatedLayer;
    const ID: &'static str = "page.duplicate";
    const LABEL: &'static str = "Duplicate page";
    const DESCRIPTION: &'static str = "Duplicates a page with all its layers, right after it, named `<name> copy`, and switches to the copy. Returns its id.";
    const CATEGORY: Category = Category::Page;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<CreatedLayer, CommandError> {
        let page = page_or_current(context, self.page)?;
        let source = context.document().clone();
        let root = source.root();
        let index = source.index_in_parent(page).unwrap_or(usize::MAX) + 1;
        let id = context
            .edit(|edit| {
                let copy = edit.copy_from(&source, page, root, index)?;
                edit.update(copy, |node| node.name = format!("{} copy", node.name));
                Some(copy)
            })
            .ok_or_else(|| CommandError::failed("The page could not be duplicated."))?;
        switch_to(context, id);
        Ok(CreatedLayer { id })
    }
}

/// Deletes a page.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PageDelete {
    /// The page to delete. Defaults to the current page.
    pub page: Option<NodeId>,
}

impl Command for PageDelete {
    type Output = ();
    const ID: &'static str = "page.delete";
    const LABEL: &'static str = "Delete page";
    const DESCRIPTION: &'static str = "Deletes a page and all its layers. Anyone on it moves to the first remaining page. A file keeps at least one page. Returns nothing.";
    const CATEGORY: Category = Category::Page;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_or_current(context, self.page)?;
        if context.document().canvas_pages().len() <= 1 {
            return Err(CommandError::failed(
                "This is the only page, and a file needs at least one. Add another page first.",
            ));
        }
        context.edit(|edit| edit.remove(page));
        Ok(())
    }
}

/// Reorders a page.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PageMove {
    /// The page to move. Defaults to the current page.
    pub page: Option<NodeId>,
    /// Its new position in the page list, from 0.
    pub index: usize,
}

impl Command for PageMove {
    type Output = ();
    const ID: &'static str = "page.move";
    const LABEL: &'static str = "Move page";
    const DESCRIPTION: &'static str =
        "Moves a page to another position in the page list. Returns nothing.";
    const CATEGORY: Category = Category::Page;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_or_current(context, self.page)?;
        let document = context.document();
        let root = document.root();
        // `index` counts listed pages; the hidden library page is not one.
        let mut order: Vec<NodeId> = document.pages().to_vec();
        order.retain(|other| *other != page);
        let index = document
            .canvas_pages()
            .into_iter()
            .filter(|other| *other != page)
            .nth(self.index)
            .and_then(|before| order.iter().position(|other| *other == before))
            .unwrap_or(usize::MAX);
        context.edit(|edit| edit.move_to(page, root, index));
        Ok(())
    }
}

/// Switches page.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct PageSwitch {
    /// The page to look at.
    pub page: NodeId,
}

impl Command for PageSwitch {
    type Output = ();
    const ID: &'static str = "page.switch";
    const LABEL: &'static str = "Go to page";
    const DESCRIPTION: &'static str = "Switches your view to another page, framing its content and clearing your selection. Returns nothing.";
    const CATEGORY: Category = Category::Page;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_or_current(context, Some(self.page))?;
        switch_to(context, page);
        Ok(())
    }
}

/// Sets a page's canvas color.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PageSetBackground {
    /// The page to change. Defaults to the current page.
    pub page: Option<NodeId>,
    /// The canvas color, as hex.
    pub color: Option<Color>,
}

impl Command for PageSetBackground {
    type Output = ();
    const ID: &'static str = "page.set_background";
    const LABEL: &'static str = "Set page background";
    const DESCRIPTION: &'static str =
        "Sets the canvas color of a page; omit `color` to return to the default. Returns nothing.";
    const CATEGORY: Category = Category::Page;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let page = page_or_current(context, self.page)?;
        context.edit(|edit| {
            edit.update(page, |node| {
                node.fills = self.color.map(Paint::solid).into_iter().collect();
            });
        });
        Ok(())
    }
}
