//! Turns files from other tools into misketch layers.
//!
//! Each importer takes an [`misketch_core::Edit`] and adds layers to it, so an
//! import is one undoable change like any other edit.

mod svg;

use thiserror::Error;

pub use svg::import_svg;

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
}
