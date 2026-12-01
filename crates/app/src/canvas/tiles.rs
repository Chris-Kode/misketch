//! Painting the renderer's tiles: one GPU upload per tile, kept while the
//! tile is in the frame and dropped as soon as it leaves, so memory stays
//! flat however far the person pans and zooms.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use gpui::{Bounds, Corners, Hsla, RenderImage, Rgba, Window, fill, point, px, size};
use image::{Frame as ImageFrame, ImageBuffer};
use misketch_core::Color;
use misketch_render::{Frame, Tile, TileId};

use super::viewport::Projection;

/// The GPU side of the canvas pixels. Paint a [`Frame`] with
/// [`TileLayer::paint`] every time the canvas paints.
#[derive(Default)]
pub struct TileLayer {
    uploads: HashMap<TileId, Arc<RenderImage>>,
}

impl TileLayer {
    /// Paints `frame` into the region of `projection`: the background
    /// first, then the tiles in order. Tiles new to this frame are uploaded;
    /// uploads of tiles no longer in the frame are released.
    pub fn paint(&mut self, frame: &Frame, projection: &Projection, window: &mut Window) {
        let region = projection.region();
        if let Some(background) = frame.background {
            window.paint_quad(fill(region, color(background)));
        }
        let scale = projection.scale_factor() as f32;
        let mut shown = HashMap::with_capacity(frame.tiles.len());
        for tile in &frame.tiles {
            let image = self
                .uploads
                .remove(&tile.id)
                .unwrap_or_else(|| Arc::new(upload(tile)));
            let destination = &tile.destination;
            let bounds = Bounds::new(
                region.origin
                    + point(
                        px(destination.x0 as f32 / scale),
                        px(destination.y0 as f32 / scale),
                    ),
                size(
                    px(destination.width() as f32 / scale),
                    px(destination.height() as f32 / scale),
                ),
            );
            let _ = window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false);
            shown.insert(tile.id, image);
        }
        for (_, gone) in std::mem::replace(&mut self.uploads, shown) {
            let _ = window.drop_image(gone);
        }
    }

    /// How many tiles are uploaded right now.
    pub fn len(&self) -> usize {
        self.uploads.len()
    }
}

/// The tile's pixels as a GPU image: straight-alpha BGRA, as GPUI's sprite
/// shader blends them. The renderer's pixels are premultiplied, so partly
/// covered pixels (anti-aliased edges over a transparent page) are divided
/// back by their alpha; blending them premultiplied would darken every
/// edge.
///
/// This runs for every new tile on the UI thread, so it works a pixel at a
/// time with a plain channel swap, and divides only the few partly covered
/// pixels, through a lookup table.
fn upload(tile: &Tile) -> RenderImage {
    let source = tile.image.premultiplied_rgba();
    let table = unpremultiply_table();
    let mut bytes = vec![0; source.len()];
    for (out, pixel) in bytes
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(source.as_chunks::<4>().0)
    {
        let alpha = pixel[3];
        *out = if alpha == u8::MAX || alpha == 0 {
            [pixel[2], pixel[1], pixel[0], alpha]
        } else {
            let row = &table[usize::from(alpha) * 256..][..256];
            [
                row[usize::from(pixel[2])],
                row[usize::from(pixel[1])],
                row[usize::from(pixel[0])],
                alpha,
            ]
        };
    }
    let buffer = ImageBuffer::from_raw(tile.image.width(), tile.image.height(), bytes)
        .unwrap_or_else(|| ImageBuffer::new(0, 0));
    RenderImage::new(vec![ImageFrame::new(buffer)])
}

/// `table[alpha * 256 + channel]` is the straight value of a premultiplied
/// `channel` at `alpha`.
fn unpremultiply_table() -> &'static [u8] {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..256u32)
            .flat_map(|alpha| {
                (0..256u32).map(move |channel| match alpha {
                    0 => 0,
                    _ => ((channel * 255 + alpha / 2) / alpha).min(255) as u8,
                })
            })
            .collect()
    })
}

/// A document color as a GPUI color.
pub fn color(color: Color) -> Hsla {
    Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: f32::from(color.a) / 255.0,
    }
    .into()
}
