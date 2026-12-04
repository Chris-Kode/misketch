//! Turns files from other tools into misketch layers.
//!
//! Each importer takes an [`misketch_core::Edit`] and adds layers to it, so an
//! import is one undoable change like any other edit.

mod svg;
mod web;

use thiserror::Error;

pub use svg::import_svg;
pub use web::{capture_page, import_page};

/// Why a file could not be imported. Every message says what happened and
/// what to do next.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ImportError {
    /// The text is not SVG that can be parsed.
    #[error("This is not valid SVG: {0}. Check the file and try again.")]
    InvalidSvg(String),
    /// The layer to import into does not exist.
    #[error("The layer to import into no longer exists. Select a page or frame and try again.")]
    MissingParent,
    /// The captured page is not one [`capture_page`] wrote.
    #[error("This is not a captured web page: {0}. Capture the page again.")]
    InvalidPage(String),
    /// The address is not one misketch opens.
    #[error(
        "misketch opens https addresses, and http ones on this machine (localhost). Give such an address."
    )]
    Address,
    /// No browser can render the page.
    #[error(
        "Importing a web page needs Google Chrome, Chromium, Microsoft Edge or Brave. Install one and try again."
    )]
    NoBrowser,
    /// The page could not be captured.
    #[error(
        "Could not capture the page: {0}. Check that the address opens in a browser and try again."
    )]
    Capture(String),
}
