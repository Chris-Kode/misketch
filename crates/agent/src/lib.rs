//! Connects Claude Code to a misketch editor: runs the installed `claude`
//! CLI as an actor in the file and serves the editor's commands over MCP.
//!
//! Two halves, each hiding one protocol:
//!
//! - **Serving tools.** Implement [`ToolHost`] on top of the editor, then
//!   either [`ToolServer::start`] it on a loopback HTTP port (for the
//!   embedded agent) or [`serve_stdio`] it (for `misketch mcp`).
//! - **Running Claude Code.** [`ClaudeCode::find`] locates the CLI,
//!   [`ClaudeCode::start`] opens a [`Session`] pointed at the tool server,
//!   [`Session::send`] starts a turn, [`Session::events`] reports it, and
//!   [`Session::interrupt`] cuts it short.
//!
//! ```ignore
//! let server = ToolServer::start(host)?;
//! let claude = ClaudeCode::find()?;
//! let session = claude.start(&SessionOptions::new(project_dir, server.endpoint().clone()))?;
//! session.send("Make the header 64px tall")?;
//! while let Some(event) = session.events().recv() { /* show it */ }
//! ```
//!
//! [`McpConfigFile`] reads and writes the MCP server lists (the project's
//! `.mcp.json` and the app-level one) that sessions pass on to Claude Code.

mod claude;
mod editor_tools;
mod mcp;
mod mcp_config;
mod tools;

pub use claude::{
    ClaudeCode, Event, Events, FindError, McpServerStatus, PermissionDenial, Session, SessionEnded,
    SessionInfo, SessionOptions, StartError, TurnOutcome, TurnSummary, Usage,
};
pub use editor_tools::{EditorAccess, EditorTools};
pub use mcp::{HttpEndpoint, ToolServer, proxy_stdio, serve_stdio};
pub use mcp_config::{McpConfigError, McpConfigFile, McpServerConfig};
pub use tools::{Content, Tool, ToolHost, ToolOutput};
