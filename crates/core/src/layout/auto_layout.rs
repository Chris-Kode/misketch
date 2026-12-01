//! Turning auto layout on and off (Figma's `shift-A`), and finding where a
//! dragged layer would land in a flow.

use kurbo::{Affine, Point, Rect, Size};

use super::solver::{can_flow, flows, footprint};
use crate::{
    AutoLayout, CrossAlign, Document, Edit, LayoutMode, Node, NodeId, NodeKind, Padding, Sizing,
};

impl Edit<'_> {
    /// Adds auto layout the way Figma's `shift-A` does, and returns the auto
    /// layout frame.
    ///
    /// A single frame (or component or instance) without auto layout is
    /// turned into one. Anything else is wrapped in a new auto layout frame
    /// that takes the place of the selection in its parent. Either way the
    /// direction, gap, padding and cross alignment are inferred from where
    /// the children are now, the children are reordered to match the flow,
    /// and the frame hugs its content.
    ///
    /// Nodes that do not exist, pages, and nodes whose parent differs from
    /// the first node's are ignored; returns `None` if nothing is left.
    pub fn add_auto_layout(&mut self, ids: &[NodeId]) -> Option<NodeId> {
        let first = *ids.iter().find(|id| self.is_layer(**id))?;
        let parent = self.parent(first)?;
        let mut selected: Vec<NodeId> = Vec::new();
        for id in ids {
            if self.is_layer(*id) && self.parent(*id) == Some(parent) && !selected.contains(id) {
                selected.push(*id);
            }
        }
        if let [only] = selected[..]
            && let Some(node) = self.node(only)
            && can_flow(node.kind)
            && !flows(node)
        {
            let items = self.footprints(node.children());
            let inferred = infer(&items, node.size);
            self.apply_inferred(only, &inferred);
            return Some(only);
        }

        let items = self.footprints(&selected);
        let bounds = items
            .iter()
            .map(|(_, rect)| *rect)
            .reduce(|union, rect| union.union(rect))?;
        let offset = bounds.origin().to_vec2();
        let indices = selected.iter().filter_map(|id| self.index_in_parent(*id));
        let index = if self.node(parent).is_some_and(flows) {
            indices.min()?
        } else {
            indices.max()? + 1
        };
        let mut frame = Node::new(NodeKind::Frame);
        frame.transform = Affine::translate(offset);
        frame.size = bounds.size();
        let frame = self.insert(frame, parent, index)?;
        let relative: Vec<(NodeId, Rect)> = items
            .into_iter()
            .map(|(id, rect)| (id, rect - offset))
            .collect();
        let inferred = infer(&relative, bounds.size());
        for id in &selected {
            self.move_to(*id, frame, usize::MAX);
            self.update(*id, |node| {
                node.transform = Affine::translate(-offset) * node.transform;
            });
        }
        self.apply_inferred(frame, &inferred);
        Some(frame)
    }

    /// Turns off auto layout on a frame. Its children stay where they are
    /// and keep their sizes; sizing that only makes sense inside auto layout
    /// (fill, hug) becomes fixed. Does nothing if `id` has no auto layout.
    pub fn remove_auto_layout(&mut self, id: NodeId) {
        if self.node(id).is_some_and(flows) {
            self.update(id, |node| node.layout.mode = LayoutMode::None);
        }
    }

    fn is_layer(&self, id: NodeId) -> bool {
        self.node(id)
            .is_some_and(|node| !matches!(node.kind, NodeKind::Document | NodeKind::Page))
    }

    fn footprints(&self, ids: &[NodeId]) -> Vec<(NodeId, Rect)> {
        ids.iter()
            .filter_map(|id| Some((*id, footprint(self.node(*id)?))))
            .collect()
    }

    /// Gives `frame` the inferred layout, hugging its content, and orders its
    /// children along the flow.
    fn apply_inferred(&mut self, frame: NodeId, inferred: &Inferred) {
        self.update(frame, |node| {
            node.layout = inferred.layout;
            node.layout_item.width = Sizing::Hug;
            node.layout_item.height = Sizing::Hug;
        });
        for (index, id) in inferred.order.iter().enumerate() {
            self.move_to(*id, frame, index);
        }
    }
}

impl Document {
    /// The index a layer dragged to `point` (in page coordinates) would be
    /// inserted at among the children of `container`, for the editor's
    /// drag-to-reorder.
    ///
    /// The index counts the container's children that are not in
    /// `excluding` (pass the dragged layers), matching [`Edit::move_to`] for
    /// a layer that leaves its old place first. In an auto layout container
    /// it follows the flow, line by line when it wraps; anywhere else, and
    /// for a missing container, it is the top of the stack.
    pub fn flow_index_at(&self, container: NodeId, point: Point, excluding: &[NodeId]) -> usize {
        let remaining: Vec<&Node> = self
            .children(container)
            .iter()
            .filter(|id| !excluding.contains(id))
            .filter_map(|id| self.node(*id))
            .collect();
        let end = remaining.len();
        let Some(node) = self.node(container).filter(|node| flows(node)) else {
            return end;
        };
        let point = self.world_transform(container).inverse() * point;
        let flowing: Vec<(usize, Rect)> = remaining
            .iter()
            .enumerate()
            .filter(|(_, child)| child.visible && !child.layout_item.absolute)
            .map(|(index, child)| (index, footprint(child)))
            .collect();
        let vertical = node.layout.mode == LayoutMode::Vertical;
        let along = |rect: &Rect| {
            if vertical {
                rect.center().y
            } else {
                rect.center().x
            }
        };
        let target = if vertical { point.y } else { point.x };

        let mut lines: Vec<&[(usize, Rect)]> = Vec::new();
        let mut start = 0;
        for index in 1..flowing.len() {
            if node.layout.wrap
                && !vertical
                && along(&flowing[index].1) < along(&flowing[index - 1].1)
            {
                lines.push(&flowing[start..index]);
                start = index;
            }
        }
        lines.push(&flowing[start..]);
        let line = lines
            .iter()
            .find(|line| {
                line.iter()
                    .map(|(_, rect)| rect.y1)
                    .fold(f64::MIN, f64::max)
                    >= point.y
            })
            .or(lines.last());
        let Some(line) = line.filter(|line| !line.is_empty()) else {
            return end;
        };
        match line.iter().find(|(_, rect)| along(rect) > target) {
            Some((index, _)) => *index,
            None => line.last().map_or(end, |(index, _)| index + 1),
        }
    }
}

/// An auto layout inferred from where children are.
struct Inferred {
    layout: AutoLayout,
    /// The children in flow order.
    order: Vec<NodeId>,
}

/// Infers the auto layout that keeps `items` (boxes in a frame of `size`)
/// roughly where they are: the direction they are spread along, the average
/// gap between them, the distance to the frame's edges as padding, and the
/// cross alignment they are closest to. Lengths are rounded to whole pixels.
fn infer(items: &[(NodeId, Rect)], size: Size) -> Inferred {
    let spread = |value: fn(&Rect) -> f64| {
        let values = items.iter().map(|(_, rect)| value(rect));
        let (min, max) = values.fold((f64::MAX, f64::MIN), |(min, max), v| {
            (min.min(v), max.max(v))
        });
        if items.is_empty() { 0.0 } else { max - min }
    };
    let horizontal = items.len() > 1 && spread(|r| r.center().x) > spread(|r| r.center().y);
    let start = |rect: &Rect| if horizontal { rect.x0 } else { rect.y0 };
    let end = |rect: &Rect| if horizontal { rect.x1 } else { rect.y1 };
    let mut sorted = items.to_vec();
    sorted.sort_by(|a, b| start(&a.1).total_cmp(&start(&b.1)));
    let gaps: Vec<f64> = sorted
        .windows(2)
        .map(|pair| start(&pair[1].1) - end(&pair[0].1))
        .collect();
    let gap = if gaps.is_empty() {
        0.0
    } else {
        gaps.iter().sum::<f64>() / gaps.len() as f64
    };

    let bounds = items
        .iter()
        .map(|(_, rect)| *rect)
        .reduce(|union, rect| union.union(rect))
        .unwrap_or_default();
    let whole = |value: f64| value.max(0.0).round();
    let padding = Padding {
        top: whole(bounds.y0),
        right: whole(size.width - bounds.x1),
        bottom: whole(size.height - bounds.y1),
        left: whole(bounds.x0),
    };

    let cross_spreads: [(CrossAlign, f64); 3] = if horizontal {
        [
            (CrossAlign::Min, spread(|r| r.y0)),
            (CrossAlign::Center, spread(|r| r.center().y)),
            (CrossAlign::Max, spread(|r| r.y1)),
        ]
    } else {
        [
            (CrossAlign::Min, spread(|r| r.x0)),
            (CrossAlign::Center, spread(|r| r.center().x)),
            (CrossAlign::Max, spread(|r| r.x1)),
        ]
    };
    let cross_align = cross_spreads
        .iter()
        .fold((CrossAlign::Min, f64::MAX), |best, candidate| {
            if candidate.1 < best.1 - 0.5 {
                *candidate
            } else {
                best
            }
        })
        .0;

    Inferred {
        layout: AutoLayout {
            mode: if horizontal {
                LayoutMode::Horizontal
            } else {
                LayoutMode::Vertical
            },
            gap: whole(gap),
            padding,
            cross_align,
            ..AutoLayout::default()
        },
        order: sorted.into_iter().map(|(id, _)| id).collect(),
    }
}
