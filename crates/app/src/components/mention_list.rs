//! The mention list (DESIGN.md §8, *Mention list*): a [`TextInput`] that
//! completes `@Name`. Typing `@` opens a list on the floating level, 200px
//! wide, its top 4px below the caret's line and its left edge at the `@`:
//! one 28px row per person who can be mentioned (avatar, name, and `agent`
//! for an agent), at most eight. Letters typed after the `@` filter by name
//! prefix with the first match highlighted; Up and Down move, Enter or Tab
//! inserts `@Name ` and closes the list, Esc closes only the list, and with
//! no match it closes.
//!
//! The owner keeps listening to the input's own events: while the list is
//! open, Enter and Esc go to the list instead, so the owner sees neither.
//!
//! ```ignore
//! let field = cx.new(|cx| MentionList::new(input.clone(), move |cx| people(cx), window, cx));
//! // render `field` where the input would go
//! ```

use std::rc::Rc;

use gpui::{
    App, Context, Entity, IntoElement, KeyBinding, SharedString, Subscription, Window, actions,
    div, point, prelude::*,
};

use super::{
    popover::Popover,
    text_input::{self, TextInput, TextInputEvent},
};
use crate::{
    actor::{Actor, Avatar},
    app::FocusNext,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

actions!(mention_list, [NextMention, PreviousMention]);

const KEY_CONTEXT: &str = "MentionList";

/// Binds the list's keys (only while it is open). Call once at startup.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", NextMention, context),
        KeyBinding::new("up", PreviousMention, context),
    ]);
}

/// Who can be mentioned right now, in the list's order.
type People = Rc<dyn Fn(&App) -> Vec<Actor>>;

/// The open list: where its `@` is and what matches.
struct Open {
    /// Byte offset of the `@` in the input's text.
    at: usize,
    matches: Vec<Actor>,
    highlighted: usize,
}

/// A text input that completes `@Name`. See the module documentation.
pub struct MentionList {
    input: Entity<TextInput>,
    people: People,
    open: Option<Open>,
    _subscription: Subscription,
}

impl MentionList {
    /// Completes mentions in `input`. `people` lists who can be mentioned,
    /// in the order the list shows them; it is asked each time the list
    /// opens or filters.
    pub fn new(
        input: Entity<TextInput>,
        people: impl Fn(&App) -> Vec<Actor> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            TextInputEvent::Changed => this.refresh(cx),
            TextInputEvent::Blurred => this.close(cx),
            TextInputEvent::Submitted | TextInputEvent::Cancelled => {}
        });
        Self {
            input,
            people: Rc::new(people),
            open: None,
            _subscription: subscription,
        }
    }

    /// Opens, filters or closes the list for the text before the caret: an
    /// `@` at the start or after a space, then letters with no space.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (text, caret) = {
            let input = self.input.read(cx);
            (input.text().to_owned(), input.caret())
        };
        let typed = &text[..caret.min(text.len())];
        let at = typed.rfind('@').filter(|at| {
            let query = &typed[at + 1..];
            let starts_word = typed[..*at]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            starts_word && !query.contains(char::is_whitespace)
        });
        self.open = at.and_then(|at| {
            let query = typed[at + 1..].to_lowercase();
            let matches: Vec<Actor> = (self.people)(cx)
                .into_iter()
                .filter(|person| person.name.to_lowercase().starts_with(&query))
                .take(metrics::MENTION_LIST_ROWS_MAX)
                .collect();
            (!matches.is_empty()).then_some(Open {
                at,
                matches,
                highlighted: 0,
            })
        });
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.notify();
        }
    }

    fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open {
            let count = open.matches.len() as isize;
            open.highlighted = (open.highlighted as isize + step).rem_euclid(count) as usize;
            cx.notify();
        }
    }

    /// Replaces the `@` and the letters after it with `@Name ` and closes
    /// the list.
    fn insert(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(open) = self.open.take() else {
            return;
        };
        let Some(person) = open.matches.get(index) else {
            return;
        };
        let mention = format!("@{} ", person.name);
        self.input.update(cx, |input, cx| {
            let caret = input.caret();
            input.replace(open.at..caret, &mention, cx);
        });
        // Inserting fires a change, which finds no open `@` and closes.
        self.open = None;
        cx.notify();
    }

    fn insert_highlighted(&mut self, cx: &mut Context<Self>) {
        let index = self.open.as_ref().map_or(0, |open| open.highlighted);
        self.insert(index, cx)
    }

    fn render_list(&self, open: &Open, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (top, height) = self.input.read(cx).line_position(open.at)?;
        let colors = *Theme::of(cx).colors();
        let rows = open.matches.iter().enumerate().map(|(index, person)| {
            div()
                .id(("mention", index))
                .flex()
                .items_center()
                .gap(metrics::SPACE_2)
                .h(metrics::ROW_HEIGHT)
                .px(metrics::SPACE_2)
                .rounded(radius::R2)
                .cursor_pointer()
                .when(index == open.highlighted, |this| {
                    this.bg(colors.surface_hover)
                })
                .hover(|style| style.bg(colors.surface_hover))
                .on_click(cx.listener(move |this, _, _, cx| this.insert(index, cx)))
                .child(Avatar::new(person))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text)
                        .child(person.name.clone()),
                )
                .when(person.is_agent(), |this| {
                    this.child(
                        div()
                            .flex_none()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(SharedString::from("agent")),
                    )
                })
        });
        Some(
            Popover::new("mention-list")
                .at(point(top.x, top.y + height + metrics::SPACE_1))
                .child(
                    div()
                        .w(metrics::MENU_MIN_WIDTH)
                        .p(metrics::SPACE_1)
                        .flex()
                        .flex_col()
                        .children(rows),
                ),
        )
    }
}

impl Render for MentionList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = self
            .open
            .as_ref()
            .and_then(|open| self.render_list(open, cx));
        div()
            .w_full()
            .when(self.open.is_some(), |this| {
                this.key_context(KEY_CONTEXT)
                    .on_action(
                        cx.listener(|this, _: &NextMention, _, cx| this.move_highlight(1, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &PreviousMention, _, cx| this.move_highlight(-1, cx)),
                    )
                    // Enter and Esc are the input's own keys and Tab moves
                    // focus app-wide; while the list is open they are taken
                    // on the way down to it.
                    .capture_action(cx.listener(|this, _: &text_input::Submit, _, cx| {
                        cx.stop_propagation();
                        this.insert_highlighted(cx)
                    }))
                    .capture_action(cx.listener(|this, _: &FocusNext, _, cx| {
                        cx.stop_propagation();
                        this.insert_highlighted(cx)
                    }))
                    .capture_action(cx.listener(|this, _: &text_input::Cancel, _, cx| {
                        cx.stop_propagation();
                        this.close(cx)
                    }))
            })
            .child(self.input.clone())
            .children(list)
    }
}
