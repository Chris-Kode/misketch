//! Distances shown while alt is held (Figma's measure): from your
//! selection to the layer under the pointer, or to the edges of the layer
//! containing it.

use misketch_core::geometry::Point;
use misketch_core::{Document, NodeId};
use misketch_editor::snap::Segment;

use super::overlay::Measure;
use super::tools::number;

/// The distance lines between the bounds of `selection` and `target`.
/// Empty when nothing is selected or the target is selected.
pub fn distances(document: &Document, selection: &[NodeId], target: NodeId) -> Vec<Measure> {
    if selection.is_empty() || selection.contains(&target) {
        return Vec::new();
    }
    let (Some(from), Some(to)) = (
        document.bounds_of(selection.iter().copied()),
        document.bounds_of([target]),
    ) else {
        return Vec::new();
    };
    let inside = to.contains(from.origin()) && to.contains(Point::new(from.x1, from.y1));
    let mut measures = Vec::new();
    let middle_y = from.center().y;
    let middle_x = from.center().x;
    if inside {
        measures.push(horizontal(to.x0, from.x0, middle_y));
        measures.push(horizontal(from.x1, to.x1, middle_y));
        measures.push(vertical(to.y0, from.y0, middle_x));
        measures.push(vertical(from.y1, to.y1, middle_x));
    } else {
        let y = overlap_middle((from.y0, from.y1), (to.y0, to.y1)).unwrap_or(middle_y);
        let x = overlap_middle((from.x0, from.x1), (to.x0, to.x1)).unwrap_or(middle_x);
        if from.x1 <= to.x0 {
            measures.push(horizontal(from.x1, to.x0, y));
        } else if to.x1 <= from.x0 {
            measures.push(horizontal(to.x1, from.x0, y));
        }
        if from.y1 <= to.y0 {
            measures.push(vertical(from.y1, to.y0, x));
        } else if to.y1 <= from.y0 {
            measures.push(vertical(to.y1, from.y0, x));
        }
    }
    measures.retain(|measure| measure_length(measure) > 0.0);
    measures
}

fn horizontal(x0: f64, x1: f64, y: f64) -> Measure {
    Measure {
        line: Segment {
            from: Point::new(x0, y),
            to: Point::new(x1, y),
        },
        label: number((x1 - x0).abs()).into(),
    }
}

fn vertical(y0: f64, y1: f64, x: f64) -> Measure {
    Measure {
        line: Segment {
            from: Point::new(x, y0),
            to: Point::new(x, y1),
        },
        label: number((y1 - y0).abs()).into(),
    }
}

fn measure_length(measure: &Measure) -> f64 {
    (measure.line.to - measure.line.from).hypot()
}

/// The middle of the overlap of two spans, if they overlap.
fn overlap_middle(a: (f64, f64), b: (f64, f64)) -> Option<f64> {
    let low = a.0.max(b.0);
    let high = a.1.min(b.1);
    (low <= high).then_some((low + high) / 2.0)
}
