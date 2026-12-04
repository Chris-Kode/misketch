//! The canvas: the renderer's pixels, the overlays drawn over them, and the
//! tools that turn pointer and key input into editor commands.
//!
//! [`crate::workspace`]'s canvas view owns one of each piece and routes
//! input to them:
//!
//! - [`viewport`]: page ↔ screen math, device-pixel snapping, animated
//!   viewport moves;
//! - [`tiles`]: GPU uploads of the renderer's tiles;
//! - [`overlay`]: what tools ask to draw, painted at constant screen size;
//! - [`selection_box`]: your selection's box, handles and rotation zones;
//! - [`picking`]: Figma's rules for what a click or marquee selects;
//! - [`tools`]: one state machine per tool;
//! - [`presence`]: other actors' cursors and selections;
//! - [`titles`], [`grid`], [`measure`]: frame titles, the pixel grid and
//!   alt distances;
//! - [`rulers`], [`outlines`], [`comments`]: rulers, guides and layout
//!   grids, outline mode, comment pins and threads.

pub mod annotations;
pub mod comments;
pub mod compare;
#[cfg(debug_assertions)]
pub mod demo;
pub mod grid;
pub mod grid_layout;
pub mod import;
pub mod measure;
pub mod outlines;
pub mod overlay;
pub mod picking;
pub mod presence;
pub mod prototype;
pub mod rulers;
pub mod selection_box;
pub mod shape_handles;
pub mod tiles;
pub mod titles;
pub mod tools;
pub mod viewport;
