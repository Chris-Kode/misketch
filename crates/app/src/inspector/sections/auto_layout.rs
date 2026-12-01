//! Auto layout: for frames, the flow (horizontal, vertical, wrap), gap with
//! its "auto" (space between) state, padding combined or per side, the 3×3
//! alignment grid, strokes included and first on top; for the layers inside
//! auto layout (and for the frames themselves), width and height sizing
//! with min and max, and absolute position.

use gpui::{Context, IntoElement, Window, div, prelude::*};
use misketch_core::{
    BoundProperty, CrossAlign, LayoutMode, Node, NodeKind, Padding, PrimaryAlign, Sizing,
};
use misketch_editor::{
    AutoLayoutArgs, PaddingInput, Properties, SizingArgs,
    commands::{AutoLayoutAdd, AutoLayoutRemove},
};

use super::{Controls, cell, held_row, row};
use crate::{
    components::{
        IconButton, PanelSection,
        alignment_grid::{AlignmentGrid, GridChoice},
    },
    icons::Icon,
    inspector::{
        Edits, Inspection, Section, Selection, Shared, Write,
        bind::{Choice, NumberControl, Opt, Property, Toggle},
    },
    theme::metrics,
};

const CONTAINERS: [NodeKind; 3] = [NodeKind::Frame, NodeKind::Component, NodeKind::Instance];

/// The flow of an auto layout frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    Horizontal,
    Vertical,
    Wrap,
}

fn has_auto_layout(node: &Node) -> bool {
    CONTAINERS.contains(&node.kind) && node.layout.mode != LayoutMode::None
}

fn in_auto_layout(selection: &Selection, node: &Node) -> bool {
    selection
        .parent_of(node)
        .is_some_and(|parent| parent.layout.mode != LayoutMode::None)
}

/// A setting of auto layout frames.
fn layout<T: Clone + PartialEq + 'static>(
    read: impl Fn(&Node) -> T + 'static,
    write: impl Fn(&Node, &T) -> AutoLayoutArgs + 'static,
) -> Property<T> {
    Property::new(
        &["layout"],
        move |node| has_auto_layout(node).then(|| read(node)),
        move |node, value| {
            Some(Properties {
                layout: Some(write(node, value)),
                ..Properties::default()
            })
        },
    )
}

/// A sizing setting of any layer: `applies` says which layers have it.
fn sizing<T: Clone + PartialEq + 'static>(
    read: impl Fn(&Node) -> T + 'static,
    write: impl Fn(&T) -> SizingArgs + 'static,
) -> Property<T> {
    Property::new(
        &["layout_item"],
        move |node| Some(read(node)),
        move |_, value| {
            Some(Properties {
                sizing: Some(write(value)),
                ..Properties::default()
            })
        },
    )
}

/// Padding on a pair of opposite sides, shown as one value (NaN, shown as
/// Mixed, when the two differ).
fn padding_pair(horizontal: bool) -> Property<f64> {
    layout(
        move |node| {
            let padding = node.layout.padding;
            let (a, b) = if horizontal {
                (padding.left, padding.right)
            } else {
                (padding.top, padding.bottom)
            };
            if a == b { a } else { f64::NAN }
        },
        move |node, value| {
            let mut padding = node.layout.padding;
            let value = value.max(0.);
            if horizontal {
                (padding.left, padding.right) = (value, value);
            } else {
                (padding.top, padding.bottom) = (value, value);
            }
            AutoLayoutArgs {
                padding: Some(PaddingInput::Sides(padding)),
                ..AutoLayoutArgs::default()
            }
        },
    )
}

fn padding_side(side: Side) -> Property<f64> {
    layout(
        move |node| *side(&mut node.layout.padding.clone()),
        move |node, value| {
            let mut padding = node.layout.padding;
            *side(&mut padding) = value.max(0.);
            AutoLayoutArgs {
                padding: Some(PaddingInput::Sides(padding)),
                ..AutoLayoutArgs::default()
            }
        },
    )
}

/// A min or max bound; 0 means none.
fn bound(read: fn(&Node) -> Option<f64>, write: fn(Option<f64>) -> SizingArgs) -> Property<f64> {
    sizing(
        move |node| read(node).unwrap_or(0.),
        move |value| write((*value > 0.).then_some(*value)),
    )
}

/// One side of a padding.
type Side = fn(&mut Padding) -> &mut f64;

const PLACES: [PrimaryAlign; 3] = [PrimaryAlign::Min, PrimaryAlign::Center, PrimaryAlign::Max];
const CROSS: [CrossAlign; 3] = [CrossAlign::Min, CrossAlign::Center, CrossAlign::Max];

/// Auto layout and sizing.
pub struct AutoLayoutSection {
    edits: Edits,
    flow: Choice<Flow>,
    gap: NumberControl,
    cross_gap: NumberControl,
    space_between: Toggle,
    padding: [NumberControl; 2],
    sides: [NumberControl; 4],
    strokes_included: Toggle,
    first_on_top: Toggle,
    width: Choice<Sizing>,
    height: Choice<Sizing>,
    bounds: [NumberControl; 4],
    absolute: Toggle,
    alignment: Option<(LayoutMode, PrimaryAlign, CrossAlign)>,
    has_layout: bool,
    can_add: bool,
    is_child: bool,
    wraps: bool,
    sides_expanded: bool,
    bounds_expanded: bool,
}

impl Section for AutoLayoutSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let flow = Choice::segmented(
            vec![
                Opt::icon(Flow::Horizontal, Icon::AutoLayoutHorizontal, "Horizontal"),
                Opt::icon(Flow::Vertical, Icon::AutoLayoutVertical, "Vertical"),
                Opt::icon(Flow::Wrap, Icon::AutoLayoutWrap, "Wrap"),
            ],
            layout(
                |node| match (node.layout.mode, node.layout.wrap) {
                    (LayoutMode::Vertical, _) => Flow::Vertical,
                    (_, true) => Flow::Wrap,
                    _ => Flow::Horizontal,
                },
                |_, flow| AutoLayoutArgs {
                    direction: Some(match flow {
                        Flow::Vertical => LayoutMode::Vertical,
                        _ => LayoutMode::Horizontal,
                    }),
                    wrap: Some(*flow == Flow::Wrap),
                    ..AutoLayoutArgs::default()
                },
            ),
            edits,
        );
        let space_between = Toggle::pressed(
            Icon::DistributeHorizontal,
            "Auto gap (space between)",
            layout(
                |node| node.layout.primary_align == PrimaryAlign::SpaceBetween,
                |_, auto| AutoLayoutArgs {
                    primary_align: Some(if *auto {
                        PrimaryAlign::SpaceBetween
                    } else {
                        PrimaryAlign::Min
                    }),
                    ..AutoLayoutArgs::default()
                },
            ),
            edits,
        );
        let strokes_included = Toggle::checkbox(
            "Strokes included in layout",
            layout(
                |node| node.layout.strokes_included,
                |_, value| AutoLayoutArgs {
                    strokes_included: Some(*value),
                    ..AutoLayoutArgs::default()
                },
            ),
            edits,
        );
        let first_on_top = Toggle::checkbox(
            "First on top",
            layout(
                |node| node.layout.first_on_top,
                |_, value| AutoLayoutArgs {
                    first_on_top: Some(*value),
                    ..AutoLayoutArgs::default()
                },
            ),
            edits,
        );
        let absolute = Toggle::checkbox(
            "Absolute position",
            sizing(
                |node| node.layout_item.absolute,
                |value| SizingArgs {
                    absolute: Some(*value),
                    ..SizingArgs::default()
                },
            ),
            edits,
        );
        let mut controls = Controls::new(edits, window, cx);
        let gap = controls.number_in(
            "G",
            "",
            (f64::MIN, f64::MAX),
            layout(
                |node| node.layout.gap,
                |_, gap| AutoLayoutArgs {
                    gap: Some(*gap),
                    ..AutoLayoutArgs::default()
                },
            )
            .bindable(BoundProperty::Gap),
        );
        let cross_gap = controls.number_in(
            "R",
            "",
            (f64::MIN, f64::MAX),
            layout(
                |node| node.layout.cross_gap,
                |_, gap| AutoLayoutArgs {
                    cross_gap: Some(*gap),
                    ..AutoLayoutArgs::default()
                },
            )
            .bindable(BoundProperty::CrossGap),
        );
        let padding = [("H", true), ("V", false)].map(|(label, horizontal)| {
            controls.number_in(label, "", (0., f64::MAX), padding_pair(horizontal))
        });
        let sides: [(&str, Side); 4] = [
            ("T", |padding| &mut padding.top),
            ("R", |padding| &mut padding.right),
            ("B", |padding| &mut padding.bottom),
            ("L", |padding| &mut padding.left),
        ];
        let sides = sides
            .into_iter()
            .enumerate()
            .map(|(index, (label, side))| {
                // Sides are bound in Figma's order: top, right, bottom, left.
                let property = padding_side(side).bindable(BoundProperty::Padding(index));
                controls.number_in(label, "", (0., f64::MAX), property)
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or_else(|_| unreachable!("four sides in, four fields out"));
        let sizes = || {
            vec![
                Opt::new(Sizing::Fixed, "Fixed"),
                Opt::new(Sizing::Hug, "Hug"),
                Opt::new(Sizing::Fill, "Fill"),
            ]
        };
        let width = controls.select(
            sizes(),
            sizing(
                |node| node.layout_item.width,
                |value| SizingArgs {
                    width: Some(*value),
                    ..SizingArgs::default()
                },
            ),
        );
        let height = controls.select(
            sizes(),
            sizing(
                |node| node.layout_item.height,
                |value| SizingArgs {
                    height: Some(*value),
                    ..SizingArgs::default()
                },
            ),
        );
        let bounds = [
            controls.number_in(
                "Min W",
                "",
                (0., f64::MAX),
                bound(
                    |node| node.layout_item.min_width,
                    |value| SizingArgs {
                        min_width: Some(value),
                        ..SizingArgs::default()
                    },
                ),
            ),
            controls.number_in(
                "Max W",
                "",
                (0., f64::MAX),
                bound(
                    |node| node.layout_item.max_width,
                    |value| SizingArgs {
                        max_width: Some(value),
                        ..SizingArgs::default()
                    },
                ),
            ),
            controls.number_in(
                "Min H",
                "",
                (0., f64::MAX),
                bound(
                    |node| node.layout_item.min_height,
                    |value| SizingArgs {
                        min_height: Some(value),
                        ..SizingArgs::default()
                    },
                ),
            ),
            controls.number_in(
                "Max H",
                "",
                (0., f64::MAX),
                bound(
                    |node| node.layout_item.max_height,
                    |value| SizingArgs {
                        max_height: Some(value),
                        ..SizingArgs::default()
                    },
                ),
            ),
        ];
        Self {
            edits: edits.clone(),
            flow,
            gap,
            cross_gap,
            space_between,
            padding,
            sides,
            strokes_included,
            first_on_top,
            width,
            height,
            bounds,
            absolute,
            alignment: None,
            has_layout: false,
            can_add: false,
            is_child: false,
            wraps: false,
            sides_expanded: false,
            bounds_expanded: false,
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = &inspection.selection;
        self.has_layout = selection.all(has_auto_layout);
        self.can_add = selection.all_kinds(&CONTAINERS) && !self.has_layout;
        self.is_child = selection.all(|node| in_auto_layout(selection, node));
        self.flow.show(inspection, cx);
        self.wraps = self.flow.value() == Some(&Flow::Wrap);
        self.gap.show(inspection, window, cx);
        self.cross_gap.show(inspection, window, cx);
        self.space_between.show(inspection);
        for control in self
            .padding
            .iter_mut()
            .chain(&mut self.sides)
            .chain(&mut self.bounds)
        {
            control.show(inspection, window, cx);
        }
        self.strokes_included.show(inspection);
        self.first_on_top.show(inspection);
        self.width.show(inspection, cx);
        self.height.show(inspection, cx);
        self.absolute.show(inspection);
        self.alignment = match selection.common(|node| {
            has_auto_layout(node).then_some((
                node.layout.mode,
                node.layout.primary_align,
                node.layout.cross_align,
            ))
        }) {
            Some(Shared::Same(alignment)) => Some(alignment),
            _ => None,
        };
        cx.notify();
        self.has_layout || self.can_add || self.is_child
    }
}

impl AutoLayoutSection {
    /// The grid's choice for the frames' alignment.
    fn grid_choice(&self) -> Option<GridChoice> {
        let (mode, primary, cross) = self.alignment?;
        let cross = CROSS.iter().position(|value| *value == cross).unwrap_or(0);
        let primary = PLACES.iter().position(|value| *value == primary);
        Some(match (mode, primary) {
            (LayoutMode::Vertical, Some(primary)) => GridChoice::Cell(cross, primary),
            (LayoutMode::Vertical, None) => GridChoice::Column(cross),
            (_, Some(primary)) => GridChoice::Cell(primary, cross),
            (_, None) => GridChoice::Row(cross),
        })
    }

    fn render_frame(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let edits = self.edits.clone();
        let grid = AlignmentGrid::new("layout-alignment", self.grid_choice()).on_choose(
            move |column, row, _, cx| {
                let write = Write::layers(move |node| {
                    if !has_auto_layout(node) {
                        return None;
                    }
                    let vertical = node.layout.mode == LayoutMode::Vertical;
                    let (along, across) = if vertical {
                        (row, column)
                    } else {
                        (column, row)
                    };
                    let keep_between = node.layout.primary_align == PrimaryAlign::SpaceBetween;
                    Some(Properties {
                        layout: Some(AutoLayoutArgs {
                            primary_align: (!keep_between).then_some(PLACES[along]),
                            cross_align: Some(CROSS[across]),
                            ..AutoLayoutArgs::default()
                        }),
                        ..Properties::default()
                    })
                });
                edits.commit(write, cx);
            },
        );
        let expanded = self.sides_expanded;
        let [horizontal, vertical] = &self.padding;
        let padding = if expanded {
            let [top, right, bottom, left] = &self.sides;
            div()
                .flex()
                .flex_col()
                .gap(metrics::GROUP_GAP)
                .child(held_row(
                    row([cell(top.field()), cell(right.field())]),
                    top.is_held() || right.is_held(),
                ))
                .child(row([cell(bottom.field()), cell(left.field())]))
        } else {
            div().child(held_row(
                row([cell(horizontal.field()), cell(vertical.field())]),
                horizontal.is_held() || vertical.is_held(),
            ))
        };
        let spacing = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(metrics::GROUP_GAP)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .child(div().flex_1().min_w_0().child(self.gap.field()))
                    .child(self.space_between.element("space-between")),
            )
            .when(self.wraps, |this| this.child(self.cross_gap.field()));
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(self.flow.element("layout-flow"))
            .child(
                div()
                    .flex()
                    .gap(metrics::SPACE_2)
                    .child(grid)
                    .child(spacing),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(metrics::SPACE_1)
                    .child(padding.flex_1().min_w_0())
                    .child(
                        IconButton::new("padding-sides", Icon::Constraints, "Individual padding")
                            .active(expanded)
                            .on_click(cx.listener(|section, _, _, cx| {
                                section.sides_expanded = !section.sides_expanded;
                                cx.notify();
                            })),
                    ),
            )
            .child(self.strokes_included.element("strokes-included"))
            .child(self.first_on_top.element("first-on-top"))
    }

    fn render_sizing(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let expanded = self.bounds_expanded;
        let [min_width, max_width, min_height, max_height] = &self.bounds;
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .child(
                        row([
                            self.width.element("sizing-width"),
                            self.height.element("sizing-height"),
                        ])
                        .flex_1(),
                    )
                    .child(
                        IconButton::new("sizing-bounds", Icon::More, "Min and max")
                            .active(expanded)
                            .on_click(cx.listener(|section, _, _, cx| {
                                section.bounds_expanded = !section.bounds_expanded;
                                cx.notify();
                            })),
                    ),
            )
            .when(expanded, |this| {
                this.child(row([cell(min_width.field()), cell(max_width.field())]))
                    .child(row([cell(min_height.field()), cell(max_height.field())]))
            })
            .when(self.is_child, |this| {
                this.child(self.absolute.element("absolute"))
            })
    }
}

impl Render for AutoLayoutSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let edits = self.edits.clone();
        let mut section = PanelSection::new("Auto layout");
        if self.can_add {
            section = section.action(
                IconButton::new("add-auto-layout", Icon::Plus, "Add auto layout")
                    .shortcut("shift-a")
                    .on_click(move |_, _, cx| {
                        edits.commit(Write::command(AutoLayoutAdd::default()), cx)
                    }),
            );
        } else if self.has_layout {
            section = section.action(
                IconButton::new("remove-auto-layout", Icon::Minus, "Remove auto layout")
                    .shortcut("alt-shift-a")
                    .on_click(move |_, _, cx| {
                        edits.commit(Write::command(AutoLayoutRemove::default()), cx)
                    }),
            );
        }
        if self.has_layout {
            section = section.child(self.render_frame(cx));
        }
        if self.has_layout || self.is_child {
            section = section.child(self.render_sizing(cx));
        }
        section
    }
}
