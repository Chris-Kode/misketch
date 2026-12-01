//! Application setup shared by every window: assets, fonts, theme, key
//! bindings and the platform window chrome.

use gpui::{
    App, Bounds, KeyBinding, Pixels, Point, TitlebarOptions, WindowBounds, WindowOptions, actions,
    point, px, size,
};

use crate::{
    assets::Assets,
    components::{dialog, field, popover, text_input::TextInput},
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
}

/// How far the macOS traffic lights sit from the window's top-left corner,
/// centered in the 40px top bar.
pub const TRAFFIC_LIGHTS: Point<Pixels> = point(px(12.), px(13.));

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
            traffic_light_position: cfg!(target_os = "macos").then_some(TRAFFIC_LIGHTS),
        }),
        app_id: Some("misketch".into()),
        ..Default::default()
    }
}
