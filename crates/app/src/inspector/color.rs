//! Document colors in the inspector: between the file's 8-bit colors and
//! the picker's [`Hsva`], hex text, and the solid colors in use on a page.

use gpui::Hsla;
use misketch_core::{Color, Document, Node, NodeId, PaintKind};

use crate::components::color_picker::Hsva;

/// The picker's view of a file color.
pub fn to_hsva(color: Color) -> Hsva {
    Hsva::from_rgba8(color.r, color.g, color.b, color.a)
}

/// The file's view of a picker color.
pub fn to_color(color: Hsva) -> Color {
    let [r, g, b, a] = color.to_rgba8();
    Color::rgba(r, g, b, a)
}

/// A file color for drawing (a swatch), unaltered.
pub fn to_hsla(color: Color) -> Hsla {
    to_hsva(color).to_hsla()
}

/// A drawing color as a file color (the theme's canvas color, for a page
/// that has none of its own).
pub fn from_hsla(color: Hsla) -> Color {
    let rgba = gpui::Rgba::from(color);
    let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u8;
    Color::rgba(byte(rgba.r), byte(rgba.g), byte(rgba.b), byte(rgba.a))
}

/// `RRGGBB`, without alpha, as fields show it.
pub fn hex(color: Color) -> String {
    to_hsva(color).hex()
}

/// Reads hex typed into a field, keeping `current`'s alpha unless eight
/// digits are typed.
pub fn parse_hex(text: &str, current: Color) -> Option<Color> {
    to_hsva(current).with_hex(text).map(to_color)
}

/// The distinct solid colors used by fills and strokes on `page`, most used
/// first, at most `limit`.
pub fn document_colors(document: &Document, page: NodeId, limit: usize) -> Vec<Color> {
    let mut counts: Vec<(Color, usize)> = Vec::new();
    let mut count = |color: Color| match counts.iter_mut().find(|(seen, _)| *seen == color) {
        Some((_, n)) => *n += 1,
        None => counts.push((color, 1)),
    };
    for id in document.descendants(page) {
        let Some(node) = document.node(id) else {
            continue;
        };
        for color in solid_colors(node) {
            count(color);
        }
    }
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts
        .into_iter()
        .take(limit)
        .map(|(color, _)| color)
        .collect()
}

fn solid_colors(node: &Node) -> impl Iterator<Item = Color> + '_ {
    node.fills
        .iter()
        .chain(&node.strokes)
        .filter_map(|paint| match paint.kind {
            PaintKind::Solid { color } => Some(color.with_alpha(255)),
            _ => None,
        })
}
