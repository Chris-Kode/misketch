//! An actor's cursor and status, and roles in the file.

use kurbo::Point;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{
    ActorId, ActorKind, Category, Command, CommandError, CommandKind, Context, Role, Status,
};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<PresenceSetCursor>();
    registry.add::<PresenceSetStatus>();
    registry.add::<ActorSetRole>();
    registry.add::<AgentSetRole>();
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
    /// "typing"}`.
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

/// Changes an actor's role. Agents share one role, so changing any agent's
/// role changes every agent's (as `agent.set_role` does).
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ActorSetRole {
    /// The actor whose role changes.
    pub actor: ActorId,
    /// `viewer`, `commenter` or `editor`.
    pub role: Role,
}

impl Command for ActorSetRole {
    type Output = ();
    const ID: &'static str = "actor.set_role";
    const LABEL: &'static str = "Change role";
    const DESCRIPTION: &'static str = "Sets what an actor (person or agent) may do in the file: view, comment or edit. All agents share one role, so setting an agent's role sets every agent's. Only editors can change roles. Returns nothing.";
    const CATEGORY: Category = Category::Presence;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let actor = context
            .actors_mut()
            .find(|actor| actor.id == self.actor)
            .ok_or_else(|| {
                CommandError::failed(format!(
                    "Actor {} is not in this file. Read document.summary for who is here.",
                    self.actor
                ))
            })?;
        if actor.kind == ActorKind::Agent {
            context.set_agent_role(self.role);
        } else {
            actor.role = self.role;
        }
        Ok(())
    }
}

/// Changes the role every agent has in the file.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct AgentSetRole {
    /// `viewer`, `commenter` or `editor`.
    pub role: Role,
}

impl Command for AgentSetRole {
    type Output = ();
    const ID: &'static str = "agent.set_role";
    const LABEL: &'static str = "Change Claude's role";
    const DESCRIPTION: &'static str = "Sets what agents may do in the file (view, comment or edit): every agent in the file now and every one that joins later. Only editors can change roles. Returns nothing.";
    const CATEGORY: Category = Category::Presence;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        context.set_agent_role(self.role);
        Ok(())
    }
}
