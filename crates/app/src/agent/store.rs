//! How threads are kept on disk: one JSON file per thread under
//! `<state folder>/agent/threads/`, written atomically, and the reference
//! images their messages carried under `<state folder>/agent/images/`.
//! Nothing outside this module knows the paths or the format.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use misketch_agent::{Model, Thinking};
use misketch_core::NodeId;
use misketch_editor::CommentId;
use serde::{Deserialize, Serialize};

use super::steps::RunLog;
use super::tags::{self, LayerTag};

/// Threads, inside the state folder.
const THREADS: &str = "agent/threads";
/// Reference images, inside the state folder.
const IMAGES: &str = "agent/images";
/// The single conversation kept before threads existed.
const OLD_CONVERSATION: &str = "agent/conversation.json";

/// The answer to a request whose run was cut off by quitting.
const STOPPED_BY_CLOSING: &str =
    "Stopped when misketch closed. Send the request again to continue.";

/// Identifies a thread within its project. Ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ThreadId(pub u64);

/// Where a thread was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Origin {
    /// The Agent tab's composer.
    ThreadPanel,
    /// The command bar's "Ask Claude".
    CommandBar,
    /// A comment: the thread is pinned there.
    Comment {
        /// The comment.
        comment: CommentId,
    },
}

/// Who wrote a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    /// The person at this computer.
    You,
    /// Claude.
    Claude,
}

/// How the run behind one of Claude's replies ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It finished.
    Done,
    /// It was stopped, or it failed; the reply or the problem after it says
    /// why.
    Stopped,
    /// It finished with a question for the person, not answered or dismissed
    /// yet.
    Question,
}

/// The selection a message of an earlier version carried beside its text.
/// Read so that it can become a tag in the text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum OldSelection {
    Layer { layer: NodeId, name: String },
    Layers { layers: Vec<NodeId> },
}

/// A reference image a person's message carried, kept as a file so the
/// thread shows it after a restart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredImage {
    /// The file's name inside the images folder.
    file: String,
    /// The name it had when it was added (`moodboard.png`, or `Pasted
    /// image`), for the tooltip.
    pub name: String,
    /// Its size in pixels, when it could be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(u32, u32)>,
}

impl StoredImage {
    /// Where the image file is, for the thumbnail.
    pub fn path(&self, state_folder: &Path) -> PathBuf {
        state_folder.join(IMAGES).join(&self.file)
    }

    /// Whether the file name stays inside the images folder: a plain name,
    /// with no path separator and not `.` or `..`. A thread file someone
    /// edited could name any file otherwise.
    fn stays_in_folder(&self) -> bool {
        !self.file.is_empty()
            && !self.file.contains(['/', '\\'])
            && self.file != "."
            && self.file != ".."
    }
}

/// The comment message an earlier version made a thread's message from.
/// Read so that the comment's messages are not taken over twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct OldCommentMessage {
    /// The message within its comment.
    pub message: CommentId,
}

/// One message in a thread, as kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Who wrote it.
    pub author: Author,
    /// The text, as written.
    pub text: String,
    /// When it was written, in milliseconds since the Unix epoch.
    pub time: u64,
    /// Whether the text reports a problem (not signed in, a failed run).
    #[serde(default)]
    pub problem: bool,
    /// Said at the thread's pin without being sent to Claude: what a comment
    /// held before the thread, or an MCP client's reply there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub noted: bool,
    /// The comment message an earlier version made it from.
    #[serde(default, rename = "comment", skip_serializing_if = "Option::is_none")]
    pub(super) old_comment: Option<OldCommentMessage>,
    /// The layer tags in the text, in text order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<LayerTag>,
    /// The selection kept beside the text by an earlier version, until it
    /// is made a tag on loading.
    #[serde(default, rename = "selection", skip_serializing)]
    pub(super) old_selection: Option<OldSelection>,
    /// The reference images a person's message carried.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<StoredImage>,
    /// The editor run a reply's request made. Run ids are never reused, so
    /// one whose history is gone names nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    /// How many history entries the run made.
    #[serde(default)]
    pub changes: usize,
    /// What a reply's run did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<RunLog>,
    /// How a reply's run ended; `None` while it is being written, and for a
    /// person's messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
}

impl Message {
    /// A message written now.
    pub fn new(author: Author, text: impl Into<String>) -> Self {
        Self {
            author,
            text: text.into(),
            time: now_millis(),
            problem: false,
            noted: false,
            old_comment: None,
            tags: Vec::new(),
            old_selection: None,
            images: Vec::new(),
            run: None,
            changes: 0,
            log: None,
            outcome: None,
        }
    }

    /// Puts the selection an earlier version kept beside the text at its
    /// start, as a tag.
    fn tag_old_selection(&mut self) {
        let Some(selection) = self.old_selection.take() else {
            return;
        };
        let (words, layers) = match selection {
            OldSelection::Layer { layer, name } => (tags::tag_words(&name), vec![layer]),
            OldSelection::Layers { layers } => {
                (tags::tag_words(&format!("{} layers", layers.len())), layers)
            }
        };
        self.tags.insert(
            0,
            LayerTag {
                start: 0,
                end: words.len(),
                layers,
            },
        );
        self.text = format!("{words} {}", self.text);
    }

    /// Something said at a pin at `time` that was never sent to Claude.
    pub fn noted(author: Author, text: impl Into<String>, time: u64) -> Self {
        Self {
            time,
            noted: true,
            outcome: (author == Author::Claude).then_some(Outcome::Done),
            ..Self::new(author, text)
        }
    }

    /// A problem Claude reports; it ends the run as stopped.
    pub fn problem(text: impl Into<String>) -> Self {
        Self {
            problem: true,
            outcome: Some(Outcome::Stopped),
            ..Self::new(Author::Claude, text)
        }
    }
}

/// Everything kept about one thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The thread's id, also its file name.
    pub id: ThreadId,
    /// Its title (DESIGN.md §10).
    pub title: String,
    /// Where it was started.
    pub origin: Origin,
    /// The model for its next message.
    pub model: Model,
    /// The thinking level for its next message.
    pub thinking: Thinking,
    /// The Claude Code session id, for `--resume`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_session: Option<String>,
    /// The model id Claude Code reported for the last run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_model: Option<String>,
    /// Messages, oldest first.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// When it was started, in milliseconds since the Unix epoch.
    pub created: u64,
    /// When something last happened in it, in milliseconds since the Unix
    /// epoch.
    pub last_activity: u64,
    /// What the Claude Code conversation has cost so far, in US dollars, to
    /// tell each run's share; `None` when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_cost: Option<f64>,
    /// MCP servers already reported as failing in this thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reported_servers: Vec<String>,
}

impl Record {
    /// A new thread with no messages yet.
    pub fn new(id: ThreadId, origin: Origin, model: Model, thinking: Thinking) -> Self {
        let now = now_millis();
        Self {
            id,
            title: String::new(),
            origin,
            model,
            thinking,
            claude_session: None,
            reported_model: None,
            messages: Vec::new(),
            created: now,
            last_activity: now,
            claude_cost: None,
            reported_servers: Vec::new(),
        }
    }

    /// Writes the thread to `state_folder`, atomically. A failure is
    /// reported and otherwise ignored: the thread keeps working, it only
    /// will not survive a restart.
    pub fn save(&self, state_folder: &Path) {
        let path = thread_path(state_folder, self.id);
        let result = (|| {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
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

    /// Removes the thread's file and its images. Missing files are fine.
    pub fn delete(&self, state_folder: &Path) {
        let _ = fs::remove_file(thread_path(state_folder, self.id));
        let prefix = image_prefix(self.id);
        let Ok(entries) = fs::read_dir(state_folder.join(IMAGES)) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Every thread kept in `state_folder`, after moving the old single
/// conversation into a thread of its own. A thread's id is its file's name,
/// whatever the file says, so a copied file is a thread of its own;
/// unreadable files, and files not named by an id, are skipped. Images
/// that name a file outside the images folder are dropped. A request whose
/// run was cut off by quitting gets an answer that says so. `model` and
/// `thinking` go to a migrated conversation.
pub fn load_all(state_folder: &Path, model: Model, thinking: Thinking) -> Vec<Record> {
    migrate_old_conversation(state_folder, model, thinking);
    let Ok(entries) = fs::read_dir(state_folder.join(THREADS)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(|path| {
            let id = path.file_stem()?.to_str()?.parse::<u64>().ok()?;
            let text = fs::read_to_string(&path).ok()?;
            let mut record = serde_json::from_str::<Record>(&text).ok()?;
            record.id = ThreadId(id);
            Some(record)
        })
        .map(|mut record| {
            for message in &mut record.messages {
                message.images.retain(StoredImage::stays_in_folder);
                message.tag_old_selection();
                let text = &message.text;
                message.tags.retain(|tag| text.get(tag.range()).is_some());
            }
            answer_cut_off_requests(&mut record.messages);
            record
        })
        .collect()
}

/// Keeps an image a person's message carries as a file of `thread`, and
/// returns how the message refers to it.
///
/// # Errors
///
/// Fails if the images folder cannot be written.
pub fn store_image(
    state_folder: &Path,
    thread: ThreadId,
    name: &str,
    bytes: &[u8],
) -> io::Result<StoredImage> {
    let folder = state_folder.join(IMAGES);
    fs::create_dir_all(&folder)?;
    let extension = match imagesize::image_type(bytes) {
        Ok(imagesize::ImageType::Jpeg) => "jpg",
        Ok(imagesize::ImageType::Gif) => "gif",
        Ok(imagesize::ImageType::Webp) => "webp",
        _ => "png",
    };
    let stamp = now_millis();
    let file = (0..)
        .map(|index| format!("{}{stamp}-{index}.{extension}", image_prefix(thread)))
        .find(|file| !folder.join(file).exists())
        .unwrap_or_default();
    fs::write(folder.join(&file), bytes)?;
    let size = imagesize::blob_size(bytes)
        .ok()
        .map(|size| (size.width as u32, size.height as u32));
    Ok(StoredImage {
        file,
        name: name.to_owned(),
        size,
    })
}

/// Removes image files of a message that no message of the thread refers
/// to any more (a cancelled queued message).
pub fn forget_images(state_folder: &Path, images: &[StoredImage], kept: &[Message]) {
    for image in images {
        let referenced = kept
            .iter()
            .any(|message| message.images.iter().any(|other| other.file == image.file));
        if !referenced {
            let _ = fs::remove_file(image.path(state_folder));
        }
    }
}

/// A fresh thread id: the current time in milliseconds, past every id in
/// `taken`.
pub fn new_id<'a>(taken: impl IntoIterator<Item = &'a ThreadId>) -> ThreadId {
    let highest = taken.into_iter().map(|id| id.0).max().unwrap_or(0);
    ThreadId(now_millis().max(highest + 1))
}

/// Milliseconds since the Unix epoch.
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

fn thread_path(state_folder: &Path, id: ThreadId) -> PathBuf {
    state_folder.join(THREADS).join(format!("{}.json", id.0))
}

fn image_prefix(thread: ThreadId) -> String {
    format!("{}-", thread.0)
}

/// Gives every person's message left without a reply (the app quit during
/// its run) a stopped reply that says so, and marks a reply cut off while
/// being written as stopped.
fn answer_cut_off_requests(messages: &mut Vec<Message>) {
    messages.retain(|message| {
        !message.text.trim().is_empty() || !message.images.is_empty() || message.log.is_some()
    });
    let mut index = 0;
    while index < messages.len() {
        let message = &mut messages[index];
        if message.author == Author::Claude && message.outcome.is_none() {
            message.outcome = Some(Outcome::Stopped);
            if message.text.trim().is_empty() {
                message.text = STOPPED_BY_CLOSING.to_owned();
            }
            if let Some(log) = &mut message.log {
                log.end_cut_off();
            }
        }
        let unanswered = messages[index].author == Author::You
            && !messages[index].noted
            && messages[index + 1..]
                .iter()
                .find(|next| !next.noted)
                .is_none_or(|next| next.author == Author::You);
        if unanswered {
            let mut stopped = Message::new(Author::Claude, STOPPED_BY_CLOSING);
            stopped.time = messages[index].time;
            stopped.outcome = Some(Outcome::Stopped);
            messages.insert(index + 1, stopped);
        }
        index += 1;
    }
}

/// The conversation file of the version before threads.
#[derive(Deserialize)]
struct OldConversation {
    #[serde(default)]
    claude_session: Option<String>,
    #[serde(default)]
    messages: Vec<OldMessage>,
    #[serde(default)]
    reported_servers: Vec<String>,
}

#[derive(Deserialize)]
struct OldMessage {
    author: Author,
    text: String,
    time: u64,
    #[serde(default)]
    changes: usize,
    #[serde(default)]
    problem: bool,
    #[serde(default)]
    comment: Option<u64>,
}

/// Moves `agent/conversation.json` into the first thread and removes it.
/// An empty or unreadable one is removed without a thread. If the thread
/// is there already (an earlier launch moved it but could not remove the
/// old file), it is kept as it is, with what was added to it since.
fn migrate_old_conversation(state_folder: &Path, model: Model, thinking: Thinking) {
    let path = state_folder.join(OLD_CONVERSATION);
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    if let Ok(old) = serde_json::from_str::<OldConversation>(&text)
        && let Some(first) = old.messages.first()
    {
        let id = ThreadId(first.time);
        if thread_path(state_folder, id).exists() {
            let _ = fs::remove_file(path);
            return;
        }
        let mut record = Record::new(id, Origin::ThreadPanel, model, thinking);
        record.created = first.time;
        record.last_activity = old.messages.last().map_or(first.time, |last| last.time);
        record.claude_session = old.claude_session;
        record.reported_servers = old.reported_servers;
        record.title = old
            .messages
            .iter()
            .find(|message| message.author == Author::You)
            .map(|message| title_from(&message.text))
            .unwrap_or_default();
        record.messages = old
            .messages
            .into_iter()
            .map(|old| Message {
                problem: old.problem,
                changes: old.changes,
                time: old.time,
                old_comment: old.comment.map(|comment| OldCommentMessage {
                    message: CommentId(comment),
                }),
                outcome: (old.author == Author::Claude).then_some(if old.problem {
                    Outcome::Stopped
                } else {
                    Outcome::Done
                }),
                ..Message::new(old.author, old.text)
            })
            .collect();
        record.save(state_folder);
        if !thread_path(state_folder, record.id).exists() {
            // Keep the old file rather than lose the conversation.
            return;
        }
    }
    let _ = fs::remove_file(path);
}

/// Most characters in a title (DESIGN.md §10).
const TITLE_CHARS: usize = crate::theme::metrics::THREAD_TITLE_MAX;

/// A thread's title from the request that started it: its first line, cut
/// at a word to at most 60 characters (a single longer word is cut where
/// the limit falls).
pub fn title_from(request: &str) -> String {
    let request = tags::plain(request);
    // One space between words: a tag brings its own beside the ones around
    // it.
    let line = request
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    if line.chars().count() <= TITLE_CHARS {
        return line;
    }
    let limit = line
        .char_indices()
        .nth(TITLE_CHARS)
        .map_or(line.len(), |(at, _)| at);
    let head = &line[..limit];
    // Cutting right before a space keeps the last word whole.
    let at_word = line[limit..].starts_with(char::is_whitespace);
    let cut = if at_word {
        head
    } else {
        head.rfind(char::is_whitespace)
            .map_or(head, |space| &head[..space])
    };
    cut.trim_end()
        .trim_end_matches([',', ';', ':', '-', '·'])
        .trim_end()
        .to_owned()
}
