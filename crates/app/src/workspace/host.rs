//! What the workspace does for commands that need the application: the
//! editor's [`HostAction`]s (projects, export files, placing images, panels,
//! theme, the command bar, updates, quitting, the system clipboard), and
//! quiet toasts for results and errors.

use std::path::PathBuf;

use gpui::{ClipboardItem, Context, Image, ImageFormat, PathPromptOptions, SharedString, Window};
use misketch_core::NodeId;
use misketch_editor::{Clipboard, ExportFile, HostAction, Theme as ThemeChoice};
use serde_json::{Value, json};

use super::Workspace;
use crate::{
    commands,
    components::toast::{TOAST_DURATION, ToastKind},
    keymap::RunCommand,
    settings::Settings,
    theme::AppearancePreference,
};

/// Image files the place-image panel accepts (by extension).
const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "svg"];

impl Workspace {
    /// Carries out a request a command made of the application.
    pub(super) fn handle_host_action(
        &mut self,
        action: &HostAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            HostAction::NewProject { path: Some(path) }
            | HostAction::OpenProject { path: Some(path) } => {
                let path = path.clone();
                cx.defer(move |cx| commands::open_window(path, cx));
            }
            HostAction::NewProject { path: None } => {
                cx.defer(|cx| commands::prompt_for_new_project(commands::open_window, cx));
            }
            HostAction::OpenProject { path: None } => {
                cx.defer(|cx| commands::prompt_for_project(commands::open_window, cx));
            }
            HostAction::WriteFiles { folder, files } => self.write_files(folder.clone(), files, cx),
            HostAction::PlaceImage => self.place_image(cx),
            HostAction::PickImageFill { layers, index } => {
                self.pick_image_fill(layers.clone(), *index, cx);
            }
            HostAction::WriteClipboardData { media_type, bytes } => {
                write_clipboard_data(media_type, bytes, cx);
            }
            HostAction::TogglePanels => self.toggle_panels(window, cx),
            HostAction::SetTheme { theme } => {
                let preference = match theme {
                    ThemeChoice::System => AppearancePreference::System,
                    ThemeChoice::Light => AppearancePreference::Light,
                    ThemeChoice::Dark => AppearancePreference::Dark,
                };
                Settings::change(cx, |settings| settings.appearance = preference);
            }
            HostAction::OpenCommandBar => self.open_command_bar(window, cx),
            HostAction::CheckForUpdates => crate::updates::check_now(cx),
            HostAction::Quit => cx.quit(),
            HostAction::WriteClipboard { content } => write_clipboard(content, cx),
        }
    }

    /// The arguments for a paste: the layers on the system clipboard when
    /// they came from misketch (possibly another window), otherwise the
    /// editor's own clipboard.
    pub(super) fn paste_arguments(command: &RunCommand, cx: &Context<Self>) -> Value {
        let mut arguments = command.arguments();
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.metadata().cloned())
            .and_then(|metadata| serde_json::from_str::<Clipboard>(&metadata).ok());
        if let (Some(content), Some(object)) = (copied, arguments.as_object_mut())
            && !object.contains_key("content")
        {
            object.insert("content".into(), json!(content));
        }
        arguments
    }

    /// Shows a toast that leaves by itself after a few seconds.
    pub(super) fn show_toast(
        &mut self,
        kind: ToastKind,
        text: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.toast_count += 1;
        let id = self.toast_count;
        self.toast = Some((id, kind, text.into()));
        self.toast_timer = Some(cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(TOAST_DURATION).await;
            workspace
                .update(cx, |workspace, cx| {
                    if workspace
                        .toast
                        .as_ref()
                        .is_some_and(|(shown, _, _)| *shown == id)
                    {
                        workspace.toast = None;
                        cx.notify();
                    }
                })
                .ok();
        }));
        cx.notify();
    }

    pub(super) fn write_files(
        &mut self,
        folder: Option<PathBuf>,
        files: &[ExportFile],
        cx: &mut Context<Self>,
    ) {
        let folder = folder.unwrap_or_else(|| self.session.read(cx).folder().join("exports"));
        let names = unique_names(files.iter().map(|file| file.name.as_str()));
        let written = std::fs::create_dir_all(&folder).and_then(|()| {
            files.iter().zip(&names).try_for_each(|(file, name)| {
                let path = folder.join(name);
                // Code exports put their images in a folder beside them.
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, &file.bytes)
            })
        });
        match written {
            Ok(()) => {
                let noun = if files.len() == 1 { "file" } else { "files" };
                let place = folder
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.show_toast(
                    ToastKind::Notice,
                    format!("Exported {} {noun} to {place}", files.len()),
                    cx,
                );
            }
            Err(error) => self.show_toast(
                ToastKind::Error,
                format!(
                    "Could not write the export to {}: {error}. Check that you can write there.",
                    folder.display()
                ),
                cx,
            ),
        }
    }

    fn place_image(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Place".into()),
        });
        cx.spawn(async move |workspace, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            workspace
                .update(cx, |workspace, cx| {
                    for path in paths {
                        workspace.place_image_file(&path, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    /// Asks for one image file and makes it a fill of `layers` (fill `index`,
    /// or all fills), through the same command the agent uses with an asset.
    fn pick_image_fill(
        &mut self,
        layers: Vec<NodeId>,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |workspace, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            workspace
                .update(cx, |workspace, cx| {
                    match workspace.session.read(cx).insert_asset(&path) {
                        Ok(asset) => workspace.run_editor_command(
                            "fill.set_image",
                            json!({ "layers": layers, "index": index, "asset": asset }),
                            cx,
                        ),
                        Err(error) => workspace.show_toast(
                            ToastKind::Error,
                            format!("Could not read {}: {error}.", path.display()),
                            cx,
                        ),
                    }
                })
                .ok();
        })
        .detach();
    }

    fn place_image_file(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let extension = path
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            self.show_toast(
                ToastKind::Error,
                format!("{name} is not an image misketch can place. Choose a PNG, JPEG, WebP, GIF or SVG file."),
                cx,
            );
            return;
        }
        let image = match self.session.read(cx).insert_asset(path) {
            Ok(hash) => hash,
            Err(error) => {
                self.show_toast(
                    ToastKind::Error,
                    format!("Could not read {}: {error}.", path.display()),
                    cx,
                );
                return;
            }
        };
        let mut arguments = json!({ "image": image });
        if let Some(name) = path.file_stem() {
            arguments["name"] = json!(name.to_string_lossy());
        }
        if let Ok(size) = imagesize::size(path) {
            arguments["width"] = json!(size.width);
            arguments["height"] = json!(size.height);
        }
        self.run_editor_command("image.create", arguments, cx);
    }
}

/// Puts copied layers on the system clipboard: their names as text for other
/// apps, the layers themselves as metadata for misketch windows.
fn write_clipboard(content: &Clipboard, cx: &mut Context<Workspace>) {
    let names: Vec<String> = content
        .layers
        .iter()
        .filter_map(|layer| serde_json::to_value(&layer.properties).ok())
        .filter_map(|properties| properties.get("name")?.as_str().map(str::to_owned))
        .collect();
    let text = if names.is_empty() {
        String::from("misketch layers")
    } else {
        names.join("\n")
    };
    cx.write_to_clipboard(ClipboardItem::new_string_with_json_metadata(text, content));
}

/// Puts data other than layers on the system clipboard: images as images,
/// anything else (SVG markup) as text.
fn write_clipboard_data(media_type: &str, bytes: &[u8], cx: &mut Context<Workspace>) {
    let format = match media_type {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" => Some(ImageFormat::Jpeg),
        "image/webp" => Some(ImageFormat::Webp),
        _ => None,
    };
    let item = match format {
        Some(format) => ClipboardItem::new_image(&Image::from_bytes(format, bytes.to_vec())),
        None => ClipboardItem::new_string(String::from_utf8_lossy(bytes).into_owned()),
    };
    cx.write_to_clipboard(item);
}

/// `names` with repeats numbered (`Card.png`, `Card 2.png`), so layers
/// with the same name do not overwrite each other's files.
fn unique_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut taken = std::collections::HashSet::new();
    names
        .map(|name| {
            let (stem, extension) = match name.rsplit_once('.') {
                Some((stem, extension)) => (stem, format!(".{extension}")),
                None => (name, String::new()),
            };
            let mut candidate = name.to_string();
            let mut number = 2;
            while !taken.insert(candidate.to_lowercase()) {
                candidate = format!("{stem} {number}{extension}");
                number += 1;
            }
            candidate
        })
        .collect()
}
