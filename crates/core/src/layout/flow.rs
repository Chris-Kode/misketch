//! The auto layout algorithm: sizes and positions the children of an auto
//! layout container the way Figma does.
//!
//! Widths are resolved before heights, for every container direction,
//! because a child's height can depend on its width (wrapping text, nested
//! vertical layouts) but never the other way around.

use std::ops::Range;

use kurbo::{Point, Rect, Size};

use super::solver::{
    Orientation, Solver, clamp_size, fits_children, flows, footprint, orientation, same_size,
};
use crate::{
    AlignContent, AutoLayout, CrossAlign, LayoutMode, Node, NodeId, NodeKind, PrimaryAlign, Sizing,
    StrokeAlign, text,
};

/// How an auto layout container's width or height is decided during a pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Extent {
    /// Fit the content.
    Hug,
    /// This many pixels.
    Fixed(f64),
}

/// The result of laying out one container: its size and the box of each
/// child in the flow, in the container's coordinates.
#[derive(Debug, Default)]
pub(super) struct Arrangement {
    pub(super) size: Size,
    pub(super) placements: Vec<(NodeId, Rect)>,
}

/// One child in the flow, in the container's axes (index 0 is x, 1 is y).
#[derive(Debug)]
pub(super) struct Entry {
    pub(super) id: NodeId,
    /// The node's local axes are swapped relative to the container's.
    pub(super) sideways: bool,
    pub(super) sizing: [Sizing; 2],
    pub(super) min: [f64; 2],
    pub(super) max: [f64; 2],
    /// Room the child's stroke takes outside its box, before and after.
    pub(super) outset: [[f64; 2]; 2],
    /// The footprint size: the stored one at first, then the resolved one.
    pub(super) size: [f64; 2],
    pub(super) position: [f64; 2],
    /// Distance from the top of the entry (outset included) to its first
    /// baseline.
    pub(super) baseline: f64,
}

impl Entry {
    pub(super) fn total(&self, axis: usize) -> f64 {
        self.size[axis] + self.outset[axis][0] + self.outset[axis][1]
    }

    pub(super) fn clamp(&self, axis: usize, length: f64) -> f64 {
        length
            .max(self.min[axis])
            .min(self.max[axis].max(self.min[axis]))
    }
}

/// One line of entries and its extent across the flow.
struct Line {
    entries: Range<usize>,
    cross: f64,
    baseline: f64,
}

impl Solver<'_, '_> {
    /// Lays out the auto layout container `id`: decides its size along each
    /// axis from `extent`, writes it (keeping the top-left corner where it
    /// is), lets absolute children follow their constraints, and places every
    /// child in the flow, laying out nested containers as needed.
    pub(super) fn lay_out(&mut self, id: NodeId, extent: [Extent; 2]) {
        self.pending.remove(&id);
        let Some(node) = self.node(id) else { return };
        let (old_size, transform, kind) = (node.size, node.transform, node.kind);
        let arrangement = self.arrange(id, extent);
        let size = clamp_size(kind, arrangement.size);
        if !same_size(size, old_size) {
            self.set_box(id, size, transform);
            self.follow_constraints(id, old_size);
        }
        for (child, target) in arrangement.placements {
            self.place(child, target);
        }
    }

    /// The extent an auto layout container uses when nothing outside
    /// decides its size: hug where it hugs, its stored size elsewhere.
    pub(super) fn own_extent(node: &Node) -> [Extent; 2] {
        let item = node.layout_item;
        let extent = |sizing: Sizing, stored: f64| match sizing {
            Sizing::Hug => Extent::Hug,
            _ => Extent::Fixed(stored),
        };
        [
            extent(item.width, node.size.width),
            extent(item.height, node.size.height),
        ]
    }

    /// Computes the layout of container `id` without writing anything.
    pub(super) fn arrange(&mut self, id: NodeId, extent: [Extent; 2]) -> Arrangement {
        let Some(container) = self.node(id) else {
            return Arrangement::default();
        };
        if container.layout.mode == LayoutMode::Grid {
            return self.arrange_grid(id, extent).arrangement;
        }
        let layout = container.layout;
        let padding = padding(container);
        let limits = limits(container);
        let primary = usize::from(layout.mode == LayoutMode::Vertical);
        let cross = 1 - primary;
        let wraps = layout.wrap && primary == 0 && matches!(extent[0], Extent::Fixed(_));
        let mut entries = self.entries(id);
        let mut lines = vec![Line {
            entries: 0..entries.len(),
            cross: 0.0,
            baseline: 0.0,
        }];

        let mut size = [0.0; 2];
        for axis in [0, 1] {
            let padding_total = padding[axis][0] + padding[axis][1];
            let inner = match extent[axis] {
                Extent::Fixed(length) => Some((length - padding_total).max(0.0)),
                Extent::Hug => None,
            };
            let content = if axis == primary {
                self.size_primary(&mut entries, &mut lines, inner, &layout, wraps)
            } else {
                self.size_cross(&mut entries, &mut lines, axis, inner, &layout, wraps)
            };
            size[axis] = match extent[axis] {
                Extent::Fixed(length) => length,
                Extent::Hug => (content + padding_total)
                    .max(limits[axis].0)
                    .min(limits[axis].1.max(limits[axis].0)),
            };
            if axis == cross {
                let inner = (size[axis] - padding_total).max(0.0);
                stretch_across(&mut entries, &mut lines, axis, inner, wraps);
            }
        }

        let inner = [0, 1].map(|axis| size[axis] - padding[axis][0] - padding[axis][1]);
        position_along(
            &mut entries,
            &lines,
            primary,
            inner[primary],
            padding[primary][0],
            &layout,
        );
        position_across(
            &mut entries,
            &lines,
            cross,
            inner[cross],
            padding[cross][0],
            &layout,
            wraps,
        );

        Arrangement {
            size: Size::new(size[0], size[1]),
            placements: entries
                .iter()
                .map(|entry| {
                    let origin = Point::new(entry.position[0], entry.position[1]);
                    let size = Size::new(entry.size[0], entry.size[1]);
                    (entry.id, Rect::from_origin_size(origin, size))
                })
                .collect(),
        }
    }

    /// Sizes entries along the flow, breaking lines when wrapping and sharing
    /// free space among fill children. Returns the content length.
    fn size_primary(
        &mut self,
        entries: &mut [Entry],
        lines: &mut Vec<Line>,
        inner: Option<f64>,
        layout: &AutoLayout,
        wraps: bool,
    ) -> f64 {
        let axis = usize::from(layout.mode == LayoutMode::Vertical);
        for entry in entries.iter_mut() {
            if entry.sizing[axis] != Sizing::Fill || inner.is_none() || wraps {
                entry.size[axis] = self.natural(entry, axis);
            }
        }
        if let (true, Some(inner)) = (wraps, inner) {
            *lines = break_lines(entries, inner, layout.gap);
        }
        if let Some(inner) = inner {
            let spacing = if layout.primary_align == PrimaryAlign::SpaceBetween {
                0.0
            } else {
                layout.gap
            };
            for line in lines.iter() {
                distribute(&mut entries[line.entries.clone()], axis, inner, spacing);
            }
        }
        lines
            .iter()
            .map(|line| length_along(&entries[line.entries.clone()], axis, layout.gap))
            .fold(0.0, f64::max)
    }

    /// Sizes entries across the flow and measures each line. Fill children
    /// take the container's inner size when it is known; otherwise they are
    /// measured and stretched once the container's size is decided. Returns
    /// the content extent.
    fn size_cross(
        &mut self,
        entries: &mut [Entry],
        lines: &mut [Line],
        axis: usize,
        inner: Option<f64>,
        layout: &AutoLayout,
        wraps: bool,
    ) -> f64 {
        for entry in entries.iter_mut() {
            entry.size[axis] = match (entry.sizing[axis], inner) {
                (Sizing::Fill, Some(inner)) if !wraps => {
                    entry.clamp(axis, inner - entry.outset[axis][0] - entry.outset[axis][1])
                }
                _ => self.natural(entry, axis),
            };
        }
        let baseline = axis == 1 && layout.cross_align == CrossAlign::Baseline;
        if baseline {
            for entry in entries.iter_mut() {
                entry.baseline = self.baseline(entry);
            }
        }
        for line in lines.iter_mut() {
            let members = &entries[line.entries.clone()];
            if baseline {
                line.baseline = members.iter().map(|e| e.baseline).fold(0.0, f64::max);
                line.cross = members
                    .iter()
                    .map(|e| line.baseline - e.baseline + e.total(axis))
                    .fold(0.0, f64::max);
            } else {
                line.cross = members.iter().map(|e| e.total(axis)).fold(0.0, f64::max);
            }
        }
        if wraps {
            let gaps = layout.cross_gap * lines.len().saturating_sub(1) as f64;
            lines.iter().map(|line| line.cross).sum::<f64>() + gaps
        } else {
            lines.iter().map(|line| line.cross).fold(0.0, f64::max)
        }
    }

    /// The length an entry takes along `axis` when nothing imposes it,
    /// knowing its already resolved width when measuring its height.
    pub(super) fn natural(&mut self, entry: &Entry, axis: usize) -> f64 {
        if entry.sizing[axis] == Sizing::Fixed {
            return entry.size[axis];
        }
        let other = 1 - axis;
        let other_known = axis == 1 || entry.sizing[other] == Sizing::Fixed;
        let mut imposed = [None, None];
        if other_known {
            imposed[other] = Some(entry.size[other]);
        }
        if entry.sideways {
            imposed.swap(0, 1);
        }
        let measured = self.measure(entry.id, imposed[0], imposed[1]);
        let mut measured = [measured.width, measured.height];
        if entry.sideways {
            measured.swap(0, 1);
        }
        entry.clamp(axis, measured[axis])
    }

    /// The size node `id` takes in its own axes when its width and height
    /// are imposed (`Some`) or left to the node (`None`): auto layout
    /// containers hug their content, text fits its characters, and anything
    /// else keeps its stored size.
    fn measure(&mut self, id: NodeId, width: Option<f64>, height: Option<f64>) -> Size {
        let key = (id, width.map(f64::to_bits), height.map(f64::to_bits));
        if let Some(size) = self.measured.get(&key) {
            return *size;
        }
        let Some(node) = self.node(id) else {
            return Size::ZERO;
        };
        let stored = node.size;
        let size = if node.kind == NodeKind::Text {
            let given = Size::new(
                width.unwrap_or(stored.width),
                height.unwrap_or(stored.height),
            );
            let fitted = text::fitted_size(&node.text, given);
            Size::new(
                width.unwrap_or(fitted.width),
                height.unwrap_or(fitted.height),
            )
        } else if flows(node) {
            let item = node.layout_item;
            let extent = |imposed: Option<f64>, sizing: Sizing, stored: f64| match imposed {
                Some(length) => Extent::Fixed(length),
                None if sizing == Sizing::Fixed => Extent::Fixed(stored),
                None => Extent::Hug,
            };
            let extent = [
                extent(width, item.width, stored.width),
                extent(height, item.height, stored.height),
            ];
            self.arrange(id, extent).size
        } else {
            Size::new(
                width.unwrap_or(stored.width),
                height.unwrap_or(stored.height),
            )
        };
        self.measured.insert(key, size);
        size
    }

    /// Distance from the top of an entry to its first text baseline; the
    /// bottom of its box when it has none.
    fn baseline(&mut self, entry: &Entry) -> f64 {
        let top = entry.outset[1][0];
        let size = Size::new(entry.size[0], entry.size[1]);
        let upright = self
            .node(entry.id)
            .is_some_and(|node| orientation(node.transform) == Orientation::Upright);
        let baseline = if upright {
            self.first_baseline(entry.id, size)
        } else {
            None
        };
        top + baseline.unwrap_or(entry.size[1])
    }

    /// The first baseline of node `id` laid out at `size`, from its top: a
    /// text's first line, or for an auto layout container the first
    /// baseline of the first child in its flow that has one (as Figma
    /// aligns nested auto layout by the first text inside).
    pub(super) fn first_baseline(&mut self, id: NodeId, size: Size) -> Option<f64> {
        let node = self.node(id)?;
        if node.kind == NodeKind::Text {
            return text::layout(&node.text, size)
                .lines
                .first()
                .map(|line| line.baseline);
        }
        if !flows(node) {
            return None;
        }
        let arrangement = self.arrange(id, [Extent::Fixed(size.width), Extent::Fixed(size.height)]);
        arrangement
            .placements
            .into_iter()
            .find_map(|(child, rect)| {
                let upright = self
                    .node(child)
                    .is_some_and(|node| orientation(node.transform) == Orientation::Upright);
                if !upright {
                    return None;
                }
                Some(rect.y0 + self.first_baseline(child, rect.size())?)
            })
    }

    /// The children of container `id` that take part in its flow.
    pub(super) fn entries(&self, id: NodeId) -> Vec<Entry> {
        let Some(container) = self.node(id) else {
            return Vec::new();
        };
        let strokes_included = container.layout.strokes_included;
        container
            .children()
            .iter()
            .filter_map(|child| self.node(*child))
            .filter(|node| node.visible && !node.layout_item.absolute)
            .map(|node| {
                let item = node.layout_item;
                let orientation = orientation(node.transform);
                let mut sizing = [item.width, item.height];
                if fits_children(node.kind) || orientation == Orientation::Tilted {
                    sizing = [Sizing::Fixed; 2];
                }
                let mut min = [item.min_width, item.min_height].map(|v| v.unwrap_or(0.0));
                let mut max = [item.max_width, item.max_height].map(|v| v.unwrap_or(f64::INFINITY));
                let sideways = orientation == Orientation::Sideways;
                if sideways {
                    sizing.swap(0, 1);
                    min.swap(0, 1);
                    max.swap(0, 1);
                }
                let outset = if strokes_included {
                    stroke_extent(node, StrokeAlign::Outside)
                } else {
                    0.0
                };
                let footprint = footprint(node);
                Entry {
                    id: node.id(),
                    sideways,
                    sizing,
                    min,
                    max,
                    outset: [[outset; 2]; 2],
                    size: [footprint.width(), footprint.height()],
                    position: [0.0; 2],
                    baseline: 0.0,
                }
            })
            .collect()
    }
}

/// Splits entries into lines that fit `inner` along x; every line holds at
/// least one entry.
fn break_lines(entries: &[Entry], inner: f64, gap: f64) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut used = 0.0;
    for (index, entry) in entries.iter().enumerate() {
        let total = entry.total(0);
        if index > start && used + gap + total > inner + super::solver::TOLERANCE {
            lines.push(start..index);
            start = index;
            used = total;
        } else if index > start {
            used += gap + total;
        } else {
            used = total;
        }
    }
    lines.push(start..entries.len());
    lines
        .into_iter()
        .map(|entries| Line {
            entries,
            cross: 0.0,
            baseline: 0.0,
        })
        .collect()
}

/// Shares the room left in one line among its fill entries, respecting
/// their minimum and maximum sizes the way flexible boxes do: entries whose
/// limit binds are frozen at it and the rest is shared again.
fn distribute(entries: &mut [Entry], axis: usize, inner: f64, spacing: f64) {
    let mut open: Vec<usize> = (0..entries.len())
        .filter(|index| entries[*index].sizing[axis] == Sizing::Fill)
        .collect();
    if open.is_empty() {
        return;
    }
    let occupied: f64 = entries
        .iter()
        .map(|entry| match entry.sizing[axis] {
            Sizing::Fill => entry.outset[axis][0] + entry.outset[axis][1],
            _ => entry.total(axis),
        })
        .sum();
    let mut remaining = inner - occupied - spacing * (entries.len() - 1) as f64;
    while !open.is_empty() {
        let share = (remaining / open.len() as f64).max(0.0);
        let violation: f64 = open
            .iter()
            .map(|index| entries[*index].clamp(axis, share) - share)
            .sum();
        if violation.abs() <= super::solver::TOLERANCE {
            for index in open {
                entries[index].size[axis] = entries[index].clamp(axis, share);
            }
            return;
        }
        open.retain(|index| {
            let entry = &mut entries[*index];
            let clamped = entry.clamp(axis, share);
            let frozen =
                (violation > 0.0 && clamped > share) || (violation < 0.0 && clamped < share);
            if frozen {
                entry.size[axis] = clamped;
                remaining -= clamped;
            }
            !frozen
        });
    }
}

/// Stretches fill entries across the flow to the line they are in.
fn stretch_across(entries: &mut [Entry], lines: &mut [Line], axis: usize, inner: f64, wraps: bool) {
    if !wraps {
        lines[0].cross = inner;
    }
    for line in lines.iter() {
        for entry in &mut entries[line.entries.clone()] {
            if entry.sizing[axis] == Sizing::Fill {
                let outsets = entry.outset[axis][0] + entry.outset[axis][1];
                entry.size[axis] = entry.clamp(axis, line.cross - outsets);
            }
        }
    }
}

/// The length entries take along the flow with `gap` between them.
fn length_along(entries: &[Entry], axis: usize, gap: f64) -> f64 {
    let gaps = gap * entries.len().saturating_sub(1) as f64;
    entries.iter().map(|entry| entry.total(axis)).sum::<f64>() + gaps
}

/// Positions entries along the flow, line by line.
fn position_along(
    entries: &mut [Entry],
    lines: &[Line],
    axis: usize,
    inner: f64,
    start: f64,
    layout: &AutoLayout,
) {
    for line in lines {
        let members = &mut entries[line.entries.clone()];
        let count = members.len();
        let free = inner - length_along(members, axis, layout.gap);
        let (offset, spacing) = match layout.primary_align {
            PrimaryAlign::Min => (0.0, layout.gap),
            PrimaryAlign::Center => (free / 2.0, layout.gap),
            PrimaryAlign::Max => (free, layout.gap),
            PrimaryAlign::SpaceBetween if count > 1 => {
                let content: f64 = members.iter().map(|entry| entry.total(axis)).sum();
                (0.0, ((inner - content) / (count - 1) as f64).max(0.0))
            }
            PrimaryAlign::SpaceBetween => (0.0, layout.gap),
        };
        let mut cursor = start + offset;
        for entry in members {
            entry.position[axis] = cursor + entry.outset[axis][0];
            cursor += entry.total(axis) + spacing;
        }
    }
}

/// Positions lines across the flow, and entries within their line.
fn position_across(
    entries: &mut [Entry],
    lines: &[Line],
    axis: usize,
    inner: f64,
    start: f64,
    layout: &AutoLayout,
    wraps: bool,
) {
    let mut cursor = start;
    let mut spacing = layout.cross_gap;
    if wraps {
        let content: f64 = lines.iter().map(|line| line.cross).sum();
        let between = lines.len().saturating_sub(1) as f64;
        if layout.align_content == AlignContent::SpaceBetween && between > 0.0 {
            spacing = ((inner - content) / between).max(layout.cross_gap);
        } else {
            let block = content + layout.cross_gap * between;
            cursor += align_offset(layout.cross_align, inner - block);
        }
    }
    for line in lines {
        for entry in &mut entries[line.entries.clone()] {
            let offset = match layout.cross_align {
                CrossAlign::Baseline if axis == 1 => line.baseline - entry.baseline,
                align => align_offset(align, line.cross - entry.total(axis)),
            };
            entry.position[axis] = cursor + offset + entry.outset[axis][0];
        }
        cursor += line.cross + spacing;
    }
}

pub(super) fn align_offset(align: CrossAlign, free: f64) -> f64 {
    match align {
        CrossAlign::Min | CrossAlign::Baseline => 0.0,
        CrossAlign::Center => free / 2.0,
        CrossAlign::Max => free,
    }
}

/// A container's padding per axis (before, after), including its inner
/// stroke when strokes are part of the layout.
pub(super) fn padding(container: &Node) -> [[f64; 2]; 2] {
    let padding = container.layout.padding;
    let stroke = if container.layout.strokes_included {
        stroke_extent(container, StrokeAlign::Inside)
    } else {
        0.0
    };
    [
        [padding.left + stroke, padding.right + stroke],
        [padding.top + stroke, padding.bottom + stroke],
    ]
}

/// How far a node's visible stroke reaches past its outline on the `side`
/// given ([`StrokeAlign::Inside`] or [`StrokeAlign::Outside`]), in pixels.
fn stroke_extent(node: &Node, side: StrokeAlign) -> f64 {
    if !node.strokes.iter().any(|paint| paint.visible) {
        return 0.0;
    }
    let weight = node
        .stroke
        .side_weights
        .map_or(node.stroke.weight, |sides| {
            sides.top.max(sides.right).max(sides.bottom).max(sides.left)
        });
    match (node.stroke.align, side) {
        (StrokeAlign::Center, _) => weight / 2.0,
        (align, side) if align == side => weight,
        _ => 0.0,
    }
}

/// A container's (min, max) size per axis.
pub(super) fn limits(node: &Node) -> [(f64, f64); 2] {
    let item = node.layout_item;
    [
        (
            item.min_width.unwrap_or(0.0),
            item.max_width.unwrap_or(f64::INFINITY),
        ),
        (
            item.min_height.unwrap_or(0.0),
            item.max_height.unwrap_or(f64::INFINITY),
        ),
    ]
}
