//! What a Claude Code session reports, decoded leniently from its
//! `stream-json` output: unknown event types and fields are ignored.

use std::collections::HashMap;

use serde_json::Value;

use crate::mcp_config::MISKETCH_SERVER;

/// Longest tool result summary, in characters.
const SUMMARY_CHARS: usize = 300;

/// Something that happened in a [`crate::Session`], in the order it happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Claude Code started and connected its MCP servers. Sent once per
    /// session, when the first turn begins (Claude Code reports nothing
    /// before the first message). A session that fails to resume ends with
    /// [`Event::TurnFinished`] and [`Event::Exited`] without it.
    Started(SessionInfo),
    /// A piece of the reply text being written. Pieces arrive in order and
    /// add up to the next [`Event::Text`].
    TextDelta(String),
    /// A finished block of reply text.
    Text(String),
    /// Claude is writing the arguments of a call to one of misketch's tools:
    /// sent as they grow, before its [`Event::ToolStarted`].
    ToolDrafting(ToolDraft),
    /// Claude called a tool.
    ToolStarted {
        /// Identifies the call; the matching [`Event::ToolFinished`] carries
        /// the same id.
        id: String,
        /// The tool's full name; MCP tools are `mcp__<server>__<tool>`, so
        /// misketch's are `mcp__misketch__<tool>`.
        name: String,
        /// The arguments, as sent.
        input: Value,
    },
    /// A tool call returned.
    ToolFinished {
        /// The call's id.
        id: String,
        /// The tool's full name, as in [`Event::ToolStarted`].
        name: String,
        /// The start of the result text, at most a few hundred characters;
        /// images appear as `[image]`.
        summary: String,
        /// Whether the call failed or was refused.
        is_error: bool,
    },
    /// The turn started by [`crate::Session::send`] ended. The session waits
    /// for the next message.
    TurnFinished(TurnSummary),
    /// Claude Code is not signed in or its credentials were rejected. The
    /// message tells the person what to do; the turn also ends with an error.
    AuthenticationFailed {
        /// What happened and what to do next, ready to show.
        message: String,
    },
    /// The Claude Code process ended. No events follow.
    Exited {
        /// Its exit code, when it exited normally.
        code: Option<i32>,
        /// The end of what it wrote to stderr, which explains a failure.
        stderr: String,
    },
}

/// A tool call still being written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolDraft {
    /// Identifies the call, as its [`Event::ToolStarted`] will.
    pub id: String,
    /// The tool's full name, `mcp__misketch__<tool>`.
    pub name: String,
    /// The arguments' JSON as far as it is written.
    pub input: String,
    /// Whether no other call comes before it in the same message, so none
    /// can still be running.
    pub first: bool,
}

/// The facts Claude Code reports when a session starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionInfo {
    /// Pass this to [`crate::SessionOptions::resume`] to continue the
    /// conversation later.
    pub session_id: String,
    /// The model in use, e.g. `claude-opus-5-5`.
    pub model: String,
    /// The version of Claude Code.
    pub claude_code_version: String,
    /// Every MCP server and whether it connected.
    pub mcp_servers: Vec<McpServerStatus>,
}

/// Whether one MCP server is usable in a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServerStatus {
    /// The server's name in the configuration.
    pub name: String,
    /// Claude Code's status word: `connected`, `failed`, `needs-auth`,
    /// `pending`, ….
    pub status: String,
    /// Why it failed, when Claude Code says.
    pub error: Option<String>,
}

impl McpServerStatus {
    /// Whether its tools are available.
    pub fn is_connected(&self) -> bool {
        self.status == "connected"
    }
}

/// How a turn ended and what it cost.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnSummary {
    /// Whether it succeeded.
    pub outcome: TurnOutcome,
    /// The final reply text (or the error text).
    pub text: String,
    /// What the turn cost, in US dollars, as Claude Code estimates it.
    pub cost_usd: f64,
    /// Tokens used.
    pub usage: Usage,
    /// Model round trips in the turn.
    pub turns: u32,
    /// Tool calls Claude Code refused because they were not allowed.
    pub permission_denials: Vec<PermissionDenial>,
}

/// How a turn ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnOutcome {
    /// It finished normally.
    Success,
    /// [`crate::Session::interrupt`] stopped it.
    Interrupted,
    /// It hit Claude Code's turn limit.
    MaxTurns,
    /// The session was started to continue a conversation
    /// ([`crate::SessionOptions::resume`]) that Claude Code does not have
    /// (any more). Nothing ran; a new session without it starts over.
    ConversationNotFound,
    /// It failed.
    Failed {
        /// Claude Code's explanation.
        reason: String,
    },
}

/// Tokens used by a turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Input tokens not served from the cache.
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Input tokens read from the prompt cache.
    pub cache_read_input_tokens: u64,
    /// Input tokens written to the prompt cache.
    pub cache_creation_input_tokens: u64,
}

/// A tool call that was refused.
#[derive(Clone, Debug, PartialEq)]
pub struct PermissionDenial {
    /// The tool's full name.
    pub tool_name: String,
    /// The call's id.
    pub tool_use_id: String,
    /// Its arguments.
    pub tool_input: Value,
}

/// Turns Claude Code's output lines into [`Event`]s.
#[derive(Default)]
pub(crate) struct Decoder {
    started: bool,
    /// Tool names by call id, because results only carry the id.
    tool_names: HashMap<String, String>,
    /// misketch calls being written, by their block's index in the message.
    drafts: HashMap<u64, ToolDraft>,
    /// Whether the message being written has called a tool already.
    called: bool,
    authentication_reported: bool,
}

impl Decoder {
    /// Decodes one output message. `interrupted` says whether the current
    /// turn was interrupted, which Claude Code reports only as an error.
    pub(crate) fn decode(&mut self, message: &Value, interrupted: bool) -> Vec<Event> {
        // Subagent traffic is nested work; only the main conversation is
        // reported.
        if message
            .get("parent_tool_use_id")
            .is_some_and(|parent| !parent.is_null())
        {
            return Vec::new();
        }
        match text(message, "type") {
            "system" if text(message, "subtype") == "init" => self.init(message),
            "stream_event" => self.stream(message).into_iter().collect(),
            "assistant" => self.assistant(message),
            "user" => self.tool_results(message),
            "result" => self.result(message, interrupted),
            _ => Vec::new(),
        }
    }

    fn init(&mut self, message: &Value) -> Vec<Event> {
        // Claude Code repeats `init` at every turn.
        if std::mem::replace(&mut self.started, true) {
            return Vec::new();
        }
        let errors = server_errors(message.get("mcp_server_errors"));
        let mcp_servers = array(message, "mcp_servers")
            .iter()
            .map(|server| {
                let name = text(server, "name").to_owned();
                let error = server
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| errors.get(&name).cloned());
                McpServerStatus {
                    status: text(server, "status").to_owned(),
                    name,
                    error,
                }
            })
            .collect();
        vec![Event::Started(SessionInfo {
            session_id: text(message, "session_id").to_owned(),
            model: text(message, "model").to_owned(),
            claude_code_version: text(message, "claude_code_version").to_owned(),
            mcp_servers,
        })]
    }

    /// A piece of the message being written: reply text, or the arguments of
    /// a misketch call.
    fn stream(&mut self, message: &Value) -> Option<Event> {
        let event = message.get("event")?;
        let index = event.get("index").and_then(Value::as_u64);
        match text(event, "type") {
            "message_start" => {
                self.drafts.clear();
                self.called = false;
                None
            }
            "content_block_start" => {
                let block = event.get("content_block")?;
                if text(block, "type") != "tool_use" {
                    return None;
                }
                let first = !std::mem::replace(&mut self.called, true);
                let name = text(block, "name");
                let misketch = name
                    .strip_prefix("mcp__")
                    .and_then(|rest| rest.strip_prefix(MISKETCH_SERVER))
                    .is_some_and(|rest| rest.starts_with("__"));
                if misketch {
                    let draft = ToolDraft {
                        id: text(block, "id").to_owned(),
                        name: name.to_owned(),
                        input: String::new(),
                        first,
                    };
                    self.drafts.insert(index?, draft);
                }
                None
            }
            "content_block_delta" => {
                let delta = event.get("delta")?;
                match text(delta, "type") {
                    "text_delta" => Some(Event::TextDelta(text(delta, "text").to_owned())),
                    "input_json_delta" => {
                        let draft = self.drafts.get_mut(&index?)?;
                        draft.input.push_str(text(delta, "partial_json"));
                        Some(Event::ToolDrafting(draft.clone()))
                    }
                    _ => None,
                }
            }
            "content_block_stop" => {
                self.drafts.remove(&index?);
                None
            }
            _ => None,
        }
    }

    fn assistant(&mut self, message: &Value) -> Vec<Event> {
        let content = message
            .get("message")
            .map(|m| array(m, "content"))
            .unwrap_or_default();
        if text(message, "error") == "authentication_failed" {
            let detail = content
                .iter()
                .map(|block| text(block, "text"))
                .collect::<Vec<_>>()
                .join(" ");
            return self.authentication_failed(&detail).into_iter().collect();
        }
        content
            .iter()
            .filter_map(|block| match text(block, "type") {
                "text" => Some(Event::Text(text(block, "text").to_owned())),
                "tool_use" => {
                    let id = text(block, "id").to_owned();
                    let name = text(block, "name").to_owned();
                    self.tool_names.insert(id.clone(), name.clone());
                    Some(Event::ToolStarted {
                        id,
                        name,
                        input: block.get("input").cloned().unwrap_or(Value::Null),
                    })
                }
                _ => None,
            })
            .collect()
    }

    fn tool_results(&mut self, message: &Value) -> Vec<Event> {
        let content = message
            .get("message")
            .map(|m| array(m, "content"))
            .unwrap_or_default();
        content
            .iter()
            .filter(|block| text(block, "type") == "tool_result")
            .map(|block| {
                let id = text(block, "tool_use_id").to_owned();
                Event::ToolFinished {
                    name: self.tool_names.remove(&id).unwrap_or_default(),
                    id,
                    summary: summary(block.get("content")),
                    is_error: block
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                }
            })
            .collect()
    }

    fn result(&mut self, message: &Value, interrupted: bool) -> Vec<Event> {
        let mut events = Vec::new();
        let is_error = message
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let result_text = text(message, "result").to_owned();
        if is_error && message.get("api_error_status").and_then(Value::as_u64) == Some(401) {
            events.extend(self.authentication_failed(&result_text));
        }
        let outcome = match text(message, "subtype") {
            // Claude Code 2.1.335 answers `--resume <unknown id>` with this
            // result (and the text "No conversation found with session ID"
            // in `errors`), then exits with code 1.
            _ if text(message, "startup_failure_reason") == "resume_target_not_found" => {
                TurnOutcome::ConversationNotFound
            }
            _ if interrupted => TurnOutcome::Interrupted,
            "success" if !is_error => TurnOutcome::Success,
            "error_max_turns" => TurnOutcome::MaxTurns,
            subtype => TurnOutcome::Failed {
                reason: if result_text.is_empty() {
                    errors_text(message).unwrap_or_else(|| subtype.replace('_', " "))
                } else {
                    result_text.clone()
                },
            },
        };
        let usage = message.get("usage");
        let tokens = |field: &str| {
            usage
                .and_then(|usage| usage.get(field))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        events.push(Event::TurnFinished(TurnSummary {
            outcome,
            text: result_text,
            cost_usd: message
                .get("total_cost_usd")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            usage: Usage {
                input_tokens: tokens("input_tokens"),
                output_tokens: tokens("output_tokens"),
                cache_read_input_tokens: tokens("cache_read_input_tokens"),
                cache_creation_input_tokens: tokens("cache_creation_input_tokens"),
            },
            turns: message
                .get("num_turns")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            permission_denials: array(message, "permission_denials")
                .iter()
                .map(|denial| PermissionDenial {
                    tool_name: text(denial, "tool_name").to_owned(),
                    tool_use_id: text(denial, "tool_use_id").to_owned(),
                    tool_input: denial.get("tool_input").cloned().unwrap_or(Value::Null),
                })
                .collect(),
        }));
        self.authentication_reported = false;
        events
    }

    /// Reports an authentication failure once per turn, though Claude Code
    /// signals it in both the reply and the result.
    fn authentication_failed(&mut self, detail: &str) -> Option<Event> {
        if std::mem::replace(&mut self.authentication_reported, true) {
            return None;
        }
        let detail = detail.trim();
        let said = if detail.is_empty() {
            String::new()
        } else {
            format!(" It said: {detail}.")
        };
        Some(Event::AuthenticationFailed {
            message: format!(
                "Claude Code is not signed in or its credentials were refused.{said} Run `claude` in a terminal, sign in with /login, then send the message again."
            ),
        })
    }
}

/// A short, single-line version of a tool result's content, which is either
/// a string or a list of content blocks.
fn summary(content: Option<&Value>) -> String {
    let full = match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .map(|block| match text(block, "type") {
                "text" => text(block, "text").to_owned(),
                "image" => "[image]".to_owned(),
                other => format!("[{other}]"),
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    let single_line = full.split_whitespace().collect::<Vec<_>>().join(" ");
    match single_line.char_indices().nth(SUMMARY_CHARS) {
        Some((cut, _)) => format!("{}…", &single_line[..cut]),
        None => single_line,
    }
}

/// Server errors, which Claude Code may report as a list of objects or as a
/// map from server name to message.
fn server_errors(value: Option<&Value>) -> HashMap<String, String> {
    match value {
        Some(Value::Object(map)) => map
            .iter()
            .map(|(name, error)| {
                (
                    name.clone(),
                    error
                        .as_str()
                        .map_or_else(|| error.to_string(), str::to_owned),
                )
            })
            .collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| {
                let name = item.get("name").or_else(|| item.get("server"))?.as_str()?;
                let error = item
                    .get("error")
                    .or_else(|| item.get("message"))?
                    .as_str()?;
                Some((name.to_owned(), error.to_owned()))
            })
            .collect(),
        _ => HashMap::new(),
    }
}

fn errors_text(message: &Value) -> Option<String> {
    let errors: Vec<&str> = array(message, "errors")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!errors.is_empty()).then(|| errors.join("; "))
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or_default()
}

fn array<'a>(value: &'a Value, field: &str) -> &'a [Value] {
    value
        .get(field)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}
