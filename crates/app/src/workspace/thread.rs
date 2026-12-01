//! The Thread panel (DESIGN.md §7.4): the file's messages to and from the
//! agent and people, as left-aligned rows that begin with the avatar and
//! name (never bubbles), and a composer.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ScrollHandle,
    SharedString, Subscription, Window, div, point, prelude::*, px,
};

use crate::{
    actor::Avatar,
    components::{IconButton, ScrollArea, TextInput, TextInputEvent},
    icons::Icon,
    seams::ThreadMessage,
    session::Session,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// What the thread asks its owner to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadEvent {
    /// The person sent a message (to the file, or to the agent).
    Send(SharedString),
    /// Show the changes of the message at this index in history.
    ViewChanges(usize),
}

/// The thread. Feed it with [`ThreadPanel::set_messages`].
pub struct ThreadPanel {
    _session: Entity<Session>,
    focus_handle: FocusHandle,
    entity: gpui::WeakEntity<ThreadPanel>,
    messages: Vec<ThreadMessage>,
    composer: Entity<TextInput>,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<ThreadEvent> for ThreadPanel {}

impl Focusable for ThreadPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ThreadPanel {
    /// An empty thread.
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_placeholder("Message the file, or ask Claude");
            input
        });
        let subscription =
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submitted => this.send(cx),
                    TextInputEvent::Cancelled => window.focus(&this.focus_handle, cx),
                    TextInputEvent::Changed | TextInputEvent::Blurred => cx.notify(),
                },
            );
        Self {
            _session: session,
            focus_handle: cx.focus_handle(),
            entity: cx.weak_entity(),
            messages: Vec::new(),
            composer,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        }
    }

    /// Shows `messages`, oldest first, scrolled to the newest.
    pub fn set_messages(&mut self, messages: Vec<ThreadMessage>, cx: &mut Context<Self>) {
        self.messages = messages;
        self.scroll.set_offset(point(px(0.), px(f32::MIN)));
        cx.notify();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let text: SharedString = self.composer.read(cx).text().trim().to_string().into();
        if text.is_empty() {
            return;
        }
        self.composer.update(cx, |input, cx| input.set_text("", cx));
        cx.emit(ThreadEvent::Send(text));
    }

    fn render_message(&self, index: usize, message: &ThreadMessage, cx: &App) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        let panel = self.entity.clone();
        div()
            .flex()
            .gap(metrics::SPACE_2)
            .px(metrics::PANEL_PADDING)
            .child(Avatar::new(&message.author))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(metrics::SPACE_2)
                            .h(metrics::AVATAR)
                            .child(
                                div()
                                    .type_style(TypeStyle::UiStrong)
                                    .text_color(colors.text)
                                    .child(message.author.name.clone()),
                            )
                            .child(
                                div()
                                    .type_style(TypeStyle::Label)
                                    .text_color(colors.text_2)
                                    .child(message.time.clone()),
                            ),
                    )
                    .child(
                        div()
                            .type_style(TypeStyle::Body)
                            .text_color(colors.text)
                            .child(message.text.clone()),
                    )
                    .when_some(message.changes, |this, changes| {
                        this.child(
                            div()
                                .flex()
                                .gap(metrics::SPACE_1)
                                .type_style(TypeStyle::Label)
                                .text_color(colors.text_2)
                                .child(format!("{changes} changes ·"))
                                .child(
                                    div()
                                        .id(("view-changes", index))
                                        .text_color(colors.accent)
                                        .cursor_pointer()
                                        .hover(|style| style.underline())
                                        .child("view in history")
                                        .on_click(move |_, _, cx| {
                                            panel
                                                .update(cx, |_, cx| {
                                                    cx.emit(ThreadEvent::ViewChanges(index))
                                                })
                                                .ok();
                                        }),
                                ),
                        )
                    }),
            )
    }
}

impl Render for ThreadPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let focused = self.composer.read(cx).is_focused(window);
        let empty = self.composer.read(cx).text().trim().is_empty();
        let messages: Vec<_> = self
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| self.render_message(index, message, cx).into_any_element())
            .collect();
        let entity = cx.entity();
        div()
            .id("thread")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().flex_1().min_h_0().child(
                    ScrollArea::new("thread-scroll")
                        .track_scroll(&self.scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(metrics::SPACE_4)
                                .pb(metrics::SPACE_3)
                                .children(messages),
                        ),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .px(metrics::PANEL_PADDING)
                    .pb(metrics::SPACE_3)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(metrics::SPACE_1)
                            .min_h(metrics::CONTROL_HEIGHT_DIALOG)
                            .pl(metrics::SPACE_2)
                            .pr(metrics::HAIRLINE)
                            .rounded(radius::R2)
                            .bg(colors.surface_raised)
                            .border_1()
                            .border_color(colors.rule)
                            .when(focused, |this| this.focus_ring(theme))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .type_style(TypeStyle::Body)
                                    .text_color(colors.text)
                                    .child(self.composer.clone()),
                            )
                            .child(
                                IconButton::new("send", Icon::Send, "Send")
                                    .shortcut("enter")
                                    .disabled(empty)
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |thread, cx| thread.send(cx))
                                    }),
                            ),
                    ),
            )
    }
}
