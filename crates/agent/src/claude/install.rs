//! Finding the installed Claude Code CLI, reading its version, and the
//! `PATH` it runs with.
//!
//! An app started from Finder or the Dock gets launchd's short `PATH`
//! (`/usr/bin:/bin:/usr/sbin:/sbin`), not the person's shell `PATH`. So
//! discovery asks the person's login shell, and also checks the folders
//! Claude Code's installers use directly.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, thread};

use thiserror::Error;

/// How long `claude --version` may take before the binary counts as broken.
const VERSION_TIMEOUT: Duration = Duration::from_secs(20);
/// How long the person's login shell may take to report its `PATH`.
const SHELL_TIMEOUT: Duration = Duration::from_secs(5);
/// Brackets the shell's answer, which startup files may surround with
/// their own output.
const MARKER: &str = "__MISKETCH_SHELL__";

/// The Claude Code CLI installed on this machine. misketch runs it with the
/// person's own login and configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaudeCode {
    pub(crate) path: PathBuf,
    /// The `PATH` Claude Code runs with, so it finds `node`, `npx`, `uvx`
    /// and the commands of stdio MCP servers as it would in a terminal.
    pub(crate) search_path: OsString,
    version: String,
}

/// Why Claude Code cannot be used. The message says what to do next.
#[derive(Debug, Error)]
pub enum FindError {
    /// No `claude` binary was found on `PATH`, in the person's login shell or
    /// in the usual install locations.
    #[error(
        "Claude Code is not installed. Install it with `curl -fsSL https://claude.ai/install.sh | bash` \
         or `brew install --cask claude-code`, then run `claude` once in a terminal to sign in."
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
    /// Finds Claude Code on the `PATH` of the person's login shell and of
    /// this process, then in the folders its installers use
    /// (`~/.local/bin`, `~/.claude/local`, npm global prefixes, Homebrew),
    /// then as the shell's `command -v claude`. Runs `claude --version` to
    /// check it.
    ///
    /// Starts the login shell once, so it can take a second or two; call it
    /// off the UI thread.
    ///
    /// # Errors
    ///
    /// [`FindError::NotInstalled`] if no binary exists, [`FindError::Broken`]
    /// if the one found does not answer `--version`.
    pub fn find() -> Result<ClaudeCode, FindError> {
        let shell = ShellAnswer::ask();
        let folders = search_folders(&shell);
        let candidates: Vec<PathBuf> = folders.iter().map(|folder| folder.join("claude")).collect();
        let found = candidates
            .iter()
            .find(|path| is_executable(path))
            .cloned()
            .or_else(|| shell.claude.clone().filter(|path| is_executable(path)));
        match found {
            Some(path) => Self::check(path, &folders),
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
        Self::check(path.to_owned(), &search_folders(&ShellAnswer::ask()))
    }

    /// The binary that will be run.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Its version, e.g. `2.1.333`.
    pub fn version(&self) -> &str {
        &self.version
    }

    fn check(path: PathBuf, folders: &[PathBuf]) -> Result<ClaudeCode, FindError> {
        // The binary's own folder comes first: an npm install's `claude` is a
        // `node` script, and `node` lives beside it.
        let own_folder = path.parent().map(Path::to_path_buf);
        let search_path = env::join_paths(deduplicated(own_folder.iter().chain(folders).cloned()))
            .unwrap_or_default();
        let broken = |reason: String| FindError::Broken {
            path: path.clone(),
            reason,
        };
        let output = run_with_timeout(
            Command::new(&path)
                .arg("--version")
                .env("PATH", &search_path),
            VERSION_TIMEOUT,
        )
        .map_err(broken)?;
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
            path,
            search_path,
            version,
        })
    }
}

/// What the person's login shell knows that this process may not.
#[derive(Default)]
struct ShellAnswer {
    path: Vec<PathBuf>,
    claude: Option<PathBuf>,
}

impl ShellAnswer {
    /// Asks the login shell (`$SHELL`, or the platform default) for its
    /// `PATH` and for `command -v claude`. A shell that fails or hangs
    /// answers nothing.
    fn ask() -> ShellAnswer {
        let shell = env::var_os("SHELL")
            .filter(|shell| !shell.is_empty())
            .unwrap_or_else(|| {
                if cfg!(target_os = "macos") {
                    "/bin/zsh"
                } else {
                    "/bin/sh"
                }
                .into()
            });
        // `printenv` prints the exported PATH colon-separated in every shell,
        // fish included. Interactive mode reads ~/.zshrc and ~/.bashrc,
        // where version managers (nvm, fnm, asdf) usually set PATH.
        let script =
            format!("echo {MARKER}; /usr/bin/printenv PATH; command -v claude; echo {MARKER}");
        let Ok(output) = run_with_timeout(
            Command::new(shell).args(["-i", "-l", "-c", &script]),
            SHELL_TIMEOUT,
        ) else {
            return ShellAnswer::default();
        };
        let mut lines = output
            .split(MARKER)
            .nth(1)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.is_empty());
        let path = lines
            .next()
            .map(|path| env::split_paths(path).collect())
            .unwrap_or_default();
        let claude = lines
            .next()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        ShellAnswer { path, claude }
    }
}

/// The folders to search, in order: the login shell's `PATH`, this process's
/// `PATH`, then the install locations Claude Code and its usual runtimes use.
fn search_folders(shell: &ShellAnswer) -> Vec<PathBuf> {
    let mut folders = shell.path.clone();
    if let Some(path) = env::var_os("PATH") {
        folders.extend(env::split_paths(&path));
    }
    if let Some(home) = dirs::home_dir() {
        for folder in [
            ".local/bin",
            ".claude/local",
            ".npm-global/bin",
            ".volta/bin",
            ".bun/bin",
        ] {
            folders.push(home.join(folder));
        }
    }
    if let Some(prefix) = env::var_os("NPM_CONFIG_PREFIX") {
        folders.push(PathBuf::from(prefix).join("bin"));
    }
    for folder in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/home/linuxbrew/.linuxbrew/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        folders.push(PathBuf::from(folder));
    }
    deduplicated(folders)
}

fn deduplicated(folders: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut unique: Vec<PathBuf> = Vec::new();
    for folder in folders {
        if !folder.as_os_str().is_empty() && !unique.contains(&folder) {
            unique.push(folder);
        }
    }
    unique
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

// Keeps the crate compiling elsewhere; only macOS and Linux are supported.
#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Runs a short command and returns its stdout, or why it failed. The
/// command is killed after `timeout`.
fn run_with_timeout(command: &mut Command, timeout: Duration) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    // Pipes are drained on their own threads so a chatty command cannot
    // block on a full pipe while it is being waited for.
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("it did not answer within {}s", timeout.as_secs()));
            }
            None => thread::sleep(Duration::from_millis(25)),
        }
    };
    let stdout = stdout.join().unwrap_or_default();
    if !status.success() {
        let stderr = stderr.join().unwrap_or_default();
        return Err(format!("it exited with {status} ({})", stderr.trim()));
    }
    Ok(stdout)
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut text = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut text);
        }
        String::from_utf8_lossy(&text).into_owned()
    })
}
