//! Layout grids: the design grids on frames (a square grid, columns or
//! rows), each with its type, size or count, gutter and margin, color and
//! opacity; add, remove, and a grid style. Grids are listed when the
//! selected frames have as many; each field edits that grid of every frame
//! (Mixed where they differ, relative edits per frame). Adding appends a
//! grid to each frame's own list.

use gpui::{App, Context, IntoElement, SharedString, Window, div, prelude::*};
use misketch_core::{Color, LayoutGrid, NodeKind, StyleSlot};
use misketch_editor::{
    Properties, Targets,
    commands::{LayoutGridAdd, LayoutGridRemove},
};

use super::{Controls, cell, held_row, row, row_with, style_slot::StyleSlotControl};
use crate::{
    components::{IconButton, PanelSection},
    icons::Icon,
    inspector::{
        Edits, Inspection, Section, Shared, Write,
        bind::{Choice, NumberControl, Opt, Property, TextControl},
        color,
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

const CONTAINERS: [NodeKind; 3] = [NodeKind::Frame, NodeKind::Component, NodeKind::Instance];
const KINDS: [&str; 3] = ["Grid", "Columns", "Rows"];

/// Figma's default grids: 10px squares, or 5 columns/rows with 20px
/// gutters and margins, in translucent red.
fn default_grid(kind: usize) -> LayoutGrid {
    let color = Color::rgba(0xFF, 0x00, 0x00, 0x1A);
    match kind {
        0 => LayoutGrid::Grid { size: 10., color },
        1 => LayoutGrid::Columns {
            count: 5,
            gutter: 20.,
            margin: 20.,
            color,
        },
        _ => LayoutGrid::Rows {
            count: 5,
            gutter: 20.,
            margin: 20.,
            color,
        },
    }
}

fn kind_of(grid: &LayoutGrid) -> usize {
    match grid {
        LayoutGrid::Grid { .. } => 0,
        LayoutGrid::Columns { .. } => 1,
        LayoutGrid::Rows { .. } => 2,
    }
}

fn color_of(grid: &LayoutGrid) -> Color {
    match grid {
        LayoutGrid::Grid { color, .. }
        | LayoutGrid::Columns { color, .. }
        | LayoutGrid::Rows { color, .. } => *color,
    }
}

fn with_color(grid: &LayoutGrid, new: Color) -> LayoutGrid {
    let mut grid = grid.clone();
    match &mut grid {
        LayoutGrid::Grid { color, .. }
        | LayoutGrid::Columns { color, .. }
        | LayoutGrid::Rows { color, .. } => *color = new,
    }
    grid
}

/// The numbers of a grid the row shows: size (or count), gutter, margin.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Number {
    SizeOrCount,
    Gutter,
    Margin,
}

fn number_of(grid: &LayoutGrid, number: Number) -> Option<f64> {
    match (grid, number) {
        (LayoutGrid::Grid { size, .. }, Number::SizeOrCount) => Some(*size),
        (
            LayoutGrid::Columns { count, .. } | LayoutGrid::Rows { count, .. },
            Number::SizeOrCount,
        ) => Some(f64::from(*count)),
        (LayoutGrid::Columns { gutter, .. } | LayoutGrid::Rows { gutter, .. }, Number::Gutter) => {
            Some(*gutter)
        }
        (LayoutGrid::Columns { margin, .. } | LayoutGrid::Rows { margin, .. }, Number::Margin) => {
            Some(*margin)
        }
        _ => None,
    }
}

fn with_number(grid: &LayoutGrid, number: Number, value: f64) -> LayoutGrid {
    let mut grid = grid.clone();
    let value = value.max(0.);
    match (&mut grid, number) {
        (LayoutGrid::Grid { size, .. }, Number::SizeOrCount) => *size = value.max(1.),
        (
            LayoutGrid::Columns { count, .. } | LayoutGrid::Rows { count, .. },
            Number::SizeOrCount,
        ) => *count = value.round().max(1.) as u32,
        (LayoutGrid::Columns { gutter, .. } | LayoutGrid::Rows { gutter, .. }, Number::Gutter) => {
            *gutter = value
        }
        (LayoutGrid::Columns { margin, .. } | LayoutGrid::Rows { margin, .. }, Number::Margin) => {
            *margin = value
        }
        _ => {}
    }
    grid
}

/// A property of the grid at `index` of each frame.
fn grid<T: Clone + PartialEq + 'static>(
    index: usize,
    read: impl Fn(&LayoutGrid) -> Option<T> + 'static,
    write: impl Fn(&LayoutGrid, &T) -> LayoutGrid + 'static,
) -> Property<T> {
    Property::new(
        &["layout_grids"],
        move |node| read(node.layout_grids.get(index)?),
        move |node, value| {
            let mut grids = node.layout_grids.clone();
            let grid = grids.get_mut(index)?;
            *grid = write(grid, value);
            Some(Properties {
                layout_grids: Some(grids),
                ..Properties::default()
            })
        },
    )
}

struct GridRow {
    kind: Choice<usize>,
    size: NumberControl,
    gutter: NumberControl,
    margin: NumberControl,
    hex: TextControl,
    opacity: NumberControl,
    /// Whether every frame's grid here is a square grid (no gutter or
    /// margin).
    square: bool,
}

impl GridRow {
    fn new(
        index: usize,
        edits: &Edits,
        window: &mut Window,
        cx: &mut Context<LayoutGridsSection>,
    ) -> Self {
        let mut controls = Controls::new(edits, window, cx);
        let kind = controls.select(
            KINDS
                .iter()
                .enumerate()
                .map(|(kind, name)| Opt::new(kind, *name))
                .collect(),
            grid(
                index,
                |grid| Some(kind_of(grid)),
                |grid, kind| {
                    if kind_of(grid) == *kind {
                        grid.clone()
                    } else {
                        with_color(&default_grid(*kind), color_of(grid))
                    }
                },
            ),
        );
        let mut number = |label: &'static str, number: Number| {
            controls.number_in(
                label,
                "",
                (0., f64::MAX),
                grid(
                    index,
                    move |grid| number_of(grid, number),
                    move |grid, value| with_number(grid, number, *value),
                ),
            )
        };
        let size = number("N", Number::SizeOrCount);
        let gutter = number("G", Number::Gutter);
        let margin = number("M", Number::Margin);
        let hex = controls.text(
            "#",
            grid(
                index,
                |grid| Some(SharedString::from(color::hex(color_of(grid)))),
                |grid, text| {
                    let color = color_of(grid);
                    color::parse_hex(text, color)
                        .map_or_else(|| grid.clone(), |parsed| with_color(grid, parsed))
                },
            ),
        );
        let opacity = controls.number_in(
            "",
            "%",
            (0., 100.),
            grid(
                index,
                |grid| Some((color_of(grid).opacity() * 100.).round()),
                |grid, percent| {
                    let alpha = (percent / 100. * 255.).round().clamp(0., 255.) as u8;
                    with_color(grid, color_of(grid).with_alpha(alpha))
                },
            ),
        );
        Self {
            kind,
            size,
            gutter,
            margin,
            hex,
            opacity,
            square: false,
        }
    }

    fn show(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut App) {
        self.kind.show(inspection, cx);
        self.size.show(inspection, window, cx);
        self.square = !self.gutter.show(inspection, window, cx);
        self.margin.show(inspection, window, cx);
        self.hex.show(inspection, window, cx);
        self.opacity.show(inspection, window, cx);
    }

    fn render(&self, index: usize, edits: &Edits) -> impl IntoElement {
        let edits = edits.clone();
        let remove = IconButton::new(("remove-grid", index), Icon::Minus, "Remove grid").on_click(
            move |_, _, cx| {
                let write = Write::command(LayoutGridRemove {
                    layers: Targets::selection(),
                    index: Some(index),
                });
                edits.commit(write, cx);
            },
        );
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(held_row(
                row_with(
                    [
                        self.kind.element(("grid-kind", index)),
                        cell(self.size.field()),
                    ],
                    remove,
                ),
                self.size.is_held(),
            ))
            .when(!self.square, |this| {
                this.child(held_row(
                    row([cell(self.gutter.field()), cell(self.margin.field())]),
                    self.gutter.is_held() || self.margin.is_held(),
                ))
            })
            .child(held_row(
                row([cell(self.hex.field()), cell(self.opacity.field())]),
                self.hex.is_held() || self.opacity.is_held(),
            ))
    }
}

/// How many grids the selected frames have.
enum Listed {
    Hidden,
    Mixed,
    Grids(usize),
}

/// Layout grids of frames.
pub struct LayoutGridsSection {
    edits: Edits,
    listed: Listed,
    rows: Vec<GridRow>,
    style: StyleSlotControl<LayoutGridsSection>,
}

impl Section for LayoutGridsSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            listed: Listed::Hidden,
            rows: Vec::new(),
            style: StyleSlotControl::new(StyleSlot::Grids, edits, |section| &mut section.style),
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = &inspection.selection;
        if !selection.all_kinds(&CONTAINERS) {
            self.listed = Listed::Hidden;
            return false;
        }
        self.style.show(inspection);
        self.listed = match selection.common(|node| Some(node.layout_grids.len())) {
            None => Listed::Hidden,
            Some(Shared::Mixed) => Listed::Mixed,
            Some(Shared::Same(count)) => Listed::Grids(count),
        };
        let count = match self.listed {
            Listed::Grids(count) => count,
            _ => 0,
        };
        while self.rows.len() < count {
            let row = GridRow::new(self.rows.len(), &self.edits, window, cx);
            self.rows.push(row);
        }
        self.rows.truncate(count);
        for row in &mut self.rows {
            row.show(inspection, window, cx);
        }
        cx.notify();
        true
    }
}

impl Render for LayoutGridsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let button = self.style.button(cx);
        let style = self.style.render(window, cx);
        let mut section = PanelSection::new("Layout grids").action(button);
        if self.style.applied().is_some() {
            return section.children(style);
        }
        let edits = self.edits.clone();
        section = section
            .action(
                IconButton::new("add-grid", Icon::Plus, "Add layout grid").on_click(
                    move |_, _, cx| {
                        let write = Write::command(LayoutGridAdd {
                            layers: Targets::selection(),
                            grid: default_grid(1),
                        });
                        edits.commit(write, cx);
                    },
                ),
            )
            .children(style);
        match self.listed {
            Listed::Hidden => section,
            Listed::Mixed => section.child(
                div()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text_2)
                    .child(SharedString::from("Mixed")),
            ),
            Listed::Grids(_) => section.child(
                div().flex().flex_col().gap(metrics::SPACE_3).children(
                    self.rows
                        .iter()
                        .enumerate()
                        .map(|(index, row)| row.render(index, &self.edits)),
                ),
            ),
        }
    }
}
