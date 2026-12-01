//! Stroke: the stroke paints, then weight and alignment, per-side weights
//! for rectangles and frames, dashes, caps, joins, and start and end
//! markers for open paths.

use gpui::{Context, IntoElement, Window, div, prelude::*};
use misketch_core::{
    BoundProperty, Node, NodeKind, SideWeights, StrokeAlign, StrokeCap, StrokeJoin, StrokeMarker,
    StrokeStyle, StyleSlot,
};
use misketch_editor::{Properties, StrokeArgs};

use super::{
    Controls, cell, held_row,
    paints::{PaintList, PaintsEditor},
    row,
    style_slot::StyleSlotControl,
};
use crate::{
    components::{IconButton, PanelSection},
    icons::Icon,
    inspector::{
        Edits, Inspection, Section,
        bind::{Choice, NumberControl, Opt, Property},
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

const SIDE_KINDS: [NodeKind; 4] = [
    NodeKind::Rectangle,
    NodeKind::Frame,
    NodeKind::Component,
    NodeKind::Instance,
];

const MARKERS: [(StrokeMarker, &str); 6] = [
    (StrokeMarker::None, "None"),
    (StrokeMarker::LineArrow, "Line arrow"),
    (StrokeMarker::TriangleArrow, "Triangle arrow"),
    (StrokeMarker::ReversedTriangle, "Reversed triangle"),
    (StrokeMarker::CircleArrow, "Circle arrow"),
    (StrokeMarker::DiamondArrow, "Diamond arrow"),
];

fn style(args: StrokeArgs) -> Option<Properties> {
    Some(Properties {
        stroke: Some(args),
        ..Properties::default()
    })
}

/// A stroke setting of every layer that can have a stroke.
fn setting<T: Clone + PartialEq + 'static>(
    read: impl Fn(&StrokeStyle) -> T + 'static,
    write: impl Fn(&T) -> StrokeArgs + 'static,
) -> Property<T> {
    Property::new(
        &["stroke"],
        move |node| PaintList::Strokes.of(node).map(|_| read(&node.stroke)),
        move |_, value| style(write(value)),
    )
}

fn is_open_path(node: &Node) -> bool {
    matches!(node.kind, NodeKind::Line | NodeKind::Vector)
}

fn side(index: usize) -> Property<f64> {
    Property::new(
        &["stroke"],
        move |node| {
            SIDE_KINDS.contains(&node.kind).then(|| {
                let sides = sides_of(&node.stroke);
                [sides.top, sides.right, sides.bottom, sides.left][index]
            })
        },
        move |node, weight| {
            let mut sides = sides_of(&node.stroke);
            let weight = weight.max(0.);
            match index {
                0 => sides.top = weight,
                1 => sides.right = weight,
                2 => sides.bottom = weight,
                _ => sides.left = weight,
            }
            style(StrokeArgs {
                sides: Some(Some(sides)),
                ..StrokeArgs::default()
            })
        },
    )
}

fn sides_of(stroke: &StrokeStyle) -> SideWeights {
    stroke.side_weights.unwrap_or(SideWeights {
        top: stroke.weight,
        right: stroke.weight,
        bottom: stroke.weight,
        left: stroke.weight,
    })
}

/// Stroke paints and settings.
pub struct StrokeSection {
    paints: PaintsEditor<StrokeSection>,
    style: StyleSlotControl<StrokeSection>,
    weight: NumberControl,
    align: Choice<StrokeAlign>,
    sides: [NumberControl; 4],
    dash: NumberControl,
    gap: NumberControl,
    cap: Choice<StrokeCap>,
    join: Choice<StrokeJoin>,
    start_marker: Choice<StrokeMarker>,
    end_marker: Choice<StrokeMarker>,
    sides_expanded: bool,
    has_sides: bool,
    has_markers: bool,
}

impl Section for StrokeSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut controls = Controls::new(edits, window, cx);
        let weight = controls.number_in(
            "W",
            "",
            (0., f64::MAX),
            setting(
                |stroke| stroke.weight,
                |weight| StrokeArgs {
                    weight: Some(*weight),
                    sides: Some(None),
                    ..StrokeArgs::default()
                },
            )
            .bindable(BoundProperty::StrokeWeight),
        );
        let align = controls.select(
            vec![
                Opt::new(StrokeAlign::Inside, "Inside"),
                Opt::new(StrokeAlign::Center, "Center"),
                Opt::new(StrokeAlign::Outside, "Outside"),
            ],
            setting(
                |stroke| stroke.align,
                |align| StrokeArgs {
                    align: Some(*align),
                    ..StrokeArgs::default()
                },
            ),
        );
        let sides = [("T", 0), ("R", 1), ("B", 2), ("L", 3)]
            .map(|(label, index)| controls.number_in(label, "", (0., f64::MAX), side(index)));
        let dash = controls.number_in(
            "D",
            "",
            (0., f64::MAX),
            setting(
                |stroke| stroke.dashes.first().copied().unwrap_or(0.),
                |dash| StrokeArgs {
                    dashes: Some(if *dash > 0. {
                        vec![*dash, *dash]
                    } else {
                        Vec::new()
                    }),
                    ..StrokeArgs::default()
                },
            ),
        );
        let gap = Property::new(
            &["stroke"],
            |node| {
                PaintList::Strokes.of(node)?;
                let dashes = &node.stroke.dashes;
                Some(dashes.get(1).or(dashes.first()).copied().unwrap_or(0.))
            },
            |node, gap| {
                let dash = node.stroke.dashes.first().copied().unwrap_or(0.);
                let dash = if dash > 0. { dash } else { *gap };
                style(StrokeArgs {
                    dashes: Some(if dash > 0. {
                        vec![dash, gap.max(0.)]
                    } else {
                        Vec::new()
                    }),
                    ..StrokeArgs::default()
                })
            },
        );
        let gap = controls.number_in("G", "", (0., f64::MAX), gap);
        let cap = controls.select(
            vec![
                Opt::new(StrokeCap::Butt, "Butt cap"),
                Opt::new(StrokeCap::Round, "Round cap"),
                Opt::new(StrokeCap::Square, "Square cap"),
            ],
            setting(
                |stroke| stroke.cap,
                |cap| StrokeArgs {
                    cap: Some(*cap),
                    ..StrokeArgs::default()
                },
            ),
        );
        let join = controls.select(
            vec![
                Opt::new(StrokeJoin::Miter, "Miter join"),
                Opt::new(StrokeJoin::Bevel, "Bevel join"),
                Opt::new(StrokeJoin::Round, "Round join"),
            ],
            setting(
                |stroke| stroke.join,
                |join| StrokeArgs {
                    join: Some(*join),
                    ..StrokeArgs::default()
                },
            ),
        );
        let marker = |start: bool| {
            Property::new(
                &["stroke"],
                move |node: &Node| {
                    is_open_path(node).then_some(if start {
                        node.stroke.start_marker
                    } else {
                        node.stroke.end_marker
                    })
                },
                move |_, marker| {
                    style(if start {
                        StrokeArgs {
                            start_marker: Some(*marker),
                            ..StrokeArgs::default()
                        }
                    } else {
                        StrokeArgs {
                            end_marker: Some(*marker),
                            ..StrokeArgs::default()
                        }
                    })
                },
            )
        };
        let markers = || {
            MARKERS
                .iter()
                .map(|(marker, name)| Opt::new(*marker, *name))
                .collect()
        };
        let start_marker = controls.select(markers(), marker(true));
        let end_marker = controls.select(markers(), marker(false));
        Self {
            paints: PaintsEditor::new(PaintList::Strokes, edits, |section| &mut section.paints),
            style: StyleSlotControl::new(StyleSlot::Strokes, edits, |section| &mut section.style),
            weight,
            align,
            sides,
            dash,
            gap,
            cap,
            join,
            start_marker,
            end_marker,
            sides_expanded: false,
            has_sides: false,
            has_markers: false,
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let applies = self.paints.show(inspection, window, cx);
        self.style.show(inspection);
        self.weight.show(inspection, window, cx);
        self.align.show(inspection, cx);
        let mut has_sides = true;
        for side in &mut self.sides {
            has_sides &= side.show(inspection, window, cx);
        }
        self.has_sides = has_sides && inspection.selection.all_kinds(&SIDE_KINDS);
        self.dash.show(inspection, window, cx);
        self.gap.show(inspection, window, cx);
        self.cap.show(inspection, cx);
        self.join.show(inspection, cx);
        self.has_markers =
            self.start_marker.show(inspection, cx) && inspection.selection.all(is_open_path);
        self.end_marker.show(inspection, cx);
        cx.notify();
        applies
    }
}

impl StrokeSection {
    fn label(text: &'static str, cx: &Context<Self>) -> impl IntoElement {
        div()
            .type_style(TypeStyle::Label)
            .text_color(Theme::of(cx).colors().text_2)
            .child(text)
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let expanded = self.sides_expanded;
        let weight_row = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .child(
                row([
                    self.align.element("stroke-align"),
                    cell(self.weight.field()),
                ])
                .flex_1(),
            )
            .when(self.has_sides, |this| {
                this.child(
                    IconButton::new("stroke-sides", Icon::Constraints, "Individual sides")
                        .active(expanded)
                        .on_click(cx.listener(|section, _, _, cx| {
                            section.sides_expanded = !section.sides_expanded;
                            cx.notify();
                        })),
                )
            });
        let [top, right, bottom, left] = &self.sides;
        let sides = (expanded && self.has_sides).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .child(held_row(
                    row([cell(top.field()), cell(right.field())]),
                    top.is_held() || right.is_held(),
                ))
                .child(row([cell(bottom.field()), cell(left.field())]))
        });
        let markers = self.has_markers.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(metrics::SPACE_1)
                .child(Self::label("Start and end", cx))
                .child(row([
                    self.start_marker.element("start-marker"),
                    self.end_marker.element("end-marker"),
                ]))
        });
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(held_row(weight_row, self.weight.is_held()))
            .children(sides)
            .child(Self::label("Dashes", cx))
            .child(held_row(
                row([cell(self.dash.field()), cell(self.gap.field())]),
                self.dash.is_held() || self.gap.is_held(),
            ))
            .child(row([
                self.cap.element("stroke-cap"),
                self.join.element("stroke-join"),
            ]))
            .children(markers)
    }
}

impl Render for StrokeSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A stroke style stands in for the paints; weight and the other
        // settings stay the layer's own.
        let styled = self.style.applied().is_some();
        let style = self.style.render(window, cx);
        let paints = (!styled).then(|| self.paints.render(window, cx));
        let button = self.style.button(cx);
        let settings = (styled || self.paints.has_paints()).then(|| self.render_settings(cx));
        let mut section = PanelSection::new("Stroke").action(button);
        if !styled {
            section = section.action(self.paints.add_button());
        }
        section.child(style).children(paints).children(settings)
    }
}
