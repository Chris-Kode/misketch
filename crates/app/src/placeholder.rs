//! Realistic stand-in data for the seams in [`crate::seams`], shown until the
//! editor, renderer and agent are wired in. Nothing here is part of the
//! product; replace each function's caller with the real source.

use gpui::{
    App, Bounds, IntoElement, ParentElement, SharedString, Styled, Window, point, px, size,
};

use crate::{
    actor::{Actor, SelectionMode},
    components::field::FieldLabel,
    icons::Icon,
    seams::{
        CommandInfo, CommandSource, HistoryEntry, HistoryItem, InspectorField, InspectorPaint,
        InspectorSection, InspectorValue, Layer, Presence, RecentProject, SectionAction,
        ThreadMessage,
    },
    toolbar::Tool,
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

/// A command source with a handful of editor commands that only report what
/// they would do.
pub struct PlaceholderCommands;

const COMMANDS: [(&str, &str, Option<&str>); 16] = [
    ("frame.create", "Create frame", Some("cmd-alt-g")),
    ("layer.rename", "Rename layer", Some("cmd-r")),
    ("layer.group", "Group selection", Some("cmd-g")),
    ("layer.ungroup", "Ungroup selection", Some("cmd-shift-g")),
    ("layer.duplicate", "Duplicate", Some("cmd-d")),
    ("layer.delete", "Delete", Some("delete")),
    ("layer.hide", "Show or hide selection", Some("cmd-shift-h")),
    (
        "layer.lock",
        "Lock or unlock selection",
        Some("cmd-shift-l"),
    ),
    ("align.left", "Align left", Some("alt-a")),
    (
        "align.center_horizontal",
        "Align horizontal centers",
        Some("alt-h"),
    ),
    ("layout.add_auto_layout", "Add auto layout", Some("shift-a")),
    ("fill.add", "Add fill", None),
    ("export.selection", "Export selection", Some("cmd-shift-e")),
    ("history.undo", "Undo", Some("cmd-z")),
    ("history.redo", "Redo", Some("cmd-shift-z")),
    ("page.create", "Create page", None),
];

impl CommandSource for PlaceholderCommands {
    fn commands(&self, _: &App) -> Vec<CommandInfo> {
        COMMANDS
            .iter()
            .map(|(id, label, shortcut)| CommandInfo {
                id: (*id).into(),
                label: (*label).into(),
                shortcut: shortcut.map(SharedString::from),
                enabled: *id != "layer.ungroup",
            })
            .chain(Tool::ALL.into_iter().map(|tool| CommandInfo {
                id: tool.command(),
                label: format!("{} tool", tool.name()).into(),
                shortcut: tool.shortcut().map(SharedString::from),
                enabled: true,
            }))
            .collect()
    }

    fn run(&self, id: &str, _: &mut Window, _: &mut App) {
        eprintln!("misketch: run {id} (no editor yet)");
    }

    fn ask_agent(&self, request: &str, _: &mut Window, _: &mut App) {
        eprintln!("misketch: ask Claude \"{request}\" (no agent yet)");
    }
}

fn layer(id: u64, name: &str, icon: Icon, children: Vec<Layer>) -> Layer {
    Layer {
        id,
        name: name.to_string().into(),
        icon,
        children,
        visible: true,
        locked: false,
        selected: false,
        selected_by: None,
    }
}

/// A landing page with a header, hero, three feature cards and a footer.
pub fn layers() -> Vec<Layer> {
    let link = |id, name: &str| layer(id, name, Icon::Text, vec![]);
    let nav = layer(
        4,
        "Navigation",
        Icon::AutoLayoutHorizontal,
        vec![link(5, "Product"), link(6, "Pricing"), link(7, "Docs")],
    );
    let mut sign_in = layer(8, "Sign in", Icon::Instance, vec![]);
    sign_in.selected = true;
    let header = layer(
        2,
        "Header",
        Icon::Frame,
        vec![layer(3, "Logo", Icon::Vector, vec![]), nav, sign_in],
    );
    let mut hero_image = layer(12, "Hero image", Icon::Image, vec![]);
    hero_image.selected_by = Some(claude());
    let hero = layer(
        9,
        "Hero",
        Icon::Frame,
        vec![
            layer(10, "Headline", Icon::Text, vec![]),
            layer(11, "Subhead", Icon::Text, vec![]),
            hero_image,
            layer(13, "Call to action", Icon::Component, vec![]),
        ],
    );
    let cards = layer(
        14,
        "Features",
        Icon::AutoLayoutHorizontal,
        (0..3)
            .map(|index| {
                layer(
                    15 + index * 4,
                    &format!("Card {}", index + 1),
                    Icon::Instance,
                    vec![
                        layer(16 + index * 4, "Icon", Icon::Vector, vec![]),
                        layer(17 + index * 4, "Title", Icon::Text, vec![]),
                        layer(18 + index * 4, "Body", Icon::Text, vec![]),
                    ],
                )
            })
            .collect(),
    );
    let mut grid = layer(40, "Layout grid", Icon::Rectangle, vec![]);
    grid.visible = false;
    let mut background = layer(41, "Background", Icon::Rectangle, vec![]);
    background.locked = true;
    let page = layer(
        1,
        "Landing page",
        Icon::Frame,
        vec![
            header,
            hero,
            cards,
            layer(30, "Footer", Icon::Section, vec![]),
            grid,
            background,
        ],
    );
    let extras = (0..6).map(|index| {
        let (name, icon) = [
            ("Ellipse", Icon::Ellipse),
            ("Arrow", Icon::Arrow),
            ("Star", Icon::Star),
            ("Union", Icon::Boolean),
            ("Line", Icon::Line),
            ("Polygon", Icon::Polygon),
        ][index];
        layer(50 + index as u64, name, icon, vec![])
    });
    std::iter::once(page).chain(extras).collect()
}

/// The ids to show expanded at first.
pub fn expanded_layers() -> [u64; 3] {
    [1, 2, 9]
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

/// Projects for the start screen.
pub fn recent_projects() -> Vec<RecentProject> {
    [
        ("Acme website", "~/Design/acme-website", "Today"),
        ("Mobile onboarding", "~/Design/onboarding", "Yesterday"),
        ("Icon explorations", "~/Sketches/icons", "3 days ago"),
        ("Pitch deck", "~/Documents/pitch", "Last month"),
    ]
    .into_iter()
    .map(|(name, path, opened)| RecentProject {
        name: name.into(),
        path: path.into(),
        opened: opened.into(),
    })
    .collect()
}

/// Other actors on the canvas: Claude editing the hero image, Ben idle.
pub fn presence() -> Vec<Presence> {
    vec![
        Presence {
            actor: claude(),
            cursor: point(px(468.), px(318.)),
            selection: Some((
                Bounds::new(point(px(300.), px(210.)), size(px(180.), px(120.))),
                SelectionMode::Editing,
            )),
            status: Some("editing".into()),
            idle: false,
        },
        Presence {
            actor: Actor::human("Ben", 1),
            cursor: point(px(620.), px(150.)),
            selection: None,
            status: None,
            idle: true,
        },
    ]
}

/// The page names of the placeholder file.
pub fn pages() -> Vec<SharedString> {
    vec!["Landing page".into(), "Components".into(), "Archive".into()]
}

/// Fake document pixels and your own selection overlay, standing in for the
/// renderer's tiles and the editor's overlays. The colors are document
/// content (the user's colors), not interface.
pub struct PlaceholderCanvas;

/// A rectangle of document content, in canvas-region pixels.
fn shape(x: f32, y: f32, width: f32, height: f32, color: u32) -> gpui::Div {
    gpui::div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(width))
        .h(px(height))
        .bg(gpui::rgb(color))
}

impl crate::seams::CanvasContent for PlaceholderCanvas {
    fn render(&self, _zoom: f32, _window: &mut Window, cx: &mut App) -> gpui::AnyElement {
        use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics, radius};

        let colors = *Theme::of(cx).colors();
        let frame_title = |x: f32, y: f32, title: &'static str| {
            gpui::div()
                .absolute()
                .left(px(x))
                .top(px(y) - metrics::SPACE_5)
                .type_style(TypeStyle::Ui)
                .text_color(colors.text_2)
                .child(title)
        };
        let (frame_x, frame_y) = (80., 72.);
        let landing = shape(frame_x, frame_y, 720., 520., 0xFFFFFF)
            .child(shape(24., 20., 24., 24., 0x17140F).rounded(radius::R2))
            .children(
                [(260., "Product"), (340., "Pricing"), (420., "Docs")]
                    .map(|(x, _)| shape(x, 30., 48., 6., 0xBDB8AE)),
            )
            .child(
                shape(600., 16., 96., 32., 0x2C5BE0)
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .type_style(TypeStyle::Ui)
                    .text_color(gpui::rgb(0xFFFFFF))
                    .child("Sign in"),
            )
            .child(shape(24., 136., 168., 18., 0x17140F))
            .child(shape(24., 166., 150., 8., 0xBDB8AE))
            .child(shape(24., 182., 120., 8., 0xBDB8AE))
            .child(shape(220., 138., 180., 120., 0xE3DED3))
            .child(shape(24., 214., 120., 32., 0x17140F).rounded(px(6.)))
            .children((0..3).map(|index| {
                shape(24. + index as f32 * 228., 300., 212., 180., 0xF4F2EC)
                    .child(shape(16., 16., 32., 32., 0x2C5BE0).rounded(px(6.)))
                    .child(shape(16., 64., 120., 10., 0x17140F))
                    .child(shape(16., 84., 170., 6., 0xBDB8AE))
                    .child(shape(16., 96., 150., 6., 0xBDB8AE))
            }));
        let mobile = shape(840., 72., 240., 480., 0xFFFFFF)
            .child(shape(16., 24., 120., 14., 0x17140F))
            .child(shape(16., 48., 200., 140., 0xE3DED3))
            .child(shape(16., 204., 180., 8., 0xBDB8AE))
            .child(shape(16., 220., 140., 8., 0xBDB8AE))
            .child(shape(16., 420., 208., 36., 0x2C5BE0).rounded(px(6.)));

        // Your selection: the "Sign in" button, with handles and its size.
        let (x, y, width, height) = (frame_x + 600., frame_y + 16., 96., 32.);
        let handle = |left: f32, top: f32| {
            gpui::div()
                .absolute()
                .left(px(left) - metrics::HANDLE / 2.)
                .top(px(top) - metrics::HANDLE / 2.)
                .size(metrics::HANDLE)
                .bg(colors.surface_raised)
                .border(metrics::HAIRLINE)
                .border_color(colors.accent)
        };
        let selection = gpui::div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .h(px(height))
            .border(metrics::HAIRLINE)
            .border_color(colors.accent);
        let badge = gpui::div()
            .absolute()
            .left(px(x))
            .top(px(y + height) + metrics::SPACE_2)
            .w(px(width))
            .flex()
            .justify_center()
            .child(
                gpui::div()
                    .h(metrics::TAG_HEIGHT)
                    .px(metrics::SPACE_1)
                    .flex()
                    .items_center()
                    .bg(colors.accent)
                    .text_color(colors.on_accent)
                    .type_style(TypeStyle::Tag)
                    .child("96 × 32"),
            );
        gpui::div()
            .absolute()
            .inset_0()
            .child(frame_title(frame_x, frame_y, "Landing page"))
            .child(landing)
            .child(frame_title(840., 72., "Mobile"))
            .child(mobile)
            .child(selection)
            .children(
                [
                    (x, y),
                    (x + width, y),
                    (x, y + height),
                    (x + width, y + height),
                ]
                .map(|(left, top)| handle(left, top)),
            )
            .child(badge)
            .into_any_element()
    }
}
