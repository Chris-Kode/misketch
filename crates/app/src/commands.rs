//! The command catalog: every command the person can reach, from the
//! editor's registry (DESIGN.md §2: one command set) plus the few that only
//! the shell can do (window chrome, regions, tools, help). The command bar,
//! the keymap, the menu bar and context menus are all generated from it, and
//! every entry runs through the same `RunCommand` action.
//!
//! App-wide shell commands run here, from a global action handler, so they
//! work from any window or with none open.

use std::path::PathBuf;

use gpui::{App, PathPromptOptions, SharedString, Window};
use misketch_editor::{Category, CommandKind, Editor};
use serde_json::Value;

use crate::{
    keymap::{self, NO_ARGUMENTS, RunCommand, Shortcut},
    seams::CommandInfo,
    toolbar::Tool,
};

/// Commands only the shell can do: id, label, JSON arguments, shortcut.
const SHELL: &[(&str, &str, &str, Option<&str>)] = &[
    ("app.about", "About misketch", NO_ARGUMENTS, None),
    ("app.welcome", "Welcome", NO_ARGUMENTS, None),
    ("app.preferences", "Settings…", NO_ARGUMENTS, Some("cmd-,")),
    ("app.hide", "Hide misketch", NO_ARGUMENTS, Some("cmd-h")),
    (
        "app.hide_others",
        "Hide others",
        NO_ARGUMENTS,
        Some("cmd-alt-h"),
    ),
    ("app.show_all", "Show all", NO_ARGUMENTS, None),
    // The paint bucket of vector edit mode; the canvas takes it.
    (
        "tool.paint_bucket",
        "Paint bucket tool",
        NO_ARGUMENTS,
        Some("b"),
    ),
    ("window.close", "Close window", NO_ARGUMENTS, Some("cmd-w")),
    ("window.minimize", "Minimize", NO_ARGUMENTS, Some("cmd-m")),
    (
        "window.next_tab",
        "Show next tab",
        NO_ARGUMENTS,
        Some("ctrl-tab"),
    ),
    (
        "window.previous_tab",
        "Show previous tab",
        NO_ARGUMENTS,
        Some("ctrl-shift-tab"),
    ),
    (
        "window.move_tab_to_new_window",
        "Move tab to new window",
        NO_ARGUMENTS,
        None,
    ),
    (
        "window.merge_all_windows",
        "Merge all windows",
        NO_ARGUMENTS,
        None,
    ),
    ("window.zoom", "Zoom window", NO_ARGUMENTS, None),
    (
        "view.full_screen",
        "Enter or exit full screen",
        NO_ARGUMENTS,
        Some("cmd-ctrl-f"),
    ),
    (
        "view.next_region",
        "Focus next region",
        NO_ARGUMENTS,
        Some("f6"),
    ),
    (
        "view.previous_region",
        "Focus previous region",
        NO_ARGUMENTS,
        Some("shift-f6"),
    ),
    ("file.import", "Import…", NO_ARGUMENTS, None),
    ("file.import_web", "Import web page…", NO_ARGUMENTS, None),
    ("file.import_tokens", "Import tokens…", NO_ARGUMENTS, None),
    ("file.export_tokens", "Export tokens…", NO_ARGUMENTS, None),
    ("project.sample", "New sample project…", NO_ARGUMENTS, None),
    ("library.manage", "Libraries…", NO_ARGUMENTS, None),
    ("version.save_named", "Save version…", NO_ARGUMENTS, None),
    ("version.history", "Version history…", NO_ARGUMENTS, None),
    ("find.open", "Find…", NO_ARGUMENTS, Some("cmd-f")),
    ("design.review", "Check design…", NO_ARGUMENTS, None),
    ("project.brief", "Project brief…", NO_ARGUMENTS, None),
    (
        "run.compare",
        "Compare without the last run",
        NO_ARGUMENTS,
        None,
    ),
    (
        "prototype.present",
        "Present",
        NO_ARGUMENTS,
        Some("cmd-alt-enter"),
    ),
    ("panels.layers", "Show layers", NO_ARGUMENTS, Some("alt-1")),
    ("panels.assets", "Show assets", NO_ARGUMENTS, Some("alt-2")),
    ("panels.agent", "Show Agent", NO_ARGUMENTS, None),
    ("thread.new", "New thread", NO_ARGUMENTS, Some("cmd-alt-n")),
    (
        "thread.next",
        "Show next thread",
        NO_ARGUMENTS,
        Some("cmd-shift-j"),
    ),
    ("thread.list", "Show threads", NO_ARGUMENTS, None),
    ("thread.stop", "Stop thread", NO_ARGUMENTS, Some("cmd-.")),
    ("thread.rename", "Rename thread", NO_ARGUMENTS, None),
    ("thread.delete", "Delete thread…", NO_ARGUMENTS, None),
    ("thread.retry", "Retry", NO_ARGUMENTS, None),
    ("thread.dismiss", "Dismiss question", NO_ARGUMENTS, None),
    (
        "thread.cancel_queued",
        "Cancel queued message",
        NO_ARGUMENTS,
        None,
    ),
    (
        "thread.ask_about_selection",
        "Ask Claude about this",
        NO_ARGUMENTS,
        Some("cmd-j"),
    ),
    (
        "thread.quick_action",
        "Ask Claude to rename layers",
        r#"{"action":"rename_layers"}"#,
        None,
    ),
    (
        "thread.quick_action",
        "Ask Claude to tidy the layout",
        r#"{"action":"tidy_layout"}"#,
        None,
    ),
    (
        "thread.quick_action",
        "Ask Claude to make it responsive",
        r#"{"action":"make_responsive"}"#,
        None,
    ),
    (
        "thread.quick_action",
        "Ask Claude for 3 variations",
        r#"{"action":"variations"}"#,
        None,
    ),
    (
        "thread.example",
        "Try: Design a mobile sign-in screen",
        r#"{"example":"sign_in"}"#,
        None,
    ),
    (
        "thread.example",
        "Try: Design a three-plan pricing section",
        r#"{"example":"pricing"}"#,
        None,
    ),
    (
        "thread.example",
        "Try: Check this page and fix problems",
        r#"{"example":"check"}"#,
        None,
    ),
    // Escape twice is watched for by the agent itself (DESIGN.md §7.5); the
    // shortcut is shown, never bound.
    (
        "agent.stop",
        "Stop all threads",
        NO_ARGUMENTS,
        Some(DOUBLE_ESCAPE),
    ),
    ("mcp.settings", "MCP servers…", NO_ARGUMENTS, None),
    ("mcp.review", "Review project commands…", NO_ARGUMENTS, None),
    (
        "theme.set",
        "Use system appearance",
        r#"{"theme":"system"}"#,
        None,
    ),
    (
        "theme.set",
        "Use light appearance",
        r#"{"theme":"light"}"#,
        None,
    ),
    (
        "theme.set",
        "Use dark appearance",
        r#"{"theme":"dark"}"#,
        None,
    ),
    ("help.shortcuts", "Keyboard shortcuts", NO_ARGUMENTS, None),
    ("help.docs", "misketch help", NO_ARGUMENTS, None),
    ("help.report", "Report an issue", NO_ARGUMENTS, None),
];

/// `agent.stop`'s shortcut: shown beside the command, but not bound,
/// because the agent watches for it.
const DOUBLE_ESCAPE: &str = "escape escape";

/// The quick actions about a selection (*Ask Claude to …*): each one's name
/// and its arguments for `thread.quick_action`, as JSON.
pub fn quick_actions() -> impl Iterator<Item = (&'static str, &'static str)> {
    SHELL
        .iter()
        .filter(|(id, ..)| *id == "thread.quick_action")
        .map(|(_, label, arguments, _)| (*label, *arguments))
}

/// The example requests an empty Agent view offers: each one's words and its
/// arguments for `thread.example`, as JSON.
pub fn example_requests() -> impl Iterator<Item = (&'static str, &'static str)> {
    SHELL
        .iter()
        .filter(|(id, ..)| *id == "thread.example")
        .map(|(_, label, arguments, _)| (label.trim_start_matches("Try: "), *arguments))
}

/// Shell commands that act on the selection, disabled without one.
const NEED_SELECTION: &[&str] = &["thread.ask_about_selection", "thread.quick_action"];

/// Shell commands that start a run, disabled while Claude Code cannot run.
const START_A_RUN: &[&str] = &["thread.quick_action", "thread.retry"];

/// Registry commands that need a pointer or a target, not a menu entry.
// prototype.play is listed as the shell's "Present", which opens a window.
const NOT_LISTED: &[&str] = &[
    "layer.nudge",
    "layer.move_into",
    "view.follow",
    "prototype.play",
];

/// Variants with their own name, listed whether or not a shortcut supplies
/// their arguments: `(id, arguments, label)`.
const NAMED_VARIANTS: &[(&str, &str, &str)] = &[
    ("clipboard.copy_as", r#"{"format":"png"}"#, "Copy as PNG"),
    ("clipboard.copy_as", r#"{"format":"svg"}"#, "Copy as SVG"),
    // ⌘R without a name renames in place in the layer list.
    ("layer.rename", NO_ARGUMENTS, "Rename layer"),
    ("layer.rotate", r#"{"degrees":90}"#, "Rotate 90° left"),
    ("layer.rotate", r#"{"degrees":-90}"#, "Rotate 90° right"),
    ("layer.rotate", r#"{"degrees":180}"#, "Rotate 180°"),
    (
        "layer.distribute",
        r#"{"axis":"horizontal"}"#,
        "Distribute horizontal spacing",
    ),
    (
        "layer.distribute",
        r#"{"axis":"vertical"}"#,
        "Distribute vertical spacing",
    ),
    (
        "boolean.create",
        r#"{"operation":"union"}"#,
        "Union selection",
    ),
    (
        "boolean.create",
        r#"{"operation":"subtract"}"#,
        "Subtract selection",
    ),
    (
        "boolean.create",
        r#"{"operation":"intersect"}"#,
        "Intersect selection",
    ),
    (
        "boolean.create",
        r#"{"operation":"exclude"}"#,
        "Exclude selection",
    ),
    ("text.toggle", r#"{"property":"bold"}"#, "Bold"),
    ("text.toggle", r#"{"property":"italic"}"#, "Italic"),
    ("text.toggle", r#"{"property":"underline"}"#, "Underline"),
    (
        "text.toggle",
        r#"{"property":"strikethrough"}"#,
        "Strikethrough",
    ),
    (
        "text.adjust_font_size",
        r#"{"delta":1}"#,
        "Increase font size",
    ),
    (
        "text.adjust_font_size",
        r#"{"delta":-1}"#,
        "Decrease font size",
    ),
    (
        "text.set_align",
        r#"{"horizontal":"left"}"#,
        "Align text left",
    ),
    (
        "text.set_align",
        r#"{"horizontal":"center"}"#,
        "Align text center",
    ),
    (
        "text.set_align",
        r#"{"horizontal":"right"}"#,
        "Align text right",
    ),
    (
        "text.set_align",
        r#"{"horizontal":"justified"}"#,
        "Justify text",
    ),
    (
        "text.set_auto_resize",
        r#"{"auto_resize":"width_and_height"}"#,
        "Auto width",
    ),
    (
        "text.set_auto_resize",
        r#"{"auto_resize":"height"}"#,
        "Auto height",
    ),
    (
        "text.set_auto_resize",
        r#"{"auto_resize":"fixed"}"#,
        "Fixed size",
    ),
    ("opacity.set", r#"{"opacity":0.1}"#, "Opacity 10%"),
    ("opacity.set", r#"{"opacity":0.2}"#, "Opacity 20%"),
    ("opacity.set", r#"{"opacity":0.3}"#, "Opacity 30%"),
    ("opacity.set", r#"{"opacity":0.4}"#, "Opacity 40%"),
    ("opacity.set", r#"{"opacity":0.5}"#, "Opacity 50%"),
    ("opacity.set", r#"{"opacity":0.6}"#, "Opacity 60%"),
    ("opacity.set", r#"{"opacity":0.7}"#, "Opacity 70%"),
    ("opacity.set", r#"{"opacity":0.8}"#, "Opacity 80%"),
    ("opacity.set", r#"{"opacity":0.9}"#, "Opacity 90%"),
    ("opacity.set", r#"{"opacity":1}"#, "Opacity 100%"),
    ("view.set_option", r#"{"option":"rulers"}"#, "Rulers"),
    (
        "view.set_option",
        r#"{"option":"layout_grids"}"#,
        "Layout grids",
    ),
    (
        "view.set_option",
        r#"{"option":"pixel_grid"}"#,
        "Pixel grid",
    ),
    ("view.set_option", r#"{"option":"outlines"}"#, "Outlines"),
    (
        "view.set_option",
        r#"{"option":"resolved_comments"}"#,
        "Resolved comments",
    ),
];

/// The entry of `catalog` that runs `id` with `arguments`, if listed.
pub fn find<'a>(
    catalog: &'a [CommandInfo],
    id: &str,
    arguments: &serde_json::Value,
) -> Option<&'a CommandInfo> {
    catalog.iter().find(|command| {
        command.id == id
            && serde_json::from_str::<serde_json::Value>(&command.arguments)
                .ok()
                .as_ref()
                == Some(arguments)
    })
}

/// Every command for the person, in a stable order: the editor's registry
/// first, then the shell's. Commands that need arguments appear once per
/// default shortcut that supplies them ("Align left", "Align right"), and
/// queries and presence commands (for the agent) are left out. Whether a
/// shell command can run follows your selection in `editor` and whether
/// Claude Code can run.
pub fn catalog(editor: &Editor, cx: &App) -> Vec<CommandInfo> {
    let you = editor.you();
    let mut entries = Vec::new();
    for command in editor.commands() {
        if command.kind == CommandKind::Query
            || command.category == Category::Presence
            || NOT_LISTED.contains(&command.id)
        {
            continue;
        }
        let enabled = editor.is_enabled(you, command.id);
        if !has_required_arguments(&command.arguments) {
            // Prefer the shortcut with modifiers (`cmd-=` over `=`).
            let shortcut = command
                .shortcuts
                .iter()
                .filter(|shortcut| shortcut.arguments == NO_ARGUMENTS)
                .max_by_key(|shortcut| shortcut.keys.matches('-').count())
                .map(|shortcut| SharedString::from(shortcut.keys));
            entries.push(CommandInfo {
                id: command.id.into(),
                label: command.label.into(),
                arguments: NO_ARGUMENTS.into(),
                shortcut,
                enabled,
            });
        }
        let named = NAMED_VARIANTS.iter().filter(|(id, ..)| *id == command.id);
        for shortcut in command
            .shortcuts
            .iter()
            .filter(|shortcut| shortcut.arguments != NO_ARGUMENTS)
            .filter(|shortcut| {
                !named
                    .clone()
                    .any(|(_, arguments, _)| *arguments == shortcut.arguments)
            })
        {
            entries.push(CommandInfo {
                id: command.id.into(),
                label: variant_label(command.label, shortcut.arguments).into(),
                arguments: shortcut.arguments.into(),
                shortcut: Some(shortcut.keys.into()),
                enabled,
            });
        }
        for (_, arguments, label) in named {
            let shortcut = command
                .shortcuts
                .iter()
                .find(|shortcut| shortcut.arguments == *arguments)
                .map(|shortcut| SharedString::from(shortcut.keys));
            entries.push(CommandInfo {
                id: command.id.into(),
                label: view_aid_label(editor, arguments).unwrap_or_else(|| (*label).into()),
                arguments: (*arguments).into(),
                shortcut,
                enabled,
            });
        }
    }
    entries.extend(page_entries(editor));
    let has_selection = editor
        .actor(you)
        .is_some_and(|actor| !actor.selection.is_empty());
    let claude_can_run = crate::agent::claude_problem(cx).is_none();
    entries.extend(shell_commands().map(|mut command| {
        let id = command.id.as_ref();
        command.enabled = (has_selection || !NEED_SELECTION.contains(&id))
            && (claude_can_run || !START_A_RUN.contains(&id));
        command
    }));
    entries
}

/// "Show rulers" or "Hide rulers" for a `view.set_option` toggle, from your
/// current view; `None` for other arguments.
fn view_aid_label(editor: &Editor, arguments: &str) -> Option<SharedString> {
    let option = serde_json::from_str::<Value>(arguments).ok()?["option"]
        .as_str()?
        .to_string();
    let view = editor.actor(editor.you())?.view;
    let (shown, noun) = match option.as_str() {
        "rulers" => (view.rulers, "rulers"),
        "layout_grids" => (view.layout_grids, "layout grids"),
        "pixel_grid" => (view.pixel_grid, "pixel grid"),
        "outlines" => (view.outlines, "outlines"),
        "resolved_comments" => (view.resolved_comments, "resolved comments"),
        _ => return None,
    };
    Some(format!("{} {noun}", if shown { "Hide" } else { "Show" }).into())
}

/// "Go to page" for each page other than yours, so the command bar reaches
/// every page by name.
fn page_entries(editor: &Editor) -> impl Iterator<Item = CommandInfo> + '_ {
    let document = editor.document();
    let current = editor.actor(editor.you()).map(|you| you.page);
    document
        .canvas_pages()
        .into_iter()
        .filter(move |page| Some(*page) != current)
        .filter_map(move |page| {
            let name = &document.node(page)?.name;
            Some(CommandInfo {
                id: "page.switch".into(),
                label: format!("Go to page: {name}").into(),
                arguments: serde_json::json!({ "page": page }).to_string().into(),
                shortcut: None,
                enabled: true,
            })
        })
}

/// The catalog as it stands with no project open (the start screen, the
/// gallery, the menu bar before a project window opens).
pub fn blank_catalog(cx: &App) -> Vec<CommandInfo> {
    catalog(&blank_editor(), cx)
}

fn blank_editor() -> Editor {
    Editor::new(Default::default(), Default::default())
}

/// The shell's own commands and the tools, as catalog entries.
pub fn shell_commands() -> impl Iterator<Item = CommandInfo> {
    SHELL
        .iter()
        .map(|(id, label, arguments, shortcut)| CommandInfo {
            id: (*id).into(),
            label: (*label).into(),
            arguments: (*arguments).into(),
            shortcut: shortcut.map(SharedString::from),
            enabled: true,
        })
        .chain(Tool::ALL.into_iter().map(|tool| CommandInfo {
            id: tool.command(),
            label: format!("{} tool", tool.name()).into(),
            arguments: NO_ARGUMENTS.into(),
            shortcut: tool.shortcut().map(SharedString::from),
            enabled: true,
        }))
}

/// Every default key binding: each registry shortcut with its arguments,
/// then the shell's.
pub fn shortcuts(editor: &Editor) -> Vec<Shortcut> {
    let registry = editor.commands().iter().flat_map(|command| {
        command.shortcuts.iter().map(|shortcut| Shortcut {
            keys: shortcut.keys.into(),
            command: RunCommand {
                id: command.id.into(),
                arguments: shortcut.arguments.into(),
            },
        })
    });
    let shell: Vec<Shortcut> = shell_commands()
        .filter_map(|command| {
            Some(Shortcut {
                keys: command
                    .shortcut
                    .clone()
                    .filter(|keys| keys != DOUBLE_ESCAPE)?,
                command: command.action(),
            })
        })
        .collect();
    // The shell's keys win: `C` picks the comment tool, which then places
    // the comment, rather than running comment.create with no text.
    registry
        .filter(|shortcut| !shell.iter().any(|own| own.keys == shortcut.keys))
        .chain(shell.iter().cloned())
        .collect()
}

fn has_required_arguments(schema: &Value) -> bool {
    schema
        .get("required")
        .and_then(Value::as_array)
        .is_some_and(|required| !required.is_empty())
}

/// "Align" with `{"alignment":"left"}` reads "Align left".
fn variant_label(label: &str, arguments: &str) -> String {
    let values: Vec<String> = serde_json::from_str::<serde_json::Map<String, Value>>(arguments)
        .unwrap_or_default()
        .values()
        .map(|value| match value {
            Value::String(text) => text.replace('_', " "),
            other => other.to_string(),
        })
        .collect();
    if values.is_empty() {
        label.to_string()
    } else {
        format!("{label} {}", values.join(" "))
    }
}

/// Binds every default shortcut (the registry's and the shell's; they are
/// the same for every project), installs the menu bar, and the global
/// handler for app-wide commands (they work with no project open). Call
/// once at startup.
pub fn init(cx: &mut App) {
    let editor = blank_editor();
    keymap::bind(&shortcuts(&editor), cx);
    crate::menu_bar::install(&catalog(&editor, cx), cx);
    cx.on_action(|action: &RunCommand, cx| run_app_command(&action.id, cx));
}

/// Whether `id` is an app-wide command (window views let it propagate).
/// Preferences and About open in the current window, so they are not.
pub fn is_app_command(id: &str) -> bool {
    matches!(
        id,
        "app.quit"
            | "app.welcome"
            | "app.hide"
            | "app.hide_others"
            | "app.show_all"
            | "project.sample"
    )
}

/// Runs a window command on `window`: close, minimize, zoom, full screen.
/// Returns whether `id` was one.
pub fn run_window_command(id: &str, window: &mut Window, cx: &mut App) -> bool {
    match id {
        // Project windows hold their projects as tabs (the app's own);
        // elsewhere these close the window or do nothing.
        "window.close" => crate::workspace::close_tab(window, cx),
        "window.next_tab" => crate::workspace::select_next_tab(window, cx),
        "window.previous_tab" => crate::workspace::select_previous_tab(window, cx),
        "window.move_tab_to_new_window" => crate::workspace::move_tab_to_new_window(window, cx),
        "window.merge_all_windows" => crate::workspace::merge_all_windows(window, cx),
        "window.minimize" => window.minimize_window(),
        "window.zoom" => window.zoom_window(),
        "view.full_screen" => window.toggle_fullscreen(),
        _ => return false,
    }
    true
}

/// Runs an app-wide command: the shell's, and the registry's project and
/// quit commands when no project window is there to take them (the start
/// screen, or no window at all).
pub fn run_app_command(id: &str, cx: &mut App) {
    match id {
        "app.quit" => cx.quit(),
        "app.welcome" => crate::start_screen::show(cx),
        "app.hide" => cx.hide(),
        "app.hide_others" => cx.hide_other_apps(),
        "app.show_all" => cx.unhide_other_apps(),
        "project.new" => prompt_for_new_project(open_window, cx),
        "project.open" => prompt_for_project(open_window, cx),
        "project.sample" => prompt_for_sample_project(open_window, cx),
        _ => {}
    }
}

/// Opens `folder` in its own window, or shows why it cannot be opened.
pub fn open_window(folder: PathBuf, cx: &mut App) {
    if let Err(error) = crate::workspace::open(&folder, cx) {
        crate::workspace::show_error(error.to_string(), cx);
    }
}

/// Asks where a new project goes with the system's save panel and hands
/// the folder to `open`, which creates it: the person names the project and
/// picks the place in one step. Where the platform has no panel (a bare
/// Linux session used only for verification), `open` receives
/// `~/misketch/Untitled`.
pub fn prompt_for_new_project(open: impl FnOnce(PathBuf, &mut App) + 'static, cx: &mut App) {
    prompt_for_folder_to_make("Untitled", open, cx);
}

/// Asks where the sample project goes, as [`prompt_for_new_project`] does,
/// fills it, and hands the folder to `open`.
pub fn prompt_for_sample_project(open: impl FnOnce(PathBuf, &mut App) + 'static, cx: &mut App) {
    let make = |folder: PathBuf, cx: &mut App| match crate::sample::create(&folder) {
        Ok(()) => open(folder, cx),
        Err(message) => crate::workspace::show_error(message, cx),
    };
    prompt_for_folder_to_make("misketch sample", make, cx);
}

fn prompt_for_folder_to_make(
    name: &str,
    open: impl FnOnce(PathBuf, &mut App) + 'static,
    cx: &mut App,
) {
    let chosen = cx.prompt_for_new_path(&new_project_home(), Some(name));
    cx.spawn(async move |cx| {
        let Some(folder) = chosen_or_fallback(chosen.await) else {
            return;
        };
        cx.update(|cx| open(folder, cx));
    })
    .detach();
}

/// Asks for an existing project folder with the system's folder panel and
/// hands it to `open`. Without a panel it falls back as
/// [`prompt_for_new_project`] does.
pub fn prompt_for_project(open: impl FnOnce(PathBuf, &mut App) + 'static, cx: &mut App) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Open".into()),
    });
    cx.spawn(async move |cx| {
        let first = chosen
            .await
            .map(|paths| paths.map(|paths| paths.and_then(|paths| paths.into_iter().next())));
        let Some(folder) = chosen_or_fallback(first) else {
            return;
        };
        cx.update(|cx| open(folder, cx));
    })
    .detach();
}

/// The folder a panel answered with: `None` when the person cancelled, the
/// fallback folder when the platform could not show a panel.
fn chosen_or_fallback<Closed>(
    answer: Result<gpui::Result<Option<PathBuf>>, Closed>,
) -> Option<PathBuf> {
    match answer {
        Ok(Ok(chosen)) => chosen,
        Ok(Err(_)) | Err(_) => Some(fallback_folder()),
    }
}

/// Where the save panel for a new project starts: Documents, or the home
/// folder when there is none.
fn new_project_home() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let documents = home.join("Documents");
    if documents.is_dir() { documents } else { home }
}

fn fallback_folder() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join("misketch").join("Untitled")
}
