//! Realistic stand-in data for the seams in [`crate::seams`], shown until the
//! editor, renderer and agent are wired in. Nothing here is part of the
//! product; replace each function's caller with the real source.

use gpui::SharedString;

use crate::{
    actor::Actor,
    components::field::FieldLabel,
    icons::Icon,
    seams::{
        CommandInfo, HistoryEntry, HistoryItem, InspectorField, InspectorPaint, InspectorSection,
        InspectorValue, SectionAction, ThreadMessage,
    },
};

/// The agent in the placeholder file.
pub fn claude() -> Actor {
    Actor::agent("Claude")
}

/// The person using the app, as other views would show them.
pub fn you() -> Actor {
    Actor::human("Ana", 0)
}

/// Everyone in the placeholder file, for the top bar's actor row.
pub fn actors() -> Vec<Actor> {
    vec![you(), Actor::human("Ben", 1), claude()]
}

fn entry(actor: &Actor, label: &str, time: &str) -> HistoryEntry {
    HistoryEntry {
        actor: actor.clone(),
        label: label.to_string().into(),
        time: time.to_string().into(),
    }
}

/// A few edits by the person and one agent run.
pub fn history() -> Vec<HistoryItem> {
    let ana = you();
    let claude = claude();
    vec![
        HistoryItem::Entry(entry(&ana, "Create frame", "11:52")),
        HistoryItem::Entry(entry(&ana, "Add auto layout", "11:53")),
        HistoryItem::Run {
            id: 1,
            actor: claude.clone(),
            request: "Name the layers in Hero".into(),
            time: "11:58".into(),
            entries: vec![
                entry(&claude, "Rename layer", "11:58"),
                entry(&claude, "Rename layer", "11:58"),
                entry(&claude, "Rename layer", "11:58"),
            ],
        },
        HistoryItem::Entry(entry(&ana, "Set fill", "12:01")),
        HistoryItem::Entry(entry(&ana, "Move", "12:03")),
    ]
}

/// A short exchange in the file thread.
pub fn thread() -> Vec<ThreadMessage> {
    vec![
        ThreadMessage {
            author: you(),
            time: "11:58".into(),
            text: "Name the layers in Hero after what they show.".into(),
            changes: None,
        },
        ThreadMessage {
            author: claude(),
            time: "11:58".into(),
            text: "Renamed 4 layers in Hero. The image has no alt text, so I named it Hero image."
                .into(),
            changes: Some(4),
        },
        ThreadMessage {
            author: you(),
            time: "12:04".into(),
            text: "Make the call to action match the header button.".into(),
            changes: None,
        },
    ]
}

fn number(property: &str, label: impl Into<FieldLabel>, value: f64) -> InspectorField {
    InspectorField {
        property: property.to_string().into(),
        label: label.into(),
        value: InspectorValue::Number(value),
        unit: None,
        held_by: None,
    }
}

fn section_action(icon: Icon, id: &str, label: &str, shortcut: Option<&str>) -> SectionAction {
    SectionAction {
        icon,
        command: CommandInfo {
            id: id.to_string().into(),
            label: label.to_string().into(),
            arguments: crate::keymap::NO_ARGUMENTS.into(),
            shortcut: shortcut.map(|keys| keys.to_string().into()),
            enabled: true,
        },
    }
}

/// The inspector for the selected "Sign in" button.
pub fn inspector() -> Vec<InspectorSection> {
    let mut y = number("y", "Y", 24.);
    y.held_by = Some(claude());
    let mut rotation = number("rotation", "°", 0.);
    rotation.unit = Some("°".into());
    let mut opacity = number("opacity", "%", 100.);
    opacity.unit = Some("%".into());
    let mut height = number("height", "H", 0.);
    height.value = InspectorValue::Mixed;
    vec![
        InspectorSection {
            title: "Position".into(),
            actions: vec![],
            rows: vec![
                vec![number("x", "X", 1096.), y],
                vec![rotation, number("radius", Icon::CornerRadius, 6.)],
            ],
            paints: vec![],
        },
        InspectorSection {
            title: "Layout".into(),
            actions: vec![section_action(
                Icon::AutoLayoutVertical,
                "layout.add_auto_layout",
                "Add auto layout",
                Some("shift-a"),
            )],
            rows: vec![vec![number("width", "W", 96.), height]],
            paints: vec![],
        },
        InspectorSection {
            title: "Layer".into(),
            actions: vec![],
            rows: vec![vec![opacity]],
            paints: vec![],
        },
        InspectorSection {
            title: "Fill".into(),
            actions: vec![section_action(Icon::Plus, "fill.add", "Add fill", None)],
            rows: vec![],
            paints: vec![InspectorPaint {
                color: gpui::rgb(0x2C5BE0).into(),
                hex: "2C5BE0".into(),
                opacity: 100.,
            }],
        },
    ]
}

/// The page names of the placeholder file.
pub fn pages() -> Vec<SharedString> {
    vec!["Landing page".into(), "Components".into(), "Archive".into()]
}
