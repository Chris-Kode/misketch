//! A spatial index over the children of a container with many of them, so
//! drawing a tile and updating bounds cost what the tile or the change
//! touches, not the number of siblings.

use kurbo::Rect;
use misketch_core::NodeId;

use crate::geometry::union;

/// Containers with at least this many children get a grid.
pub(crate) const LARGE: usize = 64;

/// Children wider than this many cells are kept in one list instead.
const MAX_CELLS: i64 = 64;

/// Children by the grid cells their bounds overlap, in the container's
/// local coordinates. Cheap to clone (persistent maps), so every snapshot
/// keeps its own.
#[derive(Clone, Debug)]
pub(crate) struct ChildGrid {
    cell: f64,
    cells: imbl::HashMap<(i32, i32), imbl::Vector<NodeId>>,
    /// The cells each child is in; children absent here draw nothing.
    spans: imbl::HashMap<NodeId, Span>,
    /// Children covering too many cells to file, checked on every query.
    wide: imbl::OrdSet<NodeId>,
    /// Position of each child among its siblings.
    order: imbl::HashMap<NodeId, u32>,
    /// Everything the children paint. Only grows between rebuilds, which
    /// keeps updates independent of the number of children.
    content: Option<Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Span {
    Cells(i32, i32, i32, i32),
    Wide,
}

impl ChildGrid {
    /// A grid over `children` (in sibling order) with their bounds in the
    /// container's coordinates (`None` for children that draw nothing).
    pub(crate) fn new(children: &[(NodeId, Option<Rect>)]) -> Self {
        let content = children
            .iter()
            .fold(None, |content, (_, bounds)| union(content, *bounds));
        // About four children per cell for evenly spread layers.
        let cell = content.map_or(1.0, |content| {
            let side = content.width().max(content.height()).max(1.0);
            (side / (children.len() as f64 / 4.0).sqrt().max(1.0)).max(1.0)
        });
        let mut grid = Self {
            cell,
            cells: imbl::HashMap::new(),
            spans: imbl::HashMap::new(),
            wide: imbl::OrdSet::new(),
            order: children
                .iter()
                .enumerate()
                .map(|(index, (id, _))| (*id, index as u32))
                .collect(),
            content,
        };
        for (id, bounds) in children {
            grid.place(*id, *bounds);
        }
        grid
    }

    /// Everything the children paint (possibly more, after changes).
    pub(crate) fn content(&self) -> Option<Rect> {
        self.content
    }

    /// The child's position among its siblings.
    pub(crate) fn position(&self, child: NodeId) -> Option<usize> {
        self.order.get(&child).map(|index| *index as usize)
    }

    /// Records that a child's bounds are now `bounds`.
    pub(crate) fn update(&mut self, child: NodeId, bounds: Option<Rect>) {
        self.content = union(self.content, bounds);
        let span = bounds.map(|bounds| self.span_of(bounds));
        if self.spans.get(&child).copied() == span {
            return;
        }
        self.remove(child);
        self.place(child, bounds);
    }

    /// The children whose bounds may overlap `area`, in sibling order.
    pub(crate) fn query(&self, area: Rect) -> Vec<NodeId> {
        let mut found: Vec<NodeId> = self.wide.iter().copied().collect();
        let index = |value: f64| (value / self.cell).floor().clamp(-1e9, 1e9) as i64;
        let (x0, y0, x1, y1) = (
            index(area.x0),
            index(area.y0),
            index(area.x1),
            index(area.y1),
        );
        let range = (x1 - x0 + 1).saturating_mul(y1 - y0 + 1);
        if range <= self.cells.len() as i64 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if let Some(cell) = self.cells.get(&(x as i32, y as i32)) {
                        found.extend(cell.iter().copied());
                    }
                }
            }
        } else {
            // A large area: visit the occupied cells instead of the range.
            for ((x, y), cell) in &self.cells {
                let (x, y) = (i64::from(*x), i64::from(*y));
                if (x0..=x1).contains(&x) && (y0..=y1).contains(&y) {
                    found.extend(cell.iter().copied());
                }
            }
        }
        found.sort_unstable_by_key(|id| self.order.get(id).copied().unwrap_or(u32::MAX));
        found.dedup();
        found
    }

    fn span_of(&self, bounds: Rect) -> Span {
        let index = |value: f64| (value / self.cell).floor().clamp(-1e9, 1e9) as i64;
        let (x0, y0, x1, y1) = (
            index(bounds.x0),
            index(bounds.y0),
            index(bounds.x1),
            index(bounds.y1),
        );
        if (x1 - x0 + 1) * (y1 - y0 + 1) > MAX_CELLS
            || x0 < i64::from(i32::MIN)
            || x1 > i64::from(i32::MAX)
        {
            return Span::Wide;
        }
        Span::Cells(x0 as i32, y0 as i32, x1 as i32, y1 as i32)
    }

    fn place(&mut self, child: NodeId, bounds: Option<Rect>) {
        let Some(bounds) = bounds else {
            return;
        };
        let span = self.span_of(bounds);
        self.spans.insert(child, span);
        match span {
            Span::Wide => {
                self.wide.insert(child);
            }
            Span::Cells(x0, y0, x1, y1) => {
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        self.cells.entry((x, y)).or_default().push_back(child);
                    }
                }
            }
        }
    }

    fn remove(&mut self, child: NodeId) {
        match self.spans.remove(&child) {
            None => {}
            Some(Span::Wide) => {
                self.wide.remove(&child);
            }
            Some(Span::Cells(x0, y0, x1, y1)) => {
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        if let Some(cell) = self.cells.get_mut(&(x, y))
                            && let Some(at) = cell.index_of(&child)
                        {
                            cell.remove(at);
                        }
                    }
                }
            }
        }
    }
}
