//! Connects Claude Code to a misketch editor: runs the installed `claude`
//! CLI as an actor in the file and serves the editor's commands over MCP.
//!
//! Two halves, each hiding one protocol:
//!
//! - **Serving tools.** [`EditorTools`] is the [`ToolHost`] for one
//!   conversation: it runs the editor's commands as an agent actor that is
//!   in the file only while it works ([`EditorTools::begin_run`],
//!   [`EditorTools::end_run`]; it leaves on its own). Either
//!   [`ToolServer::start`] it on a loopback HTTP port (for the embedded
//!   agent, one server per working thread) or [`serve_stdio`] it (for
//!   `misketch mcp`). [`describe_tool_call`] turns a tool call into the
//!   words for what the thread is doing, and [`describe_step`] into the label
//!   and source of a reply's step.
//! - **Running Claude Code.** [`ClaudeCode::find`] locates the CLI,
//!   [`ClaudeCode::start`] opens a [`Session`] pointed at the tool server
//!   (with a [`Model`] and [`Thinking`] level), [`Session::send`] starts a
//!   turn with a [`Prompt`] (text and reference images),
//!   [`Session::events`] reports it, and [`Session::interrupt`] cuts it
//!   short.
//!
//! ```ignore
//! let tools = Arc::new(EditorTools::for_requests(access));
//! let server = ToolServer::start(tools.clone())?;
//! let claude = ClaudeCode::find()?;
//! let mut options = SessionOptions::new(project_dir, server.endpoint().clone());
//! options.model = Some(Model::Opus);
//! options.thinking = Some(Thinking::Medium);
//! let session = claude.start(&options)?;
//! let (actor, run) = tools.begin_run("Make the header 64px tall").expect("file open");
//! session.send(Prompt::new("Make the header 64px tall").with_image_file("ref.png")?)?;
//! while let Some(event) = session.events().recv() { /* show it; end the run on TurnFinished */ }
//! tools.end_run(RunEnd::Done);
//! ```
//!
//! [`McpConfigFile`] reads and writes the MCP server lists (the project's
//! `.mcp.json` and the app-level one) that sessions pass on to Claude Code.
//! A project's own servers and its `.claude/` folder reach a session only
//! once the person allows them ([`ProjectTrust`]).

mod brief;
mod claude;
mod editor_tools;
mod mcp;
mod mcp_config;
mod tools;
mod trust;

pub use brief::ProjectBrief;
pub use claude::{
    ClaudeCode, Event, Events, FindError, ImageError, McpServerStatus, Model, PermissionDenial,
    Prompt, Session, SessionEnded, SessionInfo, SessionOptions, StartError, Thinking, ToolDraft,
    TurnOutcome, TurnSummary, Usage,
};
pub use editor_tools::{
    EditorAccess, EditorTools, RunEnd, ToolSource, describe_step, describe_tool_call,
};
pub use mcp::{HttpEndpoint, ToolServer, proxy_stdio, serve_stdio};
pub use mcp_config::{MISKETCH_SERVER, McpConfigError, McpConfigFile, McpServerConfig};
pub use tools::{Content, Tool, ToolHost, ToolOutput};
pub use trust::{ProjectItem, ProjectTrust};
