//! The headless misketch editor: a document plus the actors working on it,
//! the command set they share, and the history of what each of them did.
//!
//! The person and the agent are both [`Actor`]s and change the file only
//! through [`Command`]s run by an [`Editor`]. The GPUI client and the agent's
//! MCP server are thin layers over this crate: menus, shortcuts, the command
//! bar and the agent's tool list are all generated from
//! [`Editor::commands`].
//!
//! A typical client loop, in outline:
//!
//! ```ignore
//! let mut editor = Editor::new(project.document().clone(), project.assets().clone());
//! let you = editor.you();
//! editor.run(you, RectangleCreate { width: Some(200.0), ..Default::default() })?;
//! editor.run_json(agent, "fill.set", json!({ "fills": ["#1F5EFF"] }))?;
//! for event in editor.drain_events() { /* repaint, invalidate, run host actions */ }
//! ```

mod actor;
mod build;
mod clipboard;
mod command;
pub mod commands;
mod comments;
mod css;
mod describe;
mod editor;
mod event;
mod geometry;
mod history;
mod native;
mod player;
mod properties;
mod registry;
pub mod snap;
pub mod text_index;
mod tokens;
mod web;

pub use actor::{AGENT_NAME, Actor, ActorId, ActorKind, Editing, Status, ViewOptions, Viewport};
pub use build::{Created, LayerKind, LayerSpec};
pub use clipboard::{Clipboard, CopiedLayer};
pub use command::{
    Category, Command, CommandError, CommandInfo, CommandKind, Context, Shortcut, Targets,
};
pub use comments::{Comment, CommentAnchor, CommentId, Comments, Message};
pub use editor::Editor;
pub use event::{Event, ExportFile, HostAction, Theme};
pub use history::{Entry, EntryId, History, Run, RunId, RunOutcome};
pub use player::{OpenOverlay, Player, PlayerError, RunningTransition};
pub use properties::{
    ArcArgs, AutoLayoutArgs, ConstraintArgs, CornerRadius, MaskSetting, PaddingInput, PaintInput,
    Properties, SizingArgs, StrokeArgs, TextStyleArgs,
};
pub use web::{CodeImage, WebCode};
