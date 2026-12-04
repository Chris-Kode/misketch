//! The keyboard shortcut reference (`help.shortcuts`, DESIGN.md §8,
//! *Keyboard shortcuts*): every command with a shortcut, in groups, searched
//! by name or keys.

use gpui::{
    App, AppContext, Context, DismissEvent, Entity, Focusable, IntoElement, SharedString,
    Subscription, Window, div, prelude::*,
};
use misketch_editor::Category;

use crate::{
    components::{Dialog, ScrollArea, TextInput, TextInputEvent},
    fuzzy::fuzzy_match,
    keymap,
    seams::CommandInfo,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// The columns the groups are laid out in.
const COLUMNS: usize = 2;

/// One command as the reference lists it.
struct Entry {
    label: SharedString,
    keys: SharedString,
    group: &'static str,
}

struct Reference {
    search: Entity<TextInput>,
    entries: Vec<Entry>,
    _search: Subscription,
}

/// The reference over `commands` (the catalog), grouped by the editor's
/// `registry`, as a dialog and the search field to focus in it.
pub(super) fn dialog(
    commands: Vec<CommandInfo>,
    registry: &[misketch_editor::CommandInfo],
    window: &mut Window,
    cx: &mut App,
) -> (Entity<Dialog>, gpui::FocusHandle) {
    let categories: std::collections::HashMap<&str, Category> = registry
        .iter()
        .map(|command| (command.id, command.category))
        .collect();
    let mut entries: Vec<Entry> = commands
        .into_iter()
        .filter_map(|command| {
            let keys = keymap::display(command.shortcut.as_deref()?);
            let group = group(&command.id, categories.get(command.id.as_ref()).copied());
            Some(Entry {
                label: command.label,
                keys: keys.into(),
                group,
            })
        })
        .collect();
    // Groups keep the order their first command has; commands keep theirs.
    let mut order: Vec<&str> = Vec::new();
    for entry in &entries {
        if !order.contains(&entry.group) {
            order.push(entry.group);
        }
    }
    entries.sort_by_key(|entry| order.iter().position(|group| *group == entry.group));

    let search = cx.new(|cx| {
        let mut search = TextInput::new(window, cx);
        search.set_placeholder("Search by name or keys");
        search
    });
    let focus = search.focus_handle(cx);
    let content = cx.new(|cx| {
        let changed = cx.subscribe(&search, |_, _, _: &TextInputEvent, cx| cx.notify());
        Reference {
            search: search.clone(),
            entries,
            _search: changed,
        }
    });
    let dialog = cx.new(|cx| {
        Dialog::new("Keyboard shortcuts", cx)
            .wide()
            .content(content)
    });
    // Esc in the search field closes the dialog, as it does elsewhere.
    let closing = dialog.downgrade();
    cx.subscribe(&search, move |_, event: &TextInputEvent, cx| {
        if matches!(event, TextInputEvent::Cancelled) {
            closing.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
        }
    })
    .detach();
    (dialog, focus)
}

/// The heading a command is listed under.
fn group(id: &str, category: Option<Category>) -> &'static str {
    let area = id.split('.').next().unwrap_or_default();
    match category {
        _ if area == "tool" => "Tools",
        _ if matches!(area, "thread" | "agent" | "mcp") => "Claude",
        Some(Category::Create) => "Create",
        Some(Category::Select) => "Selection",
        Some(Category::Layer) => "Layers",
        Some(Category::Arrange) => "Arrange",
        Some(Category::Style) => "Style",
        Some(Category::Text) => "Text",
        Some(Category::Layout) => "Layout",
        Some(Category::Clipboard) => "Clipboard",
        Some(Category::Component) => "Components",
        Some(Category::Library) => "Library",
        Some(Category::Vector) => "Vector editing",
        Some(Category::Comment) => "Comments",
        Some(Category::Export) => "Export",
        Some(Category::Prototype) => "Prototype",
        Some(Category::Handoff) => "Handoff",
        Some(Category::Page) => "Pages",
        Some(Category::History) => "History",
        Some(Category::View) => "View",
        Some(Category::Presence | Category::Read | Category::App) | None => "Application",
    }
}

impl Render for Reference {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let query = self.search.read(cx).text().trim().to_owned();
        let found: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || fuzzy_match(&query, &entry.label).is_some()
                    || entry.keys.contains(query.as_str())
            })
            .collect();
        let mut groups: Vec<(&str, Vec<&Entry>)> = Vec::new();
        for entry in &found {
            match groups.last_mut() {
                Some((name, entries)) if *name == entry.group => entries.push(entry),
                _ => groups.push((entry.group, vec![entry])),
            }
        }
        // Fill the columns in order, each about as tall as the others.
        let per_column = (found.len() + groups.len()).div_ceil(COLUMNS);
        let mut columns = vec![Vec::new()];
        let mut height = 0;
        for (name, entries) in groups {
            if height >= per_column && columns.len() < COLUMNS {
                columns.push(Vec::new());
                height = 0;
            }
            height += entries.len() + 1;
            if let Some(column) = columns.last_mut() {
                column.push((name, entries));
            }
        }

        let columns = columns.into_iter().map(|column| {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .children(column.into_iter().map(|(name, entries)| {
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .h(metrics::ROW_HEIGHT)
                                .type_style(TypeStyle::Label)
                                .text_color(colors.text_2)
                                .child(name),
                        )
                        .children(entries.into_iter().map(|entry| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(metrics::SPACE_3)
                                .h(metrics::ROW_HEIGHT)
                                .type_style(TypeStyle::Ui)
                                .text_color(colors.text)
                                .child(div().min_w_0().truncate().child(entry.label.clone()))
                                .child(
                                    div()
                                        .flex_none()
                                        .type_style(TypeStyle::Label)
                                        .text_color(colors.text_2)
                                        .child(entry.keys.clone()),
                                )
                        }))
                }))
        });
        let focused = self.search.focus_handle(cx).is_focused(window);
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(metrics::SPACE_3)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(metrics::CONTROL_HEIGHT_DIALOG)
                    .px(metrics::SPACE_2)
                    .rounded(radius::R2)
                    .bg(colors.surface_raised)
                    .border_1()
                    .border_color(colors.rule)
                    .when(focused, |this| this.focus_ring(theme))
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text)
                    .child(self.search.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(ScrollArea::new("shortcuts").child(if found.is_empty() {
                        div()
                            .type_style(TypeStyle::Body)
                            .text_color(colors.text_2)
                            .child("No shortcut matches")
                    } else {
                        div()
                            .flex()
                            .gap(metrics::SPACE_6)
                            .pr(metrics::SPACE_3)
                            .children(columns)
                    })),
            )
    }
}
