//! The table of every command, built once: metadata, JSON schemas and the
//! JSON entry point of each command.

use std::collections::HashMap;
use std::sync::LazyLock;

use schemars::generate::SchemaSettings;
use serde_json::{Map, Value};

use crate::command::Context;
use crate::{Actor, Command, CommandError, CommandInfo, CommandKind, Editor};

/// What the editor needs to know to execute any command.
#[derive(Clone, Copy)]
pub(crate) struct Meta {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) kind: CommandKind,
}

impl Meta {
    pub(crate) fn of<C: Command>() -> Self {
        Self {
            id: C::ID,
            label: C::LABEL,
            kind: C::KIND,
        }
    }
}

type RunJson = fn(&mut Context, Value) -> Result<Value, CommandError>;

/// One registered command.
pub(crate) struct Registered {
    pub(crate) meta: Meta,
    pub(crate) run: RunJson,
    pub(crate) is_enabled: fn(&Editor, &Actor) -> bool,
    schema: Value,
}

/// Collects commands; each command module adds its own.
pub(crate) struct Registry {
    commands: Vec<Registered>,
    infos: Vec<CommandInfo>,
    index: HashMap<&'static str, usize>,
}

impl Registry {
    /// Adds a command.
    ///
    /// # Panics
    ///
    /// Panics if two commands share an id: ids must be unique.
    pub(crate) fn add<C: Command>(&mut self) {
        let mut schema = arguments_schema::<C>();
        note_layers_alias(&mut schema);
        let previous = self.index.insert(C::ID, self.commands.len());
        assert!(previous.is_none(), "two commands have the id {}", C::ID);
        self.commands.push(Registered {
            meta: Meta::of::<C>(),
            run: run_json::<C>,
            is_enabled: C::is_enabled,
            schema: schema.clone(),
        });
        self.infos.push(CommandInfo {
            id: C::ID,
            label: C::LABEL,
            description: C::DESCRIPTION,
            category: C::CATEGORY,
            kind: C::KIND,
            shortcuts: C::SHORTCUTS,
            arguments: schema,
        });
    }
}

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    let mut registry = Registry {
        commands: Vec::new(),
        infos: Vec::new(),
        index: HashMap::new(),
    };
    crate::commands::register(&mut registry);
    registry
});

/// Every command's metadata, in registration order.
pub(crate) fn infos() -> &'static [CommandInfo] {
    &REGISTRY.infos
}

/// The command with the given id.
pub(crate) fn find(id: &str) -> Option<&'static Registered> {
    REGISTRY
        .index
        .get(id)
        .map(|index| &REGISTRY.commands[*index])
}

/// Normalizes JSON arguments (`null` means none) and rejects fields the
/// command does not have, so a typo is reported instead of ignored.
pub(crate) fn check_arguments(
    command: &Registered,
    arguments: Value,
) -> Result<Value, CommandError> {
    let mut arguments = match arguments {
        Value::Null => Value::Object(Map::new()),
        other => other,
    };
    accept_layers_alias(command, &mut arguments)?;
    let mut unknown = Vec::new();
    let definitions = command.schema.get("$defs");
    unknown_fields(&arguments, &command.schema, definitions, "", &mut unknown);
    if unknown.is_empty() {
        return Ok(arguments);
    }
    Err(CommandError::InvalidArguments {
        command: command.meta.id,
        reason: format!("unknown field {}", unknown.join(", ")),
    })
}

/// Whether a command's schema takes one `layer` and no `layers`.
fn takes_one_layer(schema: &Value) -> bool {
    let properties = &schema["properties"];
    properties.get("layer").is_some() && properties.get("layers").is_none()
}

/// Tells the agent, in the `layer` argument's description, that `layers`
/// works too, since most commands take `layers`.
fn note_layers_alias(schema: &mut Value) {
    if !takes_one_layer(schema) {
        return;
    }
    let layer = &mut schema["properties"]["layer"];
    let description = layer["description"].as_str().unwrap_or_default().to_owned();
    layer["description"] = Value::String(
        format!("{description} `layers` with one id is accepted too.")
            .trim()
            .to_owned(),
    );
}

/// Lets a command that takes one `layer` be called with `layers` holding
/// one id (or a bare id), as most commands are.
fn accept_layers_alias(command: &Registered, arguments: &mut Value) -> Result<(), CommandError> {
    if !takes_one_layer(&command.schema) {
        return Ok(());
    }
    let Some(fields) = arguments.as_object_mut() else {
        return Ok(());
    };
    if fields.contains_key("layer") {
        return Ok(());
    }
    let Some(layers) = fields.remove("layers") else {
        return Ok(());
    };
    let layer = match layers {
        Value::Array(mut ids) if ids.len() <= 1 => ids.pop(),
        Value::Array(ids) => {
            return Err(CommandError::InvalidArguments {
                command: command.meta.id,
                reason: format!(
                    "it reads one layer at a time and `layers` has {}; pass one id as `layer` and call it once per layer",
                    ids.len()
                ),
            });
        }
        Value::Null => None,
        id => Some(id),
    };
    if let Some(layer) = layer {
        fields.insert("layer".into(), layer);
    }
    Ok(())
}

fn run_json<C: Command>(context: &mut Context, arguments: Value) -> Result<Value, CommandError> {
    let command: C =
        serde_json::from_value(arguments).map_err(|error| CommandError::InvalidArguments {
            command: C::ID,
            reason: error.to_string(),
        })?;
    let output = command.run(context)?;
    serde_json::to_value(output).map_err(|error| {
        CommandError::failed(format!(
            "{} ran but its result could not be encoded: {error}",
            C::ID
        ))
    })
}

fn arguments_schema<C: Command>() -> Value {
    let generator = SchemaSettings::draft2020_12().into_generator();
    let schema = generator.into_root_schema_for::<C>();
    let mut schema = schema.to_value();
    if let Some(object) = schema.as_object_mut() {
        // The command's own description and id say this better than the
        // Rust type's name and doc comment.
        for key in ["$schema", "title", "description"] {
            object.remove(key);
        }
    }
    compact(&mut schema);
    schema
}

/// Removes what a language model does not need from a generated schema:
/// number formats, the bounds implied by integer types, and per-variant
/// `oneOf` lists of plain string enums (the field descriptions already say
/// what the values mean).
fn compact(schema: &mut Value) {
    match schema {
        Value::Object(object) => {
            // Only the keyword: a property named `format` holds an object.
            if let Some(Value::String(format)) = object.get("format") {
                if format.starts_with("uint") || format.starts_with("int") {
                    object.remove("minimum");
                    object.remove("maximum");
                }
                object.remove("format");
            }
            if let Some(values) = object.get("oneOf").and_then(string_choices) {
                object.remove("oneOf");
                object.insert("type".into(), Value::String("string".into()));
                object.insert("enum".into(), Value::Array(values));
            }
            object.values_mut().for_each(compact);
        }
        Value::Array(items) => items.iter_mut().for_each(compact),
        _ => {}
    }
}

/// The values of a `oneOf` whose branches are all string constants or
/// string enums.
fn string_choices(branches: &Value) -> Option<Vec<Value>> {
    let mut values = Vec::new();
    for branch in branches.as_array()? {
        if branch.get("type")? != "string" {
            return None;
        }
        match (branch.get("const"), branch.get("enum")) {
            (Some(value), None) => values.push(value.clone()),
            (None, Some(Value::Array(choices))) => values.extend(choices.iter().cloned()),
            _ => return None,
        }
    }
    Some(values)
}

/// Collects the paths of object fields in `value` that `schema` does not
/// declare. Unions (`anyOf`, `oneOf`) are matched to the branch whose
/// constant tags fit, or skipped when no branch can be told apart.
fn unknown_fields(
    value: &Value,
    schema: &Value,
    definitions: Option<&Value>,
    path: &str,
    unknown: &mut Vec<String>,
) {
    let schema = resolve(schema, definitions);
    match value {
        Value::Object(fields) => {
            let Some(properties) = declared_properties(schema, definitions, fields) else {
                return;
            };
            for (name, field) in fields {
                let field_path = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}.{name}")
                };
                match properties.get(name.as_str()) {
                    Some(field_schema) => {
                        unknown_fields(field, field_schema, definitions, &field_path, unknown);
                    }
                    None => unknown.push(format!("`{field_path}`")),
                }
            }
        }
        Value::Array(items) => {
            let Some(item_schema) = schema
                .get("items")
                .or_else(|| any_branch_items(schema, definitions))
            else {
                return;
            };
            for (index, item) in items.iter().enumerate() {
                let item_path = format!("{path}[{index}]");
                unknown_fields(item, item_schema, definitions, &item_path, unknown);
            }
        }
        _ => {}
    }
}

/// The properties an object schema declares, merged across `allOf` and the
/// matching branch of `anyOf`/`oneOf`. `None` if the schema accepts any
/// field or the branch cannot be decided.
fn declared_properties<'a>(
    schema: &'a Value,
    definitions: Option<&'a Value>,
    fields: &Map<String, Value>,
) -> Option<HashMap<&'a str, &'a Value>> {
    let schema = resolve(schema, definitions);
    if schema
        .get("additionalProperties")
        .is_some_and(|extra| extra != &Value::Bool(false))
    {
        return None;
    }
    let mut properties = HashMap::new();
    let mut declared_any = false;
    if let Some(own) = schema.get("properties").and_then(Value::as_object) {
        declared_any = true;
        properties.extend(own.iter().map(|(name, schema)| (name.as_str(), schema)));
    }
    for branch in schema
        .get("allOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        properties.extend(declared_properties(branch, definitions, fields)?);
        declared_any = true;
    }
    for key in ["anyOf", "oneOf"] {
        let Some(branches) = schema.get(key).and_then(Value::as_array) else {
            continue;
        };
        let object_branches: Vec<&Value> = branches
            .iter()
            .map(|branch| resolve(branch, definitions))
            .filter(|branch| is_object_schema(branch, definitions))
            .collect();
        let matching: Vec<&&Value> = object_branches
            .iter()
            .filter(|branch| tags_match(branch, definitions, fields))
            .collect();
        let [branch] = matching.as_slice() else {
            return None;
        };
        properties.extend(declared_properties(branch, definitions, fields)?);
        declared_any = true;
    }
    declared_any.then_some(properties)
}

fn is_object_schema(schema: &Value, definitions: Option<&Value>) -> bool {
    let schema = resolve(schema, definitions);
    schema.get("properties").is_some()
        || schema.get("allOf").is_some()
        || schema.get("type").is_some_and(|kind| match kind {
            Value::String(kind) => kind == "object",
            Value::Array(kinds) => kinds.iter().any(|kind| kind == "object"),
            _ => false,
        })
}

/// Whether every constant-valued property of a union branch (its tag)
/// matches the given fields.
fn tags_match(branch: &Value, definitions: Option<&Value>, fields: &Map<String, Value>) -> bool {
    let branch = resolve(branch, definitions);
    let own = branch
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten();
    let nested = branch
        .get("allOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|part| resolve(part, definitions).get("properties")?.as_object())
        .flatten();
    own.chain(nested).all(|(name, schema)| {
        let schema = resolve(schema, definitions);
        let expected = schema.get("const").or_else(|| {
            schema.get("enum").and_then(|values| {
                values
                    .as_array()
                    .filter(|values| values.len() == 1)?
                    .first()
            })
        });
        let choices = schema.get("enum").and_then(Value::as_array);
        match (expected, choices) {
            (Some(expected), _) => fields.get(name) == Some(expected),
            // A tag with several values (a branch for several field-less
            // variants) matches when the given value is one of them.
            (None, Some(choices)) => fields.get(name).is_none_or(|value| choices.contains(value)),
            (None, None) => true,
        }
    })
}

fn any_branch_items<'a>(schema: &'a Value, definitions: Option<&'a Value>) -> Option<&'a Value> {
    ["anyOf", "oneOf"].iter().find_map(|key| {
        schema
            .get(*key)?
            .as_array()?
            .iter()
            .find_map(|branch| resolve(branch, definitions).get("items"))
    })
}

/// Follows a `$ref` into `$defs`.
fn resolve<'a>(schema: &'a Value, definitions: Option<&'a Value>) -> &'a Value {
    let target = schema
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix("#/$defs/"))
        .and_then(|name| definitions?.get(name));
    target.unwrap_or(schema)
}
