//! The canvas region: the only region with color (DESIGN.md §6).
//!
//! The view paints the session's tiles, the active tool's overlay, frame
//! titles, the pixel grid and other actors, and routes input:
//!
//! - pointer moves are coalesced to one tool update per frame, so a drag
//!   runs at most one command per frame however fast events arrive;
//! - two-finger scroll pans, pinch and ⌘-scroll zoom around the pointer,
//!   space-drag pans with any tool; these move the view at once, never
//!   animated;
//! - the view is your actor's viewport in the editor: direct gestures write
//!   it with `view.set` once per frame, and moves made by commands (zoom to
//!   fit, follow, zoom to selection) arrive as actor changes and animate
//!   over `--duration-3`.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, DragMoveEvent, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle, Focusable, Hitbox,
    HitboxBehavior, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent,
    Pixels, Point as ScreenPoint, Role, ScrollEvent, ScrollHandle, SharedString, Subscription,
    Task, UTF16Selection, Window, canvas, div, point, prelude::*, px,
};
use misketch_core::NodeId;
use misketch_editor::commands::{
    CommentResolve, FlowRename, InstanceCreate, InteractionRemove, LayerRename, SelectionChildren,
    SelectionParent, SelectionSet, ViewFollow, ViewSet,
};
use misketch_editor::{CommentId, RunId, Targets};
use serde_json::json;

use super::assets::DraggedComponent;
use super::threads::{Composer, ComposerEvent, Ground, Transcript, said_message};
use crate::{
    actor::Actor,
    agent::{self, Agent, Request, ThreadId, ThreadView},
    canvas::{
        annotations::{self, Annotations, PinRef},
        comments::{self, CommentTarget, PopoverParts},
        compare::Compare,
        grid::PixelGrid,
        import,
        overlay::{Loupe, Overlay},
        picking::Picker,
        presence::Presence,
        prototype::{self, ConnectionRef, FlowPress, Prototype},
        rulers,
        selection_box::SelectionBox,
        tiles::TileLayer,
        titles::FrameTitles,
        tools::{
            self, ConnectTool, EditedPaint, Eyedropper, GradientTool, GuideTool, HandTool, Pointer,
            Requests, TextEditing, Tool, ToolContext, ToolView, VectorEditing,
            blur_ramp::BlurRampTool,
        },
        viewport::{Projection, View, ViewMotion},
    },
    components::{
        MenuSlot,
        text_input::{self, TextInput, TextInputEvent},
        tooltip::Tooltip,
    },
    icons::Icon,
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::{PresenceColor, Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
    thumbnail,
    toolbar::Tool as ToolKind,
};

/// A side of the canvas.
#[derive(Clone, Copy)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// How much one pixel of vertical ⌘-scroll changes the zoom, as a factor
/// exponent: scrolling 200px doubles or halves it.
const SCROLL_ZOOM_RATE: f64 = std::f64::consts::LN_2 / 200.;
/// How many frames the paint statistics cover.
const STATS_WINDOW: usize = 60;
/// How long edits must pause before the canvas looks for annotations
/// anywhere on the page again.
const ANNOTATION_RESCAN_DELAY: Duration = Duration::from_millis(250);

/// What the canvas tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanvasEvent {
    /// A creation tool finished its shape: the toolbar returns to move.
    ToolFinished,
    /// *Open thread* in a comment popover: show this thread in the Agent
    /// tab.
    OpenThread(ThreadId),
    /// *View in history* in a comment popover.
    RevealRun(RunId),
    /// Report a problem from a comment popover in a toast.
    Notice(SharedString),
}

/// What happens on the canvas in prototype mode, for the inspector and the
/// presentation window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrototypeEvent {
    /// Prototype mode was turned on or off on the canvas (shift-E).
    ModeChanged(bool),
    /// A connection was selected on the canvas (its source layer and the
    /// interaction's index), or the selection was cleared with `None`.
    ConnectionSelected(Option<ConnectionRef>),
    /// The play icon of the flow starting at this frame was clicked.
    PresentFlow(NodeId),
}

/// The text selected while editing a text layer in place, in character
/// indices (as `text.set_style` takes them). Emitted by the canvas as a
/// [`TextSelectionChanged`] whenever it changes, so the inspector can style
/// the selected range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSelection {
    /// The text layer being edited.
    pub layer: NodeId,
    /// First selected character.
    pub start: usize,
    /// One past the last selected character; equal to `start` at a caret.
    pub end: usize,
}

/// In-place text editing started, ended or moved its selection: the new
/// selection, or `None` when editing ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSelectionChanged(pub Option<TextSelection>);

/// The canvas region's view. See the module documentation.
pub struct CanvasView {
    session: Entity<Session>,
    focus_handle: FocusHandle,
    /// The view shown when no animation runs.
    view: View,
    motion: Option<ViewMotion>,
    /// The view the editor last held for you, to tell your own writes from
    /// moves made by commands.
    written: Option<View>,
    page: NodeId,
    following: bool,
    region: Bounds<Pixels>,
    /// How much of the region's right side the right panel covers.
    covered_right: Pixels,
    scale_factor: f32,
    tool_kind: ToolKind,
    tool: Box<dyn Tool>,
    editing: Option<TextEditing>,
    /// Vector edit mode on a layer's points.
    vector: Option<VectorEditing>,
    /// The hand borrowed by space-drag or the middle button.
    hand: Option<HandTool>,
    /// The eyedropper, while picking a color.
    eyedropper: Option<Eyedropper>,
    /// Whether the canvas shows the prototype (noodles, flows).
    prototype_mode: bool,
    prototype: Prototype,
    /// A connection being dragged out of a connection handle.
    connect: Option<ConnectTool>,
    /// The connection selected on the canvas.
    selected_connection: Option<ConnectionRef>,
    /// The page's annotations (Dev Mode pins).
    annotations: Annotations,
    /// Reads the page's annotations again once edits pause.
    annotation_rescan: Option<Task<()>>,
    /// The annotation pin clicked open, and the one under the pointer.
    open_pin: Option<PinRef>,
    hovered_pin: Option<PinRef>,
    /// While a frame is dragged by its title: how far pointers are shifted
    /// (page units) so the drag acts as if it began inside the frame.
    title_offset: Option<misketch_core::geometry::Vec2>,
    /// A guide being dragged out of a ruler or moved.
    guide: Option<GuideTool>,
    /// A gradient handle being dragged.
    gradient: Option<GradientTool>,
    /// A progressive blur's ramp end being dragged.
    blur_ramp: Option<BlurRampTool>,
    /// The fill whose paint popover is open in the inspector.
    edited_paint: Option<EditedPaint>,
    space_held: bool,
    pointer: Option<Pointer>,
    move_pending: bool,
    view_dirty: bool,
    tiles: TileLayer,
    grid: PixelGrid,
    titles: FrameTitles,
    presence: Presence,
    list_hover: Vec<NodeId>,
    renaming: Option<Renaming>,
    /// The text selection last announced.
    text_selection: Option<TextSelection>,
    /// The open comment popover.
    comment: Option<CommentPopover>,
    /// A popover to open on the next render, where a window is at hand.
    pending_comment: Option<CommentTarget>,
    stats: PaintStats,
    /// Redraws when a finished run's outline or status is due to clear.
    presence_timer: Option<Task<()>>,
    /// The layer context menu, opened by a right-click on a selection.
    menu: MenuSlot,
    /// Claude in this project: the comment popover's thread and the agent
    /// tags' activity.
    agent: Entity<Agent>,
    /// The page shown without one run.
    compare: Option<Compare>,
    _subscriptions: Vec<Subscription>,
    _ticking: Task<()>,
}

impl EventEmitter<CanvasEvent> for CanvasView {}
impl EventEmitter<PrototypeEvent> for CanvasView {}
impl EventEmitter<TextSelectionChanged> for CanvasView {}

impl Focusable for CanvasView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CanvasView {
    /// The canvas of `session`, showing your actor's page and viewport.
    pub fn new(session: Entity<Session>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, session, event: &SessionEvent, cx| {
            match event {
                SessionEvent::Actor(_) => this.follow_editor(&session, cx),
                SessionEvent::Hovered => {
                    let hovered = session.read(cx).hovered_layers().to_vec();
                    this.set_hovered_layers(hovered, cx);
                }
                SessionEvent::PickMode => cx.notify(),
                SessionEvent::Picked(_) => {}
                SessionEvent::Document => {
                    // The picture compares with what was there before.
                    this.compare = None;
                    this.rescan_annotations_soon(cx)
                }
                SessionEvent::Arrived(layers) => this.fade_in(layers, cx),
                SessionEvent::Pixels
                | SessionEvent::Selection(_)
                | SessionEvent::History
                | SessionEvent::Comments
                | SessionEvent::CommentReply { .. } => {}
                SessionEvent::Host(_) | SessionEvent::Saved | SessionEvent::GestureEnded => return,
            }
            cx.notify();
        });
        let page = {
            let editor = session.read(cx).editor();
            editor
                .actor(editor.you())
                .map_or_else(|| editor.document().pages()[0], |you| you.page)
        };
        let agent = Agent::for_session(&session, cx);
        // The comment popover and the agents' tags follow the threads.
        let agent_changes = cx.observe(&agent, |_, _, cx| cx.notify());
        // The popover's activity counts seconds while its thread works.
        let ticking = cx.spawn(async move |canvas: gpui::WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = canvas.update(cx, |canvas, cx| {
                    if canvas
                        .comment_thread(cx)
                        .is_some_and(|thread| thread.status.is_working())
                    {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            session: session.clone(),
            focus_handle: cx.focus_handle(),
            view: View {
                center: Default::default(),
                zoom: 1.0,
            },
            motion: None,
            written: None,
            page,
            following: false,
            region: Bounds::default(),
            covered_right: Pixels::ZERO,
            scale_factor: 1.,
            tool_kind: ToolKind::Move,
            tool: tools::for_toolbar(ToolKind::Move),
            editing: None,
            vector: None,
            hand: None,
            eyedropper: None,
            prototype_mode: false,
            prototype: Prototype::default(),
            connect: None,
            selected_connection: None,
            title_offset: None,
            annotations: Annotations::default(),
            annotation_rescan: None,
            open_pin: None,
            hovered_pin: None,
            guide: None,
            gradient: None,
            blur_ramp: None,
            edited_paint: None,
            space_held: false,
            pointer: None,
            move_pending: false,
            view_dirty: false,
            tiles: TileLayer::default(),
            grid: PixelGrid::default(),
            titles: FrameTitles::default(),
            presence: Presence::default(),
            list_hover: Vec::new(),
            renaming: None,
            text_selection: None,
            comment: None,
            pending_comment: None,
            stats: PaintStats::default(),
            presence_timer: None,
            menu: MenuSlot::default(),
            agent,
            compare: None,
            _subscriptions: vec![subscription, agent_changes],
            _ticking: ticking,
        };
        #[cfg(debug_assertions)]
        crate::canvas::demo::populate(&session, cx);
        this.follow_editor(&session, cx);
        this
    }

    /// Switches to the toolbar's `tool`, ending text editing. Selecting the
    /// current tool again changes nothing.
    pub fn set_tool(&mut self, tool: ToolKind, cx: &mut Context<Self>) {
        if tool == self.tool_kind {
            return;
        }
        self.with_tool(cx, |canvas, tcx| {
            if let Some(mut editing) = canvas.editing.take() {
                editing.end(tcx);
            }
            if let Some(vector) = canvas.vector.take() {
                vector.leave(tcx);
            }
            canvas.tool.cancel(tcx);
        });
        self.tool_kind = tool;
        self.tool = tools::for_toolbar(tool);
        cx.notify();
    }

    /// Outlines `layers` as hovered (the layer list's hover, or a hovered
    /// tag's layers), or nothing.
    pub fn set_hovered_layers(&mut self, layers: Vec<NodeId>, cx: &mut Context<Self>) {
        if self.list_hover != layers {
            self.list_hover = layers;
            cx.notify();
        }
    }

    /// Tells the canvas how much of its right side a panel covers (the
    /// right panel over a narrow window), so what floats on the canvas, as
    /// the comment popover, stays in view. Takes effect at the next draw.
    pub fn set_covered_right(&mut self, width: Pixels) {
        self.covered_right = width;
    }

    /// Follows `actor`'s viewport (matched by name), or stops following
    /// with `None`.
    pub fn follow(&mut self, actor: Option<Actor>, cx: &mut Context<Self>) {
        let leader = actor.and_then(|actor| {
            let editor = self.session.read(cx).editor();
            editor
                .actors()
                .find(|candidate| {
                    candidate.name == actor.name.as_ref() && candidate.id != editor.you()
                })
                .map(|candidate| candidate.id)
        });
        self.session.update(cx, |session, cx| {
            let _ = session.run(ViewFollow { actor: leader }, cx);
        });
    }

    /// Whether you follow another actor.
    pub fn is_following(&self) -> bool {
        self.following
    }

    fn current_view(&self) -> View {
        self.motion.map_or(self.view, |motion| motion.current())
    }

    /// Shows the page without `run`, or without the latest run with `None`,
    /// until [`CanvasView::end_compare`]; `held` if releasing the key ends
    /// it. Asking again for the run shown ends it.
    pub fn compare_run(&mut self, run: Option<RunId>, held: bool, cx: &mut Context<Self>) {
        let editor = self.session.read(cx).editor();
        let Some(run) = run.or_else(|| editor.latest_revertible_run()) else {
            return;
        };
        if self.compare.as_ref().is_some_and(|shown| shown.run == run) {
            self.end_compare(cx);
            return;
        }
        let (Some(document), Some(details)) =
            (editor.document_without(run), editor.history().run(run))
        else {
            return;
        };
        let request = details.request.clone().into();
        let renderer = self.session.read(cx).renderer().clone();
        let projection = self.projection();
        let region = projection.region();
        let area = misketch_core::geometry::Rect::from_points(
            projection.to_page(region.origin),
            projection.to_page(region.bottom_right()),
        );
        let scale = projection.zoom() * projection.scale_factor();
        let page = self.page;
        let drawing = cx.spawn(async move |canvas, cx| {
            let picture = cx
                .background_executor()
                .spawn(async move {
                    let image = renderer.render_area(&document, page, area, scale);
                    Arc::new(thumbnail::upload(&image))
                })
                .await;
            let _ = canvas.update(cx, |canvas, cx| {
                if let Some(compare) = canvas.compare.as_mut() {
                    compare.picture = Some(picture);
                    cx.notify();
                }
            });
        });
        self.compare = Some(Compare {
            run,
            request,
            held,
            picture: None,
            _drawing: drawing,
        });
        cx.notify();
    }

    /// Goes back to the file as it is. Returns whether it was comparing.
    pub fn end_compare(&mut self, cx: &mut Context<Self>) -> bool {
        let comparing = self.compare.take().is_some();
        if comparing {
            cx.notify();
        }
        comparing
    }

    fn projection(&self) -> Projection {
        let page = self.page;
        Projection::new(page, self.current_view(), self.region, self.scale_factor)
    }

    /// Redraws after `wait`, then again until no finished run's outline or
    /// status is left to clear.
    fn presence_timer(wait: Duration, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.presence_timer = this
                    .presence
                    .next_change()
                    .map(|wait| Self::presence_timer(wait, cx));
                cx.notify();
            });
        })
    }

    /// Picks up changes to your actor made by commands: page switches cut,
    /// viewport moves animate. Also follows other actors' cursors.
    fn follow_editor(&mut self, session: &Entity<Session>, cx: &mut Context<Self>) {
        let editor = session.read(cx).editor();
        let wait = self.presence.update(editor, cx);
        self.presence_timer = wait.map(|wait| Self::presence_timer(wait, cx));
        let editor = session.read(cx).editor();
        let Some(you) = editor.actor(editor.you()) else {
            return;
        };
        let target = View::of(&you.viewport);
        let page = you.page;
        self.following = you.following.is_some();
        if self.page != page || self.written.is_none() {
            self.compare = None;
            self.page = page;
            self.view = target;
            self.motion = None;
            self.written = Some(target);
            return;
        }
        let moved = self
            .written
            .is_none_or(|written| !same_view(written, target));
        if moved {
            self.compare = None;
            self.written = Some(target);
            self.animate_to(target, cx);
        }
    }

    fn animate_to(&mut self, target: View, cx: &mut Context<Self>) {
        let duration = Theme::of(cx).duration(ViewMotion::DURATION);
        self.motion = Some(ViewMotion::new(self.current_view(), target, duration));
        self.view = target;
        cx.notify();
    }

    /// Moves the view at once (direct manipulation) and writes it to the
    /// editor on the next frame.
    fn set_view_now(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.motion = None;
        self.view = view;
        self.view_dirty = true;
        self.schedule_flush(window, cx);
        cx.notify();
    }

    fn schedule_flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.move_pending {
            return;
        }
        self.move_pending = true;
        let entity = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            let _ = entity.update(cx, |this, cx| this.flush(cx));
        });
    }

    /// Once per frame: hands the latest pointer to the tool and writes the
    /// view to the editor.
    fn flush(&mut self, cx: &mut Context<Self>) {
        self.move_pending = false;
        if let Some(pointer) = self.pointer {
            let started = Stopwatch::start();
            self.with_tool(cx, |canvas, tcx| canvas.active_tool().moved(&pointer, tcx));
            self.stats.record_input(started.elapsed());
        }
        self.flush_view(cx);
        cx.notify();
    }

    fn flush_view(&mut self, cx: &mut Context<Self>) {
        if !self.view_dirty || self.region.size.width <= Pixels::ZERO {
            return;
        }
        self.view_dirty = false;
        let viewport =
            Projection::new(self.page, self.view, self.region, self.scale_factor).actor_viewport();
        self.written = Some(self.view);
        self.session.update(cx, |session, cx| {
            let _ = session.run(
                ViewSet {
                    x: Some(viewport.center.x),
                    y: Some(viewport.center.y),
                    zoom: Some(viewport.zoom),
                    screen_width: Some(viewport.size.width),
                    screen_height: Some(viewport.size.height),
                },
                cx,
            );
        });
    }

    fn active_tool(&mut self) -> &mut dyn Tool {
        if let Some(hand) = &mut self.hand {
            hand
        } else if let Some(connect) = &mut self.connect {
            connect
        } else if let Some(eyedropper) = &mut self.eyedropper {
            eyedropper
        } else if let Some(guide) = &mut self.guide {
            guide
        } else if let Some(gradient) = &mut self.gradient {
            gradient
        } else if let Some(ramp) = &mut self.blur_ramp {
            ramp
        } else if let Some(editing) = &mut self.editing {
            editing
        } else if let Some(vector) = &mut self.vector {
            vector
        } else {
            self.tool.as_mut()
        }
    }

    /// The tool that draws its overlay and picks the cursor: the borrowed
    /// hand, an editing mode, or the toolbar's tool.
    fn current_tool(&self) -> &dyn Tool {
        if let Some(hand) = &self.hand {
            hand
        } else if let Some(connect) = &self.connect {
            connect
        } else if let Some(eyedropper) = &self.eyedropper {
            eyedropper
        } else if let Some(guide) = &self.guide {
            guide
        } else if let Some(gradient) = &self.gradient {
            gradient
        } else if let Some(ramp) = &self.blur_ramp {
            ramp
        } else if let Some(editing) = &self.editing {
            editing
        } else if let Some(vector) = &self.vector {
            vector
        } else {
            self.tool.as_ref()
        }
    }

    /// Runs `work` with a tool context, then carries out what the tool
    /// asked for.
    fn with_tool(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Self, &mut ToolContext),
    ) {
        let session = self.session.clone();
        let projection = self.projection();
        let mut requests = Requests::default();
        {
            let mut tool_cx = ToolContext::new(&session, projection, &mut requests, cx);
            work(self, &mut tool_cx);
        }
        self.carry_out(requests, cx);
    }

    fn carry_out(&mut self, requests: Requests, cx: &mut Context<Self>) {
        if self.eyedropper.as_ref().is_some_and(Eyedropper::is_done) {
            self.eyedropper = None;
            cx.notify();
        }
        if let Some(view) = requests.view {
            self.motion = None;
            self.view = view;
            self.view_dirty = true;
        }
        if (requests.stop_editing || requests.edit_text.is_some())
            && let Some(mut editing) = self.editing.take()
        {
            let layer = editing.layer();
            self.with_tool(cx, |_, tcx| editing.end(tcx));
            if requests.edit_text.is_none() {
                self.session.update(cx, |session, cx| {
                    let _ = session.run(
                        SelectionSet {
                            layers: vec![layer],
                        },
                        cx,
                    );
                });
            }
        }
        if (requests.stop_editing || requests.edit_vector.is_some())
            && let Some(vector) = self.vector.take()
        {
            let layer = vector.layer();
            self.with_tool(cx, |_, tcx| vector.leave(tcx));
            self.session.update(cx, |session, cx| {
                let _ = session.run(
                    SelectionSet {
                        layers: vec![layer],
                    },
                    cx,
                );
            });
        }
        if let Some(layer) = requests.edit_vector {
            self.with_tool(cx, |canvas, tcx| {
                canvas.vector = Some(VectorEditing::enter(layer, tcx));
            });
            self.tool = tools::for_toolbar(self.tool_kind);
        }
        if let Some(layer) = requests.edit_text {
            let document = self.session.read(cx).editor().document();
            self.editing = Some(TextEditing::new(layer, document));
            // The press that started editing never reaches the tool's
            // release (editing takes the pointer), so start it afresh.
            self.tool = tools::for_toolbar(self.tool_kind);
            if self.tool_kind != ToolKind::Move {
                cx.emit(CanvasEvent::ToolFinished);
                self.tool_kind = ToolKind::Move;
                self.tool = tools::for_toolbar(ToolKind::Move);
            }
        }
        if let Some(target) = requests.comment {
            self.pending_comment = Some(target);
        }
        if requests.finished {
            self.tool_kind = ToolKind::Move;
            self.tool = tools::for_toolbar(ToolKind::Move);
            cx.emit(CanvasEvent::ToolFinished);
        }
        cx.notify();
    }

    /// Opens the layer context menu for a right-click at `pointer`: on a
    /// selected layer it acts on the selection; on another layer it selects
    /// that layer first. Empty canvas, text being edited and vector edit
    /// mode open no menu.
    fn open_context_menu(
        &mut self,
        pointer: &Pointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() || self.vector.is_some() || self.is_busy() {
            return;
        }
        let projection = self.projection();
        let tolerance = projection.page_length(metrics::SPACE_1);
        let editor = self.session.read(cx).editor();
        let selection = editor
            .actor(editor.you())
            .map(|you| you.selection.clone())
            .unwrap_or_default();
        let picker = Picker::new(editor.document(), projection.page(), &selection, tolerance);
        if picker.selected_at(pointer.page).is_none() {
            let Some(layer) = picker.click(pointer.page) else {
                return;
            };
            self.session.update(cx, |session, cx| {
                let _ = session.run(
                    SelectionSet {
                        layers: vec![layer],
                    },
                    cx,
                );
            });
        }
        let catalog = crate::commands::catalog(self.session.read(cx).editor(), cx);
        let menu = super::layer_menu::build(catalog, window, cx);
        self.menu.open(
            menu,
            Some(pointer.position),
            window,
            cx,
            |canvas: &mut CanvasView| &mut canvas.menu,
        );
    }

    /// The pointer at a window position, shifted while a frame is dragged
    /// by its title.
    fn pointer_at(
        &self,
        position: ScreenPoint<Pixels>,
        modifiers: Modifiers,
        clicks: usize,
    ) -> Pointer {
        let projection = self.projection();
        let page = projection.to_page(position) + self.title_offset.unwrap_or_default();
        Pointer {
            position: projection.to_window(page),
            page,
            modifiers,
            clicks,
        }
    }

    /// In pick mode, a left click hands the layer under it to whoever asked
    /// (a click on nothing does nothing) and leaves the keyboard where the
    /// message is being written. Returns whether pick mode took the press.
    fn pick_press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let session = self.session.read(cx);
        if session.picking_for().is_none() || event.button != MouseButton::Left || self.space_held {
            return false;
        }
        window.prevent_default();
        let projection = self.projection();
        let pointer = self.pointer_at(event.position, event.modifiers, event.click_count);
        let editor = session.editor();
        let picker = Picker::new(
            editor.document(),
            projection.page(),
            &[],
            projection.page_length(metrics::SPACE_1),
        );
        let layer = self.titles.at(event.position).or_else(|| {
            if event.modifiers.secondary(cx) {
                picker.deepest(pointer.page)
            } else {
                picker.click(pointer.page)
            }
        });
        if let Some(layer) = layer {
            self.session
                .update(cx, |session, cx| session.pick(layer, cx));
        }
        true
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.pick_press(event, window, cx) {
            return;
        }
        window.focus(&self.focus_handle, cx);
        self.close_comment(cx);
        self.title_offset = None;
        let mut pointer = self.pointer_at(event.position, event.modifiers, event.click_count);
        self.pointer = Some(pointer);
        if event.button == MouseButton::Middle || (self.space_held && self.editing.is_none()) {
            let mut hand = HandTool::default();
            self.with_tool(cx, |_, tcx| hand.press(&pointer, tcx));
            self.hand = Some(hand);
            return;
        }
        if event.button == MouseButton::Right {
            self.open_context_menu(&pointer, window, cx);
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        if self.eyedropper.is_some() {
            self.with_tool(cx, |canvas, tcx| canvas.active_tool().press(&pointer, tcx));
            return;
        }
        if self.prototype_mode
            && self.editing.is_none()
            && self.prototype_press(&pointer, window, cx)
        {
            return;
        }
        if let Some(mut gradient) = self.grab_gradient(event.position, cx) {
            self.with_tool(cx, |_, tcx| gradient.press(&pointer, tcx));
            self.gradient = Some(gradient);
            return;
        }
        if let Some(mut ramp) = self.grab_blur_ramp(event.position, cx) {
            self.with_tool(cx, |_, tcx| ramp.press(&pointer, tcx));
            self.blur_ramp = Some(ramp);
            return;
        }
        if let Some(mut guide) = self.grab_guide(event.position, cx) {
            self.with_tool(cx, |_, tcx| guide.press(&pointer, tcx));
            self.guide = Some(guide);
            return;
        }
        if self.editing.is_none()
            && self.tool_kind == ToolKind::Move
            && let Some(frame) = self.titles.at(event.position)
        {
            if event.click_count >= 2 {
                self.rename_frame(frame, window, cx);
                return;
            }
            // A press on a title grabs the frame as if pressed inside it.
            self.session.update(cx, |session, cx| {
                let _ = session.run(
                    SelectionSet {
                        layers: vec![frame],
                    },
                    cx,
                );
            });
            // The drag then runs as if it had started at the frame's center,
            // clear of its handles and knobs: every pointer until release is
            // shifted by the same distance, so the frame follows without a
            // jump.
            let bounds = self
                .session
                .read(cx)
                .editor()
                .document()
                .world_bounds(frame);
            self.title_offset = Some(bounds.center() - pointer.page);
            pointer = self.pointer_at(event.position, event.modifiers, 1);
        }
        self.with_tool(cx, |canvas, tcx| canvas.active_tool().press(&pointer, tcx));
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let clicks = self.pointer.map_or(1, |pointer| pointer.clicks);
        self.pointer = Some(self.pointer_at(event.position, event.modifiers, clicks));
        self.schedule_flush(window, cx);
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let pointer = self.pointer_at(event.position, event.modifiers, event.click_count);
        self.title_offset = None;
        self.pointer = Some(pointer);
        if let Some(mut hand) = self.hand.take() {
            self.with_tool(cx, |_, tcx| {
                hand.moved(&pointer, tcx);
                hand.release(&pointer, tcx);
            });
            return;
        }
        if let Some(mut gradient) = self.gradient.take() {
            self.with_tool(cx, |_, tcx| {
                gradient.moved(&pointer, tcx);
                gradient.release(&pointer, tcx);
            });
            return;
        }
        if let Some(mut ramp) = self.blur_ramp.take() {
            self.with_tool(cx, |_, tcx| {
                ramp.moved(&pointer, tcx);
                ramp.release(&pointer, tcx);
            });
            return;
        }
        if let Some(mut connect) = self.connect.take() {
            self.with_tool(cx, |_, tcx| connect.release(&pointer, tcx));
            cx.notify();
            return;
        }
        if let Some(mut guide) = self.guide.take() {
            self.with_tool(cx, |_, tcx| {
                guide.moved(&pointer, tcx);
                guide.release(&pointer, tcx);
            });
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        self.with_tool(cx, |canvas, tcx| {
            let tool = canvas.active_tool();
            tool.moved(&pointer, tcx);
            tool.release(&pointer, tcx);
        });
    }

    fn scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let view = self.current_view();
        let view = if event.modifiers.platform || event.modifiers.control {
            let anchor = event.position - self.region.origin;
            let zoom = view.zoom * (f64::from(delta.y) * SCROLL_ZOOM_RATE).exp();
            view.zoomed_at(zoom, anchor, self.region.size)
        } else {
            view.panned(delta)
        };
        self.set_view_now(view, window, cx);
        if let Some(pointer) = &mut self.pointer {
            pointer.page = Projection::new(self.page, view, self.region, self.scale_factor)
                .to_page(pointer.position);
        }
    }

    fn pinch(&mut self, event: &PinchEvent, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = event.position - self.region.origin;
        let view = self.current_view();
        let view = view.zoomed_at(
            view.zoom * f64::from(1. + event.delta),
            anchor,
            self.region.size,
        );
        self.set_view_now(view, window, cx);
    }

    fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pointer) = &mut self.pointer
            && pointer.modifiers != event.modifiers
        {
            pointer.modifiers = event.modifiers;
            self.schedule_flush(window, cx);
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            let keystroke = event.keystroke.clone();
            let mut handled = false;
            self.with_tool(cx, |canvas, tcx| {
                handled = canvas.active_tool().key(&keystroke, tcx);
            });
            if handled {
                cx.stop_propagation();
            }
            return;
        }
        // Keys typed into a field the canvas holds (a comment's reply, a
        // layer's name) are text, not the canvas's own keys.
        if !self.focus_handle.is_focused(window) {
            return;
        }
        if event.keystroke.key == "\\" && event.keystroke.modifiers == Modifiers::default() {
            if !event.is_held {
                self.compare_run(None, true, cx);
            }
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "escape" && self.end_compare(cx) {
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "escape" && self.session.read(cx).picking_for().is_some() {
            self.session
                .update(cx, |session, cx| session.stop_picking(cx));
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "space" && !event.is_held {
            self.space_held = true;
            cx.notify();
        }
        let plain = event.keystroke.modifiers == Modifiers::default();
        let shift_only = event.keystroke.modifiers
            == Modifiers {
                shift: true,
                ..Modifiers::default()
            };
        if event.keystroke.key == "e" && shift_only && !event.is_held && !self.is_busy() {
            self.set_prototype_mode(!self.prototype_mode, cx);
            cx.emit(PrototypeEvent::ModeChanged(self.prototype_mode));
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "i" && plain && !event.is_held && !self.is_busy() {
            self.start_picking(Eyedropper::for_selection(), cx);
            cx.stop_propagation();
        }
    }

    /// Picks a color from the canvas with the eyedropper: a loupe follows the
    /// pointer until a click picks the color under it, which `picked`
    /// receives; Esc (or another pick) cancels and `picked` receives `None`.
    /// The canvas takes focus so Esc reaches it.
    pub fn pick_color(
        &mut self,
        picked: impl FnOnce(Option<misketch_core::Color>, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.start_picking(Eyedropper::for_callback(Box::new(picked)), cx);
    }

    /// After an edit, once edits pause for [`ANNOTATION_RESCAN_DELAY`],
    /// looks for annotations anywhere on the page (between edits, only the
    /// layers known to carry notes are followed).
    /// Fades in the layers an agent just created on the page you look at
    /// (DESIGN.md §9).
    fn fade_in(&mut self, layers: &[NodeId], cx: &mut Context<Self>) {
        let duration = Theme::of(cx).duration(motion::DURATION_2);
        let document = self.session.read(cx).editor().document();
        let on_page = layers
            .iter()
            .copied()
            .filter(|layer| document.page_of(*layer) == Some(self.page));
        if let Some(area) = document.render_bounds_of(on_page) {
            let projection = self.projection();
            self.tiles.fade_in(area, &projection, duration);
            cx.notify();
        }
    }

    /// The new pixels of each fading area, at its opacity.
    fn fading_pixels(&self, cx: &Context<Self>) -> impl Iterator<Item = gpui::Div> + use<> {
        let view = cx.entity();
        self.tiles.fades().into_iter().map(move |(fade, opacity)| {
            let view = view.clone();
            div().absolute().size_full().opacity(opacity).child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| view.read(cx).tiles.paint_fade(fade, window),
                )
                .size_full(),
            )
        })
    }

    /// *Jump to Claude* (DESIGN.md §8, *Canvas overlays*): while a working
    /// agent's cursor is outside your view, a control inside the canvas edge
    /// nearest to it, pointing there. Pressing it centers your view on the
    /// cursor.
    fn jump_to_claude(
        &self,
        projection: &Projection,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let editor = self.session.read(cx).editor();
        let (actor, cursor) = self.presence.away(editor, projection.visible_page())?;
        let tooltip = match self.agent.read(cx).title_of(actor) {
            Some(title) => format!("Jump to Claude: {title}"),
            None => "Jump to Claude".to_owned(),
        };
        let region = projection.region();
        let at = projection.to_window(cursor) - region.origin;
        let width = region.size.width - self.covered_right;
        let height = region.size.height;
        let inset = metrics::SPACE_2;
        // Clear of the toolbar, which floats at the bottom center.
        let bottom = metrics::SPACE_4 + metrics::TOOLBAR_HEIGHT + inset;
        // Room the box takes along the edge it sits on.
        let along = |at: Pixels, length: Pixels, size: Pixels, end: Pixels| {
            (at - size / 2.).max(inset).min(length - size - end)
        };
        let x = along(at.x, width, metrics::JUMP_WIDTH, inset);
        let y = along(at.y, height, metrics::CONTROL_HEIGHT, bottom);
        let overshoot = [
            (Edge::Left, -at.x),
            (Edge::Right, at.x - width),
            (Edge::Top, -at.y),
            (Edge::Bottom, at.y - height),
        ];
        let edge = overshoot
            .into_iter()
            .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            .map_or(Edge::Right, |(edge, _)| edge);
        let toward = (f32::from(at.y) - f32::from(height) / 2.)
            .atan2(f32::from(at.x) - f32::from(width) / 2.);
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let control = div()
            .id("jump-to-claude")
            .absolute()
            .map(|this| match edge {
                Edge::Left => this.left(inset).top(y),
                Edge::Right => this.right(self.covered_right + inset).top(y),
                Edge::Top => this.top(inset).left(x),
                Edge::Bottom => this.bottom(bottom).left(x),
            })
            .floating(theme)
            .rounded(radius::R2)
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .h(metrics::CONTROL_HEIGHT)
            .px(metrics::SPACE_2)
            .cursor_pointer()
            .hover(|style| style.bg(colors.surface_hover))
            .occlude()
            .tooltip(Tooltip::builder(tooltip, None))
            .tooltip_show_delay(motion::TOOLTIP_DELAY)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                let run =
                    RunCommand::with_arguments("view.set", json!({ "x": cursor.x, "y": cursor.y }));
                window.dispatch_action(Box::new(run), cx);
            })
            .child(
                div()
                    .flex_none()
                    .size(metrics::AGENT_MARKER)
                    .bg(PresenceColor::Agent.fill()),
            )
            .child(
                div()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text)
                    .child("Claude"),
            )
            .child(
                Icon::ArrowRight
                    .element()
                    .rotated(toward)
                    .text_color(colors.text),
            );
        Some(control)
    }

    fn rescan_annotations_soon(&mut self, cx: &mut Context<Self>) {
        self.annotation_rescan = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(ANNOTATION_RESCAN_DELAY)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.annotations.rescan();
                cx.notify();
            });
        }));
    }

    /// Shows or hides the prototype on the canvas: connection noodles, the
    /// connection handle of your selected layer and flow starting points.
    /// The inspector's Design / Prototype switch calls it; shift-E toggles
    /// it on the canvas and announces [`PrototypeEvent::ModeChanged`].
    pub fn set_prototype_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.prototype_mode == on {
            return;
        }
        self.prototype_mode = on;
        if !on {
            self.connect = None;
            self.select_connection(None, cx);
        }
        cx.notify();
    }

    /// Selects a connection on the canvas (or none), announcing it.
    fn select_connection(&mut self, connection: Option<ConnectionRef>, cx: &mut Context<Self>) {
        if self.selected_connection != connection {
            self.selected_connection = connection;
            cx.emit(PrototypeEvent::ConnectionSelected(connection));
            cx.notify();
        }
    }

    /// Your single selected layer (it shows the connection handle and blur
    /// ramp).
    fn single_selected_layer(&self, cx: &App) -> Option<NodeId> {
        let editor = self.session.read(cx).editor();
        match editor.actor(editor.you())?.selection.as_slice() {
            [single] => Some(*single),
            _ => None,
        }
    }

    /// Handles a press that only means something in prototype mode: on a
    /// flow's tag (play presents it, a double-click renames it, a click
    /// selects its frame), on the connection handle (drags a connection) or
    /// on a noodle (selects the connection). Returns whether it did.
    fn prototype_press(
        &mut self,
        pointer: &Pointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.prototype.flow_at(pointer.position) {
            Some(FlowPress::Play(start)) => {
                cx.emit(PrototypeEvent::PresentFlow(start));
                return true;
            }
            Some(FlowPress::Name(start)) => {
                if pointer.clicks >= 2 {
                    self.rename_flow(start, window, cx);
                } else {
                    self.session.update(cx, |session, cx| {
                        let _ = session.run(
                            SelectionSet {
                                layers: vec![start],
                            },
                            cx,
                        );
                    });
                }
                return true;
            }
            None => {}
        }
        let projection = self.projection();
        let on_handle = self.single_selected_layer(cx).filter(|source| {
            let document = self.session.read(cx).editor().document();
            prototype::is_on_handle(document, *source, &projection, pointer.position)
        });
        if let Some(source) = on_handle {
            let mut connect = ConnectTool::new(source);
            self.with_tool(cx, |_, tcx| connect.press(pointer, tcx));
            self.connect = Some(connect);
            cx.notify();
            return true;
        }
        let connection = self.prototype.connection_at(&projection, pointer.position);
        self.select_connection(connection, cx);
        connection.is_some()
    }

    fn start_picking(&mut self, eyedropper: Eyedropper, cx: &mut Context<Self>) {
        if let Some(mut previous) = self.eyedropper.take() {
            self.with_tool(cx, |_, tcx| {
                previous.cancel(tcx);
            });
        }
        self.eyedropper = Some(eyedropper);
        if let Some(pointer) = self.pointer {
            self.with_tool(cx, |canvas, tcx| canvas.active_tool().moved(&pointer, tcx));
        }
        cx.notify();
    }

    fn key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "\\" && self.compare.as_ref().is_some_and(|compare| compare.held)
        {
            self.end_compare(cx);
        }
        if event.keystroke.key == "space" {
            self.space_held = false;
            cx.notify();
        }
    }

    /// Commands bound to keys reach the canvas before the workspace runs
    /// them: the canvas takes the ones that mean something else here.
    fn command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        let id = action.id.as_ref();
        // Esc ends a comparison before it clears the selection.
        if id == "selection.clear" && self.end_compare(cx) {
            return;
        }
        if self.editing.is_some() {
            let key = match id {
                "clipboard.copy" => Some("c"),
                "clipboard.cut" => Some("x"),
                "clipboard.paste" => Some("v"),
                "selection.all" => Some("a"),
                _ => None,
            };
            if let Some(key) = key {
                let keystroke = Keystroke {
                    modifiers: Modifiers::secondary_key(cx),
                    key: key.into(),
                    key_char: None,
                };
                self.with_tool(cx, |canvas, tcx| {
                    canvas.active_tool().key(&keystroke, tcx);
                });
                return;
            } // Tab and shift-Tab select siblings on the canvas; in text they
            // nest list items.
            match id {
                "selection.next" => return self.tab(Modifiers::default(), cx),
                "selection.previous" => {
                    let shift = Modifiers {
                        shift: true,
                        ..Modifiers::default()
                    };
                    return self.tab(shift, cx);
                }
                _ => {}
            }
        }
        // In vector edit mode, the move, pen and paint bucket tools are the
        // mode's own.
        if let Some(vector) = &mut self.vector {
            let tool = match id {
                "tool.move" => Some(tools::EditTool::Move),
                "tool.pen" => Some(tools::EditTool::Pen),
                "tool.paint_bucket" => Some(tools::EditTool::PaintBucket),
                _ => None,
            };
            if let Some(tool) = tool {
                vector.set_tool(tool);
                cx.notify();
                return;
            }
        }
        // The paint bucket only works in vector edit mode.
        if id == "tool.paint_bucket" {
            return;
        }
        // Keys bound to commands that mean something else to the tool in
        // use (enter finishes a pen path, delete removes vector points).
        let key = match id {
            "selection.children" => Some("enter"),
            "layer.delete" => Some("backspace"),
            _ => None,
        };
        if let Some(key) = key {
            let keystroke = Keystroke {
                modifiers: Modifiers::default(),
                key: key.into(),
                key_char: None,
            };
            let mut handled = false;
            self.with_tool(cx, |canvas, tcx| {
                handled = canvas.active_tool().key(&keystroke, tcx);
            });
            if handled {
                return;
            }
        }
        if id == "clipboard.paste"
            && let Some(item) = cx.read_from_clipboard()
        {
            let at = self.pointer_on_canvas();
            if import::paste(&self.session.clone(), &item, at, cx) {
                return;
            }
        }
        if let Some(connection) = self.selected_connection {
            match id {
                "layer.delete" => {
                    self.session.update(cx, |session, cx| {
                        let _ = session.run(
                            InteractionRemove {
                                layers: Targets::layers([connection.source]),
                                index: Some(connection.index),
                            },
                            cx,
                        );
                    });
                    self.select_connection(None, cx);
                    return;
                }
                "selection.clear" => {
                    self.select_connection(None, cx);
                    return;
                }
                _ => {}
            }
        }
        match id {
            "selection.clear" | "view.stop_following" => {
                let mut cancelled = false;
                self.with_tool(cx, |canvas, tcx| {
                    cancelled = canvas.active_tool().cancel(tcx)
                });
                if cancelled {
                    return;
                }
                if self.following {
                    self.follow(None, cx);
                    return;
                }
                if self.step_out(cx) {
                    return;
                }
                cx.propagate();
            }
            "selection.children" => {
                let text = {
                    let editor = self.session.read(cx).editor();
                    let selection = editor
                        .actor(editor.you())
                        .map(|actor| actor.selection.clone());
                    match selection.as_deref() {
                        Some([single]) if tools::is_text(editor.document(), *single) => {
                            Some(*single)
                        }
                        _ => None,
                    }
                };
                match text {
                    Some(layer) => self.carry_out(
                        Requests {
                            edit_text: Some(layer),
                            ..Requests::default()
                        },
                        cx,
                    ),
                    None => {
                        self.session.update(cx, |session, cx| {
                            let _ = session.run(SelectionChildren::default(), cx);
                        });
                    }
                }
            }
            _ => {
                let _ = window;
                cx.propagate();
            }
        }
    }

    /// Tab (with `modifiers`) while editing text goes to the text, which
    /// nests list items or types a tab, instead of moving focus or the
    /// selection. Otherwise it passes on.
    fn tab(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        if self.editing.is_none() {
            cx.propagate();
            return;
        }
        let keystroke = Keystroke {
            modifiers,
            key: "tab".into(),
            key_char: None,
        };
        self.with_tool(cx, |canvas, tcx| {
            canvas.active_tool().key(&keystroke, tcx);
        });
    }

    /// Esc with a nested selection selects its parent. Returns whether it
    /// did.
    fn step_out(&mut self, cx: &mut Context<Self>) -> bool {
        let nested = {
            let editor = self.session.read(cx).editor();
            let document = editor.document();
            editor.actor(editor.you()).is_some_and(|actor| {
                actor
                    .selection
                    .first()
                    .and_then(|first| document.parent(*first))
                    .is_some_and(|parent| parent != actor.page)
            })
        };
        if nested {
            self.session.update(cx, |session, cx| {
                let _ = session.run(SelectionParent::default(), cx);
            });
        }
        nested
    }

    /// Renames a frame in place: a field replaces its title until enter
    /// or a click elsewhere commits (`layer.rename`) or esc cancels.
    fn rename_frame(&mut self, frame: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .session
            .read(cx)
            .editor()
            .document()
            .node(frame)
            .map(|node| node.name.clone())
            .unwrap_or_default();
        self.start_renaming(RenameTarget::Frame(frame), name, window, cx);
    }

    /// Renames the flow starting at `start` in place over its tag
    /// (`flow.rename`).
    fn rename_flow(&mut self, start: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .session
            .read(cx)
            .editor()
            .document()
            .node(self.page)
            .and_then(|page| {
                page.prototype
                    .flows
                    .iter()
                    .find(|flow| flow.start == start)
                    .map(|flow| flow.name.clone())
            })
            .unwrap_or_default();
        self.start_renaming(RenameTarget::Flow(start), name, window, cx);
    }

    /// Puts a field over a frame's title or a flow's tag; enter or a click
    /// elsewhere commits, esc cancels.
    fn start_renaming(
        &mut self,
        target: RenameTarget,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text(name, cx);
            input.select_all_on_focus();
            input
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            let commit = match event {
                TextInputEvent::Submitted | TextInputEvent::Blurred => true,
                TextInputEvent::Cancelled => false,
                TextInputEvent::Changed => return,
            };
            let Some(renaming) = this.renaming.take() else {
                return;
            };
            let name = input.read(cx).text().trim().to_string();
            if commit && !name.is_empty() {
                this.session.update(cx, |session, cx| {
                    let _ = match renaming.target {
                        RenameTarget::Frame(frame) => session.run(
                            LayerRename {
                                layers: Targets::layers([frame]),
                                name,
                                find: None,
                            },
                            cx,
                        ),
                        RenameTarget::Flow(start) => session.run(FlowRename { start, name }, cx),
                    };
                });
            }
            window.focus(&this.focus_handle, cx);
            cx.notify();
        });
        // The field exists once it is drawn; focus it then.
        let field = input.clone();
        window.on_next_frame(move |window, cx| {
            window.focus(&field.focus_handle(cx), cx);
            field.update(cx, |field, cx| field.select_all_text(cx));
        });
        self.renaming = Some(Renaming {
            target,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Paints pixels, grid, titles and overlay, and registers input
    /// listeners. Runs once per frame.
    fn paint_canvas(
        &mut self,
        bounds: Bounds<Pixels>,
        hitbox: Hitbox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stopwatch = Stopwatch::start();
        let started = stopwatch.started;
        let scale_factor = window.scale_factor();
        if bounds != self.region || scale_factor != self.scale_factor {
            self.region = bounds;
            self.scale_factor = scale_factor;
            self.view_dirty = true;
            self.schedule_flush(window, cx);
        }
        if let Some(motion) = self.motion {
            if motion.is_finished() {
                self.motion = None;
            } else {
                window.request_animation_frame();
            }
        }
        if self.presence.is_moving() || !self.tiles.fades().is_empty() {
            window.request_animation_frame();
        }
        // Modifier changes do not always reach a listener (the canvas may
        // not be on the focus path), so the frame checks them too: alt shows
        // distances, shift constrains a drag.
        let modifiers = window.modifiers();
        if let Some(pointer) = &mut self.pointer
            && pointer.modifiers != modifiers
        {
            pointer.modifiers = modifiers;
            self.schedule_flush(window, cx);
        }
        let projection = self.projection();
        self.stats.step("before", started.elapsed());
        let frame = self.session.update(cx, |session, _| {
            session.frame(&projection.render_viewport())
        });
        self.stats.step("frame", started.elapsed());
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            let options = self.view_options(cx);
            if options.outlines {
                let document = self.session.read(cx).editor().document();
                crate::canvas::outlines::paint(document, &projection, window, cx);
            } else {
                let uploads = self.tiles.paint(&frame, &projection, window);
                if let Some(elapsed) = uploads {
                    self.session
                        .update(cx, |session, _| session.uploads_took(elapsed));
                }
            }
            self.stats.step("tiles", started.elapsed());
            let rule = Theme::of(cx).colors().rule;
            if options.pixel_grid {
                self.grid.paint(&projection, rule, window);
            }
            let session = self.session.read(cx);
            let editor = session.editor();
            let document = editor.document().clone();
            let mut overlay = self.overlay(&projection, started, cx);
            self.stats.step("overlay", started.elapsed());
            if self.prototype_mode {
                let selection = editor
                    .actor(editor.you())
                    .map(|you| you.selection.clone())
                    .unwrap_or_default();
                let noodles = self.prototype.noodles(
                    &document,
                    self.page,
                    &selection,
                    self.selected_connection,
                );
                overlay.noodles.splice(0..0, noodles);
            }
            // Other actors' name tags sit where a selected frame's title is;
            // the tag names the same thing, so the title steps aside.
            let mut untitled = self
                .presence
                .tagged_layers(self.session.read(cx).editor(), self.page);
            untitled.extend(
                self.renaming
                    .as_ref()
                    .and_then(|renaming| match renaming.target {
                        RenameTarget::Frame(frame) => Some(frame),
                        RenameTarget::Flow(_) => None,
                    }),
            );
            self.titles
                .paint(&document, &projection, &untitled, window, cx);
            if self.prototype_mode {
                self.prototype
                    .paint_flows(&document, &projection, window, cx);
            }
            self.stats.step("titles", started.elapsed());
            if options.layout_grids {
                rulers::paint_layout_grids(&document, &projection, self.titles.frames(), window);
            }
            if options.rulers {
                let dragged = self.guide.as_ref().and_then(GuideTool::dragged);
                rulers::paint_guides(&document, &projection, dragged, window, cx);
            }
            overlay.paint(&projection, window, cx);
            self.stats.step("marks", started.elapsed());
            if options.rulers {
                let marked = {
                    let editor = self.session.read(cx).editor();
                    editor
                        .actor(editor.you())
                        .and_then(|you| editor.document().bounds_of(you.selection.iter().copied()))
                };
                rulers::paint_rulers(&projection, marked, window, cx);
            }
        });

        let cursor = if self.hand.is_some() || (self.space_held && self.editing.is_none()) {
            if self.hand.as_ref().is_some_and(|hand| hand.is_busy()) {
                gpui::CursorStyle::ClosedHand
            } else {
                gpui::CursorStyle::OpenHand
            }
        } else if self.session.read(cx).picking_for().is_some() {
            gpui::CursorStyle::Crosshair
        } else {
            let editor = self.session.read(cx).editor();
            let view = ToolView {
                editor,
                projection: &projection,
                pointer: self.pointer,
            };
            let over_guide = self.tool_kind == ToolKind::Move
                && self.editing.is_none()
                && self.vector.is_none()
                && self.guide.is_none()
                && self.view_options(cx).rulers;
            let guide = over_guide
                .then_some(self.pointer)
                .flatten()
                .and_then(|pointer| {
                    rulers::guide_at(editor.document(), &projection, pointer.position)
                });
            match guide {
                Some(guide) => tools::guide_cursor(guide.axis),
                None => self.current_tool().cursor(&view),
            }
        };
        window.set_cursor_style(cursor, &hitbox);
        if self.editing.is_some() {
            window.handle_input(
                &self.focus_handle,
                ElementInputHandler::new(bounds, cx.entity()),
                cx,
            );
        }
        self.listen(hitbox, window, cx);
        self.stats.record(stopwatch.elapsed(), self.tiles.len());
    }

    fn overlay(&mut self, projection: &Projection, started: Instant, cx: &App) -> Overlay {
        let editor = self.session.read(cx).editor();
        let document = editor.document();
        let view = ToolView {
            editor,
            projection,
            pointer: self
                .pointer
                .filter(|pointer| self.region.contains(&pointer.position)),
        };
        let selection = view.selection();
        let mut overlay = Overlay {
            selection: SelectionBox::of(document, selection),
            members: if selection.len() > 1 {
                selection
                    .iter()
                    .filter_map(|layer| SelectionBox::of(document, &[*layer]))
                    .map(|bounds| bounds.corners())
                    .collect()
            } else {
                Vec::new()
            },
            ..Overlay::default()
        };
        overlay.hover.extend(
            self.list_hover
                .iter()
                .filter_map(|layer| SelectionBox::of(document, &[*layer]))
                .map(|bounds| bounds.corners()),
        );
        if self.prototype_mode
            && self.connect.is_none()
            && let [layer] = selection
        {
            let bounds = document.world_bounds(*layer);
            overlay.connection_handle = Some(misketch_core::geometry::Point::new(
                bounds.x1,
                bounds.center().y,
            ));
        }
        self.stats.step("selection", started.elapsed());
        self.current_tool().overlay(&mut overlay, &view);
        self.stats.step("tool marks", started.elapsed());
        if self.eyedropper.is_some()
            && let Some(pointer) = view.pointer
        {
            overlay.loupe = Some(Loupe {
                at: pointer.page,
                pixels: self.tiles.pixels_around(
                    pointer.position,
                    projection,
                    metrics::LOUPE_CELLS,
                    tools::canvas_color(cx),
                ),
            });
        }
        if overlay.vector.is_none()
            && let Some(paint) = self.edited_paint
        {
            overlay.vector = tools::gradient::marks(document, paint);
        }
        if overlay.vector.is_none()
            && let Some(layer) = self.ramp_layer(cx)
        {
            overlay.vector = tools::blur_ramp::marks(document, layer);
        }
        overlay
    }

    /// Registers this frame's input listeners. Moves and releases are heard
    /// anywhere in the window while a gesture is in progress, so a drag
    /// that leaves the canvas still ends.
    fn listen(&mut self, hitbox: Hitbox, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity().downgrade();
        let down_hitbox = hitbox.clone();
        let target = entity.clone();
        // While picking a color, presses over the canvas pick even under a
        // popover's backdrop (the color picker that asked stays open): they
        // are taken in the capture phase, before the backdrop sees them.
        let picking = self.eyedropper.is_some();
        let region = self.region;
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            let picks = picking
                && phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && region.contains(&event.position);
            if picks {
                cx.stop_propagation();
                let _ = target.update(cx, |this, cx| this.mouse_down(event, window, cx));
            } else if phase == DispatchPhase::Bubble && down_hitbox.is_hovered(window) {
                let _ = target.update(cx, |this, cx| this.mouse_down(event, window, cx));
            }
        });
        let move_hitbox = hitbox.clone();
        let target = entity.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let hovered =
                move_hitbox.is_hovered(window) || (picking && region.contains(&event.position));
            let _ = target.update(cx, |this, cx| {
                if hovered || this.is_busy() {
                    this.mouse_move(event, window, cx);
                } else if this.pointer.take().is_some() {
                    cx.notify();
                }
            });
        });
        let target = entity.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let _ = target.update(cx, |this, cx| {
                    if this.is_busy() {
                        this.mouse_up(event, window, cx);
                    }
                });
            }
        });
        let scroll_hitbox = hitbox.clone();
        let target = entity.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && scroll_hitbox.should_handle_scroll(window) {
                let _ = target.update(cx, |this, cx| this.scroll(event, window, cx));
            }
        });
        let target = entity.clone();
        window.on_mouse_event(move |event: &PinchEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                let _ = target.update(cx, |this, cx| this.pinch(event, window, cx));
            }
        });
        window.on_modifiers_changed(move |event, window, cx| {
            let _ = entity.update(cx, |this, cx| this.modifiers_changed(event, window, cx));
        });
    }

    fn is_busy(&self) -> bool {
        self.hand.is_some()
            || self.connect.is_some()
            || self.guide.is_some()
            || self.gradient.is_some()
            || self.blur_ramp.is_some()
            || self.current_tool().is_busy()
    }
}

impl Render for CanvasView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(target) = self.pending_comment.take() {
            self.open_comment(target, window, cx);
        }
        let selection = self.text_selection(cx);
        if selection != self.text_selection {
            self.text_selection = selection;
            cx.emit(TextSelectionChanged(selection));
        }
        let colors = *Theme::of(cx).colors();
        let entity = cx.entity();
        let comment_composer = self.update_comment(cx);
        let projection = self.projection();
        let annotation_entries = {
            let session = self.session.clone();
            self.annotations.entries(&session, self.page, cx).to_vec()
        };
        let editor = self.session.read(cx).editor();
        let agent = self.agent.read(cx);
        let presence = self.presence.elements(
            editor,
            &projection,
            &|actor| agent.activity_of(actor),
            &|actor| agent.tag_title(actor),
        );
        let jump = self.jump_to_claude(&projection, cx);
        let weak = cx.entity().downgrade();
        let comment_pins = comments::pins(
            editor,
            &projection,
            Rc::new(move |id, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.pending_comment = Some(CommentTarget::Thread(id));
                    cx.notify();
                });
            }),
        );
        let annotation_pins = {
            let click = cx.entity().downgrade();
            let hover = cx.entity().downgrade();
            annotations::pins(
                &annotation_entries,
                &projection,
                self.hovered_pin.or(self.open_pin),
                Rc::new(move |pin, _, _, cx| {
                    let _ = click.update(cx, |this, cx| {
                        this.open_pin = (this.open_pin != Some(pin)).then_some(pin);
                        cx.notify();
                    });
                }),
                Rc::new(move |pin, entered, _, cx| {
                    let _ = hover.update(cx, |this, cx| {
                        if entered {
                            this.hovered_pin = Some(pin);
                        } else if this.hovered_pin == Some(pin) {
                            this.hovered_pin = None;
                        }
                        cx.notify();
                    });
                }),
                cx,
            )
        };
        let comment_popover = comment_composer.and_then(|composer| {
            let parts = self.popover_parts(composer, cx)?;
            comments::popover(editor, &projection, parts, cx)
        });
        let following = editor.actor(editor.you()).and_then(|you| {
            let leader = editor.actor(you.following?)?;
            Some(crate::actor::Actor::from_editor(leader))
        });
        let _ = window;
        div()
            .id("canvas")
            .role(Role::Canvas)
            .aria_label("Canvas")
            .key_context("Canvas")
            .when(self.editing.is_some(), |this| {
                this.key_context(text_input::KEY_CONTEXT)
            })
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(colors.canvas)
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_action(cx.listener(Self::command))
            .on_action(cx.listener(|this, _: &crate::app::FocusNext, _, cx| {
                this.tab(Modifiers::default(), cx)
            }))
            .on_action(cx.listener(|this, _: &crate::app::FocusPrevious, _, cx| {
                this.tab(
                    Modifiers {
                        shift: true,
                        ..Modifiers::default()
                    },
                    cx,
                )
            }))
            .on_drop(cx.listener(|this, dragged: &DraggedComponent, window, cx| {
                let at = this.projection().to_page(window.mouse_position());
                this.place_component(dragged, at, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let at = this.projection().to_page(window.mouse_position());
                import::drop_files(&this.session.clone(), paths.paths(), Some(at), cx);
            }))
            .child(
                canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                    move |bounds, hitbox, window, cx| {
                        entity.update(cx, |view, cx| view.paint_canvas(bounds, hitbox, window, cx))
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(self.fading_pixels(cx))
            .children(presence)
            .children(self.rename_field(cx))
            .children(comment_pins)
            .children(annotation_pins)
            .children(comment_popover)
            .children(jump)
            .children(self.compare.as_ref().map(|compare| compare.overlay(cx)))
            .children(
                self.menu
                    .render(cx, |canvas: &mut CanvasView| &mut canvas.menu),
            )
            .when_some(following, |this, actor| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border(metrics::FOLLOW_BORDER)
                        .border_color(actor.fill())
                        .child(
                            div().absolute().top_0().left_0().child(
                                crate::actor::NameTag::new(&actor)
                                    .text(format!("following {} · esc to stop", actor.name)),
                            ),
                        ),
                )
            })
    }
}

/// In-place text editing takes typed text through the platform's input
/// handler, so input methods (accents, CJK) compose into the layer. Offsets
/// cross this boundary in UTF-16, as platforms count them.
impl EntityInputHandler for CanvasView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.editing_text(cx)?;
        let range = range_from_utf16(&text, &range_utf16);
        actual.replace(range_to_utf16(&text, &range));
        text.get(range).map(str::to_string)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let text = self.editing_text(cx)?;
        let editing = self.editing.as_ref()?;
        Some(UTF16Selection {
            range: range_to_utf16(&text, &editing.selection()),
            reversed: editing.is_reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = self.editing_text(cx)
            && let Some(editing) = &mut self.editing
        {
            editing.select(range_from_utf16(&text, &range_utf16));
            cx.notify();
        }
    }

    fn marked_text_range(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let text = self.editing_text(cx)?;
        let marked = self.editing.as_ref()?.marked()?;
        Some(range_to_utf16(&text, &marked))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(editing) = &mut self.editing {
            editing.unmark();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.editing_text(cx) else {
            return;
        };
        let range = range_utf16.map(|range| range_from_utf16(&current, &range));
        let Some(mut editing) = self.editing.take() else {
            return;
        };
        self.with_tool(cx, |_, tcx| editing.commit_text(range, text, tcx));
        self.editing.get_or_insert(editing);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        selected_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.editing_text(cx) else {
            return;
        };
        let range = range_utf16.map(|range| range_from_utf16(&current, &range));
        let selected = selected_utf16.map(|range| range_from_utf16(text, &range));
        let Some(mut editing) = self.editing.take() else {
            return;
        };
        self.with_tool(cx, |_, tcx| {
            editing.compose_text(range, text, selected, tcx)
        });
        self.editing.get_or_insert(editing);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let text = self.editing_text(cx)?;
        let range = range_from_utf16(&text, &range_utf16);
        let corners = self
            .editing
            .as_ref()?
            .range_corners(self.session.read(cx).editor().document(), range)?;
        let projection = self.projection();
        let points = corners.map(|corner| projection.to_window(corner));
        let origin = points.iter().fold(points[0], |low, at| {
            gpui::point(low.x.min(at.x), low.y.min(at.y))
        });
        let far = points.iter().fold(points[0], |high, at| {
            gpui::point(high.x.max(at.x), high.y.max(at.y))
        });
        Some(Bounds::from_corners(origin, far))
    }

    fn character_index_for_point(
        &mut self,
        point: ScreenPoint<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let text = self.editing_text(cx)?;
        let page = self.projection().to_page(point);
        let offset = self
            .editing
            .as_ref()?
            .offset_at(self.session.read(cx).editor().document(), page)?;
        Some(range_to_utf16(&text, &(offset..offset)).start)
    }
}

impl CanvasView {
    fn editing_text(&self, cx: &App) -> Option<String> {
        let editing = self.editing.as_ref()?;
        Some(editing.characters(self.session.read(cx).editor().document()))
    }
}

/// A UTF-16 range of `text` as byte offsets.
fn range_from_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let offset = |target: usize| {
        let mut units = 0;
        for (index, character) in text.char_indices() {
            if units >= target {
                return index;
            }
            units += character.len_utf16();
        }
        text.len()
    };
    offset(range.start)..offset(range.end)
}

/// A byte range of `text` in UTF-16 units.
fn range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let units = |end: usize| {
        text.get(..end.min(text.len()))
            .map_or(0, |prefix| prefix.encode_utf16().count())
    };
    units(range.start)..units(range.end)
}

impl CanvasView {
    /// Places an instance of `component` centered on `at` (page
    /// coordinates), inside the frame there, and selects it.
    fn place_component(
        &mut self,
        dragged: &DraggedComponent,
        at: misketch_core::geometry::Point,
        cx: &mut Context<Self>,
    ) {
        let component = dragged.component;
        let (parent, origin) = {
            let editor = self.session.read(cx).editor();
            let document = editor.document();
            // A library's component is not in this file yet: its size comes
            // with the drag.
            let size = dragged.size;
            let page = self.page;
            let target = Picker::new(document, page, &[], 0.0).drop_target(at, &[]);
            let corner = misketch_core::geometry::Point::new(
                (at.x - size.width / 2.0).round(),
                (at.y - size.height / 2.0).round(),
            );
            let parent = (target != page).then_some(target);
            let origin = parent.map_or(corner, |parent| document.page_to_local(parent, corner));
            (parent, origin)
        };
        self.session.update(cx, |session, cx| {
            let _ = session.run(
                InstanceCreate {
                    component,
                    library: dragged.library,
                    parent,
                    index: None,
                    x: Some(origin.x),
                    y: Some(origin.y),
                },
                cx,
            );
        });
    }

    /// The page point under the pointer, if the pointer is over the canvas.
    fn pointer_on_canvas(&self) -> Option<misketch_core::geometry::Point> {
        self.pointer
            .filter(|pointer| self.region.contains(&pointer.position))
            .map(|pointer| pointer.page)
    }

    /// The text selected while editing a text layer in place, if editing.
    pub fn text_selection(&self, cx: &App) -> Option<TextSelection> {
        let editing = self.editing.as_ref()?;
        let text = editing.characters(self.session.read(cx).editor().document());
        let range = editing.selection();
        let characters = |offset: usize| {
            text.get(..offset)
                .map_or(0, |prefix| prefix.chars().count())
        };
        Some(TextSelection {
            layer: editing.layer(),
            start: characters(range.start),
            end: characters(range.end),
        })
    }

    /// Shows the gradient handles of `paint` (a layer and the index of one
    /// of its fills) while its paint popover is open in the inspector, or
    /// hides them with `None`. Fills that are not gradients show nothing.
    pub fn set_edited_paint(&mut self, paint: Option<EditedPaint>, cx: &mut Context<Self>) {
        if self.edited_paint != paint {
            self.edited_paint = paint;
            cx.notify();
        }
    }

    /// The thread of the comment whose popover is open, if it has one.
    fn comment_thread(&self, cx: &App) -> Option<ThreadView> {
        let CommentTarget::Thread(comment) = self.comment.as_ref()?.target else {
            return None;
        };
        let agent = self.agent.read(cx);
        agent.thread(agent.comment_thread(comment)?, cx)
    }

    /// Opens the popover of comment `id` at its pin (*Show comment*). The
    /// view does not move.
    pub fn open_comment_thread(
        &mut self,
        id: CommentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_comment(CommentTarget::Thread(id), window, cx);
    }

    /// The gradient handle a press at `position` grabs, if a gradient's
    /// handles are showing.
    fn grab_gradient(&self, position: ScreenPoint<Pixels>, cx: &App) -> Option<GradientTool> {
        let paint = self.edited_paint?;
        let document = self.session.read(cx).editor().document();
        let handle = tools::gradient::handle_at(document, paint, &self.projection(), position)?;
        Some(GradientTool::new(paint, handle))
    }

    /// The progressive blur ramp end a press at `position` grabs, on your
    /// single selected layer, with the move tool and nothing being edited.
    fn grab_blur_ramp(&self, position: ScreenPoint<Pixels>, cx: &App) -> Option<BlurRampTool> {
        let layer = self.ramp_layer(cx)?;
        let document = self.session.read(cx).editor().document();
        let end = tools::blur_ramp::handle_at(document, layer, &self.projection(), position)?;
        Some(BlurRampTool::new(layer, end))
    }

    /// The layer whose blur ramp shows: your single selection, with the
    /// move tool and nothing being edited.
    fn ramp_layer(&self, cx: &App) -> Option<NodeId> {
        if self.tool_kind != ToolKind::Move || self.editing.is_some() || self.vector.is_some() {
            return None;
        }
        self.single_selected_layer(cx)
    }

    /// Your view options (rulers, grids, pixel grid, …).
    fn view_options(&self, cx: &App) -> misketch_editor::ViewOptions {
        let editor = self.session.read(cx).editor();
        editor
            .actor(editor.you())
            .map(|you| you.view)
            .unwrap_or_default()
    }

    /// The guide a press at `position` grabs: a new one from a ruler, or an
    /// existing one under the pointer with the move tool. Only with rulers
    /// shown.
    fn grab_guide(&self, position: ScreenPoint<Pixels>, cx: &App) -> Option<GuideTool> {
        if !self.view_options(cx).rulers || self.editing.is_some() || self.vector.is_some() {
            return None;
        }
        let projection = self.projection();
        if let Some(axis) = rulers::ruler_at(&projection, position) {
            return Some(GuideTool::new_guide(axis));
        }
        if self.tool_kind != ToolKind::Move {
            return None;
        }
        let document = self.session.read(cx).editor().document();
        rulers::guide_at(document, &projection, position)
            .map(|guide| GuideTool::existing(guide.axis, guide.index))
    }
}

/// The open comment popover.
struct CommentPopover {
    target: CommentTarget,
    composer: Entity<Composer>,
    scroll: ScrollHandle,
    /// How far its thread reached at the last draw, to keep the messages at
    /// the newest.
    seen: (usize, usize),
    _subscription: Subscription,
}

impl CanvasView {
    /// Opens the popover of a draft or a comment, with its composer focused.
    fn open_comment(&mut self, target: CommentTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.close_comment(cx);
        let session = self.session.clone();
        let choice = agent::new_thread_choice(cx);
        let composer = cx.new(|cx| Composer::new(session, choice, window, cx));
        let subscription = cx.subscribe_in(&composer, window, Self::on_comment_composer);
        let focus = composer.clone();
        window.on_next_frame(move |window, cx| {
            focus.update(cx, |composer, cx| composer.focus(window, cx))
        });
        self.comment = Some(CommentPopover {
            target,
            composer,
            scroll: ScrollHandle::new(),
            seen: (0, 0),
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the comment popover, if one is open, ending its pick mode.
    fn close_comment(&mut self, cx: &mut Context<Self>) {
        let Some(popover) = self.comment.take() else {
            return;
        };
        let composer = popover.composer.entity_id();
        if self.session.read(cx).picking_for() == Some(composer) {
            self.session
                .update(cx, |session, cx| session.stop_picking(cx));
        }
        cx.notify();
    }

    fn on_comment_composer(
        &mut self,
        _: &Entity<Composer>,
        event: &ComposerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = self.comment_thread(cx).map(|view| view.id);
        match event {
            ComposerEvent::Send(request) => self.post_comment(request.clone(), cx),
            ComposerEvent::Chose(choice) => match thread {
                Some(id) => self.agent.update(cx, |agent, cx| {
                    agent.set_model(id, choice.model, cx);
                    agent.set_thinking(id, choice.thinking, cx);
                }),
                None => agent::choose_for_new_threads(*choice, cx),
            },
            ComposerEvent::Stop => {
                if let Some(id) = thread {
                    self.agent.update(cx, |agent, cx| agent.stop(id, cx));
                }
            }
            ComposerEvent::Cancelled => {
                self.close_comment(cx);
                window.focus(&self.focus_handle, cx);
            }
            ComposerEvent::Notice(text) => cx.emit(CanvasEvent::Notice(text.clone())),
        }
    }

    /// Sends `request` at the open popover's pin: a draft is pinned and its
    /// thread started, and a comment's thread continues.
    fn post_comment(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some(target) = self.comment.as_ref().map(|comment| comment.target) else {
            return;
        };
        match target {
            CommentTarget::Draft { at, layer } => {
                let started = self
                    .agent
                    .update(cx, |agent, cx| agent.start_at_pin(at, layer, request, cx));
                match started {
                    Ok(id) => {
                        if let Some(popover) = &mut self.comment {
                            popover.target = CommentTarget::Thread(id);
                        }
                    }
                    Err(error) => cx.emit(CanvasEvent::Notice(error.to_string().into())),
                }
            }
            CommentTarget::Thread(id) => self
                .agent
                .update(cx, |agent, cx| agent.send_at_pin(id, request, cx)),
        }
        cx.notify();
    }

    /// Brings the open popover up to date with its thread, and returns its
    /// composer as drawn, taking dropped images.
    fn update_comment(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.comment_thread(cx);
        let popover = self.comment.as_mut()?;
        let placeholder = match popover.target {
            CommentTarget::Draft { .. } => "Comment for Claude · @ tags a layer",
            CommentTarget::Thread(_) => "Reply · @ tags a layer",
        };
        let extent = view.as_ref().map_or((0, 0), ThreadView::extent);
        if extent != popover.seen {
            popover.seen = extent;
            popover.scroll.set_offset(point(px(0.), px(f32::MIN)));
        }
        let (choice, reported, busy) = match view {
            Some(view) => (view.choice, view.reported_model, view.status.is_working()),
            None => (agent::new_thread_choice(cx), None, false),
        };
        let composer = popover.composer.clone();
        composer.update(cx, |composer, cx| {
            composer.set_context(placeholder, choice, busy, cx);
            composer.set_reported_model(reported, cx);
        });
        Some(
            div()
                .id("comment-composer")
                .on_drag_move(
                    cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                        if let Some(popover) = &this.comment {
                            let over = event.bounds.contains(&event.event.position);
                            let paths = event.drag(cx).paths().to_vec();
                            popover
                                .composer
                                .update(cx, |composer, cx| composer.drag_moved(&paths, over, cx));
                        }
                    }),
                )
                .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    if let Some(popover) = &this.comment {
                        let paths = paths.paths().to_vec();
                        popover
                            .composer
                            .update(cx, |composer, cx| composer.drop_files(&paths, cx));
                    }
                }))
                .child(composer)
                .into_any_element(),
        )
    }

    /// What the open popover shows: its thread's messages (or what a comment
    /// without a thread says) and `composer`.
    fn popover_parts(&self, composer: AnyElement, cx: &Context<Self>) -> Option<PopoverParts> {
        let popover = self.comment.as_ref()?;
        let view = self.comment_thread(cx);
        let messages = match (&view, popover.target) {
            (Some(view), _) => {
                let canvas = cx.entity().downgrade();
                let transcript = Transcript {
                    session: self.session.clone(),
                    agent: self.agent.clone(),
                    reveal_run: Rc::new(move |run, _, cx| {
                        let _ = canvas.update(cx, |_, cx| cx.emit(CanvasEvent::RevealRun(run)));
                    }),
                    ground: Ground::Floating,
                };
                transcript.messages(view, cx)
            }
            (None, CommentTarget::Thread(id)) => self
                .session
                .read(cx)
                .editor()
                .comments()
                .get(id)
                .map(|comment| {
                    comment
                        .messages
                        .iter()
                        .enumerate()
                        .map(|(index, said)| said_message(index, said, cx))
                        .collect()
                })
                .unwrap_or_default(),
            (None, CommentTarget::Draft { .. }) => Vec::new(),
        };
        let on_open_thread = view.map(|view| {
            let canvas = cx.entity().downgrade();
            let open: comments::OpenThreadHandler = Rc::new(move |_, cx| {
                let _ = canvas.update(cx, |_, cx| cx.emit(CanvasEvent::OpenThread(view.id)));
            });
            open
        });
        let canvas = cx.entity().downgrade();
        Some(PopoverParts {
            target: popover.target,
            messages,
            scroll: popover.scroll.clone(),
            composer,
            on_resolve: Rc::new(move |id, _, cx| {
                let _ = canvas.update(cx, |this, cx| this.resolve_comment(id, cx));
            }),
            on_open_thread,
            covered_right: self.covered_right,
        })
    }

    /// Resolves an open comment (or reopens a resolved one) and closes it.
    fn resolve_comment(&mut self, id: CommentId, cx: &mut Context<Self>) {
        let resolved = self
            .session
            .read(cx)
            .editor()
            .comments()
            .get(id)
            .is_some_and(|comment| comment.resolved);
        self.session.update(cx, |session, cx| {
            let _ = session.run(
                CommentResolve {
                    comment: id,
                    resolved: Some(!resolved),
                },
                cx,
            );
        });
        self.close_comment(cx);
    }
}

/// A frame title being renamed in place.
struct Renaming {
    target: RenameTarget,
    input: Entity<TextInput>,
    _subscription: Subscription,
}

/// What is being renamed in place.
#[derive(Clone, Copy)]
enum RenameTarget {
    /// A frame, over its title.
    Frame(NodeId),
    /// A flow, by its starting frame, over its tag.
    Flow(NodeId),
}

impl CanvasView {
    /// The field over a title being renamed, placed where the title was.
    fn rename_field(&self, cx: &App) -> Option<impl IntoElement> {
        let renaming = self.renaming.as_ref()?;
        let bounds = match renaming.target {
            RenameTarget::Frame(frame) => self.titles.bounds(frame)?,
            RenameTarget::Flow(start) => self.prototype.tag_bounds(start)?,
        };
        let colors = Theme::of(cx).colors();
        let origin = bounds.origin - self.region.origin;
        Some(
            div()
                .absolute()
                .left(origin.x - metrics::HAIRLINE)
                .top(origin.y - metrics::HAIRLINE)
                .min_w(metrics::SPACE_7 * 2.)
                .w(bounds.size.width)
                .bg(colors.surface_raised)
                .border(metrics::HAIRLINE)
                .border_color(colors.accent)
                .text_color(colors.text)
                .type_style(TypeStyle::Ui)
                .child(renaming.input.clone()),
        )
    }
}

/// Whether two views are the same up to rounding in the editor.
fn same_view(a: View, b: View) -> bool {
    (a.zoom - b.zoom).abs() < 1e-9 && (a.center - b.center).hypot() < 1e-6
}

/// Measures a piece of work on this thread: the time that passed, and how
/// much of it the thread spent running.
struct Stopwatch {
    started: Instant,
    cpu_started: Duration,
}

/// What a piece of work took, from [`Stopwatch::elapsed`].
#[derive(Clone, Copy, Default, PartialEq, PartialOrd)]
struct Cost {
    /// Time that passed.
    elapsed: Duration,
    /// Time this thread ran. Far below `elapsed` means the thread was
    /// waiting (for the processor, a lock or the disk), not working.
    cpu: Duration,
}

impl Stopwatch {
    fn start() -> Self {
        Self {
            started: Instant::now(),
            cpu_started: Self::thread_cpu(),
        }
    }

    fn elapsed(&self) -> Cost {
        Cost {
            elapsed: self.started.elapsed(),
            cpu: Self::thread_cpu().saturating_sub(self.cpu_started),
        }
    }

    /// The processor time this thread has used so far.
    fn thread_cpu() -> Duration {
        let time = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        Duration::new(time.tv_sec.max(0) as u64, time.tv_nsec.max(0) as u32)
    }
}

/// What the canvas costs per frame, printed every 60 frames when
/// `MISKETCH_CANVAS_STATS` is set: its own painting, and the input work of
/// a frame (the tool's update and the commands it runs). Each worst time
/// comes with the processor time of that same frame, which tells work from
/// waiting. A window whose costliest frame took long also says where that
/// frame's time went.
#[derive(Default)]
struct PaintStats {
    paint: Vec<Cost>,
    input: Vec<Cost>,
    /// How far the frame being painted has got: each step done, and the
    /// time since the frame began.
    steps: Vec<(&'static str, Duration)>,
    /// The steps of the window's costliest frame so far.
    worst_steps: Vec<(&'static str, Duration)>,
}

/// A window's costliest frame is broken down when it took at least this.
const SLOW_FRAME: Duration = Duration::from_millis(4);

impl PaintStats {
    fn enabled() -> bool {
        std::env::var_os("MISKETCH_CANVAS_STATS").is_some()
    }

    fn record_input(&mut self, cost: Cost) {
        if Self::enabled() {
            self.input.push(cost);
        }
    }

    /// Notes that the frame being painted finished the step `name`,
    /// `elapsed` after the frame began.
    fn step(&mut self, name: &'static str, elapsed: Duration) {
        if Self::enabled() {
            self.steps.push((name, elapsed));
        }
    }

    fn record(&mut self, cost: Cost, tiles: usize) {
        if !Self::enabled() {
            return;
        }
        if self.paint.iter().all(|other| other.elapsed < cost.elapsed) {
            self.worst_steps = std::mem::take(&mut self.steps);
            self.worst_steps.push(("rest", cost.elapsed));
        }
        self.steps.clear();
        self.paint.push(cost);
        if self.paint.len() < STATS_WINDOW {
            return;
        }
        let summary = |samples: &[Cost]| {
            let total: Duration = samples.iter().map(|cost| cost.elapsed).sum();
            let worst = samples
                .iter()
                .max_by_key(|cost| cost.elapsed)
                .copied()
                .unwrap_or_default();
            let average = total.as_secs_f64() * 1e6 / samples.len().max(1) as f64;
            format!(
                "avg {average:.0}µs worst {:.0}µs (cpu {:.0}µs)",
                worst.elapsed.as_secs_f64() * 1e6,
                worst.cpu.as_secs_f64() * 1e6
            )
        };
        eprintln!(
            "misketch canvas: paint {} ({} frames, {tiles} tiles); input {} ({} updates)",
            summary(&self.paint),
            self.paint.len(),
            summary(&self.input),
            self.input.len(),
        );
        if self.paint.iter().any(|cost| cost.elapsed >= SLOW_FRAME) {
            let mut before = Duration::ZERO;
            let steps: Vec<String> = self
                .worst_steps
                .iter()
                .map(|(name, elapsed)| {
                    let took = elapsed.saturating_sub(before);
                    before = *elapsed;
                    format!("{name} {:.0}µs", took.as_secs_f64() * 1e6)
                })
                .collect();
            eprintln!("misketch canvas: worst frame: {}", steps.join(", "));
        }
        self.paint.clear();
        self.input.clear();
        self.worst_steps.clear();
    }
}
