//! On-canvas handles for a progressive blur: while one layer with a visible
//! progressive layer or background blur is selected, its ramp shows as a
//! line from where the blur starts to where it reaches full strength, and
//! dragging either end edits the effect through `effect.set`, one call per
//! frame inside a gesture. The canvas borrows this tool for one drag, as it
//! does the gradient handles.

use gpui::{CursorStyle, Pixels, Point as ScreenPoint};
use misketch_core::geometry::{Affine, BezPath, Point};
use misketch_core::{Blur, BlurRamp, Document, Effect, NodeId};
use misketch_editor::Targets;
use misketch_editor::commands::EffectSet;

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::{Overlay, VectorMarks};
use crate::canvas::viewport::Projection;
use crate::theme::metrics;

/// Which end of a blur ramp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RampEnd {
    /// Where the blur starts (at its start radius).
    Start,
    /// Where it reaches the full radius.
    End,
}

/// The first visible progressive blur of `layer`: its index in the effect
/// list, the effect, its ramp, and the map from the layer's unit square to
/// the page.
fn ramp_of(document: &Document, layer: NodeId) -> Option<(usize, Effect, BlurRamp, Affine)> {
    let node = document.node(layer)?;
    let (index, effect, ramp) = node
        .effects
        .iter()
        .enumerate()
        .find_map(|(index, effect)| {
            let blur = blur_of(effect)?;
            let ramp = blur.progressive.clone().filter(|_| blur.visible)?;
            Some((index, effect.clone(), ramp))
        })?;
    let unit = Affine::scale_non_uniform(node.size.width, node.size.height);
    Some((index, effect, ramp, document.world_transform(layer) * unit))
}

fn blur_of(effect: &Effect) -> Option<&Blur> {
    match effect {
        Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) => Some(blur),
        _ => None,
    }
}

fn ends(ramp: &BlurRamp, map: Affine) -> [(RampEnd, Point); 2] {
    [
        (
            RampEnd::Start,
            map * Point::new(ramp.start[0], ramp.start[1]),
        ),
        (RampEnd::End, map * Point::new(ramp.end[0], ramp.end[1])),
    ]
}

/// The end of `layer`'s blur ramp under a window position, if any.
pub fn handle_at(
    document: &Document,
    layer: NodeId,
    projection: &Projection,
    position: ScreenPoint<Pixels>,
) -> Option<RampEnd> {
    let (_, _, ramp, map) = ramp_of(document, layer)?;
    ends(&ramp, map)
        .into_iter()
        .find(|(_, point)| {
            (projection.to_window(*point) - position).magnitude() <= f64::from(metrics::HANDLE)
        })
        .map(|(end, _)| end)
}

/// The ramp line and its two ends, if `layer` has a progressive blur.
pub fn marks(document: &Document, layer: NodeId) -> Option<VectorMarks> {
    let (_, _, ramp, map) = ramp_of(document, layer)?;
    let [(_, start), (_, end)] = ends(&ramp, map);
    let mut path = BezPath::new();
    path.move_to(start);
    path.line_to(end);
    Some(VectorMarks {
        path,
        anchors: vec![(start, false), (end, true)],
        handles: Vec::new(),
        preview: None,
    })
}

/// One drag of a blur ramp's end.
pub struct BlurRampTool {
    layer: NodeId,
    end: RampEnd,
}

impl BlurRampTool {
    /// Drags `end` of `layer`'s blur ramp.
    pub fn new(layer: NodeId, end: RampEnd) -> Self {
        Self { layer, end }
    }
}

impl Tool for BlurRampTool {
    fn press(&mut self, _: &Pointer, cx: &mut ToolContext) {
        cx.begin_gesture();
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let Some((index, mut effect, mut ramp, map)) = ramp_of(cx.document(), self.layer) else {
            return;
        };
        let unit = map.inverse() * pointer.page;
        let at = [unit.x.clamp(0.0, 1.0), unit.y.clamp(0.0, 1.0)];
        match self.end {
            RampEnd::Start => ramp.start = at,
            RampEnd::End => ramp.end = at,
        }
        if let Effect::LayerBlur(blur) | Effect::BackgroundBlur(blur) = &mut effect {
            blur.progressive = Some(ramp);
        }
        cx.run(EffectSet {
            layers: Targets::layers([self.layer]),
            index,
            effect,
        });
    }

    fn release(&mut self, _: &Pointer, cx: &mut ToolContext) {
        cx.end_gesture();
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        cx.cancel_gesture();
        true
    }

    fn is_busy(&self) -> bool {
        true
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        CursorStyle::Crosshair
    }

    fn overlay(&self, _: &mut Overlay, _: &ToolView) {}
}
