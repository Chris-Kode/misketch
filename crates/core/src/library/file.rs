//! The on-disk form of the library: `styles.json` and `variables.json`,
//! ordered as listed and nested so that diffs stay readable.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    CollectionId, Library, Mode, ModeId, Style, StyleId, Variable, VariableCollection, VariableId,
    VariableKind, VariableValue,
};

/// `styles.json`: every style, in list order.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct StylesFile {
    #[serde(default)]
    styles: Vec<StyleEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StyleEntry {
    id: StyleId,
    #[serde(flatten)]
    style: Style,
}

/// `variables.json`: every collection in list order, each with its modes
/// and its variables in list order.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct VariablesFile {
    #[serde(default)]
    collections: Vec<CollectionEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CollectionEntry {
    id: CollectionId,
    name: String,
    modes: Vec<Mode>,
    #[serde(default)]
    variables: Vec<VariableEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct VariableEntry {
    id: VariableId,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    description: String,
    #[serde(rename = "type")]
    kind: VariableKind,
    values: BTreeMap<ModeId, VariableValue>,
}

impl Library {
    /// The library as file contents.
    pub(crate) fn to_files(&self) -> (StylesFile, VariablesFile) {
        let styles = self
            .styles()
            .into_iter()
            .map(|(id, style)| StyleEntry {
                id,
                style: style.clone(),
            })
            .collect();
        let collections = self
            .collections()
            .into_iter()
            .map(|(id, collection)| CollectionEntry {
                id,
                name: collection.name.clone(),
                modes: collection.modes.clone(),
                variables: self
                    .variables(id)
                    .into_iter()
                    .map(|(id, variable)| VariableEntry {
                        id,
                        name: variable.name.clone(),
                        description: variable.description.clone(),
                        kind: variable.kind,
                        values: variable.values.clone(),
                    })
                    .collect(),
            })
            .collect();
        (StylesFile { styles }, VariablesFile { collections })
    }

    /// A library read from file contents (without its usage index, which
    /// the document builds). Collections without modes are skipped.
    pub(crate) fn from_files(styles: StylesFile, variables: VariablesFile) -> Self {
        let mut library = Library::default();
        let mut style_order = Vec::new();
        for entry in styles.styles {
            style_order.push(entry.id);
            library.styles.insert(entry.id, Arc::new(entry.style));
        }
        library.style_order = Arc::new(style_order);
        let mut collection_order = Vec::new();
        for entry in variables.collections {
            if entry.modes.is_empty() {
                continue;
            }
            collection_order.push(entry.id);
            let variable_order = entry.variables.iter().map(|variable| variable.id).collect();
            for variable in entry.variables {
                library.variables.insert(
                    variable.id,
                    Arc::new(Variable {
                        name: variable.name,
                        description: variable.description,
                        collection: entry.id,
                        kind: variable.kind,
                        values: variable.values,
                    }),
                );
            }
            library.collections.insert(
                entry.id,
                Arc::new(VariableCollection {
                    name: entry.name,
                    modes: entry.modes,
                    variable_order,
                }),
            );
        }
        library.collection_order = Arc::new(collection_order);
        library
    }
}
