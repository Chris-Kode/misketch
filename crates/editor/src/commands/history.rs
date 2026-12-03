//! Undo and redo per actor, and reverting an agent's run.

use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{
    Actor, Category, Command, CommandError, CommandKind, Context, Editor, RunId, Shortcut,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<HistoryUndo>();
    registry.add::<HistoryRedo>();
    registry.add::<HistoryRevertRun>();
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
            return Err(CommandError::failed(format!(
                "Run {} is not in the history. List runs with history.list.",
                self.run.0
            )));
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
