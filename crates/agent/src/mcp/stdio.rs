//! MCP's stdio transport: newline-delimited JSON-RPC on stdin and stdout.

use std::io::{self, BufRead, Write};

use super::protocol::Protocol;
use crate::tools::ToolHost;

/// Serves `host`'s tools over MCP on this process's stdin and stdout, for
/// `misketch mcp`: an external client (Claude Code started by hand, or any
/// MCP client) launches the binary and talks to it through its pipes.
///
/// Blocks until the client closes stdin. Requests are answered one at a time,
/// in order. Nothing else may write to stdout meanwhile; log to stderr.
///
/// # Errors
///
/// Fails only if stdin or stdout fails; malformed messages are answered with
/// JSON-RPC errors and serving continues.
pub fn serve_stdio(host: impl ToolHost) -> io::Result<()> {
    let protocol = Protocol::new(host, false);
    let stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    for line in stdin.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = protocol.handle_text(&line) {
            stdout.write_all(reply.as_bytes())?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
    Ok(())
}
