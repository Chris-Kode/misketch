//! Presence in the inspector (DESIGN.md §7.4): which properties of your
//! selection another actor is changing right now, so their controls show
//! that actor's outline and tag and are read-only for you until they
//! release them. The editor reports what each actor is in the middle of
//! changing (`Actor::editing`: layers and node field names).

use misketch_editor::Editor;

use super::selection::Selection;
use crate::actor::Actor;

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
            let shown = Actor::from_editor(actor);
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
