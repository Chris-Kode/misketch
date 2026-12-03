//! Outline mode (`view.outlines`): every visible layer drawn as a hairline
//! wireframe in `--text` on the canvas color, instead of its pixels, to see
//! hidden, overlapping and clipped geometry.

use gpui::{App, Window, fill};
use misketch_core::Document;
use misketch_core::shape::outline;

use super::overlay::Painter;
use super::viewport::Projection;
use crate::theme::Theme;

/// Paints the wireframe of the layers visible in `projection`.
pub fn paint(document: &Document, projection: &Projection, window: &mut Window, cx: &App) {
    let colors = Theme::of(cx).colors();
    window.paint_quad(fill(projection.region(), colors.canvas));
    let painter = Painter::new(projection, cx);
    for hit in document.nodes_in_rect(projection.page(), projection.visible_page()) {
        let to_page = document.world_transform(hit.id);
        for part in outline(document, hit.id).paths {
            painter.path(&(to_page * part.path), colors.text, window);
        }
    }
}
