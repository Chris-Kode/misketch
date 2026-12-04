//! Search list: a search field over a virtualized list of choices, for the
//! pickers that choose one thing among many (fonts, components to swap to,
//! styles, variables). Items can be grouped (a header row per group while
//! nothing is typed), carry a swatch, a trailing mono detail, a check mark,
//! and be set in their own font family. Typing filters by fuzzy match over
//! the group and label, keeping grouped matches under their headers (flat
//! lists rank the best matches first); Enter chooses the first match.

use std::rc::Rc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, Role,
    SharedString, Subscription, UniformListScrollHandle, Window, div, prelude::*,
};

use super::{TextInput, TextInputEvent, drag::CancelGesture, list::VirtualList, swatch::Swatch};
use crate::{
    fuzzy::fuzzy_match,
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// How many rows the list shows before it scrolls.
const VISIBLE_ROWS: f32 = 8.;

/// One choice in a [`SearchList`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchItem {
    /// What the row says.
    pub label: SharedString,
    /// The group the item is listed under, if any.
    pub group: Option<SharedString>,
    /// A color swatch before the label.
    pub swatch: Option<Hsla>,
    /// A short mono value after the label (a value, a count).
    pub detail: Option<SharedString>,
    /// Set the label in this font family (font pickers).
    pub font: Option<SharedString>,
    /// Whether the item is the current choice.
    pub checked: bool,
}

impl SearchItem {
    /// An item that says `label`.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }
}

/// What a [`SearchList`] tells its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchListEvent {
    /// The person chose the item at this index (in the list given).
    Chosen(usize),
}

#[derive(Clone)]
enum Line {
    Header(SharedString),
    Item(usize),
}

/// The search list. Create with `cx.new(|cx| SearchList::new(placeholder,
/// items, window, cx))` and subscribe to [`SearchListEvent`]s.
pub struct SearchList {
    items: Rc<[SearchItem]>,
    lines: Rc<[Line]>,
    search: Entity<TextInput>,
    scroll: UniformListScrollHandle,
    _search_events: Subscription,
}

impl EventEmitter<SearchListEvent> for SearchList {}

impl Focusable for SearchList {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl SearchList {
    /// A list of `items` (in the order given; items of a group should be
    /// together) with its search field, saying `placeholder`, focused.
    pub fn new(
        placeholder: impl Into<SharedString>,
        items: Vec<SearchItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = placeholder.into();
        let search = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_placeholder(placeholder);
            input
        });
        let focus = search.focus_handle(cx);
        window.focus(&focus, cx);
        let events = cx.subscribe_in(&search, window, |list, _, event, window, cx| match event {
            TextInputEvent::Changed => list.filter(cx),
            TextInputEvent::Submitted => {
                if let Some(first) = list.lines.iter().find_map(|line| match line {
                    Line::Item(index) => Some(*index),
                    Line::Header(_) => None,
                }) {
                    cx.emit(SearchListEvent::Chosen(first));
                }
            }
            // Esc in the search field closes whatever popover holds the
            // list.
            TextInputEvent::Cancelled => window.dispatch_action(Box::new(CancelGesture), cx),
            _ => {}
        });
        let mut list = Self {
            items: items.into(),
            lines: Rc::new([]),
            search,
            scroll: UniformListScrollHandle::new(),
            _search_events: events,
        };
        list.lines = list.grouped(0..list.items.len());
        if let Some(position) = list
            .lines
            .iter()
            .position(|line| matches!(line, Line::Item(index) if list.items[*index].checked))
        {
            VirtualList::reveal(&list.scroll, position);
        }
        list
    }

    /// The lines for `items`, with a header before each new group.
    fn grouped(&self, items: impl Iterator<Item = usize>) -> Rc<[Line]> {
        let mut lines = Vec::new();
        let mut group: Option<&SharedString> = None;
        for index in items {
            let item_group = self.items[index].group.as_ref();
            if item_group.is_some() && item_group != group {
                lines.push(Line::Header(item_group.cloned().unwrap_or_default()));
            }
            group = item_group;
            lines.push(Line::Item(index));
        }
        lines.into()
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_string();
        self.lines = if query.is_empty() {
            self.grouped(0..self.items.len())
        } else {
            let mut matches: Vec<(usize, i32)> = self
                .items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    let text = match &item.group {
                        Some(group) => format!("{group}/{}", item.label),
                        None => item.label.to_string(),
                    };
                    fuzzy_match(&query, &text).map(|found| (index, found.score))
                })
                .collect();
            // Grouped lists keep their order and headers, so matches stay
            // under the group (collection, library) they come from; flat
            // lists put the best matches first.
            if self.items.iter().any(|item| item.group.is_some()) {
                self.grouped(matches.into_iter().map(|(index, _)| index))
            } else {
                matches.sort_by_key(|(index, score)| (std::cmp::Reverse(*score), *index));
                matches
                    .into_iter()
                    .map(|(index, _)| Line::Item(index))
                    .collect()
            }
        };
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        cx.notify();
    }
}

impl Render for SearchList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let items = self.items.clone();
        let lines = self.lines.clone();
        let list = cx.entity();
        let rows = VirtualList::new(
            "search-list",
            lines.len(),
            &self.scroll,
            move |range, _, _| {
                range
                    .map(|position| match &lines[position] {
                        Line::Header(group) => div()
                            .id(("search-header", position))
                            .flex()
                            .items_center()
                            .h(metrics::ROW_HEIGHT)
                            .px(metrics::SPACE_2)
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(group.clone()),
                        Line::Item(index) => {
                            let index = *index;
                            let item = &items[index];
                            let list = list.clone();
                            div()
                                .id(("search-item", position))
                                .role(Role::ListBoxOption)
                                .aria_label(item.label.clone())
                                .aria_selected(item.checked)
                                .flex()
                                .items_center()
                                .gap(metrics::SPACE_2)
                                .h(metrics::ROW_HEIGHT)
                                .px(metrics::SPACE_2)
                                .rounded(radius::R2)
                                .cursor_pointer()
                                .hover(|style| style.bg(colors.surface_hover))
                                .on_click(move |_, _, cx| {
                                    list.update(cx, |_, cx| cx.emit(SearchListEvent::Chosen(index)))
                                })
                                .child(
                                    div()
                                        .size(metrics::ICON)
                                        .flex_none()
                                        .when(item.checked, |this| {
                                            this.child(Icon::Check.element())
                                        }),
                                )
                                .when_some(item.swatch, |this, color| {
                                    this.child(Swatch::new(color))
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .when_some(item.font.clone(), |this, font| {
                                            this.font_family(font)
                                        })
                                        .child(item.label.clone()),
                                )
                                .when_some(item.detail.clone(), |this, detail| {
                                    this.child(
                                        div()
                                            .type_style(TypeStyle::Label)
                                            .text_color(colors.text_3)
                                            .child(detail),
                                    )
                                })
                        }
                    })
                    .collect()
            },
        );
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .h(metrics::CONTROL_HEIGHT)
                    .px(metrics::SPACE_2)
                    .rounded(radius::R2)
                    .bg(colors.surface_raised)
                    .border_1()
                    .border_color(colors.accent)
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text)
                    .child(Icon::Search.element().text_color(colors.text_2))
                    .child(div().flex_1().child(self.search.clone())),
            )
            .child(
                div()
                    .h(metrics::ROW_HEIGHT * VISIBLE_ROWS)
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text)
                    .child(rows),
            )
    }
}
