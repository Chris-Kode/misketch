//! Reaching a running misketch window from `misketch mcp`: the window
//! advertises its HTTP endpoint in the project's state folder, and the
//! subcommand relays stdio to it, so an external client's edits appear live.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::http::HttpEndpoint;

/// The file a running window writes into the project's state folder.
const ENDPOINT_FILE: &str = "mcp-endpoint.json";
/// How long the relay waits to connect to the window.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the relay waits for one answer; tool calls that render or edit
/// large files can take a while.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(600);

/// Writes `endpoint` into `state_folder` so `misketch mcp` can find the
/// window, readable only by this user. Returns the file, which the caller
/// removes when the window closes.
pub(super) fn advertise(endpoint: &HttpEndpoint, state_folder: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(state_folder)?;
    let path = state_folder.join(ENDPOINT_FILE);
    let text = json!({ "url": endpoint.url, "token": endpoint.token }).to_string();
    let temporary = path.with_extension("json.tmp");
    let mut file = private_file(&temporary)?;
    file.write_all(text.as_bytes())?;
    drop(file);
    fs::rename(&temporary, &path)?;
    Ok(path)
}

impl HttpEndpoint {
    /// The endpoint a running misketch window advertised in
    /// `state_folder` (the project's `.misketch`), if a window that has the
    /// project open answers there. `None` when no window has it open, or
    /// the file is left over from one that crashed.
    pub fn advertised_in(state_folder: &Path) -> Option<HttpEndpoint> {
        let text = fs::read_to_string(state_folder.join(ENDPOINT_FILE)).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        let endpoint = HttpEndpoint {
            url: value.get("url")?.as_str()?.to_owned(),
            token: value.get("token")?.as_str()?.to_owned(),
        };
        let ping = r#"{"jsonrpc":"2.0","id":0,"method":"ping"}"#;
        Client::new(&endpoint).ok()?.post(ping).ok()?;
        Some(endpoint)
    }
}

/// Relays MCP between this process's stdin/stdout and `endpoint`, for
/// `misketch mcp` while a window has the project open: the external
/// client's calls run in that window, live. Blocks until stdin closes.
///
/// # Errors
///
/// Fails if stdin or stdout fails, or the window stops answering (it was
/// closed); the client then sees the server exit and can start it again,
/// which opens the project headlessly.
pub fn proxy_stdio(endpoint: &HttpEndpoint) -> io::Result<()> {
    let mut client = Client::new(endpoint)?;
    let stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    for line in stdin.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = client.post(&line)? {
            stdout.write_all(reply.as_bytes())?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// A keep-alive HTTP/1.1 client for misketch's own loopback server.
struct Client {
    address: String,
    path: String,
    authorization: String,
    connection: Option<BufReader<TcpStream>>,
}

impl Client {
    fn new(endpoint: &HttpEndpoint) -> io::Result<Client> {
        let rest = endpoint
            .url
            .strip_prefix("http://")
            .ok_or_else(|| invalid("the endpoint is not an http:// URL"))?;
        let (address, path) = rest.split_once('/').unwrap_or((rest, ""));
        Ok(Client {
            address: address.to_owned(),
            path: format!("/{path}"),
            authorization: format!("Bearer {}", endpoint.token),
            connection: None,
        })
    }

    /// Sends one message; returns the reply, or `None` for an accepted
    /// notification. Reconnects once if the kept-alive connection was
    /// closed.
    fn post(&mut self, body: &str) -> io::Result<Option<String>> {
        match self.try_post(body) {
            Ok(reply) => Ok(reply),
            Err(_) => {
                self.connection = None;
                self.try_post(body)
            }
        }
    }

    fn try_post(&mut self, body: &str) -> io::Result<Option<String>> {
        if self.connection.is_none() {
            let address = self
                .address
                .parse()
                .map_err(|_| invalid("the endpoint address is not an IP address and port"))?;
            let stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)?;
            stream.set_read_timeout(Some(ANSWER_TIMEOUT))?;
            self.connection = Some(BufReader::new(stream));
        }
        let Some(connection) = self.connection.as_mut() else {
            unreachable!("connected above")
        };
        let request = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nAuthorization: {}\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
            self.path,
            self.address,
            self.authorization,
            body.len()
        );
        connection.get_mut().write_all(request.as_bytes())?;

        let mut status = String::new();
        if connection.read_line(&mut status)? == 0 {
            return Err(invalid("the window closed the connection"));
        }
        let mut length = 0;
        loop {
            let mut line = String::new();
            connection.read_line(&mut line)?;
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value
                    .trim()
                    .parse()
                    .map_err(|_| invalid("bad Content-Length"))?;
            }
        }
        let mut reply = vec![0; length];
        connection.read_exact(&mut reply)?;
        let code = status.split_whitespace().nth(1).unwrap_or_default();
        match code {
            "200" => Ok(Some(String::from_utf8_lossy(&reply).into_owned())),
            "202" => Ok(None),
            _ => Err(invalid(&format!(
                "the window answered {}: {}",
                status.trim(),
                String::from_utf8_lossy(&reply)
            ))),
        }
    }
}

#[cfg(unix)]
fn private_file(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn private_file(path: &Path) -> io::Result<fs::File> {
    fs::File::create(path)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}
