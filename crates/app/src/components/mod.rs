//! The design system's components (DESIGN.md §8), each a small element or
//! view built on GPUI primitives and the [`crate::theme`] tokens.

/// A shared event handler: what every component's `on_*` builder stores.
pub type Handler<E> = std::rc::Rc<dyn Fn(&E, &mut gpui::Window, &mut gpui::App)>;

pub mod alignment_grid;
pub mod button;
pub mod checkbox;
pub mod checkerboard;
pub mod color_picker;
pub mod constraint_diagram;
pub mod dialog;
pub mod drag;
pub mod drag_pad;
pub mod empty_state;
pub mod expression;
pub mod field;
pub mod gradient_stops;
pub mod list;
pub mod mark;
pub mod panel_section;
pub mod popover;
pub mod reply_text;
pub mod rich_text;
pub mod row;
pub mod scroll;
pub mod search_list;
pub mod segmented;
pub mod select;
pub mod slider;
pub mod splitter;
pub mod swatch;
pub mod text_area;
pub mod text_editing;
pub mod text_input;
pub mod toast;
pub mod tooltip;

pub use button::{Button, ButtonKind, IconButton};
pub use checkbox::{CheckState, Checkbox};
pub use dialog::Dialog;
pub use empty_state::EmptyState;
pub use field::{Field, FieldEvent};
pub use list::{TreeExpansion, TreeNode, VirtualList};
pub use mark::{Lockup, Mark};
pub use panel_section::PanelSection;
pub use popover::{Menu, MenuSlot};
pub use reply_text::ReplyText;
pub use rich_text::{RichText, Span};
pub use row::Row;
pub use scroll::ScrollArea;
pub use select::Select;
pub use splitter::Splitter;
pub use swatch::Swatch;
pub use text_area::{TextArea, TextAreaEvent, Token};
pub use text_input::{TextInput, TextInputEvent};
