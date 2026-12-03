//! Undo and redo per actor, and reverting or showing an agent's run.

use std::collections::BTreeSet;

use misketch_core::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::commands::SelectionResult;
use crate::registry::Registry;
use crate::{
    Actor, Category, Command, CommandError, CommandKind, Context, Editor, RunId, Shortcut,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<HistoryUndo>();
    registry.add::<HistoryRedo>();
    registry.add::<HistoryRevertRun>();
    registry.add::<HistorySelectRun>();
}

/// Why a run cannot be found.
fn no_run(run: RunId) -> CommandError {
    CommandError::failed(format!(
        "Run {} is not in the history. List runs with history.list.",
        run.0
    ))
}

/// Selects the layers an agent run changed.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct HistorySelectRun {
    /// The run, from history.list.
    pub run: RunId,
}

impl Command for HistorySelectRun {
    type Output = SelectionResult;
    const ID: &'static str = "history.select_run";
    const LABEL: &'static str = "Show changes";
    const DESCRIPTION: &'static str = "Selects the layers an agent run (one request) changed that still exist, on your page if it changed any there. A layer inside another changed one is left out. Returns the selection.";
    const CATEGORY: Category = Category::History;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<SelectionResult, CommandError> {
        if context.history().run(self.run).is_none() {
            return Err(no_run(self.run));
        }
        let document = context.document();
        let touched: BTreeSet<NodeId> = context
            .history()
            .run_entries(self.run)
            .flat_map(|entry| entry.change().touched())
            .filter(|id| document.page_of(*id).is_some_and(|page| page != *id))
            .collect();
        let yours = context.actor().page;
        let page = touched
            .iter()
            .filter_map(|id| document.page_of(*id))
            .max_by_key(|page| *page == yours);
        let layers: Vec<NodeId> = touched
            .iter()
            .copied()
            .filter(|id| document.page_of(*id) == page)
            .filter(|id| {
                !document
                    .ancestors(*id)
                    .any(|above| touched.contains(&above) && Some(above) != page)
            })
            .collect();
        if layers.is_empty() {
            return Err(CommandError::failed(
                "The layers this run changed are no longer in the file.",
            ));
        }
        context.select(layers);
        Ok(SelectionResult {
            selection: context.actor().selection.clone(),
        })
    }
}

/// Undoes your latest change.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct HistoryUndo {}

impl Command for HistoryUndo {
    type Output = ();
    const ID: &'static str = "history.undo";
    const LABEL: &'static str = "Undo";
    const DESCRIPTION: &'static str = "Undoes your own latest change; other actors' changes are never undone, and parts of yours that someone has since changed again are left alone. Returns nothing.";
    const CATEGORY: Category = Category::History;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-z")];

    fn is_enabled(editor: &Editor, actor: &Actor) -> bool {
        editor.history().can_undo(actor.id)
    }

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.undo();
        Ok(())
    }
}

/// Redoes your latest undone change.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct HistoryRedo {}

impl Command for HistoryRedo {
    type Output = ();
    const ID: &'static str = "history.redo";
    const LABEL: &'static str = "Redo";
    const DESCRIPTION: &'static str = "Redoes the change you undid last. Returns nothing.";
    const CATEGORY: Category = Category::History;
    const KIND: CommandKind = CommandKind::Edit;
    const SHORTCUTS: &'static [Shortcut] = &[Shortcut::new("cmd-shift-z")];

    fn is_enabled(editor: &Editor, actor: &Actor) -> bool {
        editor.history().can_redo(actor.id)
    }

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.redo();
        Ok(())
    }
}

/// Reverts a whole agent run.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct HistoryRevertRun {
    /// The run to revert, from history.list.
    pub run: RunId,
}

impl Command for HistoryRevertRun {
    type Output = ();
    const ID: &'static str = "history.revert_run";
    const LABEL: &'static str = "Revert run";
    const DESCRIPTION: &'static str = "Reverts every change of an agent run (one request) as one step, recorded in your history so you can undo the revert. Returns nothing.";
    const CATEGORY: Category = Category::History;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let Some(run) = context.history().run(self.run) else {
            return Err(no_run(self.run));
        };
        if run.reverted {
            return Err(CommandError::failed(format!(
                "Run {} is already reverted. Undo the revert to bring it back.",
                self.run.0
            )));
        }
        context.revert_run(self.run, (Self::ID, Self::LABEL));
        Ok(())
    }
}
