//! Driving a Chromium-based browser over its DevTools protocol: starting a
//! headless one with a profile of its own, and calling it over the WebSocket
//! it opens on this machine. The browser is closed and its profile removed
//! when the [`Browser`] is dropped.

use std::collections::VecDeque;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::ImportError;

/// How long a browser has to start.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// The largest message read from the browser.
const MOST_BYTES: u64 = 128 * 1024 * 1024;

/// A headless browser this process started.
pub(super) struct Browser {
    process: Child,
    profile: PathBuf,
    connection: Option<Connection>,
}

impl Browser {
    /// Starts the browser installed on this machine; nothing it does lasts or
    /// touches the person's own profile.
    pub(super) fn launch() -> Result<Self, ImportError> {
        let program = installed().ok_or(ImportError::NoBrowser)?;
        let profile = std::env::temp_dir().join(format!(
            "misketch-browser-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos())
        ));
        fs::create_dir_all(&profile).map_err(failed)?;
        let process = Command::new(program)
            .arg("--headless=new")
            .arg("--remote-debugging-port=0")
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-sync",
                "--disable-background-networking",
                // Never ask for the person's keychain.
                "--use-mock-keychain",
                "--password-store=basic",
                "--hide-scrollbars",
                "--mute-audio",
                "about:blank",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let process = match process {
            Ok(process) => process,
            Err(error) => {
                let _ = fs::remove_dir_all(&profile);
                return Err(failed(error));
            }
        };
        let mut browser = Self {
            process,
            profile,
            connection: None,
        };
        let (port, path) = browser.listening()?;
        browser.connection = Some(Connection::open(port, &path).map_err(failed)?);
        Ok(browser)
    }

    /// The port and path the browser says it listens on.
    fn listening(&mut self) -> Result<(u16, String), ImportError> {
        let file = self.profile.join("DevToolsActivePort");
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if let Ok(written) = fs::read_to_string(&file)
                && let Some((port, path)) = written.split_once('\n')
                && let Ok(port) = port.trim().parse()
                && !path.trim().is_empty()
            {
                return Ok((port, path.trim().to_owned()));
            }
            let exited = self.process.try_wait().map_err(failed)?.is_some();
            if exited || Instant::now() > deadline {
                return Err(ImportError::Capture("the browser did not start".to_owned()));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Calls `method` and waits until `deadline` for its result. `session`
    /// names the tab the call is for.
    pub(super) fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        parameters: Value,
        deadline: Instant,
    ) -> Result<Value, ImportError> {
        self.connection()?
            .call(session, method, parameters, deadline)
    }

    /// Waits until `deadline` for the event `method`; whether it came.
    pub(super) fn wait_for(
        &mut self,
        method: &str,
        deadline: Instant,
    ) -> Result<bool, ImportError> {
        self.connection()?.wait_for(method, deadline)
    }

    fn connection(&mut self) -> Result<&mut Connection, ImportError> {
        self.connection
            .as_mut()
            .ok_or_else(|| ImportError::Capture("the browser is not connected".to_owned()))
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        // Its helper processes may still be writing for a moment.
        for _ in 0..20 {
            if fs::remove_dir_all(&self.profile).is_ok() || !self.profile.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// The first Chromium-based browser installed here.
fn installed() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        const APPS: [&str; 4] = [
            "Google Chrome.app/Contents/MacOS/Google Chrome",
            "Chromium.app/Contents/MacOS/Chromium",
            "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "Brave Browser.app/Contents/MacOS/Brave Browser",
        ];
        let home = std::env::var_os("HOME").map(|home| Path::new(&home).join("Applications"));
        let folders = [Some(PathBuf::from("/Applications")), home];
        folders
            .iter()
            .flatten()
            .flat_map(|folder| APPS.iter().map(|app| folder.join(app)))
            .find(|path| path.is_file())
    } else {
        const NAMES: [&str; 5] = [
            "google-chrome",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
            "brave-browser",
        ];
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .flat_map(|folder| NAMES.iter().map(move |name| folder.join(name)))
            .find(|path| path.is_file())
    }
}

fn failed(error: io::Error) -> ImportError {
    ImportError::Capture(error.to_string())
}

/// The protocol's messages over a WebSocket (RFC 6455) to this machine: all
/// that talking to a local browser needs of it.
struct Connection {
    reader: BufReader<TcpStream>,
    next_id: u64,
    /// Events that arrived while a call was waiting for its result.
    events: VecDeque<String>,
}

const CONTINUATION: u8 = 0x0;
const TEXT: u8 = 0x1;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xA;

impl Connection {
    fn open(port: u16, path: &str) -> io::Result<Self> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut stream = TcpStream::connect_timeout(&address, START_TIMEOUT)?;
        stream.set_read_timeout(Some(START_TIMEOUT))?;
        stream.set_write_timeout(Some(START_TIMEOUT))?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: bWlza2V0Y2gtZGV2dG9vbHM=\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        )?;
        let mut reader = BufReader::new(stream);
        let mut status = String::new();
        reader.read_line(&mut status)?;
        if !status.contains(" 101 ") {
            return Err(io::Error::other("the browser refused the connection"));
        }
        let mut header = String::new();
        while reader.read_line(&mut header)? > 0 && header != "\r\n" {
            header.clear();
        }
        Ok(Self {
            reader,
            next_id: 0,
            events: VecDeque::new(),
        })
    }

    fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        parameters: Value,
        deadline: Instant,
    ) -> Result<Value, ImportError> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({ "id": id, "method": method, "params": parameters });
        if let Some(session) = session {
            message["sessionId"] = Value::from(session);
        }
        self.send(TEXT, message.to_string().as_bytes())
            .map_err(failed)?;
        loop {
            let text = self.receive(deadline).map_err(failed)?;
            let mut answer: Value = serde_json::from_str(&text)
                .map_err(|error| ImportError::Capture(error.to_string()))?;
            if answer["id"].as_u64() != Some(id) {
                if let Some(event) = answer["method"].as_str() {
                    self.events.push_back(event.to_owned());
                }
                continue;
            }
            if let Some(error) = answer["error"]["message"].as_str() {
                return Err(ImportError::Capture(format!("{method}: {error}")));
            }
            return Ok(answer["result"].take());
        }
    }

    fn wait_for(&mut self, method: &str, deadline: Instant) -> Result<bool, ImportError> {
        loop {
            while let Some(event) = self.events.pop_front() {
                if event == method {
                    return Ok(true);
                }
            }
            match self.receive(deadline) {
                Ok(text) => {
                    if let Ok(message) = serde_json::from_str::<Value>(&text)
                        && let Some(event) = message["method"].as_str()
                    {
                        self.events.push_back(event.to_owned());
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    return Ok(false);
                }
                Err(error) => return Err(failed(error)),
            }
        }
    }

    /// Sends one frame. A client's frames are masked; a zero mask leaves the
    /// bytes as they are, which is allowed and enough on the loopback.
    fn send(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mut frame = vec![0x80 | opcode];
        match payload.len() {
            length @ 0..=125 => frame.push(0x80 | length as u8),
            length @ 126..=0xFFFF => {
                frame.push(0x80 | 126);
                frame.extend((length as u16).to_be_bytes());
            }
            length => {
                frame.push(0x80 | 127);
                frame.extend((length as u64).to_be_bytes());
            }
        }
        frame.extend([0; 4]);
        frame.extend(payload);
        self.reader.get_mut().write_all(&frame)
    }

    /// The next text message, put together from its frames.
    fn receive(&mut self, deadline: Instant) -> io::Result<String> {
        let mut message = Vec::new();
        loop {
            let left = deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "the page took too long"))?;
            self.reader.get_ref().set_read_timeout(Some(left))?;
            let mut head = [0; 2];
            self.reader.read_exact(&mut head)?;
            let (done, opcode) = (head[0] & 0x80 != 0, head[0] & 0x0F);
            let length = match head[1] & 0x7F {
                126 => {
                    let mut length = [0; 2];
                    self.reader.read_exact(&mut length)?;
                    u64::from(u16::from_be_bytes(length))
                }
                127 => {
                    let mut length = [0; 8];
                    self.reader.read_exact(&mut length)?;
                    u64::from_be_bytes(length)
                }
                length => u64::from(length),
            };
            if length > MOST_BYTES - (message.len() as u64).min(MOST_BYTES) {
                return Err(io::Error::other("the page is too large to capture"));
            }
            let mut payload = vec![0; length as usize];
            self.reader.read_exact(&mut payload)?;
            match opcode {
                TEXT | CONTINUATION => {
                    message.extend(payload);
                    if done {
                        return String::from_utf8(message).map_err(io::Error::other);
                    }
                }
                PING => self.send(PONG, &payload)?,
                CLOSE => return Err(io::Error::other("the browser closed")),
                _ => {}
            }
        }
    }
}
