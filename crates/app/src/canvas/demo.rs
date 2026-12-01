//! A generated document for trying and profiling the canvas, in debug
//! builds only: run with `MISKETCH_CANVAS_DEMO=<layers>` on an empty
//! project. It adds a few frames with shapes, text and an auto layout row,
//! and `<layers>` small rectangles in a grid to load the canvas.

use gpui::{App, Entity};
use serde_json::{Value, json};

use crate::session::Session;

/// Fills `session`'s first page with the demo document if it is empty and
/// `MISKETCH_CANVAS_DEMO` is set.
pub fn populate(session: &Entity<Session>, cx: &mut App) {
    let Some(count) = std::env::var("MISKETCH_CANVAS_DEMO")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return;
    };
    let empty = {
        let document = session.read(cx).editor().document();
        document
            .pages()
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
        if let Err(error) = session.run_json("layer.create", json!({ "layers": layers }), cx) {
            eprintln!("misketch: demo document failed: {error}");
        }
        let _ = session.run_json("selection.clear", Value::Null, cx);
        let _ = session.run_json("view.zoom_to_fit", Value::Null, cx);
    });
}

fn frame(name: &str, x: i64, y: i64, width: i64, height: i64, children: Vec<Value>) -> Value {
    json!({
        "kind": "frame", "name": name, "x": x, "y": y, "width": width, "height": height,
        "fills": ["#FFFFFF"], "children": children,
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
