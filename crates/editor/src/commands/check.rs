//! The design check as a command, for the person's review panel and the
//! agent alike.

use misketch_core::{Finding, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<DesignCheck>();
}

/// Checks your page for problems that can be measured.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct DesignCheck {
    /// Report only problems in these layers and what they contain. Omit to
    /// check the whole page.
    #[serde(default)]
    pub layers: Vec<NodeId>,
}

impl Command for DesignCheck {
    type Output = Vec<Finding>;
    const ID: &'static str = "design.check";
    const LABEL: &'static str = "Check design";
    const DESCRIPTION: &'static str = "Checks your current page and returns what is wrong, layer by layer: text with too little contrast against its background (WCAG 4.5:1, 3:1 for large text), text that overflows its box or is cut by a clipping frame, buttons and hotspots smaller than 44 × 44px, solid colors that are not one of the file's color variables or styles, and, in containers without auto layout, edges a few pixels off and nearly even gaps. Run it again after fixing to confirm.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Finding>, CommandError> {
        let page = context.actor().page;
        Ok(context.document().check_design(page, &self.layers))
    }
}
