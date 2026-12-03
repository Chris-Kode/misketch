//! Decoded image assets, with their color adjustments applied and a mipmap
//! chain so that images shown small are filtered instead of aliased.

use std::sync::Arc;

use crate::memo::Memo;

use misketch_core::{Assets, ImageFilters};
use tiny_skia::{IntSize, Pixmap};

/// Decoded bytes kept around before least recently used images are dropped.
const BUDGET_BYTES: usize = 512 * 1024 * 1024;
/// Bytes of effect layers kept around.
const LAYER_BUDGET_BYTES: usize = 256 * 1024 * 1024;

/// An image ready to draw: the full-resolution pixels (premultiplied) and
/// successively halved copies.
pub(crate) struct Decoded {
    /// Level 0 is full resolution; each next level halves both dimensions.
    pub levels: Vec<Pixmap>,
}

impl Decoded {
    /// Width of the full-resolution image in pixels.
    pub(crate) fn width(&self) -> u32 {
        self.levels[0].width()
    }

    /// Height of the full-resolution image in pixels.
    pub(crate) fn height(&self) -> u32 {
        self.levels[0].height()
    }

    /// The level to sample when one full-resolution pixel covers `density`
    /// output pixels: the smallest level that is still at least as dense as
    /// the output, so sampling never skips source pixels.
    pub(crate) fn level_for(&self, density: f64) -> usize {
        if density.is_nan() || density <= 0.0 || density >= 1.0 {
            return 0;
        }
        let level = (1.0 / density).log2().floor().max(0.0) as usize;
        level.min(self.levels.len() - 1)
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    asset: String,
    filters: [u64; 7],
}

/// Identifies a node's layer drawn with its effects at one placement: the
/// node, the version of its shape, the linear part of its device transform
/// and the fractional part of its device position.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct LayerKey {
    /// The node.
    pub node: misketch_core::NodeId,
    /// The scene's version of its shape.
    pub version: u64,
    /// Bits of the transform's linear coefficients and of the fractions of
    /// its translation.
    pub placement: [u64; 6],
}

/// Decoded images by asset hash and filters, and rendered effect layers,
/// shared by every thread that draws. Missing or undecodable assets decode
/// to `None` (they draw nothing).
pub(crate) struct ImageCache {
    assets: Assets,
    images: Memo<Key, Decoded>,
    layers: Memo<LayerKey, Pixmap>,
}

impl ImageCache {
    /// A cache reading from `assets`.
    pub(crate) fn new(assets: Assets) -> Self {
        Self {
            assets,
            images: Memo::new(BUDGET_BYTES, |image| {
                image.levels.iter().map(|level| level.data().len()).sum()
            }),
            layers: Memo::new(LAYER_BUDGET_BYTES, |layer| layer.data().len()),
        }
    }

    /// The asset `hash` with `filters` applied, decoding it on first use.
    pub(crate) fn get(&self, hash: &str, filters: &ImageFilters) -> Option<Arc<Decoded>> {
        let key = Key {
            asset: hash.to_owned(),
            filters: [
                filters.exposure,
                filters.contrast,
                filters.saturation,
                filters.temperature,
                filters.tint,
                filters.highlights,
                filters.shadows,
            ]
            .map(f64::to_bits),
        };
        self.images
            .get_or_make(key, || decode(&self.assets, hash, filters))
    }

    /// A node's layer with its effects for `key`, drawn by `draw` on first
    /// use.
    pub(crate) fn layer(
        &self,
        key: LayerKey,
        draw: impl FnOnce() -> Option<Pixmap>,
    ) -> Option<Arc<Pixmap>> {
        self.layers.get_or_make(key, draw)
    }
}

fn decode(assets: &Assets, hash: &str, filters: &ImageFilters) -> Option<Decoded> {
    let bytes = assets.get(hash)?;
    let mut rgba = image::load_from_memory(&bytes).ok()?.into_rgba8();
    if *filters != ImageFilters::default() {
        for pixel in rgba.pixels_mut() {
            adjust(&mut pixel.0, filters);
        }
    }
    let (width, height) = rgba.dimensions();
    let mut data = rgba.into_raw();
    for pixel in data.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let base = Pixmap::from_vec(data, IntSize::from_wh(width, height)?)?;
    let mut levels = vec![base];
    while let Some(next) = levels.last().and_then(halve) {
        levels.push(next);
    }
    Some(Decoded { levels })
}

/// The image at half size, each pixel the average of the 2×2 (or smaller,
/// at odd edges) block it covers. `None` once the image is a single pixel.
fn halve(source: &Pixmap) -> Option<Pixmap> {
    let (width, height) = (source.width(), source.height());
    if width == 1 && height == 1 {
        return None;
    }
    let (half_width, half_height) = (width.div_ceil(2), height.div_ceil(2));
    let mut target = Pixmap::new(half_width, half_height)?;
    let source_data = source.data();
    let target_data = target.data_mut();
    for y in 0..half_height {
        let rows = [2 * y, (2 * y + 1).min(height - 1)];
        for x in 0..half_width {
            let columns = [2 * x, (2 * x + 1).min(width - 1)];
            let mut sum = [0u32; 4];
            for row in rows {
                for column in columns {
                    let offset = ((row * width + column) * 4) as usize;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += u32::from(source_data[offset + channel]);
                    }
                }
            }
            let offset = ((y * half_width + x) * 4) as usize;
            for (channel, total) in sum.iter().enumerate() {
                target_data[offset + channel] = ((total + 2) / 4) as u8;
            }
        }
    }
    Some(target)
}

/// Applies Figma-style image adjustments to one straight-alpha sRGB pixel.
fn adjust(pixel: &mut [u8; 4], filters: &ImageFilters) {
    let mut color = [0, 1, 2].map(|channel| f64::from(pixel[channel]) / 255.0);
    let luma = |color: &[f64; 3]| 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];

    if filters.exposure != 0.0 {
        let gain = 2f64.powf(filters.exposure * 1.5);
        color = color.map(|value| value * gain);
    }
    if filters.temperature != 0.0 {
        color[0] *= 1.0 + 0.25 * filters.temperature;
        color[2] *= 1.0 - 0.25 * filters.temperature;
    }
    if filters.tint != 0.0 {
        color[1] *= 1.0 - 0.25 * filters.tint;
        color[0] *= 1.0 + 0.08 * filters.tint;
        color[2] *= 1.0 + 0.08 * filters.tint;
    }
    if filters.highlights != 0.0 || filters.shadows != 0.0 {
        let light = luma(&color).clamp(0.0, 1.0);
        let highlight_weight = ((light - 0.5) * 2.0).max(0.0).powi(2);
        let shadow_weight = ((0.5 - light) * 2.0).max(0.0).powi(2);
        let shift =
            0.35 * (filters.highlights * highlight_weight + filters.shadows * shadow_weight);
        color = color.map(|value| value + shift);
    }
    if filters.contrast != 0.0 {
        let factor = 1.0 + filters.contrast;
        color = color.map(|value| (value - 0.5) * factor + 0.5);
    }
    if filters.saturation != 0.0 {
        let light = luma(&color);
        let factor = 1.0 + filters.saturation;
        color = color.map(|value| light + (value - light) * factor);
    }
    for (channel, value) in color.into_iter().enumerate() {
        pixel[channel] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
}
