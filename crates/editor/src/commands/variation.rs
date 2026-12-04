//! Variations: copies of a layer that try other directions, named after it
//! (`Header · variation A`), and keeping one of them. The name is the whole
//! convention, so people and agents make variations with the commands they
//! already have.

use misketch_core::{Document, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{Actor, Category, Command, CommandError, CommandKind, Context, Editor, Targets};

/// What follows the original's name in a variation's name.
const MARK: &str = " · variation ";

pub(super) fn register(registry: &mut Registry) {
    registry.add::<VariationKeep>();
}

/// Keeps a variation in place of its original.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct VariationKeep {
    /// The variations to keep, one per original. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
}

/// The original's name, if `name` is a variation's.
fn original_of(name: &str) -> Option<&str> {
    name.rsplit_once(MARK).map(|(original, _)| original)
}

fn is_variation(document: &Document, id: NodeId) -> bool {
    document
        .node(id)
        .is_some_and(|node| original_of(&node.name).is_some())
}

impl Command for VariationKeep {
    type Output = ();
    const ID: &'static str = "variation.keep";
    const LABEL: &'static str = "Keep this variation";
    const DESCRIPTION: &'static str = "Keeps a variation: a layer named `<original> · variation <letter>`, beside the original in the same parent. It takes the original's name, place and order; the original and the other variations of it are deleted. Make variations by duplicating a layer and naming the copies this way. Returns nothing.";
    const CATEGORY: Category = Category::Layer;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn is_enabled(editor: &Editor, actor: &Actor) -> bool {
        !actor.selection.is_empty()
            && actor
                .selection
                .iter()
                .all(|id| is_variation(editor.document(), *id))
    }

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let chosen = context.targets(&self.layers)?;
        let document = context.document();
        // Each chosen variation with its original's name.
        let mut kept: Vec<(NodeId, NodeId, String)> = Vec::new();
        for id in chosen {
            let found = document.node(id).and_then(|node| {
                let original = original_of(&node.name)?;
                Some((id, document.parent(id)?, original.to_owned()))
            });
            let Some(found) = found else {
                return Err(CommandError::failed(
                    "Choose a variation: a layer named like “Header · variation A”.",
                ));
            };
            if kept
                .iter()
                .any(|(_, parent, name)| *parent == found.1 && *name == found.2)
            {
                return Err(CommandError::failed(format!(
                    "Keep one variation of “{}” at a time.",
                    found.2
                )));
            }
            kept.push(found);
        }
        context.edit(|edit| {
            for (id, parent, name) in &kept {
                let siblings = edit.children(*parent).to_vec();
                let named = |sibling: &NodeId| edit.node(*sibling).map(|node| node.name.clone());
                let original = siblings
                    .iter()
                    .position(|sibling| named(sibling).is_some_and(|other| other == *name))
                    .map(|index| (index, siblings[index]));
                let others: Vec<NodeId> = siblings
                    .iter()
                    .filter(|sibling| *sibling != id)
                    .filter(|sibling| {
                        named(sibling).is_some_and(|other| original_of(&other) == Some(name))
                    })
                    .copied()
                    .collect();
                if let Some((index, original)) = original {
                    let place = |layer: NodeId| edit.world_bounds(layer).origin();
                    let delta = place(original) - place(*id);
                    edit.move_by([*id], delta);
                    edit.move_to(*id, *parent, index);
                    edit.remove(original);
                }
                for other in others {
                    edit.remove(other);
                }
                edit.update(*id, |node| node.name.clone_from(name));
            }
        });
        context.select(kept.iter().map(|(id, _, _)| *id));
        Ok(())
    }
}
