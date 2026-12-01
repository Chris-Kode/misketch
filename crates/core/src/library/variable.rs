//! Variables: typed values with one value per mode, grouped in collections.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{ModeId, VariableId};
use crate::Color;

/// A group of variables that share a set of modes (such as `Light` and
/// `Dark`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VariableCollection {
    /// The collection's name.
    pub name: String,
    /// The modes, in order; the first is the default. Never empty.
    pub modes: Vec<Mode>,
    /// The order variables are listed in. Variables missing from this list
    /// are listed after the others, oldest first; ids of deleted variables
    /// are ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variable_order: Vec<VariableId>,
}

impl VariableCollection {
    /// The default mode: the first one.
    pub fn default_mode(&self) -> Option<ModeId> {
        self.modes.first().map(|mode| mode.id)
    }

    /// Whether the collection has a mode with this id.
    pub fn has_mode(&self, mode: ModeId) -> bool {
        self.modes.iter().any(|candidate| candidate.id == mode)
    }
}

/// One mode of a collection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mode {
    /// Identifies the mode within the document.
    pub id: ModeId,
    /// The mode's name, such as `Dark`.
    pub name: String,
}

/// A named value that nodes can be bound to, with a value per mode of its
/// collection. Names use `/` for grouping.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Variable {
    /// The variable's name; `/` separates groups.
    pub name: String,
    /// Documentation shown wherever the variable is offered.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The collection the variable belongs to. Never changes.
    pub collection: super::CollectionId,
    /// The type of value. Never changes.
    #[serde(rename = "type")]
    pub kind: VariableKind,
    /// The value in each mode. A mode without a value uses the default
    /// mode's value.
    pub values: BTreeMap<ModeId, VariableValue>,
}

/// The type of a variable's values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum VariableKind {
    Color,
    Number,
    String,
    Boolean,
}

/// A variable's value in one mode: a concrete value, or another variable's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VariableValue {
    /// A color.
    Color(Color),
    /// A number (pixels for sizes, 0.0–1.0 for opacity, 100–900 for font
    /// weights).
    Number(f64),
    /// Text.
    String(String),
    /// A flag.
    Boolean(bool),
    /// Whatever the named variable resolves to (in the mode chosen for its
    /// own collection). It must have the same type.
    Alias(VariableId),
}

impl VariableValue {
    /// The type of a concrete value; `None` for an alias.
    pub fn kind(&self) -> Option<VariableKind> {
        match self {
            VariableValue::Color(_) => Some(VariableKind::Color),
            VariableValue::Number(_) => Some(VariableKind::Number),
            VariableValue::String(_) => Some(VariableKind::String),
            VariableValue::Boolean(_) => Some(VariableKind::Boolean),
            VariableValue::Alias(_) => None,
        }
    }

    /// The neutral value of a type, used when nothing else resolves.
    pub fn default_of(kind: VariableKind) -> Self {
        match kind {
            VariableKind::Color => VariableValue::Color(Color::BLACK),
            VariableKind::Number => VariableValue::Number(0.0),
            VariableKind::String => VariableValue::String(String::new()),
            VariableKind::Boolean => VariableValue::Boolean(false),
        }
    }
}

impl Variable {
    /// The value set for `mode`, or else the value of the first of
    /// `modes` that has one.
    pub(crate) fn value_in(&self, mode: ModeId, modes: &[super::Mode]) -> Option<&VariableValue> {
        self.values.get(&mode).or_else(|| {
            modes
                .iter()
                .find_map(|candidate| self.values.get(&candidate.id))
        })
    }
}
