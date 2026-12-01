//! Field (DESIGN.md §8): the 24px input of the inspector and dialogs.
//!
//! A mono label sits inside at the left; numbers are mono, right-aligned and
//! tabular so they never shift. Dragging the label scrubs the value (Shift for
//! steps of 10). Typing accepts arithmetic, units and relative changes
//! (`240/3`, `50%`, `+10`). Up/Down step by 1, Shift by 10. Enter commits,
//! Esc reverts, Tab commits and moves on. A multi-selection that disagrees
//! shows "Mixed". While another actor changes the value, the field is outlined
//! in their color, carries their tag, and is read-only for you.

use gpui::{
    App, Context, CursorStyle, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyBinding, MouseButton, MouseDownEvent, Pixels, SharedString, Subscription, TextAlign, Window,
    actions, div, prelude::*,
};

use super::{
    drag::{escape_capture, pointer_capture},
    expression::{self, NumberEdit},
    swatch::Swatch,
    text_input::{TextInput, TextInputEvent},
    tooltip::Tooltip,
};
use crate::{
    actor::{Actor, NameTag},
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

actions!(field, [StepUp, StepDown, StepUpLarge, StepDownLarge]);

const KEY_CONTEXT: &str = "Field";
const FIELD_GROUP: &str = "field";
const LARGE_STEP: f64 = 10.;

/// Binds the stepping keys. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", StepUp, context),
        KeyBinding::new("down", StepDown, context),
        KeyBinding::new("shift-up", StepUpLarge, context),
        KeyBinding::new("shift-down", StepDownLarge, context),
    ]);
}

/// The label inside a field: mono text (`X`, `W`, `°`) or an icon.
#[derive(Clone, Debug)]
pub enum FieldLabel {
    /// A short mono label.
    Text(SharedString),
    /// An icon label (corner radius, rotation).
    Icon(Icon),
    /// A color swatch (paint rows: the swatch labels the hex value).
    #[expect(
        dead_code,
        reason = "for paint rows, which the inspector draws its own way for now"
    )]
    Swatch(gpui::Hsla),
}

impl From<&'static str> for FieldLabel {
    fn from(text: &'static str) -> Self {
        Self::Text(text.into())
    }
}

impl From<Icon> for FieldLabel {
    fn from(icon: Icon) -> Self {
        Self::Icon(icon)
    }
}

/// A change a person made in a field.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldChange {
    /// A number field changed. Apply the edit to each selected value; for a
    /// single value it is always [`NumberEdit::To`], already clamped.
    Number(NumberEdit),
    /// A text field changed.
    Text(SharedString),
}

/// What a [`Field`] tells its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldEvent {
    /// A scrub is in progress; show the change without recording it.
    Preview(FieldChange),
    /// The change is final (one history entry for a whole scrub).
    Commit(FieldChange),
    /// Esc during a scrub: undo the previews and keep the value from before.
    Cancel,
    /// The person asked to bind a variable (the variable button of a
    /// bindable field, or a bound field's token).
    BindVariable,
    /// The person asked to unbind the field's variable.
    UnbindVariable,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Number(f64),
    Text(SharedString),
    Mixed,
}

#[derive(Clone, Copy, Debug)]
struct Scrub {
    origin_x: Pixels,
    start: Option<f64>,
    moved: bool,
    last: Option<NumberEdit>,
}

/// A text or numeric field. Create with [`Field::number`] or [`Field::text`]
/// inside `cx.new`, then subscribe to its [`FieldEvent`]s.
pub struct Field {
    input: Entity<TextInput>,
    label: FieldLabel,
    numeric: bool,
    mono: bool,
    unit: Option<SharedString>,
    range: (f64, f64),
    value: Value,
    scrub: Option<Scrub>,
    held_by: Option<Actor>,
    /// Focused during a scrub, so Esc reaches the field and cancels it.
    scrub_focus: FocusHandle,
    bindable: bool,
    variable: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FieldEvent> for Field {}

impl Focusable for Field {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Field {
    /// A numeric field showing `value`.
    pub fn number(
        label: impl Into<FieldLabel>,
        value: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut field = Self::new(label.into(), Value::Number(value), window, cx);
        field.numeric = true;
        field.mono = true;
        field
            .input
            .update(cx, |input, _| input.set_alignment(TextAlign::Right));
        field.show_value(cx);
        field
    }

    /// A text field showing `value`.
    pub fn text(
        label: impl Into<FieldLabel>,
        value: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut field = Self::new(label.into(), Value::Text(value.into()), window, cx);
        field.show_value(cx);
        field
    }

    fn new(label: FieldLabel, value: Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx));
        input.update(cx, |input, _| {
            input.set_placeholder("Mixed");
            input.select_all_on_focus();
        });
        let events = cx.subscribe_in(&input, window, Self::on_input_event);
        let input_focus = input.focus_handle(cx);
        let redraw_on_focus = cx.on_focus(&input_focus, window, |_, _, cx| cx.notify());
        Self {
            input,
            label,
            numeric: false,
            mono: false,
            unit: None,
            range: (f64::MIN, f64::MAX),
            value,
            scrub: None,
            held_by: None,
            scrub_focus: cx.focus_handle(),
            bindable: false,
            variable: None,
            _subscriptions: vec![events, redraw_on_focus],
        }
    }

    /// Shows `unit` after the number (`%`, `°`, `px`) and accepts it typed.
    pub fn unit(mut self, unit: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        self.unit = Some(unit.into());
        self.show_value(cx);
        self
    }

    /// Offers a variable button on hover (DESIGN.md §2: binding is a
    /// command like any other), which emits [`FieldEvent::BindVariable`].
    pub fn bindable(mut self) -> Self {
        self.bindable = true;
        self
    }

    /// Shows the variable the value comes from, by name in the token
    /// treatment (DESIGN.md §4.3), instead of the value; `None` shows the
    /// value again.
    pub fn set_variable(&mut self, variable: Option<SharedString>, cx: &mut Context<Self>) {
        if self.variable != variable {
            self.variable = variable;
            cx.notify();
        }
    }

    /// What is typed in the field right now (committed or not).
    pub fn typed(&self, cx: &App) -> String {
        self.input.read(cx).text().to_string()
    }

    /// Shows `text` while the field is empty, instead of "Mixed" (for text
    /// that may be blank, such as a description).
    pub fn placeholder(self, text: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let text = text.into();
        self.input
            .update(cx, |input, _| input.set_placeholder(text));
        self
    }

    /// Clamps typed, stepped and scrubbed numbers to `min..=max`.
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.range = (min, max);
        self
    }

    /// Sets a text field's value in mono (hex colors, token names).
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Shows `value` (a new selection, or another actor's change).
    pub fn set_number(&mut self, value: f64, cx: &mut Context<Self>) {
        self.value = Value::Number(value);
        self.show_value(cx);
    }

    /// Shows `value` in a text field.
    pub fn set_text(&mut self, value: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.value = Value::Text(value.into());
        self.show_value(cx);
    }

    /// Shows "Mixed": the selection's values disagree.
    pub fn set_mixed(&mut self, cx: &mut Context<Self>) {
        self.value = Value::Mixed;
        self.show_value(cx);
    }

    /// Marks the field as being changed by `actor` (read-only for you), or
    /// releases it with `None`.
    pub fn set_held_by(
        &mut self,
        actor: Option<Actor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = actor.is_some();
        self.held_by = actor;
        self.input.update(cx, |input, _| input.set_tab_stop(!held));
        if held && self.input.read(cx).is_focused(window) {
            self.show_value(cx);
            window.blur(cx);
        }
        cx.notify();
    }

    fn display_text(&self) -> String {
        match &self.value {
            Value::Number(number) => {
                let unit = self.unit.as_deref().unwrap_or_default();
                format!("{}{unit}", format_number(*number))
            }
            Value::Text(text) => text.to_string(),
            Value::Mixed => String::new(),
        }
    }

    fn show_value(&mut self, cx: &mut Context<Self>) {
        let text = self.display_text();
        self.input.update(cx, |input, cx| input.set_text(text, cx));
        cx.notify();
    }

    fn clamp(&self, value: f64) -> f64 {
        value.clamp(self.range.0, self.range.1)
    }

    /// Resolves an edit against a single value (so owners get an absolute,
    /// clamped number), or keeps it relative for a mixed selection.
    fn resolve(&self, edit: NumberEdit) -> NumberEdit {
        match (&self.value, edit) {
            (Value::Number(current), edit) => NumberEdit::To(self.clamp(edit.apply(*current))),
            (_, NumberEdit::To(value)) => NumberEdit::To(self.clamp(value)),
            (_, relative) => relative,
        }
    }

    fn apply_number(&mut self, edit: NumberEdit, cx: &mut Context<Self>) {
        let edit = self.resolve(edit);
        if let NumberEdit::To(value) = edit {
            self.value = Value::Number(value);
        }
        self.show_value(cx);
        cx.emit(FieldEvent::Commit(FieldChange::Number(edit)));
    }

    fn commit_typed(&mut self, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).text().to_string();
        if typed == self.display_text() {
            return;
        }
        if !self.numeric {
            let text = SharedString::from(typed);
            self.value = Value::Text(text.clone());
            cx.emit(FieldEvent::Commit(FieldChange::Text(text)));
            return;
        }
        match expression::parse(&typed) {
            Some(edit) => self.apply_number(edit, cx),
            None => self.show_value(cx),
        }
    }

    fn on_input_event(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextInputEvent::Submitted => {
                self.commit_typed(cx);
                self.input.update(cx, |input, cx| input.select_all_text(cx));
            }
            TextInputEvent::Cancelled => {
                self.show_value(cx);
                window.blur(cx);
            }
            TextInputEvent::Blurred => {
                self.commit_typed(cx);
                cx.notify();
            }
            TextInputEvent::Changed => {}
        }
    }

    fn step(&mut self, amount: f64, cx: &mut Context<Self>) {
        if !self.numeric || self.held_by.is_some() {
            return;
        }
        self.commit_typed(cx);
        self.apply_number(NumberEdit::Add(amount), cx);
        self.input.update(cx, |input, cx| input.select_all_text(cx));
    }

    fn step_up(&mut self, _: &StepUp, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1., cx);
    }

    fn step_down(&mut self, _: &StepDown, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1., cx);
    }

    fn step_up_large(&mut self, _: &StepUpLarge, _: &mut Window, cx: &mut Context<Self>) {
        self.step(LARGE_STEP, cx);
    }

    fn step_down_large(&mut self, _: &StepDownLarge, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-LARGE_STEP, cx);
    }

    fn start_scrub(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.numeric || self.held_by.is_some() {
            return;
        }
        window.prevent_default();
        self.commit_typed(cx);
        window.focus(&self.scrub_focus, cx);
        self.scrub = Some(Scrub {
            origin_x: event.position.x,
            start: match self.value {
                Value::Number(number) => Some(number),
                _ => None,
            },
            moved: false,
            last: None,
        });
        cx.notify();
    }

    fn scrub_to(&mut self, x: Pixels, large: bool, cx: &mut Context<Self>) {
        let Some(mut scrub) = self.scrub else { return };
        let travelled = f32::from(x - scrub.origin_x) / metrics::SCRUB_PIXELS_PER_STEP;
        let steps = f64::from(travelled.round());
        let amount = steps * if large { LARGE_STEP } else { 1. };
        scrub.moved |= steps != 0.;
        let edit = match scrub.start {
            Some(start) => NumberEdit::To(self.clamp(start + amount)),
            None => NumberEdit::Add(amount),
        };
        if scrub.last != Some(edit) && scrub.moved {
            scrub.last = Some(edit);
            if let NumberEdit::To(value) = edit {
                self.value = Value::Number(value);
                self.show_value(cx);
            }
            cx.emit(FieldEvent::Preview(FieldChange::Number(edit)));
        }
        self.scrub = Some(scrub);
    }

    fn cancel_scrub(&mut self, cx: &mut Context<Self>) {
        let Some(scrub) = self.scrub.take() else {
            return;
        };
        if let Some(start) = scrub.start {
            self.value = Value::Number(start);
        }
        self.show_value(cx);
        if scrub.moved {
            cx.emit(FieldEvent::Cancel);
        }
    }

    fn end_scrub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scrub) = self.scrub.take() else {
            return;
        };
        match scrub.last {
            Some(edit) if scrub.moved => cx.emit(FieldEvent::Commit(FieldChange::Number(edit))),
            _ => {
                let focus = self.input.focus_handle(cx);
                window.focus(&focus, cx);
            }
        }
        cx.notify();
    }
}

impl Field {
    /// The name of the bound variable in the token treatment: mono, on
    /// `--surface-active`; pressing it picks another variable, and the
    /// button after it unbinds.
    fn render_token(&self, name: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(metrics::SPACE_1)
            .pl(metrics::SPACE_1)
            .child(
                div()
                    .id("variable-token")
                    .min_w_0()
                    .truncate()
                    .px(metrics::SPACE_1)
                    .rounded(radius::R1)
                    .bg(colors.surface_active)
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text)
                    .cursor_pointer()
                    .when(self.held_by.is_none(), |this| {
                        this.on_click(cx.listener(|_, _, _, cx| cx.emit(FieldEvent::BindVariable)))
                    })
                    .child(name),
            )
            .child(div().flex_1())
            .when(self.held_by.is_none(), |this| {
                this.child(
                    div()
                        .id("unbind-variable")
                        .flex()
                        .items_center()
                        .pr(metrics::SPACE_1)
                        .text_color(colors.text_2)
                        .hover(|style| style.text_color(colors.text))
                        .cursor_pointer()
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(FieldEvent::UnbindVariable)))
                        .tooltip(Tooltip::builder("Detach variable", None))
                        .child(Icon::Unlink.element()),
                )
            })
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let focused = self.input.read(cx).is_focused(window);
        let scrubbing = self.scrub.is_some();
        let held = self.held_by.clone();
        let label_color = if scrubbing {
            colors.text
        } else {
            colors.text_3
        };
        let unlabelled = matches!(&self.label, FieldLabel::Text(text) if text.is_empty());
        let label = match &self.label {
            FieldLabel::Text(text) => div().child(text.clone()).into_any_element(),
            FieldLabel::Icon(icon) => icon.element().into_any_element(),
            FieldLabel::Swatch(color) => Swatch::new(*color).into_any_element(),
        };
        div()
            .group(FIELD_GROUP)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::step_up))
            .on_action(cx.listener(Self::step_down))
            .on_action(cx.listener(Self::step_up_large))
            .on_action(cx.listener(Self::step_down_large))
            .relative()
            .flex()
            .items_center()
            .h(metrics::CONTROL_HEIGHT)
            .w_full()
            .min_w_0()
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .when(focused, |this| this.focus_ring(theme))
            .when_some(held.as_ref(), |this, actor| this.border_color(actor.fill()))
            .child(
                div()
                    .id("field-label")
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_full()
                    // An empty label keeps only the padding (and, for
                    // numbers, a sliver to scrub from).
                    .min_w(if unlabelled {
                        metrics::SPACE_1
                    } else {
                        metrics::ICON + metrics::SPACE_2
                    })
                    .pl(metrics::SPACE_2)
                    .type_style(TypeStyle::Label)
                    .text_color(label_color)
                    .when(self.numeric && held.is_none(), |this| {
                        this.cursor(CursorStyle::ResizeLeftRight)
                            .hover(|style| style.text_color(colors.text_2))
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::start_scrub))
                    })
                    .child(label),
            )
            .map(|this| match self.variable.clone() {
                Some(name) => this.child(self.render_token(name, cx)),
                None => this
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pr(metrics::SPACE_2)
                            .pl(metrics::SPACE_1)
                            .type_style(if self.mono {
                                TypeStyle::Value
                            } else {
                                TypeStyle::Ui
                            })
                            .text_color(colors.text)
                            .child(self.input.clone()),
                    )
                    .when(self.bindable && held.is_none(), |this| {
                        this.child(
                            div()
                                .id("bind-variable")
                                .absolute()
                                .right(metrics::HAIRLINE)
                                .top_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .px(metrics::SPACE_1)
                                .bg(colors.surface_raised)
                                .text_color(colors.text_2)
                                .opacity(0.)
                                .group_hover(FIELD_GROUP, |style| style.opacity(1.))
                                .hover(|style| style.text_color(colors.text))
                                .cursor_pointer()
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(FieldEvent::BindVariable)),
                                )
                                .tooltip(Tooltip::builder("Bind variable", None))
                                .child(Icon::Variable.element()),
                        )
                    }),
            })
            .when_some(held, |this, actor| {
                this.child(
                    // Clipped to the field's own width, so a long tag never
                    // covers the neighbouring field.
                    div()
                        .absolute()
                        .left(-metrics::HAIRLINE)
                        .right(-metrics::HAIRLINE)
                        .bottom(metrics::CONTROL_HEIGHT - metrics::HAIRLINE)
                        .flex()
                        .overflow_hidden()
                        .child(NameTag::new(&actor)),
                )
                .child(div().id("held").absolute().size_full().occlude())
            })
            .when(scrubbing, |this| {
                let entity = cx.entity();
                let release = cx.entity();
                let cancel = cx.entity();
                this.child(escape_capture(&self.scrub_focus, move |_, cx| {
                    cancel.update(cx, |field, cx| field.cancel_scrub(cx))
                }))
                .child(pointer_capture(
                    CursorStyle::ResizeLeftRight,
                    move |event, _, cx| {
                        entity.update(cx, |field, cx| {
                            field.scrub_to(event.position.x, event.modifiers.shift, cx)
                        })
                    },
                    move |_, window, cx| {
                        release.update(cx, |field, cx| field.end_scrub(window, cx))
                    },
                ))
            })
    }
}

/// Formats a number for a field: whole numbers plainly, others with up to
/// two decimals and no trailing zeros.
pub fn format_number(value: f64) -> String {
    let rounded = (value * 100.).round() / 100.;
    if rounded == rounded.trunc() {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}
