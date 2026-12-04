//! The Claude Code CLI: finding it, running a session, reading its events.

mod events;
mod install;
mod prompt;
mod session;

pub use events::{
    Event, McpServerStatus, PermissionDenial, SessionInfo, ToolDraft, TurnOutcome, TurnSummary,
    Usage,
};
pub use install::{ClaudeCode, FindError};
pub(crate) use prompt::media_type;
pub use prompt::{ImageError, Prompt};
pub use session::{Events, Model, Session, SessionEnded, SessionOptions, StartError, Thinking};
