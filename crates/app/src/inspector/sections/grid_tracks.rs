//! The tracks of grid auto layout frames, columns or rows: one row per
//! track with its type (fixed pixels, a fill share, or hug) and its value,
//! with add and remove. Every change runs `grid.set` on each frame with its
//! whole list of tracks on that axis.

use gpui::{App, Context, Div, IntoElement, Window, div, prelude::*};
use misketch_core::{LayoutMode, Node, Track};
use misketch_editor::{Targets, commands::GridSet};

use super::{Controls, cell, held_row, row_with};
use crate::{
    components::IconButton,
    icons::Icon,
    inspector::{
        Edits, Inspection, Shared, Write,
        bind::{Choice, NumberControl, Opt, Property},
    },
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// Columns or rows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    Columns,
    Rows,
}

impl Axis {
    fn tracks(self, node: &Node) -> &[Track] {
        match self {
            Axis::Columns => &node.grid.columns,
            Axis::Rows => &node.grid.rows,
        }
    }

    /// `grid.set` giving `node` these tracks on this axis.
    fn set(self, node: &Node, tracks: Vec<Track>) -> Write {
        let layers = Targets::layers([node.id()]);
        Write::command(match self {
            Axis::Columns => GridSet {
                layers,
                columns: Some(tracks),
                ..GridSet::default()
            },
            Axis::Rows => GridSet {
                layers,
                rows: Some(tracks),
                ..GridSet::default()
            },
        })
    }

    /// Changes each selected grid's tracks on this axis.
    fn change(self, change: impl Fn(&mut Vec<Track>) + 'static) -> Write {
        Write::steps(move |start, session, cx| {
            for node in start.nodes().iter().filter(|node| is_grid(node)) {
                let mut tracks = self.tracks(node).to_vec();
                change(&mut tracks);
                self.set(node, tracks).apply(start, session, cx);
            }
        })
    }
}

fn is_grid(node: &Node) -> bool {
    node.layout.mode == LayoutMode::Grid
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrackKind {
    Fixed,
    Fill,
    Hug,
}

fn kind_of(track: &Track) -> TrackKind {
    match track {
        Track::Fixed(_) => TrackKind::Fixed,
        Track::Fill(_) => TrackKind::Fill,
        Track::Hug => TrackKind::Hug,
    }
}

/// A property of track `index` on `axis` of each selected grid.
fn track<T: Clone + PartialEq + 'static>(
    axis: Axis,
    index: usize,
    read: impl Fn(&Track) -> Option<T> + 'static,
    write: impl Fn(&Track, &T) -> Track + 'static,
) -> Property<T> {
    Property::new(
        &["grid"],
        move |node| {
            is_grid(node)
                .then(|| axis.tracks(node).get(index))
                .flatten()
                .and_then(&read)
        },
        |_, _| None,
    )
    .routed(move |node, value| {
        let mut tracks = axis.tracks(node).to_vec();
        let track = tracks.get_mut(index)?;
        *track = write(track, value);
        Some(axis.set(node, tracks))
    })
}

struct TrackRow {
    kind: Choice<TrackKind>,
    value: NumberControl,
    /// Whether the track has a value (not hug).
    valued: bool,
}

/// The track list of one axis.
pub(crate) struct TrackList {
    axis: Axis,
    edits: Edits,
    rows: Vec<TrackRow>,
    /// The number of tracks, when the selected grids agree.
    count: Option<Shared<usize>>,
}

impl TrackList {
    /// An empty list for `axis`.
    pub fn new(axis: Axis, edits: &Edits) -> Self {
        Self {
            axis,
            edits: edits.clone(),
            rows: Vec::new(),
            count: None,
        }
    }

    /// Brings the list up to date with `inspection`, adding controls for
    /// new tracks.
    pub fn show<V: 'static>(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let axis = self.axis;
        self.count = inspection
            .selection
            .common(|node| is_grid(node).then(|| axis.tracks(node).len()));
        let count = match self.count {
            Some(Shared::Same(count)) => count,
            _ => 0,
        };
        while self.rows.len() < count {
            let index = self.rows.len();
            let mut controls = Controls::new(&self.edits, window, cx);
            let kind = controls.select(
                vec![
                    Opt::new(TrackKind::Fixed, "Fixed"),
                    Opt::new(TrackKind::Fill, "Fill"),
                    Opt::new(TrackKind::Hug, "Hug"),
                ],
                track(
                    axis,
                    index,
                    |track| Some(kind_of(track)),
                    |track, kind| match (kind, track) {
                        _ if kind_of(track) == *kind => *track,
                        (TrackKind::Fixed, _) => Track::Fixed(100.),
                        (TrackKind::Fill, _) => Track::Fill(1.),
                        (TrackKind::Hug, _) => Track::Hug,
                    },
                ),
            );
            let value = controls.number_in(
                "",
                "",
                (0., f64::MAX),
                track(
                    axis,
                    index,
                    |track| match track {
                        Track::Fixed(value) | Track::Fill(value) => Some(*value),
                        Track::Hug => None,
                    },
                    |track, value| match track {
                        Track::Fixed(_) => Track::Fixed(value.max(0.)),
                        // A share of nothing would hide the track.
                        Track::Fill(_) => Track::Fill(value.max(0.01)),
                        Track::Hug => Track::Hug,
                    },
                ),
            );
            self.rows.push(TrackRow {
                kind,
                value,
                valued: false,
            });
        }
        self.rows.truncate(count);
        for row in &mut self.rows {
            row.kind.show(inspection, cx);
            row.valued = row.value.show(inspection, window, cx);
        }
    }

    /// The axis' title with add, then a row per track.
    pub fn render(&self, cx: &App) -> Div {
        let colors = *Theme::of(cx).colors();
        let axis = self.axis;
        let (title, name) = match axis {
            Axis::Columns => ("Columns", "column"),
            Axis::Rows => ("Rows", "row"),
        };
        let edits = self.edits.clone();
        let add = IconButton::new(
            ("add-track", axis as usize),
            Icon::Plus,
            format!("Add {name}"),
        )
        .on_click(move |_, _, cx| {
            edits.commit(axis.change(|tracks| tracks.push(Track::Fill(1.))), cx)
        });
        let header = row_with(
            [div()
                .type_style(TypeStyle::Label)
                .text_color(colors.text_2)
                .child(title)
                .into_any_element()],
            add,
        );
        let mixed = matches!(self.count, Some(Shared::Mixed)).then(|| {
            div()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text_2)
                .child("Mixed")
        });
        let rows = self.rows.iter().enumerate().map(|(index, row)| {
            let edits = self.edits.clone();
            let remove = IconButton::new(
                ("remove-track", axis as usize * 1000 + index),
                Icon::Minus,
                format!("Remove {name}"),
            )
            .on_click(move |_, _, cx| {
                edits.commit(
                    axis.change(move |tracks| {
                        if index < tracks.len() {
                            tracks.remove(index);
                        }
                    }),
                    cx,
                )
            });
            let value = if row.valued {
                cell(row.value.field())
            } else {
                div().into_any_element()
            };
            held_row(
                row_with(
                    [
                        row.kind
                            .element(("track-kind", axis as usize * 1000 + index)),
                        value,
                    ],
                    remove,
                ),
                row.value.is_held(),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(header)
            .children(mixed)
            .children(rows)
    }
}
