//! Row (DESIGN.md §8): the 28px line used by layers, history and menus.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, Entity, Hsla, IntoElement, MouseButton, Role,
    SharedString, Toggled, Window, div, prelude::*,
};

use super::{Handler, text_input::TextInput};
use crate::{
    icons::Icon,
    keymap,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

type RowHandler = Handler<ClickEvent>;

/// A 28px row: optional disclosure chevron, 16px icon, label, optional mono
/// trailing value and hover-only controls. Hover fills `--surface-hover`; your
/// selection is `--accent-wash` with `--text` in weight 500. Another actor's
/// selection shows as a 2px bar in their color at the left edge.
#[derive(IntoElement)]
pub struct Row {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    depth: usize,
    disclosure: Option<bool>,
    trailing: Option<SharedString>,
    shortcut: Option<SharedString>,
    selected: bool,
    highlighted: bool,
    muted: bool,
    disabled: bool,
    presence: Option<Hsla>,
    renaming: Option<Entity<TextInput>>,
    hover_controls: Vec<AnyElement>,
    leading: Option<AnyElement>,
    on_click: Option<RowHandler>,
    on_double_click: Option<RowHandler>,
    on_disclosure: Option<RowHandler>,
    on_hover: Option<Handler<bool>>,
    inset: bool,
    rounded: bool,
    pin_controls: bool,
    blank_icon: bool,
    trailing_icon: Option<Icon>,
    role: Role,
    toggled: bool,
    flush: bool,
}

impl Row {
    /// A row labelled `label`.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            depth: 0,
            disclosure: None,
            trailing: None,
            shortcut: None,
            selected: false,
            highlighted: false,
            muted: false,
            disabled: false,
            presence: None,
            renaming: None,
            hover_controls: Vec::new(),
            leading: None,
            on_click: None,
            on_double_click: None,
            on_disclosure: None,
            on_hover: None,
            inset: false,
            rounded: false,
            pin_controls: false,
            blank_icon: false,
            trailing_icon: None,
            role: Role::ListItem,
            toggled: false,
            flush: false,
        }
    }

    /// What assistive technology calls the row: a list item unless it is,
    /// say, a menu item.
    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    /// Tells assistive technology the row is checked.
    pub fn checked(mut self, checked: bool) -> Self {
        self.toggled = checked;
        self
    }

    /// Starts a row without an icon at the panel's 12px padding, where the
    /// text around it starts.
    pub fn panel_text(mut self) -> Self {
        self.flush = true;
        self
    }

    /// Shows `icon` before the label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Reserves the icon column without an icon, so labels line up with
    /// siblings that have one (menus with some checked items).
    pub fn blank_icon(mut self) -> Self {
        self.blank_icon = true;
        self
    }

    /// Shows `icon` at the far right (a submenu's chevron).
    pub fn trailing_icon(mut self, icon: Icon) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    /// Rounds the hover and selection fill with `--radius-2` (rows inset in a
    /// menu, as opposed to full-bleed panel rows).
    pub fn rounded(mut self) -> Self {
        self.rounded = true;
        self
    }

    /// Shows an arbitrary element (an actor marker) before the label.
    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.leading = Some(element.into_any_element());
        self
    }

    /// Indents the row by `depth` levels (16px each).
    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    /// Shows a disclosure chevron, expanded or collapsed.
    pub fn disclosure(mut self, expanded: bool) -> Self {
        self.disclosure = Some(expanded);
        self
    }

    /// Reserves the disclosure column without a chevron (leaf rows in a tree),
    /// so labels of siblings line up.
    pub fn leaf(mut self) -> Self {
        self.disclosure = None;
        self.inset = true;
        self
    }

    /// Shows a mono value (a shortcut, a time, a count) at the right.
    pub fn trailing(mut self, value: impl Into<SharedString>) -> Self {
        self.trailing = Some(value.into());
        self
    }

    /// Shows a shortcut (neutral notation) at the right in mono `--text-3`.
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Marks the row as part of your selection.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Shows the hover fill without the pointer (keyboard navigation in menus).
    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }

    /// Draws the label in `--text-2` (hidden layers).
    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    /// Draws the row in `--text-3` and ignores the pointer.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows another actor's 2px presence bar in `color`.
    pub fn presence(mut self, color: Option<Hsla>) -> Self {
        self.presence = color;
        self
    }

    /// Replaces the label with an in-place rename field.
    pub fn renaming(mut self, input: Option<Entity<TextInput>>) -> Self {
        self.renaming = input;
        self
    }

    /// Adds a control shown only while the row is hovered or selected.
    pub fn hover_control(mut self, control: impl IntoElement) -> Self {
        self.hover_controls.push(control.into_any_element());
        self
    }

    /// Keeps the hover controls visible at rest (a locked or hidden layer
    /// shows its state without hovering).
    pub fn pin_controls(mut self, pinned: bool) -> Self {
        self.pin_controls = pinned;
        self
    }

    /// Runs on a single click.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Runs on a double click (rename in place).
    pub fn on_double_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_double_click = Some(Rc::new(handler));
        self
    }

    /// Runs when the disclosure chevron is clicked.
    pub fn on_disclosure(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_disclosure = Some(Rc::new(handler));
        self
    }

    /// Runs when the pointer enters (`true`) or leaves (`false`) the row.
    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Row {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let group: SharedString = format!("row-{:?}", self.id).into();
        let label_color = if self.disabled {
            colors.text_3
        } else if self.selected || !self.muted {
            colors.text
        } else {
            colors.text_2
        };
        let icon_color = if self.disabled {
            colors.text_3
        } else if self.selected {
            colors.text
        } else {
            colors.text_2
        };
        let on_click = self.on_click.clone();
        let on_double_click = self.on_double_click.clone();
        let show_disclosure_column = self.disclosure.is_some() || self.inset;
        let interactive = !self.disabled;

        let disclosure = show_disclosure_column.then(|| {
            let chevron = self.disclosure.map(|expanded| {
                if expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                }
            });
            let on_disclosure = self.on_disclosure.clone();
            div()
                .id("disclosure")
                .when_some(self.disclosure, |this, expanded| {
                    this.role(Role::Button)
                        .aria_label(if expanded { "Collapse" } else { "Expand" })
                        .aria_expanded(expanded)
                })
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(metrics::ICON)
                .text_color(colors.text_2)
                .when_some(chevron, |this, chevron| {
                    this.child(chevron.element())
                        .hover(|style| style.text_color(colors.text))
                })
                .when_some(on_disclosure, |this, handler| {
                    this.on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx)
                    })
                })
        });

        // The name read aloud: what the row shows, in its order.
        let spoken: SharedString = match &self.trailing {
            Some(value) => format!("{}, {value}", self.label).into(),
            None => self.label.clone(),
        };
        let label = match self.renaming {
            Some(input) => rename_field(input, cx).into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(label_color)
                .when(self.selected, |this| this.type_style(TypeStyle::UiStrong))
                .child(self.label)
                .into_any_element(),
        };

        // Controls shown at rest sit in the row's flow; hover-only controls
        // overlay its right end, so they never take room from the label.
        let pinned_controls = self.selected || self.pin_controls;
        let mut hover_controls = Some(self.hover_controls).filter(|controls| !controls.is_empty());
        let row = div()
            .id(self.id)
            .role(self.role)
            .aria_label(spoken)
            .aria_selected(self.selected)
            .when(self.depth > 0, |this| this.aria_level(self.depth + 1))
            .when(self.toggled, |this| this.aria_toggled(Toggled::True))
            .group(group.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(metrics::SPACE_2)
            .h(metrics::ROW_HEIGHT)
            .w_full()
            .pl(if self.flush {
                metrics::PANEL_PADDING
            } else {
                metrics::SPACE_2 + metrics::INDENT * self.depth as f32
            })
            .pr(metrics::SPACE_2)
            .type_style(TypeStyle::Ui)
            .when(self.rounded, |this| this.rounded(radius::R2))
            .when(self.selected, |this| this.bg(colors.accent_wash))
            .when(!self.selected && self.highlighted, |this| {
                this.bg(colors.surface_hover)
            })
            .when(interactive && !self.selected, |this| {
                this.hover(|style| style.bg(colors.surface_hover))
            })
            .when(interactive, |this| {
                this.when_some(self.on_hover, |this, handler| {
                    this.on_hover(move |hovered, window, cx| handler(hovered, window, cx))
                })
                .on_click(move |event, window, cx| {
                    if event.click_count() >= 2
                        && let Some(handler) = on_double_click.as_ref()
                    {
                        handler(event, window, cx);
                        return;
                    }
                    if let Some(handler) = on_click.as_ref() {
                        handler(event, window, cx);
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            })
            .when_some(self.presence, |this, color| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(metrics::PRESENCE_BAR)
                        .bg(color),
                )
            })
            .children(disclosure)
            .when_some(self.icon, |this, icon| {
                this.child(icon.element().text_color(icon_color))
            })
            .when(self.icon.is_none() && self.blank_icon, |this| {
                this.child(div().flex_none().size(metrics::ICON))
            })
            .when_some(self.leading, |this, leading| this.child(leading))
            .child(label)
            .when(pinned_controls, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .children(hover_controls.take().into_iter().flatten()),
                )
            })
            .when_some(self.trailing, |this, trailing| {
                this.child(
                    div()
                        .flex_none()
                        .type_style(TypeStyle::Label)
                        .text_color(colors.text_2)
                        .child(trailing),
                )
            })
            .when_some(self.shortcut, |this, keys| {
                this.child(
                    div()
                        .flex_none()
                        .type_style(TypeStyle::Label)
                        .text_color(colors.text_3)
                        .child(keymap::display(&keys)),
                )
            })
            .when_some(self.trailing_icon, |this, icon| {
                this.child(icon.element().text_color(icon_color))
            });
        match hover_controls.filter(|_| interactive) {
            Some(controls) => row.child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .pl(metrics::SPACE_2)
                    .pr(metrics::SPACE_1)
                    .bg(colors.surface_hover)
                    .when(self.rounded, |this| this.rounded(radius::R2))
                    .opacity(0.)
                    .group_hover(group, |style| style.opacity(1.))
                    .children(controls),
            ),
            None => row,
        }
    }
}

/// The field that replaces a label while it is renamed in place (a row, a
/// thread's title): the Field treatment, 24px, text in `--type-ui`,
/// focused, filling the room the label had.
pub fn rename_field(input: Entity<TextInput>, cx: &App) -> impl IntoElement + use<> {
    let theme = Theme::of(cx);
    let colors = theme.colors();
    div()
        .flex_1()
        .min_w_0()
        .h(metrics::CONTROL_HEIGHT)
        .px(metrics::SPACE_1)
        .flex()
        .items_center()
        .rounded(radius::R2)
        .bg(colors.surface_raised)
        .border_1()
        .focus_ring(theme)
        .text_color(colors.text)
        .type_style(TypeStyle::Ui)
        .child(input)
}
