//! One open project: its editor, its folder on disk and its pixels.
//!
//! Every view of a project window holds the same `Entity<Session>`. Views read
//! the editor through [`Session::editor`], change the file only through
//! [`Session::run`] / [`Session::run_json`] (DESIGN.md §2: one command set),
//! and subscribe to [`SessionEvent`] to know what to refresh. Saving,
//! invalidating the canvas and waking the window when new pixels are ready
//! all happen in here; no view does any of that itself.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use gpui::{App, AppContext, Context, Entity, EntityId, EventEmitter, Subscription, Task};
use misketch_core::{Document, NodeId, Project, ProjectError, text};
use misketch_editor::{ActorId, Command, CommandError, CommentId, Editor, Event, HostAction};
use misketch_render::{Canvas, Frame, Renderer, Viewport};
use serde_json::Value;

/// How long the file must stay unchanged before it is written to disk, so a
/// drag saves once when it ends instead of on every step.
const SAVE_DELAY: Duration = Duration::from_millis(400);

/// What changed in a [`Session`]. Views subscribe and refresh only what the
/// event concerns.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    /// Layers changed: the layer list, the inspector and overlays are stale.
    Document,
    /// Layers an agent just created: the canvas fades them in.
    Arrived(Vec<NodeId>),
    /// An actor's selection changed.
    Selection(ActorId),
    /// An actor joined, left, moved its cursor or viewport, changed page, or
    /// changed status.
    Actor(ActorId),
    /// The history list changed.
    History,
    /// A command asked the application for something only it can do.
    Host(HostAction),
    /// The canvas has new pixels ready: repaint it.
    Pixels,
    /// The last save succeeded or failed; see [`Session::save_error`].
    Saved,
    /// The person's gesture (a drag or a scrub) ended or was cancelled;
    /// views that did less work during it catch up.
    GestureEnded,
    /// The layer under the pointer in the layer list or on the canvas (or
    /// the layers a hovered tag names) changed; see
    /// [`Session::hovered_layers`].
    Hovered,
    /// Pick mode began or ended; see [`Session::picking_for`].
    PickMode,
    /// In pick mode, this layer was clicked on the canvas or in the layer
    /// list.
    Picked(NodeId),
    /// A comment was added, answered, resolved, reopened, edited, deleted
    /// or handed to a thread.
    Comments,
    /// A reply was made to a comment a thread keeps; see
    /// [`misketch_editor::Event::CommentReply`].
    CommentReply {
        /// The comment.
        comment: CommentId,
        /// What was said.
        message: misketch_editor::Message,
    },
}

/// One open project. See the module documentation.
pub struct Session {
    editor: Editor,
    project: Arc<Mutex<Project>>,
    folder: PathBuf,
    name: String,
    renderer: Renderer,
    canvas: Canvas,
    canvas_wake: async_channel::Sender<()>,
    remote: RemoteEditor,
    pending_save: Option<Task<()>>,
    comments_unsaved: bool,
    save_error: Option<String>,
    hovered: Vec<NodeId>,
    /// Who pick mode is on for.
    picking: Option<EntityId>,
    /// Whether the person at this computer has a gesture open.
    in_gesture: bool,
    _background: Vec<Task<()>>,
    _on_quit: Subscription,
}

impl EventEmitter<SessionEvent> for Session {}

impl Session {
    /// Opens the project in `folder`, creating it if the folder is missing
    /// or empty, and registers the fonts that travel with it.
    ///
    /// # Errors
    ///
    /// Fails if the folder holds something other than a project, or the
    /// project cannot be read. The message says what to do next.
    pub fn open(folder: impl Into<PathBuf>, cx: &mut App) -> Result<Entity<Self>, ProjectError> {
        let project = Project::open_or_create(folder)?;
        text::fonts::register_folder(&project.fonts_folder());
        Ok(cx.new(|cx| Self::new(project, cx)))
    }

    fn new(mut project: Project, cx: &mut Context<Self>) -> Self {
        // Comments that cannot be read start empty rather than block the
        // project from opening.
        let comments = project
            .load_comments()
            .ok()
            .and_then(|stored| serde_json::from_value(stored).ok())
            .unwrap_or_default();
        let mut editor = Editor::new(project.document().clone(), project.assets().clone())
            .with_comments(comments)
            .with_versions(project.versions())
            .with_project_folder(project.folder());
        take_up_history(&mut editor, &project);
        let renderer = Renderer::new(project.assets().clone());

        // Tiles finish on worker threads; this channel brings the news to
        // the main thread, coalescing bursts into one repaint.
        let (canvas_wake, canvas_ready) = async_channel::bounded::<()>(1);
        let canvas = new_canvas(&renderer, &editor, canvas_wake.clone());
        let repaint = cx.spawn(async move |session, cx| {
            while canvas_ready.recv().await.is_ok() {
                let alive = session.update(cx, |_, cx| cx.emit(SessionEvent::Pixels));
                if alive.is_err() {
                    break;
                }
            }
        });

        // Calls from other threads (the agent's tool calls) run here, on the
        // thread that owns the editor, one at a time.
        let (calls, incoming) = async_channel::unbounded::<RemoteCall>();
        let remote_calls = cx.spawn(async move |session, cx| {
            while let Ok(call) = incoming.recv().await {
                let alive = session.update(cx, |session, cx| {
                    let before = session.editor.document().revision();
                    call(&mut session.editor);
                    session.publish(cx);
                    if session.editor.document().revision() != before {
                        session.warm_hit_testing(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let on_quit = cx.on_app_quit(|session, _| {
            session.save_now();
            async {}
        });

        Self {
            editor,
            folder: project.folder().to_owned(),
            name: project.name().to_owned(),
            project: Arc::new(Mutex::new(project)),
            renderer,
            canvas,
            canvas_wake,
            remote: RemoteEditor { calls },
            pending_save: None,
            in_gesture: false,
            comments_unsaved: false,
            save_error: None,
            hovered: Vec::new(),
            picking: None,
            _background: vec![repaint, remote_calls],
            _on_quit: on_quit,
        }
    }

    /// The editor: the document, the actors, the history and the command
    /// catalog. Read-only; change things with [`Session::run`].
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// The project's display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The project folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The project's `.misketch/` folder, for local state that is not shared
    /// or versioned (the agent's thread, view state).
    pub fn state_folder(&self) -> PathBuf {
        self.project
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .state_folder()
    }

    /// The renderer for this project's images, for exports and thumbnails.
    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// Copies the file at `path` into the project's assets and returns its
    /// content hash, for `image.create`.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read.
    pub fn insert_asset(&self, path: &Path) -> std::io::Result<String> {
        let project = self.project.lock().unwrap_or_else(PoisonError::into_inner);
        project.assets().insert_file(path)
    }

    /// The layer under the pointer in the layer list or on the canvas.
    pub fn hovered_layer(&self) -> Option<NodeId> {
        self.hovered.first().copied()
    }

    /// Every layer to outline as hovered: the one under the pointer, or
    /// those a hovered tag names.
    pub fn hovered_layers(&self) -> &[NodeId] {
        &self.hovered
    }

    /// Notes the layer under the pointer, or none.
    pub fn set_hovered_layer(&mut self, layer: Option<NodeId>, cx: &mut Context<Self>) {
        self.set_hovered_layers(layer.into_iter().collect(), cx);
    }

    /// Notes the layers to outline as hovered, or none.
    pub fn set_hovered_layers(&mut self, layers: Vec<NodeId>, cx: &mut Context<Self>) {
        if self.hovered != layers {
            self.hovered = layers;
            cx.emit(SessionEvent::Hovered);
            cx.notify();
        }
    }

    /// Who pick mode (DESIGN.md §8, *Pick mode*) is on for: while it is on,
    /// a click on a layer picks it instead of selecting it.
    pub fn picking_for(&self) -> Option<EntityId> {
        self.picking
    }

    /// Turns pick mode on for `picker`, ending it for any other.
    pub fn start_picking(&mut self, picker: EntityId, cx: &mut Context<Self>) {
        if self.picking != Some(picker) {
            self.picking = Some(picker);
            cx.emit(SessionEvent::PickMode);
            cx.notify();
        }
    }

    /// Ends pick mode; nothing happens when it is off.
    pub fn stop_picking(&mut self, cx: &mut Context<Self>) {
        if self.picking.take().is_some() {
            cx.emit(SessionEvent::PickMode);
            cx.notify();
        }
    }

    /// Hands `layer`, clicked in pick mode, to whoever it is on for.
    pub fn pick(&mut self, layer: NodeId, cx: &mut Context<Self>) {
        if self.picking.is_some() {
            cx.emit(SessionEvent::Picked(layer));
        }
    }

    /// Hands the comment pin `comment` to the thread `thread` and returns
    /// what the pin kept until now. See [`Editor::link_comment`].
    pub fn link_comment(
        &mut self,
        comment: CommentId,
        thread: u64,
        cx: &mut Context<Self>,
    ) -> Vec<misketch_editor::Message> {
        let kept = self.editor.link_comment(comment, thread);
        self.publish(cx);
        kept
    }

    /// Gives the editor the thread's copy of what was said at `comment`.
    /// See [`Editor::mirror_comment`].
    pub fn mirror_comment(&mut self, comment: CommentId, messages: Vec<misketch_editor::Message>) {
        self.editor.mirror_comment(comment, messages);
    }

    /// Why the last save failed, if it did, as a message for the person.
    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    /// Runs a command as the person at this computer.
    ///
    /// # Errors
    ///
    /// Returns the command's own error; the file is unchanged in that case.
    pub fn run<C: Command>(
        &mut self,
        command: C,
        cx: &mut Context<Self>,
    ) -> Result<C::Output, CommandError> {
        self.run_as(self.editor.you(), command, cx)
    }

    /// Runs a command as `actor`.
    ///
    /// # Errors
    ///
    /// Returns the command's own error; the file is unchanged in that case.
    pub fn run_as<C: Command>(
        &mut self,
        actor: ActorId,
        command: C,
        cx: &mut Context<Self>,
    ) -> Result<C::Output, CommandError> {
        let result = self.editor.run(actor, command);
        self.publish(cx);
        result
    }

    /// Runs the command `id` with JSON `arguments` as the person at this
    /// computer: the path shortcuts, menus and the command bar take.
    ///
    /// # Errors
    ///
    /// Returns the command's own error, or one naming an unknown id or a bad
    /// argument; the file is unchanged in that case.
    pub fn run_json(
        &mut self,
        id: &str,
        arguments: Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, CommandError> {
        let result = self.editor.run_json(self.editor.you(), id, arguments);
        self.publish(cx);
        result
    }

    /// Whether the person at this computer is in the middle of a gesture
    /// (a drag or a scrub), between [`Session::begin_gesture`] and its end
    /// or cancel. Views can do less work until it ends.
    pub fn in_gesture(&self) -> bool {
        self.in_gesture
    }

    /// Starts a gesture: every command the person runs until
    /// [`Session::end_gesture`] becomes one history entry (a drag, a scrub).
    pub fn begin_gesture(&mut self) {
        self.in_gesture = true;
        self.editor.begin_gesture(self.editor.you());
    }

    /// Ends the gesture, recording it as one history entry.
    pub fn end_gesture(&mut self, cx: &mut Context<Self>) {
        self.in_gesture = false;
        self.editor.end_gesture(self.editor.you());
        cx.emit(SessionEvent::GestureEnded);
        self.publish(cx);
    }

    /// Abandons the gesture and restores the file as it was when the gesture
    /// began (`Esc` during a drag).
    pub fn cancel_gesture(&mut self, cx: &mut Context<Self>) {
        self.in_gesture = false;
        self.editor.cancel_gesture(self.editor.you());
        cx.emit(SessionEvent::GestureEnded);
        self.publish(cx);
    }

    /// The best pixels available right now for `viewport`. Never waits:
    /// sharper tiles arrive later and announce themselves with
    /// [`SessionEvent::Pixels`].
    pub fn frame(&mut self, viewport: &Viewport) -> Frame {
        self.canvas.frame(viewport)
    }

    /// Reports the time the window spent uploading the tiles new in the
    /// last [`Session::frame`], so later frames bring in as many as this
    /// machine uploads without a hitch.
    pub fn uploads_took(&mut self, elapsed: Duration) {
        self.canvas.uploads_took(elapsed);
    }

    /// A handle other threads use to work on this session's editor, such as
    /// the server that receives the agent's tool calls.
    pub fn remote(&self) -> RemoteEditor {
        self.remote.clone()
    }

    /// Writes the file to disk now, without waiting for a quiet moment.
    pub fn save_now(&mut self) {
        self.pending_save = None;
        let comments = self.unsaved_comments();
        let history = self.editor.stored_history();
        let mut project = self.project.lock().unwrap_or_else(PoisonError::into_inner);
        self.save_error = save(&mut project, self.editor.document(), comments, &history).err();
    }

    /// The comments as they should be stored, if they changed since the last
    /// save was started.
    fn unsaved_comments(&mut self) -> Option<Value> {
        std::mem::take(&mut self.comments_unsaved)
            .then(|| serde_json::to_value(self.editor.comments().stored()).ok())
            .flatten()
    }

    /// Turns what the editor did since the last call into canvas updates, a
    /// scheduled save and events for the views.
    fn publish(&mut self, cx: &mut Context<Self>) {
        for event in self.editor.drain_events() {
            match event {
                Event::Document(change) => {
                    self.canvas.update(self.editor.document(), &change);
                    self.save_soon(cx);
                    cx.emit(SessionEvent::Document);
                }
                Event::Arrived(layers) => cx.emit(SessionEvent::Arrived(layers)),
                Event::Selection(actor) => cx.emit(SessionEvent::Selection(actor)),
                Event::Actor(actor) => cx.emit(SessionEvent::Actor(actor)),
                Event::History => {
                    self.save_soon(cx);
                    cx.emit(SessionEvent::History);
                }
                Event::Comments => {
                    self.comments_unsaved = true;
                    self.save_soon(cx);
                    cx.emit(SessionEvent::Comments);
                }
                Event::CommentReply { comment, message } => {
                    cx.emit(SessionEvent::CommentReply { comment, message })
                }
                Event::Host(action) => cx.emit(SessionEvent::Host(action)),
                Event::Lagged => {
                    // Changes were dropped, so nothing incremental can be
                    // trusted: start the canvas over and refresh every view.
                    self.canvas =
                        new_canvas(&self.renderer, &self.editor, self.canvas_wake.clone());
                    self.save_soon(cx);
                    let you = self.editor.you();
                    cx.emit(SessionEvent::Document);
                    cx.emit(SessionEvent::Selection(you));
                    cx.emit(SessionEvent::History);
                }
            }
        }
        cx.notify();
    }

    /// Brings each page's hit-testing index up to date on a background
    /// thread. After the agent adds hundreds of layers, the next pointer
    /// move over the canvas would otherwise pay for all of them in one
    /// frame. The index is shared with the document the canvas reads.
    fn warm_hit_testing(&self, cx: &mut Context<Self>) {
        let document = self.editor.document().clone();
        cx.background_executor()
            .spawn(async move {
                for page in document.canvas_pages() {
                    document.hit_test(page, misketch_core::geometry::Point::ORIGIN, 0.0);
                }
            })
            .detach();
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self.pending_save = Some(cx.spawn(async move |session, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let Ok((project, document, comments, history)) = session.update(cx, |session, _| {
                (
                    session.project.clone(),
                    session.editor.document().clone(),
                    session.unsaved_comments(),
                    session.editor.stored_history(),
                )
            }) else {
                return;
            };
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let mut project = project.lock().unwrap_or_else(PoisonError::into_inner);
                    save(&mut project, &document, comments, &history)
                })
                .await;
            let _ = session.update(cx, |session, cx| {
                session.save_error = outcome.err();
                cx.emit(SessionEvent::Saved);
            });
        }));
    }
}

/// Gives `editor` the history an earlier session of `project` kept, if the
/// file is still as that session left it.
pub fn take_up_history(editor: &mut Editor, project: &Project) {
    let Some(kept) = project.load_history() else {
        return;
    };
    if kept.current {
        editor.restore_history(&kept.history);
    } else {
        editor.retire_history(&kept.history);
    }
}

/// Writes the document, the comments if they changed, and the history to the
/// project folder. The error is a message for the person.
fn save(
    project: &mut Project,
    document: &Document,
    comments: Option<Value>,
    history: &[u8],
) -> Result<(), String> {
    project.save(document).map_err(|error| error.to_string())?;
    if let Some(comments) = comments {
        project
            .save_comments(&comments)
            .map_err(|error| error.to_string())?;
    }
    project
        .save_history(history)
        .map_err(|error| error.to_string())
}

fn new_canvas(renderer: &Renderer, editor: &Editor, wake: async_channel::Sender<()>) -> Canvas {
    Canvas::new(renderer, editor.document(), move || {
        // A full channel already has a repaint on its way.
        let _ = wake.try_send(());
    })
}

type RemoteCall = Box<dyn FnOnce(&mut Editor) + Send>;

/// A handle to a session's editor that can be used from any thread. Clones
/// reach the same session.
#[derive(Clone)]
pub struct RemoteEditor {
    calls: async_channel::Sender<RemoteCall>,
}

impl RemoteEditor {
    /// Runs `work` on the thread that owns the editor and waits for its
    /// result. Whatever `work` changes is published like any other change:
    /// views refresh, the canvas updates, the file saves.
    ///
    /// Returns `None` if the project has been closed. Never call this from
    /// the main thread: it would wait for itself.
    pub fn call<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Editor) -> R + Send + 'static,
    ) -> Option<R> {
        let (answer, result) = mpsc::sync_channel(1);
        let call: RemoteCall = Box::new(move |editor| {
            let _ = answer.send(work(editor));
        });
        self.calls.send_blocking(call).ok()?;
        result.recv().ok()
    }
}
