//! The project's brief: its `CLAUDE.md`, the guidance Claude follows in the
//! project (what the product is, its tone, its rules). Claude Code reads the
//! file itself in a project the person allowed; otherwise a session is given
//! its text.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The most of a brief a session is given.
const SESSION_BYTES: usize = 64 * 1024;

/// The brief of the project in one folder.
#[derive(Clone, Debug)]
pub struct ProjectBrief {
    path: PathBuf,
}

impl ProjectBrief {
    /// The brief of the project in `project`.
    pub fn new(project: &Path) -> Self {
        Self {
            path: project.join("CLAUDE.md"),
        }
    }

    /// Its text; empty when the project has none yet.
    ///
    /// # Errors
    ///
    /// Fails if the file is there but cannot be read as text.
    pub fn read(&self) -> io::Result<String> {
        match fs::read_to_string(&self.path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            read => read,
        }
    }

    /// Replaces its text, creating the file for the first words.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be written.
    pub fn write(&self, text: &str) -> io::Result<()> {
        if text.trim().is_empty() && !self.path.exists() {
            return Ok(());
        }
        fs::write(&self.path, text)
    }

    /// The text to give a session that does not read the project's files
    /// itself, or `None` without one. A link is not followed: a project the
    /// person did not allow must not be able to put another file of theirs
    /// in Claude's instructions.
    pub(crate) fn for_session(&self) -> Option<String> {
        if !fs::symlink_metadata(&self.path).ok()?.is_file() {
            return None;
        }
        let mut text = fs::read_to_string(&self.path).ok()?;
        if text.len() > SESSION_BYTES {
            let mut end = SESSION_BYTES;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        (!text.trim().is_empty()).then_some(text)
    }
}
