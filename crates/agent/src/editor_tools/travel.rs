//! Where an edit will land, so the agent's cursor can get there first
//! (DESIGN.md §9, "Agent cursors travel").

use std::time::Duration;

use kurbo::{Point, Rect, Vec2};
use misketch_core::NodeId;
use misketch_editor::{ActorId, Editor};
use serde_json::Value;

/// Travel time to a target next to the cursor, and to one far away.
const SHORTEST_TRAVEL_MS: f64 = 120.0;
const LONGEST_TRAVEL_MS: f64 = 240.0;
/// Screen distance at and beyond which travel takes the longest time.
const FAR_SCREEN_PIXELS: f64 = 800.0;
/// Below this screen distance the cursor is already there.
const NEAR_SCREEN_PIXELS: f64 = 4.0;

/// Argument fields that name existing layers to act on or put things in.
const TARGET_FIELDS: &[&str] = &["layers", "layer", "parent", "target", "ids"];

/// Where one edit will happen on the actor's page.
#[derive(Clone, Copy, Debug)]
pub(super) struct Target {
    pub(super) bounds: Rect,
    /// How many layers the edit names or creates, for the batch rule.
    pub(super) layer_count: usize,
}

/// The page area an edit by `actor` with these arguments will touch, if it
/// can be told before running it: the layers it names, the place it creates
/// layers at, or else the actor's selection when the command acts on the
/// selection by default.
pub(super) fn target(
    editor: &Editor,
    actor: ActorId,
    schema: &Value,
    arguments: &Value,
) -> Option<Target> {
    let acting = editor.actor(actor)?;
    let document = editor.document();
    let on_page = |id: &NodeId| document.page_of(*id) == Some(acting.page);

    let mut named: Vec<NodeId> = Vec::new();
    for field in TARGET_FIELDS {
        collect_ids(arguments.get(*field), &mut named);
    }
    named.retain(on_page);

    let origin = arguments
        .get("parent")
        .and_then(Value::as_u64)
        .map(NodeId)
        .filter(|parent| on_page(parent) && *parent != acting.page)
        .map(|parent| document.world_bounds(parent).origin().to_vec2())
        .unwrap_or(Vec2::ZERO);
    let created = placed_rects(arguments, origin);
    if let Some(bounds) = union(created.iter().copied()) {
        return Some(Target {
            bounds,
            layer_count: created.len(),
        });
    }
    if !named.is_empty() {
        return document
            .bounds_of(named.iter().copied())
            .map(|bounds| Target {
                bounds,
                layer_count: named.len(),
            });
    }
    let acts_on_selection = schema
        .get("properties")
        .and_then(|properties| properties.get("layers"))
        .is_some_and(|layers| {
            arguments.get("layers").is_none_or(Value::is_null) && !is_spec_list(layers)
        });
    if acts_on_selection && !acting.selection.is_empty() {
        return document
            .bounds_of(acting.selection.iter().copied())
            .map(|bounds| Target {
                bounds,
                layer_count: acting.selection.len(),
            });
    }
    None
}

/// Moves the actor's cursor to `bounds` and returns how long to wait so the
/// person sees it arrive before the change: 120 to 240 ms by distance, or
/// nothing if it is already there.
pub(super) fn move_cursor(editor: &mut Editor, actor: ActorId, bounds: Rect) -> Duration {
    let Some(acting) = editor.actor(actor) else {
        return Duration::ZERO;
    };
    let viewport = acting.viewport;
    let destination = bounds.center();
    let start = acting.cursor.unwrap_or(viewport.center);
    let screen_distance = (destination - start).hypot() * viewport.zoom;
    if screen_distance < NEAR_SCREEN_PIXELS {
        return Duration::ZERO;
    }
    let arguments = serde_json::json!({ "x": destination.x, "y": destination.y });
    if editor
        .run_json(actor, "presence.set_cursor", arguments)
        .is_err()
    {
        return Duration::ZERO;
    }
    let share = (screen_distance / FAR_SCREEN_PIXELS).min(1.0);
    Duration::from_millis(
        (SHORTEST_TRAVEL_MS + share * (LONGEST_TRAVEL_MS - SHORTEST_TRAVEL_MS)) as u64,
    )
}

/// The rectangles that creation arguments place layers at: a flattened
/// `x`/`y`/`width`/`height`, or each top-level spec of a `layers` list.
fn placed_rects(arguments: &Value, origin: Vec2) -> Vec<Rect> {
    if let Some(rect) = placed_rect(arguments, origin) {
        return vec![rect];
    }
    arguments
        .get("layers")
        .and_then(Value::as_array)
        .map(|specs| {
            specs
                .iter()
                .filter_map(|spec| placed_rect(spec, origin))
                .collect()
        })
        .unwrap_or_default()
}

fn placed_rect(value: &Value, origin: Vec2) -> Option<Rect> {
    let number = |field: &str| value.get(field).and_then(Value::as_f64);
    let corner = Point::new(number("x")?, number("y")?) + origin;
    let size = kurbo::Size::new(
        number("width").unwrap_or(0.0),
        number("height").unwrap_or(0.0),
    );
    Some(Rect::from_origin_size(corner, size))
}

fn collect_ids(value: Option<&Value>, ids: &mut Vec<NodeId>) {
    match value {
        Some(Value::Number(number)) => ids.extend(number.as_u64().map(NodeId)),
        Some(Value::Array(items)) => items.iter().for_each(|item| collect_ids(Some(item), ids)),
        _ => {}
    }
}

/// Whether a `layers` property holds layer specs (objects) rather than ids.
fn is_spec_list(schema: &Value) -> bool {
    schema
        .get("items")
        .is_some_and(|items| items.get("type").and_then(Value::as_str) != Some("integer"))
}

/// The union of several rectangles, or `None` for none.
pub(super) fn union(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(|all, next| all.union(next))
}
