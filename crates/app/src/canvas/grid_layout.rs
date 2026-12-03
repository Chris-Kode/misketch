//! Grid auto layout on the canvas: where a grid container's tracks are,
//! which cell a dragged layer would land in, and the marks for both.
//!
//! Laying a grid out is not free (the document is laid out on a copy), so
//! [`GridView`] keeps the tracks of the last container it was asked about
//! until the document changes.

use std::cell::RefCell;

use misketch_core::geometry::{Point, Rect};
use misketch_core::{Document, GridCell, GridTracks, NodeId};
use misketch_editor::snap::Segment;

/// The tracks of grid containers, cached per document revision. See the
/// module documentation.
#[derive(Default)]
pub struct GridView {
    cache: RefCell<Option<Cached>>,
}

struct Cached {
    container: NodeId,
    revision: u64,
    tracks: Option<GridTracks>,
}

impl GridView {
    /// The cell of the grid `container` under `point` (page coordinates):
    /// the column and row containing it, the nearest ones at the sides, and
    /// a new row past the last one below the grid. `None` unless it has
    /// grid auto layout.
    pub fn cell_at(
        &self,
        document: &Document,
        container: NodeId,
        point: Point,
    ) -> Option<GridCell> {
        let local = document.world_transform(container).inverse() * point;
        self.with_tracks(document, container, |tracks| {
            GridCell::at(
                track_index(&tracks.columns, local.x, false),
                track_index(&tracks.rows, local.y, true),
            )
        })
    }

    /// The outline of `cell` in `container`, in page coordinates (a row past
    /// the last is as tall as the last, one row gap below it).
    pub fn cell_quad(
        &self,
        document: &Document,
        container: NodeId,
        cell: GridCell,
    ) -> Option<[Point; 4]> {
        let row_gap = document.node(container)?.layout.cross_gap;
        let column_gap = document.node(container)?.layout.gap;
        let rect = self.with_tracks(document, container, |tracks| {
            let (x0, x1) = span(&tracks.columns, cell.column, cell.column_span, column_gap)?;
            let (y0, y1) = span(&tracks.rows, cell.row, cell.row_span, row_gap)?;
            Some(Rect::new(x0, y0, x1, y1))
        })??;
        let to_page = document.world_transform(container);
        Some(
            [
                Point::new(rect.x0, rect.y0),
                Point::new(rect.x1, rect.y0),
                Point::new(rect.x1, rect.y1),
                Point::new(rect.x0, rect.y1),
            ]
            .map(|corner| to_page * corner),
        )
    }

    /// The edges of every track of `container`, as lines across it in page
    /// coordinates; empty unless it has grid auto layout.
    pub fn track_lines(&self, document: &Document, container: NodeId) -> Vec<Segment> {
        let size = match document.node(container) {
            Some(node) => node.size,
            None => return Vec::new(),
        };
        let to_page = document.world_transform(container);
        let line = |from: Point, to: Point| Segment {
            from: to_page * from,
            to: to_page * to,
        };
        self.with_tracks(document, container, |tracks| {
            let edges = |list: &[(f64, f64)]| -> Vec<f64> {
                list.iter()
                    .flat_map(|(start, length)| [*start, start + length])
                    .collect()
            };
            let columns = edges(&tracks.columns)
                .into_iter()
                .map(|x| line(Point::new(x, 0.0), Point::new(x, size.height)));
            let rows = edges(&tracks.rows)
                .into_iter()
                .map(|y| line(Point::new(0.0, y), Point::new(size.width, y)));
            columns.chain(rows).collect()
        })
        .unwrap_or_default()
    }

    /// Runs `read` on the tracks of `container`, laying them out only when
    /// the container or the document changed since the last call.
    fn with_tracks<T>(
        &self,
        document: &Document,
        container: NodeId,
        read: impl FnOnce(&GridTracks) -> T,
    ) -> Option<T> {
        let mut cache = self.cache.borrow_mut();
        let current = cache.as_ref().is_some_and(|cached| {
            cached.container == container && cached.revision == document.revision()
        });
        if !current {
            *cache = Some(Cached {
                container,
                revision: document.revision(),
                tracks: document.grid_tracks(container),
            });
        }
        cache.as_ref()?.tracks.as_ref().map(read)
    }
}

/// The track containing `at`: the last one past the end, or with `extend`
/// one more.
fn track_index(tracks: &[(f64, f64)], at: f64, extend: bool) -> u32 {
    let last = tracks.len();
    tracks
        .iter()
        .position(|(start, length)| at < start + length)
        .unwrap_or(if extend { last } else { last.saturating_sub(1) }) as u32
}

/// Where `count` tracks from `first` start and end; tracks past the last
/// repeat it, `gap` apart.
fn span(tracks: &[(f64, f64)], first: u32, count: u32, gap: f64) -> Option<(f64, f64)> {
    let (last_start, last_length) = *tracks.last()?;
    let track = |index: usize| {
        tracks.get(index).copied().unwrap_or_else(|| {
            let beyond = (index + 1 - tracks.len()) as f64;
            (last_start + beyond * (last_length + gap), last_length)
        })
    };
    let first = first as usize;
    let (start, _) = track(first);
    let (end_start, end_length) = track(first + count.max(1) as usize - 1);
    Some((start, end_start + end_length))
}
