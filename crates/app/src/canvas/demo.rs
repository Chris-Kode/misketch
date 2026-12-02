//! A generated document for trying and profiling the canvas, in debug
//! builds only: run with `MISKETCH_CANVAS_DEMO=<layers>` on an empty
//! project. It adds a few frames with shapes, text and an auto layout row,
//! and `<layers>` small rectangles in a grid to load the canvas. With
//! `MISKETCH_CANVAS_AGENT` set, a stand-in agent also joins and wanders
//! over the page, reading and selecting layers, to show presence; with
//! `MISKETCH_CANVAS_VIEW=rulers,layout_grids,outlines` (any of the view
//! options), those start shown. `MISKETCH_CANVAS_CARDS=<count>` instead
//! fills the page with that many cards (auto layout frames with a shadow,
//! a gradient, two texts and a row of three chips), for profiling drags of
//! many layers.

use gpui::{App, Entity};
use serde_json::{Value, json};

use crate::session::Session;

/// Fills `session`'s first page with the demo document if it is empty and
/// `MISKETCH_CANVAS_DEMO` is set.
pub fn populate(session: &Entity<Session>, cx: &mut App) {
    populate_cards(session, cx);
    let Some(count) = std::env::var("MISKETCH_CANVAS_DEMO")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return;
    };
    let empty = {
        let document = session.read(cx).editor().document();
        document
            .canvas_pages()
            .first()
            .is_none_or(|page| document.children(*page).is_empty())
    };
    if !empty {
        return;
    }
    let mut layers = vec![
        frame(
            "Card",
            0,
            0,
            360,
            240,
            vec![
                shape("rectangle", "Header", 24, 24, 312, 48, "#1F5EFF"),
                shape("ellipse", "Avatar", 24, 96, 64, 64, "#F2662B"),
                text("Title", 104, 104, "Hello canvas", 20),
                text("Body", 104, 136, "Drag me, resize me, rotate me.", 12),
            ],
        ),
        frame(
            "Board",
            440,
            0,
            480,
            320,
            vec![
                shape("rectangle", "Sticky", 32, 32, 120, 120, "#D9A21B"),
                shape("star", "Star", 200, 40, 100, 100, "#E0709A"),
                shape("polygon", "Polygon", 330, 40, 100, 100, "#2FA9A0"),
            ],
        ),
        json!({
            "kind": "frame", "name": "Row", "x": 0, "y": 320, "width": 400, "height": 96,
            "fills": ["#FFFFFF"],
            "layout": { "direction": "horizontal", "gap": 16, "padding": 16 },
            "children": [
                shape("rectangle", "One", 0, 0, 64, 64, "#5FA868"),
                shape("rectangle", "Two", 0, 0, 64, 64, "#8E86E8"),
                shape("rectangle", "Three", 0, 0, 64, 64, "#C4835A"),
            ],
        }),
        shape("rectangle", "Loose", 480, 380, 120, 80, "#8A8478"),
        frame(
            "Tiles",
            0,
            480,
            320,
            200,
            vec![
                shape("rectangle", "A", 0, 0, 40, 40, "#5FA868"),
                shape("rectangle", "B", 0, 0, 40, 40, "#8E86E8"),
                shape("rectangle", "C", 0, 0, 40, 40, "#C4835A"),
            ],
        ),
    ];
    let columns = (count as f64).sqrt().ceil().max(1.0) as usize;
    let grid: Vec<Value> = (0..count)
        .map(|index| {
            let x = 1000 + (index % columns) as i64 * 24;
            let y = (index / columns) as i64 * 24;
            shape(
                "rectangle",
                &format!("Cell {index}"),
                x,
                y,
                16,
                16,
                "#6E9BFF",
            )
        })
        .collect();
    layers.extend(grid);
    session.update(cx, |session, cx| {
        match session.run_json("layer.create", json!({ "layers": layers }), cx) {
            Ok(created) => {
                let board = created["keys"]["Board"].clone();
                let card = created["keys"]["Card"].clone();
                let _ = session.run_json(
                    "layout_grid.add",
                    json!({ "layers": [board], "grid": {
                        "type": "columns", "count": 4, "gutter": 16, "margin": 24,
                        "color": "#FF00001A" } }),
                    cx,
                );
                let _ = session.run_json(
                    "layout_grid.add",
                    json!({ "layers": [card], "grid": {
                        "type": "grid", "size": 8, "color": "#1F5EFF1A" } }),
                    cx,
                );
                let tiles = created["keys"]["Tiles"].clone();
                let sticky = created["keys"]["Sticky"].clone();
                let _ = session.run_json(
                    "dev_status.set",
                    json!({ "layers": [card], "status": "ready_for_dev" }),
                    cx,
                );
                let _ = session.run_json(
                    "annotation.add",
                    json!({ "layers": [sticky], "text": "Use the warm sticky color for drafts.",
                        "properties": ["width", "fill"] }),
                    cx,
                );
                let _ = session.run_json(
                    "effect.add",
                    json!({ "layers": [board], "effect": { "type": "background_blur", "radius": 12,
                        "progressive": { "start": [0.5, 0.2], "end": [0.5, 0.8] } } }),
                    cx,
                );
                let _ = session.run_json(
                    "grid.set",
                    json!({ "layers": [tiles], "column_gap": 8, "row_gap": 8,
                        "columns": [{ "type": "fill", "value": 1 },
                            { "type": "fill", "value": 1 }, { "type": "fill", "value": 1 }],
                        "rows": [{ "type": "fill", "value": 1 }, { "type": "fill", "value": 1 }] }),
                    cx,
                );
                let _ = session.run_json(
                    "flow.add",
                    json!({ "start": card, "name": "Onboarding" }),
                    cx,
                );
            }
            Err(error) => eprintln!("misketch: demo document failed: {error}"),
        }
        let _ = session.run_json("selection.clear", Value::Null, cx);
        let _ = session.run_json("view.zoom_to_fit", Value::Null, cx);
        if std::env::var_os("MISKETCH_CANVAS_VIEW").is_some() {
            for option in std::env::var("MISKETCH_CANVAS_VIEW")
                .unwrap_or_default()
                .split(',')
            {
                let _ = session.run_json(
                    "view.set_option",
                    json!({ "option": option, "enabled": true }),
                    cx,
                );
            }
        }
    });
    if std::env::var_os("MISKETCH_CANVAS_AGENT").is_some() {
        wander(session.read(cx).remote());
    }
}

/// A stand-in agent that visits the page's top-level layers in turn,
/// reading one, then selecting it.
fn wander(remote: crate::session::RemoteEditor) {
    use misketch_editor::commands::{PresenceSetCursor, PresenceSetStatus, SelectionSet};
    use misketch_editor::{ActorKind, Status};

    std::thread::spawn(move || {
        let Some(agent) = remote.call(|editor| editor.join(ActorKind::Agent, "Claude")) else {
            return;
        };
        for step in 0usize.. {
            std::thread::sleep(std::time::Duration::from_millis(900));
            let alive = remote.call(move |editor| {
                let document = editor.document();
                let Some(page) = editor.actor(agent).map(|actor| actor.page) else {
                    return;
                };
                let layers = document.children(page).to_vec();
                let Some(layer) = layers.get((step / 2) % layers.len().max(1)).copied() else {
                    return;
                };
                let center = document.world_bounds(layer).center();
                let _ = editor.run(
                    agent,
                    PresenceSetCursor {
                        x: Some(center.x),
                        y: Some(center.y),
                    },
                );
                let status = if step % 2 == 0 {
                    Status::Reading {
                        layers: vec![layer],
                    }
                } else {
                    let _ = editor.run(
                        agent,
                        SelectionSet {
                            layers: vec![layer],
                        },
                    );
                    Status::Editing
                };
                let _ = editor.run(agent, PresenceSetStatus { status });
            });
            if alive.is_none() {
                return;
            }
        }
    });
}

fn frame(name: &str, x: i64, y: i64, width: i64, height: i64, children: Vec<Value>) -> Value {
    json!({
        "kind": "frame", "name": name, "x": x, "y": y, "width": width, "height": height,
        "fills": ["#FFFFFF"], "corner_radius": 16, "children": children,
    })
}

fn shape(kind: &str, name: &str, x: i64, y: i64, width: i64, height: i64, fill: &str) -> Value {
    json!({
        "kind": kind, "name": name, "x": x, "y": y, "width": width, "height": height,
        "fills": [fill],
    })
}

fn text(name: &str, x: i64, y: i64, characters: &str, size: i64) -> Value {
    json!({
        "kind": "text", "name": name, "x": x, "y": y, "characters": characters,
        "font_size": size, "fills": ["#17140F"],
    })
}

/// Fills an empty first page with `MISKETCH_CANVAS_CARDS` cards in a grid.
fn populate_cards(session: &Entity<Session>, cx: &mut App) {
    let Some(count) = std::env::var("MISKETCH_CANVAS_CARDS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return;
    };
    let empty = {
        let document = session.read(cx).editor().document();
        document
            .canvas_pages()
            .first()
            .is_none_or(|page| document.children(*page).is_empty())
    };
    if !empty {
        return;
    }
    let columns = (count as f64).sqrt().ceil().max(1.0) as usize;
    let cards: Vec<Value> = (0..count)
        .map(|index| {
            let x = (index % columns) as i64 * 260;
            let y = (index / columns) as i64 * 300;
            let chip = |name: &str, fill: &str| {
                json!({ "kind": "rectangle", "name": name, "width": 48, "height": 20,
                    "fills": [fill], "corner_radius": 10 })
            };
            json!({
                "kind": "frame", "name": format!("Card {index}"), "x": x, "y": y,
                "width": 220, "fills": ["#FFFFFF"], "corner_radius": 12,
                "layout": { "direction": "vertical", "gap": 8, "padding": 12 },
                "effects": [{ "type": "drop_shadow", "color": "#0000002E", "x": 0, "y": 4,
                    "blur": 12 }],
                "children": [
                    { "kind": "rectangle", "name": "Cover", "width": 196, "height": 96,
                      "fills": [{ "type": "gradient", "gradient": "linear",
                        "stops": [{ "position": 0, "color": "#1F5EFF" },
                                  { "position": 1, "color": "#E0709A" }],
                        "start": [0, 0], "end": [1, 1] }] },
                    { "kind": "text", "name": "Title", "characters": format!("Card {index}"),
                      "font_size": 16, "fills": ["#17140F"] },
                    { "kind": "text", "name": "Body", "characters": "A short description.",
                      "font_size": 12, "fills": ["#5C574D"] },
                    { "kind": "frame", "name": "Chips", "fills": [],
                      "layout": { "direction": "horizontal", "gap": 6 },
                      "children": [chip("A", "#5FA868"), chip("B", "#8E86E8"),
                                   chip("C", "#C4835A")] },
                ],
            })
        })
        .collect();
    session.update(cx, |session, cx| {
        if let Err(error) = session.run_json("layer.create", json!({ "layers": cards }), cx) {
            eprintln!("misketch: demo cards failed: {error}");
        }
        let _ = session.run_json("selection.clear", Value::Null, cx);
        let _ = session.run_json("view.zoom_to_fit", Value::Null, cx);
    });
}
