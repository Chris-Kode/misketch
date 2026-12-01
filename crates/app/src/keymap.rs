//! Keyboard shortcuts: binds shortcuts written in a platform-neutral notation
//! to command ids, and formats them for display.
//!
//! Notation: modifiers joined by `-` before a key, several keystrokes separated
//! by spaces (`cmd-k`, `shift-a`, `]`, `cmd-shift-z`, `f6`). `cmd` is ⌘ on
//! macOS, the product's platform. On Linux, where the app only runs for
//! verification, `cmd` binds to Ctrl so scripted keystrokes can drive it.
//! `ctrl` always means the Control key.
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

/// Formats `keys` for display beside a command in macOS notation (`⌘K`,
/// `⇧⌘Z`, `⌥A`). Several keystrokes are separated by a space.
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
    // macOS order and glyphs, as DESIGN.md writes shortcuts (`⌘K`, `⇧⌘Z`).
    let glyphs = [("ctrl", "⌃"), ("alt", "⌥"), ("shift", "⇧"), ("cmd", "⌘")]
        .into_iter()
        .filter(|(name, _)| modifiers.contains(name))
        .map(|(_, glyph)| glyph);
    let key_name = match key {
        "enter" => "↩".to_string(),
        "escape" => "⎋".to_string(),
        "backspace" => "⌫".to_string(),
        "delete" => "⌦".to_string(),
        "tab" => "⇥".to_string(),
        "space" => "Space".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        other => other.to_uppercase(),
    };
    glyphs.collect::<String>() + &key_name
}
