//! Shadows, blurs, noise, texture and glass.

use misketch_core::Effect;
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::update_targets;
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<EffectAdd>();
    registry.add::<EffectSet>();
    registry.add::<EffectRemove>();
}

/// Adds an effect.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct EffectAdd {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The effect, such as `{"type": "drop_shadow", "color": "#00000040",
    /// "x": 0, "y": 4, "blur": 16}` or `{"type": "layer_blur", "radius": 8}`.
    #[schemars(schema_with = "crate::properties::effect_schema")]
    pub effect: Effect,
}

impl Command for EffectAdd {
    type Output = ();
    const ID: &'static str = "effect.add";
    const LABEL: &'static str = "Add effect";
    const DESCRIPTION: &'static str = "Adds a drop shadow, inner shadow, layer or background blur (uniform or progressive), noise, texture or glass after the existing effects of layers. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| {
            node.effects.push(self.effect.clone())
        })?;
        Ok(())
    }
}

/// Replaces one effect.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct EffectSet {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the effect in the list, from 0.
    pub index: usize,
    /// The effect that replaces it.
    #[schemars(schema_with = "crate::properties::effect_schema")]
    pub effect: Effect,
}

impl Command for EffectSet {
    type Output = ();
    const ID: &'static str = "effect.set";
    const LABEL: &'static str = "Edit effect";
    const DESCRIPTION: &'static str = "Replaces the effect at a position in layers' effect lists; layers with fewer effects are skipped. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| {
            if let Some(effect) = node.effects.get_mut(self.index) {
                *effect = self.effect.clone();
            }
        })?;
        Ok(())
    }
}

/// Removes one effect.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct EffectRemove {
    /// Layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Position of the effect in the list, from 0. Omit to remove the last.
    pub index: Option<usize>,
}

impl Command for EffectRemove {
    type Output = ();
    const ID: &'static str = "effect.remove";
    const LABEL: &'static str = "Remove effect";
    const DESCRIPTION: &'static str =
        "Removes one effect (by default the last) from layers. Returns nothing.";
    const CATEGORY: Category = Category::Style;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        update_targets(context, &self.layers, |node| {
            let index = self.index.or_else(|| node.effects.len().checked_sub(1));
            if let Some(index) = index.filter(|index| *index < node.effects.len()) {
                node.effects.remove(index);
            }
        })?;
        Ok(())
    }
}
