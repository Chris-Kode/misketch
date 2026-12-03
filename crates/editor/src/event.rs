//! What observers learn after each command: the change feed and the
//! requests only the host application can carry out.

use std::path::PathBuf;

use misketch_core::{Change, NodeId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{ActorId, Clipboard};

/// Something that happened in the editor, in the order it happened.
/// Drained with [`crate::Editor::drain_events`].
#[derive(Clone, Debug)]
pub enum Event {
    /// The document changed. The renderer invalidates from
    /// [`Change::touched`].
    Document(Change),
    /// Layers an agent just created, for the client to bring into view
    /// gently. Follows the [`Event::Document`] that adds them.
    Arrived(Vec<NodeId>),
    /// An actor's selection changed.
    Selection(ActorId),
    /// An actor joined, left, or changed page, cursor, viewport, status or
    /// follow target, or their prototype player changed.
    Actor(ActorId),
    /// The history list changed: an entry was added, extended, undone or
    /// redone, a run started, ended or was reverted, or a version of the
    /// file was saved.
    History,
    /// A comment was added, answered, resolved, reopened, edited, deleted
    /// or handed to a thread.
    Comments,
    /// A reply was made to a comment a thread keeps: the host adds it there.
    CommentReply {
        /// The comment.
        comment: crate::CommentId,
        /// What was said.
        message: crate::Message,
    },
    /// The host application is asked to do something.
    Host(HostAction),
    /// Too many events piled up without being drained, and the oldest were
    /// dropped (host actions are always kept). Re-read all editor state.
    Lagged,
}

/// A request only the host application can carry out. Commands queue these
/// as [`Event::Host`] so that the person and the agent reach them the same
/// way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum HostAction {
    /// Create a project folder; `None` asks the person where.
    NewProject {
        /// The folder to create.
        path: Option<PathBuf>,
    },
    /// Open a project folder; `None` shows a folder picker.
    OpenProject {
        /// The folder to open.
        path: Option<PathBuf>,
    },
    /// Write rendered export files.
    WriteFiles {
        /// The folder to write to; `None` uses the project's `exports/`.
        folder: Option<PathBuf>,
        /// The files, already encoded.
        files: Vec<ExportFile>,
    },
    /// Ask the person for an image file and place it.
    PlaceImage,
    /// Ask the person for an image file, add it to the assets, and run
    /// `fill.set_image` again with its hash for these layers and index.
    PickImageFill {
        /// The layers to fill.
        layers: Vec<NodeId>,
        /// Which fill to replace; `None` replaces all fills.
        index: Option<usize>,
    },
    /// Put data other than layers on the system clipboard, such as a PNG
    /// image or SVG text.
    WriteClipboardData {
        /// The data's media type, such as `image/png` or `image/svg+xml`.
        media_type: String,
        /// The data.
        bytes: Vec<u8>,
    },
    /// Show or hide both side panels.
    TogglePanels,
    /// Switch the interface theme.
    SetTheme {
        /// The theme to use.
        theme: Theme,
    },
    /// Open the command bar.
    OpenCommandBar,
    /// Check GitHub releases for a newer version.
    CheckForUpdates,
    /// Quit the application.
    Quit,
    /// Put the content on the system clipboard. Only queued for humans, so
    /// an agent's copy never replaces what the person copied.
    WriteClipboard {
        /// The copied layers.
        content: Clipboard,
    },
}

/// One rendered export file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportFile {
    /// The file name, such as `Card@2x.png`.
    pub name: String,
    /// The encoded contents.
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for ExportFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} bytes)", self.name, self.bytes.len())
    }
}

/// The interface theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Follow the operating system.
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

/// A bounded queue of events.
#[derive(Debug, Default)]
pub(crate) struct Events {
    queue: Vec<Event>,
}

impl Events {
    /// Past this many undrained events, older non-host events collapse
    /// into [`Event::Lagged`].
    const LIMIT: usize = 10_000;

    pub(crate) fn push(&mut self, event: Event) {
        if self.queue.len() >= Self::LIMIT {
            self.queue
                .retain(|event| matches!(event, Event::Host(_) | Event::Lagged));
            if !self
                .queue
                .iter()
                .any(|event| matches!(event, Event::Lagged))
            {
                self.queue.push(Event::Lagged);
            }
        }
        self.queue.push(event);
    }

    pub(crate) fn drain(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.queue)
    }
}
