//! The command set. Each module holds the commands of one theme and
//! registers them; adding a feature (boolean operations, components,
//! styles, comments, …) is adding a module here.
//!
//! Every command struct is both the typed call and the JSON arguments of
//! its command; see [`crate::Command`].

mod app;
mod arrange;
mod boolean;
mod canvas;
mod check;
mod clipboard;
mod code;
mod comment;
mod component;
mod component_property;
mod create;
mod effect;
mod export;
mod grid;
mod guide;
mod handoff;
mod history;
mod import;
mod layer;
mod layout;
mod library;
mod linked_library;
mod page;
mod paint;
mod presence;
mod present;
mod properties;
mod prototype;
mod query;
mod selection;
mod shared;
pub use shared::{CreatedLayer, CreatedLayers};
mod text;
mod tokens;
mod variation;
mod vector;
mod version;
mod view;

pub use app::*;
pub use arrange::*;
pub use boolean::*;
pub use canvas::*;
pub use check::*;
pub use clipboard::*;
pub use code::*;
pub use comment::*;
pub use component::*;
pub use component_property::*;
pub use create::*;
pub use effect::*;
pub use export::*;
pub use grid::*;
pub use guide::*;
pub use handoff::*;
pub use history::*;
pub use import::*;
pub use layer::*;
pub use layout::*;
pub use library::*;
pub use linked_library::*;
pub use page::*;
pub use paint::*;
pub use presence::*;
pub use present::*;
pub use properties::*;
pub use prototype::*;
pub use query::*;
pub use selection::*;
pub use text::*;
pub use tokens::*;
pub use variation::*;
pub use vector::*;
pub use version::*;
pub use view::*;

use crate::registry::Registry;

/// Registers every command, in the order menus and the command bar list
/// them.
pub(crate) fn register(registry: &mut Registry) {
    create::register(registry);
    import::register(registry);
    check::register(registry);
    variation::register(registry);
    selection::register(registry);
    layer::register(registry);
    arrange::register(registry);
    properties::register(registry);
    paint::register(registry);
    boolean::register(registry);
    effect::register(registry);
    layout::register(registry);
    grid::register(registry);
    guide::register(registry);
    component::register(registry);
    component_property::register(registry);
    library::register(registry);
    tokens::register(registry);
    linked_library::register(registry);
    text::register(registry);
    vector::register(registry);
    export::register(registry);
    prototype::register(registry);
    present::register(registry);
    clipboard::register(registry);
    page::register(registry);
    comment::register(registry);
    history::register(registry);
    version::register(registry);
    view::register(registry);
    presence::register(registry);
    query::register(registry);
    canvas::register(registry);
    code::register(registry);
    handoff::register(registry);
    app::register(registry);
}
