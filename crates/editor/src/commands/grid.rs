//! Grid auto layout: tracks, and placing children in cells.

use kurbo::Point;
use misketch_core::{GridCell, GridLayout, GridTracks, NodeId, NodeKind, Track};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<GridSet>();
    registry.add::<GridPlace>();
    registry.add::<GridTrackList>();
    registry.add::<GridCellAt>();
}

/// The targets that can hold a grid (frames, components, instances).
///
/// # Errors
///
/// Fails if none can.
fn containers(context: &Context, targets: &Targets) -> Result<Vec<NodeId>, CommandError> {
    let document = context.document();
    let found: Vec<NodeId> = context
        .targets(targets)?
        .into_iter()
        .filter(|id| {
            document.node(*id).is_some_and(|node| {
                matches!(
                    node.kind,
                    NodeKind::Frame
                        | NodeKind::Component
                        | NodeKind::ComponentSet
                        | NodeKind::Instance
                )
            })
        })
        .collect();
    if found.is_empty() {
        return Err(CommandError::failed(
            "None of these layers is a frame. Grid auto layout goes on frames, components and instances.",
        ));
    }
    Ok(found)
}

/// The grid container `id`, checked.
///
/// # Errors
///
/// Fails unless `id` has grid auto layout.
fn grid(context: &Context, id: NodeId) -> Result<GridTracks, CommandError> {
    context.document().grid_tracks(id).ok_or_else(|| {
        CommandError::failed(format!(
            "Layer {id} has no grid auto layout. Turn it on with grid.set."
        ))
    })
}

/// Turns on or changes grid auto layout.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct GridSet {
    /// Frames to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Column widths, left to right: `{"type": "fixed", "value": 120}`,
    /// `{"type": "fill", "value": 1}` (a share of the room left) or
    /// `{"type": "hug"}`. Omit to keep the current columns (two equal fill
    /// columns for a frame that has none).
    pub columns: Option<Vec<Track>>,
    /// Row heights, top to bottom, likewise. Omit to keep the current rows;
    /// rows are added as needed for the children either way.
    pub rows: Option<Vec<Track>>,
    /// Space between columns, in pixels.
    pub column_gap: Option<f64>,
    /// Space between rows, in pixels.
    pub row_gap: Option<f64>,
}

impl Command for GridSet {
    type Output = ();
    const ID: &'static str = "grid.set";
    const LABEL: &'static str = "Set grid layout";
    const DESCRIPTION: &'static str = "Gives frames grid auto layout, or changes its tracks and gaps. Children keep the cells they were placed in; the others fill the grid row by row, adding rows as needed. Alignment within cells, padding and sizing use the auto layout settings (auto_layout.set, sizing.set). Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = containers(context, &self.layers)?;
        let invalid = |tracks: &Option<Vec<Track>>| {
            tracks.as_ref().is_some_and(|tracks| {
                tracks.iter().any(|track| match track {
                    Track::Fixed(length) | Track::Fill(length) => length.is_nan() || *length < 0.0,
                    Track::Hug => false,
                })
            })
        };
        if invalid(&self.columns) || invalid(&self.rows) {
            return Err(CommandError::failed(
                "Track lengths and fill weights must be zero or more.",
            ));
        }
        context.edit(|edit| {
            for id in layers {
                let Some(node) = edit.node(id) else { continue };
                let mut grid: GridLayout = node.grid.clone();
                if let Some(columns) = &self.columns {
                    grid.columns.clone_from(columns);
                } else if grid.columns.is_empty() {
                    grid.columns = vec![Track::Fill(1.0), Track::Fill(1.0)];
                }
                if let Some(rows) = &self.rows {
                    grid.rows.clone_from(rows);
                }
                edit.set_grid(id, grid);
                edit.update(id, |node| {
                    if let Some(gap) = self.column_gap {
                        node.layout.gap = gap;
                    }
                    if let Some(gap) = self.row_gap {
                        node.layout.cross_gap = gap;
                    }
                });
            }
        });
        Ok(())
    }
}

/// Places children in grid cells.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct GridPlace {
    /// Children of a grid to place. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The column, counted from 0. Omit both `column` and `row` to let the
    /// layers take the first free cells.
    pub column: Option<u32>,
    /// The row, counted from 0.
    pub row: Option<u32>,
    /// How many columns each spans. Defaults to 1.
    pub column_span: Option<u32>,
    /// How many rows each spans. Defaults to 1.
    pub row_span: Option<u32>,
}

impl Command for GridPlace {
    type Output = ();
    const ID: &'static str = "grid.place";
    const LABEL: &'static str = "Place in grid";
    const DESCRIPTION: &'static str = "Puts children of a grid auto layout in a cell, spanning columns and rows if asked (a cell beyond the last track adds tracks), or with no cell given lets them take the first free cells. Returns nothing.";
    const CATEGORY: Category = Category::Layout;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        let document = context.document();
        let in_grid = layers.iter().all(|id| {
            document
                .parent(*id)
                .is_some_and(|parent| document.grid_tracks(parent).is_some())
        });
        if !in_grid {
            return Err(CommandError::failed(
                "Only children of a grid auto layout can be placed in cells.",
            ));
        }
        let cell = match (self.column, self.row) {
            (None, None) => None,
            (column, row) => Some(GridCell {
                column: column.unwrap_or(0),
                row: row.unwrap_or(0),
                column_span: self.column_span.unwrap_or(1).max(1),
                row_span: self.row_span.unwrap_or(1).max(1),
            }),
        };
        context.edit(|edit| {
            for id in layers {
                edit.place_in_grid(id, cell);
            }
        });
        Ok(())
    }
}

/// Lists a grid's tracks.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct GridTrackList {
    /// A grid container. Omit to use the first selected layer.
    pub layer: Option<NodeId>,
}

impl Command for GridTrackList {
    type Output = GridTracks;
    const ID: &'static str = "grid.tracks";
    const LABEL: &'static str = "List grid tracks";
    const DESCRIPTION: &'static str = "Returns where a grid's columns and rows are as laid out, each as [start, length] in the container's coordinates, including tracks added for children beyond the defined ones.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<GridTracks, CommandError> {
        let layers = context.targets(&Targets(self.layer.map(|layer| vec![layer])))?;
        grid(context, layers[0])
    }
}

/// Finds the grid cell under a point.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct GridCellAt {
    /// The grid container.
    pub container: NodeId,
    /// X in page coordinates.
    pub x: f64,
    /// Y in page coordinates.
    pub y: f64,
}

impl Command for GridCellAt {
    type Output = GridCell;
    const ID: &'static str = "grid.cell_at";
    const LABEL: &'static str = "Grid cell at point";
    const DESCRIPTION: &'static str = "Returns the cell of a grid under a page point, as dropping a layer there would place it (the nearest column at the sides, a new row below the grid).";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<GridCell, CommandError> {
        grid(context, self.container)?;
        context
            .document()
            .grid_cell_at(self.container, Point::new(self.x, self.y))
            .ok_or_else(|| CommandError::failed("This layer has no grid auto layout."))
    }
}
