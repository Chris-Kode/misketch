//! A running Claude Code process speaking `stream-json` on its pipes.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use super::events::{Decoder, Event};
use super::install::ClaudeCode;
use super::prompt::Prompt;
use crate::mcp::HttpEndpoint;
use crate::mcp_config::{McpConfigError, session_mcp_config};

/// The agent's standing instructions, appended to Claude Code's system
/// prompt.
const INSTRUCTIONS: &str = include_str!("../instructions.md");

/// Built-in Claude Code tools the agent keeps: reading files (reference
/// images, briefs) and the web. Tools that write files or run commands are
/// left out so every change to the design goes through misketch's commands
/// and shows up on the canvas and in the history.
const BUILT_IN_TOOLS: &str = "Read,Glob,Grep,WebFetch,WebSearch";

/// How long a stopping process gets to exit before each stronger step.
const STOP_GRACE: Duration = Duration::from_millis(500);
/// How often a stopping process is checked on.
const STOP_POLL: Duration = Duration::from_millis(20);
/// How much of stderr is kept to explain an exit.
const STDERR_TAIL_BYTES: usize = 4096;

/// A Claude model family. Sessions pass the CLI's alias (`--model opus`),
/// never a pinned model id, so Claude Code runs the latest version of the
/// family; [`crate::SessionInfo::model`] reports which one it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Model {
    /// Fable.
    Fable,
    /// Opus.
    Opus,
    /// Sonnet.
    Sonnet,
    /// Haiku.
    Haiku,
}

impl Model {
    /// Every model, in the order a select lists them.
    pub const ALL: [Model; 4] = [Model::Fable, Model::Opus, Model::Sonnet, Model::Haiku];

    /// The name shown in the interface, such as `Opus`.
    pub fn label(self) -> &'static str {
        match self {
            Model::Fable => "Fable",
            Model::Opus => "Opus",
            Model::Sonnet => "Sonnet",
            Model::Haiku => "Haiku",
        }
    }

    fn alias(self) -> &'static str {
        match self {
            Model::Fable => "fable",
            Model::Opus => "opus",
            Model::Sonnet => "sonnet",
            Model::Haiku => "haiku",
        }
    }
}

/// How hard Claude thinks before it acts: Claude Code's effort level
/// (`--effort`). Every model accepts every level; Claude Code adapts a level
/// a model does not distinguish (checked with Claude Code 2.1.335).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Thinking {
    /// The least thinking, fastest.
    Low,
    /// Medium.
    Medium,
    /// High.
    High,
    /// Extra high.
    ExtraHigh,
    /// The most thinking, slowest.
    Max,
}

impl Thinking {
    /// Every level, least thinking first, in the order a select lists them.
    pub const ALL: [Thinking; 5] = [
        Thinking::Low,
        Thinking::Medium,
        Thinking::High,
        Thinking::ExtraHigh,
        Thinking::Max,
    ];

    /// The name shown in the interface, such as `Extra high`.
    pub fn label(self) -> &'static str {
        match self {
            Thinking::Low => "Low",
            Thinking::Medium => "Medium",
            Thinking::High => "High",
            Thinking::ExtraHigh => "Extra high",
            Thinking::Max => "Max",
        }
    }

    fn effort(self) -> &'static str {
        match self {
            Thinking::Low => "low",
            Thinking::Medium => "medium",
            Thinking::High => "high",
            Thinking::ExtraHigh => "xhigh",
            Thinking::Max => "max",
        }
    }
}

/// What a session needs. Only the project folder and misketch's endpoint are
/// required; [`SessionOptions::new`] leaves the rest at Claude Code's
/// defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionOptions {
    /// The project folder. Claude Code runs there, and its `.mcp.json`
    /// servers are added to the session.
    pub project_dir: PathBuf,
    /// misketch's own MCP server, from [`crate::ToolServer::endpoint`].
    pub misketch: HttpEndpoint,
    /// The model; `None` uses the person's Claude Code default.
    pub model: Option<Model>,
    /// How hard Claude thinks; `None` uses Claude Code's default.
    pub thinking: Option<Thinking>,
    /// A session id from [`crate::SessionInfo::session_id`] to continue that
    /// conversation; `None` starts a new one.
    pub resume: Option<String>,
}

impl SessionOptions {
    /// A new conversation in `project_dir` with misketch's tools.
    pub fn new(project_dir: impl Into<PathBuf>, misketch: HttpEndpoint) -> Self {
        Self {
            project_dir: project_dir.into(),
            misketch,
            model: None,
            thinking: None,
            resume: None,
        }
    }
}

/// Why a session could not start. The message says what to do next.
#[derive(Debug, Error)]
pub enum StartError {
    /// The process could not be launched.
    #[error(
        "Could not start Claude Code ({path}): {source}. Check that the project folder exists and Claude Code is installed."
    )]
    Launch {
        /// The binary.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// An MCP configuration file is broken.
    #[error(transparent)]
    McpConfig(#[from] McpConfigError),
}

/// [`Session::send`] failed because the process has ended.
#[derive(Debug, Error)]
#[error("Claude Code has stopped. Start a new session to continue the conversation.")]
pub struct SessionEnded;

/// A Claude Code conversation running as a subprocess. It stays alive across
/// turns: [`Session::send`] starts a turn, [`Session::events`] reports it,
/// [`Session::interrupt`] cuts it short.
///
/// Dropping the session stops the process.
pub struct Session {
    child: Arc<Mutex<Child>>,
    /// Shared with the reader, which answers Claude Code's control requests;
    /// `None` once the session is stopping.
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    events: Events,
    interrupted: Arc<AtomicBool>,
    next_request: AtomicU64,
}

impl ClaudeCode {
    /// Starts a session with misketch's tools, the app-level MCP servers and
    /// the project's. The process starts idle; Claude does nothing until
    /// [`Session::send`].
    ///
    /// # Errors
    ///
    /// Fails if an MCP configuration file is broken or the process cannot be
    /// launched. Later problems (not signed in, a server that does not
    /// connect) arrive as events.
    pub fn start(&self, options: &SessionOptions) -> Result<Session, StartError> {
        let mcp = session_mcp_config(&options.misketch, &options.project_dir)?;
        let launch_error = |source| StartError::Launch {
            path: self.path.clone(),
            source,
        };
        let mut child = Command::new(&self.path)
            .args(arguments(options, &mcp.json, &mcp.server_names))
            .current_dir(&options.project_dir)
            .env("PATH", &self.search_path)
            // Claude Code treats this as being nested inside another session.
            .env_remove("CLAUDECODE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(launch_error)?;
        let (stdin, stdout, stderr) =
            match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
                (Some(stdin), Some(stdout), Some(stderr)) => (stdin, stdout, stderr),
                _ => unreachable!("all three pipes were requested"),
            };

        let child = Arc::new(Mutex::new(child));
        let stdin = Arc::new(Mutex::new(Some(stdin)));
        let interrupted = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = async_channel::unbounded();
        let stderr_tail = collect_stderr(stderr);
        let reader = Reader {
            child: child.clone(),
            stdin: stdin.clone(),
            interrupted: interrupted.clone(),
            sender,
            stderr_tail,
        };
        thread::Builder::new()
            .name("claude-code-output".into())
            .spawn(move || reader.run(stdout))
            .map_err(launch_error)?;
        Ok(Session {
            child,
            stdin,
            events: Events { receiver },
            interrupted,
            next_request: AtomicU64::new(1),
        })
    }
}

/// Every command-line decision for a session, in one place.
fn arguments(options: &SessionOptions, mcp_config: &str, server_names: &[String]) -> Vec<OsString> {
    let allowed_tools: Vec<String> = server_names
        .iter()
        .map(|name| format!("mcp__{name}__*"))
        .chain(["WebFetch".to_owned(), "WebSearch".to_owned()])
        .collect();
    let mut arguments: Vec<OsString> = [
        "--print",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--strict-mcp-config",
        "--mcp-config",
        mcp_config,
        "--allowedTools",
        &allowed_tools.join(","),
        "--tools",
        BUILT_IN_TOOLS,
        "--append-system-prompt",
        INSTRUCTIONS,
    ]
    .iter()
    .map(OsString::from)
    .collect();
    if let Some(model) = options.model {
        arguments.extend(["--model".into(), model.alias().into()]);
    }
    if let Some(thinking) = options.thinking {
        arguments.extend(["--effort".into(), thinking.effort().into()]);
    }
    if let Some(session_id) = &options.resume {
        arguments.extend(["--resume".into(), session_id.into()]);
    }
    arguments
}

impl Session {
    /// Sends a message from the person, which starts a turn: text, or a
    /// [`Prompt`] with reference images. A message sent while a turn runs
    /// is queued by Claude Code and answered after it.
    ///
    /// # Errors
    ///
    /// [`SessionEnded`] if the process is gone; [`Event::Exited`] says why.
    pub fn send(&self, prompt: impl Into<Prompt>) -> Result<(), SessionEnded> {
        self.interrupted.store(false, Ordering::SeqCst);
        self.write(&json!({
            "type": "user",
            "session_id": "",
            "parent_tool_use_id": null,
            "message": { "role": "user", "content": prompt.into().content() },
        }))
    }

    /// The session's events. Every call returns a handle to the same stream;
    /// each event is delivered once, to whichever handle receives it first.
    pub fn events(&self) -> Events {
        self.events.clone()
    }

    /// Stops the current turn and keeps the session: the turn ends with
    /// [`crate::TurnOutcome::Interrupted`] and the next [`Session::send`]
    /// continues the conversation. Does nothing when no turn is running or
    /// the process has ended.
    pub fn interrupt(&self) {
        self.interrupted.store(true, Ordering::SeqCst);
        let request_id = format!(
            "misketch-{}",
            self.next_request.fetch_add(1, Ordering::SeqCst)
        );
        let _ = self.write(&json!({
            "type": "control_request",
            "request_id": request_id,
            "request": { "subtype": "interrupt" },
        }));
    }

    /// Ends the session and its process: interrupts any turn, closes the
    /// input so Claude Code exits on its own, then asks it to terminate and
    /// finally kills it if it is still running. Blocks for at most about a
    /// second, so closing a window or quitting never leaves a Claude Code
    /// process behind. [`Event::Exited`] follows. Stopping twice does
    /// nothing more.
    pub fn stop(&self) {
        self.interrupt();
        if lock(&self.stdin).take().is_none() {
            return;
        }
        if self.exits_within(STOP_GRACE) {
            return;
        }
        let pid = lock(&self.child).id();
        // A polite SIGTERM first so Claude Code can save its transcript;
        // `kill` avoids unsafe code for the signal.
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if self.exits_within(STOP_GRACE) {
            return;
        }
        let mut child = lock(&self.child);
        let _ = child.kill();
        let _ = child.wait();
    }

    /// Waits up to `limit` for the process to exit; whether it did.
    fn exits_within(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if !matches!(lock(&self.child).try_wait(), Ok(None)) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(STOP_POLL);
        }
    }

    fn write(&self, message: &Value) -> Result<(), SessionEnded> {
        let mut stdin = lock(&self.stdin);
        let pipe = stdin.as_mut().ok_or(SessionEnded)?;
        let mut line = message.to_string();
        line.push('\n');
        pipe.write_all(line.as_bytes())
            .and_then(|()| pipe.flush())
            .map_err(|_| SessionEnded)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The receiving end of a session's events. Works from plain threads
/// ([`Events::recv`], [`Events::try_recv`]) and from async code on any
/// executor ([`Events::next`]).
#[derive(Clone)]
pub struct Events {
    receiver: async_channel::Receiver<Event>,
}

impl Events {
    /// Waits for the next event. `None` once [`Event::Exited`] has been
    /// received and nothing is left.
    pub fn recv(&self) -> Option<Event> {
        self.receiver.recv_blocking().ok()
    }

    /// The next event if one is waiting.
    pub fn try_recv(&self) -> Option<Event> {
        self.receiver.try_recv().ok()
    }

    /// Waits for the next event without blocking the thread. `None` once
    /// [`Event::Exited`] has been received and nothing is left.
    pub async fn next(&self) -> Option<Event> {
        self.receiver.recv().await.ok()
    }
}

/// Reads Claude Code's output on its own thread and turns it into events.
struct Reader {
    child: Arc<Mutex<Child>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    interrupted: Arc<AtomicBool>,
    sender: async_channel::Sender<Event>,
    stderr_tail: Arc<Mutex<Vec<u8>>>,
}

impl Reader {
    fn run(self, stdout: impl Read) {
        let mut decoder = Decoder::default();
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message.get("type").and_then(Value::as_str) == Some("control_request") {
                self.decline(&message);
                continue;
            }
            let interrupted = self.interrupted.load(Ordering::SeqCst);
            for event in decoder.decode(&message, interrupted) {
                if matches!(event, Event::TurnFinished(_)) {
                    self.interrupted.store(false, Ordering::SeqCst);
                }
                let _ = self.sender.send_blocking(event);
            }
        }
        let code = self.wait();
        let stderr = String::from_utf8_lossy(&lock(&self.stderr_tail))
            .trim()
            .to_owned();
        let _ = self.sender.send_blocking(Event::Exited { code, stderr });
    }

    /// Answers a request Claude Code sends its host (a permission prompt, a
    /// hook) with an error, so it never waits for an answer that will not
    /// come. misketch decides permissions up front with `--allowedTools`.
    fn decline(&self, request: &Value) {
        let request_id = request.get("request_id").cloned().unwrap_or(Value::Null);
        let reply = json!({
            "type": "control_response",
            "response": {
                "subtype": "error",
                "request_id": request_id,
                "error": "misketch does not answer this request",
            },
        });
        if let Some(pipe) = lock(&self.stdin).as_mut() {
            let _ = writeln!(pipe, "{reply}").and_then(|()| pipe.flush());
        }
    }

    fn wait(&self) -> Option<i32> {
        loop {
            match lock(&self.child).try_wait() {
                Ok(Some(status)) => return status.code(),
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Err(_) => return None,
            }
        }
    }
}

fn collect_stderr(stderr: impl Read + Send + 'static) -> Arc<Mutex<Vec<u8>>> {
    let tail = Arc::new(Mutex::new(Vec::new()));
    let writer = tail.clone();
    let _ = thread::Builder::new()
        .name("claude-code-stderr".into())
        .spawn(move || {
            let mut stderr = stderr;
            let mut buffer = [0u8; 4096];
            while let Ok(read) = stderr.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                let mut tail = lock(&writer);
                tail.extend_from_slice(&buffer[..read]);
                let excess = tail.len().saturating_sub(STDERR_TAIL_BYTES);
                tail.drain(..excess);
            }
        });
    tail
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
