//! MCP's JSON-RPC messages for a tools-only server, independent of transport.

use std::panic::{AssertUnwindSafe, catch_unwind};

use base64::Engine;
use serde_json::{Value, json};

use crate::tools::{Content, Tool, ToolHost, ToolOutput};

/// Protocol revisions this server speaks, newest first. The tools subset used
/// here is the same in all of them.
const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// The notification that tells a client to fetch `tools/list` again.
pub(crate) const TOOLS_CHANGED: &str =
    r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#;

/// Answers MCP messages with a [`ToolHost`].
pub(crate) struct Protocol<H> {
    host: H,
    /// Whether the transport can deliver `notifications/tools/list_changed`.
    announces_tool_changes: bool,
}

impl<H: ToolHost> Protocol<H> {
    pub(crate) fn new(host: H, announces_tool_changes: bool) -> Self {
        Self {
            host,
            announces_tool_changes,
        }
    }

    /// Handles one raw message (a request, notification, response or batch)
    /// and returns the serialized reply, or `None` when nothing is owed
    /// (notifications and responses).
    pub(crate) fn handle_text(&self, text: &str) -> Option<String> {
        let reply = match serde_json::from_str::<Value>(text) {
            Ok(message) => self.handle(message),
            Err(error) => Some(error_response(Value::Null, PARSE_ERROR, &error.to_string())),
        };
        reply.map(|reply| reply.to_string())
    }

    fn handle(&self, message: Value) -> Option<Value> {
        match message {
            Value::Array(batch) => {
                let replies: Vec<Value> = batch
                    .into_iter()
                    .filter_map(|m| self.handle_one(m))
                    .collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            message => self.handle_one(message),
        }
    }

    fn handle_one(&self, message: Value) -> Option<Value> {
        let Value::Object(mut message) = message else {
            return Some(error_response(
                Value::Null,
                INVALID_REQUEST,
                "expected a JSON-RPC object",
            ));
        };
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let id = message.remove("id");
        let (Some(method), Some(id)) = (method, id) else {
            // Notifications (`notifications/initialized`, cancellations) and
            // responses need no answer, and nothing here depends on them.
            return None;
        };
        let params = message.remove("params").unwrap_or(Value::Null);
        Some(match self.run(&method, params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, text)) => error_response(id, code, &text),
        })
    }

    fn run(&self, method: &str, params: Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => {
                Ok(json!({ "tools": self.host.tools().iter().map(tool_json).collect::<Vec<_>>() }))
            }
            "tools/call" => self.call_tool(params),
            other => Err((METHOD_NOT_FOUND, format!("method {other} is not supported"))),
        }
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params.get("protocolVersion").and_then(Value::as_str);
        let version = requested
            .filter(|requested| PROTOCOL_VERSIONS.contains(requested))
            .unwrap_or(PROTOCOL_VERSIONS[0]);
        if let Some(client) = params
            .get("clientInfo")
            .and_then(|info| info.get("name"))
            .and_then(Value::as_str)
        {
            self.host.connected(client);
        }
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": self.announces_tool_changes } },
            "serverInfo": { "name": "misketch", "version": env!("CARGO_PKG_VERSION") },
        })
    }

    fn call_tool(&self, params: Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or((INVALID_PARAMS, "tools/call needs a tool name".to_owned()))?;
        let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
        let output = catch_unwind(AssertUnwindSafe(|| self.host.call(name, arguments))).unwrap_or_else(|_| {
            ToolOutput::error(format!(
                "misketch crashed while running {name}. The file is unchanged by this call; try another way."
            ))
        });
        Ok(output_json(&output))
    }
}

fn tool_json(tool: &Tool) -> Value {
    json!({
        "name": tool.name,
        "description": tool.description,
        "inputSchema": tool.input_schema,
        "annotations": { "readOnlyHint": tool.read_only },
    })
}

fn output_json(output: &ToolOutput) -> Value {
    let content: Vec<Value> = output
        .content
        .iter()
        .map(|block| match block {
            Content::Text(text) => json!({ "type": "text", "text": text }),
            Content::Image { bytes, mime_type } => json!({
                "type": "image",
                "data": base64::engine::general_purpose::STANDARD.encode(bytes),
                "mimeType": mime_type,
            }),
        })
        .collect();
    json!({ "content": content, "isError": output.is_error })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
