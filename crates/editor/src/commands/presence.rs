//! An actor's cursor and status.

use kurbo::Point;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Status};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<PresenceSetCursor>();
    registry.add::<PresenceSetStatus>();
}

/// Moves the actor's cursor.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct PresenceSetCursor {
    /// Cursor x in page coordinates. Omit `x` and `y` to hide the cursor.
    pub x: Option<f64>,
    /// Cursor y in page coordinates.
    pub y: Option<f64>,
}

impl Command for PresenceSetCursor {
    type Output = ();
    const ID: &'static str = "presence.set_cursor";
    const LABEL: &'static str = "Move cursor";
    const DESCRIPTION: &'static str = "Moves your cursor to a page point so others see where you are working, or hides it. Your cursor also travels on its own to what you change. Returns nothing.";
    const CATEGORY: Category = Category::Presence;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.actor_mut().cursor = match (self.x, self.y) {
            (None, None) => None,
            (x, y) => Some(Point::new(x.unwrap_or_default(), y.unwrap_or_default())),
        };
        Ok(())
    }
}

/// Sets the status shown after the actor's name.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct PresenceSetStatus {
    /// The status, such as `{"state": "needs_answer"}` or `{"state":
    /// "editing"}`.
    pub status: Status,
}

impl Command for PresenceSetStatus {
    type Output = ();
    const ID: &'static str = "presence.set_status";
    const LABEL: &'static str = "Set status";
    const DESCRIPTION: &'static str = "Sets the status shown on your name tag, such as needs_answer when you wait on a person. During a run it otherwise follows your work. Returns nothing.";
    const CATEGORY: Category = Category::Presence;
    const KIND: CommandKind = CommandKind::View;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.actor_mut().status = self.status;
        Ok(())
    }
}
