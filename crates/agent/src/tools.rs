//! The tools misketch offers over MCP, described independently of the wire
//! protocol so the editor can implement them without knowing MCP.

use serde_json::Value;

/// What an MCP server exposes. Implemented by the application on top of the
/// editor.
///
/// Both methods are called on the server's own threads, possibly several at
/// once (the embedded agent and an external client can be connected at the
/// same time); the host marshals each call to wherever the editor lives and
/// blocks until it has an answer.
pub trait ToolHost: Send + Sync + 'static {
    /// The tools currently offered. Called for every `tools/list` request, so
    /// a host whose tool set changes only has to return the new list (and,
    /// over HTTP, call [`crate::ToolServer::notify_tools_changed`]).
    fn tools(&self) -> Vec<Tool>;

    /// Runs the tool `name` with the arguments the client sent (a JSON
    /// object, or `null` when the client sent none). An unknown name or bad
    /// arguments are reported as [`ToolOutput::error`], which the model reads
    /// and can correct.
    fn call(&self, name: &str, arguments: Value) -> ToolOutput;

    /// A client introduced itself with the name it gives in `initialize`
    /// (`clientInfo.name`, such as `claude-code`). Does nothing unless the
    /// host wants to attribute work to clients.
    fn connected(&self, client: &str) {
        let _ = client;
    }
}

/// One tool in the list a client sees.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    /// Stable name the model calls, e.g. `frame_create`. MCP clients accept
    /// letters, digits, `_` and `-`; Claude Code shows it as
    /// `mcp__misketch__<name>`.
    pub name: String,
    /// What the tool does and when to use it, written for the model.
    pub description: String,
    /// JSON Schema of the arguments object.
    pub input_schema: Value,
    /// Whether the tool only reads (a query). Clients may run read-only
    /// tools without asking and in parallel.
    pub read_only: bool,
}

impl Tool {
    /// A tool that changes the file. Use [`Tool::read_only`] for queries.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: Value,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
            read_only: false,
        }
    }

    /// Marks the tool as a query that changes nothing.
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }
}

/// The answer to one tool call: content blocks in order, and whether the call
/// failed.
///
/// Keep outputs compact: Claude Code truncates results above about 25,000
/// tokens and spills text above 50,000 characters to a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolOutput {
    /// The blocks the model reads, in order.
    pub content: Vec<Content>,
    /// Whether the call failed. The content then says what happened and what
    /// to do instead.
    pub is_error: bool,
}

/// One block of a tool's output.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// Plain text, usually compact JSON or a short sentence.
    Text(String),
    /// An encoded image the model looks at.
    Image {
        /// The encoded file (PNG, JPEG or WebP), not raw pixels.
        bytes: Vec<u8>,
        /// Its media type, e.g. `image/png`.
        mime_type: String,
    },
}

impl ToolOutput {
    /// A successful output holding one text block.
    pub fn text(text: impl Into<String>) -> Self {
        Self::default().with_text(text)
    }

    /// A successful output holding one PNG image.
    pub fn png(bytes: Vec<u8>) -> Self {
        Self::default().with_image(bytes, "image/png")
    }

    /// A failed call, with a message that says what happened and what to do
    /// next.
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            content: vec![Content::Text(message.into())],
            is_error: true,
        }
    }

    /// Appends a text block.
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.content.push(Content::Text(text.into()));
        self
    }

    /// Appends an image block. `mime_type` is `image/png`, `image/jpeg` or
    /// `image/webp`.
    pub fn with_image(mut self, bytes: Vec<u8>, mime_type: impl Into<String>) -> Self {
        self.content.push(Content::Image {
            bytes,
            mime_type: mime_type.into(),
        });
        self
    }
}

impl<T: ToolHost> ToolHost for std::sync::Arc<T> {
    fn tools(&self) -> Vec<Tool> {
        (**self).tools()
    }

    fn call(&self, name: &str, arguments: Value) -> ToolOutput {
        (**self).call(name, arguments)
    }

    fn connected(&self, client: &str) {
        (**self).connected(client)
    }
}
