//! Type details, a popover from the Text section's title row as Figma's,
//! in tabs. Basics: lists (none, bulleted, numbered, and the level),
//! paragraph indent and list spacing, hanging punctuation and lists,
//! vertical trim, and the link of the selected text. Features: the
//! OpenType features the font offers (each on, off or the font's default),
//! stylistic sets as numbered toggles. Axes: the variable font's axes as
//! sliders with fields. Everything applies to the range being edited in place,
//! or else to the whole of each selected layer.

use std::collections::BTreeMap;

use gpui::{App, Context, IntoElement, SharedString, Window, div, prelude::*};
use misketch_core::{
    Node,
    text::{AxisTag, FontAxis, FontFeature, LeadingTrim, ListKind, Mixed, RangeStyle, fonts},
};
use misketch_editor::{
    Targets, TextStyleArgs,
    commands::{TextChangeListLevel, TextSetLink, TextSetList, TextSetParagraphOptions},
};

use super::{
    Controls, labeled,
    text::{is_text, shown_across, shown_styles, style},
};
use crate::{
    components::{
        IconButton,
        segmented::Segmented,
        slider::{Slider, SliderEvent},
    },
    icons::Icon,
    inspector::{
        Edits, Inspection, Selection, Shared, TextRange, Write,
        bind::{Choice, NumberControl, Opt, Property, TextControl, Toggle},
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// The characters shown for `node`: the range edited in place, when it is
/// in this layer, else the whole text; as character indices for commands
/// (`None` for the whole text) and the style of those characters.
fn shown_range(node: &Node, range: Option<TextRange>) -> (Option<(usize, usize)>, RangeStyle) {
    let text = &node.text;
    match range.filter(|range| range.layer == node.id()) {
        Some(range) => (
            Some((range.start, range.end)),
            text.style_in(range.bytes(&text.characters)),
        ),
        None => (None, text.style_in(0..text.characters.len())),
    }
}

/// A part of the characters' paragraph-level settings (list, link) read
/// from their range style: Mixed when they disagree within a layer.
fn ranged<T: Clone + PartialEq + Default + 'static>(
    edits: &Edits,
    read: fn(&RangeStyle) -> Mixed<T>,
    write: impl Fn(&Node, Option<(usize, usize)>, &T) -> Write + 'static,
) -> Property<T> {
    let (shown, varying, routed) = (edits.clone(), edits.clone(), edits.clone());
    Property::new(
        &["text"],
        move |node| {
            is_text(node).then(|| match read(&shown_range(node, shown.text_range()).1) {
                Mixed::Same(value) => value,
                Mixed::Mixed => T::default(),
            })
        },
        |_, _| None,
    )
    .varying(move |node| {
        is_text(node)
            && matches!(
                read(&shown_range(node, varying.text_range()).1),
                Mixed::Mixed
            )
    })
    .routed(move |node, value| {
        let (range, _) = shown_range(node, routed.text_range());
        Some(write(node, range, value))
    })
}

/// A layer-wide paragraph option, set with `text.set_paragraph_options`.
fn paragraph_option<T: Clone + PartialEq + 'static>(
    read: fn(&Node) -> T,
    write: fn(&T) -> TextSetParagraphOptions,
) -> Property<T> {
    Property::new(
        &["text"],
        move |node| is_text(node).then(|| read(node)),
        |_, _| None,
    )
    .routed(move |node, value| {
        Some(Write::command(TextSetParagraphOptions {
            layers: Targets::layers([node.id()]),
            ..write(value)
        }))
    })
}

/// A feature as people know it.
fn feature_name(feature: FontFeature) -> String {
    use FontFeature::*;
    match feature {
        Ligatures => "Ligatures".into(),
        DiscretionaryLigatures => "Rare ligatures".into(),
        ContextualAlternates => "Contextual alternates".into(),
        TabularFigures => "Tabular numbers".into(),
        ProportionalFigures => "Proportional numbers".into(),
        LiningFigures => "Lining numbers".into(),
        OldstyleFigures => "Old-style numbers".into(),
        Fractions => "Fractions".into(),
        Superscript => "Superscript".into(),
        Subscript => "Subscript".into(),
        Ordinals => "Ordinals".into(),
        SlashedZero => "Slashed zero".into(),
        CaseSensitiveForms => "Case-sensitive forms".into(),
        StylisticSet(_) => format!("Stylistic set {feature}"),
    }
}

/// Which tab of the popover shows.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Basics,
    Features,
    Axes,
}

/// A stylistic set: on, or the font's default.
struct SetToggle {
    number: u8,
    property: Property<Option<bool>>,
    on: bool,
}

struct AxisRow {
    axis: FontAxis,
    property: Property<f64>,
    field: NumberControl,
    /// The value the slider shows, when the text agrees on one.
    value: Option<f64>,
}

/// The type details popover.
pub struct TypeDetails {
    edits: Edits,
    list: Choice<Option<ListKind>>,
    /// The list level of the shown paragraphs, counted from 1.
    level: Option<u32>,
    paragraph_indent: NumberControl,
    list_spacing: NumberControl,
    hanging_punctuation: Toggle,
    hanging_list: Toggle,
    trim: Choice<LeadingTrim>,
    tab: Tab,
    /// The fonts' features, stylistic sets apart.
    offered: Vec<FontFeature>,
    features: Vec<(FontFeature, Choice<Option<bool>>)>,
    sets: Vec<SetToggle>,
    axes: Vec<AxisRow>,
    link: TextControl,
    show_link: bool,
}

impl TypeDetails {
    /// The popover's controls, writing through `edits`.
    pub fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = Choice::segmented(
            vec![
                Opt::new(None, "None"),
                Opt::new(Some(ListKind::Bulleted), "Bullets"),
                Opt::new(Some(ListKind::Numbered), "Numbers"),
            ],
            ranged(
                edits,
                |style| match &style.list {
                    Mixed::Same(list) => Mixed::Same(list.map(|list| list.kind)),
                    Mixed::Mixed => Mixed::Mixed,
                },
                |node, range, kind| {
                    Write::command(TextSetList {
                        layers: Targets::layers([node.id()]),
                        kind: *kind,
                        start: range.map(|range| range.0),
                        end: range.map(|range| range.1),
                    })
                },
            ),
            edits,
        );
        let hanging_punctuation = Toggle::checkbox(
            "Hanging punctuation",
            paragraph_option(
                |node| node.text.hanging_punctuation,
                |value| TextSetParagraphOptions {
                    hanging_punctuation: Some(*value),
                    ..TextSetParagraphOptions::default()
                },
            ),
            edits,
        );
        let hanging_list = Toggle::checkbox(
            "Hanging lists",
            paragraph_option(
                |node| node.text.hanging_list,
                |value| TextSetParagraphOptions {
                    hanging_list: Some(*value),
                    ..TextSetParagraphOptions::default()
                },
            ),
            edits,
        );
        let trim = Choice::segmented(
            vec![
                Opt::new(LeadingTrim::None, "Standard"),
                Opt::new(LeadingTrim::CapHeight, "Cap height"),
            ],
            paragraph_option(
                |node| node.text.leading_trim,
                |trim| TextSetParagraphOptions {
                    leading_trim: Some(*trim),
                    ..TextSetParagraphOptions::default()
                },
            ),
            edits,
        );
        let mut controls = Controls::new(edits, window, cx);
        let paragraph_indent = controls.number_in(
            "",
            "",
            (0., f64::MAX),
            style(
                edits,
                |style| style.paragraph_indent,
                |_, indent| TextStyleArgs {
                    paragraph_indent: Some(indent.max(0.)),
                    ..TextStyleArgs::default()
                },
            ),
        );
        let list_spacing = controls.number_in(
            "",
            "",
            (0., f64::MAX),
            style(
                edits,
                |style| style.list_spacing,
                |_, spacing| TextStyleArgs {
                    list_spacing: Some(spacing.max(0.)),
                    ..TextStyleArgs::default()
                },
            ),
        );
        let link = controls.text(
            "",
            ranged(
                edits,
                |style| match &style.link {
                    Mixed::Same(link) => {
                        Mixed::Same(SharedString::from(link.clone().unwrap_or_default()))
                    }
                    Mixed::Mixed => Mixed::Mixed,
                },
                |node, range, url: &SharedString| {
                    // An empty field removes the link.
                    let url = url.trim();
                    Write::command(TextSetLink {
                        layers: Targets::layers([node.id()]),
                        url: (!url.is_empty()).then(|| url.to_string()),
                        start: range.map(|range| range.0),
                        end: range.map(|range| range.1),
                    })
                },
            ),
        );
        Self {
            edits: edits.clone(),
            list,
            level: None,
            paragraph_indent,
            list_spacing,
            hanging_punctuation,
            hanging_list,
            trim,
            tab: Tab::default(),
            offered: Vec::new(),
            features: Vec::new(),
            sets: Vec::new(),
            axes: Vec::new(),
            link,
            show_link: false,
        }
    }

    /// Brings the popover up to date: the features and axes follow the
    /// font of the first selected text.
    pub fn show(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut Context<Self>) {
        let selection = &inspection.selection;
        let range = self.edits.text_range();
        self.list.show(inspection, cx);
        self.level = list_level(selection, range);
        self.paragraph_indent.show(inspection, window, cx);
        self.list_spacing.show(inspection, window, cx);
        self.hanging_punctuation.show(inspection);
        self.hanging_list.show(inspection);
        self.trim.show(inspection, cx);
        let font = selection
            .nodes()
            .iter()
            .find_map(|node| shown_styles(node, range).into_iter().next());
        let (features, axes) = match &font {
            Some(font) => (
                fonts::features(&font.font_family, font.font_weight, font.italic),
                fonts::axes(&font.font_family),
            ),
            None => (Vec::new(), Vec::new()),
        };
        if features != self.offered {
            let mut controls = Controls::new(&self.edits, window, cx);
            let (sets, others): (Vec<FontFeature>, Vec<FontFeature>) = features
                .iter()
                .copied()
                .partition(|feature| matches!(feature, FontFeature::StylisticSet(_)));
            self.features = others
                .into_iter()
                .map(|feature| (feature, feature_choice(&mut controls, &self.edits, feature)))
                .collect();
            self.sets = sets
                .into_iter()
                .filter_map(|feature| match feature {
                    FontFeature::StylisticSet(number) => Some(SetToggle {
                        number,
                        property: feature_property(&self.edits, feature),
                        on: false,
                    }),
                    _ => None,
                })
                .collect();
            self.offered = features;
        }
        for (_, choice) in &mut self.features {
            choice.show(inspection, cx);
        }
        for set in &mut self.sets {
            let feature = FontFeature::StylisticSet(set.number);
            set.on = matches!(
                shown_across(selection, range, |style| style
                    .features
                    .get(&feature)
                    .copied()),
                Some(Shared::Same(Some(true)))
            );
        }
        if self.tab == Tab::Axes && self.axes.is_empty() {
            self.tab = Tab::Basics;
        }
        if axes.len() != self.axes.len()
            || axes
                .iter()
                .zip(&self.axes)
                .any(|(axis, row)| *axis != row.axis)
        {
            let mut controls = Controls::new(&self.edits, window, cx);
            self.axes = axes
                .into_iter()
                .map(|axis| axis_row(&mut controls, &self.edits, axis))
                .collect();
        }
        for row in &mut self.axes {
            row.field.show(inspection, window, cx);
            let (tag, default) = (row.axis.tag, row.axis.default);
            row.value = shown_across(selection, range, |style| {
                style.variations.get(&tag).copied().unwrap_or(default)
            })
            .and_then(|value| value.same().copied());
        }
        self.link.show(inspection, window, cx);
        self.show_link = range.is_some()
            || selection
                .nodes()
                .iter()
                .any(|node| node.text.spans.iter().any(|span| span.link.is_some()));
        cx.notify();
    }

    fn change_level(&self, delta: i32, cx: &mut App) {
        let range = self.edits.text_range();
        let write = Write::steps(move |start, session, cx| {
            for node in start.nodes().iter().filter(|node| is_text(node)) {
                let (range, _) = shown_range(node, range);
                let _ = session.run(
                    TextChangeListLevel {
                        layers: Targets::layers([node.id()]),
                        delta,
                        start: range.map(|range| range.0),
                        end: range.map(|range| range.1),
                    },
                    cx,
                );
            }
        });
        self.edits.commit(write, cx);
    }
}

/// The list level the shown paragraphs agree on, counted from 1.
fn list_level(selection: &Selection, range: Option<TextRange>) -> Option<u32> {
    let levels =
        selection
            .nodes()
            .iter()
            .filter(|node| is_text(node))
            .map(|node| match shown_range(node, range).1.list {
                Mixed::Same(Some(list)) => Some(list.level + 1),
                _ => None,
            });
    Shared::of(levels)?.same().copied().flatten()
}

/// A feature on (`Some(true)`), off, or at the font's default (`None`).
fn feature_property(edits: &Edits, feature: FontFeature) -> Property<Option<bool>> {
    style(
        edits,
        move |style| style.features.get(&feature).copied(),
        move |_, value| TextStyleArgs {
            features: Some(BTreeMap::from([(feature, *value)])),
            ..TextStyleArgs::default()
        },
    )
}

fn feature_choice<V: 'static>(
    controls: &mut Controls<'_, '_, V>,
    edits: &Edits,
    feature: FontFeature,
) -> Choice<Option<bool>> {
    controls.select(
        vec![
            Opt::new(None, "Default"),
            Opt::new(Some(true), "On"),
            Opt::new(Some(false), "Off"),
        ],
        feature_property(edits, feature),
    )
}

fn axis_row<V: 'static>(
    controls: &mut Controls<'_, '_, V>,
    edits: &Edits,
    axis: FontAxis,
) -> AxisRow {
    let (tag, default): (AxisTag, f64) = (axis.tag, axis.default);
    let property = style(
        edits,
        move |style| style.variations.get(&tag).copied().unwrap_or(default),
        move |_, value| TextStyleArgs {
            variations: Some(BTreeMap::from([(tag, Some(*value))])),
            ..TextStyleArgs::default()
        },
    );
    let field = controls.number_in("", "", (axis.min, axis.max), property.clone());
    AxisRow {
        axis,
        property,
        field,
        value: None,
    }
}

impl Render for TypeDetails {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let heading = |text: &'static str| {
            div()
                .pt(metrics::SPACE_1)
                .type_style(TypeStyle::Label)
                .text_color(colors.text_2)
                .child(text)
        };
        let level = self.level.map(|level| {
            labeled(
                "Level",
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .child(
                        IconButton::new("list-outdent", Icon::ChevronLeft, "Outdent").on_click(
                            cx.listener(|details, _, _, cx| details.change_level(-1, cx)),
                        ),
                    )
                    .child(
                        div()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text)
                            .child(SharedString::from(level.to_string())),
                    )
                    .child(
                        IconButton::new("list-indent", Icon::ChevronRight, "Indent")
                            .on_click(cx.listener(|details, _, _, cx| details.change_level(1, cx))),
                    ),
                cx,
            )
        });
        let features: Vec<_> = self
            .features
            .iter()
            .enumerate()
            .map(|(index, (feature, choice))| {
                feature_row(
                    feature_name(*feature),
                    choice.element(("feature", index)),
                    cx,
                )
            })
            .collect();
        let axes: Vec<_> = self
            .axes
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_axis(index, row, cx))
            .collect();
        let tabs = {
            let mut tabs = Segmented::new("type-details-tabs")
                .label("Basics")
                .label("Features");
            if !self.axes.is_empty() {
                tabs = tabs.label("Axes");
            }
            tabs.selected(Some(self.tab as usize))
                .on_change(cx.listener(|details, index: &usize, _, cx| {
                    details.tab = match index {
                        1 => Tab::Features,
                        2 => Tab::Axes,
                        _ => Tab::Basics,
                    };
                    cx.notify();
                }))
        };
        let content = match self.tab {
            Tab::Basics => div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .child(heading("List"))
                .child(self.list.element("list-kind"))
                .children(level)
                .child(labeled("Indent", self.paragraph_indent.field(), cx))
                .child(labeled("List gap", self.list_spacing.field(), cx))
                .child(self.hanging_punctuation.element("hanging-punctuation"))
                .child(self.hanging_list.element("hanging-list"))
                .child(heading("Vertical trim"))
                .child(self.trim.element("vertical-trim"))
                .when(self.show_link, |this| {
                    this.child(heading("Link")).child(self.link.field())
                }),
            Tab::Features => div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .children(features)
                .when(!self.sets.is_empty(), |this| {
                    this.child(heading("Stylistic sets"))
                        .child(self.render_sets(cx))
                })
                .when(self.features.is_empty() && self.sets.is_empty(), |this| {
                    this.child(
                        div()
                            .type_style(TypeStyle::Ui)
                            .text_color(colors.text_2)
                            .child("This font offers no features."),
                    )
                }),
            Tab::Axes => div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .children(axes),
        };
        div()
            .w(metrics::INSPECTOR_POPOVER_WIDTH)
            .p(metrics::SPACE_3)
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(tabs)
            .child(content)
    }
}

impl TypeDetails {
    /// The stylistic sets as numbered toggles, pressed while on.
    fn render_sets(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = *Theme::of(cx).colors();
        div()
            .flex()
            .flex_wrap()
            .gap(metrics::SPACE_1)
            .children(self.sets.iter().map(|set| {
                let (edits, property, on) = (self.edits.clone(), set.property.clone(), set.on);
                div()
                    .id(("stylistic-set", set.number as usize))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(metrics::CONTROL_HEIGHT)
                    .px(metrics::SPACE_2)
                    .rounded(radius::R2)
                    .border(metrics::HAIRLINE)
                    .border_color(colors.rule)
                    .when(on, |this| this.bg(colors.surface_active))
                    .hover(|style| style.bg(colors.surface_hover))
                    .cursor_pointer()
                    .type_style(TypeStyle::Value)
                    .text_color(colors.text)
                    .child(SharedString::from(format!("{:02}", set.number)))
                    .on_click(move |_, _, cx| edits.commit(property.set((!on).then_some(true)), cx))
            }))
    }

    fn render_axis(&self, index: usize, row: &AxisRow, cx: &mut Context<Self>) -> gpui::Div {
        let colors = *Theme::of(cx).colors();
        let axis = &row.axis;
        let span = (axis.max - axis.min).max(f64::EPSILON);
        let fraction =
            row.value
                .map_or(0., |value| ((value - axis.min) / span).clamp(0., 1.)) as f32;
        let (edits, property, min) = (self.edits.clone(), row.property.clone(), axis.min);
        let slider = Slider::new(("axis-slider", index), fraction)
            .thumb_color(colors.text)
            .on_event(move |event, window, cx| match *event {
                SliderEvent::Moved { value, .. } => {
                    let value = (min + f64::from(value) * span).round();
                    edits.preview(property.set(value), window, cx)
                }
                SliderEvent::Released => edits.finish(cx),
                SliderEvent::Cancelled => edits.cancel(cx),
            });
        let name = if axis.name.is_empty() {
            axis.tag.to_string()
        } else {
            axis.name.clone()
        };
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .child(labeled(name, row.field.field(), cx))
            .child(slider)
    }
}

/// A feature's name taking the room it needs, its choice beside it.
fn feature_row(name: String, control: impl IntoElement, cx: &App) -> gpui::Div {
    let colors = *Theme::of(cx).colors();
    div()
        .flex()
        .items_center()
        .gap(metrics::SPACE_2)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text_2)
                .child(name),
        )
        .child(div().flex_1().min_w_0().child(control))
}
