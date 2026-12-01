//! A spatial grid over a container's children, so queries on containers
//! with thousands of children look at a few cells instead of every child.
//!
//! The grid is persistent: updating it for a moved child shares everything
//! else, so it is updated per edit rather than rebuilt.

use imbl::{HashMap, Vector};
use kurbo::Rect;

/// Children of one container, by the grid cells their reach overlaps.
#[derive(Clone, Debug)]
pub(super) struct ChildGrid {
    /// The side of a cell, in the container's local pixels.
    cell: f64,
    cells: HashMap<(i64, i64), Vector<u32>>,
    /// Children too large for cells (they would fill too many).
    oversized: Vector<u32>,
}

impl ChildGrid {
    /// Containers with fewer children are scanned directly.
    const MIN_CHILDREN: usize = 64;
    /// Children covering more cells than this go in `oversized`.
    const MAX_CELLS_PER_CHILD: i64 = 16;
    /// Queries covering more cells than this scan directly instead.
    const MAX_CELLS_PER_QUERY: i64 = 256;

    /// A grid over the children's reach boxes (one per child, by position);
    /// `None` when there are too few children to need one.
    pub(super) fn build(reach: &Vector<Option<Rect>>) -> Option<Self> {
        if reach.len() < Self::MIN_CHILDREN {
            return None;
        }
        let boxes: Vec<Rect> = reach.iter().flatten().copied().filter(is_finite).collect();
        let extent = boxes
            .iter()
            .copied()
            .reduce(|union, rect| union.union(rect))?;
        // About two children per cell for evenly spread children, and never
        // smaller than a typical child.
        let mut sizes: Vec<f64> = boxes
            .iter()
            .map(|rect| rect.width().max(rect.height()))
            .collect();
        sizes.sort_by(f64::total_cmp);
        let typical = sizes.get(sizes.len() / 2).copied().unwrap_or(0.0);
        let spread = (extent.area() * 2.0 / boxes.len() as f64).sqrt();
        let cell = spread.max(typical).max(1.0);
        let mut grid = Self {
            cell,
            cells: HashMap::new(),
            oversized: Vector::new(),
        };
        for (position, rect) in reach.iter().enumerate() {
            grid.insert(position as u32, *rect);
        }
        Some(grid)
    }

    /// Records that child `position` now reaches `after` instead of `before`.
    pub(super) fn update(&mut self, position: u32, before: Option<Rect>, after: Option<Rect>) {
        if self.span(before) != self.span(after) {
            self.remove(position, before);
            self.insert(position, after);
        }
    }

    /// The positions of children that may overlap `area`, ascending and
    /// without duplicates; `None` when `area` is so large that scanning every
    /// child is cheaper.
    pub(super) fn candidates(&self, area: Rect) -> Option<Vec<usize>> {
        let (x0, y0, x1, y1) = self.cells_of(area)?;
        if (x1 - x0 + 1) * (y1 - y0 + 1) > Self::MAX_CELLS_PER_QUERY {
            return None;
        }
        let mut positions: Vec<usize> = self
            .oversized
            .iter()
            .map(|position| *position as usize)
            .collect();
        for x in x0..=x1 {
            for y in y0..=y1 {
                if let Some(cell) = self.cells.get(&(x, y)) {
                    positions.extend(cell.iter().map(|position| *position as usize));
                }
            }
        }
        positions.sort_unstable();
        positions.dedup();
        Some(positions)
    }

    fn insert(&mut self, position: u32, rect: Option<Rect>) {
        match self.span(rect) {
            Span::None => {}
            Span::Oversized => self.oversized.push_back(position),
            Span::Cells(x0, y0, x1, y1) => {
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        self.cells.entry((x, y)).or_default().push_back(position);
                    }
                }
            }
        }
    }

    fn remove(&mut self, position: u32, rect: Option<Rect>) {
        let remove_from = |list: &mut Vector<u32>| {
            if let Some(index) = list.index_of(&position) {
                list.remove(index);
            }
        };
        match self.span(rect) {
            Span::None => {}
            Span::Oversized => remove_from(&mut self.oversized),
            Span::Cells(x0, y0, x1, y1) => {
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        if let Some(cell) = self.cells.get_mut(&(x, y)) {
                            remove_from(cell);
                        }
                    }
                }
            }
        }
    }

    fn span(&self, rect: Option<Rect>) -> Span {
        let Some((x0, y0, x1, y1)) = rect.and_then(|rect| self.cells_of(rect)) else {
            return Span::None;
        };
        if (x1 - x0 + 1) * (y1 - y0 + 1) > Self::MAX_CELLS_PER_CHILD {
            Span::Oversized
        } else {
            Span::Cells(x0, y0, x1, y1)
        }
    }

    /// The cells `rect` overlaps, inclusive; `None` for boxes that are not
    /// finite.
    fn cells_of(&self, rect: Rect) -> Option<(i64, i64, i64, i64)> {
        if !is_finite(&rect) {
            return None;
        }
        // Clamped so absurd coordinates cannot overflow the cell counts.
        let index = |value: f64| (value / self.cell).floor().clamp(-1e12, 1e12) as i64;
        Some((
            index(rect.x0),
            index(rect.y0),
            index(rect.x1),
            index(rect.y1),
        ))
    }
}

/// Where a child sits in the grid.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Span {
    /// Nowhere: it reaches nothing.
    None,
    /// In the list of children too large for cells.
    Oversized,
    /// In these cells, inclusive.
    Cells(i64, i64, i64, i64),
}

fn is_finite(rect: &Rect) -> bool {
    rect.x0.is_finite() && rect.y0.is_finite() && rect.x1.is_finite() && rect.y1.is_finite()
}
