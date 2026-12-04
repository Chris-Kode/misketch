//! Files in and out of the project: File › Import… and files dropped on
//! the window (images through `image.import`, SVG through `import.svg`),
//! web pages (`import.web`), token files (`tokens.import`,
//! `tokens.export`), and the Export dialog (format, scale and folder for the
//! selection or the page's frames).

use std::path::{Path, PathBuf};

use gpui::{
    Context, Entity, Focusable, IntoElement, PathPromptOptions, SharedString, Subscription, Window,
    div, prelude::*,
};
use misketch_core::{ExportConstraint, ExportFormat, ExportSetting, NodeId, NodeKind};
use misketch_editor::{
    ExportFile,
    commands::{ImportWeb, TokenFormat, TokensExport, TokensImport},
};
use misketch_import::capture_page;
use serde_json::json;

use super::Workspace;
use crate::{
    components::{
        Button, ButtonKind, Dialog, Field, Select, select::SelectEvent, toast::ToastKind,
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// What import accepts: raster images (added to the assets) and SVG files
/// (turned into editable layers).
const RASTER_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];

impl Workspace {
    /// Asks for image and SVG files and places them in the middle of the
    /// view.
    pub(super) fn open_import(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |workspace, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            workspace
                .update(cx, |workspace, cx| workspace.import_files(&paths, cx))
                .ok();
        })
        .detach();
    }

    /// Places each file in `paths` in the middle of the view. Files of
    /// other kinds are named in one error toast.
    fn import_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut refused = Vec::new();
        for path in paths {
            let extension = path
                .extension()
                .map(|extension| extension.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if extension == "svg" {
                self.import_svg(path, cx);
            } else if RASTER_EXTENSIONS.contains(&extension.as_str()) {
                self.import_image(path, cx);
            } else {
                refused.push(file_name(path));
            }
        }
        if !refused.is_empty() {
            self.show_toast(
                ToastKind::Error,
                format!(
                    "{} cannot be imported. Import PNG, JPEG, WebP, GIF or SVG files.",
                    refused.join(", ")
                ),
                cx,
            );
        }
    }

    fn import_image(&mut self, path: &Path, cx: &mut Context<Self>) {
        let asset = match self.session.read(cx).insert_asset(path) {
            Ok(hash) => hash,
            Err(error) => {
                let message = format!("Could not read {}: {error}.", file_name(path));
                self.show_toast(ToastKind::Error, message, cx);
                return;
            }
        };
        let arguments = json!({ "asset": asset });
        self.run_editor_command("image.import", arguments, cx);
    }

    fn import_svg(&mut self, path: &Path, cx: &mut Context<Self>) {
        let svg = match std::fs::read_to_string(path) {
            Ok(svg) => svg,
            Err(error) => {
                let message = format!("Could not read {}: {error}.", file_name(path));
                self.show_toast(ToastKind::Error, message, cx);
                return;
            }
        };
        let arguments = json!({ "svg": svg });
        self.run_editor_command("import.svg", arguments, cx);
    }

    /// The dialog that asks which page to import and how wide to render it.
    pub(super) fn open_web_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| WebImportForm::new(window, cx));
        let focus = form.read(cx).address.focus_handle(cx);
        let workspace = cx.entity();
        let dialog = cx.new(|cx| {
            Dialog::new("Import web page", cx)
                .body(WEB_IMPORT_EXPLANATION)
                .content(form.clone())
                .action("Cancel", ButtonKind::Default, |_, _| {}, cx)
                .action(
                    "Import",
                    ButtonKind::Primary,
                    move |_, cx| {
                        let (address, width) = form.read(cx).choice(cx);
                        workspace
                            .update(cx, |workspace, cx| workspace.import_web(address, width, cx));
                    },
                    cx,
                )
        });
        self.open_dialog(dialog, window, cx);
        window.focus(&focus, cx);
    }

    /// Captures the page at `address` off the UI thread, then adds it as
    /// layers and brings them into view.
    fn import_web(&mut self, address: String, width: u32, cx: &mut Context<Self>) {
        if address.is_empty() {
            return;
        }
        self.show_toast(ToastKind::Notice, "Capturing the page…", cx);
        let capturing = cx
            .background_executor()
            .spawn(async move { capture_page(&address, width) });
        cx.spawn(async move |workspace, cx| {
            let captured = capturing.await;
            workspace
                .update(cx, |workspace, cx| match captured {
                    Ok(capture) => workspace.add_web_page(capture, cx),
                    Err(error) => workspace.show_toast(ToastKind::Error, error.to_string(), cx),
                })
                .ok();
        })
        .detach();
    }

    /// Adds a captured page and brings it into view.
    fn add_web_page(&mut self, capture: String, cx: &mut Context<Self>) {
        let command = ImportWeb {
            capture,
            ..ImportWeb::default()
        };
        match self
            .session
            .update(cx, |session, cx| session.run(command, cx))
        {
            Ok(_) => {
                self.run_editor_command("view.zoom_to_selection", json!({}), cx);
                self.show_toast(ToastKind::Notice, "Imported the page", cx);
            }
            Err(error) => self.show_toast(ToastKind::Error, error.to_string(), cx),
        }
    }

    /// Asks for a CSS or design token JSON file and syncs it into variables.
    pub(super) fn open_token_import(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |workspace, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            workspace
                .update(cx, |workspace, cx| workspace.import_tokens(&path, cx))
                .ok();
        })
        .detach();
    }

    fn import_tokens(&mut self, path: &Path, cx: &mut Context<Self>) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                let message = format!("Could not read {}: {error}.", file_name(path));
                self.show_toast(ToastKind::Error, message, cx);
                return;
            }
        };
        let command = TokensImport {
            text,
            collection: None,
        };
        match self
            .session
            .update(cx, |session, cx| session.run(command, cx))
        {
            Ok(done) => {
                let created = count("variable", "variables", done.created);
                let mut words = format!(
                    "{created} created, {} updated, {} unchanged",
                    done.updated, done.unchanged
                );
                if !done.skipped.is_empty() {
                    words.push_str(&format!(", {} skipped", done.skipped.len()));
                }
                self.show_toast(ToastKind::Notice, words, cx);
            }
            Err(error) => self.show_toast(ToastKind::Error, error.to_string(), cx),
        }
    }

    /// Asks where the token file goes. An existing CSS file there is updated
    /// in place.
    pub(super) fn open_token_export(&mut self, cx: &mut Context<Self>) {
        let folder = self.session.read(cx).folder().to_owned();
        let chosen = cx.prompt_for_new_path(&folder, Some("tokens.css"));
        cx.spawn(async move |workspace, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            workspace
                .update(cx, |workspace, cx| workspace.export_tokens(&path, cx))
                .ok();
        })
        .detach();
    }

    fn export_tokens(&mut self, path: &Path, cx: &mut Context<Self>) {
        let json = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
        let base = match std::fs::read_to_string(path) {
            Ok(text) if !json => Some(text),
            Ok(_) => None,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            // Writing over a file that cannot be read would lose it.
            Err(error) => {
                let message = format!("Could not read {}: {error}.", file_name(path));
                self.show_toast(ToastKind::Error, message, cx);
                return;
            }
        };
        let command = TokensExport {
            format: if json {
                TokenFormat::Json
            } else {
                TokenFormat::Css
            },
            base,
        };
        let written = self
            .session
            .update(cx, |session, cx| session.run(command, cx))
            .map_err(|error| error.to_string())
            .and_then(|tokens| {
                std::fs::write(path, tokens.text).map_err(|error| {
                    format!(
                        "Could not write {}: {error}. Check that you can write there.",
                        file_name(path)
                    )
                })
            });
        match written {
            Ok(()) => {
                let words = format!("Exported tokens to {}", file_name(path));
                self.show_toast(ToastKind::Notice, words, cx);
            }
            Err(message) => self.show_toast(ToastKind::Error, message, cx),
        }
    }

    /// The Export dialog for the selection, or for the page's frames when
    /// nothing is selected.
    pub(super) fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.session.read(cx).editor();
        let Some(you) = editor.actor(editor.you()) else {
            return;
        };
        let document = editor.document();
        let (subject, layers) = if you.selection.is_empty() {
            let frames: Vec<NodeId> = document
                .children(you.page)
                .iter()
                .copied()
                .filter(|id| {
                    document.node(*id).is_some_and(|node| {
                        matches!(
                            node.kind,
                            NodeKind::Frame
                                | NodeKind::Section
                                | NodeKind::Component
                                | NodeKind::ComponentSet
                        )
                    })
                })
                .collect();
            (
                count("frame on this page", "frames on this page", frames.len()),
                frames,
            )
        } else {
            (
                count("selected layer", "selected layers", you.selection.len()),
                you.selection.clone(),
            )
        };
        if layers.is_empty() {
            self.show_toast(
                ToastKind::Error,
                "Nothing to export. Select layers, or add a frame to this page.".to_string(),
                cx,
            );
            return;
        }
        let exports = self.session.read(cx).folder().join("exports");
        let form = cx.new(|cx| ExportForm::new(subject, exports, cx));
        let workspace = cx.entity();
        let dialog = cx.new(|cx| {
            Dialog::new("Export", cx)
                .content(form.clone())
                .action("Cancel", ButtonKind::Default, |_, _| {}, cx)
                .action(
                    "Export",
                    ButtonKind::Primary,
                    move |_, cx| {
                        let (setting, folder) = form.read(cx).choice();
                        workspace.update(cx, |workspace, cx| {
                            workspace.export(layers.clone(), setting, folder, cx)
                        });
                    },
                    cx,
                )
        });
        self.open_dialog(dialog, window, cx);
    }

    /// Renders `layers` with `setting` off the UI thread and writes them to
    /// `folder`.
    fn export(
        &mut self,
        layers: Vec<NodeId>,
        setting: ExportSetting,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.read(cx);
        let document = session.editor().document().clone();
        let renderer = session.renderer().clone();
        let rendering = cx.background_executor().spawn(async move {
            layers
                .into_iter()
                .map(|id| ExportFile {
                    name: misketch_render::export_file_name(&document, id, &setting),
                    bytes: renderer.export(&document, id, &setting),
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |workspace, cx| {
            let files = rendering.await;
            workspace
                .update(cx, |workspace, cx| {
                    workspace.write_files(Some(folder), &files, cx)
                })
                .ok();
        })
        .detach();
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn count(one: &str, many: &str, number: usize) -> SharedString {
    if number == 1 {
        format!("1 {one}").into()
    } else {
        format!("{number} {many}").into()
    }
}

/// The web page import dialog's sentence (DESIGN.md §10).
const WEB_IMPORT_EXPLANATION: &str = "misketch renders the page in a headless browser, without \
     your logins, and adds it as editable layers. Use an https address, or an http one on this \
     computer.";

/// The window widths a page is captured at, with their labels.
const PAGE_WIDTHS: [(u32, &str); 3] = [
    (1440, "Desktop 1440px"),
    (768, "Tablet 768px"),
    (390, "Phone 390px"),
];

/// The web page import dialog's fields.
struct WebImportForm {
    address: Entity<Field>,
    width: Entity<Select>,
    width_index: usize,
    _subscription: Subscription,
}

impl WebImportForm {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx
            .new(|cx| Field::text("URL", "", window, cx).placeholder("http://localhost:3000", cx));
        let width = cx.new(|cx| Select::new(PAGE_WIDTHS.map(|(_, label)| label), Some(0), cx));
        let subscription = cx.subscribe(&width, |this, _, event: &SelectEvent, _| {
            let SelectEvent::Changed(index) = *event;
            this.width_index = index;
        });
        Self {
            address,
            width,
            width_index: 0,
            _subscription: subscription,
        }
    }

    /// The address and window width chosen. An address typed without a
    /// scheme gets the one it can be opened with.
    fn choice(&self, cx: &gpui::App) -> (String, u32) {
        let typed = self.address.read(cx).typed(cx);
        let typed = typed.trim();
        let local = ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|host| typed.starts_with(host));
        let address = if typed.is_empty() || typed.contains("://") {
            typed.to_owned()
        } else if local {
            format!("http://{typed}")
        } else {
            format!("https://{typed}")
        };
        (address, PAGE_WIDTHS[self.width_index].0)
    }
}

impl Render for WebImportForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_2)
            .child(self.address.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(metrics::SPACE_3)
                    .h(metrics::ROW_HEIGHT)
                    .child(
                        div()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text)
                            .child("Window"),
                    )
                    .child(div().w(metrics::SPACE_7 * 3.).child(self.width.clone())),
            )
    }
}

/// The formats the dialog offers, with their labels.
const FORMATS: [(ExportFormat, &str); 5] = [
    (ExportFormat::Png, "PNG"),
    (ExportFormat::Jpg, "JPG"),
    (ExportFormat::Webp, "WebP"),
    (ExportFormat::Svg, "SVG"),
    (ExportFormat::Pdf, "PDF"),
];

/// The scales the dialog offers; vector formats ignore them.
const SCALES: [(f64, &str); 5] = [
    (0.5, "0.5x"),
    (1., "1x"),
    (2., "2x"),
    (3., "3x"),
    (4., "4x"),
];

/// The Export dialog's fields.
struct ExportForm {
    subject: SharedString,
    format: Entity<Select>,
    format_index: usize,
    scale: Entity<Select>,
    scale_index: usize,
    folder: PathBuf,
    _subscriptions: Vec<Subscription>,
}

impl ExportForm {
    fn new(subject: SharedString, folder: PathBuf, cx: &mut Context<Self>) -> Self {
        let format = cx.new(|cx| Select::new(FORMATS.map(|(_, label)| label), Some(0), cx));
        let scale = cx.new(|cx| Select::new(SCALES.map(|(_, label)| label), Some(1), cx));
        let subscriptions = vec![
            cx.subscribe(&format, |this, _, event: &SelectEvent, cx| {
                let SelectEvent::Changed(index) = *event;
                this.format_index = index;
                cx.notify();
            }),
            cx.subscribe(&scale, |this, _, event: &SelectEvent, _| {
                let SelectEvent::Changed(index) = *event;
                this.scale_index = index;
            }),
        ];
        Self {
            subject,
            format,
            format_index: 0,
            scale,
            scale_index: 1,
            folder,
            _subscriptions: subscriptions,
        }
    }

    /// The export setting and folder chosen.
    fn choice(&self) -> (ExportSetting, PathBuf) {
        let (format, _) = FORMATS[self.format_index];
        let (scale, label) = SCALES[self.scale_index];
        let raster = !matches!(format, ExportFormat::Svg | ExportFormat::Pdf);
        let setting = ExportSetting {
            format,
            constraint: ExportConstraint::Scale(if raster { scale } else { 1. }),
            suffix: if raster && scale != 1. {
                format!("@{label}")
            } else {
                String::new()
            },
        };
        (setting, self.folder.clone())
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Export here".into()),
        });
        cx.spawn(async move |form, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            form.update(cx, |form, cx| {
                form.folder = folder;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for ExportForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let (format, _) = FORMATS[self.format_index];
        let raster = !matches!(format, ExportFormat::Svg | ExportFormat::Pdf);
        let row = |label: &'static str, control: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(metrics::SPACE_3)
                .h(metrics::ROW_HEIGHT)
                .child(
                    div()
                        .flex_none()
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text)
                        .child(label),
                )
                .child(control)
        };
        let folder = self
            .folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.folder.display().to_string());
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .child(
                div()
                    .pb(metrics::SPACE_2)
                    .type_style(TypeStyle::Body)
                    .text_color(colors.text_2)
                    .child(self.subject.clone()),
            )
            .child(row(
                "Format",
                div()
                    .w(metrics::SPACE_7 * 3.)
                    .child(self.format.clone())
                    .into_any_element(),
            ))
            .when(raster, |this| {
                this.child(row(
                    "Scale",
                    div()
                        .w(metrics::SPACE_7 * 3.)
                        .child(self.scale.clone())
                        .into_any_element(),
                ))
            })
            .child(row(
                "Folder",
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_2)
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_style(TypeStyle::Label)
                            .text_color(colors.text_2)
                            .child(folder),
                    )
                    .child(
                        Button::new("export-folder", "Choose…")
                            .on_click(cx.listener(|form, _, _, cx| form.choose_folder(cx))),
                    )
                    .into_any_element(),
            ))
    }
}
