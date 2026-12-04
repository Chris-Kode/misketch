//! The Agent tab of the right panel (DESIGN.md §6 *Right panel*, §8
//! *Thread row* to *Thread commands*): the project's conversations with
//! Claude, kept and many.
//!
//! Two views share one 28px header and one composer: the list of threads
//! and one open thread. The tab runs every `thread.*` command
//! ([`ThreadsPanel::run_command`]); its own controls run the same code with
//! the thread as an argument. The workspace starts threads from elsewhere
//! (the command bar) with [`ThreadsPanel::start_thread`] and
//! [`ThreadsPanel::continue_open_thread`], and learns which thread is open
//! with [`ThreadsPanel::open_thread`]. What only the workspace can do
//! (dialogs, toasts, the history and the canvas) comes out as
//! [`ThreadsEvent`]s.
//!
//! The parts live in their own files: the list ([`list`]), the open thread
//! ([`open`]), the messages it shares with the comment popover
//! ([`transcript`]) with their steps line ([`steps`]), the composer with what a message carries
//! ([`composer`]) and its layer picker ([`picker`]).

mod composer;
mod list;
mod open;
mod picker;
mod steps;
mod transcript;

use std::time::Duration;

use gpui::{
    App, Context, DragMoveEvent, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable,
    IntoElement, MouseButton, MouseDownEvent, Pixels, Point, Role, ScrollHandle, SharedString,
    Subscription, Task, WeakEntity, Window, div, prelude::*,
};
use misketch_editor::{CommentId, RunId};
use serde_json::Value;

pub(super) use self::composer::{Composer, ComposerEvent};
pub(super) use self::transcript::{Transcript, said_message};
use crate::{
    agent::{
        self, Agent, AgentEvent, Origin, QueuedId, Request, ThreadId, ThreadStatus, ThreadSummary,
    },
    commands,
    components::{
        Button, ButtonKind, Dialog, IconButton, Menu, MenuSlot, TextInput, TextInputEvent,
        row::rename_field,
    },
    icons::Icon,
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// Binds the Agent tab's keys (the list's, a thumbnail's). Call once
/// at startup.
pub fn bind_keys(cx: &mut App) {
    list::bind_keys(cx);
    composer::bind_keys(cx);
}

/// What the Agent tab asks its owner to do.
pub enum ThreadsEvent {
    /// Show this run in the history panel (`view in history`).
    RevealRun(RunId),
    /// Move the view to this comment's pin and open it (`Show comment`).
    ShowComment(CommentId),
    /// Open the MCP servers settings.
    OpenMcpSettings,
    /// Review what the project would run (`mcp.review`).
    ReviewProjectCommands,
    /// Show this dialog (deleting a thread).
    OpenDialog(Entity<Dialog>),
    /// Report a problem in a toast (an image that cannot go with a message).
    Notice(SharedString),
}

/// One of the requests a person can send about the selection in one click
/// (`thread.quick_action`, DESIGN.md §10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuickAction {
    RenameLayers,
    TidyLayout,
    MakeResponsive,
    Variations,
}

impl QuickAction {
    /// The action named by a command's `action` argument.
    fn named(name: &str) -> Option<Self> {
        match name {
            "rename_layers" => Some(Self::RenameLayers),
            "tidy_layout" => Some(Self::TidyLayout),
            "make_responsive" => Some(Self::MakeResponsive),
            "variations" => Some(Self::Variations),
            _ => None,
        }
    }

    /// The request it sends, as the person's message.
    fn request(self) -> &'static str {
        match self {
            Self::RenameLayers => "Rename these layers by what they show.",
            Self::TidyLayout => {
                "Tidy the layout of these layers: align them and even out the spacing."
            }
            Self::MakeResponsive => "Make this responsive with auto layout and constraints.",
            Self::Variations => {
                "Make 3 variations of this, each taking a different direction. Duplicate it \
                 beside the original with a gap, name the copies “<its name> · variation A”, \
                 “… variation B” and “… variation C”, change only the copies, and tell me how \
                 they differ. I keep one with Keep this variation."
            }
        }
    }
}

/// Which view the region shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// The list of threads.
    List,
    /// One thread, open.
    Thread(ThreadId),
    /// An empty open thread (`thread.new`), kept once its first message is
    /// sent.
    Draft,
}

/// A title being renamed in place, in the list or the title row.
struct Renaming {
    thread: ThreadId,
    input: Entity<TextInput>,
    _subscription: Subscription,
}

/// The Agent tab of one project window. See the module documentation.
pub struct ThreadsPanel {
    session: Entity<Session>,
    agent: Entity<Agent>,
    shown: Shown,
    /// The list's selected row: the thread opened last, or the keyboard
    /// highlight.
    highlighted: Option<ThreadId>,
    /// The row under the pointer.
    hovered: Option<ThreadId>,
    /// The list's order when last drawn, kept while a row is hovered,
    /// renamed or has its menu open, so rows do not move under the pointer.
    list_order: Vec<ThreadId>,
    renaming: Option<Renaming>,
    /// The thread a row's click just opened: the second click of a
    /// double-click lands on the open thread and renames it in the list.
    opened_by_click: Option<ThreadId>,
    /// The open menu (a row's, or the open thread's More), and its thread.
    menu: MenuSlot,
    menu_thread: Option<ThreadId>,
    composer: Entity<Composer>,
    focus_handle: FocusHandle,
    list_scroll: ScrollHandle,
    messages_scroll: ScrollHandle,
    /// Message count and reply length at the last draw, to keep the open
    /// thread scrolled to the newest text while it streams.
    seen: (usize, usize),
    _subscriptions: Vec<Subscription>,
    _ticking: Task<()>,
}

impl EventEmitter<ThreadsEvent> for ThreadsPanel {}

impl Focusable for ThreadsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ThreadsPanel {
    /// The Agent tab of `session`'s project, showing the list.
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let agent = Agent::for_session(&session, cx);
        let choice = agent::new_thread_choice(cx);
        let composer = cx.new(|cx| Composer::new(session.clone(), choice, window, cx));
        let composing = cx.subscribe_in(&composer, window, Self::on_composer_event);
        let threads = cx.observe(&agent, |this, _, cx| this.agent_changed(cx));
        // Streamed text shows only in the open thread.
        let streaming = cx.subscribe(&agent, |this, _, event: &AgentEvent, cx| {
            if let AgentEvent::ReplyGrew(id) = event
                && this.open_id() == Some(*id)
            {
                this.follow_newest(cx);
                cx.notify();
            }
        });
        // The empty list offers quick actions while something is selected.
        let selecting = cx.subscribe(&session, |this, _, event: &SessionEvent, cx| {
            if matches!(event, SessionEvent::Selection(_)) && this.open_id().is_none() {
                cx.notify();
            }
        });
        // Status lines count seconds while threads work.
        let ticking = cx.spawn(async move |panel: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = panel.update(cx, |panel, cx| {
                    if panel.agent.read(cx).is_working() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            session,
            agent,
            shown: Shown::List,
            highlighted: None,
            hovered: None,
            list_order: Vec::new(),
            renaming: None,
            opened_by_click: None,
            menu: MenuSlot::default(),
            menu_thread: None,
            composer,
            focus_handle: cx.focus_handle().tab_stop(true),
            list_scroll: ScrollHandle::new(),
            messages_scroll: ScrollHandle::new(),
            seen: (0, 0),
            _subscriptions: vec![composing, threads, streaming, selecting],
            _ticking: ticking,
        }
    }

    /// Runs a `thread.*` command (DESIGN.md §8, *Thread commands*).
    /// `thread.stop`, `thread.rename`, `thread.delete`, `thread.retry`,
    /// `thread.dismiss` and `thread.cancel_queued` act on the thread in a
    /// `thread` argument, else the open thread, else the list's selected
    /// row; `thread.rename` renames at once with a `name` argument,
    /// otherwise in place; `thread.cancel_queued` removes the queued message
    /// its `message` argument names (the id its Cancel button carries),
    /// else the last one. Other ids are ignored.
    pub fn run_command(
        &mut self,
        command: &RunCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let arguments = command.arguments();
        let target = self.target(&arguments);
        match command.id.as_ref() {
            "thread.new" => self.show_draft(window, cx),
            "thread.next" => self.show_next(window, cx),
            "thread.list" => self.show_list(window, cx),
            "thread.stop" => {
                if let Some(id) = target {
                    self.agent.update(cx, |agent, cx| agent.stop(id, cx));
                }
            }
            "thread.rename" => match (target, arguments.get("name").and_then(Value::as_str)) {
                (Some(id), Some(name)) => self
                    .agent
                    .update(cx, |agent, cx| agent.rename(id, name, cx)),
                (Some(id), None) => self.start_rename(id, window, cx),
                (None, _) => {}
            },
            "thread.delete" => {
                if let Some(id) = target {
                    self.confirm_delete(id, cx);
                }
            }
            "thread.retry" => {
                if let Some(id) = target {
                    self.agent.update(cx, |agent, cx| agent.retry(id, cx));
                }
            }
            "thread.dismiss" => {
                if let Some(id) = target {
                    self.agent
                        .update(cx, |agent, cx| agent.dismiss_question(id, cx));
                }
            }
            "thread.cancel_queued" => {
                if let Some(id) = target {
                    let queued = arguments
                        .get("message")
                        .and_then(Value::as_u64)
                        .map(QueuedId);
                    self.agent
                        .update(cx, |agent, cx| agent.cancel_queued(id, queued, cx));
                }
            }
            "thread.ask_about_selection" => {
                self.show_draft(window, cx);
                self.composer
                    .update(cx, |composer, cx| composer.show_selection(cx));
            }
            "thread.example" => {
                let words = commands::example_requests()
                    .find(|(_, example)| {
                        serde_json::from_str::<Value>(example).is_ok_and(|it| it == arguments)
                    })
                    .map(|(words, _)| words);
                if let Some(words) = words {
                    self.composer
                        .update(cx, |composer, cx| composer.suggest(words, window, cx));
                }
            }
            "thread.quick_action" => {
                let action = arguments
                    .get("action")
                    .and_then(Value::as_str)
                    .and_then(QuickAction::named);
                if let Some(action) = action {
                    let selection = self.selection(cx);
                    let editor = self.session.read(cx).editor();
                    let request = Request::about(editor, &selection, action.request());
                    // A quick action is a command, run from a menu or the
                    // command bar, never typed into the composer.
                    self.start_thread(Origin::CommandBar, request, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Starts a new thread from `origin` with `request` and shows it, so
    /// the request and its reply are in view. Nothing happens for an empty
    /// request.
    pub fn start_thread(
        &mut self,
        origin: Origin,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let started = self
            .agent
            .update(cx, |agent, cx| agent.start_thread(origin, request, cx));
        if let Some(id) = started {
            self.show(id, window, cx);
        }
    }

    /// Sends `request` in the open thread (queued there while it works) and
    /// keeps it in view. With the list or an empty new thread shown there is
    /// no open thread, so it starts a new one from `origin`.
    pub fn continue_open_thread(
        &mut self,
        origin: Origin,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.open_id() {
            Some(id) => {
                self.agent
                    .update(cx, |agent, cx| agent.send(id, request, cx));
                self.show(id, window, cx);
            }
            None => self.start_thread(origin, request, window, cx),
        }
    }

    /// The open thread, for the command bar's `in <thread title>`; `None`
    /// while the list or an empty new thread is shown.
    pub fn open_thread(&self, cx: &App) -> Option<ThreadSummary> {
        let id = self.open_id()?;
        self.agent.read(cx).summary_of(id, cx)
    }

    /// Opens thread `id` (from the list, a comment or the command bar).
    /// Nothing happens if there is no such thread.
    pub fn show(&mut self, id: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent.read(cx).summary_of(id, cx).is_none() {
            return;
        }
        self.highlighted = Some(id);
        self.set_shown(Shown::Thread(id), window, cx);
    }

    fn show_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.open_id() {
            self.highlighted = Some(id);
        }
        self.set_shown(Shown::List, window, cx);
        window.focus(&self.focus_handle, cx);
    }

    fn show_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_shown(Shown::Draft, window, cx);
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Opens the thread after the open one in list order (from the list,
    /// the first), wrapping.
    fn show_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let order: Vec<ThreadId> = self
            .agent
            .read(cx)
            .threads(cx)
            .iter()
            .map(|summary| summary.id)
            .collect();
        let next = match self
            .open_id()
            .and_then(|id| order.iter().position(|row| *row == id))
        {
            Some(index) => order.get((index + 1) % order.len()),
            None => order.first(),
        };
        if let Some(id) = next.copied() {
            self.show(id, window, cx);
        }
    }

    fn set_shown(&mut self, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            self.seen = (0, 0);
            // A row that goes away under the pointer gets no hover end.
            self.hovered = None;
            self.cancel_rename(window, cx);
            // The list is one tab stop; an open thread is reached by its
            // controls.
            self.focus_handle = self.focus_handle.clone().tab_stop(shown == Shown::List);
        }
        self.follow_newest(cx);
        cx.notify();
    }

    /// The thread open in the region, if one is.
    fn open_id(&self) -> Option<ThreadId> {
        match self.shown {
            Shown::Thread(id) => Some(id),
            Shown::List | Shown::Draft => None,
        }
    }

    /// The thread a command acts on: its `thread` argument, the open
    /// thread, or the list's selected row.
    fn target(&self, arguments: &Value) -> Option<ThreadId> {
        arguments
            .get("thread")
            .and_then(Value::as_u64)
            .map(ThreadId)
            .or(self.open_id())
            .or(self.highlighted.filter(|_| self.shown == Shown::List))
    }

    /// Your selection on the canvas.
    fn selection(&self, cx: &App) -> Vec<misketch_core::NodeId> {
        let editor = self.session.read(cx).editor();
        editor
            .actor(editor.you())
            .map(|you| you.selection.clone())
            .unwrap_or_default()
    }

    fn agent_changed(&mut self, cx: &mut Context<Self>) {
        let agent = self.agent.read(cx);
        if let Some(id) = self.open_id()
            && agent.summary_of(id, cx).is_none()
        {
            // The open thread was deleted.
            self.shown = Shown::List;
            self.focus_handle = self.focus_handle.clone().tab_stop(true);
        }
        self.follow_newest(cx);
        cx.notify();
    }

    fn on_composer_event(
        &mut self,
        _: &Entity<Composer>,
        event: &ComposerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ComposerEvent::Send(request) => match self.open_id() {
                Some(id) => {
                    let request = request.clone();
                    self.agent
                        .update(cx, |agent, cx| agent.send(id, request, cx));
                }
                None => self.start_thread(Origin::ThreadPanel, request.clone(), window, cx),
            },
            ComposerEvent::Chose(choice) => match self.open_id() {
                Some(id) => self.agent.update(cx, |agent, cx| {
                    agent.set_model(id, choice.model, cx);
                    agent.set_thinking(id, choice.thinking, cx);
                }),
                None => agent::choose_for_new_threads(*choice, cx),
            },
            ComposerEvent::Stop => self.run_command(&RunCommand::new("thread.stop"), window, cx),
            ComposerEvent::Cancelled => {}
            ComposerEvent::Notice(text) => cx.emit(ThreadsEvent::Notice(text.clone())),
        }
    }

    /// Turns thread `id`'s title into a field, in its row or the title row.
    fn start_rename(&mut self, id: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(summary) = self.agent.read(cx).summary_of(id, cx) else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text(summary.title, cx);
            input.select_all_text(cx);
            input
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, input, event, window, cx| match event {
                TextInputEvent::Submitted | TextInputEvent::Blurred => {
                    let title = input.read(cx).text().to_owned();
                    this.cancel_rename(window, cx);
                    this.agent
                        .update(cx, |agent, cx| agent.rename(id, &title, cx));
                }
                TextInputEvent::Cancelled => this.cancel_rename(window, cx),
                TextInputEvent::Changed => {}
            },
        );
        let focus = input.focus_handle(cx);
        window.focus(&focus, cx);
        self.renaming = Some(Renaming {
            thread: id,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    /// The field renaming thread `id`, if it is being renamed.
    fn rename_input(&self, id: ThreadId) -> Option<Entity<TextInput>> {
        self.renaming
            .as_ref()
            .filter(|renaming| renaming.thread == id)
            .map(|renaming| renaming.input.clone())
    }

    /// Asks the workspace to show the delete dialog for thread `id`
    /// (DESIGN.md §10). Nothing happens while it works.
    fn confirm_delete(&mut self, id: ThreadId, cx: &mut Context<Self>) {
        let Some(summary) = self.agent.read(cx).summary_of(id, cx) else {
            return;
        };
        if summary.status.is_working() {
            return;
        }
        let removed = match summary.pin {
            Some(_) => "Its messages and its pin are removed",
            None => "Its messages are removed",
        };
        let agent = self.agent.downgrade();
        let dialog = cx.new(|cx| {
            Dialog::new("Delete thread", cx)
                .body(format!(
                    "Delete “{}”? {removed}. The changes Claude made stay in the file and in history.",
                    summary.title
                ))
                .action("Cancel", ButtonKind::Default, |_, _| {}, cx)
                .action(
                    "Delete",
                    ButtonKind::Destructive,
                    move |_, cx| {
                        let _ = agent.update(cx, |agent, cx| agent.delete(id, cx));
                    },
                    cx,
                )
        });
        cx.emit(ThreadsEvent::OpenDialog(dialog));
    }

    /// Opens a thread's menu at `position` (a right-click), or under its
    /// control when `None`.
    fn open_menu(
        &mut self,
        id: ThreadId,
        menu: Entity<Menu>,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu_thread = Some(id);
        self.menu
            .open(menu, position, window, cx, |panel: &mut ThreadsPanel| {
                &mut panel.menu
            });
    }

    /// Whether thread `id`'s menu is open.
    fn menu_open_for(&self, id: ThreadId) -> bool {
        self.menu_thread == Some(id) && self.menu.is_open()
    }

    /// The open menu, drawn where its thread's control is.
    fn render_menu(
        &self,
        id: ThreadId,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.menu_open_for(id) {
            return None;
        }
        Some(
            div().absolute().top(gpui::relative(1.)).right_0().children(
                self.menu
                    .render(cx, |panel: &mut ThreadsPanel| &mut panel.menu),
            ),
        )
    }

    /// The 28px title row: `Threads` and MCP servers in the list; back, the
    /// title and More in an open thread.
    fn render_title_row(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(metrics::SPACE_1)
            .h(metrics::ROW_HEIGHT)
            .pr(metrics::SPACE_1)
            .type_style(TypeStyle::UiStrong)
            .text_color(colors.text);
        let open = match self.shown {
            Shown::List => {
                return row
                    .pl(metrics::PANEL_PADDING)
                    .child(div().flex_1().child("Threads"))
                    .child(
                        IconButton::new("mcp-servers", Icon::Settings, "MCP servers…").on_click(
                            cx.listener(|_, _, _, cx| cx.emit(ThreadsEvent::OpenMcpSettings)),
                        ),
                    )
                    .into_any_element();
            }
            Shown::Thread(id) => self.agent.read(cx).summary_of(id, cx),
            Shown::Draft => None,
        };
        let back = IconButton::new("back", Icon::ChevronLeft, "Back to threads")
            .on_click(cx.listener(|this, _, window, cx| this.show_list(window, cx)));
        let title = match &open {
            Some(summary) => match self.rename_input(summary.id) {
                Some(input) => rename_field(input, cx).into_any_element(),
                None => {
                    let id = summary.id;
                    div()
                        .id("thread-title")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(summary.title.clone())
                        .on_click(
                            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                if event.click_count() >= 2 {
                                    this.start_rename(id, window, cx);
                                }
                            }),
                        )
                        .into_any_element()
                }
            },
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(colors.text_2)
                .child("New thread")
                .into_any_element(),
        };
        let more = open.map(|summary| {
            let id = summary.id;
            div()
                .relative()
                .child(
                    IconButton::new("thread-more", Icon::More, "More")
                        .menu_open(self.menu_open_for(id))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_thread_menu(id, window, cx)
                        })),
                )
                .children(self.render_menu(id, cx))
        });
        row.pl(metrics::SPACE_2)
            .child(back)
            .child(title)
            .children(more)
            .into_any_element()
    }

    /// The line that says the project's commands wait to be allowed
    /// (DESIGN.md §8, *Project commands*).
    fn render_project_commands_notice(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if self.agent.read(cx).waiting_commands().is_empty() {
            return None;
        }
        let colors = *Theme::of(cx).colors();
        Some(
            div()
                .flex()
                .flex_none()
                .gap(metrics::SPACE_1)
                .px(metrics::PANEL_PADDING)
                .py(metrics::SPACE_2)
                .border_b(metrics::HAIRLINE)
                .border_color(colors.rule)
                .child(Icon::Warning.element().text_color(colors.warning))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(metrics::SPACE_1)
                        .min_w_0()
                        .child(
                            div()
                                .id("project-commands-notice")
                                .role(Role::Label)
                                .aria_label(agent::PROJECT_COMMANDS_NOTICE)
                                .type_style(TypeStyle::Body)
                                .text_color(colors.text)
                                .child(agent::PROJECT_COMMANDS_NOTICE),
                        )
                        .child(
                            div().ml(-metrics::SPACE_2).child(
                                Button::new("review-project-commands", "Review…")
                                    .kind(ButtonKind::Quiet)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(ThreadsEvent::ReviewProjectCommands)
                                    })),
                            ),
                        ),
                ),
        )
    }

    /// The open thread's More menu.
    fn open_thread_menu(&mut self, id: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(summary) = self.agent.read(cx).summary_of(id, cx) else {
            return;
        };
        let panel = cx.weak_entity();
        let menu = Menu::build(window, cx, move |menu| {
            let settings = panel.clone();
            let mut menu = thread_items(menu, &summary, &panel);
            if can_stop(&summary) {
                // `⌘.` stops the open thread: this one.
                menu = stop_item(menu, &summary, &panel).shortcut("cmd-.");
            }
            let menu = menu
                .separator()
                .item("Project brief…", |window, cx| {
                    window.dispatch_action(Box::new(RunCommand::new("project.brief")), cx);
                })
                .item("MCP servers…", move |_, cx| {
                    let _ = settings.update(cx, |_, cx| cx.emit(ThreadsEvent::OpenMcpSettings));
                })
                .separator();
            delete_item(menu, &summary, &panel)
        });
        self.open_menu(id, menu, None, window, cx);
    }

    /// Whether the open thread is working.
    fn is_working(&self, cx: &App) -> bool {
        self.open_thread(cx)
            .is_some_and(|summary| summary.status.is_working())
    }

    /// The composer's placeholder for the view shown (DESIGN.md §8,
    /// *Composer*).
    fn placeholder(&self, cx: &App) -> &'static str {
        match self.shown {
            Shown::List => "Ask Claude in a new thread · @ tags a layer",
            Shown::Thread(_) if self.is_working(cx) => "Ask after this run · @ tags a layer",
            Shown::Thread(_) | Shown::Draft => "Ask Claude · @ tags a layer",
        }
    }
}

impl Render for ThreadsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let view = self
            .open_id()
            .and_then(|id| self.agent.read(cx).thread(id, cx));
        let (choice, reported_model) = match view {
            Some(view) => (view.choice, view.reported_model),
            None => (agent::new_thread_choice(cx), None),
        };
        let placeholder = self.placeholder(cx);
        let busy = self.is_working(cx);
        self.composer.update(cx, |composer, cx| {
            composer.set_context(placeholder, choice, busy, cx);
            composer.set_reported_model(reported_model, cx);
        });
        // The list's keys belong to the list alone, not to the composer
        // under it: the list takes the focus handle while it shows.
        let body = match self.shown {
            Shown::List => div()
                .id("thread-list-region")
                .track_focus(&self.focus_handle)
                .key_context(list::KEY_CONTEXT)
                .on_action(cx.listener(Self::select_next))
                .on_action(cx.listener(Self::select_previous))
                .on_action(cx.listener(Self::open_selected))
                .on_action(cx.listener(Self::rename_selected))
                .on_action(cx.listener(Self::delete_selected))
                .on_action(cx.listener(Self::open_selected_menu))
                .size_full()
                .child(self.render_list(cx))
                .into_any_element(),
            Shown::Thread(_) | Shown::Draft => self.render_open(cx).into_any_element(),
        };
        div()
            .id("threads")
            .when(self.shown != Shown::List, |this| {
                this.track_focus(&self.focus_handle)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    let opened = this.opened_by_click.take();
                    if event.click_count >= 2
                        && let Some(id) = opened.filter(|id| this.shown == Shown::Thread(*id))
                    {
                        this.show_list(window, cx);
                        this.start_rename(id, window, cx);
                    }
                }),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    let over = event.bounds.contains(&event.event.position);
                    let paths = event.drag(cx).paths().to_vec();
                    this.composer
                        .update(cx, |composer, cx| composer.drag_moved(&paths, over, cx));
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                let paths = paths.paths().to_vec();
                this.composer
                    .update(cx, |composer, cx| composer.drop_files(&paths, cx));
            }))
            .size_full()
            .flex()
            .flex_col()
            .text_color(colors.text)
            .child(self.render_title_row(cx))
            .children(self.render_project_commands_notice(cx))
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .child(
                div()
                    .flex_none()
                    .px(metrics::PANEL_PADDING)
                    .pb(metrics::SPACE_3)
                    .child(self.composer.clone()),
            )
    }
}

/// What runs cost, in mono under the list or a thread's messages (DESIGN.md
/// §8, *Usage*).
fn usage_line(words: String, cx: &App) -> gpui::Stateful<gpui::Div> {
    let colors = Theme::of(cx).colors();
    div()
        .id("usage")
        .role(Role::Label)
        .aria_label(words.clone())
        .type_style(TypeStyle::Label)
        .text_color(colors.text_2)
        .child(words)
}

/// The items every thread menu starts with: Rename, Show comment (for a
/// pinned thread) and Follow (while its actor is in the file).
fn thread_items(menu: Menu, summary: &ThreadSummary, panel: &WeakEntity<ThreadsPanel>) -> Menu {
    let id = summary.id;
    let mut menu = menu.item("Rename", run_for(panel, "thread.rename", id));
    if let Some(comment) = summary.pin {
        let show = panel.clone();
        menu = menu.item("Show comment", move |_, cx| {
            let _ = show.update(cx, |_, cx| cx.emit(ThreadsEvent::ShowComment(comment)));
        });
    }
    if summary.can_follow {
        let follow = panel.clone();
        menu = menu.item("Follow", move |_, cx| {
            let _ = follow.update(cx, |this, cx| {
                this.agent.update(cx, |agent, cx| agent.follow(id, cx))
            });
        });
    }
    menu
}

/// Whether Stop applies to a thread: it works or waits.
fn can_stop(summary: &ThreadSummary) -> bool {
    matches!(
        summary.status,
        ThreadStatus::Working(_) | ThreadStatus::Waiting
    )
}

/// Adds *Stop* for the thread. Call only when [`can_stop`].
fn stop_item(menu: Menu, summary: &ThreadSummary, panel: &WeakEntity<ThreadsPanel>) -> Menu {
    menu.item("Stop", run_for(panel, "thread.stop", summary.id))
}

/// Ends a thread menu with *Delete thread…*, disabled while it works.
fn delete_item(menu: Menu, summary: &ThreadSummary, panel: &WeakEntity<ThreadsPanel>) -> Menu {
    menu.item(
        "Delete thread…",
        run_for(panel, "thread.delete", summary.id),
    )
    .disabled(summary.status.is_working())
}

/// A menu handler that runs the thread command `command` for thread `id`.
fn run_for(
    panel: &WeakEntity<ThreadsPanel>,
    command: &'static str,
    id: ThreadId,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let panel = panel.clone();
    move |window, cx| {
        let command = RunCommand::with_arguments(command, serde_json::json!({ "thread": id.0 }));
        let _ = panel.update(cx, |this, cx| this.run_command(&command, window, cx));
    }
}
