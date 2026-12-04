//! The misketch desktop client.
//!
//! `misketch` reopens the projects open when it last quit, as tabs of the
//! windows they were in (else the last project, else the start screen);
//! `misketch <folder>` opens or creates the project in that folder;
//! `misketch --gallery` opens the design-system gallery;
//! `misketch mcp [folder]` serves the project's tools to an MCP client over
//! stdio.

mod actor;
mod agent;
mod app;
mod assets;
mod canvas;
mod command_bar;
mod commands;
mod components;
mod dates;
mod fuzzy;
mod gallery;
mod icons;
mod inspector;
mod keymap;
mod menu_bar;
mod presentation;
mod recent_projects;
mod sample;
mod seams;
mod session;
mod settings;
mod start_screen;
mod theme;
mod thumbnail;
mod toolbar;
mod updates;
mod window_state;
mod workspace;

use gpui::App;

use crate::assets::Assets;

fn main() -> std::process::ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().map(String::as_str) == Some("mcp") {
        return agent::serve_mcp(arguments.get(1).map(std::path::PathBuf::from));
    }
    let gallery = arguments.iter().any(|argument| argument == "--gallery");
    let project = arguments
        .iter()
        .find(|argument| !argument.starts_with("--"))
        .map(std::path::PathBuf::from);
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            app::init(cx);
            command_bar::bind_keys(cx);
            workspace::bind_keys(cx);
            if gallery {
                gallery::open(cx);
            } else if let Some(folder) = project.clone() {
                if let Err(error) = workspace::open(&folder, cx) {
                    start_screen::open(cx);
                    workspace::show_error(error.to_string(), cx);
                }
            } else if let windows = recent_projects::open_at_last_quit()
                && !windows.is_empty()
            {
                // Reopen every tab the person left open.
                workspace::reopen(windows, cx);
            } else if let Some(last) = recent_projects::last() {
                // Reopen where the person left off.
                if let Err(error) = workspace::open(&last.folder, cx) {
                    start_screen::open(cx);
                    workspace::show_error(error.to_string(), cx);
                }
            } else {
                start_screen::open(cx);
            }
            cx.activate(true);
        });
    std::process::ExitCode::SUCCESS
}
