//! Grid auto layout: children in the cells of column and row tracks.
//!
//! Like the flow, widths are resolved before heights, so text and nested
//! layouts in a cell wrap to the width their column gives them. Children
//! with a cell keep it; the others take the first free cell, row by row.
//! Tracks are sized as in CSS grid: fixed tracks take their length, hugging
//! tracks the largest child in them, and fill tracks share what is left (or,
//! in a grid that hugs, share so that each fits its content).

use std::collections::HashSet;

use kurbo::{Point, Rect, Size};

use super::flow::{Arrangement, Entry, Extent, align_offset, limits, padding};
use super::solver::Solver;
use crate::{
    CrossAlign, Document, Edit, GridCell, GridLayout, LayoutMode, NodeId, PrimaryAlign, Sizing,
    Track,
};

/// A grid laid out: the arrangement of its children and where its tracks
/// are, as (start, length) in the container's coordinates.
pub(super) struct GridArrangement {
    pub(super) arrangement: Arrangement,
    pub(super) tracks: [Vec<(f64, f64)>; 2],
}

/// Where a laid out grid's columns and rows are, in the container's
/// coordinates.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct GridTracks {
    /// Each column's left edge and width, left to right, including columns
    /// added for children placed beyond the defined ones.
    pub columns: Vec<(f64, f64)>,
    /// Each row's top edge and height, top to bottom, likewise.
    pub rows: Vec<(f64, f64)>,
}

/// An entry's cells: first track and span, per axis.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: [usize; 2],
    count: [usize; 2],
}

impl Solver<'_, '_> {
    /// Computes the layout of grid container `id` without writing anything.
    pub(super) fn arrange_grid(&mut self, id: NodeId, extent: [Extent; 2]) -> GridArrangement {
        let Some(container) = self.node(id) else {
            return GridArrangement {
                arrangement: Arrangement::default(),
                tracks: [Vec::new(), Vec::new()],
            };
        };
        let layout = container.layout;
        let padding = padding(container);
        let limits = limits(container);
        let gaps = [layout.gap, layout.cross_gap];
        let mut tracks = [container.grid.columns.clone(), container.grid.rows.clone()];
        let mut entries = self.entries(id);
        let cells: Vec<Option<GridCell>> = entries
            .iter()
            .map(|entry| self.node(entry.id).and_then(|node| node.grid_cell))
            .collect();
        let spans = place(&cells, tracks[0].len().max(1));
        for axis in [0, 1] {
            let needed = spans
                .iter()
                .map(|span| span.start[axis] + span.count[axis])
                .max()
                .unwrap_or(0)
                .max(tracks[axis].len());
            tracks[axis].resize(needed, Track::Hug);
        }

        let mut size = [0.0; 2];
        let mut lengths: [Vec<f64>; 2] = [Vec::new(), Vec::new()];
        for axis in [0, 1] {
            let padding_total = padding[axis][0] + padding[axis][1];
            let inner = match extent[axis] {
                Extent::Fixed(length) => Some((length - padding_total).max(0.0)),
                Extent::Hug => None,
            };
            for entry in entries.iter_mut() {
                entry.size[axis] = self.natural(entry, axis);
            }
            let contributions: Vec<f64> = entries.iter().map(|entry| entry.total(axis)).collect();
            lengths[axis] = size_tracks(
                &tracks[axis],
                &spans,
                &contributions,
                axis,
                inner,
                gaps[axis],
            );
            let content = lengths[axis].iter().sum::<f64>()
                + gaps[axis] * lengths[axis].len().saturating_sub(1) as f64;
            size[axis] = match extent[axis] {
                Extent::Fixed(length) => length,
                Extent::Hug => (content + padding_total)
                    .max(limits[axis].0)
                    .min(limits[axis].1.max(limits[axis].0)),
            };
            for (entry, span) in entries.iter_mut().zip(&spans) {
                if entry.sizing[axis] == Sizing::Fill {
                    let cell = span_length(&lengths[axis], span, axis, gaps[axis]);
                    let outsets = entry.outset[axis][0] + entry.outset[axis][1];
                    entry.size[axis] = entry.clamp(axis, cell - outsets);
                }
            }
        }

        let starts: [Vec<f64>; 2] = [0, 1].map(|axis| {
            let mut cursor = padding[axis][0];
            lengths[axis]
                .iter()
                .map(|length| {
                    let start = cursor;
                    cursor += length + gaps[axis];
                    start
                })
                .collect()
        });
        for (entry, span) in entries.iter_mut().zip(&spans) {
            position(entry, span, &starts, &lengths, gaps, &layout);
        }
        GridArrangement {
            arrangement: Arrangement {
                size: Size::new(size[0], size[1]),
                placements: entries
                    .iter()
                    .map(|entry| {
                        let origin = Point::new(entry.position[0], entry.position[1]);
                        let size = Size::new(entry.size[0], entry.size[1]);
                        (entry.id, Rect::from_origin_size(origin, size))
                    })
                    .collect(),
            },
            tracks: [0, 1].map(|axis| {
                starts[axis]
                    .iter()
                    .copied()
                    .zip(lengths[axis].iter().copied())
                    .collect()
            }),
        }
    }
}

/// Places entries: those with a cell keep it, the others take the first
/// free cell row by row in a grid `columns` wide.
fn place(cells: &[Option<GridCell>], columns: usize) -> Vec<Span> {
    let mut taken: HashSet<(usize, usize)> = HashSet::new();
    let mut spans: Vec<Option<Span>> = vec![None; cells.len()];
    for (index, cell) in cells.iter().enumerate() {
        if let Some(cell) = cell {
            let span = Span {
                start: [cell.column as usize, cell.row as usize],
                count: [
                    cell.column_span.max(1) as usize,
                    cell.row_span.max(1) as usize,
                ],
            };
            for column in span.start[0]..span.start[0] + span.count[0] {
                for row in span.start[1]..span.start[1] + span.count[1] {
                    taken.insert((column, row));
                }
            }
            spans[index] = Some(span);
        }
    }
    let mut cursor = 0;
    for span in spans.iter_mut().filter(|span| span.is_none()) {
        while taken.contains(&(cursor % columns, cursor / columns)) {
            cursor += 1;
        }
        let (column, row) = (cursor % columns, cursor / columns);
        taken.insert((column, row));
        *span = Some(Span {
            start: [column, row],
            count: [1, 1],
        });
    }
    spans.into_iter().flatten().collect()
}

/// The lengths of one axis's tracks for children that need `contributions`
/// (outsets included) across their spans, inside `inner` (`None` when the
/// grid hugs on this axis).
fn size_tracks(
    tracks: &[Track],
    spans: &[Span],
    contributions: &[f64],
    axis: usize,
    inner: Option<f64>,
    gap: f64,
) -> Vec<f64> {
    // Fill tracks size to content when the grid hugs; otherwise they share
    // what is left and take no part in content sizing.
    let sizes_to_content = |track: &Track| match track {
        Track::Hug => true,
        Track::Fill(_) => inner.is_none(),
        Track::Fixed(_) => false,
    };
    let mut lengths: Vec<f64> = tracks
        .iter()
        .map(|track| match track {
            Track::Fixed(length) => length.max(0.0),
            _ => 0.0,
        })
        .collect();
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by_key(|index| spans[*index].count[axis]);
    for index in order {
        let span = spans[index];
        let range = span.start[axis]..span.start[axis] + span.count[axis];
        let flexible: Vec<usize> = range
            .clone()
            .filter(|track| sizes_to_content(&tracks[*track]))
            .collect();
        if flexible.is_empty() {
            continue;
        }
        let current = range.clone().map(|track| lengths[track]).sum::<f64>()
            + gap * (span.count[axis] - 1) as f64;
        let missing = contributions[index] - current;
        if missing > 0.0 {
            let share = missing / flexible.len() as f64;
            for track in flexible {
                lengths[track] += share;
            }
        }
    }
    let weight = |track: &Track| match track {
        Track::Fill(weight) => weight.max(0.0),
        _ => 0.0,
    };
    let total_weight: f64 = tracks.iter().map(weight).sum();
    if total_weight > 0.0 {
        let unit = match inner {
            Some(inner) => {
                let fixed: f64 = tracks
                    .iter()
                    .zip(&lengths)
                    .filter(|(track, _)| !matches!(track, Track::Fill(_)))
                    .map(|(_, length)| *length)
                    .sum();
                let gaps = gap * tracks.len().saturating_sub(1) as f64;
                (inner - fixed - gaps).max(0.0) / total_weight
            }
            None => tracks
                .iter()
                .zip(&lengths)
                .filter(|(track, _)| weight(track) > 0.0)
                .map(|(track, length)| length / weight(track))
                .fold(0.0, f64::max),
        };
        for (track, length) in tracks.iter().zip(lengths.iter_mut()) {
            if let Track::Fill(_) = track {
                *length = weight(track) * unit;
            }
        }
    }
    lengths
}

/// The length a span covers on `axis`, gaps between its tracks included.
fn span_length(lengths: &[f64], span: &Span, axis: usize, gap: f64) -> f64 {
    let range = span.start[axis]..span.start[axis] + span.count[axis];
    lengths[range].iter().sum::<f64>() + gap * (span.count[axis] - 1) as f64
}

/// Positions an entry within its cells: horizontally by `primary_align`,
/// vertically by `cross_align`.
fn position(
    entry: &mut Entry,
    span: &Span,
    starts: &[Vec<f64>; 2],
    lengths: &[Vec<f64>; 2],
    gaps: [f64; 2],
    layout: &crate::AutoLayout,
) {
    let horizontal = match layout.primary_align {
        PrimaryAlign::Min | PrimaryAlign::SpaceBetween => CrossAlign::Min,
        PrimaryAlign::Center => CrossAlign::Center,
        PrimaryAlign::Max => CrossAlign::Max,
    };
    let aligns = [horizontal, layout.cross_align];
    for axis in [0, 1] {
        let cell = span_length(&lengths[axis], span, axis, gaps[axis]);
        let offset = align_offset(aligns[axis], cell - entry.total(axis));
        entry.position[axis] = starts[axis][span.start[axis]] + offset + entry.outset[axis][0];
    }
}

impl Document {
    /// Where the columns and rows of the grid auto layout `container` are,
    /// in its coordinates; `None` unless it has grid auto layout.
    pub fn grid_tracks(&self, container: NodeId) -> Option<GridTracks> {
        let node = self.node(container)?;
        if node.layout.mode != crate::LayoutMode::Grid {
            return None;
        }
        let extent = [
            Extent::Fixed(node.size.width),
            Extent::Fixed(node.size.height),
        ];
        // Laying out needs an edit to read through; nothing is written.
        let mut scratch = self.clone();
        let mut edit = scratch.edit();
        let [columns, rows] = Solver::new(&mut edit)
            .arrange_grid(container, extent)
            .tracks;
        Some(GridTracks { columns, rows })
    }

    /// The grid cell under `point` (in page coordinates) in the grid auto
    /// layout `container`, for dropping a layer into it: the column and row
    /// containing the point, the nearest ones at the edges, and one past the
    /// last row below the grid. `None` unless it has grid auto layout.
    pub fn grid_cell_at(&self, container: NodeId, point: Point) -> Option<GridCell> {
        let tracks = self.grid_tracks(container)?;
        let local = self.world_transform(container).inverse() * point;
        let index = |tracks: &[(f64, f64)], at: f64, extend: bool| -> u32 {
            let last = tracks.len();
            let found = tracks
                .iter()
                .position(|(start, length)| at < start + length)
                .unwrap_or(if extend { last } else { last.saturating_sub(1) });
            found as u32
        };
        Some(GridCell::at(
            index(&tracks.columns, local.x, false),
            index(&tracks.rows, local.y, true),
        ))
    }
}

impl Edit<'_> {
    /// Gives a frame (or component or instance) grid auto layout with these
    /// tracks. Its children keep their cells, and those without one fill
    /// the grid row by row. Does nothing for other layers.
    pub fn set_grid(&mut self, container: NodeId, grid: GridLayout) {
        let Some(node) = self.node(container) else {
            return;
        };
        if !super::solver::can_flow(node.kind) {
            return;
        }
        self.update(container, |node| {
            node.layout.mode = LayoutMode::Grid;
            node.grid = grid;
        });
    }

    /// Puts a child of a grid in `cell`, or with `None` lets it take the
    /// first free cell. Does nothing if `id` does not exist.
    pub fn place_in_grid(&mut self, id: NodeId, cell: Option<GridCell>) {
        let cell = cell.map(|cell| GridCell {
            column_span: cell.column_span.max(1),
            row_span: cell.row_span.max(1),
            ..cell
        });
        self.update(id, |node| node.grid_cell = cell);
    }
}
