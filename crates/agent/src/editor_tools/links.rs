//! Files named by a link. Other MCP servers (image generators, stock
//! libraries) often answer with a URL, and Claude cannot carry a file's bytes
//! over itself, so the commands that take a file also take `url` when Claude
//! calls them: misketch downloads it on the tool call's own thread, never the
//! editor's, and hands the command the file.

use std::time::Duration;

use misketch_editor::CommandInfo;
use serde_json::{Value, json};
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig};

use super::EditorAccess;
use super::presence::FILE_CLOSED;
use crate::claude::media_type;

/// The argument that names a file by its link.
const URL: &str = "url";
/// The largest file a link may give, in megabytes.
const MAX_MEGABYTES: u64 = 20;
/// How long a server has to accept the connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a whole download may take.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);

/// What a command makes of the file a link names.
#[derive(Clone, Copy)]
enum Linked {
    /// An image, passed on as the hash of an asset.
    Image,
    /// An SVG document, passed on as its text.
    Svg,
}

impl Linked {
    /// What `command` takes by link, if it takes a file at all.
    fn of(command: &str) -> Option<Linked> {
        match command {
            "image.import" | "fill.set_image" => Some(Linked::Image),
            "import.svg" => Some(Linked::Svg),
            _ => None,
        }
    }

    /// The command's own argument for the file.
    fn argument(self) -> &'static str {
        match self {
            Linked::Image => "asset",
            Linked::Svg => "svg",
        }
    }
}

/// What Claude reads of a command: its description and the schema of its
/// arguments, with `url` added where it works.
pub(super) fn contract(info: &CommandInfo) -> (String, Value) {
    let mut arguments = info.arguments.clone();
    let Some(linked) = Linked::of(info.id) else {
        return (info.description.to_owned(), arguments);
    };
    let argument = linked.argument();
    arguments["properties"][URL] = json!({
        "type": "string",
        "description": format!(
            "A link to the file, instead of `{argument}`: misketch downloads it. \
             https, or http on this machine; up to {MAX_MEGABYTES} MB."
        ),
    });
    if let Some(required) = arguments.get_mut("required").and_then(Value::as_array_mut) {
        required.retain(|name| name != argument);
    }
    let description = format!(
        "{} Or give `url` to use the file a link names.",
        info.description
    );
    (description, arguments)
}

/// `arguments` of `command` with `url` replaced by the file it names, which is
/// downloaded now (an image also goes into the project's assets). They come
/// back unchanged when there is no `url` or the command takes no file.
///
/// Blocks for the download: call it off the editor's thread.
///
/// # Errors
///
/// Fails with what to do next if the link cannot be downloaded, gives more
/// than 20 MB or the wrong kind of file, or comes with the file itself.
pub(super) fn download(
    access: &impl EditorAccess,
    command: &str,
    mut arguments: Value,
) -> Result<Value, String> {
    let Some(linked) = Linked::of(command) else {
        return Ok(arguments);
    };
    let Some(fields) = arguments.as_object_mut() else {
        return Ok(arguments);
    };
    let url = match fields.remove(URL) {
        None | Some(Value::Null) => return Ok(arguments),
        Some(Value::String(url)) => url,
        Some(_) => return Err("`url` is a string.".to_owned()),
    };
    let argument = linked.argument();
    if [argument, "data"]
        .iter()
        .any(|name| fields.get(*name).is_some_and(|value| !value.is_null()))
    {
        return Err(format!(
            "Give the file once: `url` without `{argument}` or `data`."
        ));
    }
    let bytes = fetch(url.trim())?;
    let file = match linked {
        Linked::Image => {
            if media_type(&bytes).is_none() {
                return Err(
                    "The link does not give a PNG, JPEG, WebP or GIF image. Use a link to the image \
                     file itself, not to a page showing it; for SVG use import.svg."
                        .to_owned(),
                );
            }
            access
                .call(|editor| editor.assets().clone())
                .ok_or_else(|| FILE_CLOSED.to_owned())?
                .insert(&bytes)
        }
        Linked::Svg => String::from_utf8(bytes).map_err(|_| {
            "The link does not give SVG text. For a PNG, JPEG, WebP or GIF use image.import."
                .to_owned()
        })?,
    };
    fields.insert(argument.to_owned(), Value::String(file));
    Ok(arguments)
}

/// The file at `url`.
fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let config = ureq::Agent::config_builder()
        .https_only(needs_https(url)?)
        .user_agent("misketch")
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build();
    ureq::Agent::new_with_config(config)
        .get(url)
        .call()
        .and_then(|mut response| {
            response
                .body_mut()
                .with_config()
                .limit(MAX_MEGABYTES * 1024 * 1024)
                .read_to_vec()
        })
        .map_err(|error| {
            format!(
                "Could not download the file: {error}. Check that the link is complete and has not \
                 expired; files over {MAX_MEGABYTES} MB are refused."
            )
        })
}

/// Whether downloading `url` must stay on https, redirects included: always,
/// but for a server on this machine, which may speak plain http.
fn needs_https(url: &str) -> Result<bool, String> {
    let refused = || {
        "misketch downloads https links, and http ones from this machine (localhost). \
         Give such a `url`."
            .to_owned()
    };
    let uri: Uri = url.parse().map_err(|_| refused())?;
    match (uri.scheme_str(), uri.host()) {
        (Some("https"), Some(_)) => Ok(true),
        (Some("http"), Some("localhost" | "127.0.0.1" | "[::1]")) => Ok(false),
        _ => Err(refused()),
    }
}
