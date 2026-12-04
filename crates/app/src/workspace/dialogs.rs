//! The workspace's small dialogs: Settings (⌘,), About, the keyboard
//! shortcut reference, name prompts, and saving and restoring versions.

use gpui::{
    App, Context, DismissEvent, Entity, Focusable, IntoElement, Subscription, WeakEntity, Window,
    div, prelude::*,
};
use misketch_agent::{Model, Thinking};
use misketch_core::Version;
use misketch_editor::commands::VersionList;
use serde_json::json;

use super::Workspace;
use crate::{
    components::{
        Button, ButtonKind, CheckState, Checkbox, Dialog, Field, FieldEvent, Lockup, ScrollArea,
        Select, TextInput, TextInputEvent, expression::NumberEdit, field::FieldChange,
        select::SelectEvent,
    },
    keymap::RunCommand,
    settings::Settings,
    theme::{AppearancePreference, Theme, ThemeStyled, TypeStyle, metrics, radius},
};

impl Workspace {
    /// A dialog titled `title` with one text field holding `initial`
    /// (selected). Enter or the `action` button calls `submit` with the
    /// trimmed text, unless it is empty; Esc or Cancel closes it.
    pub(super) fn ask_for_name(
        &mut self,
        title: &'static str,
        action: &'static str,
        initial: String,
        submit: impl Fn(String, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text(initial, cx);
            input.select_all_on_focus();
            input
        });
        let submit = std::rc::Rc::new({
            let input = input.clone();
            move |window: &mut Window, cx: &mut App| {
                let name = input.read(cx).text().trim().to_string();
                if !name.is_empty() {
                    submit(name, window, cx);
                }
            }
        });
        let field = cx.new(|_| NameField {
            input: input.clone(),
        });
        let dialog = cx.new(|cx| {
            let submit = submit.clone();
            Dialog::new(title, cx)
                .content(field)
                .action("Cancel", ButtonKind::Default, |_, _| {}, cx)
                .action(
                    action,
                    ButtonKind::Primary,
                    move |window, cx| submit(window, cx),
                    cx,
                )
        });
        cx.subscribe_in(&input, window, {
            let dialog = dialog.downgrade();
            move |_, _, event: &TextInputEvent, window, cx| {
                if matches!(event, TextInputEvent::Submitted) {
                    submit(window, cx);
                }
                if matches!(event, TextInputEvent::Submitted | TextInputEvent::Cancelled) {
                    dialog.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
                }
            }
        })
        .detach();
        self.open_dialog(dialog, window, cx);
        window.focus(&input.focus_handle(cx), cx);
        input.update(cx, |input, cx| input.select_all_text(cx));
    }

    pub(super) fn open_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let preferences = cx.new(|cx| Preferences::new(window, cx));
        let dialog = cx.new(|cx| {
            Dialog::new("Settings", cx).content(preferences).action(
                "Done",
                ButtonKind::Primary,
                |_, _| {},
                cx,
            )
        });
        self.open_dialog(dialog, window, cx);
    }

    /// Asks for a name and saves the file as a version (`version.save`).
    pub(super) fn open_save_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_for_name(
            "Save version",
            "Save",
            String::new(),
            |name, window, cx| {
                let save = RunCommand::with_arguments("version.save", json!({ "name": name }));
                window.dispatch_action(Box::new(save), cx);
            },
            window,
            cx,
        );
    }

    /// The saved versions, newest first, each with a Restore button
    /// (`version.restore`, one undoable change).
    pub(super) fn open_version_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let versions = self
            .session
            .update(cx, |session, cx| session.run(VersionList {}, cx))
            .unwrap_or_default();
        let list = cx.new(|_| VersionHistory {
            versions: versions.into_iter().rev().collect(),
            dialog: None,
        });
        let dialog = cx.new(|cx| {
            Dialog::new("Version history", cx)
                .body(
                    "Restoring a version replaces the file with it. It is one change: \
                     undo brings back what you have now.",
                )
                .content(list.clone())
                .action("Done", ButtonKind::Primary, |_, _| {}, cx)
        });
        list.update(cx, |list, _| list.dialog = Some(dialog.downgrade()));
        self.open_dialog(dialog, window, cx);
    }

    pub(super) fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let about = cx.new(|_| About);
        let dialog = cx.new(|cx| {
            Dialog::new("About misketch", cx).content(about).action(
                "Done",
                ButtonKind::Primary,
                |_, _| {},
                cx,
            )
        });
        self.open_dialog(dialog, window, cx);
    }

    pub(super) fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commands = self.all_commands(cx);
        let registry = self.session.read(cx).editor().commands();
        let (dialog, search) = super::shortcuts::dialog(commands, registry, window, cx);
        self.open_dialog(dialog, window, cx);
        window.focus(&search, cx);
    }
}

/// The About dialog's content (DESIGN.md §8, *About*).
struct About;

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .child(Lockup)
            .child(
                div()
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text)
                    .child("A local design tool where you and Claude work on the same file."),
            )
            .child(
                div()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child(concat!("Version ", env!("CARGO_PKG_VERSION"))),
            )
    }
}

/// The Settings dialog's content (DESIGN.md §8, *Settings*).
struct Preferences {
    appearance: Entity<Select>,
    nudge: Entity<Field>,
    big_nudge: Entity<Field>,
    model: Entity<Select>,
    thinking: Entity<Select>,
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
        let model = cx.new(|cx| {
            let selected = Model::ALL
                .iter()
                .position(|model| *model == settings.thread_model);
            Select::new(Model::ALL.map(Model::label), selected, cx)
        });
        let thinking = cx.new(|cx| {
            let selected = Thinking::ALL
                .iter()
                .position(|thinking| *thinking == settings.thread_thinking);
            Select::new(Thinking::ALL.map(Thinking::label), selected, cx)
        });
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
            cx.subscribe(&model, |_, _, event: &SelectEvent, cx| {
                let SelectEvent::Changed(index) = *event;
                Settings::change(cx, |settings| settings.thread_model = Model::ALL[index]);
            }),
            cx.subscribe(&thinking, |_, _, event: &SelectEvent, cx| {
                let SelectEvent::Changed(index) = *event;
                Settings::change(cx, |settings| {
                    settings.thread_thinking = Thinking::ALL[index]
                });
            }),
            // Redraws the boxes after a change from anywhere, and the line
            // about Claude Code once it is found.
            cx.observe_global::<Settings>(|_, cx| cx.notify()),
            crate::agent::redraw_on_claude_install(cx),
        ];
        Self {
            appearance,
            nudge,
            big_nudge,
            model,
            thinking,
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
        let heading = |name: &'static str| {
            div()
                .flex()
                .items_center()
                .h(metrics::ROW_HEIGHT)
                .mt(metrics::SPACE_2)
                .type_style(TypeStyle::UiStrong)
                .text_color(colors.text)
                .child(name)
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
            .child(heading("Claude"))
            .child(row("Model", self.model.clone().into_any_element()))
            .child(row("Thinking", self.thinking.clone().into_any_element()))
            .child(snapping(
                "notify",
                "Notify when Claude finishes",
                settings.notify,
                |settings, on| settings.notify = on,
            ))
            .child(claude_code(cx))
    }
}

/// Which Claude Code misketch runs, or what to do about there being none,
/// with a way to look again.
fn claude_code(cx: &mut Context<Preferences>) -> impl IntoElement + use<> {
    let colors = *Theme::of(cx).colors();
    let (words, ink) = match crate::agent::claude_install(cx) {
        Some(Ok((version, path))) => (
            format!("Claude Code {version} · {}", path.display()),
            colors.text_2,
        ),
        Some(Err(problem)) => (problem, colors.danger),
        None => ("Looking for Claude Code…".to_owned(), colors.text_2),
    };
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(metrics::SPACE_1)
        .child(
            div()
                .w_full()
                .type_style(TypeStyle::Label)
                .text_color(ink)
                .child(words),
        )
        .child(
            div().ml(-metrics::SPACE_2).child(
                Button::new("find-claude", "Look again")
                    .kind(ButtonKind::Quiet)
                    .on_click(cx.listener(|_, _, _, cx| {
                        crate::agent::find_claude_again(cx);
                        cx.notify();
                    })),
            ),
        )
}

/// The single text field of a name dialog.
struct NameField {
    input: Entity<TextInput>,
}

impl Render for NameField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let focused = self.input.read(cx).is_focused(window);
        div()
            .flex()
            .items_center()
            .h(metrics::CONTROL_HEIGHT)
            .px(metrics::SPACE_2)
            .rounded(radius::R2)
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.rule)
            .when(focused, |this| this.focus_ring(theme))
            .type_style(TypeStyle::Ui)
            .text_color(colors.text)
            .child(self.input.clone())
    }
}

/// The rows of the version history dialog.
struct VersionHistory {
    versions: Vec<Version>,
    dialog: Option<WeakEntity<Dialog>>,
}

/// The most versions visible before the list scrolls.
const VISIBLE_VERSIONS: usize = 8;

impl Render for VersionHistory {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        if self.versions.is_empty() {
            return div()
                .type_style(TypeStyle::Body)
                .text_color(colors.text_2)
                .child("No versions yet. Save one with File › Save version.")
                .into_any_element();
        }
        let rows: Vec<gpui::AnyElement> = self
            .versions
            .iter()
            .map(|version| {
                let restore =
                    RunCommand::with_arguments("version.restore", json!({ "version": version.id }));
                let dialog = self.dialog.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .h(metrics::ROW_HEIGHT)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text)
                            .child(version.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(saved_at(version.created)),
                    )
                    .child(
                        Button::new(("restore-version", version.id as usize), "Restore").on_click(
                            move |_, window, cx| {
                                window.dispatch_action(Box::new(restore.clone()), cx);
                                if let Some(dialog) = &dialog {
                                    dialog.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
                                }
                            },
                        ),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .h(metrics::ROW_HEIGHT * rows.len().min(VISIBLE_VERSIONS) as f32)
            .child(ScrollArea::new("versions").children(rows))
            .into_any_element()
    }
}

/// When a version was saved, as local date and time (`Dec 1, 14:05`).
fn saved_at(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%b %-d, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
