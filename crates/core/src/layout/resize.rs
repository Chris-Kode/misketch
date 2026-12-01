//! Resizing: what happens inside a node when its box changes size, how
//! children follow their constraints, and the proportional scale tool.

use kurbo::{Affine, Point, Rect, Size, Vec2};

use super::flow::Extent;
use super::solver::{
    MIN_SIZE, Orientation, Solver, clamp_size, fits_children, flows, footprint, orientation, same,
    same_size,
};
use crate::touch::Origin;
use crate::{
    Constraint, Edit, Effect, LayoutGrid, LetterSpacing, LineHeight, Node, NodeId, NodeKind,
    Sizing, TextAutoResize, TextStyle,
};

/// Who decided a node's new size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cause {
    /// A person, an agent, a constraint or a resized group: the node gives up
    /// content-driven sizing on the axes that changed.
    External,
    /// The parent's auto layout, which already accounted for the content.
    Layout,
}

impl Edit<'_> {
    /// Resizes a node the way dragging one of its handles does.
    ///
    /// `new_box` is the node's new box in its current local coordinates, so
    /// `size.to_rect()` keeps the top-left corner in place and a box starting
    /// at `(-10, 0)` grows the node 10 pixels to the left (along its own,
    /// possibly rotated, axes). A side shorter than a hundredth of a pixel is
    /// clamped to that; flipping is a separate operation.
    ///
    /// What follows the new size depends on the node:
    /// - children of frames without auto layout follow their constraints, and
    ///   children of auto layout frames are laid out again;
    /// - children of groups and boolean nodes scale proportionally;
    /// - vector paths scale with the box;
    /// - text switches from auto width to auto height when only its width
    ///   changes, and to a fixed box when its height changes;
    /// - an axis that hugged its content, or filled its auto layout parent,
    ///   becomes fixed.
    ///
    /// Corner radii, stroke weights, effects and font sizes keep their values
    /// (see [`Edit::scale`] for scaling those too). Does nothing for pages,
    /// the document root, or a missing node.
    pub fn resize(&mut self, id: NodeId, new_box: Rect) {
        let Some(node) = self.node(id) else { return };
        if matches!(node.kind, NodeKind::Document | NodeKind::Page) {
            return;
        }
        let old_size = node.size;
        let size = clamp_size(node.kind, Size::new(new_box.width(), new_box.height()));
        let transform = node.transform * Affine::translate(new_box.origin().to_vec2());
        if self
            .parent(id)
            .and_then(|parent| self.node(parent))
            .is_some_and(flows)
        {
            self.update(id, |node| {
                let item = &mut node.layout_item;
                if !same(old_size.width, size.width) && item.width != Sizing::Fixed {
                    item.width = Sizing::Fixed;
                }
                if !same(old_size.height, size.height) && item.height != Sizing::Fixed {
                    item.height = Sizing::Fixed;
                }
            });
        }
        Solver::new(self).set_box(id, size, transform);
        self.with_origin(Origin::Derived, |edit| {
            Solver::new(edit).resize_contents(id, old_size, Cause::External);
        });
    }

    /// Scales a node and everything in it by `factor`, as Figma's scale tool
    /// (`K`) does: sizes, positions of children, stroke weights, dashes,
    /// corner radii, effects, font sizes and text spacing, auto layout gaps,
    /// padding and size limits, layout grids and guides.
    ///
    /// `anchor` is the point that stays in place, in the node's local
    /// coordinates (`Point::ORIGIN` for the top-left corner). `factor` is
    /// clamped to at least 0.001. Does nothing for pages, the document root,
    /// or a missing node.
    pub fn scale(&mut self, id: NodeId, factor: f64, anchor: Point) {
        let Some(node) = self.node(id) else { return };
        if matches!(node.kind, NodeKind::Document | NodeKind::Page) {
            return;
        }
        let factor = factor.max(0.001);
        let moved = node.transform * Affine::translate(anchor.to_vec2() * (1.0 - factor));
        self.scale_subtree(id, factor, moved.translation());
    }

    /// Scales one node's properties by `factor`, moves its origin to
    /// `translation` in its parent, then does the same to its children.
    fn scale_subtree(&mut self, id: NodeId, factor: f64, translation: Vec2) {
        self.update(id, |node| {
            node.transform = node.transform.with_translation(translation);
            scale_properties(node, factor);
        });
        for child in self.children(id).to_vec() {
            let Some(node) = self.node(child) else {
                continue;
            };
            let translation = node.transform.translation() * factor;
            self.scale_subtree(child, factor, translation);
        }
    }
}

impl Solver<'_, '_> {
    /// Moves and resizes a node so that its footprint (its axis-aligned box
    /// in the parent) becomes `target`, then updates what is inside it.
    ///
    /// A node rotated by a multiple of 90° fits `target` exactly; one rotated
    /// by another angle is stretched along its own axes by the amount its
    /// footprint changes in that direction and centered on `target`.
    pub(super) fn set_footprint(&mut self, id: NodeId, target: Rect, cause: Cause) {
        let Some(node) = self.node(id) else { return };
        let old_size = node.size;
        let (size, transform) = fit_footprint(node, target);
        self.set_box(id, size, transform);
        if !same_size(size, old_size) {
            self.resize_contents(id, old_size, cause);
        } else if cause == Cause::Layout && self.pending.contains(&id) {
            self.lay_out(id, [Extent::Fixed(size.width), Extent::Fixed(size.height)]);
        }
    }

    /// Places a child of an auto layout container at the box its layout
    /// gave it.
    pub(super) fn place(&mut self, id: NodeId, target: Rect) {
        self.set_footprint(id, target, Cause::Layout);
    }

    /// Updates what is inside node `id` after its size changed from
    /// `old_size` to its current size.
    pub(super) fn resize_contents(&mut self, id: NodeId, old_size: Size, cause: Cause) {
        let Some(node) = self.node(id) else { return };
        let size = node.size;
        let (sx, sy) = (
            ratio(size.width, old_size.width),
            ratio(size.height, old_size.height),
        );
        let width_changed = !same(size.width, old_size.width);
        let height_changed = !same(size.height, old_size.height);
        match node.kind {
            NodeKind::Text if cause == Cause::External => {
                let mode = node.text.auto_resize;
                let switched = if height_changed {
                    TextAutoResize::Fixed
                } else if width_changed && mode == TextAutoResize::WidthAndHeight {
                    TextAutoResize::Height
                } else {
                    mode
                };
                if switched != mode {
                    self.edit
                        .update(id, |node| node.text.auto_resize = switched);
                }
            }
            NodeKind::Vector => {
                let scale = Affine::scale_non_uniform(sx, sy);
                self.edit.update(id, |node| transform_paths(node, scale));
            }
            kind if fits_children(kind) => {
                for child in self.edit.children(id).to_vec() {
                    let Some(child_node) = self.node(child) else {
                        continue;
                    };
                    let current = footprint(child_node);
                    let target = Rect::new(
                        current.x0 * sx,
                        current.y0 * sy,
                        current.x1 * sx,
                        current.y1 * sy,
                    );
                    self.set_footprint(child, target, Cause::External);
                }
            }
            _ if flows(node) => {
                let item = node.layout_item;
                let unhug = |sizing: Sizing, changed: bool| {
                    if changed && sizing == Sizing::Hug && cause == Cause::External {
                        Sizing::Fixed
                    } else {
                        sizing
                    }
                };
                let (width, height) = (
                    unhug(item.width, width_changed),
                    unhug(item.height, height_changed),
                );
                if (width, height) != (item.width, item.height) {
                    self.edit.update(id, |node| {
                        node.layout_item.width = width;
                        node.layout_item.height = height;
                    });
                }
                self.follow_constraints(id, old_size);
                self.lay_out(id, [Extent::Fixed(size.width), Extent::Fixed(size.height)]);
            }
            _ => self.follow_constraints(id, old_size),
        }
    }

    /// Moves and resizes the children of `id` that follow constraints (all
    /// children of a frame without auto layout, absolute children of one
    /// with it) after its size changed from `old_size`.
    pub(super) fn follow_constraints(&mut self, id: NodeId, old_size: Size) {
        let Some(node) = self.node(id) else { return };
        if !(super::solver::can_flow(node.kind)) {
            return;
        }
        let size = node.size;
        let flowing = flows(node);
        let children: Vec<NodeId> = node
            .children()
            .iter()
            .copied()
            .filter(|child| {
                !flowing
                    || self
                        .node(*child)
                        .is_some_and(|child| child.layout_item.absolute || !child.visible)
            })
            .collect();
        for child in children {
            let Some(child_node) = self.node(child) else {
                continue;
            };
            let current = footprint(child_node);
            let constraints = child_node.constraints;
            let (x0, width) = follow(
                constraints.horizontal,
                current.x0,
                current.width(),
                old_size.width,
                size.width,
            );
            let (y0, height) = follow(
                constraints.vertical,
                current.y0,
                current.height(),
                old_size.height,
                size.height,
            );
            let target = Rect::from_origin_size((x0, y0), (width.max(MIN_SIZE), height));
            self.set_footprint(child, target, Cause::External);
        }
    }
}

/// The size and transform that make `node`'s footprint (its axis-aligned
/// box in the parent) `target`, keeping its rotation.
///
/// A node rotated by a multiple of 90° fits `target` exactly; one rotated
/// by another angle is stretched along its own axes by the amount its
/// footprint changes in that direction and centered on `target`.
fn fit_footprint(node: &Node, target: Rect) -> (Size, Affine) {
    let (old_size, transform, kind) = (node.size, node.transform, node.kind);
    let current = footprint(node);
    let orientation = orientation(transform);
    let size = clamp_size(
        kind,
        match orientation {
            Orientation::Upright => target.size(),
            Orientation::Sideways => Size::new(target.height(), target.width()),
            Orientation::Tilted => {
                let (sx, sy) = (
                    ratio(target.width(), current.width()),
                    ratio(target.height(), current.height()),
                );
                let [a, b, c, d, ..] = transform.as_coeffs();
                let stretch = |x: f64, y: f64| {
                    let length = x.hypot(y);
                    if length > 0.0 {
                        (x * sx).hypot(y * sy) / length
                    } else {
                        1.0
                    }
                };
                Size::new(
                    old_size.width * stretch(a, b),
                    old_size.height * stretch(c, d),
                )
            }
        },
    );
    let resized = transform.transform_rect_bbox(size.to_rect());
    let offset = match orientation {
        Orientation::Tilted => target.center() - resized.center(),
        _ => target.origin() - resized.origin(),
    };
    (size, Affine::translate(offset) * transform)
}

/// The size and transform `node` takes inside a parent of size `new_parent`
/// when its values were made for a parent of size `old_parent`, following
/// its constraints: how a main component's layer is placed in an instance
/// sized differently.
pub(crate) fn constrained_box(node: &Node, old_parent: Size, new_parent: Size) -> (Size, Affine) {
    let current = footprint(node);
    let (x0, width) = follow(
        node.constraints.horizontal,
        current.x0,
        current.width(),
        old_parent.width,
        new_parent.width,
    );
    let (y0, height) = follow(
        node.constraints.vertical,
        current.y0,
        current.height(),
        old_parent.height,
        new_parent.height,
    );
    fit_footprint(
        node,
        Rect::from_origin_size((x0, y0), (width.max(MIN_SIZE), height)),
    )
}

/// Where a child spanning `start..start + length` along one axis goes when its
/// parent's length on that axis changes from `old` to `new`.
fn follow(constraint: Constraint, start: f64, length: f64, old: f64, new: f64) -> (f64, f64) {
    let delta = new - old;
    match constraint {
        Constraint::Min => (start, length),
        Constraint::Max => (start + delta, length),
        Constraint::Center => (start + delta / 2.0, length),
        Constraint::Stretch => (start, (length + delta).max(MIN_SIZE)),
        Constraint::Scale => (start * ratio(new, old), length * ratio(new, old)),
    }
}

/// Multiplies every length a node stores (except its position) by `factor`.
fn scale_properties(node: &mut Node, factor: f64) {
    node.size = Size::new(node.size.width * factor, node.size.height * factor);
    let stroke = &mut node.stroke;
    stroke.weight *= factor;
    stroke.dashes.iter_mut().for_each(|dash| *dash *= factor);
    if let Some(sides) = &mut stroke.side_weights {
        sides.top *= factor;
        sides.right *= factor;
        sides.bottom *= factor;
        sides.left *= factor;
    }
    node.corner_radii
        .iter_mut()
        .for_each(|radius| *radius *= factor);
    for effect in &mut node.effects {
        match effect {
            Effect::DropShadow(shadow) | Effect::InnerShadow(shadow) => {
                shadow.x *= factor;
                shadow.y *= factor;
                shadow.blur *= factor;
                shadow.spread *= factor;
            }
            Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => blur.radius *= factor,
        }
    }
    scale_text_style(&mut node.text.style, factor);
    for span in &mut node.text.spans {
        scale_text_style(&mut span.style, factor);
    }
    let layout = &mut node.layout;
    layout.gap *= factor;
    layout.cross_gap *= factor;
    let padding = &mut layout.padding;
    padding.top *= factor;
    padding.right *= factor;
    padding.bottom *= factor;
    padding.left *= factor;
    let item = &mut node.layout_item;
    for limit in [
        &mut item.min_width,
        &mut item.max_width,
        &mut item.min_height,
        &mut item.max_height,
    ]
    .into_iter()
    .flatten()
    {
        *limit *= factor;
    }
    for grid in &mut node.layout_grids {
        match grid {
            LayoutGrid::Grid { size, .. } => *size *= factor,
            LayoutGrid::Columns { gutter, margin, .. }
            | LayoutGrid::Rows { gutter, margin, .. } => {
                *gutter *= factor;
                *margin *= factor;
            }
        }
    }
    node.guides
        .iter_mut()
        .for_each(|guide| guide.position *= factor);
    transform_paths(node, Affine::scale(factor));
}

/// Maps a vector node's path data through `transform`.
fn transform_paths(node: &mut Node, transform: Affine) {
    for path in &mut node.vector.paths {
        let mut bez = path.to_bez_path();
        bez.apply_affine(transform);
        path.data = bez.to_svg();
    }
}

/// How much a length grows going from `old` to `new`; 1.0 when `old` is
/// empty.
fn ratio(new: f64, old: f64) -> f64 {
    if old > 0.0 { new / old } else { 1.0 }
}

fn scale_text_style(style: &mut TextStyle, factor: f64) {
    style.font_size *= factor;
    style.paragraph_spacing *= factor;
    if let LineHeight::Px(height) = &mut style.line_height {
        *height *= factor;
    }
    if let LetterSpacing::Px(spacing) = &mut style.letter_spacing {
        *spacing *= factor;
    }
}
