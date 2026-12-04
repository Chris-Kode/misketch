//! The sample project (DESIGN.md §8, *Welcome page*): two screens, a few
//! color variables and a brief to try Claude on, with some problems left in
//! for the design check to find. It is built by the same commands anyone
//! runs.

use std::path::Path;

use misketch_agent::ProjectBrief;
use misketch_core::Project;
use misketch_editor::Editor;
use serde::Deserialize;
use serde_json::{Value, json};

const TOKENS: &str = include_str!("sample/tokens.css");
const STEPS: &str = include_str!("sample/steps.json");
const BRIEF: &str = include_str!("sample/brief.md");

#[derive(Deserialize)]
struct Step {
    command: String,
    arguments: Value,
}

/// Creates the sample project in `folder`, which must be missing or empty.
///
/// # Errors
///
/// Fails with a message to show as it is.
pub fn create(folder: &Path) -> Result<(), String> {
    let mut project = Project::create(folder).map_err(|error| error.to_string())?;
    let mut editor = Editor::new(project.document().clone(), project.assets().clone());
    let you = editor.you();
    let colors = Step {
        command: "tokens.import".to_owned(),
        arguments: json!({ "text": TOKENS, "collection": "Colors" }),
    };
    let steps: Vec<Step> = serde_json::from_str(STEPS)
        .map_err(|error| format!("The sample project is damaged: {error}."))?;
    for step in std::iter::once(colors).chain(steps) {
        editor
            .run_json(you, &step.command, step.arguments)
            .map_err(|error| error.to_string())?;
    }
    ProjectBrief::new(folder)
        .write(BRIEF)
        .map_err(|error| format!("Could not write CLAUDE.md: {error}. Check the folder."))?;
    project
        .save(editor.document())
        .map_err(|error| error.to_string())
}
