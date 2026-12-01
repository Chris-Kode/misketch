//! Finding the installed Claude Code CLI and reading its version.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, thread};

use thiserror::Error;

/// How long `claude --version` may take before the binary counts as broken.
const VERSION_TIMEOUT: Duration = Duration::from_secs(20);

/// The Claude Code CLI installed on this machine. misketch runs it with the
/// person's own login and configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaudeCode {
    pub(crate) path: PathBuf,
    version: String,
}

/// Why Claude Code cannot be used. The message says what to do next.
#[derive(Debug, Error)]
pub enum FindError {
    /// No `claude` binary was found on `PATH` or in the usual install
    /// locations.
    #[error(
        "Claude Code is not installed. Install it with `curl -fsSL https://claude.ai/install.sh | bash` \
         (Windows: `irm https://claude.ai/install.ps1 | iex`) or `npm install -g @anthropic-ai/claude-code`, \
         then run `claude` once in a terminal to sign in."
    )]
    NotInstalled {
        /// Every location that was checked, for diagnostics.
        searched: Vec<PathBuf>,
    },
    /// A binary was found but `claude --version` did not work.
    #[error(
        "Claude Code at {path} does not run: {reason}. Run `claude --version` in a terminal to see why, or reinstall it."
    )]
    Broken {
        /// The binary that was tried.
        path: PathBuf,
        /// What went wrong.
        reason: String,
    },
}

impl ClaudeCode {
    /// Finds Claude Code: first on `PATH`, then in the places its installers
    /// use (`~/.local/bin`, `~/.claude/local`, the npm global folder,
    /// Homebrew), which matters when misketch is started from a desktop
    /// launcher with a short `PATH`. Runs `claude --version` to check it.
    ///
    /// # Errors
    ///
    /// [`FindError::NotInstalled`] if no binary exists, [`FindError::Broken`]
    /// if the first one found does not answer `--version`.
    pub fn find() -> Result<ClaudeCode, FindError> {
        let candidates = candidates();
        match candidates.iter().find(|path| path.is_file()) {
            Some(path) => Self::at(path),
            None => Err(FindError::NotInstalled {
                searched: candidates,
            }),
        }
    }

    /// Uses the binary at `path`, for a location the person chose.
    ///
    /// # Errors
    ///
    /// [`FindError::Broken`] if it does not answer `--version`.
    pub fn at(path: &Path) -> Result<ClaudeCode, FindError> {
        let broken = |reason: String| FindError::Broken {
            path: path.to_owned(),
            reason,
        };
        let output = run_with_timeout(Command::new(path).arg("--version")).map_err(broken)?;
        // Prints e.g. "2.1.333 (Claude Code)".
        let version = output
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned();
        if version.is_empty() {
            return Err(broken("it printed no version".to_owned()));
        }
        Ok(ClaudeCode {
            path: path.to_owned(),
            version,
        })
    }

    /// The binary that will be run.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Its version, e.g. `2.1.333`.
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// Every place `claude` may be, in the order to try.
fn candidates() -> Vec<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    };
    let mut folders: Vec<PathBuf> = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        folders.push(home.join(".local").join("bin"));
        folders.push(home.join(".claude").join("local"));
        folders.push(home.join(".npm-global").join("bin"));
        folders.push(home.join(".volta").join("bin"));
    }
    if let Some(prefix) = env::var_os("NPM_CONFIG_PREFIX").map(PathBuf::from) {
        folders.push(if cfg!(windows) {
            prefix.clone()
        } else {
            prefix.join("bin")
        });
    }
    if cfg!(windows) {
        if let Some(app_data) = env::var_os("APPDATA").map(PathBuf::from) {
            folders.push(app_data.join("npm"));
        }
    } else {
        folders.push(PathBuf::from("/opt/homebrew/bin"));
        folders.push(PathBuf::from("/usr/local/bin"));
        folders.push(PathBuf::from("/home/linuxbrew/.linuxbrew/bin"));
    }
    folders
        .iter()
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .collect()
}

/// Runs a short command and returns its stdout, or why it failed.
fn run_with_timeout(command: &mut Command) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(_) => break,
            None if started.elapsed() > VERSION_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "it did not answer within {}s",
                    VERSION_TIMEOUT.as_secs()
                ));
            }
            None => thread::sleep(Duration::from_millis(25)),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "it exited with {} ({})",
            output.status,
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
