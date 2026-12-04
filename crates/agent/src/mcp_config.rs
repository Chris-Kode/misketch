//! MCP server lists in Claude Code's own `.mcp.json` format: the project's
//! file, the app-level file for servers wanted in every project, and the
//! `--mcp-config` value assembled from them for a session.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use thiserror::Error;

use crate::mcp::HttpEndpoint;
use crate::trust::ProjectTrust;

/// The name misketch's own server has in every configuration.
pub const MISKETCH_SERVER: &str = "misketch";

/// misketch's folder in the platform's configuration directory.
pub(crate) fn app_folder() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("misketch")
}

/// One MCP server, as Claude Code starts or reaches it.
#[derive(Clone, Debug, PartialEq)]
pub enum McpServerConfig {
    /// A local program spoken to over its stdin and stdout.
    Stdio {
        /// Program to run, a path or a name looked up on `PATH`.
        command: String,
        /// Arguments passed to it.
        args: Vec<String>,
        /// Environment variables set for it.
        env: BTreeMap<String, String>,
    },
    /// A remote server reached over Streamable HTTP.
    Http {
        /// Its MCP endpoint.
        url: String,
        /// Headers sent with every request, e.g. `Authorization`.
        headers: BTreeMap<String, String>,
    },
    /// A kind misketch does not edit (for example `sse`). It is listed, kept
    /// as written and passed to Claude Code unchanged.
    Other(Value),
}

/// Why an MCP configuration file could not be used. The message names the
/// file and says what to do.
#[derive(Debug, Error)]
pub enum McpConfigError {
    /// The file exists but could not be read.
    #[error("Could not read {path}: {source}. Check its permissions.")]
    Read {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// The file is not a valid `.mcp.json`.
    #[error("{path} is not a valid MCP configuration: {reason}. Fix it or remove it.")]
    Invalid {
        /// The file.
        path: PathBuf,
        /// What is wrong, with a line number when the JSON is malformed.
        reason: String,
    },
    /// The file could not be written.
    #[error("Could not save {path}: {source}. Check that the folder is writable.")]
    Write {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// The server name cannot be used in tool names.
    #[error("\"{0}\" cannot name an MCP server. Use letters, digits, - and _.")]
    InvalidName(String),
}

/// An MCP configuration file in Claude Code's `.mcp.json` format
/// (`{"mcpServers": {"name": {...}}}`).
///
/// Every operation reads the file fresh, so edits made by hand or by Claude
/// Code in the meantime are kept. Fields and server kinds misketch does not
/// understand are preserved. A missing file is an empty list; writing creates
/// it. Keys are rewritten in alphabetical order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpConfigFile {
    path: PathBuf,
}

impl McpConfigFile {
    /// The project's `.mcp.json`, which Claude Code started by hand in that
    /// folder also reads.
    pub fn project(project_dir: &Path) -> Self {
        Self::at(project_dir.join(".mcp.json"))
    }

    /// The app-level list of servers the person wants in every project:
    /// `mcp.json` in misketch's folder of the platform's configuration
    /// directory (`~/Library/Application Support/misketch` on macOS,
    /// `~/.config/misketch` on Linux).
    pub fn app() -> Self {
        Self::at(app_folder().join("mcp.json"))
    }

    /// The file at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Where the file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The servers in the file, sorted by name.
    ///
    /// # Errors
    ///
    /// Fails if the file exists but cannot be read or is not valid.
    pub fn servers(&self) -> Result<Vec<(String, McpServerConfig)>, McpConfigError> {
        let servers = self.read_servers()?;
        Ok(servers
            .into_iter()
            .map(|(name, entry)| {
                let server = McpServerConfig::from_entry(&entry);
                (name, server)
            })
            .collect())
    }

    /// The servers as the file writes them, sorted by name.
    pub(crate) fn entries(&self) -> Result<Vec<(String, Value)>, McpConfigError> {
        Ok(self.read_servers()?.into_iter().collect())
    }

    /// Adds the server `name`, or updates it if it exists. Updating keeps the
    /// entry's fields misketch does not know about.
    ///
    /// # Errors
    ///
    /// Fails if `name` contains characters other than letters, digits, `-`
    /// and `_`, or the file cannot be read, parsed or written.
    pub fn set(&self, name: &str, server: &McpServerConfig) -> Result<(), McpConfigError> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(McpConfigError::InvalidName(name.to_owned()));
        }
        let mut servers = self.read_servers()?;
        let entry = match servers.remove(name) {
            Some(Value::Object(existing)) => server.merged_into(existing),
            _ => server.merged_into(Map::new()),
        };
        servers.insert(name.to_owned(), entry);
        self.write_servers(servers)
    }

    /// Removes the server `name`. Removing a server that is not there does
    /// nothing.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read, parsed or written.
    pub fn remove(&self, name: &str) -> Result<(), McpConfigError> {
        let mut servers = self.read_servers()?;
        if servers.remove(name).is_some() {
            self.write_servers(servers)?;
        }
        Ok(())
    }

    /// Writes the `misketch` entry that runs `<misketch> mcp`, so that Claude
    /// Code started by hand in the project folder gets the same tools as the
    /// agent inside misketch. `misketch` is the path of the misketch binary
    /// (or `misketch` if it is on `PATH`).
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read, parsed or written.
    pub fn add_misketch(&self, misketch: &Path) -> Result<(), McpConfigError> {
        let server = McpServerConfig::Stdio {
            command: misketch.to_string_lossy().into_owned(),
            args: vec!["mcp".to_owned()],
            env: BTreeMap::new(),
        };
        self.set(MISKETCH_SERVER, &server)
    }

    /// The raw `mcpServers` entries; empty when the file does not exist.
    fn read_servers(&self) -> Result<Map<String, Value>, McpConfigError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(source) => {
                return Err(McpConfigError::Read {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        let invalid = |reason: String| McpConfigError::Invalid {
            path: self.path.clone(),
            reason,
        };
        if text.trim().is_empty() {
            return Ok(Map::new());
        }
        let root: Value =
            serde_json::from_str(&text).map_err(|error| invalid(error.to_string()))?;
        match root.get("mcpServers") {
            None | Some(Value::Null) => Ok(Map::new()),
            Some(Value::Object(servers)) => Ok(servers.clone()),
            Some(_) => Err(invalid("\"mcpServers\" must be an object".to_owned())),
        }
    }

    /// Replaces the `mcpServers` object, keeping the rest of the file.
    fn write_servers(&self, servers: Map<String, Value>) -> Result<(), McpConfigError> {
        let write_error = |source| McpConfigError::Write {
            path: self.path.clone(),
            source,
        };
        let mut root = match fs::read_to_string(&self.path) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(root)) => root,
                _ => Map::new(),
            },
            Err(_) => Map::new(),
        };
        root.insert("mcpServers".to_owned(), Value::Object(servers));
        let mut text = serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default();
        text.push('\n');
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder).map_err(write_error)?;
        }
        // Write then rename, so Claude Code never reads a half-written file.
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, text).map_err(write_error)?;
        fs::rename(&temporary, &self.path).map_err(write_error)
    }
}

impl McpServerConfig {
    fn from_entry(entry: &Value) -> Self {
        let kind = entry.get("type").and_then(Value::as_str);
        let url = entry.get("url").and_then(Value::as_str);
        let command = entry.get("command").and_then(Value::as_str);
        match (kind, url, command) {
            (None | Some("stdio"), _, Some(command)) => McpServerConfig::Stdio {
                command: command.to_owned(),
                args: strings(entry.get("args")),
                env: string_map(entry.get("env")),
            },
            (Some("http"), Some(url), _) => McpServerConfig::Http {
                url: url.to_owned(),
                headers: string_map(entry.get("headers")),
            },
            _ => McpServerConfig::Other(entry.clone()),
        }
    }

    /// Writes this server's fields into `entry`, removing the fields of the
    /// other kind and keeping everything else.
    fn merged_into(&self, mut entry: Map<String, Value>) -> Value {
        match self {
            McpServerConfig::Stdio { command, args, env } => {
                for field in ["url", "headers"] {
                    entry.remove(field);
                }
                entry.insert("type".to_owned(), json!("stdio"));
                entry.insert("command".to_owned(), json!(command));
                entry.insert("args".to_owned(), json!(args));
                entry.insert("env".to_owned(), json!(env));
                Value::Object(entry)
            }
            McpServerConfig::Http { url, headers } => {
                for field in ["command", "args", "env"] {
                    entry.remove(field);
                }
                entry.insert("type".to_owned(), json!("http"));
                entry.insert("url".to_owned(), json!(url));
                entry.insert("headers".to_owned(), json!(headers));
                Value::Object(entry)
            }
            McpServerConfig::Other(value) => value.clone(),
        }
    }
}

/// The `--mcp-config` value for a session and the names of the servers in
/// it.
pub(crate) struct SessionMcpConfig {
    pub(crate) json: String,
    pub(crate) server_names: Vec<String>,
}

/// Assembles misketch's own server, then the app-level servers, then the
/// project's that the person has allowed (a project entry replaces an
/// app-level one of the same name). The project's `misketch` entry, if any,
/// is replaced by the running editor's HTTP endpoint.
pub(crate) fn session_mcp_config(
    misketch: &HttpEndpoint,
    project_dir: &Path,
    trust: &ProjectTrust,
) -> Result<SessionMcpConfig, McpConfigError> {
    let mut servers = McpConfigFile::app().read_servers()?;
    let project = McpConfigFile::project(project_dir).read_servers()?;
    servers.extend(
        project
            .into_iter()
            .filter(|(name, entry)| trust.allows_server(project_dir, name, entry)),
    );
    servers.insert(
        MISKETCH_SERVER.to_owned(),
        json!({
            "type": "http",
            "url": misketch.url,
            "headers": { "Authorization": format!("Bearer {}", misketch.token) },
            // Claude builds with these tools in nearly every turn, so they are
            // never deferred behind tool search; deferred, it builds screens
            // one layer at a time.
            "alwaysLoad": true,
        }),
    );
    let server_names = servers.keys().cloned().collect();
    let json = json!({ "mcpServers": servers }).to_string();
    Ok(SessionMcpConfig { json, server_names })
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn string_map(value: Option<&Value>) -> BTreeMap<String, String> {
    value
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}
