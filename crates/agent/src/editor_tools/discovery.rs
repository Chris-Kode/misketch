//! How Claude finds the commands that have no tool of their own: the full
//! contract of the ones it names, and every id for those it cannot guess.
//! Whatever is read stays in the conversation, so the list is ids alone, and
//! a wrong guess is answered in the same call.

use misketch_editor::{CommandInfo, CommandKind};
use serde_json::{Map, Value, json};

use super::{find_command, links, schema};
use crate::tools::{Tool, ToolOutput};

pub(super) const DESCRIBE_COMMANDS: &str = "describe_commands";

/// The `describe_commands` tool.
pub(super) fn tool() -> Tool {
    Tool::new(
        DESCRIBE_COMMANDS,
        "Describes misketch commands for run_commands. With `commands`: their full descriptions and argument \
         schemas; ask for the ids you expect (`variable.bind`, `page.create`), and those that do not exist are \
         answered with close ones. Without arguments: every command id by category, for when you cannot guess \
         one.",
        json!({
            "type": "object",
            "properties": {
                "commands": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Command ids to describe, such as [\"auto_layout.set\", \"effect.add\"]."
                }
            }
        }),
    )
    .read_only()
}

/// Answers a `describe_commands` call over the commands in `catalog`. Ids
/// that name no command do not hide the ones that do; the call fails only
/// when none of them exists.
pub(super) fn describe(catalog: &'static [CommandInfo], arguments: &Value) -> ToolOutput {
    let ids: Vec<&str> = arguments
        .get("commands")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if ids.is_empty() {
        return ToolOutput::text(every_id(catalog));
    }
    let mut described = Map::new();
    let mut missing = Vec::new();
    for id in ids {
        match find_command(catalog, id) {
            Some(info) => {
                let (description, arguments) = links::contract(info);
                described.insert(
                    info.id.to_owned(),
                    json!({ "description": description, "arguments": schema::compact(&arguments) }),
                );
            }
            None => missing.push(id),
        }
    }
    if described.is_empty() {
        return ToolOutput::error(unknown(catalog, &missing));
    }
    let output = ToolOutput::text(Value::Object(described).to_string());
    if missing.is_empty() {
        output
    } else {
        output.with_text(unknown(catalog, &missing))
    }
}

/// What to tell Claude about `ids`, which name no command: the ids close to
/// them, or every id when one of them is close to none.
pub(super) fn unknown(catalog: &'static [CommandInfo], ids: &[&str]) -> String {
    let named: Vec<String> = ids.iter().map(|id| format!("`{id}`")).collect();
    let named = named.join(", ");
    let close: Vec<Vec<&str>> = ids.iter().map(|id| close_to(catalog, id)).collect();
    if close.iter().any(Vec::is_empty) {
        return format!(
            "No command {named}. Every command id:\n{}",
            every_id(catalog)
        );
    }
    let mut close = close.concat();
    close.sort_unstable();
    close.dedup();
    format!("No command {named}. Close ids: {}.", close.join(", "))
}

/// The ids whose family (the part before the `.`) shares a word with `id`:
/// `variable_collection.create` is close to `variable.bind` and to
/// `collection.create`.
fn close_to(catalog: &'static [CommandInfo], id: &str) -> Vec<&'static str> {
    let words: Vec<&str> = id.split(['.', '_']).collect();
    offered(catalog)
        .map(|info| info.id)
        .filter(|known| {
            known
                .split_once('.')
                .is_some_and(|(family, _)| family.split('_').any(|word| words.contains(&word)))
        })
        .collect()
}

/// The commands Claude can run: all but the host's own.
fn offered(catalog: &'static [CommandInfo]) -> impl Iterator<Item = &'static CommandInfo> {
    catalog.iter().filter(|info| info.kind != CommandKind::Host)
}

/// Every offered id, one line per category, in catalog order, so that
/// families (auto layout, components, styles, variables) read as one block.
fn every_id(catalog: &'static [CommandInfo]) -> String {
    let mut categories: Vec<(String, Vec<&str>)> = Vec::new();
    for info in offered(catalog) {
        let category = serde_json::to_value(info.category)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        match categories.iter_mut().find(|(name, _)| *name == category) {
            Some((_, ids)) => ids.push(info.id),
            None => categories.push((category, vec![info.id])),
        }
    }
    let lines: Vec<String> = categories
        .into_iter()
        .map(|(category, ids)| format!("[{category}] {}", ids.join(", ")))
        .collect();
    lines.join("\n")
}
