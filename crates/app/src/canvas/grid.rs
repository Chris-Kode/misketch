//! The pixel grid (DESIGN.md §6): a 1px dot in `--rule` at every page pixel
//! corner from 400% zoom.
//!
//! Hundreds of thousands of dots would cost milliseconds as quads, so one
//! row of dots is drawn into a one-pixel-tall image and that image is
//! painted once per row. The row is rebuilt only when the zoom, the
//! horizontal scroll phase, the width or the color changes.

use std::sync::Arc;

use gpui::{Bounds, Corners, Hsla, RenderImage, Rgba, Window, point, px, size};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as Pixel};
use misketch_core::geometry::Point;

use super::viewport::Projection;

/// The zoom from which the grid shows.
const GRID_ZOOM: f64 = 4.0;

/// The pixel grid painter. Keeps the current row image.
#[derive(Default)]
pub struct PixelGrid {
    row: Option<(RowKey, Arc<RenderImage>)>,
}

#[derive(Clone, Copy, PartialEq)]
struct RowKey {
    zoom: u64,
    phase: i64,
    width: u32,
    color: [u8; 4],
}

impl PixelGrid {
    /// Paints the grid over the region of `projection` in `color`, if the
    /// zoom is at least 400%. Releases the row image below that.
    pub fn paint(&mut self, projection: &Projection, color: Hsla, window: &mut Window) {
        if projection.zoom() < GRID_ZOOM {
            if let Some((_, image)) = self.row.take() {
                let _ = window.drop_image(image);
            }
            return;
        }
        let scale = projection.scale_factor();
        let region = projection.region();
        let width = (f64::from(region.size.width) * scale).ceil() as u32;
        let visible = projection.visible_page();
        let first_column = visible.x0.ceil();
        // Device x of the first dot, relative to the region.
        let start =
            (f64::from(projection.to_window(Point::new(first_column, 0.0)).x - region.origin.x)
                * scale)
                .round();
        let key = RowKey {
            zoom: projection.zoom().to_bits(),
            phase: start as i64,
            width,
            color: bgra(color),
        };
        let image = match &self.row {
            Some((current, image)) if *current == key => image.clone(),
            _ => {
                let image = Arc::new(row_image(key, projection.zoom() * scale, start));
                if let Some((_, old)) = self.row.replace((key, image.clone())) {
                    let _ = window.drop_image(old);
                }
                image
            }
        };
        let row_height = px((1.0 / scale) as f32);
        let mut y = visible.y0.ceil();
        while y <= visible.y1 {
            let top = projection.to_window(Point::new(0.0, y)).y;
            let bounds = Bounds::new(
                point(region.origin.x, top),
                size(px((f64::from(width) / scale) as f32), row_height),
            );
            let _ = window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false);
            y += 1.0;
        }
    }
}

/// One row of dots: `spacing` device pixels apart, the first at `start`.
fn row_image(key: RowKey, spacing: f64, start: f64) -> RenderImage {
    let mut buffer = ImageBuffer::from_pixel(key.width.max(1), 1, Pixel([0, 0, 0, 0]));
    let mut x = start;
    while x < f64::from(key.width) {
        if x >= 0.0 {
            buffer.put_pixel(x as u32, 0, Pixel(key.color));
        }
        x += spacing;
    }
    RenderImage::new(vec![ImageFrame::new(buffer)])
}

/// A color as straight-alpha BGRA, as GPUI's sprites take it.
fn bgra(color: Hsla) -> [u8; 4] {
    let rgba: Rgba = color.into();
    let channel = |value: f32| (value * 255.0).round() as u8;
    [
        channel(rgba.b),
        channel(rgba.g),
        channel(rgba.r),
        (rgba.a * 255.0).round() as u8,
    ]
}
