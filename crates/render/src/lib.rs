//! Turns a misketch document into pixels and export files.
//!
//! This crate is the single source of pixels: the canvas, exports,
//! thumbnails and the agent's screenshots all come from the same drawing
//! code, so what the agent sees is what the person sees and what gets
//! exported. It follows Figma's rendering semantics: stacked paints,
//! gradients, image fills, aligned strokes with arrowheads, layer opacity
//! and blend modes with isolation, clipping, masks, shadows and blurs.
//!
//! Two entry points:
//!
//! - [`Renderer`] renders on demand: a layer at a scale, a region of a page,
//!   or an export file (PNG, JPG, WebP, SVG, PDF).
//! - [`Canvas`] serves the interactive canvas: describe the viewport each
//!   frame and get the best tiles available right away, while sharper or
//!   updated tiles are drawn on background threads.
//!
//! Missing things never fail: a missing node renders as an empty image, a
//! missing or undecodable image asset paints nothing for that paint.

mod canvas;
mod draw;
mod effects;
mod export;
mod filters;
mod geometry;
mod grid;
mod image;
mod images;
mod lift;
mod memo;
mod paint;
mod scene;
mod svg;

use std::sync::Arc;

use kurbo::{Affine, Rect};
use misketch_core::{Assets, Document, ExportFormat, ExportSetting, NodeId};

pub use canvas::{Canvas, Frame, Tile, TileId, Viewport};
pub use export::export_file_name;
pub use image::{Image, TileImage};

use draw::{Painter, Surface, outset, round_out};
use images::ImageCache;
use scene::{Scene, Scenes};

/// The largest width or height of a rendered image, in pixels. Larger
/// requests are rendered at the largest scale that fits.
pub const MAX_IMAGE_SIZE: u32 = 16_384;

/// Renders documents on demand. Cheap to clone: clones share the decoded
/// image cache, so create one per project and pass it around.
#[derive(Clone)]
pub struct Renderer {
    images: Arc<ImageCache>,
    scenes: Arc<Scenes>,
}

impl Renderer {
    /// A renderer that reads images from `assets`.
    pub fn new(assets: Assets) -> Self {
        Self {
            images: Arc::new(ImageCache::new(assets)),
            scenes: Arc::new(Scenes::default()),
        }
    }

    /// Renders a layer and everything below it at `scale` device pixels per
    /// page pixel, without the page background (transparent around it).
    ///
    /// The image covers everything the layer paints, including strokes
    /// outside its box and shadows, rounded out to whole pixels. Ancestors'
    /// clipping, opacity and effects do not apply; their transforms do. A
    /// missing or hidden node, or one that paints nothing, gives an empty
    /// image. Images larger than [`MAX_IMAGE_SIZE`] are scaled down to fit.
    pub fn render_node(&self, document: &Document, node: NodeId, scale: f64) -> Image {
        let scene = self.scenes.of(document, node);
        let Some(bounds) = scene.page_bounds(document, node) else {
            return Image::default();
        };
        let scale = fit_scale(bounds, scale);
        let Some(rect) = round_out(bounds.scale_from_origin(scale)) else {
            return Image::default();
        };
        // Backdrop effects inside the layer read around each band.
        let apron = (scene.backdrop_reach(document, node) * scale).ceil() as i32;
        let pixmap = in_bands(rect, |band| {
            let mut surface = Surface::new(outset(band, apron))?;
            self.painter(document, &scene, scale).draw_root(
                node,
                Affine::scale(scale),
                &mut surface,
            );
            let crop = tiny_skia::IntRect::from_xywh(
                band.x() - surface.origin.0,
                band.y() - surface.origin.1,
                band.width(),
                band.height(),
            )?;
            surface.pixmap.clone_rect(crop)
        });
        pixmap.map(Image::from_pixmap).unwrap_or_default()
    }

    /// Renders the part of `page` inside `area` (page coordinates) at
    /// `scale`, over the page's canvas color: exactly what the canvas shows
    /// there. The image measures `area` × `scale`, rounded up.
    pub fn render_area(&self, document: &Document, page: NodeId, area: Rect, scale: f64) -> Image {
        if !document.contains(page) {
            return Image::default();
        }
        let scene = self.scenes.of(document, page);
        let scale = fit_scale(area, scale);
        let width = (area.width() * scale).ceil();
        let height = (area.height() * scale).ceil();
        let Some(rect) = round_out(Rect::new(0.0, 0.0, width, height)) else {
            return Image::default();
        };
        let page_to_device = Affine::scale(scale) * Affine::translate(-area.origin().to_vec2());
        let pixmap = in_bands(rect, |band| {
            let painter = self.painter(document, &scene, scale);
            let offset = Affine::translate((-f64::from(band.x()), -f64::from(band.y())));
            let local = tiny_skia::IntRect::from_xywh(0, 0, band.width(), band.height())?;
            render_region(&painter, page, offset * page_to_device, local)
        });
        pixmap.map(Image::from_pixmap).unwrap_or_default()
    }

    /// The file contents for exporting `node` with `setting`: PNG, JPG or
    /// WebP rendered at the setting's size, or SVG and PDF as vectors (text
    /// as outlines, effects as filters where the format can express them).
    ///
    /// The export covers what [`Renderer::render_node`] covers. A missing
    /// node or one that paints nothing exports a one-pixel transparent image
    /// (an empty page for SVG and PDF).
    pub fn export(&self, document: &Document, node: NodeId, setting: &ExportSetting) -> Vec<u8> {
        let scene = Scene::build(document, node);
        let bounds = scene.page_bounds(document, node);
        let size = bounds.map_or((0.0, 0.0), |bounds| (bounds.width(), bounds.height()));
        let scale = export::export_scale(setting, size.0, size.1);
        match setting.format {
            ExportFormat::Png | ExportFormat::Jpg | ExportFormat::Webp => {
                export::encode_raster(&self.render_node(document, node, scale), setting.format)
            }
            ExportFormat::Svg => {
                svg::write(&self.painter(document, &scene, scale), node, bounds).into_bytes()
            }
            ExportFormat::Pdf => {
                let markup = svg::write(&self.painter(document, &scene, scale), node, bounds);
                svg::to_pdf(&markup)
            }
        }
    }

    fn painter<'a>(&'a self, document: &'a Document, scene: &'a Scene, zoom: f64) -> Painter<'a> {
        Painter::new(document, scene, &self.images, zoom)
    }
}

/// Draws `rect` (device pixels) with `draw`, which returns the pixels of
/// the part of `rect` it is given. Large images are split into horizontal
/// bands drawn on all cores; drawing is seamless across bands as it is
/// across canvas tiles.
fn in_bands(
    rect: tiny_skia::IntRect,
    draw: impl Fn(tiny_skia::IntRect) -> Option<tiny_skia::Pixmap> + Sync,
) -> Option<tiny_skia::Pixmap> {
    const SMALLEST_BAND: u32 = 128;
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get()) as u32;
    let count = threads
        .min(rect.height() / SMALLEST_BAND)
        .min((u64::from(rect.width()) * u64::from(rect.height()) / (256 * 256)) as u32)
        .max(1);
    if count == 1 {
        return draw(rect);
    }
    let step = rect.height().div_ceil(count);
    let bands: Vec<tiny_skia::IntRect> = (0..count)
        .filter_map(|index| {
            let top = index * step;
            let height = step.min(rect.height().saturating_sub(top));
            (height > 0).then(|| {
                tiny_skia::IntRect::from_xywh(rect.x(), rect.y() + top as i32, rect.width(), height)
            })?
        })
        .collect();
    let drawn: Vec<Option<tiny_skia::Pixmap>> = std::thread::scope(|scope| {
        let handles: Vec<_> = bands
            .iter()
            .map(|band| scope.spawn(|| draw(*band)))
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().ok().flatten())
            .collect()
    });
    let mut image = tiny_skia::Pixmap::new(rect.width(), rect.height())?;
    let row = rect.width() as usize * 4;
    for (band, pixels) in bands.iter().zip(drawn) {
        let pixels = pixels?;
        let top = (band.y() - rect.y()) as usize;
        image.data_mut()[top * row..(top + band.height() as usize) * row]
            .copy_from_slice(pixels.data());
    }
    Some(image)
}

/// `scale`, reduced if needed so `bounds` stays within [`MAX_IMAGE_SIZE`].
fn fit_scale(bounds: Rect, scale: f64) -> f64 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let largest = bounds.width().max(bounds.height()) * scale;
    if largest > f64::from(MAX_IMAGE_SIZE) {
        scale * f64::from(MAX_IMAGE_SIZE) / largest
    } else {
        scale
    }
}

/// Draws the page region `rect` (device pixels under `page_to_device`) over
/// the page background. Background blurs sample beyond the region, so the
/// region is drawn with a margin and cropped.
fn render_region(
    painter: &Painter,
    page: NodeId,
    page_to_device: Affine,
    rect: tiny_skia::IntRect,
) -> Option<tiny_skia::Pixmap> {
    // Reaches too wide to draw at this zoom are left out, as the nodes
    // that have them leave out their backdrop effects.
    let backdrop = painter.scene.backdrop_reach_within(
        painter.document,
        page,
        draw::WIDEST_REACH / painter.zoom,
    );
    let apron = (backdrop * painter.zoom).ceil() as i32;
    let drawn = outset(rect, apron);
    let mut surface = Surface::new(drawn)?;
    painter.draw_background(page, &mut surface);
    painter.draw_page(page, page_to_device, &mut surface);
    if apron == 0 {
        return Some(surface.pixmap);
    }
    let crop = tiny_skia::IntRect::from_xywh(apron, apron, rect.width(), rect.height())?;
    surface.pixmap.clone_rect(crop)
}
