//! What the app knows about projects opened before, kept in the app's
//! config folder (`~/Library/Application Support/misketch` on macOS): the
//! recent-projects list, most recent first, when each was opened, and the
//! project windows open when the app last quit, with their tabs, which
//! launch reopens. Folders
//! that no longer hold a project are dropped when either is read.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{app, seams::RecentProject};

const FILE: &str = "recent-projects";
const OPEN_FILE: &str = "open-projects.json";
/// When each recent project was opened, apart from the list so that older
/// versions still read the list.
const TIMES_FILE: &str = "recent-opened.json";
const LIMIT: usize = 12;

/// One project window as it was left: its projects as tabs, in order, and
/// the tab it showed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenWindow {
    /// The project folders, in tab order.
    pub tabs: Vec<PathBuf>,
    /// The index of the tab shown.
    pub shown: usize,
}

/// Keeps `windows` as the project windows open now, replacing what was
/// kept. Failing to save is harmless (launch then opens the last project),
/// so errors are ignored.
pub fn remember_open(windows: &[OpenWindow]) {
    let Some(config) = app::config_folder() else {
        return;
    };
    let Ok(text) = serde_json::to_string_pretty(windows) else {
        return;
    };
    fs::create_dir_all(&config).ok();
    fs::write(config.join(OPEN_FILE), text + "\n").ok();
}

/// The project windows open when the app last quit, with only the tabs
/// whose folders still hold a project (a window left without tabs is
/// dropped, and its shown tab is the nearest one kept). Empty when every
/// tab had been closed, or nothing was kept.
pub fn open_at_last_quit() -> Vec<OpenWindow> {
    let Some(file) = app::config_folder().map(|folder| folder.join(OPEN_FILE)) else {
        return Vec::new();
    };
    let windows: Vec<OpenWindow> = fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    windows
        .into_iter()
        .filter_map(|window| {
            let shown = window.tabs.get(window.shown).cloned();
            let tabs: Vec<PathBuf> = window
                .tabs
                .into_iter()
                .filter(|folder| holds_project(folder))
                .collect();
            let kept_before_shown = |shown: &PathBuf| tabs.iter().position(|tab| tab == shown);
            let shown = shown
                .as_ref()
                .and_then(kept_before_shown)
                .unwrap_or(window.shown.min(tabs.len().saturating_sub(1)));
            (!tabs.is_empty()).then_some(OpenWindow { tabs, shown })
        })
        .collect()
}

fn holds_project(folder: &Path) -> bool {
    folder.join("misketch.json").is_file()
}

/// The recent projects whose folders still exist, most recent first.
pub fn load() -> Vec<RecentProject> {
    let Some(config) = app::config_folder() else {
        return Vec::new();
    };
    let times = opened_times(&config);
    fs::read_to_string(config.join(FILE))
        .unwrap_or_default()
        .lines()
        .map(Path::new)
        .filter(|folder| holds_project(folder))
        .map(|folder| RecentProject {
            name: folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
            folder: folder.to_path_buf(),
            opened: times.get(folder).copied(),
        })
        .collect()
}

fn opened_times(config: &Path) -> BTreeMap<PathBuf, u64> {
    fs::read_to_string(config.join(TIMES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Keeps now as the time `folder` was opened, and drops the times of
/// projects no longer in `listed`.
fn note_opened(config: &Path, folder: &Path, listed: &[String]) {
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return;
    };
    let mut times = opened_times(config);
    times.insert(folder.to_path_buf(), now.as_millis() as u64);
    times.retain(|folder, _| listed.iter().any(|kept| Path::new(kept) == folder));
    if let Ok(text) = serde_json::to_string_pretty(&times) {
        fs::write(config.join(TIMES_FILE), text + "\n").ok();
    }
}

/// Moves `folder` to the top of the list. Failing to save the list is
/// harmless, so errors are ignored.
pub fn record(folder: &Path) {
    let Some(config) = app::config_folder() else {
        return;
    };
    let folder = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    let mut folders: Vec<String> = load()
        .into_iter()
        .map(|project| project.folder.to_string_lossy().into_owned())
        .filter(|existing| Path::new(existing) != folder)
        .collect();
    folders.insert(0, folder.to_string_lossy().into_owned());
    folders.truncate(LIMIT);
    fs::create_dir_all(&config).ok();
    fs::write(config.join(FILE), folders.join("\n") + "\n").ok();
    note_opened(&config, &folder, &folders);
}

/// Takes `folder` off the list. The project itself is left as it is.
pub fn forget(folder: &Path) {
    let Some(config) = app::config_folder() else {
        return;
    };
    let folders: String = load()
        .into_iter()
        .filter(|project| project.folder != folder)
        .map(|project| project.folder.to_string_lossy().into_owned() + "\n")
        .collect();
    fs::write(config.join(FILE), folders).ok();
}

/// The most recently opened project that still exists.
pub fn last() -> Option<RecentProject> {
    load().into_iter().next()
}
