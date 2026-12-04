//! The command bar (DESIGN.md §6, §8): `cmd-K`, floating at the top center,
//! 560px wide. One 40px field, then up to eight result rows (label, id in
//! mono, shortcut); the last row always asks Claude: `↩` in a new thread,
//! `⌘↩` (or the row clicked with ⌘ held) in the thread open in the Agent
//! tab, if one is.

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, Global, HighlightStyle, IntoElement,
    KeyBinding, Role, SharedString, StyledText, Subscription, Window, actions, div, prelude::*,
};

use crate::{
    components::{
        popover::appear,
        text_input::{TextInput, TextInputEvent},
    },
    fuzzy::fuzzy_match,
    icons::Icon,
    keymap,
    keymap::RunCommand,
    seams::CommandInfo,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
};

actions!(
    command_bar,
    [SelectNextResult, SelectPreviousResult, AskInOpenThread]
);

const KEY_CONTEXT: &str = "CommandBar";

/// How many of the commands you ran last lead an empty command bar.
const RECENT_SHOWN: usize = 3;

/// What an empty command bar offers about a selection, after the recent
/// commands: ids with their JSON arguments (DESIGN.md §8, *Command bar*).
const ABOUT_SELECTION: &[(&str, &str)] = &[
    ("thread.ask_about_selection", keymap::NO_ARGUMENTS),
    ("layer.rename", keymap::NO_ARGUMENTS),
    ("layer.duplicate", keymap::NO_ARGUMENTS),
    ("layer.group", keymap::NO_ARGUMENTS),
    ("auto_layout.add", keymap::NO_ARGUMENTS),
    ("component.create", keymap::NO_ARGUMENTS),
    ("clipboard.copy_as", r#"{"format":"png"}"#),
];

/// The commands run from the command bar, latest first, for as long as the
/// app runs.
#[derive(Default)]
struct Recent(Vec<RunCommand>);

impl Global for Recent {}

/// Binds result navigation. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNextResult, context),
        KeyBinding::new("up", SelectPreviousResult, context),
        KeyBinding::new("ctrl-n", SelectNextResult, context),
        KeyBinding::new("ctrl-p", SelectPreviousResult, context),
        // ⌘ on macOS, Ctrl elsewhere, as `cmd` in the keymap's notation.
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-enter"
            } else {
                "ctrl-enter"
            },
            AskInOpenThread,
            context,
        ),
    ]);
}

/// What the command bar asks its owner to do. It closes itself after each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandBarEvent {
    /// Run this command id.
    Run(RunCommand),
    /// Start a new thread with this request.
    Ask(SharedString),
    /// Send this request in the thread open in the Agent tab (a new
    /// thread when none is open).
    Continue(SharedString),
    /// Closed without choosing (Esc or a click outside).
    Dismissed,
}

struct Result {
    command: CommandInfo,
    positions: Vec<usize>,
}

/// The command bar's state: the typed text, ranked results and the
/// highlighted row. Create with `cx.new(|cx| CommandBar::new(commands, window,
/// cx))` when opened; drop it on any [`CommandBarEvent`].
pub struct CommandBar {
    input: gpui::Entity<TextInput>,
    commands: Vec<CommandInfo>,
    results: Vec<Result>,
    highlighted: usize,
    /// The title of the thread open in the Agent tab, which ⌘↩
    /// continues.
    open_thread: Option<SharedString>,
    /// Whether you have layers selected.
    selection: bool,
    _subscription: Subscription,
}

impl EventEmitter<CommandBarEvent> for CommandBar {}

impl Focusable for CommandBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl CommandBar {
    /// A command bar over `commands` (the catalog), with an empty query.
    pub fn new(commands: Vec<CommandInfo>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_placeholder("Run a command or ask Claude");
            input
        });
        let subscription = cx.subscribe_in(&input, window, Self::on_input_event);
        let mut bar = Self {
            input,
            commands,
            results: Vec::new(),
            highlighted: 0,
            open_thread: None,
            selection: false,
            _subscription: subscription,
        };
        bar.update_results(cx);
        bar
    }

    /// Lets ⌘ turn the Ask Claude row into continuing the thread titled
    /// `title`, open in the Agent tab. Without it (the list is shown)
    /// ⌘ changes nothing.
    pub fn continuing(mut self, title: impl Into<SharedString>) -> Self {
        self.open_thread = Some(title.into());
        self
    }

    /// Says layers are selected, so an empty query offers what can be done
    /// with them.
    pub fn about_selection(mut self, cx: &mut Context<Self>) -> Self {
        self.selection = true;
        self.update_results(cx);
        self
    }

    /// Where `command` stands in an empty command bar: lower is higher.
    fn suggestion_rank(&self, command: &CommandInfo, cx: &App) -> usize {
        let is = |id: &str, arguments: &str| command.id == id && command.arguments == arguments;
        let recent = cx.try_global::<Recent>().and_then(|recent| {
            recent
                .0
                .iter()
                .take(RECENT_SHOWN)
                .position(|ran| is(&ran.id, &ran.arguments))
        });
        if let Some(place) = recent {
            return place;
        }
        ABOUT_SELECTION
            .iter()
            .position(|(id, arguments)| self.selection && is(id, arguments))
            .map_or(usize::MAX, |place| RECENT_SHOWN + place)
    }

    /// Replaces the query (the gallery shows a typed state).
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text(query, cx));
        self.update_results(cx);
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).text().trim().to_string()
    }

    fn update_results(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let mut ranked: Vec<(i32, Result)> = self
            .commands
            .iter()
            .cloned()
            .filter_map(|command| {
                if query.is_empty() {
                    let rank = i32::try_from(self.suggestion_rank(&command, cx));
                    return Some((
                        -rank.unwrap_or(i32::MAX),
                        Result {
                            command,
                            positions: Vec::new(),
                        },
                    ));
                }
                let by_label = fuzzy_match(&query, &command.label);
                let by_id = fuzzy_match(&query, &command.id).map(|found| found.score / 2);
                match (by_label, by_id) {
                    (Some(found), id_score) => {
                        let score = found.score.max(id_score.unwrap_or(i32::MIN));
                        Some((
                            score,
                            Result {
                                command,
                                positions: found.positions,
                            },
                        ))
                    }
                    (None, Some(score)) => Some((
                        score,
                        Result {
                            command,
                            positions: Vec::new(),
                        },
                    )),
                    (None, None) => None,
                }
            })
            .collect();
        // Stable: equal scores keep the registry's order.
        ranked.sort_by_key(|(score, result)| (!result.command.enabled, -score));
        self.results = ranked
            .into_iter()
            .map(|(_, result)| result)
            .take(metrics::COMMAND_RESULTS_MAX - 1)
            .collect();
        self.highlighted = 0;
        cx.notify();
    }

    fn row_count(&self) -> usize {
        self.results.len() + 1
    }

    fn select_next(&mut self, _: &SelectNextResult, _: &mut Window, cx: &mut Context<Self>) {
        self.highlighted = (self.highlighted + 1) % self.row_count();
        cx.notify();
    }

    fn select_previous(
        &mut self,
        _: &SelectPreviousResult,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.highlighted = (self.highlighted + self.row_count() - 1) % self.row_count();
        cx.notify();
    }

    fn choose(&mut self, row: usize, cx: &mut Context<Self>) {
        match self.results.get(row) {
            Some(result) if result.command.enabled => {
                let ran = result.command.action();
                let recent = &mut cx.default_global::<Recent>().0;
                recent.retain(|earlier| *earlier != ran);
                recent.insert(0, ran.clone());
                recent.truncate(RECENT_SHOWN);
                cx.emit(CommandBarEvent::Run(ran))
            }
            Some(_) => {}
            None => self.ask(false, cx),
        }
    }

    /// Asks Claude what was typed: in a new thread, or with `in_open_thread`
    /// in the open thread. Nothing happens for an empty query.
    fn ask(&mut self, in_open_thread: bool, cx: &mut Context<Self>) {
        let query = self.query(cx);
        if query.is_empty() {
            return;
        }
        cx.emit(if in_open_thread {
            CommandBarEvent::Continue(query.into())
        } else {
            CommandBarEvent::Ask(query.into())
        });
    }

    fn ask_in_open_thread(&mut self, _: &AskInOpenThread, _: &mut Window, cx: &mut Context<Self>) {
        self.ask(true, cx);
    }

    /// Whether the Ask Claude row continues the open thread now: ⌘ is held
    /// and a thread is open.
    fn continues(&self, window: &Window, cx: &App) -> bool {
        self.open_thread.is_some() && window.modifiers().secondary(cx)
    }

    fn on_input_event(
        &mut self,
        _: &gpui::Entity<TextInput>,
        event: &TextInputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextInputEvent::Changed => self.update_results(cx),
            TextInputEvent::Submitted => self.choose(self.highlighted, cx),
            TextInputEvent::Cancelled => cx.emit(CommandBarEvent::Dismissed),
            TextInputEvent::Blurred => {}
        }
    }

    fn render_result(
        &self,
        index: usize,
        result: &Result,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let strong = TypeStyle::UiStrong.font();
        let highlights = result.positions.iter().filter_map(|start| {
            let length = result.command.label[*start..].chars().next()?.len_utf8();
            Some((
                *start..start + length,
                HighlightStyle {
                    font_weight: Some(strong.weight),
                    ..Default::default()
                },
            ))
        });
        let label = StyledText::new(result.command.label.clone()).with_highlights(highlights);
        let enabled = result.command.enabled;
        result_row(index, index == self.highlighted, cx)
            .aria_label(result.command.label.clone())
            .when_some(result.command.shortcut.clone(), |this, keys| {
                this.aria_keyshortcuts(keymap::display(&keys))
            })
            .text_color(if enabled { colors.text } else { colors.text_3 })
            .child(div().flex_none().child(label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_3)
                    .child(result.command.id.clone()),
            )
            .when_some(result.command.shortcut.clone(), |this, keys| {
                this.child(
                    div()
                        .flex_none()
                        .type_style(TypeStyle::Label)
                        .text_color(colors.text_3)
                        .child(keymap::display(&keys)),
                )
            })
    }
}

fn result_row(
    index: usize,
    highlighted: bool,
    cx: &mut Context<CommandBar>,
) -> gpui::Stateful<gpui::Div> {
    row_frame(index, highlighted, cx)
        .on_click(cx.listener(move |bar, _, _, cx| bar.choose(index, cx)))
}

/// A result row's box, without what a click does.
fn row_frame(
    index: usize,
    highlighted: bool,
    cx: &mut Context<CommandBar>,
) -> gpui::Stateful<gpui::Div> {
    let colors = *Theme::of(cx).colors();
    div()
        .id(("result", index))
        .role(Role::ListBoxOption)
        .aria_selected(highlighted)
        .flex()
        .items_center()
        .gap(metrics::SPACE_3)
        .h(metrics::ROW_HEIGHT)
        .px(metrics::SPACE_2)
        .rounded(radius::R2)
        .type_style(TypeStyle::Ui)
        .when(highlighted, |this| this.bg(colors.surface_hover))
        .hover(|style| style.bg(colors.surface_hover))
}

impl Render for CommandBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let query = self.query(cx);
        let ask_index = self.results.len();
        let ask_label = if query.is_empty() {
            format!("Ask {}", misketch_editor::AGENT_NAME)
        } else {
            format!(
                "Ask {}: \u{201C}{query}\u{201D}",
                misketch_editor::AGENT_NAME
            )
        };
        let rows: Vec<_> = self
            .results
            .iter()
            .enumerate()
            .map(|(index, result)| self.render_result(index, result, cx).into_any_element())
            .collect();
        let (destination, keys) = match self.open_thread.clone() {
            Some(title) if self.continues(window, cx) => (format!("in {title}"), "cmd-enter"),
            _ => ("new thread".to_owned(), "enter"),
        };
        let continues = self.open_thread.is_some();
        let ask = row_frame(ask_index, self.highlighted == ask_index, cx)
            .on_click(cx.listener(move |bar, event: &gpui::ClickEvent, _, cx| {
                bar.ask(continues && event.modifiers().secondary(cx), cx)
            }))
            .text_color(if query.is_empty() {
                colors.text_3
            } else {
                colors.text
            })
            .child(Icon::Send.element().text_color(colors.text_2))
            .child(div().flex_none().max_w_2_3().truncate().child(ask_label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_3)
                    .child(destination),
            )
            .child(
                div()
                    .flex_none()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_3)
                    .child(keymap::display(keys)),
            );
        let theme = Theme::of(cx);
        let panel = div()
            .id("command-bar")
            .role(Role::Dialog)
            .aria_label("Command bar")
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::ask_in_open_thread))
            // ⌘ turns the Ask Claude row into continuing the open thread.
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            .occlude()
            .w(metrics::COMMAND_BAR_WIDTH)
            .floating(theme)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .h(metrics::COMMAND_FIELD_HEIGHT)
                    .px(metrics::SPACE_3)
                    .border_b(metrics::HAIRLINE)
                    .border_color(colors.rule)
                    .child(Icon::Search.element().text_color(colors.text_2))
                    .child(
                        div()
                            .flex_1()
                            .type_style(TypeStyle::Body)
                            .text_color(colors.text)
                            .child(self.input.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .p(metrics::SPACE_1)
                    .children(rows)
                    .child(ask),
            );
        appear("command-bar-panel", motion::DURATION_2, panel, cx)
    }
}
