//! Smart animate: morphing one screen into another.
//!
//! Layers match when they have the same name and kind under matching
//! parents (the screens themselves match each other). A matched layer's
//! box, position, rotation, opacity, corner radii, stroke weight, solid and
//! gradient paints and effects are interpolated; a layer only in the new
//! screen fades in, one only in the old screen fades out, as in Figma.

use std::f64::consts::PI;

use kurbo::{Affine, Size};

use super::transition::ScreenRef;
use crate::{Color, Document, Effect, Node, NodeId, NodeKind, Paint, PaintKind};

/// The temporary document showing `from` morphed `t` of the way (eased) to
/// `to`, and the id of the morphed frame in it.
pub(super) fn smart_animate(from: ScreenRef, to: ScreenRef, t: f64) -> (Document, NodeId) {
    let mut builder = Builder {
        from: from.document,
        to: to.document,
        t,
        nodes: Vec::new(),
        next_id: 2,
    };
    let mut root = Node::new(NodeKind::Document);
    root.id = NodeId(0);
    let mut page = Node::new(NodeKind::Page);
    page.id = NodeId(1);
    let frame = builder.matched(Some(from.frame), to.frame);
    page.children = vec![frame];
    root.children = vec![page.id];
    builder.nodes.push(root);
    builder.nodes.push(page);
    let mut document =
        Document::from_nodes(builder.nodes).expect("the morphed tree has one root and unique ids");
    document.set_library(to.document.library().clone());
    (document, frame)
}

struct Builder<'a> {
    from: &'a Document,
    to: &'a Document,
    t: f64,
    nodes: Vec<Node>,
    next_id: u64,
}

impl Builder<'_> {
    fn fresh_id(&mut self) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Adds `to_id` (morphed from `from_id` when it has a match) with its
    /// children, and returns its new id.
    fn matched(&mut self, from_id: Option<NodeId>, to_id: NodeId) -> NodeId {
        let id = self.fresh_id();
        let target = self.to.node(to_id).cloned().unwrap_or_default();
        let mut node = match from_id.and_then(|from_id| self.from.node(from_id)) {
            Some(source) => interpolate(source, &target, self.t),
            None => {
                let mut node = target.clone();
                node.opacity *= self.t;
                node
            }
        };
        node.id = id;
        let to_children = self.to.children(to_id).to_vec();
        let from_children = from_id
            .map(|from_id| self.from.children(from_id).to_vec())
            .unwrap_or_default();
        let mut unused: Vec<Option<NodeId>> = from_children.iter().copied().map(Some).collect();
        let mut children = Vec::new();
        for child in to_children {
            let counterpart = from_id.and(self.find_match(&mut unused, child));
            children.push(self.matched(counterpart, child));
        }
        // Layers only in the old screen fade out where they were.
        for (index, leftover) in unused.into_iter().enumerate() {
            if let Some(leftover) = leftover {
                let copy = self.fading_out(leftover);
                children.insert(index.min(children.len()), copy);
            }
        }
        node.children = children;
        self.nodes.push(node);
        id
    }

    /// Takes the first unused old child with the same name and kind as
    /// `to_child`.
    fn find_match(&self, unused: &mut [Option<NodeId>], to_child: NodeId) -> Option<NodeId> {
        let target = self.to.node(to_child)?;
        let slot = unused.iter_mut().find(|slot| {
            slot.and_then(|id| self.from.node(id))
                .is_some_and(|node| node.name == target.name && node.kind == target.kind)
        })?;
        slot.take()
    }

    /// Adds a copy of the old layer `from_id` and everything in it, faded
    /// out by the progress, and returns the copy's id.
    fn fading_out(&mut self, from_id: NodeId) -> NodeId {
        let id = self.copy_subtree(from_id);
        if let Some(node) = self.nodes.iter_mut().rev().find(|node| node.id == id) {
            node.opacity *= 1.0 - self.t;
        }
        id
    }

    fn copy_subtree(&mut self, from_id: NodeId) -> NodeId {
        let id = self.fresh_id();
        let mut node = self.from.node(from_id).cloned().unwrap_or_default();
        node.id = id;
        node.children = self
            .from
            .children(from_id)
            .to_vec()
            .into_iter()
            .map(|child| self.copy_subtree(child))
            .collect();
        self.nodes.push(node);
        id
    }
}

/// `to` with its animatable properties `t` of the way from `from`'s.
fn interpolate(from: &Node, to: &Node, t: f64) -> Node {
    let mut node = to.clone();
    node.size = Size::new(
        lerp(from.size.width, to.size.width, t),
        lerp(from.size.height, to.size.height, t),
    );
    node.transform = lerp_transform(from.transform, to.transform, t);
    node.opacity = lerp(from.opacity, to.opacity, t);
    for (radius, (a, b)) in node
        .corner_radii
        .iter_mut()
        .zip(from.corner_radii.iter().zip(to.corner_radii))
    {
        *radius = lerp(*a, b, t);
    }
    node.stroke.weight = lerp(from.stroke.weight, to.stroke.weight, t);
    if let Some(fills) = lerp_paints(&from.fills, &to.fills, t) {
        node.fills = fills;
    }
    if let Some(strokes) = lerp_paints(&from.strokes, &to.strokes, t) {
        node.strokes = strokes;
    }
    if let Some(effects) = lerp_effects(&from.effects, &to.effects, t) {
        node.effects = effects;
    }
    node
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn lerp_color(a: Color, b: Color, t: f64) -> Color {
    let channel = |a: u8, b: u8| {
        lerp(f64::from(a), f64::from(b), t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::rgba(
        channel(a.r, b.r),
        channel(a.g, b.g),
        channel(a.b, b.b),
        channel(a.a, b.a),
    )
}

/// Interpolates translation, rotation (the short way round) and scale. A
/// flip between the two jumps halfway.
fn lerp_transform(a: Affine, b: Affine, t: f64) -> Affine {
    let parts = |affine: Affine| {
        let [a, b, c, d, e, f] = affine.as_coeffs();
        let scale_x = a.hypot(b);
        let scale_y = (a * d - b * c) / scale_x.max(1e-12);
        (b.atan2(a), scale_x, scale_y, e, f)
    };
    let (angle_a, sx_a, sy_a, e_a, f_a) = parts(a);
    let (angle_b, sx_b, sy_b, e_b, f_b) = parts(b);
    if sy_a.signum() != sy_b.signum() {
        return if t < 0.5 { a } else { b };
    }
    let mut turn = angle_b - angle_a;
    while turn > PI {
        turn -= 2.0 * PI;
    }
    while turn < -PI {
        turn += 2.0 * PI;
    }
    let angle = angle_a + turn * t;
    let (sin, cos) = angle.sin_cos();
    let (sx, sy) = (lerp(sx_a, sx_b, t), lerp(sy_a, sy_b, t));
    Affine::new([
        cos * sx,
        sin * sx,
        -sin * sy,
        cos * sy,
        lerp(e_a, e_b, t),
        lerp(f_a, f_b, t),
    ])
}

/// Paints interpolated pairwise, or `None` (the new paints apply at once)
/// when the lists differ in length or a pair cannot blend: solids blend
/// with solids, gradients with gradients of the same shape and stop count.
fn lerp_paints(from: &[Paint], to: &[Paint], t: f64) -> Option<Vec<Paint>> {
    if from.len() != to.len() {
        return None;
    }
    from.iter()
        .zip(to)
        .map(|(a, b)| {
            let kind = match (&a.kind, &b.kind) {
                (PaintKind::Solid { color: x }, PaintKind::Solid { color: y }) => {
                    PaintKind::Solid {
                        color: lerp_color(*x, *y, t),
                    }
                }
                (PaintKind::Gradient(x), PaintKind::Gradient(y))
                    if x.kind == y.kind && x.stops.len() == y.stops.len() =>
                {
                    let mut gradient = y.clone();
                    for (stop, (p, q)) in
                        gradient.stops.iter_mut().zip(x.stops.iter().zip(&y.stops))
                    {
                        stop.position = lerp(p.position, q.position, t);
                        stop.color = lerp_color(p.color, q.color, t);
                    }
                    let point =
                        |p: [f64; 2], q: [f64; 2]| [lerp(p[0], q[0], t), lerp(p[1], q[1], t)];
                    gradient.start = point(x.start, y.start);
                    gradient.end = point(x.end, y.end);
                    gradient.aspect = lerp(x.aspect, y.aspect, t);
                    PaintKind::Gradient(gradient)
                }
                _ if a.kind == b.kind => b.kind.clone(),
                _ => return None,
            };
            Some(Paint {
                kind,
                opacity: lerp(a.opacity, b.opacity, t),
                ..b.clone()
            })
        })
        .collect()
}

/// Effects interpolated pairwise, or `None` when the lists differ in
/// length or kinds.
fn lerp_effects(from: &[Effect], to: &[Effect], t: f64) -> Option<Vec<Effect>> {
    if from.len() != to.len() {
        return None;
    }
    from.iter()
        .zip(to)
        .map(|pair| match pair {
            (Effect::DropShadow(a), Effect::DropShadow(b))
            | (Effect::InnerShadow(a), Effect::InnerShadow(b)) => {
                let mut shadow = b.clone();
                shadow.color = lerp_color(a.color, b.color, t);
                shadow.x = lerp(a.x, b.x, t);
                shadow.y = lerp(a.y, b.y, t);
                shadow.blur = lerp(a.blur, b.blur, t);
                shadow.spread = lerp(a.spread, b.spread, t);
                Some(match pair.1 {
                    Effect::DropShadow(_) => Effect::DropShadow(shadow),
                    _ => Effect::InnerShadow(shadow),
                })
            }
            (Effect::LayerBlur(a), Effect::LayerBlur(b))
            | (Effect::BackgroundBlur(a), Effect::BackgroundBlur(b)) => {
                let mut blur = b.clone();
                blur.radius = lerp(a.radius, b.radius, t);
                Some(match pair.1 {
                    Effect::LayerBlur(_) => Effect::LayerBlur(blur),
                    _ => Effect::BackgroundBlur(blur),
                })
            }
            _ => None,
        })
        .collect()
}
