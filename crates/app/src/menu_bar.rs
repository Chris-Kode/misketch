//! The macOS menu bar (File, Edit, View, Object, Text, Arrange, Window,
//! Help), built from the command catalog: each item is a command id (with
//! arguments for variants such as "Align left"); its label and enabled
//! state come from the catalog, so the menu bar, the command bar, the keymap
//! and the agent always agree. Ids missing from the
//! list are left out. Key equivalents are the bound shortcuts, which GPUI
//! shows beside matching `RunCommand` items.

use gpui::{App, Menu, MenuItem, OsAction, SystemMenuType};

use crate::{keymap::NO_ARGUMENTS, seams::CommandInfo};

enum Entry {
    /// A command with no arguments.
    Command(&'static str),
    /// A command with these JSON arguments ("Align left").
    Variant(&'static str, &'static str),
    /// A command the system also routes (text editing in fields).
    System(&'static str, OsAction),
    Separator,
    Submenu(&'static str, &'static [Entry]),
    Services,
}

use Entry::{Command, Separator, Submenu, System, Variant};

const APPEARANCE: &[Entry] = &[
    Variant("theme.set", r#"{"theme":"system"}"#),
    Variant("theme.set", r#"{"theme":"light"}"#),
    Variant("theme.set", r#"{"theme":"dark"}"#),
];

const ALIGN: &[Entry] = &[
    Variant("layer.align", r#"{"alignment":"left"}"#),
    Variant("layer.align", r#"{"alignment":"center"}"#),
    Variant("layer.align", r#"{"alignment":"right"}"#),
    Separator,
    Variant("layer.align", r#"{"alignment":"top"}"#),
    Variant("layer.align", r#"{"alignment":"middle"}"#),
    Variant("layer.align", r#"{"alignment":"bottom"}"#),
    Separator,
    Variant("layer.distribute", r#"{"axis":"horizontal"}"#),
    Variant("layer.distribute", r#"{"axis":"vertical"}"#),
    Command("layer.tidy_up"),
];

const BOOLEAN: &[Entry] = &[
    Variant("boolean.create", r#"{"operation":"union"}"#),
    Variant("boolean.create", r#"{"operation":"subtract"}"#),
    Variant("boolean.create", r#"{"operation":"intersect"}"#),
    Variant("boolean.create", r#"{"operation":"exclude"}"#),
];

const MENUS: &[(&str, &[Entry])] = &[
    (
        "misketch",
        &[
            Command("app.about"),
            Command("app.check_for_updates"),
            Separator,
            Command("app.preferences"),
            Separator,
            Entry::Services,
            Separator,
            Command("app.hide"),
            Command("app.hide_others"),
            Command("app.show_all"),
            Separator,
            Command("app.quit"),
        ],
    ),
    (
        "File",
        &[
            Command("project.new"),
            Command("project.open"),
            Command("project.sample"),
            Separator,
            Command("image.place"),
            Command("file.import"),
            Command("file.import_web"),
            Command("file.import_tokens"),
            Command("library.manage"),
            Command("project.brief"),
            Separator,
            Command("export.run"),
            Command("file.export_tokens"),
            Separator,
            Command("version.save_named"),
            Command("version.history"),
            Separator,
            Command("page.create"),
            Command("page.duplicate"),
            Command("page.delete"),
            Separator,
            Command("window.close"),
        ],
    ),
    (
        "Edit",
        &[
            System("history.undo", OsAction::Undo),
            System("history.redo", OsAction::Redo),
            Separator,
            System("clipboard.cut", OsAction::Cut),
            System("clipboard.copy", OsAction::Copy),
            System("clipboard.paste", OsAction::Paste),
            Command("clipboard.paste_in_place"),
            Variant("clipboard.copy_as", r#"{"format":"png"}"#),
            Variant("clipboard.copy_as", r#"{"format":"svg"}"#),
            Separator,
            Command("clipboard.copy_properties"),
            Command("clipboard.paste_properties"),
            Separator,
            Command("layer.duplicate"),
            Command("layer.delete"),
            Separator,
            System("selection.all", OsAction::SelectAll),
            Command("selection.invert"),
            Command("selection.clear"),
            Separator,
            Command("find.open"),
            Command("design.review"),
            Command("run.compare"),
            Command("command_bar.open"),
        ],
    ),
    (
        "View",
        &[
            Command("panels.toggle"),
            Command("panels.layers"),
            Command("panels.assets"),
            Command("panels.agent"),
            Separator,
            Variant("view.set_option", r#"{"option":"rulers"}"#),
            Variant("view.set_option", r#"{"option":"layout_grids"}"#),
            Variant("view.set_option", r#"{"option":"pixel_grid"}"#),
            Variant("view.set_option", r#"{"option":"outlines"}"#),
            Variant("view.set_option", r#"{"option":"resolved_comments"}"#),
            Separator,
            Command("prototype.present"),
            Separator,
            Command("view.zoom_in"),
            Command("view.zoom_out"),
            Command("view.zoom_to_100"),
            Command("view.zoom_to_fit"),
            Command("view.zoom_to_selection"),
            Separator,
            Submenu("Appearance", APPEARANCE),
            Separator,
            Command("view.full_screen"),
        ],
    ),
    (
        "Object",
        &[
            Command("layer.frame"),
            Command("layer.group"),
            Command("layer.ungroup"),
            Separator,
            Command("component.create"),
            Command("component.combine_variants"),
            Command("component.go_to_main"),
            Command("instance.reset_overrides"),
            Command("instance.detach"),
            Separator,
            Submenu("Boolean groups", BOOLEAN),
            Command("layer.flatten"),
            Command("stroke.outline"),
            Command("vector.convert"),
            Separator,
            Command("layer.set_mask"),
            Command("layer.set_clip"),
            Separator,
            Command("auto_layout.add"),
            Command("auto_layout.remove"),
            Separator,
            Command("layer.flip_horizontal"),
            Command("layer.flip_vertical"),
            Variant("layer.rotate", r#"{"degrees":90}"#),
            Variant("layer.rotate", r#"{"degrees":-90}"#),
            Variant("layer.rotate", r#"{"degrees":180}"#),
            Separator,
            Variant("layer.rename", "{}"),
            Command("layer.set_visible"),
            Command("layer.set_locked"),
            Separator,
            Command("selection.parent"),
            Command("selection.children"),
            Command("selection.next"),
            Command("selection.previous"),
        ],
    ),
    (
        "Text",
        &[
            Variant("text.toggle", r#"{"property":"bold"}"#),
            Variant("text.toggle", r#"{"property":"italic"}"#),
            Variant("text.toggle", r#"{"property":"underline"}"#),
            Variant("text.toggle", r#"{"property":"strikethrough"}"#),
            Separator,
            Variant("text.adjust_font_size", r#"{"delta":1}"#),
            Variant("text.adjust_font_size", r#"{"delta":-1}"#),
            Separator,
            Variant("text.set_align", r#"{"horizontal":"left"}"#),
            Variant("text.set_align", r#"{"horizontal":"center"}"#),
            Variant("text.set_align", r#"{"horizontal":"right"}"#),
            Variant("text.set_align", r#"{"horizontal":"justified"}"#),
            Separator,
            Variant(
                "text.set_auto_resize",
                r#"{"auto_resize":"width_and_height"}"#,
            ),
            Variant("text.set_auto_resize", r#"{"auto_resize":"height"}"#),
            Variant("text.set_auto_resize", r#"{"auto_resize":"fixed"}"#),
        ],
    ),
    (
        "Arrange",
        &[
            Command("layer.bring_to_front"),
            Command("layer.bring_forward"),
            Command("layer.send_backward"),
            Command("layer.send_to_back"),
            Separator,
            Submenu("Align", ALIGN),
        ],
    ),
    (
        "Window",
        &[
            Command("window.minimize"),
            Command("window.zoom"),
            Separator,
            Command("app.welcome"),
            Separator,
            Command("window.previous_tab"),
            Command("window.next_tab"),
            Command("window.move_tab_to_new_window"),
            Command("window.merge_all_windows"),
            Separator,
            Command("view.next_region"),
            Command("view.previous_region"),
            Separator,
            Command("thread.new"),
            Command("thread.next"),
            Command("thread.list"),
            Command("thread.ask_about_selection"),
            Command("thread.stop"),
            Command("agent.stop"),
            Command("mcp.settings"),
            Command("mcp.review"),
        ],
    ),
    (
        "Help",
        &[
            Command("help.docs"),
            Command("help.shortcuts"),
            Command("help.report"),
        ],
    ),
];

/// Replaces the menu bar with one built from `commands`. Call whenever the
/// command list changes (a project window opens with the editor's commands).
/// The menu bar exists on macOS only; elsewhere this does nothing.
pub fn install(commands: &[CommandInfo], cx: &mut App) {
    if cfg!(debug_assertions) {
        // A menu entry without a catalog entry would silently disappear.
        for (id, arguments) in MENUS
            .iter()
            .flat_map(|(_, entries)| missing(entries, commands))
        {
            eprintln!(
                "misketch: the menu names {id} {arguments}, which is not in the command catalog"
            );
        }
    }
    if !cfg!(target_os = "macos") {
        return;
    }
    let menus = MENUS
        .iter()
        .map(|(name, entries)| Menu::new(*name).items(items(entries, commands)))
        .collect::<Vec<_>>();
    cx.set_menus(menus);
}

fn items(entries: &[Entry], commands: &[CommandInfo]) -> Vec<MenuItem> {
    let mut built: Vec<MenuItem> = Vec::new();
    for entry in entries {
        let item = match entry {
            Command(id) => command_item(id, NO_ARGUMENTS, None, commands),
            Variant(id, arguments) => command_item(id, arguments, None, commands),
            System(id, os_action) => command_item(id, NO_ARGUMENTS, Some(*os_action), commands),
            Separator => Some(MenuItem::separator()),
            Submenu(name, entries) => {
                let children = items(entries, commands);
                (!children.is_empty()).then(|| MenuItem::submenu(Menu::new(*name).items(children)))
            }
            Entry::Services => Some(MenuItem::os_submenu("Services", SystemMenuType::Services)),
        };
        built.extend(item);
    }
    // Commands missing from the list can leave doubled or dangling separators.
    let mut tidy: Vec<MenuItem> = Vec::new();
    for item in built {
        let separator = matches!(item, MenuItem::Separator);
        let after_separator = matches!(tidy.last(), None | Some(MenuItem::Separator));
        if !(separator && after_separator) {
            tidy.push(item);
        }
    }
    if matches!(tidy.last(), Some(MenuItem::Separator)) {
        tidy.pop();
    }
    tidy
}

fn command_item(
    id: &str,
    arguments: &str,
    os_action: Option<OsAction>,
    commands: &[CommandInfo],
) -> Option<MenuItem> {
    let command = commands
        .iter()
        .find(|command| command.id == id && command.arguments == arguments)?;
    let item = match os_action {
        Some(os_action) => MenuItem::os_action(command.label.clone(), command.action(), os_action),
        None => MenuItem::action(command.label.clone(), command.action()),
    };
    Some(item.disabled(!command.enabled))
}

/// The command entries of `entries` (and their submenus) that `commands`
/// does not list.
fn missing(entries: &[Entry], commands: &[CommandInfo]) -> Vec<(&'static str, &'static str)> {
    entries
        .iter()
        .flat_map(|entry| match entry {
            Command(id) | System(id, _) => vec![(*id, NO_ARGUMENTS)],
            Variant(id, arguments) => vec![(*id, *arguments)],
            Submenu(_, entries) => missing(entries, commands),
            _ => Vec::new(),
        })
        .filter(|(id, arguments)| {
            !commands
                .iter()
                .any(|command| command.id == *id && command.arguments == *arguments)
        })
        .collect()
}
