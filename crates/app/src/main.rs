//! The misketch desktop client.

mod assets;
mod components;
mod icons;
mod keymap;
mod theme;

use gpui::{App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, size};

use crate::{assets::Assets, theme::Theme};

struct Workspace;

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        div()
            .size_full()
            .bg(theme.colors().canvas)
            .flex()
            .gap_2()
            .children(
                icons::Icon::ALL
                    .iter()
                    .map(|icon| icon.element().text_color(theme.colors().text)),
            )
    }
}

fn main() {
    gpui_platform::application()
        .with_assets(Assets)
        .run(|cx: &mut App| {
            Assets::load_fonts(cx);
            Theme::init(cx);
            components::text_input::TextInput::bind_keys(cx);
            let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(600.))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                Theme::follow_system(window, cx);
                cx.new(|_| Workspace)
            })
            .expect("the main window should open");
            cx.activate(true);
        });
}
