//! Application setup shared by every window: assets, fonts, theme, key
//! bindings and the platform window chrome.

use gpui::{
    App, KeyBinding, MouseDownEvent, Pixels, Point, TitlebarOptions, Window, WindowBounds,
    WindowOptions, actions, point, px,
};

use crate::{
    assets::Assets,
    commands,
    components::{dialog, drag, field, popover, text_input::TextInput},
    theme::{Theme, metrics},
};

actions!(misketch, [FocusNext, FocusPrevious]);

/// Prepares the application: fonts, theme, key bindings, host commands and
/// the menu bar. Call once, first thing inside `Application::run`.
pub fn init(cx: &mut App) {
    Assets::load_fonts(cx);
    Theme::init(cx);
    crate::settings::Settings::init(cx);
    TextInput::bind_keys(cx);
    crate::components::TextArea::bind_keys(cx);
    field::bind_keys(cx);
    drag::bind_keys(cx);
    popover::bind_keys(cx);
    dialog::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
    ]);
    commands::init(cx);
    crate::updates::Updates::init(cx);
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

/// Mouse-down handler for empty title bar space in a window that owns its
/// title bar drag (see [`own_title_bar_drag`]): a press moves the window,
/// a double click does the system's title bar action (zoom or minimize).
/// Elsewhere the platform's title bar moves the window and this does
/// nothing.
pub fn move_window(event: &MouseDownEvent, window: &mut Window, _: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    if event.click_count >= 2 {
        window.titlebar_double_click();
    } else {
        window.start_window_move();
    }
}

/// Mouse-down handler for a group of controls inside title bar space: a
/// press on them stays theirs and never moves the window.
pub fn keep_press(_: &MouseDownEvent, _: &mut Window, cx: &mut App) {
    cx.stop_propagation();
}

/// `options` for a window that draws its own title bar and moves itself
/// with [`move_window`]. AppKit then leaves every click in the title bar
/// area to the window; otherwise it takes presses there to drag the window,
/// and controls that act on release (tabs, buttons) never see them.
pub fn own_title_bar_drag(options: WindowOptions) -> WindowOptions {
    WindowOptions {
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        ..options
    }
}

/// Window options for a top-level window opening at `bounds` (see
/// [`crate::window_state`]): on macOS the title bar is transparent with the
/// traffic lights inside the top bar; on Linux the platform's own
/// decorations frame the window.
pub fn window_options(title: &str, bounds: WindowBounds) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(gpui::size(
            metrics::WINDOW_MIN_WIDTH,
            metrics::WINDOW_MIN_HEIGHT,
        )),
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_string().into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: cfg!(target_os = "macos").then(traffic_lights),
        }),
        app_id: Some("misketch".into()),
        ..Default::default()
    }
}

/// The app's own config folder (`~/Library/Application Support/misketch` on
/// macOS; the XDG config folder elsewhere), or `None` without a home folder.
pub fn config_folder() -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    Some(if cfg!(target_os = "macos") {
        home.join("Library/Application Support/misketch")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("misketch")
    })
}
