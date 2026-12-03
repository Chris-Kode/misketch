//! Select (DESIGN.md §5.1, §8): a 24px control that opens a menu of options,
//! as a field-like box or, in compact rows, the quiet kind.

use gpui::{
    Anchor, App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, SharedString, Window,
    div, prelude::*, relative,
};

use super::{
    popover::{Menu, MenuSlot},
    tooltip::Tooltip,
};
use crate::{
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion, radius},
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
    /// What the trigger reads for each option, when it differs from the
    /// option (`Extra high thinking`).
    trigger_labels: Option<Vec<SharedString>>,
    selected: Option<usize>,
    /// The quiet kind's tooltip, naming what it chooses; `None` for the
    /// field-like box.
    quiet: Option<SharedString>,
    menu: MenuSlot,
    opens_upward: bool,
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
            trigger_labels: None,
            selected,
            quiet: None,
            menu: MenuSlot::default(),
            opens_upward: false,
        }
    }

    /// The quiet kind (DESIGN.md §8, *Select*), for a compact row where a
    /// box would be noise: no border or fill at rest, the label in
    /// `--text-2`, as wide as its label. `tooltip` names what it chooses
    /// (`Model`).
    pub fn quiet(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.quiet = Some(tooltip.into());
        self
    }

    /// Makes the trigger read `labels[i]` while option `i` is chosen, where
    /// the menu's own words would be too terse (`Extra high thinking` for
    /// `Extra high`). Missing labels fall back to the option.
    pub fn trigger_labels(
        mut self,
        labels: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        self.trigger_labels = Some(labels.into_iter().map(Into::into).collect());
        self
    }

    /// Opens the menu above the trigger, for a select at the bottom of a
    /// panel.
    pub fn opens_upward(mut self) -> Self {
        self.opens_upward = true;
        self.menu = MenuSlot::anchored(Anchor::BottomLeft);
        self
    }

    /// Shows the option at `selected` as chosen (none shows "Mixed"), as
    /// when the selection or another actor changes the value.
    pub fn set_selected(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        if self.selected != selected {
            self.selected = selected;
            cx.notify();
        }
    }

    /// Renames a [`Select::quiet`] select's tooltip, where it also reports
    /// something about the choice. Nothing happens for other selects.
    pub fn set_tooltip(&mut self, tooltip: impl Into<SharedString>, cx: &mut Context<Self>) {
        let tooltip = tooltip.into();
        if self.quiet.as_ref().is_some_and(|quiet| *quiet != tooltip) {
            self.quiet = Some(tooltip);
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

impl Select {
    /// The chosen option's trigger words, or `None` with nothing chosen.
    fn trigger_label(&self) -> Option<SharedString> {
        let index = self.selected?;
        self.trigger_labels
            .as_ref()
            .and_then(|labels| labels.get(index))
            .or_else(|| self.options.get(index))
            .cloned()
    }

    fn render_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .left_0()
            .map(|this| {
                if self.opens_upward {
                    this.bottom(relative(1.)).mb(metrics::SPACE_1)
                } else {
                    this.top(relative(1.)).mt(metrics::SPACE_1)
                }
            })
            .children(self.menu.render(cx, |select: &mut Select| &mut select.menu))
    }
}

impl Render for Select {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let open = self.menu.is_open();
        let (label, label_color) = match self.trigger_label() {
            Some(label) => (label, colors.text),
            None => (SharedString::from("Mixed"), colors.text_3),
        };
        let trigger = div()
            .id("select-trigger")
            .track_focus(&self.focus_handle)
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .h(metrics::CONTROL_HEIGHT)
            .pl(metrics::SPACE_2)
            .pr(metrics::SPACE_1)
            .rounded(radius::R2)
            .type_style(TypeStyle::Ui)
            .cursor_pointer()
            .focus_visible(|style| style.focus_ring(theme))
            .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)));
        let trigger = match self.quiet.clone() {
            // The top bar's page switcher treatment.
            Some(tooltip) => trigger
                .border_1()
                .border_color(gpui::transparent_black())
                .text_color(colors.text_2)
                .hover(|style| style.bg(colors.surface_hover).text_color(colors.text))
                .when(open, |this| {
                    this.bg(colors.surface_active).text_color(colors.text)
                })
                .when(!open, |this| {
                    this.tooltip(Tooltip::builder(tooltip, None))
                        .tooltip_show_delay(motion::TOOLTIP_DELAY)
                })
                .child(div().whitespace_nowrap().child(label))
                .child(Icon::ChevronDown.element()),
            None => trigger
                .justify_between()
                .w_full()
                .bg(colors.surface_raised)
                .border_1()
                .border_color(colors.rule)
                .text_color(label_color)
                .hover(|style| style.border_color(colors.rule_strong))
                .when(open, |this| this.focus_ring(theme))
                .child(div().truncate().child(label))
                .child(Icon::ChevronDown.element().text_color(colors.text_2)),
        };
        div()
            .relative()
            .when(self.quiet.is_none(), |this| this.w_full())
            .child(trigger)
            .child(self.render_menu(cx))
    }
}
