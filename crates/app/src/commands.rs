//! The host's own commands: what only the application or a window can do
//! (quit, open a project, close a window, show the command bar, zoom). They
//! sit beside the editor's commands in the command bar, the keymap and the
//! menu bar, and run through the same `RunCommand` action.
//!
//! App-wide commands run here, from a global action handler, so they work
//! from any window or with none open. Window commands are handled by the
//! window's root view, which lets app-wide ids propagate to this handler.

use std::path::PathBuf;

use gpui::{App, PathPromptOptions, SharedString, Window};

use crate::{
    keymap::{self, RunCommand, Shortcut},
    seams::CommandInfo,
};

/// Every host command: id, label, default shortcut.
const HOST: [(&str, &str, Option<&str>); 29] = [
    ("app.about", "About misketch", None),
    ("app.preferences", "Preferences…", Some("cmd-,")),
    ("app.hide", "Hide misketch", Some("cmd-h")),
    ("app.hide_others", "Hide others", Some("cmd-alt-h")),
    ("app.show_all", "Show all", None),
    ("app.quit", "Quit misketch", Some("cmd-q")),
    ("file.new_project", "New project…", Some("cmd-n")),
    ("file.open_project", "Open project…", Some("cmd-o")),
    ("window.close", "Close window", Some("cmd-w")),
    ("window.minimize", "Minimize", Some("cmd-m")),
    ("window.zoom", "Zoom window", None),
    ("view.command_bar", "Show command bar", Some("cmd-k")),
    ("view.toggle_panels", "Show or hide panels", Some("cmd-\\")),
    (
        "view.full_screen",
        "Enter or exit full screen",
        Some("cmd-ctrl-f"),
    ),
    ("view.next_region", "Focus next region", Some("f6")),
    (
        "view.previous_region",
        "Focus previous region",
        Some("shift-f6"),
    ),
    ("view.zoom_in", "Zoom in", Some("cmd-=")),
    ("view.zoom_out", "Zoom out", Some("cmd--")),
    ("view.zoom_reset", "Zoom to 100%", Some("shift-0")),
    ("view.zoom_fit", "Zoom to fit", Some("shift-1")),
    ("view.zoom_selection", "Zoom to selection", Some("shift-2")),
    ("view.stop_following", "Stop following", Some("escape")),
    ("view.theme_system", "Use system appearance", None),
    ("view.theme_light", "Use light appearance", None),
    ("view.theme_dark", "Use dark appearance", None),
    ("view.share", "Share…", None),
    ("help.shortcuts", "Keyboard shortcuts", Some("cmd-/")),
    ("help.docs", "misketch help", None),
    ("help.report", "Report an issue", None),
];

/// The host commands, as the command bar and menu bar list them.
pub fn host_commands() -> impl Iterator<Item = CommandInfo> {
    HOST.into_iter().map(|(id, label, shortcut)| CommandInfo {
        id: id.into(),
        label: label.into(),
        shortcut: shortcut.map(SharedString::from),
        enabled: true,
    })
}

/// Binds `commands`' default shortcuts.
pub fn bind_shortcuts(commands: impl IntoIterator<Item = CommandInfo>, cx: &mut App) {
    let shortcuts: Vec<Shortcut> = commands
        .into_iter()
        .filter_map(|command| Some(Shortcut::new(command.shortcut?, command.id)))
        .collect();
    keymap::bind(&shortcuts, cx);
}

/// Installs the host commands' shortcuts and the global handler for
/// app-wide commands. Call once at startup.
pub fn init(cx: &mut App) {
    bind_shortcuts(host_commands(), cx);
    cx.on_action(|action: &RunCommand, cx| run_app_command(&action.id, cx));
}

/// Whether `id` is an app-wide command (window views let it propagate).
/// Preferences and About open in the current window, so they are not.
pub fn is_app_command(id: &str) -> bool {
    matches!(
        id,
        "app.quit" | "app.hide" | "app.hide_others" | "app.show_all"
    ) || id.starts_with("file.")
}

/// Runs a window command on `window`: close, minimize, zoom, full screen.
/// Returns whether `id` was one.
pub fn run_window_command(id: &str, window: &mut Window, _cx: &mut App) -> bool {
    match id {
        "window.close" => window.remove_window(),
        "window.minimize" => window.minimize_window(),
        "window.zoom" => window.zoom_window(),
        "view.full_screen" => window.toggle_fullscreen(),
        _ => return false,
    }
    true
}

/// Runs an app-wide command. Window views let these propagate to the
/// global handler; the command bar calls this directly.
pub fn run_app_command(id: &str, cx: &mut App) {
    match id {
        "app.quit" => cx.quit(),
        "app.hide" => cx.hide(),
        "app.hide_others" => cx.hide_other_apps(),
        "app.show_all" => cx.unhide_other_apps(),
        "file.new_project" => prompt_for_project("Create", open_window, cx),
        "file.open_project" => prompt_for_project("Open", open_window, cx),
        _ => {}
    }
}

fn open_window(folder: PathBuf, cx: &mut App) {
    if let Err(error) = crate::workspace::open(&folder, cx) {
        crate::workspace::show_error(error.to_string(), cx);
    }
}

/// Asks for a project folder with the system's folder panel and hands it to
/// `open`. A new project is a folder the person creates or picks in the same
/// panel, so both use it; `button` labels the panel's confirm button. Where
/// the platform has no folder panel (a bare Linux session used only for
/// verification), `open` receives `~/misketch/Untitled`.
pub fn prompt_for_project(
    button: &'static str,
    open: impl FnOnce(PathBuf, &mut App) + 'static,
    cx: &mut App,
) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(button.into()),
    });
    cx.spawn(async move |cx| {
        let folder = match paths.await {
            Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
            Ok(Ok(_)) => return,
            Ok(Err(_)) | Err(_) => fallback_folder(),
        };
        cx.update(|cx| open(folder, cx));
    })
    .detach();
}

fn fallback_folder() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join("misketch").join("Untitled")
}
