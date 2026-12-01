//! The misketch desktop client.
//!
//! `misketch` opens the start screen or a project window; `misketch
//! --gallery` opens the design-system gallery.

mod actor;
mod app;
mod assets;
mod command_bar;
mod components;
mod fuzzy;
mod gallery;
mod icons;
mod keymap;
mod placeholder;
mod seams;
mod theme;
mod toolbar;

use gpui::App;

use crate::assets::Assets;

fn main() {
    let gallery = std::env::args().any(|argument| argument == "--gallery");
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            app::init(cx);
            command_bar::bind_keys(cx);
            if gallery {
                gallery::open(cx);
            }
            cx.activate(true);
        });
}
