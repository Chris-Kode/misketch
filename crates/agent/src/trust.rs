//! What a project folder would run, and what the person has allowed.
//!
//! A project is a folder that may come from anyone, and Claude Code started
//! in it runs what the folder names without asking (non-interactive mode
//! skips its trust prompt): the servers in `.mcp.json`, and the hooks,
//! helpers, skills and commands in `.claude/`. Sessions get none of these
//! until the person allows them, as they are written at that moment; a change
//! asks again. What was allowed is kept with the app, never in the project.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::mcp_config::{MISKETCH_SERVER, McpConfigError, McpConfigFile, app_folder};

/// The settings files in `.claude/` that Claude Code reads for a project.
const SETTINGS_FILES: [&str; 2] = ["settings.json", "settings.local.json"];
/// The folders in `.claude/` whose files Claude Code can act on.
const EXTENSION_FOLDERS: [&str; 4] = ["agents", "commands", "hooks", "skills"];

/// One thing a project would run, waiting to be allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectItem {
    /// The server's name, or `.claude` for the folder's settings.
    pub name: String,
    /// What it runs or reaches, as the project writes it.
    pub runs: String,
    fingerprint: String,
}

/// What the person has allowed each project to run.
#[derive(Clone, Debug)]
pub struct ProjectTrust {
    file: PathBuf,
}

impl ProjectTrust {
    /// The app's own record, `allowed.json` beside its MCP server list.
    pub fn app() -> Self {
        Self::at(app_folder().join("allowed.json"))
    }

    /// A record kept at `file`.
    pub fn at(file: impl Into<PathBuf>) -> Self {
        Self { file: file.into() }
    }

    /// What `project` would run that has not been allowed as it is written
    /// now: its servers by name, then its `.claude` folder. A broken
    /// `.mcp.json` lists no server (starting a session reports it).
    pub fn pending(&self, project: &Path) -> Vec<ProjectItem> {
        let allowed = self.allowed(project);
        let mut items = server_items(project);
        items.extend(claude_folder_item(project));
        items.retain(|item| !allowed.contains(&item.fingerprint));
        items
    }

    /// Allows `project` to run `items`, as [`ProjectTrust::pending`] listed
    /// them: one changed since then still waits.
    ///
    /// # Errors
    ///
    /// Fails if the record cannot be written.
    pub fn allow(&self, project: &Path, items: &[ProjectItem]) -> Result<(), McpConfigError> {
        let mut record = self.read();
        record
            .entry(key(project))
            .or_default()
            .extend(items.iter().map(|item| item.fingerprint.clone()));
        let write_error = |source| McpConfigError::Write {
            path: self.file.clone(),
            source,
        };
        if let Some(folder) = self.file.parent() {
            fs::create_dir_all(folder).map_err(write_error)?;
        }
        let text = serde_json::to_string_pretty(&record).unwrap_or_default();
        let temporary = self.file.with_extension("json.tmp");
        fs::write(&temporary, text).map_err(write_error)?;
        fs::rename(&temporary, &self.file).map_err(write_error)
    }

    /// Whether the project's server `name`, written as `entry`, may start.
    pub(crate) fn allows_server(&self, project: &Path, name: &str, entry: &Value) -> bool {
        self.allowed(project)
            .contains(&server_fingerprint(name, entry))
    }

    /// Whether Claude Code may load the project's `.claude/` folder: only
    /// once the person has allowed it as it is now.
    pub(crate) fn allows_claude_folder(&self, project: &Path) -> bool {
        claude_folder_item(project)
            .is_some_and(|item| self.allowed(project).contains(&item.fingerprint))
    }

    fn allowed(&self, project: &Path) -> BTreeSet<String> {
        self.read().remove(&key(project)).unwrap_or_default()
    }

    /// The record; empty when there is none or it cannot be read, so nothing
    /// is allowed by mistake.
    fn read(&self) -> BTreeMap<String, BTreeSet<String>> {
        fs::read_to_string(&self.file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }
}

/// How the record names a project: its folder, with links resolved, so one
/// folder reached two ways is one project.
fn key(project: &Path) -> String {
    fs::canonicalize(project)
        .unwrap_or_else(|_| project.to_owned())
        .to_string_lossy()
        .into_owned()
}

fn server_items(project: &Path) -> Vec<ProjectItem> {
    let Ok(servers) = McpConfigFile::project(project).entries() else {
        return Vec::new();
    };
    servers
        .into_iter()
        // misketch replaces this one with the running window.
        .filter(|(name, _)| name != MISKETCH_SERVER)
        .map(|(name, entry)| ProjectItem {
            fingerprint: server_fingerprint(&name, &entry),
            runs: describe_server(&entry),
            name,
        })
        .collect()
}

fn server_fingerprint(name: &str, entry: &Value) -> String {
    hash([
        b"server".as_slice(),
        name.as_bytes(),
        entry.to_string().as_bytes(),
    ])
}

/// A server as the person should judge it: the whole command line with its
/// environment, or the address with its headers.
fn describe_server(entry: &Value) -> String {
    let text = |key: &str| entry.get(key).and_then(Value::as_str);
    let pairs = |key: &str| -> Vec<String> {
        let map = entry.get(key).and_then(Value::as_object);
        map.into_iter()
            .flatten()
            .map(|(name, value)| match value.as_str() {
                Some(text) => format!("{name}={text}"),
                None => format!("{name}={value}"),
            })
            .collect()
    };
    // Any other field can run something too (`headersHelper`), so all of
    // them show.
    let known = ["type", "command", "args", "env", "url", "headers"];
    let rest: Vec<String> = entry
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| !known.contains(&key.as_str()))
        .map(|(key, value)| format!("{key}: {value}"))
        .collect();
    let mut parts = Vec::new();
    if let Some(command) = text("command") {
        parts.extend(pairs("env"));
        parts.push(command.to_owned());
        let arguments = entry.get("args").and_then(Value::as_array);
        for argument in arguments.into_iter().flatten().filter_map(Value::as_str) {
            parts.push(argument.to_owned());
        }
    } else if let Some(url) = text("url") {
        parts.push(url.to_owned());
        parts.extend(pairs("headers"));
    } else {
        return entry.to_string();
    }
    parts.extend(rest);
    parts.join(" ")
}

/// The item for the project's `.claude/` folder, when it holds anything
/// Claude Code would act on.
fn claude_folder_item(project: &Path) -> Option<ProjectItem> {
    let folder = project.join(".claude");
    let mut files = Vec::new();
    let mut holds = Vec::new();
    for name in SETTINGS_FILES {
        let path = folder.join(name);
        if path.is_file() {
            holds.push(name);
            files.push(path);
        }
    }
    for name in EXTENSION_FOLDERS {
        let before = files.len();
        collect_files(&folder.join(name), &mut files);
        if files.len() > before {
            holds.push(name);
        }
    }
    if files.is_empty() {
        return None;
    }
    let mut digest = Sha256::new();
    for path in &files {
        let relative = path.strip_prefix(&folder).unwrap_or(path);
        digest.update(relative.to_string_lossy().as_bytes());
        digest.update([0]);
        digest.update(fs::read(path).unwrap_or_default());
        digest.update([0]);
    }
    Some(ProjectItem {
        name: ".claude".to_owned(),
        runs: format!("Settings, hooks and extensions: {}", holds.join(", ")),
        fingerprint: hex(digest),
    })
}

/// Adds the files under `folder` to `files`, in a stable order. Links to
/// folders are not followed.
fn collect_files(folder: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_file() {
            files.push(path);
        } else if !path.is_symlink() {
            collect_files(&path, files);
        }
    }
}

/// A fingerprint of `parts`, kept apart from each other.
fn hash<const N: usize>(parts: [&[u8]; N]) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part);
        digest.update([0]);
    }
    hex(digest)
}

fn hex(digest: Sha256) -> String {
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
