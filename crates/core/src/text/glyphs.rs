//! Glyph shapes: outlines in font units, cached for the whole process, and
//! color glyphs (emoji) rasterized on demand.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use cosmic_text::fontdb;
use kurbo::{Affine, BezPath, Point, Rect};
use swash::scale::image::Content;
use swash::scale::{Render, Source, StrikeWith};
use swash::zeno::{Command, Format, PathData as _};

use super::fonts::{Worker, with_worker};

/// Identifies one glyph of one face; outlines do not depend on the size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct GlyphKey {
    pub font: fontdb::ID,
    pub glyph: u16,
    /// The weight requested from a variable font; irrelevant for static faces
    /// but harmless in the key.
    pub weight: u16,
    /// Further variable axis values, from [`intern_variations`]; 0 for none.
    pub instance: u32,
}

/// Variable axis settings: (tag, value) pairs sorted by tag.
type AxisSettings = Arc<[([u8; 4], f32)]>;

/// Axis settings, interned so glyph keys stay small and `Copy`.
static INSTANCES: Mutex<Vec<AxisSettings>> = Mutex::new(Vec::new());

/// The id of a set of axis settings (`tag`, value), sorted by tag; the
/// empty set is 0. Ids are stable for the life of the process.
pub(super) fn intern_variations(settings: &[([u8; 4], f32)]) -> u32 {
    if settings.is_empty() {
        return 0;
    }
    let mut instances = INSTANCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(index) = instances.iter().position(|known| **known == *settings) {
        return index as u32 + 1;
    }
    instances.push(Arc::from(settings));
    instances.len() as u32
}

/// The axis settings interned as `instance`.
pub(super) fn variations_of(instance: u32) -> AxisSettings {
    let instances = INSTANCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    instance
        .checked_sub(1)
        .and_then(|index| instances.get(index as usize).cloned())
        .unwrap_or_else(|| Arc::from([]))
}

/// Swash settings for a glyph key: its weight, then its other axes (which
/// may override the weight).
fn settings(key: GlyphKey) -> Vec<swash::Setting<f32>> {
    let mut settings = vec![swash::Setting {
        tag: swash::tag_from_bytes(b"wght"),
        value: f32::from(key.weight),
    }];
    settings.extend(
        variations_of(key.instance)
            .iter()
            .map(|(tag, value)| swash::Setting {
                tag: swash::tag_from_bytes(tag),
                value: *value,
            }),
    );
    settings
}

/// What a glyph looks like, independent of size.
#[derive(Clone, Debug)]
pub(super) enum GlyphShape {
    /// A monochrome outline in font units, y up.
    Outline {
        path: Arc<BezPath>,
        units_per_em: f64,
    },
    /// A glyph with its own colors (emoji): drawn as an image.
    Color,
    /// Nothing to draw (spaces, missing glyphs).
    Blank,
}

/// The shape of `key`, extracted once per process.
pub(super) fn glyph_shape(worker: &mut Worker, key: GlyphKey) -> GlyphShape {
    static SHAPES: BoundedCache<GlyphKey, GlyphShape> = BoundedCache::new(65_536);
    if let Some(shape) = SHAPES.get(&key) {
        return shape;
    }
    let shape = extract_shape(worker, key);
    SHAPES.insert(key, shape.clone());
    shape
}

fn extract_shape(worker: &mut Worker, key: GlyphKey) -> GlyphShape {
    let Some(font) = worker.fonts.get_font(key.font, fontdb::Weight(key.weight)) else {
        return GlyphShape::Blank;
    };
    let swash_font = font.as_swash();
    let units_per_em = f64::from(swash_font.metrics(&[]).units_per_em);
    let mut scaler = worker
        .scaler
        .builder(swash_font)
        .size(0.0)
        .hint(false)
        // Coordinates for every axis, not `variations`, which would keep
        // values of axes not mentioned from the context's previous use.
        .normalized_coords(swash_font.variations().normalized_coords(settings(key)))
        .build();
    if scaler.has_color_outlines() && scaler.scale_color_outline(key.glyph).is_some() {
        return GlyphShape::Color;
    }
    if let Some(outline) = scaler.scale_outline(key.glyph) {
        let path = to_bez_path(outline.path().commands());
        return if path.elements().is_empty() {
            GlyphShape::Blank
        } else {
            GlyphShape::Outline {
                path: Arc::new(path),
                units_per_em,
            }
        };
    }
    if scaler.has_color_bitmaps()
        && scaler
            .scale_color_bitmap(key.glyph, StrikeWith::LargestSize)
            .is_some()
    {
        return GlyphShape::Color;
    }
    GlyphShape::Blank
}

fn to_bez_path(commands: impl Iterator<Item = Command>) -> BezPath {
    let point = |vector: swash::zeno::Vector| Point::new(f64::from(vector.x), f64::from(vector.y));
    let mut path = BezPath::new();
    for command in commands {
        match command {
            Command::MoveTo(to) => path.move_to(point(to)),
            Command::LineTo(to) => path.line_to(point(to)),
            Command::QuadTo(control, to) => path.quad_to(point(control), point(to)),
            Command::CurveTo(first, second, to) => {
                path.curve_to(point(first), point(second), point(to))
            }
            Command::Close => path.close_path(),
        }
    }
    path
}

/// A glyph that carries its own colors, such as an emoji. Color glyphs cannot
/// be expressed as outlines filled with the layer's paints, so a layout lists
/// them separately and the renderer draws them as images from
/// [`ColorGlyph::rasterize`], at the resolution it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorGlyph {
    /// The glyph's origin on the baseline, in the layer's local coordinates.
    pub origin: Point,
    /// The font size in pixels.
    pub font_size: f64,
    /// The glyph's em box (advance × line extent), in the layer's local
    /// coordinates; a good estimate of where pixels land before rasterizing.
    pub bounds: Rect,
    pub(super) key: GlyphKey,
}

/// A rasterized color glyph.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width × height` pixels, row by row from the top, as RGBA with 8 bits
    /// per channel and premultiplied alpha.
    pub rgba: Arc<[u8]>,
    /// Where to draw the image, in the layer's local coordinates.
    pub bounds: Rect,
}

impl ColorGlyph {
    /// Rasterizes the glyph for display at `scale` device pixels per layer
    /// unit, or `None` if the font cannot draw it. Results are cached, so
    /// asking again for the same scale is cheap.
    pub fn rasterize(&self, scale: f64) -> Option<GlyphImage> {
        static IMAGES: BoundedCache<(GlyphKey, u64), Option<GlyphImage>> = BoundedCache::new(1_024);
        let pixels_per_em = (self.font_size * scale).clamp(1.0, 2_048.0);
        let cache_key = (self.key, pixels_per_em.to_bits());
        let image = match IMAGES.get(&cache_key) {
            Some(image) => image,
            None => {
                let image = with_worker(|worker| render_color(worker, self.key, pixels_per_em));
                IMAGES.insert(cache_key, image.clone());
                image
            }
        }?;
        // Cached images are placed relative to the origin; move them here.
        let offset = Affine::translate(self.origin.to_vec2());
        Some(GlyphImage {
            bounds: offset.transform_rect_bbox(image.bounds.scale_from_origin(1.0 / scale)),
            ..image
        })
    }
}

/// Renders a color glyph at `pixels_per_em`, with bounds in pixels relative
/// to the glyph origin.
fn render_color(worker: &mut Worker, key: GlyphKey, pixels_per_em: f64) -> Option<GlyphImage> {
    let font = worker
        .fonts
        .get_font(key.font, fontdb::Weight(key.weight))?;
    let mut scaler = worker
        .scaler
        .builder(font.as_swash())
        .size(pixels_per_em as f32)
        .hint(false)
        .normalized_coords(
            font.as_swash()
                .variations()
                .normalized_coords(settings(key)),
        )
        .build();
    let image = Render::new(&[
        Source::ColorOutline(0),
        Source::ColorBitmap(StrikeWith::BestFit),
    ])
    .format(Format::Alpha)
    .render(&mut scaler, key.glyph)?;
    if image.content != Content::Color || image.placement.width == 0 {
        return None;
    }
    let placement = image.placement;
    let mut rgba = image.data;
    premultiply(&mut rgba);
    Some(GlyphImage {
        width: placement.width,
        height: placement.height,
        rgba: rgba.into(),
        bounds: Rect::new(
            f64::from(placement.left),
            -f64::from(placement.top),
            f64::from(placement.left) + f64::from(placement.width),
            -f64::from(placement.top) + f64::from(placement.height),
        ),
    })
}

fn premultiply(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
}

/// A thread-safe map that forgets its oldest half when it grows past its
/// capacity, so memory stays bounded while recently used entries survive.
pub(super) struct BoundedCache<K, V> {
    capacity: usize,
    entries: Mutex<Option<CacheEntries<K, V>>>,
}

struct CacheEntries<K, V> {
    map: HashMap<K, (V, u64)>,
    clock: u64,
}

impl<K: Eq + Hash + Clone, V: Clone> BoundedCache<K, V> {
    pub const fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: Mutex::new(None),
        }
    }

    pub fn get(&self, key: &K) -> Option<V> {
        let mut guard = self.lock();
        let entries = guard.as_mut()?;
        entries.clock += 1;
        let clock = entries.clock;
        entries.map.get_mut(key).map(|(value, used)| {
            *used = clock;
            value.clone()
        })
    }

    pub fn insert(&self, key: K, value: V) {
        let mut guard = self.lock();
        let entries = guard.get_or_insert_with(|| CacheEntries {
            map: HashMap::new(),
            clock: 0,
        });
        entries.clock += 1;
        if entries.map.len() >= self.capacity {
            let mut ages: Vec<u64> = entries.map.values().map(|(_, used)| *used).collect();
            let middle = ages.len() / 2;
            let (_, threshold, _) = ages.select_nth_unstable(middle);
            let threshold = *threshold;
            entries.map.retain(|_, (_, used)| *used > threshold);
        }
        entries.map.insert(key, (value, entries.clock));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<CacheEntries<K, V>>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
