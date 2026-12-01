//! The find bar (DESIGN.md §8, `⌘F`): finds layers on the current page by
//! name and text content through `layer.find`, steps through the matches
//! (selecting and framing each), and replaces text in every matching text
//! layer as one history entry.

use std::collections::HashSet;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, SharedString,
    Subscription, Window, div, prelude::*,
};
use misketch_core::{NodeId, NodeKind};
use misketch_editor::commands::{LayerFind, TextReplace};
use serde_json::{Value, json};

use crate::{
    components::{
        Button, IconButton, Row, ScrollArea, TextInput, TextInputEvent, toast::ToastKind,
    },
    icons::Icon,
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// The most results the bar lists at once.
const VISIBLE_RESULTS: usize = 8;

/// The most matches one search looks at.
const SEARCH_LIMIT: usize = 500;

/// What the find bar asks the workspace to do.
pub enum FindEvent {
    /// Close the bar and return focus to the canvas.
    Closed,
    /// Tell the person something (how many replacements were made).
    Notice(ToastKind, String),
}

struct FindResult {
    id: NodeId,
    name: SharedString,
    icon: Icon,
    /// For text matches: the line that contains the match.
    line: Option<SharedString>,
}

/// The find bar of one project window.
pub struct FindBar {
    session: Entity<Session>,
    query: Entity<TextInput>,
    replacement: Entity<TextInput>,
    replacing: bool,
    results: Vec<FindResult>,
    more: bool,
    current: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FindEvent> for FindBar {}

impl Focusable for FindBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl FindBar {
    /// A find bar over `session`'s current page, with its field focused
    /// and its text selected.
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_placeholder("Find layers and text");
            input.select_all_on_focus();
            input
        });
        let replacement = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_placeholder("Replace with");
            input
        });
        let subscriptions = vec![
            cx.subscribe_in(&query, window, |this, _, event, window, cx| match event {
                TextInputEvent::Changed => this.search(cx),
                TextInputEvent::Submitted => this.step(1, window, cx),
                TextInputEvent::Cancelled => cx.emit(FindEvent::Closed),
                TextInputEvent::Blurred => {}
            }),
            cx.subscribe_in(&replacement, window, |this, _, event, _, cx| match event {
                TextInputEvent::Submitted => this.replace_all(cx),
                TextInputEvent::Cancelled => cx.emit(FindEvent::Closed),
                TextInputEvent::Changed | TextInputEvent::Blurred => {}
            }),
            cx.subscribe(&session, |this, _, event, cx| {
                if matches!(event, SessionEvent::Document | SessionEvent::Actor(_)) {
                    this.search(cx);
                }
            }),
        ];
        Self {
            session,
            query,
            replacement,
            replacing: false,
            results: Vec::new(),
            more: false,
            current: None,
            _subscriptions: subscriptions,
        }
    }

    /// Focuses the search field and selects its text (⌘F again).
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.query.focus_handle(cx), cx);
        self.query.update(cx, |input, cx| input.select_all_text(cx));
    }

    fn search_text(&self, cx: &App) -> String {
        self.query.read(cx).text().trim().to_string()
    }

    /// Finds the layers whose name or text contains the query, in layer
    /// order.
    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_text(cx);
        if query.is_empty() {
            self.results.clear();
            self.more = false;
            self.current = None;
            cx.notify();
            return;
        }
        let (by_name, by_text) = self.session.update(cx, |session, cx| {
            let find = |name: Option<&str>, text: Option<&str>| LayerFind {
                name: name.map(str::to_string),
                text: text.map(str::to_string),
                limit: Some(SEARCH_LIMIT),
                ..LayerFind::default()
            };
            (
                session
                    .run(find(Some(&query), None), cx)
                    .unwrap_or_default(),
                session
                    .run(find(None, Some(&query)), cx)
                    .unwrap_or_default(),
            )
        });
        let ids = |found: &Value| -> Vec<NodeId> {
            found["matches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| serde_json::from_value(entry["id"].clone()).ok())
                .collect()
        };
        let text_matches: HashSet<NodeId> = ids(&by_text).into_iter().collect();
        let found: HashSet<NodeId> = ids(&by_name)
            .into_iter()
            .chain(text_matches.iter().copied())
            .collect();
        self.more =
            by_name["more"].as_bool() == Some(true) || by_text["more"].as_bool() == Some(true);

        let editor = self.session.read(cx).editor();
        let document = editor.document();
        let page = editor.actor(editor.you()).map(|you| you.page);
        let lowered = query.to_lowercase();
        self.results = page
            .into_iter()
            .flat_map(|page| document.descendants(page))
            .filter(|id| found.contains(id))
            .filter_map(|id| {
                let node = document.node(id)?;
                let line = text_matches.contains(&id).then(|| {
                    node.text
                        .characters
                        .lines()
                        .find(|line| line.to_lowercase().contains(&lowered))
                        .unwrap_or_default()
                        .trim()
                        .to_string()
                        .into()
                });
                Some(FindResult {
                    id,
                    name: node.name.clone().into(),
                    icon: super::layers::icon_for(node),
                    line,
                })
            })
            .collect();
        self.current = self.current.filter(|current| *current < self.results.len());
        cx.notify();
    }

    /// Selects the match `step` places away (wrapping), and frames it.
    fn step(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.results.len() as isize;
        if count == 0 {
            return;
        }
        let next = match self.current {
            Some(current) => (current as isize + step).rem_euclid(count),
            None if step < 0 => count - 1,
            None => 0,
        };
        self.show(next as usize, window, cx);
    }

    fn show(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(result) = self.results.get(index) else {
            return;
        };
        self.current = Some(index);
        let select = RunCommand::with_arguments("selection.set", json!({ "layers": [result.id] }));
        window.dispatch_action(Box::new(select), cx);
        window.dispatch_action(Box::new(RunCommand::new("view.zoom_to_selection")), cx);
        cx.notify();
    }

    /// Replaces every occurrence of the query in the matching text layers,
    /// ignoring case, as one history entry.
    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let query = self.search_text(cx).to_lowercase();
        if query.is_empty() {
            return;
        }
        let replacement = self.replacement.read(cx).text().to_string();
        let edits: Vec<(NodeId, Vec<(usize, usize)>)> = {
            let document = self.session.read(cx).editor().document();
            self.results
                .iter()
                .filter_map(|result| {
                    let node = document.node(result.id)?;
                    (node.kind == NodeKind::Text)
                        .then(|| (result.id, occurrences(&node.text.characters, &query)))
                })
                .filter(|(_, ranges)| !ranges.is_empty())
                .collect()
        };
        let count: usize = edits.iter().map(|(_, ranges)| ranges.len()).sum();
        if count == 0 {
            return;
        }
        let failed = self.session.update(cx, |session, cx| {
            session.begin_gesture();
            let mut failed = None;
            for (layer, ranges) in &edits {
                // Back to front, so earlier ranges keep their positions.
                for (start, end) in ranges.iter().rev() {
                    let replace = TextReplace {
                        layer: *layer,
                        start: *start,
                        end: *end,
                        characters: replacement.clone(),
                    };
                    if let Err(error) = session.run(replace, cx) {
                        failed.get_or_insert(error.to_string());
                    }
                }
            }
            session.end_gesture(cx);
            failed
        });
        let notice = match failed {
            Some(error) => (ToastKind::Error, error),
            None => (
                ToastKind::Notice,
                format!(
                    "Replaced {count} {} in {} text {}",
                    if count == 1 { "match" } else { "matches" },
                    edits.len(),
                    if edits.len() == 1 { "layer" } else { "layers" },
                ),
            ),
        };
        cx.emit(FindEvent::Notice(notice.0, notice.1));
    }

    fn toggle_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replacing = !self.replacing;
        if self.replacing {
            window.focus(&self.replacement.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn render_field(
        &self,
        input: &Entity<TextInput>,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let focused = input.read(cx).is_focused(window);
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(metrics::CONTROL_HEIGHT)
            .px(metrics::SPACE_2)
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .when(focused, |this| this.focus_ring(theme))
            .type_style(TypeStyle::Ui)
            .text_color(colors.text)
            .child(input.clone())
    }
}

/// The character ranges (Unicode scalar values) where `query` (lowercase)
/// occurs in `text`, ignoring case.
fn occurrences(text: &str, query: &str) -> Vec<(usize, usize)> {
    let characters: Vec<char> = text.chars().collect();
    let lowered: Vec<String> = characters
        .iter()
        .map(|character| character.to_lowercase().collect())
        .collect();
    let needle: Vec<String> = query
        .chars()
        .map(|character| character.to_lowercase().collect())
        .collect();
    let mut found = Vec::new();
    let mut start = 0;
    while start + needle.len() <= lowered.len() {
        if lowered[start..start + needle.len()] == needle[..] {
            found.push((start, start + needle.len()));
            start += needle.len();
        } else {
            start += 1;
        }
    }
    found
}

impl Render for FindBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let has_query = !self.search_text(cx).is_empty();
        let count: SharedString = match (self.results.len(), self.current) {
            (0, _) if has_query => "no matches".into(),
            (0, _) => SharedString::default(),
            (total, Some(current)) => format!(
                "{} of {total}{}",
                current + 1,
                if self.more { "+" } else { "" }
            )
            .into(),
            (total, None) => format!("{total}{}", if self.more { "+" } else { "" }).into(),
        };
        let has_results = !self.results.is_empty();
        let field_row = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .child(self.render_field(&self.query, window, cx))
            .child(
                div()
                    .flex_none()
                    .px(metrics::SPACE_1)
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_3)
                    .child(count),
            )
            .child(
                IconButton::new("find-previous", Icon::ChevronUp, "Previous match")
                    .shortcut("shift-enter")
                    .disabled(!has_results)
                    .on_click(cx.listener(|this, _, window, cx| this.step(-1, window, cx))),
            )
            .child(
                IconButton::new("find-next", Icon::ChevronDown, "Next match")
                    .shortcut("enter")
                    .disabled(!has_results)
                    .on_click(cx.listener(|this, _, window, cx| this.step(1, window, cx))),
            )
            .child(
                IconButton::new("find-replace", Icon::Text, "Replace text")
                    .active(self.replacing)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_replace(window, cx))),
            )
            .child(
                IconButton::new("find-close", Icon::Close, "Close")
                    .shortcut("escape")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Closed))),
            );
        let replace_row = self.replacing.then(|| {
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_1)
                .child(self.render_field(&self.replacement, window, cx))
                .child(
                    Button::new("find-replace-all", "Replace all")
                        .disabled(!has_results)
                        .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                )
        });
        let rows: Vec<gpui::AnyElement> = self
            .results
            .iter()
            .enumerate()
            .map(|(index, result)| {
                let label = match &result.line {
                    Some(line) if *line != result.name => {
                        SharedString::from(format!("{} · {line}", result.name))
                    }
                    _ => result.name.clone(),
                };
                Row::new(("find-result", index), label)
                    .icon(result.icon)
                    .rounded()
                    .selected(self.current == Some(index))
                    .on_click(cx.listener(move |this, _, window, cx| this.show(index, window, cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .id("find-bar")
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .w(metrics::FIND_BAR_WIDTH)
            .p(metrics::SPACE_2)
            .floating(theme)
            .occlude()
            .child(field_row)
            .children(replace_row)
            .when(has_results, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .h(metrics::ROW_HEIGHT * self.results.len().min(VISIBLE_RESULTS) as f32)
                        .child(ScrollArea::new("find-results").children(rows)),
                )
            })
    }
}
