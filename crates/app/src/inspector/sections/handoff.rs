//! Handoff (Design mode, last): about the first selected layer, for
//! developers. Its dev status (None, Ready for dev, Completed) on top-level
//! frames, components and sections; its annotations, each a note with
//! pinned properties shown at their current values, to add, edit and
//! remove; and its code (CSS, HTML, React, SwiftUI or Compose, collapsed by
//! default) with Copy and Copy SVG, and for HTML and React Save to exports.
//! Code and annotation values are read through the
//! `layer.*` and `annotation.list` queries only when the layer or the file
//! changed since the last read.

use gpui::{
    App, ClipboardItem, Context, Entity, IntoElement, SharedString, Subscription, Window, div,
    prelude::*,
};
use misketch_core::{
    AnnotatedProperty, DevStatus, Document, LayoutMode, Node, NodeId, NodeKind, prototype,
};
use misketch_editor::{
    Targets,
    commands::{
        AnnotationAdd, AnnotationEntry, AnnotationList, AnnotationRemove, AnnotationSet,
        CodeExport, CodeFormat, DevStatusSet, LayerCompose, LayerCssQuery, LayerHtml, LayerReact,
        LayerSvg, LayerSwiftUi,
    },
};
use serde_json::Value;

use super::{Controls, labeled, row, side_popover};
use crate::{
    components::{
        Button, ButtonKind, Checkbox, Field, IconButton, PanelSection, Select,
        checkbox::CheckState, select::SelectEvent,
    },
    icons::Icon,
    inspector::{
        Edits, Inspection, Section, Write,
        bind::{Choice, Opt, Property},
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// The language the code shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Language {
    #[default]
    Css,
    Html,
    React,
    SwiftUi,
    Compose,
}

const LANGUAGES: [(Language, &str); 5] = [
    (Language::Css, "CSS"),
    (Language::Html, "HTML"),
    (Language::React, "React"),
    (Language::SwiftUi, "SwiftUI"),
    (Language::Compose, "Compose"),
];

/// The most lines of code the well shows, and characters of each.
const SHOWN_LINES: usize = 200;
const SHOWN_COLUMNS: usize = 200;

/// Code as read for one layer.
struct Code {
    language: Language,
    /// All of it, for Copy.
    text: String,
    /// What the well shows of it.
    lines: Vec<SharedString>,
    /// Lines past what the well shows.
    more: usize,
}

impl Code {
    fn new(language: Language, text: String) -> Self {
        let lines = text
            .lines()
            .take(SHOWN_LINES)
            .map(|line| match line.char_indices().nth(SHOWN_COLUMNS) {
                Some((cut, _)) => SharedString::from(format!("{}…", &line[..cut])),
                None => SharedString::from(line.to_string()),
            })
            .collect();
        let more = text.lines().count().saturating_sub(SHOWN_LINES);
        Self {
            language,
            text,
            lines,
            more,
        }
    }
}

/// Whether `node` takes a dev status: top-level frames, components,
/// component sets and sections, as `dev_status.set` accepts.
fn takes_status(document: &Document, node: &Node) -> bool {
    matches!(
        node.kind,
        NodeKind::Section | NodeKind::Component | NodeKind::ComponentSet
    ) || prototype::screen_of(document, node.id()) == Some(node.id())
}

/// The properties an annotation can pin on `node`.
fn annotatable(node: &Node) -> Vec<AnnotatedProperty> {
    use AnnotatedProperty::*;
    let mut properties = vec![
        Width,
        Height,
        Fill,
        Stroke,
        StrokeWeight,
        CornerRadius,
        Opacity,
        Effects,
    ];
    if node.layout.mode != LayoutMode::None {
        properties.extend([Layout, Gap, Padding]);
    }
    if node.kind == NodeKind::Text {
        properties.extend([FontFamily, FontSize, FontWeight, LineHeight, LetterSpacing]);
    }
    properties
}

fn property_name(property: AnnotatedProperty) -> &'static str {
    use AnnotatedProperty::*;
    match property {
        Width => "Width",
        Height => "Height",
        Fill => "Fill",
        Stroke => "Stroke",
        StrokeWeight => "Stroke weight",
        CornerRadius => "Radius",
        Opacity => "Opacity",
        Effects => "Effects",
        Layout => "Layout",
        Gap => "Gap",
        Padding => "Padding",
        FontFamily => "Font",
        FontSize => "Font size",
        FontWeight => "Weight",
        LineHeight => "Line height",
        LetterSpacing => "Letter spacing",
    }
}

/// A value from `annotation.list` as a short reading: numbers without
/// needless decimals, colors and names as they are, lists joined.
fn value_text(value: &Value) -> String {
    match value {
        Value::Null => "—".into(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => match number.as_f64() {
            Some(float) if float.fract() == 0.0 => format!("{float:.0}"),
            Some(float) => format!("{}", (float * 100.).round() / 100.),
            None => number.to_string(),
        },
        Value::String(text) => text.clone(),
        Value::Array(items) if items.is_empty() => "None".into(),
        Value::Array(items) => items.iter().map(value_text).collect::<Vec<_>>().join(", "),
        Value::Object(fields) => match fields.get("type").or_else(|| fields.get("unit")) {
            Some(kind) if fields.contains_key("value") => {
                format!("{} {}", value_text(&fields["value"]), value_text(kind))
            }
            Some(kind) => value_text(kind),
            None => fields
                .values()
                .map(value_text)
                .collect::<Vec<_>>()
                .join(" "),
        },
    }
}

/// What was read for one layer at one revision of the file.
struct Read {
    layer: NodeId,
    revision: u64,
    annotations: Vec<AnnotationEntry>,
    /// The code, when the code is open.
    code: Option<Code>,
    variables: Vec<(SharedString, SharedString)>,
}

/// The note editor: adding (no index) or editing annotation `index`.
struct NoteEditor {
    index: Option<usize>,
    text: Entity<Field>,
    available: Vec<AnnotatedProperty>,
    chosen: Vec<AnnotatedProperty>,
}

/// Handoff.
pub struct HandoffSection {
    edits: Edits,
    status: Choice<DevStatus>,
    has_status: bool,
    /// The first selected layer and the file's revision.
    layer: Option<(NodeId, u64)>,
    annotatable: Vec<AnnotatedProperty>,
    read: Option<Read>,
    code_open: bool,
    language: Language,
    languages: Entity<Select>,
    editor: Option<NoteEditor>,
    _choosing: Subscription,
}

impl Section for HandoffSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let status = Controls::new(edits, window, cx).select(
            vec![
                Opt::new(DevStatus::None, "None"),
                Opt::new(DevStatus::ReadyForDev, "Ready for dev"),
                Opt::new(DevStatus::Completed, "Completed"),
            ],
            Property::new(&["dev_status"], |node| Some(node.dev_status), |_, _| None).routed(
                |node, status| {
                    Some(Write::command(DevStatusSet {
                        layers: Targets::layers([node.id()]),
                        status: *status,
                    }))
                },
            ),
        );
        let languages = cx.new(|cx| Select::new(LANGUAGES.map(|(_, name)| name), Some(0), cx));
        let choosing = cx.subscribe(&languages, |section, _, event: &SelectEvent, cx| {
            let SelectEvent::Changed(index) = *event;
            if let Some((language, _)) = LANGUAGES.get(index) {
                section.set_language(*language, cx);
            }
        });
        Self {
            edits: edits.clone(),
            status,
            has_status: false,
            layer: None,
            annotatable: Vec::new(),
            read: None,
            code_open: false,
            language: Language::default(),
            languages,
            editor: None,
            _choosing: choosing,
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = &inspection.selection;
        let document = selection.document();
        self.status.show(inspection, cx);
        self.has_status = selection.all(|node| takes_status(document, node));
        let first = selection.first();
        self.layer = first.map(|node| (node.id(), document.revision()));
        self.annotatable = first.map(annotatable).unwrap_or_default();
        if first.is_none() {
            self.editor = None;
        }
        self.refresh_read(cx);
        cx.notify();
        first.is_some()
    }
}

impl HandoffSection {
    /// Reads the annotations (and the code, while it is open) again when
    /// the layer, the file, the language or the code's visibility changed.
    fn refresh_read(&mut self, cx: &mut Context<Self>) {
        let Some((layer, revision)) = self.layer else {
            self.read = None;
            return;
        };
        let wanted = self.code_open.then_some(self.language);
        if self.read.as_ref().is_some_and(|read| {
            read.layer == layer
                && read.revision == revision
                && read.code.as_ref().map(|code| code.language) == wanted
        }) {
            return;
        }
        let language = self.language;
        let code_open = self.code_open;
        self.read = Some(self.edits.session().update(cx, |session, cx| {
            let annotations = session
                .run(
                    AnnotationList {
                        layer: Some(layer),
                        page: None,
                    },
                    cx,
                )
                .unwrap_or_default();
            let mut variables = Vec::new();
            let code = code_open.then(|| {
                let text = match language {
                    Language::Css => {
                        session
                            .run(LayerCssQuery { layer: Some(layer) }, cx)
                            .map(|written| {
                                variables = written
                                    .variables
                                    .into_iter()
                                    .map(|(name, value)| (name.into(), value.into()))
                                    .collect();
                                written.css
                            })
                    }
                    Language::Html => session
                        .run(LayerHtml { layer: Some(layer) }, cx)
                        .map(|written| written.code),
                    Language::React => session
                        .run(LayerReact { layer: Some(layer) }, cx)
                        .map(|written| written.code),
                    Language::SwiftUi => session
                        .run(LayerSwiftUi { layer: Some(layer) }, cx)
                        .map(|snippet| snippet.code),
                    Language::Compose => session
                        .run(LayerCompose { layer: Some(layer) }, cx)
                        .map(|snippet| snippet.code),
                };
                Code::new(language, text.unwrap_or_else(|error| format!("// {error}")))
            });
            Read {
                layer,
                revision,
                annotations,
                code,
                variables,
            }
        }));
    }

    fn toggle_code(&mut self, cx: &mut Context<Self>) {
        self.code_open = !self.code_open;
        self.refresh_read(cx);
        cx.notify();
    }

    fn set_language(&mut self, language: Language, cx: &mut Context<Self>) {
        self.language = language;
        self.refresh_read(cx);
        cx.notify();
    }

    fn copy_code(&self, cx: &mut Context<Self>) {
        if let Some(code) = self.read.as_ref().and_then(|read| read.code.as_ref()) {
            cx.write_to_clipboard(ClipboardItem::new_string(code.text.clone()));
        }
    }

    /// Writes the layer's HTML or React, with its images, to the project's
    /// exports.
    fn save_code(&self, format: CodeFormat, cx: &mut Context<Self>) {
        let Some((layer, _)) = self.layer else {
            return;
        };
        self.edits.commit(
            Write::command(CodeExport {
                layers: Targets::layers([layer]),
                format,
                path: None,
            }),
            cx,
        );
    }

    fn copy_svg(&self, cx: &mut Context<Self>) {
        let Some((layer, _)) = self.layer else {
            return;
        };
        let result = self.edits.session().update(cx, |session, cx| {
            session.run(LayerSvg { layer: Some(layer) }, cx)
        });
        match result {
            Ok(markup) => cx.write_to_clipboard(ClipboardItem::new_string(markup.svg)),
            Err(error) => eprintln!("misketch: could not write SVG for layer {layer}: {error}"),
        }
    }

    /// Opens the note editor to add an annotation (`None`) or edit one.
    fn edit_note(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let existing = index.and_then(|index| {
            self.read
                .as_ref()?
                .annotations
                .iter()
                .find(|entry| entry.index == index)
        });
        let text = existing.map(|entry| entry.text.clone()).unwrap_or_default();
        let chosen = existing
            .map(|entry| {
                self.annotatable
                    .iter()
                    .copied()
                    .filter(|property| entry.values.contains_key(&property_key(*property)))
                    .collect()
            })
            .unwrap_or_default();
        let field = cx.new(|cx| Field::text("", text, window, cx).placeholder("Note", cx));
        self.editor = Some(NoteEditor {
            index,
            text: field,
            available: self.annotatable.clone(),
            chosen,
        });
        cx.notify();
    }

    fn save_note(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some((layer, _))) = (self.editor.take(), self.layer) else {
            return;
        };
        let text = editor.text.read(cx).typed(cx);
        let write = match editor.index {
            None => Write::command(AnnotationAdd {
                layers: Targets::selection(),
                text,
                properties: editor.chosen,
            }),
            Some(index) => Write::command(AnnotationSet {
                layers: Targets::layers([layer]),
                index,
                text: Some(text),
                properties: Some(editor.chosen),
            }),
        };
        self.edits.commit(write, cx);
        cx.notify();
    }

    fn render_editor(&self, editor: &NoteEditor, cx: &mut Context<Self>) -> gpui::AnyElement {
        let checks = editor.available.iter().map(|property| {
            let property = *property;
            let state = if editor.chosen.contains(&property) {
                CheckState::Checked
            } else {
                CheckState::Unchecked
            };
            Checkbox::new(("annotate", property as usize), state)
                .label(property_name(property))
                .on_toggle(cx.listener(move |section, _, _, cx| {
                    if let Some(editor) = &mut section.editor {
                        match editor.chosen.iter().position(|chosen| *chosen == property) {
                            Some(at) => {
                                editor.chosen.remove(at);
                            }
                            None => editor.chosen.push(property),
                        }
                    }
                    cx.notify();
                }))
        });
        let action = if editor.index.is_some() {
            "Save"
        } else {
            "Add"
        };
        div()
            .w(metrics::INSPECTOR_POPOVER_WIDTH)
            .p(metrics::SPACE_3)
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(editor.text.clone())
            .children(checks)
            .child(
                Button::new("save-annotation", action)
                    .kind(ButtonKind::Primary)
                    .on_click(cx.listener(|section, _, _, cx| section.save_note(cx))),
            )
            .into_any_element()
    }

    fn render_annotations(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let entries = self
            .read
            .as_ref()
            .map(|read| read.annotations.as_slice())
            .unwrap_or_default();
        let editing = self.editor.as_ref().map(|editor| editor.index);
        let popover = |section: &Self, cx: &mut Context<Self>, window: &mut Window| {
            section.editor.as_ref().map(|editor| {
                let content = section.render_editor(editor, cx);
                side_popover(
                    "annotation-editor",
                    content,
                    cx.listener(|section, _, _, cx| {
                        section.editor = None;
                        cx.notify();
                    }),
                    window,
                    cx,
                )
            })
        };
        let header = div()
            .relative()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child("Annotations"),
            )
            .child(
                IconButton::new("add-annotation", Icon::Plus, "Add annotation")
                    .active(editing == Some(None))
                    .on_click(
                        cx.listener(|section, _, window, cx| section.edit_note(None, window, cx)),
                    ),
            )
            .children(
                (editing == Some(None))
                    .then(|| popover(self, cx, window))
                    .flatten(),
            );
        let rows: Vec<_> = entries
            .iter()
            .map(|entry| {
                let index = entry.index;
                let chips = entry.values.iter().map(|(key, value)| {
                    let name = self
                        .annotatable
                        .iter()
                        .find(|property| property_key(**property) == *key)
                        .map_or(key.as_str(), |property| property_name(*property));
                    div()
                        .flex()
                        .gap(metrics::SPACE_1)
                        .px(metrics::SPACE_1)
                        .rounded(radius::R1)
                        .bg(colors.surface_active)
                        .type_style(TypeStyle::Label)
                        .child(div().text_color(colors.text_2).child(name.to_string()))
                        .child(div().text_color(colors.text).child(value_text(value)))
                });
                let edits = self.edits.clone();
                let layer = entry.layer;
                div()
                    .relative()
                    .flex()
                    .items_start()
                    .gap(metrics::SPACE_1)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(metrics::SPACE_1)
                            .child(
                                div()
                                    .type_style(TypeStyle::Ui)
                                    .text_color(colors.text)
                                    .child(entry.text.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(metrics::SPACE_1)
                                    .children(chips),
                            ),
                    )
                    .child(
                        IconButton::new(("edit-annotation", index), Icon::Settings, "Edit")
                            .active(editing == Some(Some(index)))
                            .on_click(cx.listener(move |section, _, window, cx| {
                                section.edit_note(Some(index), window, cx)
                            })),
                    )
                    .child(
                        IconButton::new(("remove-annotation", index), Icon::Minus, "Remove")
                            .on_click(move |_, _, cx| {
                                edits.commit(
                                    Write::command(AnnotationRemove {
                                        layers: Targets::layers([layer]),
                                        index: Some(index),
                                    }),
                                    cx,
                                )
                            }),
                    )
                    .children(
                        (editing == Some(Some(index)))
                            .then(|| popover(self, cx, window))
                            .flatten(),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(header)
            .children(rows)
    }

    fn render_code(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let (icon, tooltip) = if self.code_open {
            (Icon::ChevronDown, "Hide code")
        } else {
            (Icon::ChevronRight, "Show code")
        };
        let header = div()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child("Code"),
            )
            .child(
                IconButton::new("toggle-code", icon, tooltip)
                    .on_click(cx.listener(|section, _, _, cx| section.toggle_code(cx))),
            );
        let read = self.read.as_ref();
        let code = read
            .and_then(|read| read.code.as_ref())
            .filter(|_| self.code_open);
        let Some(code) = code else {
            return div().child(header);
        };
        let saves = match self.language {
            Language::Html => Some(CodeFormat::Html),
            Language::React => Some(CodeFormat::React),
            Language::Css | Language::SwiftUi | Language::Compose => None,
        };
        let more = (code.more > 0).then(|| {
            div()
                .text_color(colors.text_3)
                .child(format!("{} more lines", code.more))
        });
        let variables = read
            .map(|read| read.variables.as_slice())
            .unwrap_or_default();
        let variable_rows = variables.iter().map(|(name, value)| {
            div()
                .flex()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text)
                        .child(name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text_2)
                        .child(value.clone()),
                )
        });
        let copy_name = LANGUAGES
            .iter()
            .find(|(language, _)| *language == self.language)
            .map_or("Copy", |(_, name)| name);
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(header)
            .child(labeled("Language", self.languages.clone(), cx))
            .child(
                div()
                    .id("code")
                    .p(metrics::SPACE_2)
                    .rounded(radius::R2)
                    .bg(colors.surface_raised)
                    .border(metrics::HAIRLINE)
                    .border_color(colors.rule)
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text)
                    .children(code.lines.iter().map(|line| div().child(line.clone())))
                    .children(more),
            )
            .child(row([
                Button::new("copy-code", format!("Copy {copy_name}"))
                    .kind(ButtonKind::Default)
                    .on_click(cx.listener(|section, _, _, cx| section.copy_code(cx)))
                    .into_any_element(),
                Button::new("copy-svg", "Copy SVG")
                    .kind(ButtonKind::Default)
                    .on_click(cx.listener(|section, _, _, cx| section.copy_svg(cx)))
                    .into_any_element(),
            ]))
            .children(saves.map(|format| {
                Button::new("save-code", "Save to exports")
                    .kind(ButtonKind::Default)
                    .on_click(cx.listener(move |section, _, _, cx| section.save_code(format, cx)))
            }))
            .when(!variables.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(metrics::SPACE_1)
                        .type_style(TypeStyle::Label)
                        .children(variable_rows),
                )
            })
    }
}

/// The key `annotation.list` uses for a property's value.
fn property_key(property: AnnotatedProperty) -> String {
    serde_json::to_value(property)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

impl Render for HandoffSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self
            .has_status
            .then(|| labeled("Status", self.status.element("dev-status"), cx as &App));
        let annotations = self.render_annotations(window, cx);
        PanelSection::new("Handoff")
            .children(status)
            .child(annotations)
            .child(self.render_code(cx))
    }
}
