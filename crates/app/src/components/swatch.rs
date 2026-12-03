//! Color swatch (DESIGN.md §5.2: `--radius-1`): a small square of a document
//! color, edged with a hairline so pale colors stay visible on any surface.

use gpui::{App, Hsla, IntoElement, Window, div, prelude::*};

use crate::theme::{Theme, metrics, radius};

/// A 12px swatch of `color`.
#[derive(IntoElement)]
pub struct Swatch {
    color: Hsla,
}

impl Swatch {
    /// A swatch of `color` (document content, shown unaltered).
    pub fn new(color: impl Into<Hsla>) -> Self {
        Self {
            color: color.into(),
        }
    }
}

impl RenderOnce for Swatch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Theme::of(cx).colors();
        div()
            .flex_none()
            .size(metrics::SWATCH)
            .rounded(radius::R1)
            .border_1()
            .border_color(colors.rule_strong)
            .bg(self.color)
    }
}
