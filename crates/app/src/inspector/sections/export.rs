//! Export: the export presets saved on the selected layers (size as `2x`,
//! `512w` or `512h`, file suffix, format), add and remove, an Export button
//! that runs `export.run`, and a small preview of the selection rendered on
//! a background thread by the same renderer as exports.

use std::{sync::Arc, time::Duration};

use gpui::{
    Context, ImageFormat, IntoElement, ObjectFit, SharedString, Task, Window, div, img, prelude::*,
};
use misketch_core::{ExportConstraint, ExportFormat, ExportSetting, Node};
use misketch_editor::{Properties, commands::ExportRun};

use super::{Controls, row};
use crate::{
    components::{Button, ButtonKind, IconButton, PanelSection, checkerboard::checkerboard},
    icons::Icon,
    inspector::{
        Edits, Inspection, Section, Shared, Write,
        bind::{Choice, Opt, Property, TextControl},
    },
    session::Session,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// How long the file must stay still before the preview is redrawn, so a
/// drag does not render on every step.
const PREVIEW_DELAY: Duration = Duration::from_millis(300);

const FORMATS: [(ExportFormat, &str); 5] = [
    (ExportFormat::Png, "PNG"),
    (ExportFormat::Jpg, "JPG"),
    (ExportFormat::Webp, "WebP"),
    (ExportFormat::Svg, "SVG"),
    (ExportFormat::Pdf, "PDF"),
];

/// `2x`, `512w`, `512h`.
fn size_text(constraint: ExportConstraint) -> String {
    let number = |value: f64| crate::components::field::format_number(value);
    match constraint {
        ExportConstraint::Scale(scale) => format!("{}x", number(scale)),
        ExportConstraint::Width(width) => format!("{}w", number(width)),
        ExportConstraint::Height(height) => format!("{}h", number(height)),
    }
}

/// Reads `2`, `2x`, `0.5x`, `512w` or `512h`.
fn parse_size(text: &str) -> Option<ExportConstraint> {
    let text = text.trim().to_lowercase();
    let (number, make): (&str, fn(f64) -> ExportConstraint) =
        if let Some(width) = text.strip_suffix('w') {
            (width, ExportConstraint::Width)
        } else if let Some(height) = text.strip_suffix('h') {
            (height, ExportConstraint::Height)
        } else {
            (
                text.strip_suffix('x').unwrap_or(&text),
                ExportConstraint::Scale,
            )
        };
    let value: f64 = number.trim().parse().ok()?;
    (value > 0.).then(|| make(value))
}

fn settings_write(change: impl Fn(&mut Vec<ExportSetting>) + 'static) -> Write {
    Write::layers(move |node| {
        let mut settings = node.export_settings.clone();
        change(&mut settings);
        Some(Properties {
            export_settings: Some(settings),
            ..Properties::default()
        })
    })
}

fn setting<T: Clone + PartialEq + 'static>(
    index: usize,
    read: impl Fn(&ExportSetting) -> Option<T> + 'static,
    write: impl Fn(&mut ExportSetting, &T) + 'static,
) -> Property<T> {
    Property::new(
        &["export_settings"],
        move |node| read(node.export_settings.get(index)?),
        move |node, value| {
            let mut settings = node.export_settings.clone();
            write(settings.get_mut(index)?, value);
            Some(Properties {
                export_settings: Some(settings),
                ..Properties::default()
            })
        },
    )
}

struct SettingRow {
    size: TextControl,
    suffix: TextControl,
    format: Choice<ExportFormat>,
}

/// Export presets, the Export button and a preview.
pub struct ExportSection {
    edits: Edits,
    settings: Option<Shared<Vec<ExportSetting>>>,
    rows: Vec<SettingRow>,
    preview: Option<Arc<gpui::Image>>,
    previewed: Option<Node>,
    _rendering: Option<Task<()>>,
}

impl Section for ExportSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            settings: None,
            rows: Vec::new(),
            preview: None,
            previewed: None,
            _rendering: None,
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = &inspection.selection;
        if selection.is_empty() {
            return false;
        }
        self.settings = selection.common(|node| Some(node.export_settings.clone()));
        let count = match &self.settings {
            Some(Shared::Same(settings)) => settings.len(),
            _ => 0,
        };
        while self.rows.len() < count {
            let row = self.new_row(self.rows.len(), window, cx);
            self.rows.push(row);
        }
        self.rows.truncate(count);
        for row in &mut self.rows {
            row.size.show(inspection, window, cx);
            row.suffix.show(inspection, window, cx);
            row.format.show(inspection, cx);
        }
        self.request_preview(inspection, cx);
        cx.notify();
        true
    }
}

impl ExportSection {
    fn new_row(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> SettingRow {
        let mut controls = Controls::new(&self.edits, window, cx);
        let size = controls.text(
            "",
            setting(
                index,
                |setting| Some(SharedString::from(size_text(setting.constraint))),
                |setting, text| {
                    if let Some(constraint) = parse_size(text) {
                        setting.constraint = constraint;
                    }
                },
            ),
        );
        let suffix = controls.text(
            "",
            setting(
                index,
                |setting| Some(SharedString::from(setting.suffix.clone())),
                |setting, text| setting.suffix = text.to_string(),
            ),
        );
        let format = controls.select(
            FORMATS
                .iter()
                .map(|(format, name)| Opt::new(*format, *name))
                .collect(),
            setting(
                index,
                |setting| Some(setting.format),
                |setting, format| setting.format = *format,
            ),
        );
        SettingRow {
            size,
            suffix,
            format,
        }
    }

    /// Renders the first selected layer once the file has been still for a
    /// moment, off the main thread.
    fn request_preview(&mut self, inspection: &Inspection, cx: &mut Context<Self>) {
        let Some(node) = inspection.selection.nodes().first() else {
            return;
        };
        // Redraw only when the layer itself changed (changes deep inside a
        // frame show the next time the frame is touched or reselected).
        if self.previewed.as_ref() == Some(node) {
            return;
        }
        self.previewed = Some(node.clone());
        let id = node.id();
        let document = inspection.selection.document().clone();
        let renderer = self.edits_renderer(cx);
        self._rendering = Some(cx.spawn(async move |section, cx| {
            cx.background_executor().timer(PREVIEW_DELAY).await;
            let png = cx
                .background_executor()
                .spawn(async move {
                    let bounds = document.world_bounds(id);
                    let width = f64::from(f32::from(metrics::INSPECTOR_POPOVER_WIDTH));
                    let height = f64::from(f32::from(metrics::EXPORT_PREVIEW_HEIGHT));
                    // Twice the preview's size, for 2x displays.
                    let scale = (2. * width / bounds.width().max(1.))
                        .min(2. * height / bounds.height().max(1.))
                        .min(4.);
                    renderer.render_node(&document, id, scale).to_png()
                })
                .await;
            let _ = section.update(cx, |section, cx| {
                section.preview = Some(Arc::new(gpui::Image::from_bytes(ImageFormat::Png, png)));
                cx.notify();
            });
        }));
    }

    fn edits_renderer(&self, cx: &Context<Self>) -> misketch_render::Renderer {
        let session: &gpui::Entity<Session> = self.edits.session();
        session.read(cx).renderer().clone()
    }

    fn render_row(&self, index: usize, setting: &SettingRow) -> impl IntoElement {
        let edits = self.edits.clone();
        div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .child(
                row([
                    super::cell(setting.size.field()),
                    super::cell(setting.suffix.field()),
                    setting.format.element(("export-format", index)),
                ])
                .flex_1(),
            )
            .child(
                IconButton::new(("remove-export", index), Icon::Minus, "Remove").on_click(
                    move |_, _, cx| {
                        edits.commit(
                            settings_write(move |settings| {
                                if index < settings.len() {
                                    settings.remove(index);
                                }
                            }),
                            cx,
                        )
                    },
                ),
            )
    }
}

impl Render for ExportSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let add_edits = self.edits.clone();
        let replace = matches!(self.settings, Some(Shared::Mixed));
        let add = IconButton::new("add-export", Icon::Plus, "Add export setting").on_click(
            move |_, _, cx| {
                let write = if replace {
                    settings_write(|settings| *settings = vec![ExportSetting::default()])
                } else {
                    settings_write(|settings| {
                        let next = settings.len() as f64 + 1.;
                        settings.push(ExportSetting {
                            constraint: ExportConstraint::Scale(next),
                            suffix: if next > 1. {
                                format!("@{next}x")
                            } else {
                                String::new()
                            },
                            ..ExportSetting::default()
                        })
                    })
                };
                add_edits.commit(write, cx);
            },
        );
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_row(index, row).into_any_element())
            .collect();
        let mixed = replace.then(|| {
            div()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text_2)
                .child("Mixed. Add one to replace them all.")
        });
        let export_edits = self.edits.clone();
        let preview = self.preview.clone().map(|image| {
            div()
                .relative()
                .h(metrics::EXPORT_PREVIEW_HEIGHT)
                .rounded(radius::R2)
                .overflow_hidden()
                .border_1()
                .border_color(colors.rule)
                .child(checkerboard(cx))
                .flex()
                .justify_center()
                .child(
                    img(image)
                        .size(metrics::EXPORT_PREVIEW_HEIGHT)
                        .object_fit(ObjectFit::Contain),
                )
        });
        PanelSection::new("Export")
            .action(add)
            .children(mixed)
            .child(div().flex().flex_col().gap(metrics::SPACE_1).children(rows))
            .child(
                Button::new("export-run", "Export")
                    .kind(ButtonKind::Default)
                    .on_click(move |_, _, cx| {
                        export_edits.commit(Write::command(ExportRun::default()), cx)
                    }),
            )
            .children(preview)
    }
}
