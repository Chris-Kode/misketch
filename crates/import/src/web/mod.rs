//! Web pages → layers, in two steps: [`capture_page`] renders a page in the
//! browser installed on this machine and describes what it shows, and
//! [`import_page`] turns that description into layers. The first waits for a
//! browser and the network; the second is an ordinary edit.

mod devtools;
mod page;

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ImportError;
use devtools::Browser;
pub use page::import_page;

/// Describes the page from inside the browser.
const SNAPSHOT: &str = include_str!("snapshot.js");
/// How long a page has to load.
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a whole capture may take.
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(90);

/// Renders the page at `url` in a window `width` pixels wide and returns a
/// description of what it shows, for [`import_page`].
///
/// A headless Chrome, Chromium, Edge or Brave with a profile of its own does
/// the rendering, so the page sees none of the person's logins. Only `https`
/// addresses, and `http` ones on this machine, are opened.
///
/// Blocks for the page: call it off any thread that must stay responsive.
///
/// # Errors
///
/// Fails if the address is not allowed, no such browser is installed, or the
/// page cannot be loaded.
pub fn capture_page(url: &str, width: u32) -> Result<String, ImportError> {
    let url = url.trim();
    check_address(url)?;
    let width = width.clamp(240, 3840);
    let deadline = Instant::now() + CAPTURE_TIMEOUT;
    let mut browser = Browser::launch()?;

    let target = browser.call(
        None,
        "Target.createTarget",
        json!({ "url": "about:blank" }),
        deadline,
    )?;
    let attached = browser.call(
        None,
        "Target.attachToTarget",
        json!({ "targetId": target["targetId"], "flatten": true }),
        deadline,
    )?;
    let session = attached["sessionId"]
        .as_str()
        .ok_or_else(|| ImportError::Capture("the browser opened no tab".to_owned()))?
        .to_owned();
    let tab = Some(session.as_str());
    browser.call(tab, "Page.enable", json!({}), deadline)?;
    browser.call(
        tab,
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": width, "height": 900, "deviceScaleFactor": 1, "mobile": false }),
        deadline,
    )?;
    let navigated = browser.call(tab, "Page.navigate", json!({ "url": url }), deadline)?;
    if let Some(error) = navigated["errorText"]
        .as_str()
        .filter(|text| !text.is_empty())
    {
        return Err(ImportError::Capture(error.to_owned()));
    }
    // A page that never finishes loading is captured as far as it got.
    browser.wait_for("Page.loadEventFired", Instant::now() + LOAD_TIMEOUT)?;

    let mut evaluated = browser.call(
        tab,
        "Runtime.evaluate",
        json!({ "expression": SNAPSHOT, "awaitPromise": true, "returnByValue": true }),
        deadline,
    )?;
    let mut page = evaluated["result"]["value"].take();
    if !page.is_object() {
        return Err(ImportError::Capture(
            "the page could not be read".to_owned(),
        ));
    }
    // A redirect must not lead somewhere the person could not ask for.
    check_address(page["url"].as_str().unwrap_or_default())?;

    // The files the page already loaded, whatever origin they came from.
    let sources: Vec<String> = page["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|source| !source.starts_with("data:"))
        .map(str::to_owned)
        .collect();
    for source in sources {
        let content = browser.call(
            tab,
            "Page.getResourceContent",
            json!({ "frameId": navigated["frameId"], "url": source }),
            deadline,
        );
        // A picture the browser no longer holds leaves its box empty.
        if let Ok(mut content) = content
            && content["base64Encoded"] == true
        {
            page["images"][source] = content["content"].take();
        }
    }
    Ok(page.to_string())
}

/// Whether `url` may be opened: `https`, or `http` served by this machine.
fn check_address(url: &str) -> Result<(), ImportError> {
    let lower = url.to_ascii_lowercase();
    if lower
        .strip_prefix("https://")
        .is_some_and(|rest| !rest.is_empty())
    {
        return Ok(());
    }
    if let Some(rest) = lower.strip_prefix("http://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        // `user@host` could dress another host up as this one.
        let host = match authority.strip_prefix('[') {
            Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
            None => authority.split(':').next().unwrap_or_default(),
        };
        if !authority.contains('@')
            && (matches!(host, "localhost" | "127.0.0.1" | "::1") || host.ends_with(".localhost"))
        {
            return Ok(());
        }
    }
    Err(ImportError::Address)
}
