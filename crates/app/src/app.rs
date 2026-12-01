//! Application setup shared by every window: assets, fonts, theme, key
//! bindings and the platform window chrome.

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, Pixels, Point, TitlebarOptions, WindowBounds,
    WindowOptions, actions, point, px, size,
};

use crate::{
    assets::Assets,
    components::{dialog, field, popover, text_input::TextInput},
    keymap::RunCommand,
    theme::{Theme, metrics},
};

actions!(misketch, [FocusNext, FocusPrevious, Quit]);

/// Prepares the application: fonts, theme and the component key bindings.
/// Call once, first thing inside `Application::run`.
pub fn init(cx: &mut App) {
    Assets::load_fonts(cx);
    Theme::init(cx);
    TextInput::bind_keys(cx);
    field::bind_keys(cx);
    popover::bind_keys(cx);
    dialog::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-q"
            } else {
                "ctrl-q"
            },
            Quit,
            None,
        ),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    if cfg!(target_os = "macos") {
        cx.set_menus(application_menus());
    }
}

/// The macOS menu bar. Every item runs a command by id, the same commands
/// the keymap and the command bar run.
fn application_menus() -> Vec<Menu> {
    let command = |label: &'static str, id: &'static str| {
        MenuItem::action(label, RunCommand { id: id.into() })
    };
    let menu = |name: &'static str, items: Vec<MenuItem>| Menu {
        items,
        ..Menu::new(name)
    };
    vec![
        menu("misketch", vec![MenuItem::action("Quit misketch", Quit)]),
        menu(
            "Edit",
            vec![
                command("Undo", "history.undo"),
                command("Redo", "history.redo"),
                MenuItem::separator(),
                command("Duplicate", "layer.duplicate"),
                command("Delete", "layer.delete"),
            ],
        ),
        menu(
            "View",
            vec![
                command("Command bar", "view.command_bar"),
                command("Show or hide panels", "view.toggle_panels"),
                MenuItem::separator(),
                command("Zoom in", "view.zoom_in"),
                command("Zoom out", "view.zoom_out"),
                command("Zoom to 100%", "view.zoom_reset"),
            ],
        ),
    ]
}

/// Where the macOS traffic lights sit: panel padding from the left edge,
/// centered vertically in the top bar.
fn traffic_lights() -> Point<Pixels> {
    point(
        metrics::PANEL_PADDING,
        (metrics::TOP_BAR_HEIGHT - metrics::TRAFFIC_LIGHT) / 2.,
    )
}

/// Room the top bar leaves at its left for the traffic lights on macOS; none
/// elsewhere, where the platform draws its own title bar.
pub fn title_bar_inset() -> Pixels {
    if cfg!(target_os = "macos") {
        metrics::SPACE_7 + metrics::SPACE_5
    } else {
        px(0.)
    }
}

/// Window options for a top-level window of `width` × `height`: on macOS the
/// title bar is transparent with the traffic lights inside the top bar; on
/// Linux and Windows the platform's own decorations frame the window.
pub fn window_options(title: &str, width: Pixels, height: Pixels, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(width, height),
            cx,
        ))),
        window_min_size: Some(size(metrics::WINDOW_MIN_WIDTH, metrics::WINDOW_MIN_HEIGHT)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_string().into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: cfg!(target_os = "macos").then(traffic_lights),
        }),
        app_id: Some("misketch".into()),
        ..Default::default()
    }
}
