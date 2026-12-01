//! The MCP server: misketch's tools over Streamable HTTP or stdio.

mod http;
mod protocol;
mod stdio;

pub use http::{HttpEndpoint, ToolServer};
pub use stdio::serve_stdio;
