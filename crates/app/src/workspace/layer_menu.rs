//! The layer context menu, the same on a layer row and on a selection on
//! the canvas (DESIGN.md §8, *Asking about a selection*): the layer
//! commands, then a group that asks Claude about the selection. Both places
//! build it here, so the two cannot drift apart. Every item runs its
//! catalog command and is disabled as the catalog says.

use gpui::{App, Entity, Window};
use serde_json::json;

use crate::{commands, components::Menu, keymap::RunCommand, seams::CommandInfo};

/// The layer commands, in order; `None` divides groups.
const LAYER_COMMANDS: &[Option<&str>] = &[
    Some("layer.duplicate"),
    Some("layer.delete"),
    None,
    Some("clipboard.copy"),
    Some("clipboard.paste"),
    Some("clipboard.copy_properties"),
    Some("clipboard.paste_properties"),
    None,
    Some("layer.group"),
    Some("layer.ungroup"),
    Some("layer.frame"),
    Some("auto_layout.add"),
    None,
    Some("layer.set_visible"),
    Some("layer.set_locked"),
    None,
    Some("layer.bring_to_front"),
    Some("layer.bring_forward"),
    Some("layer.send_backward"),
    Some("layer.send_to_back"),
    None,
    Some("variation.keep"),
];

/// The quick actions after *Ask Claude about this*, by their `action`
/// argument.
const QUICK_ACTIONS: [&str; 4] = [
    "rename_layers",
    "tidy_layout",
    "make_responsive",
    "variations",
];

/// Builds the menu for your current selection from `catalog` (the
/// project's commands as they stand now), focused and ready to open.
/// Rename starts renaming the selected layer in place in the layer list, as
/// ⌘R does.
pub(super) fn build(catalog: Vec<CommandInfo>, window: &mut Window, cx: &mut App) -> Entity<Menu> {
    Menu::build(window, cx, move |menu| {
        let mut menu = menu
            .item("Rename", |window, cx| {
                window.dispatch_action(Box::new(RunCommand::new("layer.rename")), cx)
            })
            .shortcut("cmd-r");
        for entry in LAYER_COMMANDS {
            menu = match entry {
                Some(id) => with_command(menu, &catalog, id, json!({})),
                None => menu.separator(),
            };
        }
        menu = with_command(
            menu.separator(),
            &catalog,
            "thread.ask_about_selection",
            json!({}),
        );
        for action in QUICK_ACTIONS {
            menu = with_command(
                menu,
                &catalog,
                "thread.quick_action",
                json!({ "action": action }),
            );
        }
        menu
    })
}

/// `menu` with the catalog's entry for `id` and `arguments`, if listed.
fn with_command(
    menu: Menu,
    catalog: &[CommandInfo],
    id: &str,
    arguments: serde_json::Value,
) -> Menu {
    match commands::find(catalog, id, &arguments) {
        Some(command) => menu.command(command),
        None => menu,
    }
}
