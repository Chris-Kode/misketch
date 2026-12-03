//! Select (DESIGN.md §5.1, §8): a 24px control that opens a menu of options.

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, SharedString, Window, div,
    prelude::*, relative,
};

use super::popover::{Menu, MenuSlot};
use crate::{
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// What a [`Select`] tells its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectEvent {
    /// The person chose the option at this index.
    Changed(usize),
}

/// A choice among a few labelled options. Create with `cx.new(|cx|
/// Select::new(options, selected, cx))` and subscribe to [`SelectEvent`].
pub struct Select {
    focus_handle: FocusHandle,
    options: Vec<SharedString>,
    selected: Option<usize>,
    menu: MenuSlot,
}

impl EventEmitter<SelectEvent> for Select {}

impl Focusable for Select {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Select {
    /// A select showing `options`, with `selected` chosen (none shows "Mixed").
    pub fn new(
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            options: options.into_iter().map(Into::into).collect(),
            selected,
            menu: MenuSlot::default(),
        }
    }

    /// Shows the option at `selected` as chosen (none shows "Mixed"), as
    /// when the selection or another actor changes the value.
    pub fn set_selected(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        if self.selected != selected {
            self.selected = selected;
            cx.notify();
        }
    }

    /// Replaces the options, for choices that follow the file (the frames
    /// of a page). The chosen index is kept; set it again if it moved.
    pub fn set_options(
        &mut self,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        cx: &mut Context<Self>,
    ) {
        let options: Vec<SharedString> = options.into_iter().map(Into::into).collect();
        if self.options != options {
            self.options = options;
            cx.notify();
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let options = self.options.clone();
        let selected = self.selected;
        let menu = Menu::build(window, cx, move |mut menu| {
            for (index, option) in options.iter().enumerate() {
                let entity = entity.clone();
                menu = menu
                    .item(option.clone(), move |_, cx| {
                        entity.update(cx, |select, cx| {
                            select.selected = Some(index);
                            cx.emit(SelectEvent::Changed(index));
                            cx.notify();
                        })
                    })
                    .checked(selected == Some(index));
            }
            menu
        });
        self.menu
            .open(menu, None, window, cx, |select: &mut Select| {
                &mut select.menu
            });
    }
}

impl Render for Select {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let (label, label_color) = match self.selected.and_then(|index| self.options.get(index)) {
            Some(option) => (option.clone(), colors.text),
            None => (SharedString::from("Mixed"), colors.text_3),
        };
        div()
            .relative()
            .w_full()
            .child(
                div()
                    .id("select-trigger")
                    .track_focus(&self.focus_handle)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(metrics::SPACE_1)
                    .h(metrics::CONTROL_HEIGHT)
                    .w_full()
                    .pl(metrics::SPACE_2)
                    .pr(metrics::SPACE_1)
                    .rounded(radius::R2)
                    .bg(colors.surface_raised)
                    .border_1()
                    .border_color(colors.rule)
                    .type_style(TypeStyle::Ui)
                    .text_color(label_color)
                    .cursor_pointer()
                    .hover(|style| style.border_color(colors.rule_strong))
                    .when(self.menu.is_open(), |this| this.focus_ring(theme))
                    .focus_visible(|style| style.focus_ring(theme))
                    .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)))
                    .child(div().truncate().child(label))
                    .child(Icon::ChevronDown.element().text_color(colors.text_2)),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(relative(1.))
                    .mt(metrics::SPACE_1)
                    .children(self.menu.render(cx, |select: &mut Select| &mut select.menu)),
            )
    }
}
