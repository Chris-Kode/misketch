//! Compact JSON views of the document for queries. Agents read large files
//! through these, so every view omits defaults and rounds numbers.

use kurbo::Rect;
use misketch_core::{Document, NodeId, NodeKind};
use serde_json::{Map, Value, json};

/// Every property of a layer, defaults omitted, with derived geometry: `x`,
/// `y`, `width`, `height` and `rotation` in the parent's coordinates and
/// `bounds` (`[x, y, width, height]`) in page coordinates.
pub(crate) fn properties(document: &Document, id: NodeId) -> Option<Value> {
    let node = document.node(id)?;
    let mut value = serde_json::to_value(node).ok()?;
    let object = value.as_object_mut()?;
    let transform = node.transform;
    object.remove("transform");
    object.remove("size");
    let position = node.position();
    object.insert("x".into(), json!(position.x));
    object.insert("y".into(), json!(position.y));
    object.insert("width".into(), json!(node.size.width));
    object.insert("height".into(), json!(node.size.height));
    if transform.determinant() < 0.0 {
        // A flipped layer has no plain rotation; give the full transform.
        object.insert("transform".into(), json!(transform.as_coeffs()));
    } else if node.rotation() != 0.0 {
        object.insert("rotation".into(), json!(node.rotation()));
    }
    if let Some(parent) = node.parent() {
        object.insert("parent".into(), json!(parent));
    }
    if node.kind != NodeKind::Page {
        object.insert("bounds".into(), box_of(document.world_bounds(id)));
    }
    Some(rounded(value))
}

/// A one-line summary of a layer: id, kind, name, page-space box, and the
/// flags and text that matter when scanning.
pub(crate) fn brief(document: &Document, id: NodeId) -> Option<Value> {
    let node = document.node(id)?;
    let mut object = Map::new();
    object.insert("id".into(), json!(id));
    object.insert("kind".into(), json!(node.kind));
    object.insert("name".into(), json!(node.name));
    if !matches!(node.kind, NodeKind::Page | NodeKind::Document) {
        object.insert("box".into(), box_of(document.world_bounds(id)));
    }
    if !node.visible {
        object.insert("hidden".into(), json!(true));
    }
    if node.locked {
        object.insert("locked".into(), json!(true));
    }
    if node.kind == NodeKind::Text {
        object.insert("text".into(), json!(excerpt(&node.text.characters)));
    }
    if node.layout.mode != misketch_core::LayoutMode::None {
        object.insert("layout".into(), json!(node.layout.mode));
    }
    if node.dev_status != misketch_core::DevStatus::None {
        object.insert("dev_status".into(), json!(node.dev_status));
    }
    if !node.annotations.is_empty() {
        object.insert("annotations".into(), json!(node.annotations.len()));
    }
    Some(rounded(Value::Object(object)))
}

/// A layer and its descendants as nested briefs, `depth` levels deep.
/// Layers whose children are not expanded carry `child_count` instead.
pub(crate) fn outline(document: &Document, id: NodeId, depth: usize) -> Option<Value> {
    let mut value = brief(document, id)?;
    let children = document.children(id);
    if children.is_empty() {
        return Some(value);
    }
    let object = value.as_object_mut()?;
    if depth == 0 {
        object.insert("child_count".into(), json!(children.len()));
    } else {
        let children: Vec<Value> = children
            .iter()
            .filter_map(|child| outline(document, *child, depth - 1))
            .collect();
        object.insert("children".into(), Value::Array(children));
    }
    Some(value)
}

/// `[x, y, width, height]`.
pub(crate) fn box_of(rect: Rect) -> Value {
    json!([rect.x0, rect.y0, rect.width(), rect.height()])
}

/// The first 60 characters of a text, with an ellipsis if cut.
fn excerpt(text: &str) -> String {
    const LIMIT: usize = 60;
    match text.char_indices().nth(LIMIT) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_owned(),
    }
}

/// Rounds every number to two decimals and drops `-0`, to keep results
/// short.
pub(crate) fn rounded(value: Value) -> Value {
    match value {
        Value::Number(number) => match number.as_f64() {
            Some(float) if number.is_f64() => {
                let rounded = (float * 100.0).round() / 100.0;
                let rounded = if rounded == 0.0 { 0.0 } else { rounded };
                if rounded.fract() == 0.0 && rounded.abs() < 1e15 {
                    json!(rounded as i64)
                } else {
                    json!(rounded)
                }
            }
            _ => Value::Number(number),
        },
        Value::Array(items) => Value::Array(items.into_iter().map(rounded).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, rounded(value)))
                .collect(),
        ),
        other => other,
    }
}
