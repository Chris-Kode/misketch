//! The macOS menu bar (File, Edit, View, Object, Text, Arrange, Window,
//! Help), built from the command seam: each item is a command id; its label
//! and enabled state come from the command list, so the menu bar, the
//! command bar, the keymap and the agent always agree. Ids missing from the
//! list are left out. Key equivalents are the bound shortcuts, which GPUI
//! shows beside matching `RunCommand` items.

use gpui::{App, Menu, MenuItem, OsAction, SystemMenuType};

use crate::{keymap::RunCommand, seams::CommandInfo};

enum Entry {
    Command(&'static str),
    /// A command the system also routes (text editing in fields).
    System(&'static str, OsAction),
    Separator,
    Submenu(&'static str, &'static [Entry]),
    Services,
}

use Entry::{Command, Separator, Submenu, System};

const APPEARANCE: &[Entry] = &[
    Command("view.theme_system"),
    Command("view.theme_light"),
    Command("view.theme_dark"),
];

const MENUS: &[(&str, &[Entry])] = &[
    (
        "misketch",
        &[
            Command("app.about"),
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
            Command("file.new_project"),
            Command("file.open_project"),
            Separator,
            Command("page.create"),
            Separator,
            Command("export.selection"),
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
            System("edit.cut", OsAction::Cut),
            System("edit.copy", OsAction::Copy),
            System("edit.paste", OsAction::Paste),
            Command("layer.duplicate"),
            Command("layer.delete"),
            Separator,
            System("selection.all", OsAction::SelectAll),
            Separator,
            Command("view.command_bar"),
        ],
    ),
    (
        "View",
        &[
            Command("view.toggle_panels"),
            Separator,
            Command("view.zoom_in"),
            Command("view.zoom_out"),
            Command("view.zoom_reset"),
            Command("view.zoom_fit"),
            Command("view.zoom_selection"),
            Separator,
            Submenu("Appearance", APPEARANCE),
            Separator,
            Command("view.full_screen"),
        ],
    ),
    (
        "Object",
        &[
            Command("frame.create"),
            Command("layer.group"),
            Command("layer.ungroup"),
            Separator,
            Command("layout.add_auto_layout"),
            Separator,
            Command("layer.rename"),
            Command("layer.hide"),
            Command("layer.lock"),
        ],
    ),
    (
        "Text",
        &[
            Command("text.bold"),
            Command("text.italic"),
            Command("text.underline"),
            Separator,
            Command("text.align_left"),
            Command("text.align_center"),
            Command("text.align_right"),
        ],
    ),
    (
        "Arrange",
        &[
            Command("arrange.bring_to_front"),
            Command("arrange.bring_forward"),
            Command("arrange.send_backward"),
            Command("arrange.send_to_back"),
            Separator,
            Command("align.left"),
            Command("align.center_horizontal"),
            Command("align.right"),
            Command("align.top"),
            Command("align.center_vertical"),
            Command("align.bottom"),
            Separator,
            Command("distribute.horizontal"),
            Command("distribute.vertical"),
        ],
    ),
    (
        "Window",
        &[
            Command("window.minimize"),
            Command("window.zoom"),
            Separator,
            Command("view.next_region"),
            Command("view.previous_region"),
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
            Command(id) => command_item(id, None, commands),
            System(id, os_action) => command_item(id, Some(*os_action), commands),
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
    os_action: Option<OsAction>,
    commands: &[CommandInfo],
) -> Option<MenuItem> {
    let command = commands.iter().find(|command| command.id == id)?;
    let action = RunCommand {
        id: command.id.clone(),
    };
    let item = match os_action {
        Some(os_action) => MenuItem::os_action(command.label.clone(), action, os_action),
        None => MenuItem::action(command.label.clone(), action),
    };
    Some(item.disabled(!command.enabled))
}
