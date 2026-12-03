//! Debug builds only: `MISKETCH_INSPECTOR_DEMO=<what>` fills an empty page
//! with varied layers through `layer.create` and selects some of them with
//! `selection.set`, so the inspector can be checked before the canvas can
//! select anything. `<what>` is `rectangle`, `mixed`, `frame`, `child`,
//! `text`, `line`, `gradient` or `none`; `presence` selects the rectangle
//! and has a Claude actor change its position, so its fields show
//! Claude's tag; `instance` and `main` build a component set with two
//! variants and select an instance of it, or a variant; `styled` gives the
//! rectangle a fill style; `critic-text`, `critic-frame`, `critic-boolean`
//! and `critic-image` select a text with mixed styles, an auto layout frame
//! with bound variables, a boolean, and a layer with an image fill (from
//! the PNG named by `MISKETCH_INSPECTOR_DEMO_IMAGE`). Every variant adds a
//! few local styles and variables, and links the project named by
//! `MISKETCH_INSPECTOR_DEMO_LIBRARY` as a library.

use gpui::{App, Entity};
use serde_json::{Value, json};

use crate::session::Session;

/// Builds the demo document and selection if the variable asks for it.
pub fn build(session: &Entity<Session>, cx: &mut App) {
    let Ok(what) = std::env::var("MISKETCH_INSPECTOR_DEMO") else {
        return;
    };
    session.update(cx, |session, cx| {
        let created = session.run_json(
            "layer.create",
            json!({ "layers": [
                { "kind": "frame", "key": "card", "name": "Card", "x": 0, "y": 0,
                  "width": 320, "height": 200, "corner_radius": 12,
                  "fills": ["#FFFFFF"], "strokes": ["#17140F1F"],
                  "children": [
                    { "kind": "rectangle", "key": "child", "name": "Badge", "x": 16, "y": 16,
                      "width": 64, "height": 24, "corner_radius": [4, 4, 12, 12],
                      "fills": ["#1F5EFF"] }
                  ] },
                { "kind": "frame", "key": "row", "name": "Row", "x": 0, "y": 240,
                  "layout": { "direction": "horizontal", "gap": 12, "padding": 16 },
                  "fills": ["#ECEBE6"],
                  "children": [
                    { "kind": "rectangle", "name": "A", "width": 40, "height": 40, "fills": ["#5FA868"] },
                    { "kind": "rectangle", "name": "B", "width": 40, "height": 40, "fills": ["#D9A21B"] }
                  ] },
                { "kind": "rectangle", "key": "rectangle", "name": "Rectangle", "x": 360, "y": 0,
                  "width": 120, "height": 80, "fills": ["#F2662B"], "strokes": ["#17140F"],
                  "stroke": { "weight": 2, "align": "inside" } },
                { "kind": "ellipse", "key": "gradient", "name": "Gradient", "x": 360, "y": 120,
                  "width": 100, "height": 100,
                  "fills": [{ "type": "gradient", "gradient": "linear",
                              "stops": [{ "position": 0, "color": "#1F5EFF" },
                                        { "position": 1, "color": "#E0709A" }],
                              "start": [0, 0.5], "end": [1, 0.5] }],
                  "effects": [{ "type": "drop_shadow", "color": "#00000040", "x": 0, "y": 4, "blur": 12 }] },
                { "kind": "star", "key": "star", "name": "Star", "x": 500, "y": 0,
                  "width": 80, "height": 80, "opacity": 0.5, "fills": ["#8E86E8"] },
                { "kind": "text", "key": "text", "name": "Title", "x": 360, "y": 260,
                  "characters": "Inspector", "font_size": 24, "fills": ["#17140F"] },
                { "kind": "arrow", "key": "line", "name": "Arrow", "x": 500, "y": 140, "width": 120 }
            ] }),
            cx,
        );
        let Ok(created) = created else {
            eprintln!("misketch: demo layers failed: {created:?}");
            return;
        };
        let key = |name: &str| created["keys"][name].clone();
        let styles = styles(session, cx);
        variables(session, cx);
        let selection: Vec<Value> = match what.as_str() {
            "rectangle" | "presence" | "styled" => vec![key("rectangle")],
            "mixed" => vec![key("rectangle"), key("star"), key("gradient")],
            "frame" => vec![key("row")],
            "child" => vec![key("child")],
            "text" => vec![key("text")],
            "line" => vec![key("line")],
            "gradient" => vec![key("gradient")],
            _ => Vec::new(),
        };
        if let Ok(path) = std::env::var("MISKETCH_INSPECTOR_DEMO_LIBRARY") {
            report(session.run_json("library.link", json!({ "path": path }), cx));
        }
        let _ = session.run_json("selection.set", json!({ "layers": selection }), cx);
        if let Some(subject) = what.strip_prefix("critic-") {
            critic(session, subject, &key, cx);
        }
        if what == "styled" {
            let _ = session.run_json(
                "style.apply",
                json!({ "layers": [key("rectangle")], "style": styles[1], "slot": "fills" }),
                cx,
            );
        }
        if what == "instance" || what == "main" {
            components(session, &what, cx);
        }
        if let Some(subject) = what.strip_prefix("props-") {
            component_properties(session, subject, cx);
        }
        if what == "presence" {
            let remote = session.remote();
            let rectangle = key("rectangle");
            // Remote calls wait for the main thread, so they come from
            // another one, as the agent's do.
            std::thread::spawn(move || {
                remote.call(move |editor| {
                    let claude = editor.join(misketch_editor::ActorKind::Agent, "Claude");
                    // Changes show as held while the agent's run is open.
                    editor.begin_run(claude, "Move the rectangle");
                    let _ = editor.run_json(claude, "presence.set_status", json!({ "status": { "state": "editing" } }));
                    let _ = editor.run_json(claude, "layer.set", json!({ "layers": [rectangle], "x": 380, "y": 10 }));
                });
            });
        }
    });
}

/// Two button variants combined into a set, and an instance of the first.
fn components(session: &mut Session, what: &str, cx: &mut gpui::Context<Session>) {
    let mut variant = |name: &str, x: f64, width: f64| {
        let created = session
            .run_json(
                "layer.create",
                json!({ "layers": [{ "kind": "frame", "name": name, "x": x, "y": 400,
                    "width": width, "height": 32, "corner_radius": 6, "fills": ["#1F5EFF"] }] }),
                cx,
            )
            .ok()?;
        let id = created["ids"][0].clone();
        let component = session
            .run_json("component.create", json!({ "layers": [id] }), cx)
            .ok()?;
        Some(component["id"].clone())
    };
    let (Some(small), Some(large)) = (
        variant("Size=Small", 0., 80.),
        variant("Size=Large", 120., 140.),
    ) else {
        return;
    };
    let _ = session.run_json(
        "component.combine_variants",
        json!({ "layers": [small, large] }),
        cx,
    );
    let selected = if what == "main" {
        small
    } else {
        let Ok(instance) = session.run_json(
            "instance.create",
            json!({ "component": small, "x": 0, "y": 480 }),
            cx,
        ) else {
            return;
        };
        let _ = session.run_json(
            "layer.set",
            json!({ "layers": [instance["id"]], "opacity": 0.5 }),
            cx,
        );
        instance["id"].clone()
    };
    let _ = session.run_json("selection.set", json!({ "layers": [selected] }), cx);
}

/// A Card component with properties (a boolean bound to its badge, a text
/// bound to its title, an instance swap bound to a nested icon) and an
/// exposed nested Button instance; selects an instance of it (`instance`),
/// the component (`main`), its title (`text`), its badge (`badge`) or its
/// icon (`icon`).
fn component_properties(session: &mut Session, subject: &str, cx: &mut gpui::Context<Session>) {
    let run = |session: &mut Session, cx: &mut gpui::Context<Session>, name: &str, args: Value| {
        report(session.run_json(name, args, cx)).unwrap_or(Value::Null)
    };
    let made = run(
        session,
        cx,
        "layer.create",
        json!({ "layers": [
            { "kind": "frame", "key": "card", "name": "Card", "x": 0, "y": 600, "width": 240,
              "height": 120, "fills": ["#FFFFFF"], "corner_radius": 12,
              "children": [
                { "kind": "text", "key": "title", "name": "Title", "x": 16, "y": 16,
                  "characters": "Weekly report", "font_size": 16, "fills": ["#17140F"] },
                { "kind": "rectangle", "key": "badge", "name": "Badge", "x": 200, "y": 16,
                  "width": 24, "height": 24, "corner_radius": 12, "fills": ["#F2662B"] }
              ] },
            { "kind": "star", "key": "star", "name": "Icon/Star", "x": 300, "y": 600,
              "width": 24, "height": 24, "fills": ["#17140F"] },
            { "kind": "ellipse", "key": "dot", "name": "Icon/Dot", "x": 340, "y": 600,
              "width": 24, "height": 24, "fills": ["#17140F"] }
        ] }),
    );
    let key = |name: &str| made["keys"][name].clone();
    let star = run(
        session,
        cx,
        "component.create",
        json!({ "layers": [key("star")] }),
    )["id"]
        .clone();
    let dot = run(
        session,
        cx,
        "component.create",
        json!({ "layers": [key("dot")] }),
    )["id"]
        .clone();
    let card = run(
        session,
        cx,
        "component.create",
        json!({ "layers": [key("card")] }),
    )["id"]
        .clone();
    let icon = run(
        session,
        cx,
        "instance.create",
        json!({ "component": star, "parent": card, "x": 16, "y": 80 }),
    )["id"]
        .clone();
    // A nested Button (the variant set from the `instance` demo), exposed.
    components(session, "main", cx);
    let small = session
        .editor()
        .document()
        .descendants(session.editor().document().root())
        .find(|id| {
            session
                .editor()
                .document()
                .node(*id)
                .is_some_and(|node| node.name == "Size=Small")
        });
    if let Some(small) = small {
        let button = run(
            session,
            cx,
            "instance.create",
            json!({ "component": small, "parent": card, "x": 120, "y": 76 }),
        )["id"]
            .clone();
        run(
            session,
            cx,
            "component_property.expose",
            json!({ "layers": [button] }),
        );
    }
    for (property, target, layer) in [
        (
            json!({ "name": "Show badge", "type": "boolean", "default": true }),
            "visible",
            key("badge"),
        ),
        (
            json!({ "name": "Title", "type": "text", "default": "Weekly report" }),
            "characters",
            key("title"),
        ),
        (
            json!({ "name": "Icon", "type": "instance_swap", "default": star, "preferred": [star, dot] }),
            "main_component",
            icon.clone(),
        ),
    ] {
        let name = property["name"].clone();
        let mut args = property;
        args["component"] = card.clone();
        run(session, cx, "component_property.set", args);
        run(
            session,
            cx,
            "component_property.bind",
            json!({ "layers": [layer], "target": target, "property": name }),
        );
    }
    let instance = run(
        session,
        cx,
        "instance.create",
        json!({ "component": card, "x": 0, "y": 760 }),
    )["id"]
        .clone();
    run(
        session,
        cx,
        "instance.set_property",
        json!({ "layers": [instance], "name": "Title", "value": { "type": "text", "value": "Monthly report" } }),
    );
    let selected = match subject {
        "main" => card,
        "text" => key("title"),
        "badge" => key("badge"),
        "icon" => icon,
        _ => instance,
    };
    run(
        session,
        cx,
        "selection.set",
        json!({ "layers": [selected] }),
    );
}

/// Two color styles and a text style; returns their ids.
fn styles(session: &mut Session, cx: &mut gpui::Context<Session>) -> Vec<Value> {
    let mut ids = Vec::new();
    for (name, value) in [
        (
            "Brand/Primary",
            json!({ "type": "paint", "paints": [{ "type": "solid", "color": "#1F5EFF" }] }),
        ),
        (
            "Brand/Accent",
            json!({ "type": "paint", "paints": [{ "type": "solid", "color": "#F2662B" }] }),
        ),
        (
            "Heading",
            json!({ "type": "text", "style": { "font_family": "Inter", "font_weight": 600, "font_size": 24 } }),
        ),
    ] {
        let created = session.run_json("style.create", json!({ "name": name, "value": value }), cx);
        ids.push(
            created
                .map(|created| created["id"].clone())
                .unwrap_or_default(),
        );
    }
    ids
}

/// A color collection with light and dark modes, and a spacing variable.
fn variables(session: &mut Session, cx: &mut gpui::Context<Session>) {
    let Ok(colors) = session.run_json("collection.create", json!({ "name": "Colors" }), cx) else {
        return;
    };
    let colors = colors["id"].clone();
    let _ = session.run_json(
        "mode.add",
        json!({ "collection": colors, "name": "Dark" }),
        cx,
    );
    for (name, value) in [
        ("Brand/Primary", "#1F5EFF"),
        ("Surface", "#FFFFFF"),
        ("Ink", "#17140F"),
    ] {
        let _ = session.run_json(
            "variable.create",
            json!({ "collection": colors, "name": name, "value": { "color": value } }),
            cx,
        );
    }
    if let Ok(spacing) = session.run_json("collection.create", json!({ "name": "Spacing" }), cx) {
        for (name, value) in [("space/md", 16.), ("radius/sm", 4.)] {
            let _ = session.run_json(
                "variable.create",
                json!({ "collection": spacing["id"], "name": name, "value": { "number": value } }),
                cx,
            );
        }
    }
}

/// Harder subjects for checking the panel's layout.
fn critic(
    session: &mut Session,
    subject: &str,
    key: &dyn Fn(&str) -> Value,
    cx: &mut gpui::Context<Session>,
) {
    let selected = match subject {
        "text" => {
            let text = key("text");
            report(session.run_json(
                "layer.set",
                json!({ "layers": [text], "characters": "Inspector with a much longer title" }),
                cx,
            ));
            report(session.run_json("text.set_style", json!({ "layers": [text], "start": 0, "end": 9, "font_weight": 700, "font_size": 32 }), cx));
            report(session.run_json("text.set_link", json!({ "layers": [text], "start": 0, "end": 9, "url": "https://example.com/inspector" }), cx));
            text
        }
        "frame" => {
            let row = key("row");
            let library = session.editor().document().library();
            let space = library
                .collections()
                .into_iter()
                .flat_map(|(id, _)| library.variables(id))
                .find(|(_, variable)| variable.name == "space/md")
                .map(|(id, _)| id);
            if let Some(space) = space {
                for property in ["gap", "padding/top", "padding/left"] {
                    report(session.run_json(
                        "variable.bind",
                        json!({ "layers": [row], "property": property, "variable": space }),
                        cx,
                    ));
                }
            }
            report(session.run_json(
                "layer.rename",
                json!({ "layers": [row], "name": "A frame with a long name that has to truncate" }),
                cx,
            ));
            for grid in [
                json!({ "type": "columns", "count": 12, "gutter": 20, "margin": 24, "color": "#FF000019" }),
                json!({ "type": "grid", "size": 8, "color": "#1F5EFF19" }),
            ] {
                report(session.run_json(
                    "layout_grid.add",
                    json!({ "layers": [row], "grid": grid }),
                    cx,
                ));
            }
            row
        }
        "boolean" => {
            let made = report(session.run_json(
                "boolean.create",
                json!({ "layers": [key("rectangle"), key("star")], "operation": "subtract" }),
                cx,
            ));
            made.map_or_else(|| key("rectangle"), |made| made["id"].clone())
        }
        "prototype" | "prototype-page" | "prototype-frame" => {
            let made = report(session.run_json(
                "layer.create",
                json!({ "layers": [
                    { "kind": "frame", "key": "home", "name": "Home", "x": 800, "y": 0,
                      "width": 200, "height": 360, "fills": ["#FFFFFF"],
                      "children": [
                        { "kind": "rectangle", "key": "button", "name": "Sign in button",
                          "x": 24, "y": 280, "width": 152, "height": 40, "corner_radius": 8,
                          "fills": ["#1F5EFF"] }
                      ] },
                    { "kind": "frame", "key": "details", "name": "Details", "x": 1040, "y": 0,
                      "width": 200, "height": 360, "fills": ["#ECEBE6"] },
                    { "kind": "frame", "key": "sheet", "name": "Sheet", "x": 1280, "y": 0,
                      "width": 200, "height": 160, "fills": ["#FFFFFF"] }
                ] }),
                cx,
            ));
            let Some(made) = made else { return };
            let (home, button, details) = (
                made["keys"]["home"].clone(),
                made["keys"]["button"].clone(),
                made["keys"]["details"].clone(),
            );
            report(session.run_json(
                "interaction.add",
                json!({ "layers": [button], "action": { "type": "navigate", "destination": details,
                        "transition": { "kind": { "type": "smart_animate" }, "easing": { "type": "ease_out" }, "duration_ms": 300 } } }),
                cx,
            ));
            report(session.run_json(
                "interaction.add",
                json!({ "layers": [button], "trigger": { "type": "after_delay", "delay_ms": 800 },
                        "action": { "type": "open_overlay", "overlay": made["keys"]["sheet"].clone(), "background": "#00000066" } }),
                cx,
            ));
            report(session.run_json("flow.add", json!({ "start": home, "name": "Sign in" }), cx));
            report(session.run_json("prototype.set_device", json!({ "device": "iphone_16" }), cx));
            match subject {
                "prototype-page" => {
                    report(session.run_json("selection.set", json!({ "layers": [] }), cx));
                    return;
                }
                "prototype-frame" => home,
                _ => button,
            }
        }
        "grid" | "grid-child" => {
            let made = report(session.run_json(
                "layer.create",
                json!({ "layers": [
                    { "kind": "frame", "key": "grid", "name": "Gallery", "x": 0, "y": 900,
                      "width": 360, "height": 240, "fills": ["#ECEBE6"],
                      "children": [
                        { "kind": "rectangle", "key": "a", "name": "Tile A", "width": 60, "height": 60, "fills": ["#1F5EFF"] },
                        { "kind": "rectangle", "key": "b", "name": "Tile B", "width": 60, "height": 60, "fills": ["#F2662B"] },
                        { "kind": "rectangle", "key": "c", "name": "Tile C", "width": 60, "height": 60, "fills": ["#5FA868"] },
                        { "kind": "rectangle", "key": "d", "name": "Tile D", "width": 60, "height": 60, "fills": ["#E0709A"] }
                      ] }
                ] }),
                cx,
            ));
            let Some(made) = made else { return };
            let (grid, tile) = (made["keys"]["grid"].clone(), made["keys"]["b"].clone());
            report(session.run_json(
                "grid.set",
                json!({ "layers": [grid],
                        "columns": [{ "type": "fixed", "value": 80 }, { "type": "fill", "value": 1 }, { "type": "hug" }],
                        "rows": [{ "type": "fill", "value": 1 }, { "type": "fill", "value": 2 }],
                        "column_gap": 8, "row_gap": 12 }),
                cx,
            ));
            report(session.run_json(
                "grid.place",
                json!({ "layers": [tile], "column": 1, "row": 0, "column_span": 2 }),
                cx,
            ));
            if subject == "grid-child" { tile } else { grid }
        }
        "effects" => {
            let rectangle = key("rectangle");
            for effect in [
                json!({ "type": "layer_blur", "radius": 12, "visible": true,
                        "progressive": { "start": [0.5, 0.0], "end": [0.5, 1.0], "start_radius": 0 } }),
                json!({ "type": "noise", "mode": "duo", "size": 2, "density": 0.4, "opacity": 1, "visible": true }),
                json!({ "type": "texture", "size": 6, "radius": 3, "clip_to_shape": true, "visible": true }),
                json!({ "type": "glass", "light_intensity": 0.6, "depth": 12, "dispersion": 0.2, "frost": 4, "visible": true }),
            ] {
                report(session.run_json(
                    "effect.add",
                    json!({ "layers": [rectangle], "effect": effect }),
                    cx,
                ));
            }
            rectangle
        }
        "handoff" => {
            let card = key("card");
            report(session.run_json(
                "dev_status.set",
                json!({ "layers": [card], "status": "ready_for_dev" }),
                cx,
            ));
            report(session.run_json(
                "annotation.add",
                json!({ "layers": [card], "text": "Use the card token for the corner radius",
                        "properties": ["width", "fill", "corner_radius"] }),
                cx,
            ));
            card
        }
        "many" => {
            let layers: Vec<Value> = (0..100)
                .map(|index| {
                    json!({ "kind": "rectangle", "name": format!("Tile {index}"),
                            "x": -450 + (index % 10) * 24, "y": 40 + (index / 10) * 24,
                            "width": 16, "height": 16, "fills": ["#1F5EFF"] })
                })
                .collect();
            let made = report(session.run_json("layer.create", json!({ "layers": layers }), cx));
            report(session.run_json(
                "selection.set",
                json!({ "layers": made.map(|made| made["ids"].clone()).unwrap_or_default() }),
                cx,
            ));
            return;
        }
        "image" => {
            let rectangle = key("rectangle");
            if let Ok(path) = std::env::var("MISKETCH_INSPECTOR_DEMO_IMAGE")
                && let Ok(asset) = session.insert_asset(std::path::Path::new(&path))
            {
                report(session.run_json(
                    "fill.set_image",
                    json!({ "layers": [rectangle], "index": 1, "asset": asset }),
                    cx,
                ));
            }
            rectangle
        }
        _ => return,
    };
    report(session.run_json("selection.set", json!({ "layers": [selected] }), cx));
}

/// The command's result, or `None` after printing why it failed.
fn report(result: Result<Value, impl std::fmt::Display>) -> Option<Value> {
    result
        .inspect_err(|error| eprintln!("misketch: demo command failed: {error}"))
        .ok()
}
