//! The workspace's small dialogs: Preferences (⌘,), About, and the keyboard
//! shortcut reference.

use gpui::{Context, Entity, IntoElement, SharedString, Window, div, prelude::*};

use super::Workspace;
use crate::{
    components::{ButtonKind, Dialog, ScrollArea, Select, select::SelectEvent},
    keymap,
    seams::CommandInfo,
    theme::{AppearancePreference, Theme, ThemeStyled, TypeStyle, metrics},
};

impl Workspace {
    pub(super) fn open_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let preferences = cx.new(Preferences::new);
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
}

impl Preferences {
    fn new(cx: &mut Context<Self>) -> Self {
        let current = Theme::of(cx).preference();
        let selected = AppearancePreference::ALL
            .iter()
            .position(|preference| *preference == current);
        let appearance = cx.new(|cx| {
            Select::new(
                AppearancePreference::ALL.map(AppearancePreference::label),
                selected,
                cx,
            )
        });
        cx.subscribe(&appearance, |_, _, event: &SelectEvent, cx| {
            let SelectEvent::Changed(index) = *event;
            Theme::set_preference(AppearancePreference::ALL[index], cx);
        })
        .detach();
        Self { appearance }
    }
}

impl Render for Preferences {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(metrics::SPACE_3)
            .child(
                div()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text)
                    .child("Appearance"),
            )
            .child(
                div()
                    .w(metrics::SPACE_7 * 3.)
                    .child(self.appearance.clone()),
            )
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
