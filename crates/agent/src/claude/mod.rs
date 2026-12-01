//! The Claude Code CLI: finding it, running a session, reading its events.

mod events;
mod install;
mod session;

pub use events::{
    Event, McpServerStatus, PermissionDenial, SessionInfo, TurnOutcome, TurnSummary, Usage,
};
pub use install::{ClaudeCode, FindError};
pub use session::{Events, Session, SessionEnded, SessionOptions, StartError};
