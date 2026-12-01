//! Keyboard shortcuts: binds shortcuts written in a platform-neutral notation
//! to command ids, and formats them for display.
//!
//! Notation: modifiers joined by `-` before a key, several keystrokes separated
//! by spaces (`cmd-k`, `shift-a`, `]`, `cmd-shift-z`, `f6`). `cmd` is the
//! platform's primary modifier: ⌘ on macOS, Ctrl on Linux and Windows. `ctrl`
//! always means the Control key.
//!
//! A shortcut fires [`RunCommand`] with its command id, dispatched to the
//! focused view and its ancestors. Shortcuts that would type text (a
//! printable key alone or with Shift, such as `v` or `shift-a`) never fire
//! while a text input has focus, so typing is never mistaken for a tool
//! switch.

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, SharedString};

use crate::components::text_input;

/// Runs the command with this id. Bound to every shortcut in the keymap.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = misketch, no_json)]
pub struct RunCommand {
    /// The command id, such as `frame.create` or `view.toggle_panels`.
    pub id: SharedString,
}

/// The key context of the window's root view. Shortcuts apply inside it.
pub const ROOT_CONTEXT: &str = "Workspace";

/// One shortcut: a key sequence in neutral notation and the command it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// The keys, in the notation described in the module docs.
    pub keys: SharedString,
    /// The command id.
    pub command: SharedString,
}

impl Shortcut {
    /// A shortcut running `command` on `keys`.
    pub fn new(keys: impl Into<SharedString>, command: impl Into<SharedString>) -> Self {
        Self {
            keys: keys.into(),
            command: command.into(),
        }
    }
}

/// Installs `shortcuts` as the window's command bindings, replacing nothing
/// else. Shortcuts that do not parse are skipped and reported on stderr: one
/// bad entry from a registry should not cost the person every other shortcut.
pub fn bind(shortcuts: &[Shortcut], cx: &mut App) {
    let bindings: Vec<KeyBinding> = shortcuts
        .iter()
        .filter_map(|shortcut| match binding(shortcut, cx) {
            Ok(binding) => Some(binding),
            Err(error) => {
                eprintln!("misketch: skipped shortcut `{}`: {error}", shortcut.keys);
                None
            }
        })
        .collect();
    cx.bind_keys(bindings);
}

/// Formats `keys` for display beside a command: `⌘K` / `⇧A` on macOS,
/// `Ctrl+K` / `Shift+A` elsewhere. Several keystrokes are separated by a
/// space.
pub fn display(keys: &str) -> String {
    keys.split_whitespace()
        .map(display_keystroke)
        .collect::<Vec<_>>()
        .join(" ")
}

fn binding(shortcut: &Shortcut, cx: &App) -> anyhow::Result<KeyBinding> {
    let keys = platform_keys(&shortcut.keys);
    let context = if shortcut.keys.split_whitespace().all(is_single_key) {
        format!("{ROOT_CONTEXT} && !{}", text_input::KEY_CONTEXT)
    } else {
        ROOT_CONTEXT.to_string()
    };
    let predicate = KeyBindingContextPredicate::parse(&context)?;
    let action = RunCommand {
        id: shortcut.command.clone(),
    };
    Ok(KeyBinding::load(
        &keys,
        Box::new(action),
        Some(predicate.into()),
        false,
        None,
        cx,
    )?)
}

/// Rewrites the neutral `cmd` to GPUI's per-platform `secondary`.
fn platform_keys(keys: &str) -> String {
    keys.split_whitespace()
        .map(|keystroke| {
            keystroke
                .split('-')
                .map(|part| if part == "cmd" { "secondary" } else { part })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn modifiers_and_key(keystroke: &str) -> (Vec<&str>, &str) {
    // A trailing `-` is the minus key itself (`cmd--`).
    if let Some(prefix) = keystroke.strip_suffix("--") {
        return (prefix.split('-').collect(), "-");
    }
    let mut parts: Vec<&str> = keystroke.split('-').collect();
    let key = parts.pop().unwrap_or_default();
    (parts, key)
}

/// Whether typing this keystroke in a text field would insert text: a
/// printable key with at most Shift held.
fn is_single_key(keystroke: &str) -> bool {
    let (modifiers, key) = modifiers_and_key(keystroke);
    let printable = key.chars().count() == 1 || key == "space";
    printable && modifiers.iter().all(|modifier| *modifier == "shift")
}

fn display_keystroke(keystroke: &str) -> String {
    let (modifiers, key) = modifiers_and_key(keystroke);
    let mac = cfg!(target_os = "macos");
    // Platform conventions: ⌃⌥⇧⌘ on macOS, Ctrl+Alt+Shift elsewhere.
    let order = if mac {
        ["ctrl", "alt", "shift", "cmd"]
    } else {
        ["cmd", "ctrl", "alt", "shift"]
    };
    let mut ordered: Vec<&str> = Vec::new();
    for wanted in order {
        if modifiers.contains(&wanted) {
            ordered.push(wanted);
        }
    }
    let modifier_names = ordered.iter().map(|modifier| match (*modifier, mac) {
        ("ctrl", true) => "⌃",
        ("alt", true) => "⌥",
        ("shift", true) => "⇧",
        ("cmd", true) => "⌘",
        ("ctrl", false) | ("cmd", false) => "Ctrl",
        ("alt", false) => "Alt",
        (_, false) => "Shift",
        _ => "",
    });
    let key_name = match key {
        "enter" => if mac { "↩" } else { "Enter" }.to_string(),
        "escape" => "Esc".to_string(),
        "backspace" => if mac { "⌫" } else { "Backspace" }.to_string(),
        "delete" => if mac { "⌦" } else { "Del" }.to_string(),
        "tab" => "Tab".to_string(),
        "space" => "Space".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        other => other.to_uppercase(),
    };
    let mut parts: Vec<String> = modifier_names.map(str::to_string).collect();
    parts.push(key_name);
    parts.join(if mac { "" } else { "+" })
}
