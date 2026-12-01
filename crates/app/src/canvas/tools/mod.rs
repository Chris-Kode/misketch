//! Canvas tools: small state machines that turn pointer and key input into
//! editor commands and describe their own overlay.
//!
//! A tool sees the pointer through [`Pointer`] and changes the file only
//! through [`ToolContext::run`], inside gestures when one press makes many
//! changes. Adding a tool (pen, pencil, comment) is adding a file here that
//! implements [`Tool`] and a line in [`for_toolbar`].

mod comment;
mod create;
mod eyedropper;
pub mod gradient;
mod guide;
mod hand;
mod move_tool;
mod pen;
mod pencil;
mod scale;
mod text;
mod vector_edit;

use gpui::{App, CursorStyle, Entity, Modifiers, Pixels, Point as ScreenPoint};
use misketch_core::geometry::Point;
use misketch_core::{Document, NodeId};
use misketch_editor::{Command, Editor};

pub use self::comment::CommentTool;
pub use self::create::ShapeTool;
pub use self::eyedropper::Eyedropper;
pub use self::gradient::{EditedPaint, GradientTool};
pub use self::guide::{GuideTool, guide_cursor};
pub use self::hand::HandTool;
pub use self::move_tool::{MoveTool, number};
pub use self::pen::PenTool;
pub use self::pencil::PencilTool;
pub use self::text::{TextEditing, TextTool, is_text};
pub use self::vector_edit::VectorEditing;
use super::comments::CommentTarget;
use super::overlay::Overlay;
use super::viewport::{Projection, View};
use crate::session::Session;
use crate::toolbar::Tool as ToolKind;

/// The pointer as tools see it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    /// Window position.
    pub position: ScreenPoint<Pixels>,
    /// Page position under the pointer.
    pub page: Point,
    /// Modifier keys held.
    pub modifiers: Modifiers,
    /// 1 for a click, 2 for a double-click, 3 for a triple-click.
    pub clicks: usize,
}

/// What a tool asks of the canvas beyond running commands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Requests {
    /// The tool is done: return to the move tool (after drawing a shape).
    pub finished: bool,
    /// Start editing this text layer in place.
    pub edit_text: Option<NodeId>,
    /// Start editing this vector layer's points.
    pub edit_vector: Option<NodeId>,
    /// Stop editing text or points.
    pub stop_editing: bool,
    /// Open the comment popover on a draft or a thread.
    pub comment: Option<CommentTarget>,
    /// Move the view (the hand tool).
    pub view: Option<View>,
}

/// What a tool can reach while it handles input: the session (through
/// commands), the projection and requests for the canvas.
pub struct ToolContext<'a> {
    session: &'a Entity<Session>,
    projection: Projection,
    requests: &'a mut Requests,
    cx: &'a mut App,
}

impl<'a> ToolContext<'a> {
    /// A context over `session` for one input event.
    pub fn new(
        session: &'a Entity<Session>,
        projection: Projection,
        requests: &'a mut Requests,
        cx: &'a mut App,
    ) -> Self {
        Self {
            session,
            projection,
            requests,
            cx,
        }
    }

    /// The projection of the frame the input arrived in.
    pub fn projection(&self) -> &Projection {
        &self.projection
    }

    /// The editor, read-only.
    pub fn editor(&self) -> &Editor {
        self.session.read(self.cx).editor()
    }

    /// The document as it is now.
    pub fn document(&self) -> &Document {
        self.editor().document()
    }

    /// Your selection, in selection order.
    pub fn selection(&self) -> Vec<NodeId> {
        let editor = self.editor();
        editor
            .actor(editor.you())
            .map(|actor| actor.selection.clone())
            .unwrap_or_default()
    }

    /// Runs `command` as you. A command that fails changes nothing; the
    /// failure is reported on stderr, since a pointer gesture has nowhere
    /// better to show it.
    pub fn run<C: Command>(&mut self, command: C) -> Option<C::Output> {
        let result = self
            .session
            .update(self.cx, |session, cx| session.run(command, cx));
        match result {
            Ok(output) => Some(output),
            Err(error) => {
                eprintln!("misketch: {} failed: {error}", C::ID);
                None
            }
        }
    }

    /// Starts a gesture: what runs until [`ToolContext::end_gesture`] is one
    /// history entry.
    pub fn begin_gesture(&mut self) {
        self.session
            .update(self.cx, |session, _| session.begin_gesture());
    }

    /// Ends the gesture, recording it.
    pub fn end_gesture(&mut self) {
        self.session
            .update(self.cx, |session, cx| session.end_gesture(cx));
    }

    /// Abandons the gesture, restoring the file as it was before it.
    pub fn cancel_gesture(&mut self) {
        self.session
            .update(self.cx, |session, cx| session.cancel_gesture(cx));
    }

    /// Returns to the move tool once this event is handled.
    pub fn finish(&mut self) {
        self.requests.finished = true;
    }

    /// Starts editing `layer`'s text in place once this event is handled.
    pub fn edit_text(&mut self, layer: NodeId) {
        self.requests.edit_text = Some(layer);
    }

    /// Starts editing `layer`'s points once this event is handled.
    pub fn edit_vector(&mut self, layer: NodeId) {
        self.requests.edit_vector = Some(layer);
    }

    /// Opens the comment popover once this event is handled.
    pub fn open_comment(&mut self, target: CommentTarget) {
        self.requests.comment = Some(target);
    }

    /// Ends text or point editing once this event is handled.
    pub fn stop_editing(&mut self) {
        self.requests.stop_editing = true;
    }

    /// Moves the view (direct manipulation: never animated).
    pub fn set_view(&mut self, view: View) {
        self.requests.view = Some(view);
    }

    /// Which snapping the person has turned on in preferences.
    pub fn snapping(&self) -> Snapping {
        let settings = crate::settings::Settings::get(self.cx);
        Snapping {
            layers: settings.snap_to_layers,
            pixels: settings.snap_to_pixels,
        }
    }

    /// Draws `area` of the page (page coordinates) at your zoom, exactly as
    /// the canvas shows it: one pixel per screen pixel.
    pub fn render_area(&self, area: misketch_core::geometry::Rect) -> misketch_render::Image {
        let session = self.session.read(self.cx);
        session.renderer().render_area(
            session.editor().document(),
            self.projection.page(),
            area,
            self.projection.zoom(),
        )
    }

    /// The app, for clipboard access and the like.
    pub fn app(&mut self) -> &mut App {
        self.cx
    }

    /// The app, read-only (the theme, settings).
    pub fn app_ref(&self) -> &App {
        self.cx
    }
}

/// The snapping preferences tools honor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapping {
    /// Snap to other layers' edges, centers and spacing (smart guides).
    pub layers: bool,
    /// Snap positions and sizes to whole pixels.
    pub pixels: bool,
}

/// What a tool shows and reads, without changing anything.
pub struct ToolView<'a> {
    /// The editor.
    pub editor: &'a Editor,
    /// The projection being drawn.
    pub projection: &'a Projection,
    /// The latest pointer, if it is over the canvas.
    pub pointer: Option<Pointer>,
}

impl ToolView<'_> {
    /// Your selection.
    pub fn selection(&self) -> &[NodeId] {
        self.editor
            .actor(self.editor.you())
            .map(|actor| actor.selection.as_slice())
            .unwrap_or_default()
    }
}

/// A canvas tool: a state machine over pointer and key input.
pub trait Tool {
    /// The primary button went down.
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext);

    /// The pointer moved, or modifiers changed, with or without a button
    /// held. Called at most once per frame.
    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext);

    /// The primary button went up.
    fn release(&mut self, pointer: &Pointer, cx: &mut ToolContext);

    /// Esc: cancels the gesture in progress, restoring the state before it.
    /// Returns whether there was one.
    fn cancel(&mut self, cx: &mut ToolContext) -> bool;

    /// Whether a gesture is in progress (the canvas then routes all pointer
    /// input to the tool, even outside the region).
    fn is_busy(&self) -> bool;

    /// The cursor to show at the pointer.
    fn cursor(&self, view: &ToolView) -> CursorStyle;

    /// Adds the tool's marks to `overlay`.
    fn overlay(&self, overlay: &mut Overlay, view: &ToolView);

    /// Handles a key typed while the tool is active (text editing). Returns
    /// whether it was used.
    fn key(&mut self, _keystroke: &gpui::Keystroke, _cx: &mut ToolContext) -> bool {
        false
    }
}

/// Whether the primary shortcut modifier is held: ⌘ on macOS, ctrl
/// elsewhere.
pub fn command_held(modifiers: &Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

/// The tool behind a toolbar choice.
pub fn for_toolbar(kind: ToolKind) -> Box<dyn Tool> {
    match kind {
        ToolKind::Frame
        | ToolKind::Section
        | ToolKind::Rectangle
        | ToolKind::Ellipse
        | ToolKind::Line
        | ToolKind::Arrow
        | ToolKind::Polygon
        | ToolKind::Star => Box::new(ShapeTool::new(kind)),
        ToolKind::Text => Box::new(TextTool::default()),
        ToolKind::Hand => Box::new(HandTool::default()),
        ToolKind::Pen => Box::new(PenTool::default()),
        ToolKind::Pencil => Box::new(PencilTool::default()),
        ToolKind::Comment => Box::new(CommentTool),
        ToolKind::Move => Box::new(MoveTool::default()),
        ToolKind::Scale => Box::new(MoveTool::scale()),
    }
}
