//! The workspace's small dialogs: Preferences (⌘,), About, and the keyboard
//! shortcut reference.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};

use super::Workspace;
use crate::{
    components::{
        ButtonKind, CheckState, Checkbox, Dialog, Field, FieldEvent, ScrollArea, Select,
        expression::NumberEdit, field::FieldChange, select::SelectEvent,
    },
    keymap,
    seams::CommandInfo,
    settings::Settings,
    theme::{AppearancePreference, Theme, ThemeStyled, TypeStyle, metrics},
};

impl Workspace {
    pub(super) fn open_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let preferences = cx.new(|cx| Preferences::new(window, cx));
        let dialog = cx.new(|cx| {
            Dialog::new("Preferences", cx).content(preferences).action(
                "Done",
                ButtonKind::Primary,
                |_, _| {},
                cx,
            )
        });
        self.open_dialog(dialog, window, cx);
    }

    pub(super) fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| {
            Dialog::new("About misketch", cx)
                .body(format!(
                    "misketch {}. A local design tool where people and Claude work on the same file.",
                    env!("CARGO_PKG_VERSION")
                ))
                .action("Done", ButtonKind::Primary, |_, _| {}, cx)
        });
        self.open_dialog(dialog, window, cx);
    }

    pub(super) fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commands: Vec<CommandInfo> = self
            .all_commands(cx)
            .into_iter()
            .filter(|command| command.shortcut.is_some())
            .collect();
        let list = cx.new(|_| ShortcutList { commands });
        let dialog = cx.new(|cx| {
            Dialog::new("Keyboard shortcuts", cx).content(list).action(
                "Done",
                ButtonKind::Primary,
                |_, _| {},
                cx,
            )
        });
        self.open_dialog(dialog, window, cx);
    }
}

/// The Preferences dialog's content: appearance, which the theme keeps.
struct Preferences {
    appearance: Entity<Select>,
    nudge: Entity<Field>,
    big_nudge: Entity<Field>,
    _subscriptions: Vec<Subscription>,
}

impl Preferences {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = *Settings::get(cx);
        let selected = AppearancePreference::ALL
            .iter()
            .position(|preference| *preference == settings.appearance);
        let appearance = cx.new(|cx| {
            Select::new(
                AppearancePreference::ALL.map(AppearancePreference::label),
                selected,
                cx,
            )
        });
        let distance = |value: f64, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                Field::number("", value, window, cx)
                    .unit("px", cx)
                    .range(0., MAX_NUDGE)
            })
        };
        let nudge = distance(settings.nudge, window, cx);
        let big_nudge = distance(settings.big_nudge, window, cx);
        let subscriptions = vec![
            cx.subscribe(&appearance, |_, _, event: &SelectEvent, cx| {
                let SelectEvent::Changed(index) = *event;
                Settings::change(cx, |settings| {
                    settings.appearance = AppearancePreference::ALL[index]
                });
            }),
            cx.subscribe(&nudge, |_, _, event: &FieldEvent, cx| {
                if let Some(value) = committed_number(event) {
                    Settings::change(cx, |settings| settings.nudge = value);
                }
            }),
            cx.subscribe(&big_nudge, |_, _, event: &FieldEvent, cx| {
                if let Some(value) = committed_number(event) {
                    Settings::change(cx, |settings| settings.big_nudge = value);
                }
            }),
            // Redraws the snapping boxes after a change from anywhere.
            cx.observe_global::<Settings>(|_, cx| cx.notify()),
        ];
        Self {
            appearance,
            nudge,
            big_nudge,
            _subscriptions: subscriptions,
        }
    }
}

/// The largest nudge the field accepts, in page pixels.
const MAX_NUDGE: f64 = 1000.;

/// The value a single-value number field settled on.
fn committed_number(event: &FieldEvent) -> Option<f64> {
    match event {
        FieldEvent::Commit(FieldChange::Number(NumberEdit::To(value))) => Some(*value),
        _ => None,
    }
}

impl Render for Preferences {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let settings = *Settings::get(cx);
        let row = |label: &'static str, control: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(metrics::SPACE_3)
                .h(metrics::ROW_HEIGHT)
                .child(
                    div()
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text)
                        .child(label),
                )
                .child(div().w(metrics::SPACE_7 * 3.).child(control))
        };
        let snapping =
            |id: &'static str, label: &'static str, on: bool, set: fn(&mut Settings, bool)| {
                Checkbox::new(
                    id,
                    if on {
                        CheckState::Checked
                    } else {
                        CheckState::Unchecked
                    },
                )
                .label(label)
                .on_toggle(move |state, _, cx| {
                    let on = *state == CheckState::Checked;
                    Settings::change(cx, |settings| set(settings, on));
                })
            };
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .child(row(
                "Appearance",
                self.appearance.clone().into_any_element(),
            ))
            .child(row("Nudge", self.nudge.clone().into_any_element()))
            .child(row(
                "Shift-nudge",
                self.big_nudge.clone().into_any_element(),
            ))
            .child(snapping(
                "snap-to-layers",
                "Snap to layers",
                settings.snap_to_layers,
                |settings, on| settings.snap_to_layers = on,
            ))
            .child(snapping(
                "snap-to-pixels",
                "Snap to whole pixels",
                settings.snap_to_pixels,
                |settings, on| settings.snap_to_pixels = on,
            ))
    }
}

/// Every command that has a shortcut, label and keys.
struct ShortcutList {
    commands: Vec<CommandInfo>,
}

impl Render for ShortcutList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let rows = self.commands.iter().map(|command| {
            let keys: SharedString = command
                .shortcut
                .as_deref()
                .map(keymap::display)
                .unwrap_or_default()
                .into();
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(metrics::ROW_HEIGHT)
                .child(
                    div()
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text)
                        .child(command.label.clone()),
                )
                .child(
                    div()
                        .type_style(TypeStyle::Label)
                        .text_color(colors.text_2)
                        .child(keys),
                )
        });
        div()
            .h(metrics::ROW_HEIGHT * 10.)
            .child(ScrollArea::new("shortcuts").child(div().pr(metrics::SPACE_3).children(rows)))
    }
}
