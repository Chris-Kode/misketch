//! Font picker: a search field over a virtualized list of font families,
//! each row set in its own family (the interface font stands in where the
//! family is not one the interface can draw). The current family is
//! checked. Typing filters by fuzzy match; Enter chooses the first match.

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, SharedString, Subscription,
    UniformListScrollHandle, Window, div, prelude::*,
};

use super::{TextInput, TextInputEvent, list::VirtualList};
use crate::{
    fuzzy::fuzzy_match,
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// How many rows the list shows before it scrolls.
const VISIBLE_ROWS: f32 = 8.;

/// What a [`FontPicker`] tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontPickerEvent {
    /// The person chose this family.
    Chosen(SharedString),
}

/// The font picker. Create with `cx.new(|cx| FontPicker::new(families,
/// current, window, cx))` and subscribe to [`FontPickerEvent`]s.
pub struct FontPicker {
    families: Vec<SharedString>,
    shown: Vec<usize>,
    current: Option<SharedString>,
    search: Entity<TextInput>,
    scroll: UniformListScrollHandle,
    _search_events: Subscription,
}

impl EventEmitter<FontPickerEvent> for FontPicker {}

impl Focusable for FontPicker {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl FontPicker {
    /// A picker over `families` (sorted as given) with `current` checked,
    /// its search field focused.
    pub fn new(
        families: Vec<SharedString>,
        current: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_placeholder("Search fonts");
            input
        });
        let focus = search.focus_handle(cx);
        window.focus(&focus, cx);
        let events = cx.subscribe_in(&search, window, |picker, _, event, _, cx| match event {
            TextInputEvent::Changed => picker.filter(cx),
            TextInputEvent::Submitted => {
                if let Some(first) = picker.shown.first() {
                    let family = picker.families[*first].clone();
                    cx.emit(FontPickerEvent::Chosen(family));
                }
            }
            _ => {}
        });
        let scroll = UniformListScrollHandle::new();
        let shown: Vec<usize> = (0..families.len()).collect();
        if let Some(index) = current
            .as_ref()
            .and_then(|current| families.iter().position(|family| family == current))
        {
            VirtualList::reveal(&scroll, index);
        }
        Self {
            families,
            shown,
            current,
            search,
            scroll,
            _search_events: events,
        }
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_string();
        let mut matches: Vec<(usize, i64)> = self
            .families
            .iter()
            .enumerate()
            .filter_map(|(index, family)| {
                if query.is_empty() {
                    return Some((index, 0));
                }
                fuzzy_match(&query, family).map(|found| (index, -(found.score as i64)))
            })
            .collect();
        matches.sort_by_key(|(index, score)| (*score, *index));
        self.shown = matches.into_iter().map(|(index, _)| index).collect();
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        cx.notify();
    }
}

impl Render for FontPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let families = self.families.clone();
        let shown = self.shown.clone();
        let current = self.current.clone();
        let picker = cx.entity();
        let list = VirtualList::new(
            "font-list",
            shown.len(),
            &self.scroll,
            move |range, _, _| {
                range
                    .map(|position| {
                        let family = families[shown[position]].clone();
                        let checked = current.as_ref() == Some(&family);
                        let picker = picker.clone();
                        let chosen = family.clone();
                        div()
                            .id(("font", position))
                            .flex()
                            .items_center()
                            .gap(metrics::SPACE_2)
                            .h(metrics::ROW_HEIGHT)
                            .px(metrics::SPACE_2)
                            .rounded(radius::R2)
                            .cursor_pointer()
                            .hover(|style| style.bg(colors.surface_hover))
                            .on_click(move |_, _, cx| {
                                picker.update(cx, |_, cx| {
                                    cx.emit(FontPickerEvent::Chosen(chosen.clone()))
                                })
                            })
                            .child(
                                div()
                                    .size(metrics::ICON)
                                    .flex_none()
                                    .when(checked, |this| this.child(Icon::Check.element())),
                            )
                            // Each family in its own face; the interface font
                            // stands in where it cannot be drawn.
                            .child(div().truncate().font_family(family.clone()).child(family))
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
                    .child(list),
            )
    }
}
