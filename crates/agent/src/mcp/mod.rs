//! The MCP server: misketch's tools over Streamable HTTP or stdio.

mod http;
mod protocol;
mod proxy;
mod stdio;

pub use http::{HttpEndpoint, ToolServer};
pub use proxy::proxy_stdio;
pub use stdio::serve_stdio;
