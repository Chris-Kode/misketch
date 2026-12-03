//! Presence in the inspector (DESIGN.md §7.4): which properties of your
//! selection another actor is changing right now, so their controls show
//! that actor's outline and tag and are read-only for you until they
//! release them. The editor reports what each actor is in the middle of
//! changing (`Actor::editing`: layers and node field names).

use misketch_editor::{ActorKind, Editor, PresenceColor};

use super::selection::Selection;
use crate::{actor::Actor, theme};

/// Who holds which node fields of the selection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Holders {
    held: Vec<(String, Actor)>,
}

impl Holders {
    /// The holders of `selection`'s properties in `editor` right now.
    pub fn of(editor: &Editor, selection: &Selection) -> Self {
        let mut held: Vec<(String, Actor)> = Vec::new();
        for actor in editor.actors().filter(|actor| actor.id != editor.you()) {
            let Some(editing) = &actor.editing else {
                continue;
            };
            if !editing
                .layers
                .iter()
                .any(|layer| selection.ids().any(|selected| selected == *layer))
            {
                continue;
            }
            let shown = interface_actor(actor);
            for property in &editing.properties {
                if !held.iter().any(|(field, _)| field == property) {
                    held.push((property.clone(), shown.clone()));
                }
            }
        }
        Self { held }
    }

    /// The actor changing any of `fields`, if one is.
    pub fn holder(&self, fields: &[&str]) -> Option<Actor> {
        self.held
            .iter()
            .find(|(field, _)| fields.contains(&field.as_str()))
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
