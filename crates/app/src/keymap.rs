//! Keyboard shortcuts: binds shortcuts written in a platform-neutral notation
//! to command ids, and formats them for display.
//!
//! Notation: modifiers joined by `-` before a key, several keystrokes separated
//! by spaces (`cmd-k`, `shift-a`, `]`, `cmd-shift-z`, `f6`). `cmd` is ⌘ on
//! macOS, the product's platform. On Linux, where the app only runs for
//! verification, `cmd` binds to Ctrl so scripted keystrokes can drive it.
//! `ctrl` always means the Control key.
//!
//! A shortcut fires [`RunCommand`] with its command id and JSON arguments,
//! dispatched to the focused view and its ancestors. Shortcuts without ⌘, ⌃
//! or ⌥ (`v`, `shift-a`, `delete`, arrows, `tab`) never fire while a text
//! input has focus, so typing is never mistaken for a command; function keys
//! (`f6`) always fire. Tab and Shift-Tab also leave panels alone (their
//! controls take focus in turn, inside a [`PANEL_CONTEXT`]).

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, SharedString};

use crate::components::text_input;

/// Runs a command. Bound to every shortcut in the keymap and to every menu
/// item, so the same id and arguments reach the same handler.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = misketch, no_json)]
pub struct RunCommand {
    /// The command id, such as `layer.group` or `window.close`.
    pub id: SharedString,
    /// The arguments as a JSON object (`{}` for none).
    pub arguments: SharedString,
}

impl RunCommand {
    /// Runs `id` with no arguments.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            arguments: NO_ARGUMENTS.into(),
        }
    }

    /// Runs `id` with `arguments`, a JSON object.
    pub fn with_arguments(id: impl Into<SharedString>, arguments: serde_json::Value) -> Self {
        Self {
            id: id.into(),
            arguments: arguments.to_string().into(),
        }
    }

    /// The arguments parsed as JSON; malformed text reads as no arguments.
    pub fn arguments(&self) -> serde_json::Value {
        serde_json::from_str(&self.arguments).unwrap_or_else(|_| serde_json::json!({}))
    }
}

/// The JSON text of "no arguments".
pub const NO_ARGUMENTS: &str = "{}";

/// The key context of the window's root view. Shortcuts apply inside it.
pub const ROOT_CONTEXT: &str = "Workspace";

/// The key context of the side panels, where Tab moves between controls.
pub const PANEL_CONTEXT: &str = "Panel";

/// One shortcut: keys in neutral notation and the command they run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    /// The keys, in the notation described in the module docs.
    pub keys: SharedString,
    /// What the keys run.
    pub command: RunCommand,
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

fn binding(shortcut: &Shortcut, cx: &App) -> gpui::Result<KeyBinding> {
    let keys = platform_keys(&shortcut.keys);
    let keystrokes: Vec<&str> = shortcut.keys.split_whitespace().collect();
    let mut context = ROOT_CONTEXT.to_string();
    if keystrokes.iter().all(|keystroke| types_or_edits(keystroke)) {
        context.push_str(&format!(" && !{}", text_input::KEY_CONTEXT));
    }
    if keystrokes.iter().any(|keystroke| moves_focus(keystroke)) {
        context.push_str(&format!(" && !{PANEL_CONTEXT}"));
    }
    let predicate = KeyBindingContextPredicate::parse(&context)?;
    Ok(KeyBinding::load(
        &keys,
        Box::new(shortcut.command.clone()),
        Some(predicate.into()),
        false,
        None,
        cx,
    )?)
}

/// Rewrites one shortcut into the keystrokes GPUI reports: the neutral `cmd`
/// becomes the per-platform `secondary`, the registry's `minus` the key
/// itself, and Shift with a digit or symbol the character it types.
fn platform_keys(keys: &str) -> String {
    keys.split_whitespace()
        .map(platform_keystroke)
        .collect::<Vec<_>>()
        .join(" ")
}

fn platform_keystroke(keystroke: &str) -> String {
    let (modifiers, key) = modifiers_and_key(keystroke);
    let key = if key == "minus" { "-" } else { key };
    // GPUI names a shifted digit or symbol by what it types, without Shift
    // (`shift-1` arrives as `!`), so the binding has to say the same.
    let typed_with_shift = modifiers
        .contains(&"shift")
        .then(|| typed_with_shift(key))
        .flatten();
    let mut parts: Vec<&str> = modifiers
        .into_iter()
        .filter(|modifier| typed_with_shift.is_none() || *modifier != "shift")
        .map(|modifier| match modifier {
            "cmd" => "secondary",
            // Elsewhere ⌘ becomes Ctrl, so the Mac's own Ctrl shortcuts
            // move to Super instead of colliding.
            "ctrl" if !cfg!(target_os = "macos") => "super",
            other => other,
        })
        .collect();
    parts.push(typed_with_shift.unwrap_or(key));
    parts.join("-")
}

/// The character Shift types with a digit or symbol key on the US layout,
/// or `None` for letters and named keys, which keep their Shift.
fn typed_with_shift(key: &str) -> Option<&'static str> {
    const SHIFTED: [(&str, &str); 21] = [
        ("1", "!"),
        ("2", "@"),
        ("3", "#"),
        ("4", "$"),
        ("5", "%"),
        ("6", "^"),
        ("7", "&"),
        ("8", "*"),
        ("9", "("),
        ("0", ")"),
        ("-", "_"),
        ("=", "+"),
        ("[", "{"),
        ("]", "}"),
        ("\\", "|"),
        (";", ":"),
        ("'", "\""),
        (",", "<"),
        (".", ">"),
        ("/", "?"),
        ("`", "~"),
    ];
    SHIFTED
        .iter()
        .find(|(plain, _)| *plain == key)
        .map(|(_, shifted)| *shifted)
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

/// Whether a text field would use this keystroke itself: anything with at
/// most Shift held, except function keys.
fn types_or_edits(keystroke: &str) -> bool {
    let (modifiers, key) = modifiers_and_key(keystroke);
    let function_key = key.len() > 1 && key.starts_with('f') && key[1..].parse::<u8>().is_ok();
    !function_key && modifiers.iter().all(|modifier| *modifier == "shift")
}

/// Whether the keystroke is Tab or Shift-Tab, which move focus in panels.
fn moves_focus(keystroke: &str) -> bool {
    matches!(keystroke, "tab" | "shift-tab")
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
        "minus" => "-".to_string(),
        other => other.to_uppercase(),
    };
    glyphs.collect::<String>() + &key_name
}
