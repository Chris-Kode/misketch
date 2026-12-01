//! Window state restoration: a project window reopens where it was, at the
//! size it had, maximized or full screen as it was left.
//!
//! The state is one line in the user's application-support folder
//! (`~/Library/Application Support/misketch/window` on macOS), not in the
//! project, since it belongs to this machine's screens.

use std::{fs, path::PathBuf};

use gpui::{App, Bounds, Pixels, Window, WindowBounds, point, px, size};

/// The bounds to open a project window with: the last saved ones if they
/// still fit on a connected display, otherwise `default` centered.
pub fn restore(default: gpui::Size<Pixels>, cx: &App) -> WindowBounds {
    saved()
        .filter(|saved| {
            let bounds = saved.get_bounds();
            cx.displays()
                .iter()
                .any(|display| display.bounds().intersects(&bounds))
        })
        .unwrap_or_else(|| centered(default, cx))
}

/// `size` centered on the main display.
pub fn centered(size: gpui::Size<Pixels>, cx: &App) -> WindowBounds {
    WindowBounds::Windowed(Bounds::centered(None, size, cx))
}

/// Saves `window`'s current bounds and state. Failing to save is harmless
/// (the next window opens at the default size), so errors are ignored.
pub fn remember(window: &Window) {
    let Some(path) = state_file() else { return };
    let (kind, bounds) = match window.window_bounds() {
        WindowBounds::Windowed(bounds) => ("windowed", bounds),
        WindowBounds::Maximized(bounds) => ("maximized", bounds),
        WindowBounds::Fullscreen(bounds) => ("fullscreen", bounds),
    };
    let line = format!(
        "{kind} {} {} {} {}\n",
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    );
    if fs::read_to_string(&path).is_ok_and(|current| current == line) {
        return;
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).ok();
    }
    fs::write(path, line).ok();
}

fn saved() -> Option<WindowBounds> {
    let line = fs::read_to_string(state_file()?).ok()?;
    let mut parts = line.split_whitespace();
    let kind = parts.next()?;
    let numbers: Vec<f32> = parts.map(|part| part.parse().ok()).collect::<Option<_>>()?;
    let [x, y, width, height] = numbers[..] else {
        return None;
    };
    let bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
    match kind {
        "windowed" => Some(WindowBounds::Windowed(bounds)),
        "maximized" => Some(WindowBounds::Maximized(bounds)),
        "fullscreen" => Some(WindowBounds::Fullscreen(bounds)),
        _ => None,
    }
}

fn state_file() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let folder = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/misketch")
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/state"))
            .join("misketch")
    };
    Some(folder.join("window"))
}
