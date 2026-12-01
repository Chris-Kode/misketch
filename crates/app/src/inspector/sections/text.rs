//! Text: font family (a searchable picker; a family that is not installed
//! is marked with the warning treatment), weight and style from the
//! family's faces, size, line height (auto, px or %), letter spacing (px or
//! %), paragraph spacing, horizontal and vertical alignment, resizing,
//! decoration, case, and truncation with a line limit.
//!
//! Edits apply to whole text layers. Styling the range selected while
//! editing text in place goes through `text.set_style` with `start` and
//! `end`; it joins here once the canvas reports that range.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{
    BoundProperty, LetterSpacing, LineHeight, Node, NodeKind, PropertyTarget, StyleSlot, TextAlign,
    TextAutoResize, TextCase, TextDecoration, TextStyle, TextVerticalAlign,
    text::{
        Mixed,
        fonts::{self, FontFace},
    },
};
use std::rc::Rc;

use misketch_editor::{Properties, Targets, TextStyleArgs, commands::TextSetStyle};

use super::{
    Controls, cell, held_row, property_binding::PropertyBinding, row, side_popover,
    style_slot::StyleSlotControl, type_details::TypeDetails,
};
use crate::{
    components::{
        IconButton, PanelSection, Select,
        search_list::{SearchItem, SearchList, SearchListEvent},
        select::SelectEvent,
    },
    icons::Icon,
    inspector::{
        Edits, Inspection, Section, Selection, Shared, TextRange, Write,
        bind::{Choice, NumberControl, Opt, Property, Toggle},
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

pub(super) fn is_text(node: &Node) -> bool {
    node.kind == NodeKind::Text
}

/// A property of the text layers' style. It shows Mixed when the
/// characters shown (the range being edited, or the whole text) disagree.
pub(super) fn style<T: Clone + PartialEq + 'static>(
    edits: &Edits,
    read: impl Fn(&TextStyle) -> T + 'static,
    write: impl Fn(&Node, &T) -> TextStyleArgs + 'static,
) -> Property<T> {
    let write = Rc::new(write);
    let range_write = write.clone();
    let read = Rc::new(read);
    let varied = read.clone();
    let (shown, varying, routed) = (edits.clone(), edits.clone(), edits.clone());
    Property::new(
        &["text"],
        move |node| {
            let styles = shown_styles(node, shown.text_range());
            (is_text(node) && !styles.is_empty()).then(|| read(&styles[0]))
        },
        move |node, value| {
            Some(Properties {
                text_style: write(node, value),
                ..Properties::default()
            })
        },
    )
    .varying(move |node| {
        let styles = shown_styles(node, varying.text_range());
        matches!(
            Shared::of(styles.iter().map(|style| varied(style))),
            Some(Shared::Mixed)
        )
    })
    // While text is edited in place, a selected range takes the change.
    .routed(move |node, value| {
        let range = routed
            .text_range()
            .filter(|range| range.layer == node.id() && range.start < range.end)?;
        Some(Write::command(TextSetStyle {
            layers: Targets::layers([node.id()]),
            start: Some(range.start),
            end: Some(range.end),
            style: range_write(node, value),
            ..TextSetStyle::default()
        }))
    })
}

/// The styles the Text section shows for `node`, one per differently
/// styled run of characters: the runs of the range being edited in place
/// when it is in this layer, else of the whole text. A caret (an empty
/// range) shows the style typing there would get. Empty for layers that
/// are not text.
pub(super) fn shown_styles(node: &Node, range: Option<TextRange>) -> Vec<TextStyle> {
    if !is_text(node) {
        return Vec::new();
    }
    let text = &node.text;
    let bytes = match range.filter(|range| range.layer == node.id()) {
        Some(range) => range.bytes(&text.characters),
        None => 0..text.characters.len(),
    };
    if bytes.is_empty() {
        return vec![caret_style(node, bytes)];
    }
    let mut spans: Vec<_> = text
        .spans
        .iter()
        .filter(|span| span.start < bytes.end && span.end > bytes.start)
        .collect();
    spans.sort_by_key(|span| span.start);
    let mut styles: Vec<TextStyle> = Vec::new();
    let mut add = |style: &TextStyle| {
        if !styles.contains(style) {
            styles.push(style.clone());
        }
    };
    // Characters no span covers have the layer's own style.
    let mut covered = bytes.start;
    for span in spans {
        if span.start > covered {
            add(&text.style);
        }
        add(&span.style);
        covered = covered.max(span.end);
    }
    if covered < bytes.end {
        add(&text.style);
    }
    styles
}

/// `read` of every style shown across `selection` (see [`shown_styles`]).
pub(super) fn shown_across<T: PartialEq>(
    selection: &Selection,
    range: Option<TextRange>,
    read: impl Fn(&TextStyle) -> T,
) -> Option<Shared<T>> {
    Shared::of(
        selection
            .nodes()
            .iter()
            .flat_map(|node| shown_styles(node, range))
            .map(|style| read(&style)),
    )
}

/// The style text typed at `caret` (an empty range of bytes) would get.
fn caret_style(node: &Node, caret: std::ops::Range<usize>) -> TextStyle {
    let base = node.text.style.clone();
    let style = node.text.style_in(caret);
    fn pick<T: Clone>(value: &Mixed<T>, fallback: T) -> T {
        match value {
            Mixed::Same(value) => value.clone(),
            Mixed::Mixed => fallback,
        }
    }
    TextStyle {
        font_family: pick(&style.font_family, base.font_family.clone()),
        font_weight: pick(&style.font_weight, base.font_weight),
        italic: pick(&style.italic, base.italic),
        font_size: pick(&style.font_size, base.font_size),
        line_height: pick(&style.line_height, base.line_height),
        letter_spacing: pick(&style.letter_spacing, base.letter_spacing),
        paragraph_spacing: pick(&style.paragraph_spacing, base.paragraph_spacing),
        decoration: pick(&style.decoration, base.decoration),
        case: pick(&style.case, base.case),
        features: pick(&style.features, base.features.clone()),
        variations: pick(&style.variations, base.variations.clone()),
        paragraph_indent: pick(&style.paragraph_indent, base.paragraph_indent),
        list_spacing: pick(&style.list_spacing, base.list_spacing),
    }
}

/// The letter cases offered; small caps only for fonts that have them.
fn case_options(small_caps: bool) -> Vec<Opt<TextCase>> {
    let mut options = vec![
        Opt::new(TextCase::Original, "As typed"),
        Opt::new(TextCase::Upper, "Upper case"),
        Opt::new(TextCase::Lower, "Lower case"),
        Opt::new(TextCase::Title, "Title case"),
    ];
    if small_caps {
        options.push(Opt::new(TextCase::SmallCaps, "Small caps"));
        options.push(Opt::new(TextCase::AllSmallCaps, "All small caps"));
    }
    options
}

/// A layout setting of the text layers (alignment, resizing).
fn text_setting<T: Clone + PartialEq + 'static>(
    read: impl Fn(&Node) -> T + 'static,
    write: impl Fn(&T) -> Properties + 'static,
) -> Property<T> {
    Property::new(
        &["text", "size"],
        move |node| is_text(node).then(|| read(node)),
        move |_, value| Some(write(value)),
    )
}

/// How line height is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Auto,
    Pixels,
    Percent,
}

fn line_height_unit(height: LineHeight) -> Unit {
    match height {
        LineHeight::Auto => Unit::Auto,
        LineHeight::Px(_) => Unit::Pixels,
        LineHeight::Percent(_) => Unit::Percent,
    }
}

fn spacing_unit(spacing: LetterSpacing) -> Unit {
    match spacing {
        LetterSpacing::Px(_) => Unit::Pixels,
        LetterSpacing::Percent(_) => Unit::Percent,
    }
}

/// The name of a face, as Figma lists them ("Semi bold italic").
fn face_name(face: FontFace) -> SharedString {
    let weight = match face.weight {
        0..=149 => "Thin",
        150..=249 => "Extra light",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "Semi bold",
        650..=749 => "Bold",
        750..=849 => "Extra bold",
        _ => "Black",
    };
    match (face.italic, weight) {
        (true, "Regular") => "Italic".into(),
        (true, weight) => format!("{weight} italic").into(),
        (false, weight) => weight.into(),
    }
}

struct FaceSelect {
    faces: Vec<FontFace>,
    select: Entity<Select>,
    _events: Subscription,
}

/// Typography of text layers.
pub struct TextSection {
    edits: Edits,
    family: Option<Shared<String>>,
    picker: Option<(Entity<SearchList>, Subscription)>,
    face: Option<FaceSelect>,
    size: NumberControl,
    line_height_unit: Choice<Unit>,
    line_height: NumberControl,
    letter_spacing_unit: Choice<Unit>,
    letter_spacing: NumberControl,
    paragraph_spacing: NumberControl,
    align: Choice<TextAlign>,
    vertical_align: Choice<TextVerticalAlign>,
    auto_resize: Choice<TextAutoResize>,
    decoration: Choice<TextDecoration>,
    case: Choice<TextCase>,
    truncate: Toggle,
    max_lines: NumberControl,
    current_face: Option<FontFace>,
    style: StyleSlotControl<TextSection>,
    /// Binds the characters to a text property of the component.
    characters_property: PropertyBinding<TextSection>,
    /// Whether the shown fonts offer small caps.
    small_caps: bool,
    details: Entity<TypeDetails>,
    details_open: bool,
}

impl Section for TextSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let line_height_unit = Choice::segmented(
            vec![
                Opt::new(Unit::Auto, "Auto"),
                Opt::new(Unit::Pixels, "px"),
                Opt::new(Unit::Percent, "%"),
            ],
            style(
                edits,
                |style| line_height_unit(style.line_height),
                |node, unit| {
                    let size = node.text.style.font_size;
                    let pixels = match node.text.style.line_height {
                        LineHeight::Px(pixels) => pixels,
                        LineHeight::Percent(percent) => size * percent / 100.,
                        LineHeight::Auto => size * 1.2,
                    };
                    TextStyleArgs {
                        line_height: Some(match unit {
                            Unit::Auto => LineHeight::Auto,
                            Unit::Pixels => LineHeight::Px(pixels.round()),
                            Unit::Percent => LineHeight::Percent((pixels / size * 100.).round()),
                        }),
                        ..TextStyleArgs::default()
                    }
                },
            ),
            edits,
        );
        let letter_spacing_unit = Choice::segmented(
            vec![Opt::new(Unit::Pixels, "px"), Opt::new(Unit::Percent, "%")],
            style(
                edits,
                |style| spacing_unit(style.letter_spacing),
                |node, unit| {
                    let size = node.text.style.font_size;
                    let pixels = match node.text.style.letter_spacing {
                        LetterSpacing::Px(pixels) => pixels,
                        LetterSpacing::Percent(percent) => size * percent / 100.,
                    };
                    TextStyleArgs {
                        letter_spacing: Some(match unit {
                            Unit::Percent => LetterSpacing::Percent(pixels / size * 100.),
                            _ => LetterSpacing::Px(pixels),
                        }),
                        ..TextStyleArgs::default()
                    }
                },
            ),
            edits,
        );
        let align = Choice::segmented(
            vec![
                Opt::icon(TextAlign::Left, Icon::TextAlignLeft, "Align left"),
                Opt::icon(TextAlign::Center, Icon::TextAlignCenter, "Align center"),
                Opt::icon(TextAlign::Right, Icon::TextAlignRight, "Align right"),
                Opt::icon(TextAlign::Justified, Icon::TextAlignJustified, "Justify"),
            ],
            text_setting(
                |node| node.text.align,
                |align| Properties {
                    text_align: Some(*align),
                    ..Properties::default()
                },
            ),
            edits,
        );
        let vertical_align = Choice::segmented(
            vec![
                Opt::icon(TextVerticalAlign::Top, Icon::TextAlignTop, "Align top"),
                Opt::icon(
                    TextVerticalAlign::Center,
                    Icon::TextAlignMiddle,
                    "Align middle",
                ),
                Opt::icon(
                    TextVerticalAlign::Bottom,
                    Icon::TextAlignBottom,
                    "Align bottom",
                ),
            ],
            text_setting(
                |node| node.text.vertical_align,
                |align| Properties {
                    text_vertical_align: Some(*align),
                    ..Properties::default()
                },
            ),
            edits,
        );
        let truncate = Toggle::checkbox(
            "Truncate text",
            text_setting(
                |node| node.text.truncate,
                |truncate| Properties {
                    truncate: Some(*truncate),
                    ..Properties::default()
                },
            ),
            edits,
        );
        let mut controls = Controls::new(edits, window, cx);
        let size = controls.number_in(
            "Size",
            "",
            (1., f64::MAX),
            style(
                edits,
                |style| style.font_size,
                |_, size| TextStyleArgs {
                    font_size: Some(*size),
                    ..TextStyleArgs::default()
                },
            )
            .bindable(BoundProperty::FontSize),
        );
        let line_height = controls.number_in(
            "LH",
            "",
            (0., f64::MAX),
            style(
                edits,
                |style| match style.line_height {
                    LineHeight::Px(value) | LineHeight::Percent(value) => value,
                    LineHeight::Auto => f64::NAN,
                },
                |node, value| TextStyleArgs {
                    line_height: Some(match node.text.style.line_height {
                        LineHeight::Percent(_) => LineHeight::Percent(*value),
                        _ => LineHeight::Px(*value),
                    }),
                    ..TextStyleArgs::default()
                },
            )
            .bindable(BoundProperty::LineHeight),
        );
        let letter_spacing = controls.number_in(
            "LS",
            "",
            (f64::MIN, f64::MAX),
            style(
                edits,
                |style| match style.letter_spacing {
                    LetterSpacing::Px(value) | LetterSpacing::Percent(value) => value,
                },
                |node, value| TextStyleArgs {
                    letter_spacing: Some(match node.text.style.letter_spacing {
                        LetterSpacing::Px(_) => LetterSpacing::Px(*value),
                        LetterSpacing::Percent(_) => LetterSpacing::Percent(*value),
                    }),
                    ..TextStyleArgs::default()
                },
            )
            .bindable(BoundProperty::LetterSpacing),
        );
        let paragraph_spacing = controls.number_in(
            "PS",
            "",
            (0., f64::MAX),
            style(
                edits,
                |style| style.paragraph_spacing,
                |_, value| TextStyleArgs {
                    paragraph_spacing: Some(*value),
                    ..TextStyleArgs::default()
                },
            )
            .bindable(BoundProperty::ParagraphSpacing),
        );
        let auto_resize = controls.select(
            vec![
                Opt::new(TextAutoResize::WidthAndHeight, "Auto width"),
                Opt::new(TextAutoResize::Height, "Auto height"),
                Opt::new(TextAutoResize::Fixed, "Fixed size"),
            ],
            text_setting(
                |node| node.text.auto_resize,
                |mode| Properties {
                    text_auto_resize: Some(*mode),
                    ..Properties::default()
                },
            ),
        );
        let decoration = controls.select(
            vec![
                Opt::new(TextDecoration::None, "No decoration"),
                Opt::new(TextDecoration::Underline, "Underline"),
                Opt::new(TextDecoration::Strikethrough, "Strikethrough"),
            ],
            style(
                edits,
                |style| style.decoration,
                |_, decoration| TextStyleArgs {
                    text_decoration: Some(*decoration),
                    ..TextStyleArgs::default()
                },
            ),
        );
        let case = controls.select(
            case_options(false),
            style(
                edits,
                |style| style.case,
                |_, case| TextStyleArgs {
                    text_case: Some(*case),
                    ..TextStyleArgs::default()
                },
            ),
        );
        let max_lines = controls.number_in(
            "Lines",
            "",
            (0., f64::MAX),
            text_setting(
                |node| node.text.max_lines.map_or(0., f64::from),
                |lines| Properties {
                    max_lines: Some((*lines >= 1.).then_some(*lines as u32)),
                    ..Properties::default()
                },
            ),
        );
        Self {
            edits: edits.clone(),
            family: None,
            picker: None,
            face: None,
            size,
            line_height_unit,
            line_height,
            letter_spacing_unit,
            letter_spacing,
            paragraph_spacing,
            align,
            vertical_align,
            auto_resize,
            decoration,
            case,
            truncate,
            max_lines,
            current_face: None,
            style: StyleSlotControl::new(StyleSlot::Text, edits, |section| &mut section.style),
            small_caps: false,
            details: cx.new(|cx| TypeDetails::new(edits, window, cx)),
            details_open: false,
            characters_property: PropertyBinding::new(
                PropertyTarget::Characters,
                edits,
                |section| &mut section.characters_property,
            ),
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = &inspection.selection;
        let applies = selection.all(is_text);
        if !applies {
            self.picker = None;
            return false;
        }
        self.style.show(inspection);
        self.characters_property.show(selection);
        let range = self.edits.text_range();
        self.family = shown_across(selection, range, |style| style.font_family.clone());
        let face = shown_across(selection, range, |style| FontFace {
            weight: style.font_weight,
            italic: style.italic,
        });
        self.current_face = face.as_ref().and_then(|face| face.same().copied());
        self.show_faces(window, cx);
        self.size.show(inspection, window, cx);
        self.line_height_unit.show(inspection, cx);
        self.line_height.show(inspection, window, cx);
        self.letter_spacing_unit.show(inspection, cx);
        self.letter_spacing.show(inspection, window, cx);
        self.paragraph_spacing.show(inspection, window, cx);
        self.align.show(inspection, cx);
        self.vertical_align.show(inspection, cx);
        self.auto_resize.show(inspection, cx);
        self.decoration.show(inspection, cx);
        let small_caps = selection.nodes().iter().any(|node| {
            shown_styles(node, range).iter().any(|style| {
                fonts::has_small_caps(&style.font_family, style.font_weight, style.italic)
            })
        });
        if small_caps != self.small_caps {
            self.small_caps = small_caps;
            self.case.set_options(case_options(small_caps), cx);
        }
        self.case.show(inspection, cx);
        self.truncate.show(inspection);
        self.details
            .update(cx, |details, cx| details.show(inspection, window, cx));
        self.max_lines.show(inspection, window, cx);
        cx.notify();
        true
    }
}

impl TextSection {
    /// Offers the faces of the shown family, rebuilding the select only
    /// when the family's faces change.
    fn show_faces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let faces = match self.family.as_ref().and_then(Shared::same) {
            Some(family) => fonts::family(family)
                .map(|family| family.faces)
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let chosen = self
            .current_face
            .and_then(|current| faces.iter().position(|face| *face == current));
        match &self.face {
            Some(select) if select.faces == faces => {
                select
                    .select
                    .update(cx, |select, cx| select.set_selected(chosen, cx));
            }
            _ => {
                let names: Vec<SharedString> = faces.iter().copied().map(face_name).collect();
                let select = cx.new(|cx| Select::new(names, chosen, cx));
                let edits = self.edits.clone();
                let choices = faces.clone();
                let events = cx.subscribe_in(&select, window, move |_, _, event, _, cx| {
                    let SelectEvent::Changed(index) = event;
                    if let Some(face) = choices.get(*index).copied() {
                        let property = style(
                            &edits,
                            |style| (style.font_weight, style.italic),
                            |_, (weight, italic): &(u16, bool)| TextStyleArgs {
                                font_weight: Some(*weight),
                                italic: Some(*italic),
                                ..TextStyleArgs::default()
                            },
                        );
                        edits.commit(property.set((face.weight, face.italic)), cx);
                    }
                });
                self.face = Some(FaceSelect {
                    faces,
                    select,
                    _events: events,
                });
            }
        }
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            cx.notify();
            return;
        }
        let mut families: Vec<SharedString> = fonts::families()
            .iter()
            .map(|family| SharedString::from(family.name.clone()))
            .collect();
        families.sort();
        let current = self
            .family
            .as_ref()
            .and_then(Shared::same)
            .map(|family| SharedString::from(family.clone()));
        let items = families
            .iter()
            .map(|family| SearchItem {
                font: Some(family.clone()),
                checked: current.as_ref() == Some(family),
                ..SearchItem::new(family.clone())
            })
            .collect();
        let picker = cx.new(|cx| SearchList::new("Search fonts", items, window, cx));
        let edits = self.edits.clone();
        let events = cx.subscribe(&picker, move |section, _, event, cx| {
            let SearchListEvent::Chosen(index) = event;
            let Some(family) = families.get(*index).map(ToString::to_string) else {
                return;
            };
            let write: Write = style(
                &edits,
                |style| style.font_family.clone(),
                |_, family: &String| TextStyleArgs {
                    font_family: Some(family.clone()),
                    ..TextStyleArgs::default()
                },
            )
            .set(family);
            edits.commit(write, cx);
            section.picker = None;
            cx.notify();
        });
        self.picker = Some((picker, events));
        cx.notify();
    }

    fn render_family(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let (label, missing) = match &self.family {
            Some(Shared::Same(family)) => (
                SharedString::from(family.clone()),
                !fonts::is_available(family),
            ),
            _ => (SharedString::from("Mixed"), false),
        };
        let popover = self.picker.as_ref().map(|(picker, _)| {
            side_popover(
                "font-picker",
                div()
                    .w(metrics::INSPECTOR_POPOVER_WIDTH)
                    .p(metrics::SPACE_2)
                    .child(picker.clone()),
                cx.listener(|section, _, _, cx| {
                    section.picker = None;
                    cx.notify();
                }),
                window,
                cx,
            )
        });
        div()
            .relative()
            .child(
                div()
                    .id("font-family")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(metrics::SPACE_1)
                    .h(metrics::CONTROL_HEIGHT)
                    .pl(metrics::SPACE_2)
                    .pr(metrics::SPACE_1)
                    .rounded(radius::R2)
                    .bg(colors.surface_raised)
                    .border_1()
                    .border_color(if missing { colors.warning } else { colors.rule })
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text)
                    .cursor_pointer()
                    .hover(|style| style.border_color(colors.rule_strong))
                    .on_click(cx.listener(|section, _, window, cx| section.open_picker(window, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(metrics::SPACE_1)
                            .min_w_0()
                            .when(missing, |this| {
                                this.child(Icon::Warning.element().text_color(colors.warning))
                            })
                            .child(div().truncate().child(label)),
                    )
                    .child(Icon::ChevronDown.element().text_color(colors.text_2)),
            )
            .children(popover)
    }
}

impl Render for TextSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let face = self
            .face
            .as_ref()
            .map(|face| face.select.clone().into_any_element());
        let line_height_auto = self.line_height_unit.value() == Some(&Unit::Auto);
        let truncates = self.truncate.is_on();
        // A text style stands in for the typography; alignment, resizing
        // and truncation stay the layer's own.
        let styled = self.style.applied().is_some();
        let button = self.style.button(cx);
        let style = self.style.render(window, cx);
        let typography = (!styled).then(|| {
            let family = self.render_family(window, cx);
            div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .child(family)
                .child(held_row(
                    row(face.into_iter().chain([cell(self.size.field())])),
                    self.size.is_held(),
                ))
                .child(
                    row([self.line_height_unit.element("line-height-unit")])
                        .when(!line_height_auto, |this| {
                            this.child(div().flex_1().min_w_0().child(self.line_height.field()))
                        }),
                )
                .child(held_row(
                    row([
                        self.letter_spacing_unit.element("letter-spacing-unit"),
                        cell(self.letter_spacing.field()),
                    ]),
                    self.letter_spacing.is_held(),
                ))
                .child(row([
                    cell(self.paragraph_spacing.field()),
                    self.decoration.element("decoration"),
                ]))
                .child(row([self.case.element("case")]))
        });
        let mut section = PanelSection::new("Text");
        if let Some(apply) = self.characters_property.button(cx) {
            section = section.action(apply);
        }
        let details = self.details_open.then(|| {
            side_popover(
                "type-details",
                self.details.clone(),
                cx.listener(|section, _, _, cx| {
                    section.details_open = false;
                    cx.notify();
                }),
                window,
                cx,
            )
        });
        section = section.action(
            div()
                .relative()
                .child(
                    IconButton::new("type-details-button", Icon::Settings, "Type details")
                        .active(self.details_open)
                        .on_click(cx.listener(|section, _, _, cx| {
                            section.details_open = !section.details_open;
                            cx.notify();
                        })),
                )
                .children(details),
        );
        section
            .action(button)
            .children(self.characters_property.bound(cx))
            .children(style)
            .children(typography)
            .child(row([self.auto_resize.element("auto-resize")]))
            .child(row([
                self.align.element("text-align"),
                self.vertical_align.element("text-vertical-align"),
            ]))
            .child(
                row([self.truncate.element("truncate")]).when(truncates, |this| {
                    this.child(div().flex_1().min_w_0().child(self.max_lines.field()))
                }),
            )
    }
}
