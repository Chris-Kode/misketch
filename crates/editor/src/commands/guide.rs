//! Ruler guides on pages and frames, and layout grids on frames.

use misketch_core::{Guide, GuideAxis, LayoutGrid, NodeId, NodeKind};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::update_targets;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<GuideAdd>();
    registry.add::<GuideMove>();
    registry.add::<GuideRemove>();
    registry.add::<LayoutGridAdd>();
    registry.add::<LayoutGridSet>();
    registry.add::<LayoutGridRemove>();
}

/// The page or frame a guide command acts on: `layer` if given, otherwise
/// the current page.
///
/// # Errors
///
/// Fails if `layer` is neither a page nor a frame.
fn guide_holder(context: &Context, layer: Option<NodeId>) -> Result<NodeId, CommandError> {
    let id = layer.unwrap_or(context.actor().page);
    match context.document().node(id).map(|node| node.kind) {
        Some(NodeKind::Page | NodeKind::Frame | NodeKind::Component) => Ok(id),
        _ => Err(CommandError::failed(format!(
            "Layer {id} is not a page or frame, which are what hold guides."
        ))),
    }
}

/// Adds a ruler guide.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct GuideAdd {
    /// The page or frame to add it to. Defaults to the current page.
    pub layer: Option<NodeId>,
    /// `x` for a vertical guide, `y` for a horizontal one.
    pub axis: GuideAxis,
    /// Where along that axis, in the page's or frame's own coordinates.
    pub position: f64,
}

impl Command for GuideAdd {
    type Output = usize;
    const ID: &'static str = "guide.add";
    const LABEL: &'static str = "Add guide";
    const DESCRIPTION: &'static str = "Adds a vertical (`x`) or horizontal (`y`) ruler guide to a page or frame, as dragging one out of a ruler does. Returns the guide's index.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<usize, CommandError> {
        let holder = guide_holder(context, self.layer)?;
        let index = context
            .document()
            .node(holder)
            .map_or(0, |node| node.guides.len());
        context.edit(|edit| {
            edit.update(holder, |node| {
                node.guides.push(Guide {
                    axis: self.axis,
                    position: self.position,
                });
            });
        });
        Ok(index)
    }
}

/// Moves a ruler guide.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct GuideMove {
    /// The page or frame holding it. Defaults to the current page.
    pub layer: Option<NodeId>,
    /// The guide's index.
    pub index: usize,
    /// Its new position along its axis.
    pub position: f64,
}

impl Command for GuideMove {
    type Output = ();
    const ID: &'static str = "guide.move";
    const LABEL: &'static str = "Move guide";
    const DESCRIPTION: &'static str =
        "Moves a ruler guide to a new position along its axis. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let holder = guide_holder(context, self.layer)?;
        context.edit(|edit| {
            edit.update(holder, |node| {
                if let Some(guide) = node.guides.get_mut(self.index) {
                    guide.position = self.position;
                }
            });
        });
        Ok(())
    }
}

/// Removes a ruler guide.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct GuideRemove {
    /// The page or frame holding it. Defaults to the current page.
    pub layer: Option<NodeId>,
    /// The guide's index. Omit to remove every guide there.
    pub index: Option<usize>,
}

impl Command for GuideRemove {
    type Output = ();
    const ID: &'static str = "guide.remove";
    const LABEL: &'static str = "Remove guide";
    const DESCRIPTION: &'static str =
        "Removes one ruler guide, or all guides of a page or frame. Returns nothing.";
    const CATEGORY: Category = Category::View;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let holder = guide_holder(context, self.layer)?;
        context.edit(|edit| {
            edit.update(holder, |node| match self.index {
                Some(index) if index < node.guides.len() => {
                    node.guides.remove(index);
                }
                Some(_) => {}
                None => node.guides.clear(),
            });
        });
        Ok(())
    }
}

/// Adds a layout grid.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayoutGridAdd {
    /// Frames to add it to. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The grid: `{"type": "grid", "size": 8, "color": "#FF000019"}`,
    /// `{"type": "columns", "count": 12, "gutter": 20, "margin": 24, "color":
    /// "#FF000019"}` or the same with `rows`.
    pub grid: LayoutGrid,
}

impl Command for LayoutGridAdd {
    type Output = ();
    const ID: &'static str = "layout_grid.add";
    const LABEL: &'static str = "Add layout grid";
    const DESCRIPTION: &'static str = "Adds a uniform grid, columns or rows to frames as a design aid (never exported). Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| {
            if node.kind.is_container() {
                node.layout_grids.push(self.grid.clone());
            }
        })?;
        Ok(())
    }
}

/// Replaces a layout grid.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayoutGridSet {
    /// Frames to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The grid's index, from 0.
    pub index: usize,
    /// The grid that replaces it.
    pub grid: LayoutGrid,
}

impl Command for LayoutGridSet {
    type Output = ();
    const ID: &'static str = "layout_grid.set";
    const LABEL: &'static str = "Edit layout grid";
    const DESCRIPTION: &'static str =
        "Replaces one layout grid of frames; frames with fewer grids are skipped. Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| {
            if let Some(grid) = node.layout_grids.get_mut(self.index) {
                *grid = self.grid.clone();
            }
        })?;
        Ok(())
    }
}

/// Removes a layout grid.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct LayoutGridRemove {
    /// Frames to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The grid's index. Omit to remove all of them.
    pub index: Option<usize>,
}

impl Command for LayoutGridRemove {
    type Output = ();
    const ID: &'static str = "layout_grid.remove";
    const LABEL: &'static str = "Remove layout grid";
    const DESCRIPTION: &'static str =
        "Removes one layout grid, or all of them, from frames. Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| match self.index {
            Some(index) if index < node.layout_grids.len() => {
                node.layout_grids.remove(index);
            }
            Some(_) => {}
            None => node.layout_grids.clear(),
        })?;
        Ok(())
    }
}
