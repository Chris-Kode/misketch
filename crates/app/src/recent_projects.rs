//! The recent-projects list: project folders, most recent first, kept in
//! the app's config folder (`~/Library/Application Support/misketch` on
//! macOS). Folders that no longer exist are dropped when the list is read.

use std::{fs, path::Path};

use crate::{app, seams::RecentProject};

const FILE: &str = "recent-projects";
const LIMIT: usize = 12;

/// The recent projects whose folders still exist, most recent first.
pub fn load() -> Vec<RecentProject> {
    let Some(file) = app::config_folder().map(|folder| folder.join(FILE)) else {
        return Vec::new();
    };
    fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(Path::new)
        .filter(|folder| folder.join("misketch.json").is_file())
        .map(|folder| RecentProject {
            name: folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
            folder: folder.to_path_buf(),
        })
        .collect()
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
}

/// The most recently opened project that still exists.
pub fn last() -> Option<RecentProject> {
    load().into_iter().next()
}
