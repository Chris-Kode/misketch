//! The file thread's messages and the Claude Code conversation behind them,
//! kept in the project's state folder so reopening the project continues it.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Where the conversation is kept, inside the project's state folder.
const FILE: &str = "agent/conversation.json";

/// The answer to a request whose run was cut off by quitting.
const STOPPED_BY_CLOSING: &str =
    "Stopped when misketch closed. Send the request again to continue.";

/// Who wrote a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    /// The person at this computer.
    You,
    /// Claude.
    Claude,
}

/// One message in the thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Who wrote it.
    pub author: Author,
    /// The text, as written.
    pub text: String,
    /// When it was written, in milliseconds since the Unix epoch.
    pub time: u64,
    /// The editor run the message's request made, for Revert run and the
    /// history link. Runs do not survive a restart, so this is only kept
    /// for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    /// How many history entries the run made.
    #[serde(default)]
    pub changes: usize,
    /// Whether the text reports a problem (not signed in, a failed turn).
    #[serde(default)]
    pub problem: bool,
    /// The comment thread the message was written in, when the person
    /// asked Claude with an @mention in a comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<u64>,
}

impl Message {
    /// A message written now.
    pub fn new(author: Author, text: impl Into<String>) -> Self {
        Self {
            author,
            text: text.into(),
            time: now_millis(),
            run: None,
            changes: 0,
            problem: false,
            comment: None,
        }
    }

    /// A problem Claude reports in the thread.
    pub fn problem(text: impl Into<String>) -> Self {
        Self {
            problem: true,
            ..Self::new(Author::Claude, text)
        }
    }
}

/// The messages and the Claude Code session that holds the model's side of
/// them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    /// The Claude Code session id, for `--resume`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_session: Option<String>,
    /// Messages, oldest first.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// MCP servers already reported as failing in this conversation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reported_servers: Vec<String>,
}

impl Conversation {
    /// The conversation saved in `state_folder`, or an empty one if there is
    /// none or it cannot be read. A reply cut off by quitting mid-run is
    /// dropped.
    pub fn load(state_folder: &Path) -> Self {
        let mut conversation: Self = fs::read_to_string(path(state_folder))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        conversation
            .messages
            .retain(|message| !message.text.trim().is_empty());
        // A request whose run was cut off by quitting gets an answer that
        // says so, instead of hanging unanswered.
        let mut index = 0;
        while index < conversation.messages.len() {
            let unanswered = conversation.messages[index].author == Author::You
                && conversation
                    .messages
                    .get(index + 1)
                    .is_none_or(|next| next.author == Author::You);
            if unanswered {
                let mut stopped = Message::new(Author::Claude, STOPPED_BY_CLOSING);
                stopped.time = conversation.messages[index].time;
                conversation.messages.insert(index + 1, stopped);
            }
            index += 1;
        }
        conversation
    }

    /// Writes the conversation to `state_folder`, atomically. A failure is
    /// reported and otherwise ignored: the thread keeps working, it only
    /// will not survive a restart.
    pub fn save(&self, state_folder: &Path) {
        let path = path(state_folder);
        let result = (|| {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
            let temporary = path.with_extension("json.tmp");
            fs::write(&temporary, text)?;
            fs::rename(&temporary, &path)
        })();
        if let Err(error) = result {
            eprintln!(
                "misketch: could not save the thread to {}: {error}",
                path.display()
            );
        }
    }
}

fn path(state_folder: &Path) -> PathBuf {
    state_folder.join(FILE)
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}
