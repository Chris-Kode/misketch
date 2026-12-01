//! The checkerboard drawn behind translucent colors (alpha slider, swatches
//! of colors with opacity), in two surface greys so it reads in both themes.

use gpui::{App, Bounds, IntoElement, Window, canvas, fill, point, prelude::*, size};

use crate::theme::{Theme, metrics};

/// A checkerboard filling its parent. Place it first, absolutely, under the
/// translucent color.
pub fn checkerboard(cx: &App) -> impl IntoElement {
    let colors = *Theme::of(cx).colors();
    canvas(
        |_, _, _| (),
        move |bounds, _, window: &mut Window, _| {
            let cell = metrics::SPACE_1;
            window.paint_quad(fill(bounds, colors.surface_raised));
            let columns = (bounds.size.width / cell).ceil() as usize;
            let rows = (bounds.size.height / cell).ceil() as usize;
            for row in 0..rows {
                for column in (row % 2..columns).step_by(2) {
                    let origin = point(
                        bounds.left() + cell * column as f32,
                        bounds.top() + cell * row as f32,
                    );
                    let cell_bounds = Bounds::new(origin, size(cell, cell)).intersect(&bounds);
                    window.paint_quad(fill(cell_bounds, colors.surface_active));
                }
            }
        },
    )
    .absolute()
    .size_full()
}
