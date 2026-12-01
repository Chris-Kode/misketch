//! Files in and out of the project: File › Import… and files dropped on
//! the window (images through `image.import`, SVG through `import.svg`),
//! and the Export dialog (format, scale and folder for the selection or the
//! page's frames).

use std::path::{Path, PathBuf};

use gpui::{
    Context, Entity, IntoElement, PathPromptOptions, Point, SharedString, Subscription, Window,
    div, prelude::*,
};
use misketch_core::{ExportConstraint, ExportFormat, ExportSetting, NodeId, NodeKind};
use misketch_editor::ExportFile;
use serde_json::json;

use super::Workspace;
use crate::{
    components::{Button, ButtonKind, Dialog, Select, select::SelectEvent, toast::ToastKind},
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
                .update(cx, |workspace, cx| workspace.import_files(&paths, None, cx))
                .ok();
        })
        .detach();
    }

    /// Places each file in `paths`: centered on `at` (page coordinates)
    /// when given, else in the middle of the view. Files of other kinds are
    /// named in one error toast.
    pub(super) fn import_files(
        &mut self,
        paths: &[PathBuf],
        at: Option<Point<f64>>,
        cx: &mut Context<Self>,
    ) {
        let mut refused = Vec::new();
        for path in paths {
            let extension = path
                .extension()
                .map(|extension| extension.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if extension == "svg" {
                self.import_svg(path, at, cx);
            } else if RASTER_EXTENSIONS.contains(&extension.as_str()) {
                self.import_image(path, at, cx);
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

    fn import_image(&mut self, path: &Path, at: Option<Point<f64>>, cx: &mut Context<Self>) {
        let asset = match self.session.read(cx).insert_asset(path) {
            Ok(hash) => hash,
            Err(error) => {
                let message = format!("Could not read {}: {error}.", file_name(path));
                self.show_toast(ToastKind::Error, message, cx);
                return;
            }
        };
        let mut arguments = json!({ "asset": asset });
        if let Some(at) = at {
            let (width, height) = imagesize::size(path)
                .map(|size| (size.width as f64, size.height as f64))
                .unwrap_or_default();
            arguments["x"] = json!((at.x - width / 2.).round());
            arguments["y"] = json!((at.y - height / 2.).round());
        }
        self.run_editor_command("image.import", arguments, cx);
    }

    fn import_svg(&mut self, path: &Path, at: Option<Point<f64>>, cx: &mut Context<Self>) {
        let svg = match std::fs::read_to_string(path) {
            Ok(svg) => svg,
            Err(error) => {
                let message = format!("Could not read {}: {error}.", file_name(path));
                self.show_toast(ToastKind::Error, message, cx);
                return;
            }
        };
        let mut arguments = json!({ "svg": svg });
        if let Some(at) = at {
            arguments["x"] = json!(at.x.round());
            arguments["y"] = json!(at.y.round());
        }
        self.run_editor_command("import.svg", arguments, cx);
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
