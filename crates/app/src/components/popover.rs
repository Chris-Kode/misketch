//! The floating level (DESIGN.md §5.3, §8): popovers, menus and context
//! menus. Floating content enters over `--duration-2` with the one easing
//! curve, stays inside the window, and is dismissed by Esc or a click outside.

use std::{rc::Rc, time::Duration};

use gpui::{
    Anchor, AnimationExt, AnyElement, App, Bounds, Context, DismissEvent, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable, IntoElement, KeyBinding, Pixels, Point, Role,
    SharedString, Subscription, Window, actions, anchored, canvas, deferred, div, prelude::*, px,
    relative,
};

use super::row::Row;
use crate::{
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, motion},
};

actions!(
    menu,
    [
        SelectNext,
        SelectPrevious,
        Confirm,
        Dismiss,
        OpenSubmenu,
        CloseSubmenu
    ]
);

const KEY_CONTEXT: &str = "Menu";

/// Binds menu navigation keys. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("space", Confirm, context),
        KeyBinding::new("escape", Dismiss, context),
        KeyBinding::new("right", OpenSubmenu, context),
        KeyBinding::new("left", CloseSubmenu, context),
    ]);
}

/// Plays the floating level's entrance on `element`: fade in while rising
/// 4px, over `duration` with the standard easing. No motion when reduced.
pub fn appear<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    duration: Duration,
    element: E,
    cx: &App,
) -> AnyElement {
    let duration = Theme::of(cx).duration(duration);
    if duration.is_zero() {
        return element.into_any_element();
    }
    element
        .with_animation(
            id,
            gpui::Animation::new(duration).with_easing(motion::ease),
            |element, progress| {
                element
                    .opacity(progress)
                    .mt(px(motion::POPOVER_RISE * (1. - progress)))
            },
        )
        .into_any_element()
}

/// Floating content drawn above everything else. By default it opens where
/// it is placed in the layout (put it in an absolutely positioned wrapper at
/// the trigger's edge); [`Popover::at`] opens it at a window position.
#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    position: Option<Point<Pixels>>,
    anchor: Anchor,
    priority: usize,
    children: Vec<AnyElement>,
}

impl Popover {
    /// A popover with the floating treatment around its children.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            position: None,
            anchor: Anchor::TopLeft,
            priority: 1,
            children: Vec::new(),
        }
    }

    /// Opens at `position` (window coordinates) instead of in place.
    pub fn at(mut self, position: Point<Pixels>) -> Self {
        self.position = Some(position);
        self
    }

    /// Which corner of the popover sits at its position.
    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// Draw above popovers of a lower priority (submenus over their menu).
    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Popover {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let panel = div()
            .occlude()
            .floating(theme)
            .overflow_hidden()
            .children(self.children);
        let mut anchored = anchored()
            .anchor(self.anchor)
            .snap_to_window_with_margin(metrics::SPACE_2);
        if let Some(position) = self.position {
            anchored = anchored.position(position);
        }
        deferred(anchored.child(appear(self.id, motion::DURATION_2, panel, cx)))
            .priority(self.priority)
    }
}

/// What a [`Menu`] tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEvent {
    /// This menu closed itself (Esc, Left in a submenu); its owner removes it.
    Closed,
}

type MenuHandler = Rc<dyn Fn(&mut Window, &mut App)>;
type MenuBuilder = Rc<dyn Fn(Menu) -> Menu>;

enum MenuEntry {
    Item {
        label: SharedString,
        icon: Option<Icon>,
        shortcut: Option<SharedString>,
        checked: bool,
        disabled: bool,
        handler: MenuHandler,
    },
    Submenu {
        label: SharedString,
        icon: Option<Icon>,
        build: MenuBuilder,
    },
    Separator,
}

impl MenuEntry {
    fn is_selectable(&self) -> bool {
        match self {
            Self::Item { disabled, .. } => !disabled,
            Self::Submenu { .. } => true,
            Self::Separator => false,
        }
    }
}

/// A menu: rows with shortcuts at the right, groups divided by hairlines,
/// keyboard navigation (arrows, Enter, Esc, Right/Left for submenus) and
/// submenus that open on hover. Build one with [`Menu::build`]; choosing an
/// item runs it and emits [`DismissEvent`] up the whole chain.
pub struct Menu {
    focus_handle: FocusHandle,
    entries: Vec<MenuEntry>,
    highlighted: Option<usize>,
    submenu: Option<OpenSubmenuState>,
    bounds: Option<Bounds<Pixels>>,
    restore_focus: Option<FocusHandle>,
}

struct OpenSubmenuState {
    index: usize,
    menu: Entity<Menu>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<DismissEvent> for Menu {}
impl EventEmitter<MenuEvent> for Menu {}

impl Focusable for Menu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Menu {
    /// Creates a menu described by `describe`, focused and ready to show.
    pub fn build(
        window: &mut Window,
        cx: &mut App,
        describe: impl FnOnce(Menu) -> Menu,
    ) -> Entity<Menu> {
        let restore_focus = window.focused(cx);
        let menu = cx.new(|cx| {
            describe(Menu {
                focus_handle: cx.focus_handle(),
                entries: Vec::new(),
                highlighted: None,
                submenu: None,
                bounds: None,
                restore_focus,
            })
        });
        let focus = menu.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        menu
    }

    /// Adds an item that runs `handler`.
    pub fn item(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.entries.push(MenuEntry::Item {
            label: label.into(),
            icon: None,
            shortcut: None,
            checked: false,
            disabled: false,
            handler: Rc::new(handler),
        });
        self
    }

    /// Adds an item that runs `command` from the catalog, with its label and
    /// shortcut, disabled while it cannot run. The command is dispatched
    /// from the focused element, so the window's handler runs it.
    pub fn command(self, command: &crate::seams::CommandInfo) -> Self {
        let action = command.action();
        let menu = self
            .item(command.label.clone(), move |window, cx| {
                window.dispatch_action(Box::new(action.clone()), cx)
            })
            .disabled(!command.enabled);
        match command.shortcut.clone() {
            Some(keys) => menu.shortcut(keys),
            None => menu,
        }
    }

    /// Sets the shortcut (neutral notation) of the last item.
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        if let Some(MenuEntry::Item { shortcut, .. }) = self.entries.last_mut() {
            *shortcut = Some(keys.into());
        }
        self
    }

    /// Sets the icon of the last item or submenu.
    pub fn icon(mut self, glyph: Icon) -> Self {
        if let Some(MenuEntry::Item { icon, .. } | MenuEntry::Submenu { icon, .. }) =
            self.entries.last_mut()
        {
            *icon = Some(glyph)
        }
        self
    }

    /// Shows a check mark on the last item.
    pub fn checked(mut self, is_checked: bool) -> Self {
        if let Some(MenuEntry::Item { checked, .. }) = self.entries.last_mut() {
            *checked = is_checked;
        }
        self
    }

    /// Disables the last item.
    pub fn disabled(mut self, is_disabled: bool) -> Self {
        if let Some(MenuEntry::Item { disabled, .. }) = self.entries.last_mut() {
            *disabled = is_disabled;
        }
        self
    }

    /// Starts a new group (a hairline with 4px margin).
    pub fn separator(mut self) -> Self {
        self.entries.push(MenuEntry::Separator);
        self
    }

    /// Adds a submenu described by `describe`, opened on hover or Right.
    pub fn submenu(
        mut self,
        label: impl Into<SharedString>,
        describe: impl Fn(Menu) -> Menu + 'static,
    ) -> Self {
        self.entries.push(MenuEntry::Submenu {
            label: label.into(),
            icon: None,
            build: Rc::new(describe),
        });
        self
    }

    /// Whether `position` is inside this menu or one of its open submenus.
    pub fn contains(&self, position: Point<Pixels>, cx: &App) -> bool {
        self.bounds.is_some_and(|bounds| bounds.contains(&position))
            || self
                .submenu
                .as_ref()
                .is_some_and(|submenu| submenu.menu.read(cx).contains(position, cx))
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_highlight(1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.move_highlight(-1, cx);
    }

    fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.entries.len() as isize;
        if count == 0 {
            return;
        }
        let mut index = match self.highlighted {
            Some(index) => index as isize,
            None if step > 0 => -1,
            None => count,
        };
        for _ in 0..count {
            index = (index + step).rem_euclid(count);
            if self.entries[index as usize].is_selectable() {
                self.highlighted = Some(index as usize);
                cx.notify();
                return;
            }
        }
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.highlighted {
            self.activate(index, window, cx);
        }
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(MenuEvent::Closed);
    }

    fn open_highlighted_submenu(
        &mut self,
        _: &OpenSubmenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.highlighted
            && matches!(self.entries[index], MenuEntry::Submenu { .. })
        {
            self.open_submenu(index, window, cx);
            if let Some(submenu) = self.submenu.as_ref() {
                submenu
                    .menu
                    .update(cx, |menu, cx| menu.move_highlight(1, cx));
                let focus = submenu.menu.read(cx).focus_handle.clone();
                window.focus(&focus, cx);
            }
        }
    }

    fn close_submenu(&mut self, _: &CloseSubmenu, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(MenuEvent::Closed);
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match &self.entries[index] {
            MenuEntry::Item {
                disabled: false,
                handler,
                ..
            } => {
                let handler = handler.clone();
                cx.emit(DismissEvent);
                // Once the menu has closed and given focus back, so an item
                // that moves focus (Rename in place) keeps it there.
                window.defer(cx, move |window, cx| handler(window, cx));
            }
            MenuEntry::Submenu { .. } => {
                self.open_submenu(index, window, cx);
            }
            _ => {}
        }
    }

    fn open_submenu(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .submenu
            .as_ref()
            .is_some_and(|open| open.index == index)
        {
            return;
        }
        let MenuEntry::Submenu { build, .. } = &self.entries[index] else {
            self.submenu = None;
            return;
        };
        let build = build.clone();
        let parent_focus = self.focus_handle.clone();
        let menu = Menu::build(window, cx, |menu| build(menu));
        window.focus(&parent_focus, cx);
        let chosen = cx.subscribe(&menu, |_, _, _: &DismissEvent, cx| cx.emit(DismissEvent));
        let closed = cx.subscribe_in(&menu, window, |this, _, _: &MenuEvent, window, cx| {
            this.submenu = None;
            window.focus(&this.focus_handle, cx);
            cx.notify();
        });
        self.submenu = Some(OpenSubmenuState {
            index,
            menu,
            _subscriptions: [chosen, closed],
        });
        cx.notify();
    }

    fn hover_entry(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.highlighted = Some(index);
        if matches!(self.entries[index], MenuEntry::Submenu { .. }) {
            self.open_submenu(index, window, cx);
        } else if self.submenu.is_some() {
            self.submenu = None;
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }
}

impl Render for Menu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let entity = cx.entity();
        // Submenus open to the right unless that would leave the window.
        let opens_left = self.bounds.is_some_and(|bounds| {
            bounds.right() + metrics::MENU_MIN_WIDTH > window.viewport_size().width
        });
        let rows =
            self.entries.iter().enumerate().map(|(index, entry)| {
                let highlighted = self.highlighted == Some(index);
                let open = self
                    .submenu
                    .as_ref()
                    .is_some_and(|open| open.index == index);
                match entry {
                    MenuEntry::Separator => div()
                        .my(metrics::SPACE_1)
                        .h(metrics::HAIRLINE)
                        .bg(colors.rule)
                        .into_any_element(),
                    MenuEntry::Item {
                        label,
                        icon,
                        shortcut,
                        checked,
                        disabled,
                        ..
                    } => {
                        let mut row = Row::new(("menu-item", index), label.clone())
                            .role(Role::MenuItem)
                            .checked(*checked)
                            .rounded()
                            .highlighted(highlighted)
                            .disabled(*disabled)
                            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                                if *hovered {
                                    this.hover_entry(index, window, cx)
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate(index, window, cx)
                            }));
                        if *checked {
                            row = row.icon(Icon::Check);
                        } else if let Some(icon) = icon {
                            row = row.icon(*icon);
                        } else if self.has_marks() {
                            row = row.blank_icon();
                        }
                        if let Some(shortcut) = shortcut {
                            row = row.shortcut(shortcut.clone());
                        }
                        row.into_any_element()
                    }
                    MenuEntry::Submenu { label, icon, .. } => {
                        let mut row = Row::new(("menu-submenu", index), label.clone())
                            .role(Role::MenuItem)
                            .rounded()
                            .highlighted(highlighted || open)
                            .trailing_icon(Icon::ChevronRight)
                            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                                if *hovered {
                                    this.hover_entry(index, window, cx)
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate(index, window, cx)
                            }));
                        if let Some(icon) = icon {
                            row = row.icon(*icon);
                        } else if self.has_marks() {
                            row = row.blank_icon();
                        }
                        div()
                            .relative()
                            .child(row)
                            .when_some(
                                self.submenu.as_ref().filter(|open| open.index == index),
                                |this, open| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .top(-metrics::SPACE_1 - metrics::HAIRLINE)
                                            .map(|this| {
                                                if opens_left {
                                                    this.right(relative(1.))
                                                } else {
                                                    this.left(relative(1.))
                                                }
                                            })
                                            .child(
                                                Popover::new(("submenu", index))
                                                    .anchor(if opens_left {
                                                        Anchor::TopRight
                                                    } else {
                                                        Anchor::TopLeft
                                                    })
                                                    .priority(2)
                                                    .child(open.menu.clone()),
                                            ),
                                    )
                                },
                            )
                            .into_any_element()
                    }
                }
            });
        div()
            .id("menu")
            .role(Role::Menu)
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::open_highlighted_submenu))
            .on_action(cx.listener(Self::close_submenu))
            .relative()
            .flex()
            .flex_col()
            .min_w(metrics::MENU_MIN_WIDTH)
            .p(metrics::SPACE_1)
            .type_style(TypeStyle::Ui)
            .text_color(colors.text)
            .children(rows)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |menu, _| menu.bounds = Some(bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }
}

impl Menu {
    fn has_marks(&self) -> bool {
        self.entries.iter().any(|entry| match entry {
            MenuEntry::Item { icon, checked, .. } => icon.is_some() || *checked,
            MenuEntry::Submenu { icon, .. } => icon.is_some(),
            MenuEntry::Separator => false,
        })
    }
}

/// Owns an open menu or popover on behalf of a view: where it opened, and the
/// subscriptions that close it. Keep one in a view's state and render
/// [`MenuSlot::render`] somewhere in the view.
#[derive(Default)]
pub struct MenuSlot {
    open: Option<OpenMenu>,
    anchor: Option<Anchor>,
}

struct OpenMenu {
    menu: Entity<Menu>,
    position: Option<Point<Pixels>>,
    _subscriptions: [Subscription; 2],
}

impl MenuSlot {
    /// A slot whose menu puts `anchor`'s corner at its place, such as
    /// [`Anchor::BottomRight`] for a menu that opens upward from a bar at
    /// the bottom of a window. Menus open downward from their top-left
    /// corner by default.
    pub fn anchored(anchor: Anchor) -> Self {
        Self {
            open: None,
            anchor: Some(anchor),
        }
    }

    /// Opens `menu` at `position` (window coordinates), or in place when
    /// `None`, replacing any menu already open. Focus returns to where it was
    /// before the menu was built when it closes. `slot` finds this slot in the
    /// view.
    pub fn open<V: 'static>(
        &mut self,
        menu: Entity<Menu>,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<V>,
        slot: impl Fn(&mut V) -> &mut MenuSlot + Clone + 'static,
    ) {
        let close_on_choice = {
            let slot = slot.clone();
            cx.subscribe_in(
                &menu,
                window,
                move |view, _, _: &DismissEvent, window, cx| {
                    slot(view).close(window, cx);
                    cx.notify();
                },
            )
        };
        let close_on_escape =
            cx.subscribe_in(&menu, window, move |view, _, _: &MenuEvent, window, cx| {
                slot(view).close(window, cx);
                cx.notify();
            });
        self.open = Some(OpenMenu {
            menu,
            position,
            _subscriptions: [close_on_choice, close_on_escape],
        });
        cx.notify();
    }

    /// Closes the open menu, if any, and restores focus.
    pub fn close(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(open) = self.open.take()
            && let Some(focus) = open.menu.read(cx).restore_focus.clone()
        {
            window.focus(&focus, cx);
        }
    }

    /// Whether a menu is open.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The open menu as a popover, dismissed by a click outside it. Renders
    /// nothing when closed.
    pub fn render<V: 'static>(
        &self,
        cx: &mut Context<V>,
        slot: impl Fn(&mut V) -> &mut MenuSlot + 'static,
    ) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let menu = open.menu.clone();
        let mut popover = Popover::new("menu-popover");
        if let Some(anchor) = self.anchor {
            popover = popover.anchor(anchor);
        }
        if let Some(position) = open.position {
            popover = popover.at(position);
        }
        Some(
            div()
                .child(popover.child(menu.clone()))
                .on_mouse_down_out(cx.listener(
                    move |view, event: &gpui::MouseDownEvent, window, cx| {
                        if !menu.read(cx).contains(event.position, cx) {
                            slot(view).close(window, cx);
                            cx.notify();
                        }
                    },
                ))
                .into_any_element(),
        )
    }
}
