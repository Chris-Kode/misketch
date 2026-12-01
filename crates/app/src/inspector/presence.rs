//! Presence in the inspector (DESIGN.md §7.4): which properties of your
//! selection another actor is changing right now, so their fields show that
//! actor's outline and tag and are read-only for you until they release them.
//!
//! An actor holds a property while its status is `editing` or `typing` and
//! its latest history entry changed that property on a layer you have
//! selected. Properties are named as the document's node fields
//! (`transform`, `fills`, `stroke`), which is what history records.

use misketch_core::Op;
use misketch_editor::{ActorKind, Editor, PresenceColor, Status};

use super::selection::Selection;
use crate::{actor::Actor, theme};

/// Who holds which node fields of the selection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Holders {
    held: Vec<(&'static str, Actor)>,
}

impl Holders {
    /// The holders of `selection`'s properties in `editor` right now.
    pub fn of(editor: &Editor, selection: &Selection) -> Self {
        let mut held = Vec::new();
        let busy = editor.actors().filter(|actor| {
            actor.id != editor.you() && matches!(actor.status, Status::Editing | Status::Typing)
        });
        for actor in busy {
            let latest = editor
                .history()
                .entries()
                .rev()
                .find(|entry| entry.actor == actor.id && !entry.undone);
            let Some(entry) = latest else { continue };
            let shown = interface_actor(actor);
            for op in entry.change().ops() {
                if let Op::Patch { id, patch } = op
                    && selection.ids().any(|selected| selected == *id)
                {
                    for field in patch.fields() {
                        if !held.iter().any(|(held, _)| *held == field) {
                            held.push((field, shown.clone()));
                        }
                    }
                }
            }
        }
        Self { held }
    }

    /// The actor changing any of `fields`, if one is.
    pub fn holder(&self, fields: &[&str]) -> Option<Actor> {
        self.held
            .iter()
            .find(|(field, _)| fields.contains(field))
            .map(|(_, actor)| actor.clone())
    }
}

/// The interface's drawing of an editor actor.
pub fn interface_actor(actor: &misketch_editor::Actor) -> Actor {
    match (actor.kind, actor.color) {
        (ActorKind::Agent, _) | (_, PresenceColor::Agent) => Actor::agent(actor.name.clone()),
        (ActorKind::Human, PresenceColor::Human(slot)) => Actor {
            name: actor.name.clone().into(),
            kind: crate::actor::ActorKind::Human,
            // The editor counts presence slots from 1, the theme from 0.
            color: theme::PresenceColor::Human(usize::from(slot.saturating_sub(1))),
        },
    }
}
