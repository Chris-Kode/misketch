//! MCP's Streamable HTTP transport on a loopback port, without an async
//! runtime: one thread accepts, one thread serves each connection.
//!
//! Requests are answered with `application/json`; a `GET` with
//! `Accept: text/event-stream` opens a stream used only to announce tool list
//! changes. The server is stateless (no `Mcp-Session-Id`).

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::protocol::{Protocol, TOOLS_CHANGED};
use crate::tools::ToolHost;

/// Largest request accepted, headers and body together. Tool arguments are
/// JSON; a pasted image is the biggest thing a client sends.
const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
/// A keep-alive connection that sends nothing for this long is closed.
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const PATH: &str = "/mcp";

/// Where and how a client reaches a running [`ToolServer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpEndpoint {
    /// Full URL of the MCP endpoint, e.g. `http://127.0.0.1:52817/mcp`.
    pub url: String,
    /// Secret the client sends as `Authorization: Bearer <token>`. Every
    /// request without it is refused.
    pub token: String,
}

/// misketch's tools served over MCP Streamable HTTP on `127.0.0.1`, at a port
/// the OS picks, behind a random bearer token. This is how the embedded
/// Claude Code session reaches the editor.
///
/// Serving starts with [`ToolServer::start`] and stops when the value is
/// dropped.
pub struct ToolServer {
    endpoint: HttpEndpoint,
    address: SocketAddr,
    shared: Arc<Shared>,
    /// The endpoint file written by [`ToolServer::advertise_in`].
    advertised: Option<PathBuf>,
}

struct Shared {
    stopping: AtomicBool,
    /// Open `GET` streams that receive `tools/list_changed`.
    listeners: Mutex<Vec<TcpStream>>,
}

impl ToolServer {
    /// Starts serving `host`'s tools. Calls arrive on the server's threads,
    /// several at once if several clients are connected.
    ///
    /// # Errors
    ///
    /// Fails if no loopback port can be opened or the system has no source
    /// of randomness for the token.
    pub fn start(host: impl ToolHost) -> io::Result<ToolServer> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let token = random_token()?;
        let endpoint = HttpEndpoint {
            url: format!("http://{address}{PATH}"),
            token: token.clone(),
        };
        let shared = Arc::new(Shared {
            stopping: AtomicBool::new(false),
            listeners: Mutex::new(Vec::new()),
        });
        let connection = Arc::new(Connection {
            protocol: Protocol::new(host, true),
            authorization: format!("Bearer {token}"),
            shared: shared.clone(),
        });
        thread::Builder::new()
            .name("misketch-mcp-accept".into())
            .spawn(move || accept(listener, connection))?;
        Ok(ToolServer {
            endpoint,
            address,
            shared,
            advertised: None,
        })
    }

    /// URL and token to hand to a client.
    pub fn endpoint(&self) -> &HttpEndpoint {
        &self.endpoint
    }

    /// Writes the endpoint into a project's state folder (`.misketch`), so
    /// `misketch mcp` run for that project relays to this window instead of
    /// opening the project a second time. The file is readable only by this
    /// user and is removed when the server stops.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be written.
    pub fn advertise_in(&mut self, state_folder: &Path) -> io::Result<()> {
        let path = super::proxy::advertise(&self.endpoint, state_folder)?;
        if let Some(previous) = self.advertised.replace(path.clone())
            && previous != path
        {
            let _ = std::fs::remove_file(previous);
        }
        Ok(())
    }

    /// Tells connected clients that the tool list changed so they fetch it
    /// again. Clients that never opened an event stream are unaffected.
    pub fn notify_tools_changed(&self) {
        let event = format!("event: message\ndata: {TOOLS_CHANGED}\n\n");
        let mut listeners = lock(&self.shared.listeners);
        listeners.retain_mut(|stream| {
            stream
                .write_all(event.as_bytes())
                .and_then(|()| stream.flush())
                .is_ok()
        });
    }
}

impl Drop for ToolServer {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        if let Some(path) = self.advertised.take() {
            let _ = std::fs::remove_file(path);
        }
        // Wakes the accept loop so it sees the flag.
        let _ = TcpStream::connect(self.address);
        for stream in lock(&self.shared.listeners).drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

fn accept<H: ToolHost>(listener: TcpListener, connection: Arc<Connection<H>>) {
    for stream in listener.incoming() {
        if connection.shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else { continue };
        let connection = connection.clone();
        let _ = thread::Builder::new()
            .name("misketch-mcp-connection".into())
            .spawn(move || connection.serve(stream));
    }
}

struct Connection<H> {
    protocol: Protocol<H>,
    authorization: String,
    shared: Arc<Shared>,
}

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

struct Response {
    status: &'static str,
    content_type: Option<&'static str>,
    body: Vec<u8>,
}

impl Response {
    fn empty(status: &'static str) -> Self {
        Self {
            status,
            content_type: None,
            body: Vec::new(),
        }
    }

    fn json(body: String) -> Self {
        Self {
            status: "200 OK",
            content_type: Some("application/json"),
            body: body.into_bytes(),
        }
    }

    fn text(status: &'static str, body: &str) -> Self {
        Self {
            status,
            content_type: Some("text/plain; charset=utf-8"),
            body: body.as_bytes().to_vec(),
        }
    }
}

impl<H: ToolHost> Connection<H> {
    fn serve(&self, stream: TcpStream) {
        let _ = stream.set_read_timeout(Some(IDLE_TIMEOUT));
        let Ok(mut writer) = stream.try_clone() else {
            return;
        };
        let mut reader = BufReader::new(stream);
        loop {
            let request = match read_request(&mut reader) {
                Ok(Some(request)) => request,
                Ok(None) => return,
                Err(error) => {
                    let _ = write_response(
                        &mut writer,
                        &Response::text("400 Bad Request", &error.to_string()),
                    );
                    return;
                }
            };
            if let Some(response) = self.refusal(&request) {
                if write_response(&mut writer, &response).is_err() {
                    return;
                }
                continue;
            }
            if request.method == "GET" {
                self.open_event_stream(writer, &request);
                return;
            }
            let response = self.answer(&request);
            if write_response(&mut writer, &response).is_err() {
                return;
            }
        }
    }

    /// The response for a request that must not reach the protocol: wrong
    /// path, missing token, or a browser page on another origin.
    fn refusal(&self, request: &Request) -> Option<Response> {
        if request.path.split('?').next() != Some(PATH) {
            return Some(Response::text(
                "404 Not Found",
                "misketch serves MCP at /mcp",
            ));
        }
        if let Some(origin) = request.header("origin")
            && !is_loopback_origin(origin)
        {
            // Stops web pages from reaching the editor through DNS rebinding.
            return Some(Response::text(
                "403 Forbidden",
                "requests from web pages are not accepted",
            ));
        }
        let authorized = request
            .header("authorization")
            .is_some_and(|value| constant_time_eq(value.as_bytes(), self.authorization.as_bytes()));
        if !authorized {
            return Some(Response::text(
                "401 Unauthorized",
                "missing or wrong bearer token",
            ));
        }
        None
    }

    fn answer(&self, request: &Request) -> Response {
        match request.method.as_str() {
            "POST" => {
                let Ok(body) = std::str::from_utf8(&request.body) else {
                    return Response::text("400 Bad Request", "the body is not UTF-8");
                };
                match self.protocol.handle_text(body) {
                    Some(reply) => Response::json(reply),
                    None => Response::empty("202 Accepted"),
                }
            }
            _ => Response::empty("405 Method Not Allowed"),
        }
    }

    fn open_event_stream(&self, mut writer: TcpStream, request: &Request) {
        let wants_events = request
            .header("accept")
            .is_some_and(|accept| accept.contains("text/event-stream"));
        if !wants_events {
            let _ = write_response(&mut writer, &Response::empty("405 Method Not Allowed"));
            return;
        }
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
        if writer
            .write_all(head.as_bytes())
            .and_then(|()| writer.flush())
            .is_ok()
        {
            lock(&self.shared.listeners).push(writer);
        }
    }
}

/// Reads one request, or `None` when the client closed the connection
/// between requests.
fn read_request(reader: &mut BufReader<TcpStream>) -> io::Result<Option<Request>> {
    let mut line = String::new();
    let mut header_bytes = 0;
    if read_line(reader, &mut line, &mut header_bytes)? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        return Err(invalid("malformed request line"));
    };
    let (method, path) = (method.to_owned(), path.to_owned());

    let mut headers = HashMap::new();
    loop {
        line.clear();
        if read_line(reader, &mut line, &mut header_bytes)? == 0 {
            return Err(invalid("connection closed inside the headers"));
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(invalid("malformed header"));
        };
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }

    if headers
        .get("transfer-encoding")
        .is_some_and(|value| !value.eq_ignore_ascii_case("identity"))
    {
        return Err(invalid(
            "chunked request bodies are not supported; send Content-Length",
        ));
    }
    let length = match headers.get("content-length") {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| invalid("bad Content-Length"))?,
        None => 0,
    };
    if length > MAX_REQUEST_BYTES {
        return Err(invalid("request body too large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(Request {
        method,
        path,
        headers,
        body,
    }))
}

fn read_line(
    reader: &mut BufReader<TcpStream>,
    line: &mut String,
    total: &mut usize,
) -> io::Result<usize> {
    let read = reader
        .by_ref()
        .take((MAX_HEADER_BYTES - *total) as u64 + 1)
        .read_line(line)?;
    *total += read;
    if *total > MAX_HEADER_BYTES {
        return Err(invalid("headers too large"));
    }
    Ok(read)
}

fn write_response(writer: &mut TcpStream, response: &Response) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n",
        response.status,
        response.body.len()
    );
    if let Some(content_type) = response.content_type {
        head.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    head.push_str("\r\n");
    writer.write_all(head.as_bytes())?;
    writer.write_all(&response.body)?;
    writer.flush()
}

fn is_loopback_origin(origin: &str) -> bool {
    let host = origin
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(host, _port)| host);
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .fold(0, |difference, (x, y)| difference | (x ^ y))
            == 0
}

fn random_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
