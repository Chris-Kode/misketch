//! The misketch desktop client.
//!
//! `misketch` opens the start screen; `misketch <project>` opens a project
//! window; `misketch --gallery` opens the design-system gallery.

mod actor;
mod app;
mod assets;
mod command_bar;
mod commands;
mod components;
mod fuzzy;
mod gallery;
mod icons;
mod inspector;
mod keymap;
mod menu_bar;
mod placeholder;
mod seams;
#[expect(dead_code, reason = "the workspace views are being wired to it")]
mod session;
mod start_screen;
mod theme;
mod toolbar;
mod window_state;
mod workspace;

use gpui::App;

use crate::assets::Assets;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let gallery = arguments.iter().any(|argument| argument == "--gallery");
    let project = arguments
        .iter()
        .find(|argument| !argument.starts_with("--"))
        .map(|path| project_name(path));
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            app::init(cx);
            command_bar::bind_keys(cx);
            workspace::bind_keys(cx);
            if gallery {
                gallery::open(cx);
            } else if let Some(project) = project.clone() {
                workspace::open(project.into(), cx);
            } else {
                start_screen::open(placeholder::recent_projects(), cx);
            }
            cx.activate(true);
        });
}

/// The display name of the project at `path`: its folder name.
pub(crate) fn project_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}
