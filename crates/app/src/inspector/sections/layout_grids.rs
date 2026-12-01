//! Layout grids: the design grids on frames (a square grid, columns or
//! rows), each with its type, size or count, gutter and margin, color and
//! opacity; add, remove, and a grid style. Grids are listed when the
//! selected frames agree on them; each edit replaces one grid of every
//! selected frame (`layout_grid.add`, `.set`, `.remove`); adding appends a
//! grid to each frame's own list.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{Color, LayoutGrid, NodeKind, StyleSlot};
use misketch_editor::{
    Targets,
    commands::{LayoutGridAdd, LayoutGridRemove, LayoutGridSet},
};

use super::{row, style_slot::StyleSlotControl};
use crate::{
    components::{
        Field, FieldEvent, IconButton, PanelSection, Select, expression::NumberEdit,
        field::FieldChange, select::SelectEvent,
    },
    icons::Icon,
    inspector::{Edits, Inspection, Section, Shared, Write, color},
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

fn set(index: usize, grid: LayoutGrid) -> Write {
    Write::command(LayoutGridSet {
        layers: Targets::selection(),
        index,
        grid,
    })
}

struct GridRow {
    kind: Entity<Select>,
    numbers: [(Number, Entity<Field>); 3],
    hex: Entity<Field>,
    opacity: Entity<Field>,
    _events: Vec<Subscription>,
}

/// Layout grids of frames.
pub struct LayoutGridsSection {
    edits: Edits,
    grids: Option<Shared<Vec<LayoutGrid>>>,
    rows: Vec<GridRow>,
    style: StyleSlotControl<LayoutGridsSection>,
}

impl Section for LayoutGridsSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            grids: None,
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
            return false;
        }
        self.style.show(inspection);
        self.grids = selection.common(|node| Some(node.layout_grids.clone()));
        let grids = match &self.grids {
            Some(Shared::Same(grids)) => grids.clone(),
            _ => Vec::new(),
        };
        while self.rows.len() < grids.len() {
            let row = self.new_row(self.rows.len(), window, cx);
            self.rows.push(row);
        }
        self.rows.truncate(grids.len());
        for (row, grid) in self.rows.iter().zip(&grids) {
            let kind = kind_of(grid);
            row.kind
                .update(cx, |select, cx| select.set_selected(Some(kind), cx));
            for (number, field) in &row.numbers {
                if let Some(value) = number_of(grid, *number) {
                    field.update(cx, |field, cx| field.set_number(value, cx));
                }
            }
            let color = color_of(grid);
            row.hex
                .update(cx, |field, cx| field.set_text(color::hex(color), cx));
            row.opacity.update(cx, |field, cx| {
                field.set_number((color.opacity() * 100.).round(), cx)
            });
        }
        cx.notify();
        true
    }
}

impl LayoutGridsSection {
    /// The grid at `index` as the selection shares it.
    fn grid(&self, index: usize) -> Option<LayoutGrid> {
        match &self.grids {
            Some(Shared::Same(grids)) => grids.get(index).cloned(),
            _ => None,
        }
    }

    fn new_row(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> GridRow {
        let mut events = Vec::new();
        let kind = cx.new(|cx| Select::new(KINDS, None, cx));
        events.push(
            cx.subscribe_in(&kind, window, move |section: &mut Self, _, event, _, cx| {
                let SelectEvent::Changed(choice) = event;
                let Some(current) = section.grid(index) else {
                    return;
                };
                if kind_of(&current) != *choice {
                    let grid = with_color(&default_grid(*choice), color_of(&current));
                    section.edits.commit(set(index, grid), cx);
                }
            }),
        );
        let numbers = [
            (Number::SizeOrCount, "N"),
            (Number::Gutter, "G"),
            (Number::Margin, "M"),
        ]
        .map(|(number, label)| {
            let field = cx.new(|cx| Field::number(label, 0., window, cx).range(0., f64::MAX));
            events.push(cx.subscribe_in(
                &field,
                window,
                move |section: &mut Self, _, event, window, cx| {
                    let Some(current) = section.grid(index) else {
                        return;
                    };
                    let to = |edit: &NumberEdit| {
                        with_number(
                            &current,
                            number,
                            edit.apply(number_of(&current, number).unwrap_or_default()),
                        )
                    };
                    match event {
                        FieldEvent::Preview(FieldChange::Number(edit)) => {
                            section.edits.preview(set(index, to(edit)), window, cx)
                        }
                        FieldEvent::Commit(FieldChange::Number(edit)) => {
                            section.edits.commit(set(index, to(edit)), cx)
                        }
                        FieldEvent::Cancel => section.edits.cancel(cx),
                        _ => {}
                    }
                },
            ));
            (number, field)
        });
        let hex = cx.new(|cx| Field::text("#", "", window, cx).mono());
        events.push(
            cx.subscribe_in(&hex, window, move |section: &mut Self, _, event, _, cx| {
                if let FieldEvent::Commit(FieldChange::Text(text)) = event
                    && let Some(current) = section.grid(index)
                    && let Some(parsed) = color::parse_hex(text, color_of(&current))
                {
                    section
                        .edits
                        .commit(set(index, with_color(&current, parsed)), cx);
                }
            }),
        );
        let opacity = cx.new(|cx| {
            Field::number("", 0., window, cx)
                .unit("%", cx)
                .range(0., 100.)
        });
        events.push(cx.subscribe_in(
            &opacity,
            window,
            move |section: &mut Self, _, event, window, cx| {
                let Some(current) = section.grid(index) else {
                    return;
                };
                let to = |edit: &NumberEdit| {
                    let color = color_of(&current);
                    let percent = edit.apply(color.opacity() * 100.).clamp(0., 100.);
                    with_color(
                        &current,
                        color.with_alpha((percent / 100. * 255.).round() as u8),
                    )
                };
                match event {
                    FieldEvent::Preview(FieldChange::Number(edit)) => {
                        section.edits.preview(set(index, to(edit)), window, cx)
                    }
                    FieldEvent::Commit(FieldChange::Number(edit)) => {
                        section.edits.commit(set(index, to(edit)), cx)
                    }
                    FieldEvent::Cancel => section.edits.cancel(cx),
                    _ => {}
                }
            },
        ));
        GridRow {
            kind,
            numbers,
            hex,
            opacity,
            _events: events,
        }
    }

    fn render_row(&self, index: usize, grid: &LayoutGrid, fields: &GridRow) -> impl IntoElement {
        let edits = self.edits.clone();
        let square = matches!(grid, LayoutGrid::Grid { .. });
        let [size, gutter, margin] = &fields.numbers;
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .child(div().flex_1().min_w_0().child(fields.kind.clone()))
                    .child(div().flex_1().min_w_0().child(size.1.clone()))
                    .child(
                        IconButton::new(("remove-grid", index), Icon::Minus, "Remove grid")
                            .on_click(move |_, _, cx| {
                                let write = Write::command(LayoutGridRemove {
                                    layers: Targets::selection(),
                                    index: Some(index),
                                });
                                edits.commit(write, cx);
                            }),
                    ),
            )
            .when(!square, |this| {
                this.child(row([
                    gutter.1.clone().into_any_element(),
                    margin.1.clone().into_any_element(),
                ]))
            })
            .child(
                div()
                    .flex()
                    .gap(metrics::SPACE_1)
                    .child(div().flex_1().min_w_0().child(fields.hex.clone()))
                    .child(
                        div()
                            .w(metrics::COLOR_ALPHA_FIELD)
                            .child(fields.opacity.clone()),
                    ),
            )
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
        match &self.grids {
            Some(Shared::Mixed) => section.child(
                div()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text_2)
                    .child(SharedString::from("Mixed")),
            ),
            Some(Shared::Same(grids)) => section.children(
                grids
                    .iter()
                    .zip(&self.rows)
                    .enumerate()
                    .map(|(index, (grid, row))| self.render_row(index, grid, row)),
            ),
            None => section,
        }
    }
}
