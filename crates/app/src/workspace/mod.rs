//! The project window (DESIGN.md §6): top bar, left panel (Layers above,
//! History below), canvas, right panel (the Inspector's Design and Prototype
//! modes, and Agent), the floating toolbar and the command bar.
//!
//! The workspace owns layout state (panel sizes, collapse, focus regions)
//! and turns every control into a command id: host commands (panels, zoom,
//! theme, command bar) run here, everything else goes to the
//! [`CommandSource`]. The editor replaces the placeholder document by
//! feeding the panels the same data types.

mod assets;
mod canvas;
mod design_check;
mod dialogs;
mod find;
mod history;
mod host;
mod inspector;
mod layer_menu;
mod layers;
mod libraries;
mod library_dialog;
mod project_window;
mod shortcuts;

pub use project_window::{
    close_tab, merge_all_windows, move_tab_to_new_window, select_next_tab, select_previous_tab,
};
mod threads;
mod top_bar;
mod transfer;

use std::{path::Path, time::Instant};

use misketch_core::ProjectError;

use gpui::{
    App, Context, DismissEvent, Entity, FocusHandle, Focusable, IntoElement, Pixels, Role,
    SharedString, Subscription, Window, div, prelude::*, px, relative,
};

use self::{
    assets::AssetsPanel,
    canvas::{CanvasEvent, CanvasView},
    design_check::{CheckEvent, DesignCheck},
    find::{FindBar, FindEvent},
    history::HistoryPanel,
    inspector::{InspectorEvent, InspectorMode, InspectorPanel},
    layers::LayersPanel,
    threads::{ThreadsEvent, ThreadsPanel},
};
use crate::{
    agent::{Agent, AgentEvent},
    app::{FocusNext, FocusPrevious},
    command_bar::{CommandBar, CommandBarEvent},
    commands,
    components::toast::{Toast, ToastKind},
    components::{ButtonKind, Dialog, Menu, MenuSlot, PanelSection, Splitter},
    keymap::{self, RunCommand},
    menu_bar,
    seams::CommandInfo,
    session::{Session, SessionEvent},
    theme::{PresenceColor, Theme, ThemeStyled, metrics, motion},
    toolbar::{Tool, Toolbar},
    window_state,
};

/// Binds the workspace's own keys (layer navigation). Call once at startup.
pub fn bind_keys(cx: &mut App) {
    layers::bind_keys(cx);
    threads::bind_keys(cx);
}

/// Opens the project in `folder` (creating it if the folder is missing or
/// empty) as a new tab of the current project window, or in a new window
/// when none is open. A project already open is brought forward instead:
/// one tab per project.
///
/// # Errors
///
/// Fails when the folder cannot be opened as a project; the error's message
/// says what to do next, so show it as it is.
pub fn open(folder: &Path, cx: &mut App) -> Result<(), ProjectError> {
    if project_window::reveal(folder, cx) {
        return Ok(());
    }
    let session = Session::open(folder, cx)?;
    project_window::open_tab(session, cx);
    Ok(())
}

/// Reopens the project windows and tabs open when the app last quit
/// ([`crate::recent_projects::open_at_last_quit`]).
pub fn reopen(windows: Vec<crate::recent_projects::OpenWindow>, cx: &mut App) {
    project_window::reopen(windows, cx);
}

/// Brings forward the project in `folder` and opens its thread `thread`, as
/// from a notification. Does nothing when the project is not open.
pub fn show_thread(folder: &Path, thread: crate::agent::ThreadId, cx: &mut App) {
    project_window::with_project(folder, cx, move |workspace, window, cx| {
        workspace
            .show_agent(window, cx)
            .update(cx, |threads, cx| threads.show(thread, window, cx));
    });
}

/// Shows `message` (a project or command error) as a dialog in the active
/// window: the project it shows, or the start screen. With no window open,
/// the start screen opens to show it.
pub fn show_error(message: String, cx: &mut App) {
    if let Err(message) = project_window::show_error(message, cx) {
        let active = cx.active_window().or_else(|| cx.windows().first().copied());
        crate::start_screen::show_error(active, message, cx);
    }
}

/// Where Help sends the person.
const HELP_URL: &str = "https://github.com/Chris-Kode/misketch#readme";
/// Where Report an issue sends the person.
const REPORT_URL: &str = "https://github.com/Chris-Kode/misketch/issues/new";

/// The keyboard regions `F6` cycles through, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Region {
    Layers,
    History,
    Canvas,
    Inspector,
    Thread,
}

impl Region {
    const ALL: [Region; 5] = [
        Region::Layers,
        Region::History,
        Region::Canvas,
        Region::Inspector,
        Region::Thread,
    ];

    fn in_panel(self) -> bool {
        self != Region::Canvas
    }
}

/// Collapsing or expanding the side panels over `--duration-2`.
#[derive(Clone, Copy)]
struct PanelTransition {
    started: Instant,
    showing: bool,
}

/// The project window's root view.
pub struct Workspace {
    session: Entity<Session>,
    focus_handle: FocusHandle,
    project: SharedString,
    tool: Tool,
    remembered_tools: Vec<Tool>,
    panels_visible: bool,
    transition: Option<PanelTransition>,
    left_width: Pixels,
    layers_share: f32,
    /// The right panel's width.
    right_width: Pixels,
    /// Whether the right panel shows Agent rather than the Inspector.
    showing_agent: bool,
    agent: Entity<Agent>,
    /// The latest thing that happened in a thread, for screen readers.
    announcement: gpui::SharedString,
    layers: Entity<LayersPanel>,
    assets: Entity<AssetsPanel>,
    libraries: Entity<libraries::Libraries>,
    showing_assets: bool,
    history: Entity<HistoryPanel>,
    inspector: Entity<InspectorPanel>,
    threads: Entity<ThreadsPanel>,
    canvas: Entity<CanvasView>,
    command_bar: Option<(Entity<CommandBar>, Subscription)>,
    dialog: Option<(Entity<Dialog>, Subscription)>,
    find: Option<(Entity<FindBar>, Subscription)>,
    check: Option<(Entity<DesignCheck>, Subscription)>,
    /// Your view aids when the menu bar was last built (its Show/Hide labels).
    menu_view: Option<misketch_editor::ViewOptions>,
    page_menu: MenuSlot,
    zoom_menu: MenuSlot,
    tool_menu: MenuSlot,
    toast: Option<(usize, ToastKind, SharedString)>,
    toast_count: usize,
    toast_timer: Option<gpui::Task<()>>,
    _session_events: gpui::Subscription,
    keyboard_region: Option<Region>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Workspace {
    /// A workspace showing `session`'s project.
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let project: SharedString = session.read(cx).name().to_string().into();
        crate::recent_projects::record(session.read(cx).folder());
        let layers = cx.new(|cx| LayersPanel::new(session.clone(), window, cx));
        let libraries = cx.new(|cx| libraries::Libraries::new(session.clone(), cx));
        // Another window or app may have changed a library: read them again
        // when this window comes forward.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.libraries
                    .update(cx, |libraries, cx| libraries.refresh(cx));
                Agent::for_session(&this.session, cx)
                    .update(cx, |agent, cx| agent.check_project_commands(cx));
            }
        })
        .detach();
        cx.observe(&libraries, |_, _, cx| cx.notify()).detach();
        let assets = cx.new(|cx| AssetsPanel::new(session.clone(), libraries.clone(), window, cx));
        let history = cx.new(|cx| HistoryPanel::new(session.clone(), window, cx));
        let inspector = cx.new(|cx| InspectorPanel::new(session.clone(), window, cx));
        // The pickers offer linked libraries' styles and variables, as the
        // libraries model last read them.
        let library_source = libraries.downgrade();
        inspector.update(cx, |inspector, _| {
            inspector.set_libraries(move |cx| {
                let Some(libraries) = library_source.upgrade() else {
                    return Vec::new();
                };
                libraries
                    .read(cx)
                    .libraries()
                    .iter()
                    .filter_map(|library| {
                        Some(crate::inspector::LinkedAssets {
                            id: library.linked.id,
                            name: library.linked.name.clone().into(),
                            snapshot: library.snapshot.as_ref().ok()?.clone(),
                        })
                    })
                    .collect()
            })
        });
        let agent = Agent::for_session(&session, cx);
        // The Agent mode's mark follows the threads.
        cx.observe(&agent, |_, _, cx| cx.notify()).detach();
        // What happens in threads is read aloud (DESIGN.md §11).
        cx.subscribe(&agent, |this, _, event: &AgentEvent, cx| {
            if let AgentEvent::News(news) = event {
                this.announcement = news.words().into();
                cx.notify();
            }
        })
        .detach();
        let threads = cx.new(|cx| ThreadsPanel::new(session.clone(), window, cx));
        cx.subscribe_in(&threads, window, Self::on_threads_event)
            .detach();
        let canvas = cx.new(|cx| CanvasView::new(session.clone(), window, cx));
        cx.subscribe_in(
            &canvas,
            window,
            |this, _, event: &CanvasEvent, window, cx| match event {
                CanvasEvent::ToolFinished => this.select_tool(Tool::Move, cx),
                &CanvasEvent::OpenThread(thread) => {
                    this.show_agent(window, cx)
                        .update(cx, |threads, cx| threads.show(thread, window, cx));
                }
                &CanvasEvent::RevealRun(run) => this.reveal_run(run, window, cx),
                CanvasEvent::Notice(text) => this.show_toast(ToastKind::Error, text.clone(), cx),
            },
        )
        .detach();
        // The inspector styles the text selected while editing in place.
        // The canvas and the inspector reach each other through weak
        // handles: each one's listeners live as long as it does, and strong
        // handles would keep both, and the project, alive after the tab
        // closes.
        let text_inspector = inspector.downgrade();
        cx.subscribe_in(
            &canvas,
            window,
            move |_, _, event: &canvas::TextSelectionChanged, window, cx| {
                let _ = text_inspector.update(cx, |panel, cx| {
                    panel.set_text_selection(event.0, window, cx)
                });
            },
        )
        .detach();
        // While a fill's popover is open, the canvas shows its gradient
        // handles.
        // A color picker's eyedropper picks from the canvas and hands the
        // color (or `None` on Esc) back to the inspector.
        let paint_canvas = canvas.downgrade();
        cx.subscribe_in(
            &inspector,
            window,
            move |this, inspector, event: &InspectorEvent, window, cx| match *event {
                InspectorEvent::EditingPaint(paint) => {
                    let _ =
                        paint_canvas.update(cx, |canvas, cx| canvas.set_edited_paint(paint, cx));
                }
                InspectorEvent::PickColor => {
                    let inspector = inspector.downgrade();
                    let handle = window.window_handle();
                    let _ = paint_canvas.update(cx, |canvas, cx| {
                        canvas.pick_color(
                            // The pick arrives while the window handles the
                            // press; the inspector takes it right after.
                            move |color, cx| {
                                cx.defer(move |cx| {
                                    let _ = handle.update(cx, |_, window, cx| {
                                        let _ = inspector.update(cx, |panel, cx| {
                                            panel.set_picked_color(color, window, cx)
                                        });
                                    });
                                })
                            },
                            window,
                            cx,
                        )
                    });
                }
                // A flow's Play button presents from the flow's first screen.
                InspectorEvent::Play { flow_start } => crate::presentation::present(
                    &this.session,
                    crate::presentation::Start::Screen(flow_start),
                    cx,
                ),
                // The canvas shows connections in Prototype mode.
                InspectorEvent::ModeChanged(mode) => {
                    let _ = paint_canvas.update(cx, |canvas, cx| {
                        canvas.set_prototype_mode(mode == InspectorMode::Prototype, cx)
                    });
                }
            },
        )
        .detach();

        // The canvas's prototype mode (shift-E), its connections and flow
        // badges drive the inspector and the presentation window.
        cx.subscribe_in(
            &canvas,
            window,
            |this, _, event: &canvas::PrototypeEvent, window, cx| match *event {
                canvas::PrototypeEvent::ModeChanged(on) => {
                    let mode = if on {
                        InspectorMode::Prototype
                    } else {
                        InspectorMode::Design
                    };
                    this.show_inspector(mode, window, cx);
                }
                // The inspector selects the source and opens that interaction.
                canvas::PrototypeEvent::ConnectionSelected(Some(connection)) => {
                    this.showing_agent = false;
                    this.inspector.update(cx, |inspector, cx| {
                        inspector.show_interaction(connection.source, connection.index, window, cx)
                    });
                }
                canvas::PrototypeEvent::ConnectionSelected(None) => {}
                canvas::PrototypeEvent::PresentFlow(frame) => crate::presentation::present(
                    &this.session,
                    crate::presentation::Start::Screen(frame),
                    cx,
                ),
            },
        )
        .detach();

        let session_events = cx.subscribe_in(&session, window, Self::on_session_event);
        cx.observe(&crate::updates::Updates::entity(cx), |_, _, cx| cx.notify())
            .detach();
        menu_bar::install(&commands::catalog(session.read(cx).editor(), cx), cx);
        cx.observe_window_bounds(window, |_, window, _| window_state::remember(window))
            .detach();
        let focus_handle = cx.focus_handle();
        window.focus(&canvas.focus_handle(cx), cx);
        Self {
            session,
            focus_handle,
            project,
            tool: Tool::Move,
            remembered_tools: Vec::new(),
            panels_visible: true,
            transition: None,
            left_width: metrics::LEFT_PANEL_WIDTH,
            layers_share: 0.62,
            right_width: px(crate::settings::Settings::get(cx).right_panel_width),
            showing_agent: false,
            agent,
            layers,
            assets,
            libraries,
            showing_assets: false,
            history,
            inspector,
            threads,
            canvas,
            command_bar: None,
            dialog: None,
            find: None,
            check: None,
            menu_view: None,
            page_menu: MenuSlot::default(),
            zoom_menu: MenuSlot::default(),
            tool_menu: MenuSlot::default(),
            toast: None,
            toast_count: 0,
            toast_timer: None,
            _session_events: session_events,
            keyboard_region: None,
            announcement: gpui::SharedString::default(),
        }
    }

    /// Runs the command `id` with no arguments.
    fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run(&RunCommand::new(id), window, cx);
    }

    /// Runs a command: the shell's own here, the registry's through the
    /// session (as the person at this computer). Failures show as a toast
    /// with the command's own message.
    fn run(&mut self, command: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        let id = command.id.as_ref();
        if let Some(tool) = Tool::from_command(id) {
            self.select_tool(tool, cx);
            return;
        }
        if commands::is_app_command(id) {
            let id = id.to_string();
            cx.defer(move |cx| commands::run_app_command(&id, cx));
            return;
        }
        if commands::run_window_command(id, window, cx) {
            return;
        }
        match id {
            "app.preferences" => self.open_preferences(window, cx),
            "app.about" => self.open_about(window, cx),
            "help.shortcuts" => self.open_shortcuts(window, cx),
            "help.docs" => cx.open_url(HELP_URL),
            "help.report" => cx.open_url(REPORT_URL),
            "view.next_region" => self.cycle_region(1, window, cx),
            "view.previous_region" => self.cycle_region(-1, window, cx),
            "file.import" => self.open_import(cx),
            "file.import_web" => self.open_web_import(window, cx),
            "file.import_tokens" => self.open_token_import(cx),
            "file.export_tokens" => self.open_token_export(cx),
            "version.save_named" => self.open_save_version(window, cx),
            "version.history" => self.open_version_history(window, cx),
            "find.open" => self.open_find(window, cx),
            "design.review" => self.open_design_check(window, cx),
            "project.brief" => {
                let folder = self.session.read(cx).folder().to_owned();
                match crate::agent::project_brief_dialog(&folder, window, cx) {
                    Ok((dialog, text)) => {
                        self.open_dialog(dialog, window, cx);
                        window.focus(&text, cx);
                    }
                    Err(problem) => self.show_toast(ToastKind::Error, problem, cx),
                }
            }
            "run.compare" => {
                let run = command.arguments()["run"]
                    .as_u64()
                    .map(misketch_editor::RunId);
                self.canvas
                    .update(cx, |canvas, cx| canvas.compare_run(run, false, cx));
                window.focus(&self.canvas.focus_handle(cx), cx);
            }
            "library.manage" => self.open_libraries(window, cx),
            // The person presents in a window of their own; the agent drives
            // its own player through prototype.play.
            "prototype.present" | "prototype.play" => {
                let arguments = command.arguments();
                let screen = serde_json::from_value(arguments["start"].clone()).ok();
                let flow = arguments["flow"].as_str().map(str::to_string);
                let start = match (screen, flow) {
                    (Some(screen), _) => crate::presentation::Start::Screen(screen),
                    (None, Some(flow)) => crate::presentation::Start::Flow(flow),
                    (None, None) => crate::presentation::Start::Default,
                };
                crate::presentation::present(&self.session, start, cx)
            }
            // The paint bucket belongs to vector edit mode, which the canvas
            // runs; elsewhere it does nothing.
            "tool.paint_bucket" => {}
            // The person's ⌘⇧E asks what and how to export; the agent runs
            // export.run with the layers' own settings.
            "export.run" if command.arguments().get("path").is_none() => {
                self.open_export(window, cx)
            }
            "panels.layers" | "panels.assets" => {
                self.showing_assets = id == "panels.assets";
                if !self.panels_visible {
                    self.toggle_panels(window, cx);
                }
                self.focus_region(Region::Layers, window, cx);
                cx.notify();
            }
            // With a run (Stop on a history run group) only that run's
            // thread stops; without, every thread in every window.
            "agent.stop" => match command.arguments().get("run").and_then(|run| run.as_u64()) {
                Some(run) => crate::agent::Agent::for_session(&self.session, cx)
                    .update(cx, |agent, cx| {
                        agent.stop_run(misketch_editor::RunId(run), cx)
                    }),
                None => crate::agent::stop_all(cx),
            },
            "panels.agent" => {
                self.show_agent(window, cx);
                self.focus_region(Region::Thread, window, cx);
            }
            // The Agent tab runs the thread commands. Those that show
            // something bring it forward; the rest act where you are (a
            // comment's Stop stays on the canvas).
            id if id.starts_with("thread.") => {
                let threads = match id {
                    "thread.new"
                    | "thread.next"
                    | "thread.list"
                    | "thread.rename"
                    | "thread.ask_about_selection"
                    | "thread.quick_action"
                    | "thread.example" => self.show_agent(window, cx),
                    _ => self.threads.clone(),
                };
                threads.update(cx, |threads, cx| threads.run_command(command, window, cx));
            }
            "mcp.review" => {
                let dialog = crate::agent::project_commands_dialog(&self.session, cx);
                self.open_dialog(dialog, window, cx);
            }
            "mcp.settings" => {
                let dialog = crate::agent::mcp_settings_dialog(&self.session, window, cx);
                self.open_dialog(dialog, window, cx);
            }
            // Esc first stops following, then clears the selection.
            "selection.clear" if self.canvas.read(cx).is_following() => {
                self.run_editor_command("view.follow", serde_json::json!({}), cx)
            }
            // Arrow keys nudge by the preferred amounts: the registry's
            // shortcuts give a distance only for the Shift variant.
            "layer.nudge" => {
                let settings = crate::settings::Settings::get(cx);
                let mut arguments = command.arguments();
                arguments["distance"] = if arguments.get("distance").is_some() {
                    settings.big_nudge
                } else {
                    settings.nudge
                }
                .into();
                self.run_editor_command(id, arguments, cx)
            }
            // ⌘R without a name renames in place in the layer list.
            "layer.rename" if command.arguments().get("name").is_none() => {
                if !self.panels_visible {
                    self.toggle_panels(window, cx);
                }
                self.layers
                    .update(cx, |layers, cx| layers.rename_selection(window, cx));
            }
            "clipboard.paste" | "clipboard.paste_in_place" => {
                let arguments = Self::paste_arguments(command, cx);
                self.run_editor_command(id, arguments, cx);
            }
            _ => self.run_editor_command(id, command.arguments(), cx),
        }
    }

    /// Runs a registry command through the session; a failure shows as a
    /// toast with the command's own message.
    fn run_editor_command(
        &mut self,
        id: &str,
        arguments: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .session
            .update(cx, |session, cx| session.run_json(id, arguments, cx));
        if let Err(error) = result {
            self.show_toast(ToastKind::Error, error.to_string(), cx);
        }
    }

    /// Called when this project becomes the one its window shows: it takes
    /// the keyboard (on the canvas) and the menu bar.
    pub(super) fn bring_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.canvas.focus_handle(cx), cx);
        self.install_menus(cx);
        cx.notify();
    }

    /// Installs the menu bar for this project's commands (what can run
    /// depends on its selection and history).
    fn install_menus(&self, cx: &mut Context<Self>) {
        menu_bar::install(&commands::catalog(self.session.read(cx).editor(), cx), cx);
    }

    fn on_run_command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        if commands::is_app_command(&action.id) {
            cx.propagate();
            return;
        }
        self.run(action, window, cx);
    }

    fn on_session_event(
        &mut self,
        _: &Entity<Session>,
        event: &SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SessionEvent::Host(action) => self.handle_host_action(action, window, cx),
            // What can run changes with the selection and the history.
            SessionEvent::Selection(_) | SessionEvent::History => {
                if project_window::is_shown(cx.entity_id(), window, cx) {
                    self.install_menus(cx);
                }
                cx.notify();
            }
            SessionEvent::Actor(_) => {
                let editor = self.session.read(cx).editor();
                let view = editor.actor(editor.you()).map(|you| you.view);
                if view != self.menu_view {
                    self.menu_view = view;
                    if project_window::is_shown(cx.entity_id(), window, cx) {
                        self.install_menus(cx);
                    }
                }
                cx.notify();
            }
            SessionEvent::Saved => cx.notify(),
            SessionEvent::Document
            | SessionEvent::Pixels
            | SessionEvent::Arrived(_)
            | SessionEvent::Hovered
            | SessionEvent::Comments
            | SessionEvent::GestureEnded
            | SessionEvent::PickMode
            | SessionEvent::Picked(_)
            | SessionEvent::CommentReply { .. } => {}
        }
    }

    /// Asking Claude from the command bar (`↩`): the request starts a new
    /// thread, which the Agent tab shows.
    fn ask_in_new_thread(&mut self, request: &str, window: &mut Window, cx: &mut Context<Self>) {
        let request = crate::agent::Request::new(request);
        self.show_agent(window, cx).update(cx, |threads, cx| {
            threads.start_thread(crate::agent::Origin::CommandBar, request, window, cx)
        });
    }

    /// Asking Claude from the command bar with `⌘↩`: the request goes to
    /// the thread open in the Agent tab (a new one with none open), which
    /// the tab shows.
    fn ask_in_open_thread(&mut self, request: &str, window: &mut Window, cx: &mut Context<Self>) {
        let request = crate::agent::Request::new(request);
        self.show_agent(window, cx).update(cx, |threads, cx| {
            threads.continue_open_thread(crate::agent::Origin::CommandBar, request, window, cx)
        });
    }

    /// Switches the right panel to Agent, showing the panels if they are
    /// hidden, and returns the threads.
    fn show_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<ThreadsPanel> {
        if !self.panels_visible {
            self.toggle_panels(window, cx);
        }
        self.showing_agent = true;
        cx.notify();
        self.threads.clone()
    }

    /// Switches the right panel to the Inspector in `mode`.
    fn show_inspector(&mut self, mode: InspectorMode, window: &mut Window, cx: &mut Context<Self>) {
        self.showing_agent = false;
        self.inspector
            .update(cx, |inspector, cx| inspector.set_mode(mode, window, cx));
        cx.notify();
    }

    fn on_threads_event(
        &mut self,
        _: &Entity<ThreadsPanel>,
        event: &ThreadsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            &ThreadsEvent::RevealRun(run) => self.reveal_run(run, window, cx),
            ThreadsEvent::ShowComment(comment) => {
                let comment = *comment;
                if crate::canvas::comments::reveal_pin(&self.session, comment, window, cx) {
                    self.canvas.update(cx, |canvas, cx| {
                        canvas.open_comment_thread(comment, window, cx)
                    });
                }
            }
            ThreadsEvent::OpenMcpSettings => {
                let dialog = crate::agent::mcp_settings_dialog(&self.session, window, cx);
                self.open_dialog(dialog, window, cx);
            }
            ThreadsEvent::ReviewProjectCommands => {
                let dialog = crate::agent::project_commands_dialog(&self.session, cx);
                self.open_dialog(dialog, window, cx);
            }
            ThreadsEvent::OpenDialog(dialog) => self.open_dialog(dialog.clone(), window, cx),
            ThreadsEvent::Notice(text) => self.show_toast(ToastKind::Error, text.clone(), cx),
        }
    }

    /// Shows `run` in the history panel (*View in history*).
    fn reveal_run(
        &mut self,
        run: misketch_editor::RunId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history
            .update(cx, |history, cx| history.reveal_run(run, cx));
        self.focus_region(Region::History, window, cx);
    }

    /// The catalog for this project, editor commands first.
    fn all_commands(&self, cx: &App) -> Vec<CommandInfo> {
        commands::catalog(self.session.read(cx).editor(), cx)
    }

    fn select_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.remembered_tools
            .retain(|remembered| remembered.name() != tool.name());
        self.remembered_tools.push(self.tool);
        self.tool = tool;
        self.canvas
            .update(cx, |canvas, cx| canvas.set_tool(tool, cx));
        cx.notify();
    }

    /// Your zoom, from your actor's viewport in the editor (the canvas and
    /// the `view.*` commands both write it there).
    fn zoom(&self, cx: &App) -> f64 {
        let editor = self.session.read(cx).editor();
        editor
            .actor(editor.you())
            .map_or(1., |you| you.viewport.zoom)
    }

    fn zoom_label(&self, cx: &App) -> SharedString {
        format!("{}%", (self.zoom(cx) * 100.).round()).into()
    }

    fn toggle_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panels_visible = !self.panels_visible;
        self.transition = Some(PanelTransition {
            started: Instant::now(),
            showing: self.panels_visible,
        });
        if !self.panels_visible
            && self
                .focused_region(window, cx)
                .is_some_and(Region::in_panel)
        {
            self.focus_region(Region::Canvas, window, cx);
        }
        cx.notify();
    }

    /// How open the side panels are, from 0 (hidden) to 1 (shown).
    fn panel_openness(&mut self, window: &mut Window, cx: &App) -> f32 {
        let Some(transition) = self.transition else {
            return if self.panels_visible { 1. } else { 0. };
        };
        let duration = Theme::of(cx).duration(motion::DURATION_2);
        let progress = if duration.is_zero() {
            1.
        } else {
            transition.started.elapsed().as_secs_f32() / duration.as_secs_f32()
        };
        if progress >= 1. {
            self.transition = None;
            return if self.panels_visible { 1. } else { 0. };
        }
        window.request_animation_frame();
        let eased = motion::ease(progress);
        if transition.showing {
            eased
        } else {
            1. - eased
        }
    }

    fn region_handle(&self, region: Region, cx: &App) -> FocusHandle {
        match region {
            Region::Layers if self.showing_assets => self.assets.focus_handle(cx),
            Region::Layers => self.layers.focus_handle(cx),
            Region::History => self.history.focus_handle(cx),
            Region::Canvas => self.canvas.focus_handle(cx),
            Region::Inspector => self.inspector.focus_handle(cx),
            Region::Thread => self.threads.focus_handle(cx),
        }
    }

    fn focused_region(&self, window: &Window, cx: &App) -> Option<Region> {
        Region::ALL
            .into_iter()
            .find(|region| self.region_handle(*region, cx).contains_focused(window, cx))
    }

    fn focus_region(&self, region: Region, window: &mut Window, cx: &mut App) {
        let handle = self.region_handle(region, cx);
        window.focus(&handle, cx);
    }

    fn cycle_region(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let available: Vec<Region> = Region::ALL
            .into_iter()
            .filter(|region| self.panels_visible || !region.in_panel())
            // The right panel shows one of the two at a time.
            .filter(|region| match region {
                Region::Inspector => !self.showing_agent,
                Region::Thread => self.showing_agent,
                _ => true,
            })
            .collect();
        let current = self
            .focused_region(window, cx)
            .and_then(|region| available.iter().position(|candidate| *candidate == region));
        let next = match current {
            Some(index) => (index as isize + step).rem_euclid(available.len() as isize) as usize,
            None => 0,
        };
        self.focus_region(available[next], window, cx);
        self.keyboard_region = Some(available[next]);
        cx.notify();
    }

    fn open_command_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_bar.is_some() {
            return;
        }
        let mut commands = self.all_commands(cx);
        commands.retain(|command| command.id != "command_bar.open");
        let restore = window.focused(cx);
        let open_thread = self.threads.read(cx).open_thread(cx);
        let editor = self.session.read(cx).editor();
        let selected = editor
            .actor(editor.you())
            .is_some_and(|you| !you.selection.is_empty());
        let bar = cx.new(|cx| {
            let mut bar = CommandBar::new(commands, window, cx);
            if selected {
                bar = bar.about_selection(cx);
            }
            match open_thread {
                Some(thread) => bar.continuing(thread.title),
                None => bar,
            }
        });
        let subscription = cx.subscribe_in(&bar, window, move |this, _, event, window, cx| {
            this.command_bar = None;
            if let Some(focus) = restore.as_ref() {
                window.focus(focus, cx);
            }
            match event {
                CommandBarEvent::Run(command) => this.run(command, window, cx),
                CommandBarEvent::Ask(request) => this.ask_in_new_thread(request, window, cx),
                CommandBarEvent::Continue(request) => this.ask_in_open_thread(request, window, cx),
                CommandBarEvent::Dismissed => {}
            }
            cx.notify();
        });
        let focus = bar.focus_handle(cx);
        window.focus(&focus, cx);
        self.command_bar = Some((bar, subscription));
        cx.notify();
    }

    fn open_dialog(&mut self, dialog: Entity<Dialog>, window: &mut Window, cx: &mut Context<Self>) {
        let restore = window.focused(cx);
        let subscription = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, _: &DismissEvent, window, cx| {
                this.dialog = None;
                if let Some(focus) = restore.as_ref() {
                    window.focus(focus, cx);
                }
                cx.notify();
            },
        );
        dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
        self.dialog = Some((dialog, subscription));
        cx.notify();
    }

    /// Shows `message` in a dialog with one button.
    pub fn show_error(&mut self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| {
            Dialog::new("Something went wrong", cx)
                .body(message)
                .action("OK", ButtonKind::Primary, |_, _| {}, cx)
        });
        self.open_dialog(dialog, window, cx);
    }

    /// On a page with no layers: one line and three ways to start, centered
    /// on the part of the canvas the right panel does not cover
    /// (`covered_right` wide) (DESIGN.md §8, empty states).
    fn render_empty_page(
        &self,
        covered_right: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let editor = self.session.read(cx).editor();
        let page = editor.actor(editor.you())?.page;
        if !editor.document().children(page).is_empty() {
            return None;
        }
        let quiet = |id: &'static str, label: &'static str| {
            crate::components::Button::new(id, label).kind(ButtonKind::Quiet)
        };
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right(covered_right)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(metrics::SPACE_2)
                        .occlude()
                        .type_style(crate::theme::TypeStyle::Body)
                        .text_color(Theme::of(cx).colors().text_2)
                        .child(crate::components::Mark::new(metrics::MARK_EMPTY))
                        .child("This page is empty.")
                        .child(
                            div()
                                .flex()
                                .gap(metrics::SPACE_1)
                                .child(quiet("empty-frame", "Draw a frame").on_click(
                                    cx.listener(|this, _, _, cx| this.select_tool(Tool::Frame, cx)),
                                ))
                                .child(quiet("empty-import", "Import…").on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.run_command("file.import", window, cx)
                                    },
                                )))
                                .child(quiet("empty-ask", "Ask Claude").on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.run_command("thread.new", window, cx)
                                    },
                                ))),
                        ),
                ),
        )
    }

    /// Opens the find bar, or focuses it when it is open.
    /// Shows the design check panel where the find bar goes.
    fn open_design_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        if let Some((check, _)) = &self.check {
            window.focus(&check.focus_handle(cx), cx);
            return;
        }
        let check = cx.new(|cx| DesignCheck::new(self.session.clone(), cx));
        let events = cx.subscribe_in(&check, window, |this, _, event, window, cx| {
            match event {
                CheckEvent::Closed => {
                    this.check = None;
                    window.focus(&this.canvas.focus_handle(cx), cx);
                }
                CheckEvent::Ask(request) => {
                    let request = request.clone();
                    this.show_agent(window, cx).update(cx, |threads, cx| {
                        threads.start_thread(crate::agent::Origin::CommandBar, request, window, cx)
                    });
                }
            }
            cx.notify();
        });
        window.focus(&check.focus_handle(cx), cx);
        self.check = Some((check, events));
        cx.notify();
    }

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.check = None;
        if let Some((find, _)) = &self.find {
            find.update(cx, |find, cx| find.focus(window, cx));
            return;
        }
        let find = cx.new(|cx| FindBar::new(self.session.clone(), window, cx));
        let events = cx.subscribe_in(&find, window, |this, _, event, window, cx| match event {
            FindEvent::Closed => {
                this.find = None;
                this.focus_region(Region::Canvas, window, cx);
                cx.notify();
            }
            FindEvent::Notice(kind, text) => this.show_toast(*kind, text.clone(), cx),
        });
        find.update(cx, |find, cx| find.focus(window, cx));
        self.find = Some((find, events));
        cx.notify();
    }

    fn open_tool_variants(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        let variants: Vec<Tool> = Tool::ALL
            .into_iter()
            .filter(|candidate| candidate.shares_slot_with(tool))
            .collect();
        if variants.len() < 2 {
            return;
        }
        let entity = cx.entity();
        let active = self.tool;
        let menu = Menu::build(window, cx, move |mut menu| {
            for variant in &variants {
                let entity = entity.clone();
                let variant = *variant;
                menu = menu
                    .item(variant.name(), move |_, cx| {
                        entity.update(cx, |workspace, cx| workspace.select_tool(variant, cx))
                    })
                    .icon(variant.icon())
                    .checked(variant == active);
                if let Some(keys) = variant.shortcut() {
                    menu = menu.shortcut(keys);
                }
            }
            menu
        });
        let position = window.mouse_position();
        self.tool_menu.open(
            menu,
            Some(position),
            window,
            cx,
            |workspace: &mut Workspace| &mut workspace.tool_menu,
        );
    }

    fn render_left_panel(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let share = self.layers_share;
        let editor = self.session.read(cx).editor();
        let can_undo = editor.history().can_undo(editor.you());
        let can_redo = editor.history().can_redo(editor.you());
        div()
            .id("left-panel")
            .role(Role::Region)
            .aria_label("Layers and history")
            .flex()
            .flex_col()
            .w(self.left_width)
            .h_full()
            .key_context(keymap::PANEL_CONTEXT)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h(relative(share))
                    .min_h(metrics::ROW_HEIGHT * 3.)
                    .relative()
                    .child(
                        PanelSection::new("Layers")
                            .modes(&["Layers", "Assets"], usize::from(self.showing_assets), {
                                let workspace = cx.entity();
                                move |mode, window, cx| {
                                    let id = if mode == 1 {
                                        "panels.assets"
                                    } else {
                                        "panels.layers"
                                    };
                                    workspace
                                        .update(cx, |this, cx| this.run_command(id, window, cx))
                                }
                            })
                            .when(self.libraries.read(cx).update_count() > 0, |this| {
                                this.mark_mode(1, colors.accent)
                            })
                            .first()
                            .flush(),
                    )
                    .child(div().flex_1().min_h_0().map(|this| {
                        if self.showing_assets {
                            this.child(self.assets.clone())
                        } else {
                            this.child(self.layers.clone())
                        }
                    }))
                    .children(self.render_region_ring(Region::Layers, window, cx)),
            )
            .child(Splitter::horizontal("layers-history").on_drag(cx.listener(
                |this, y: &Pixels, window, cx| {
                    let top = metrics::TOP_BAR_HEIGHT;
                    let height = window.viewport_size().height - top;
                    this.layers_share = ((*y - top) / height).clamp(0.2, 0.85);
                    cx.notify();
                },
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .relative()
                    .flex_1()
                    .min_h(metrics::ROW_HEIGHT * 3.)
                    .child(
                        PanelSection::new("History")
                            .first()
                            .flush()
                            .action(
                                crate::components::IconButton::new(
                                    "undo",
                                    crate::icons::Icon::Undo,
                                    "Undo",
                                )
                                .shortcut("cmd-z")
                                .disabled(!can_undo)
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.run_command("history.undo", window, cx)
                                    },
                                )),
                            )
                            .action(
                                crate::components::IconButton::new(
                                    "redo",
                                    crate::icons::Icon::Redo,
                                    "Redo",
                                )
                                .shortcut("cmd-shift-z")
                                .disabled(!can_redo)
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.run_command("history.redo", window, cx)
                                    },
                                )),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(self.history.clone()))
                    .children(self.render_region_ring(Region::History, window, cx)),
            )
            .bg(colors.surface)
    }

    /// The right panel: its title row of modes, then the Inspector or the
    /// Agent tab at full height.
    fn render_right_panel(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let agent_shown = self.showing_agent;
        let current = match self.inspector.read(cx).mode() {
            _ if agent_shown => 2,
            InspectorMode::Design => 0,
            InspectorMode::Prototype => 1,
        };
        let workspace = cx.entity();
        let mut modes = PanelSection::new("Design")
            .modes(
                &["Design", "Prototype", "Agent"],
                current,
                move |mode, window, cx| {
                    workspace.update(cx, |this, cx| match mode {
                        0 => this.show_inspector(InspectorMode::Design, window, cx),
                        1 => this.show_inspector(InspectorMode::Prototype, window, cx),
                        _ => this.run_command("panels.agent", window, cx),
                    })
                },
            )
            .last_mode_apart()
            .first()
            .flush();
        if self.agent.read(cx).needs_attention() {
            modes = modes.mark_mode(2, PresenceColor::Agent.fill());
        }
        let region = if agent_shown {
            Region::Thread
        } else {
            Region::Inspector
        };
        div()
            .id("right-panel")
            .role(Role::Region)
            .aria_label(["Design", "Prototype", "Agent"][current])
            .flex()
            .flex_col()
            .w(self.right_width)
            .h_full()
            .key_context(keymap::PANEL_CONTEXT)
            .bg(colors.surface)
            .child(modes)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // Hidden, not dropped: the inspector still closes its
                    // popovers and the canvas handles that go with them.
                    .child(
                        div()
                            .size_full()
                            .when(agent_shown, |this| this.hidden())
                            .child(self.inspector.clone()),
                    )
                    .when(agent_shown, |this| this.child(self.threads.clone()))
                    .children(self.render_region_ring(region, window, cx)),
            )
    }

    fn render_region_ring(
        &self,
        region: Region,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let handle = self.region_handle(region, cx);
        // Only a region reached with F6 shows the ring, until the pointer is
        // used or focus moves elsewhere.
        if self.keyboard_region != Some(region) || !handle.is_focused(window) {
            return None;
        }
        let colors = Theme::of(cx).colors();
        Some(
            div()
                .absolute()
                .inset_0()
                .border(metrics::HAIRLINE)
                .border_color(colors.accent)
                .child(
                    div()
                        .size_full()
                        .border(metrics::FOCUS_RING)
                        .border_color(colors.accent_wash),
                ),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let openness = self.panel_openness(window, cx);
        let overlay = window.viewport_size().width < metrics::OVERLAY_BREAKPOINT;
        let left_width = self.left_width * openness;
        let right_width = self.right_width * openness;
        let covered = if overlay { right_width } else { px(0.) };
        self.canvas
            .update(cx, |canvas, _| canvas.set_covered_right(covered));

        let left = div()
            .relative()
            .flex_none()
            .h_full()
            .w(left_width)
            .overflow_hidden()
            .child(self.render_left_panel(window, cx));
        let left_edge =
            Splitter::vertical("left-edge").on_drag(cx.listener(|this, x: &Pixels, _, cx| {
                this.left_width = (*x).clamp(metrics::LEFT_PANEL_MIN, metrics::LEFT_PANEL_MAX);
                cx.notify();
            }));
        // Where the hairline is left is kept app-wide, as the window's
        // place is: it suits this machine's screen, not one project.
        let right_edge = Splitter::vertical("right-edge")
            .on_drag(cx.listener(|this, x: &Pixels, window, cx| {
                this.right_width = (window.viewport_size().width - *x)
                    .clamp(metrics::RIGHT_PANEL_WIDTH, metrics::RIGHT_PANEL_MAX);
                cx.notify();
            }))
            .on_release({
                let workspace = cx.weak_entity();
                move |_, cx| {
                    if let Some(workspace) = workspace.upgrade() {
                        let width = f32::from(workspace.read(cx).right_width);
                        crate::settings::Settings::change(cx, |settings| {
                            settings.right_panel_width = width
                        });
                    }
                }
            });
        let right = div()
            .flex()
            .flex_none()
            .h_full()
            .when(openness > 0., |this| this.child(right_edge))
            .child(
                div()
                    .relative()
                    .h_full()
                    .w(right_width)
                    .overflow_hidden()
                    .child(self.render_right_panel(window, cx)),
            );

        let toolbar = Toolbar::new(self.tool, self.remembered_tools.clone())
            .menu_open(self.tool_menu.is_open())
            // Read the current tool now, not at render time, so a quick
            // second click on the active slot still offers its variants.
            .on_click(cx.listener(|this, tool: &Tool, window, cx| {
                if this.tool.shares_slot_with(*tool) {
                    this.open_tool_variants(*tool, window, cx)
                } else {
                    this.select_tool(*tool, cx)
                }
            }));
        let canvas_region = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.canvas.clone())
            .children(self.render_region_ring(Region::Canvas, window, cx))
            .children(self.render_empty_page(covered, cx))
            .children(self.find.as_ref().map(|(find, _)| {
                div()
                    .absolute()
                    .top(metrics::SPACE_2)
                    .right(if overlay {
                        right_width + metrics::SPACE_2
                    } else {
                        metrics::SPACE_2
                    })
                    .child(find.clone())
            }))
            .children(self.check.as_ref().map(|(check, _)| {
                div()
                    .absolute()
                    .top(metrics::SPACE_2)
                    .right(if overlay {
                        right_width + metrics::SPACE_2
                    } else {
                        metrics::SPACE_2
                    })
                    .child(check.clone())
            }))
            .child(
                div()
                    .absolute()
                    .bottom(metrics::SPACE_4)
                    .left_0()
                    // Over a narrow window the right panel covers part of the
                    // canvas; center on what stays visible.
                    .right(if overlay { right_width } else { px(0.) })
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .children(
                        self.toast
                            .clone()
                            .map(|(id, kind, text)| Toast::new(id, kind, text)),
                    )
                    .child(toolbar),
            );

        let body = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .child(left)
            .when(openness > 0., |this| this.child(left_edge))
            .child(canvas_region)
            .map(|this| {
                if overlay {
                    // Presses on the panel must not reach the canvas under it.
                    this.child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .bottom_0()
                            .occlude()
                            .child(right),
                    )
                } else {
                    this.child(right)
                }
            });

        div()
            .id("workspace")
            .key_context(keymap::ROOT_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_run_command))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.keyboard_region = None))
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.surface)
            .text_color(colors.text)
            .docked(Theme::of(cx))
            .child(self.render_top_bar(window, cx))
            .children(project_window::tab_strip(window, cx))
            .child(body)
            .children(self.command_bar.as_ref().map(|(bar, _)| {
                let bar = bar.clone();
                div()
                    .absolute()
                    .top(metrics::SPACE_7)
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(div().child(bar).on_mouse_down_out(cx.listener(
                        |this, _, window, cx| {
                            if this.command_bar.take().is_some() {
                                window.focus(&this.canvas.focus_handle(cx), cx);
                                cx.notify();
                            }
                        },
                    )))
            }))
            .children(
                self.tool_menu
                    .render(cx, |workspace: &mut Workspace| &mut workspace.tool_menu),
            )
            .children(self.dialog.as_ref().map(|(dialog, _)| dialog.clone()))
            .child(
                // Drawn as nothing: a screen reader says it when it changes.
                div()
                    .id("announcer")
                    .role(Role::Status)
                    .aria_label(self.announcement.clone())
                    .a11y_synthetic_children(|builder| {
                        builder.parent_node().set_live(accesskit::Live::Polite)
                    })
                    .absolute()
                    .size_0(),
            )
    }
}
