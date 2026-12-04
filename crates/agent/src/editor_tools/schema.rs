//! Shrinks the editor's argument schemas for the model: the same contract in
//! a fraction of the tokens.

use serde_json::{Map, Value};

/// Returns `schema` without what the model does not need: `null` alternatives
/// for optional fields (being absent from `required` already says that),
/// titles and meta keys.
pub(super) fn compact(schema: &Value) -> Value {
    match schema {
        Value::Object(object) => compact_object(object),
        Value::Array(items) => Value::Array(items.iter().map(compact).collect()),
        other => other.clone(),
    }
}

/// `schema` without any description but those of the arguments named in
/// `keep`, for a tool whose other arguments another tool already explains.
pub(super) fn without_descriptions(schema: &Value, keep: &[&str]) -> Value {
    let mut stripped = strip_descriptions(schema);
    for name in keep {
        if let Some(description) = schema["properties"][name].get("description") {
            stripped["properties"][name]["description"] = description.clone();
        }
    }
    stripped
}

fn strip_descriptions(schema: &Value) -> Value {
    match schema {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(keyword, _)| keyword.as_str() != "description")
                .map(|(keyword, value)| {
                    let value = match value {
                        Value::Object(named) if holds_names(keyword) => {
                            each_member(named, strip_descriptions)
                        }
                        other => strip_descriptions(other),
                    };
                    (keyword.clone(), value)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(strip_descriptions).collect()),
        other => other.clone(),
    }
}

fn compact_object(object: &Map<String, Value>) -> Value {
    // `anyOf: [X, {type: null}]` is how an optional field is written; keep X
    // with the field's own description.
    if let Some(Value::Array(alternatives)) = object.get("anyOf") {
        let kept: Vec<&Value> = alternatives
            .iter()
            .filter(|alternative| !is_null_type(alternative))
            .collect();
        if kept.len() == 1 && kept.len() < alternatives.len() {
            let mut merged = match compact(kept[0]) {
                Value::Object(inner) => inner,
                other => return other,
            };
            for (key, value) in object {
                if key == "anyOf" || is_dropped_key(key) {
                    continue;
                }
                // The field's description says what it is for; the type's own
                // description may say how to write it. Keep both.
                let value = match (key.as_str(), merged.get(key), compact(value)) {
                    ("description", Some(Value::String(inner)), Value::String(outer)) => {
                        Value::String(format!("{outer} {inner}"))
                    }
                    (_, _, value) => value,
                };
                merged.insert(key.clone(), value);
            }
            return Value::Object(merged);
        }
    }
    let mut compacted = Map::new();
    for (key, value) in object {
        if is_dropped_key(key) {
            continue;
        }
        let value = match (key.as_str(), value) {
            (keyword, Value::Object(named)) if holds_names(keyword) => each_member(named, compact),
            ("type", Value::Array(types)) => {
                let kept: Vec<Value> = types
                    .iter()
                    .filter(|kind| kind.as_str() != Some("null"))
                    .cloned()
                    .collect();
                match kept.len() {
                    1 => kept[0].clone(),
                    _ => Value::Array(kept),
                }
            }
            // `null` as an allowed constant of an optional enum.
            ("enum", Value::Array(values)) => Value::Array(
                values
                    .iter()
                    .filter(|value| !value.is_null())
                    .cloned()
                    .collect(),
            ),
            ("description", Value::String(text)) => {
                Value::String(text.split_whitespace().collect::<Vec<_>>().join(" "))
            }
            (_, value) => compact(value),
        };
        compacted.insert(key.clone(), value);
    }
    Value::Object(compacted)
}

/// Whether `keyword`'s members are keyed by names (of properties, of types)
/// rather than keywords, so a property called `format` is not taken for one.
fn holds_names(keyword: &str) -> bool {
    matches!(keyword, "properties" | "$defs")
}

/// `named` with `apply` run on each member's schema, every name kept.
fn each_member(named: &Map<String, Value>, apply: impl Fn(&Value) -> Value) -> Value {
    Value::Object(
        named
            .iter()
            .map(|(name, schema)| (name.clone(), apply(schema)))
            .collect(),
    )
}

fn is_null_type(schema: &Value) -> bool {
    schema.get("type").and_then(Value::as_str) == Some("null")
        || schema.get("const").is_some_and(Value::is_null)
            && schema.as_object().is_some_and(|object| object.len() == 1)
}

fn is_dropped_key(key: &str) -> bool {
    matches!(key, "$schema" | "title" | "default" | "format")
}
