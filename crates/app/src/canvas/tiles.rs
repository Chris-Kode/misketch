//! Painting the renderer's tiles: one GPU upload per tile, kept while the
//! tile is in the frame and dropped as soon as it leaves, so memory stays
//! flat however far the person pans and zooms.
//!
//! Layers can fade in ([`TileLayer::fade_in`]): while they do, their area is
//! painted with the pixels from before, and the new pixels go over it at a
//! growing opacity. The window sets opacity per element, so the host paints
//! them from an element of its own per fade ([`TileLayer::fades`],
//! [`TileLayer::paint_fade`]).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Corners, Hsla, Pixels, Point as ScreenPoint, RenderImage, Rgba, Window, fill, point,
    px, size,
};
use image::{Frame as ImageFrame, ImageBuffer};
use misketch_core::Color;
use misketch_core::geometry::Rect;
use misketch_render::{Frame, Tile, TileId};

use super::viewport::Projection;
use crate::theme::motion;

/// How long a fade waits for its new pixels before giving up.
const PIXELS_DUE: Duration = Duration::from_secs(1);

/// The GPU side of the canvas pixels. Paint a [`Frame`] with
/// [`TileLayer::paint`] every time the canvas paints.
#[derive(Default)]
pub struct TileLayer {
    uploads: HashMap<TileId, Arc<RenderImage>>,
    /// The frame painted last, to read pixels back from.
    shown: Frame,
    /// Areas fading in, oldest first.
    arrivals: Vec<Arrival>,
    next_arrival: u64,
}

/// One image cropped to a part of the screen.
#[derive(Clone)]
struct Piece {
    part: Bounds<Pixels>,
    whole: Bounds<Pixels>,
    image: Arc<RenderImage>,
}

impl Piece {
    /// The piece cropped to `area`, if they overlap.
    fn within(&self, area: Bounds<Pixels>) -> Option<Piece> {
        let part = self.part.intersect(&area);
        (part.size.width > px(0.) && part.size.height > px(0.)).then(|| Piece {
            part,
            ..self.clone()
        })
    }

    fn paint(&self, window: &mut Window) {
        let _ = window.paint_image(
            self.part,
            self.whole,
            Corners::default(),
            self.image.clone(),
            0,
            false,
        );
    }
}

/// An area of the page fading in.
struct Arrival {
    id: u64,
    area: Rect,
    /// Where the area was on screen when the fade began; the fade ends if the
    /// view moves.
    on_screen: Bounds<Pixels>,
    /// What was painted before, and the tiles it came from.
    before: Vec<Piece>,
    tiles: Vec<TileId>,
    registered: Instant,
    duration: Duration,
    /// When the new pixels first showed.
    since: Option<Instant>,
    /// The new pixels of the last paint, for [`TileLayer::paint_fade`].
    after: Vec<Piece>,
}

impl Arrival {
    fn is_over(&self, projection: &Projection) -> bool {
        projection.rect_to_window(self.area) != self.on_screen
            || match self.since {
                Some(since) => since.elapsed() >= self.duration,
                None => self.registered.elapsed() >= PIXELS_DUE,
            }
    }

    fn opacity(&self) -> f32 {
        self.since.map_or(0., |since| {
            motion::ease(since.elapsed().as_secs_f32() / self.duration.as_secs_f32())
        })
    }
}

impl TileLayer {
    /// Paints `frame` into the region of `projection`: the background
    /// first, then the parts of each tile in order. Tiles new to this
    /// frame are uploaded; uploads of tiles no longer in the frame are
    /// released.
    ///
    /// Returns the time the uploads took, or `None` if no tile was new.
    pub fn paint(
        &mut self,
        frame: &Frame,
        projection: &Projection,
        window: &mut Window,
    ) -> Option<Duration> {
        let region = projection.region();
        if let Some(background) = frame.background {
            window.paint_quad(fill(region, color(background)));
        }
        let scale = projection.scale_factor() as f32;
        let mut shown = HashMap::with_capacity(frame.tiles.len());
        let mut uploading = None;
        let mut ended = Vec::new();
        self.arrivals.retain_mut(|arrival| {
            let over = arrival.is_over(projection);
            if over {
                ended.append(&mut arrival.before);
            }
            arrival.after.clear();
            !over
        });
        for tile in &frame.tiles {
            let kept = self.uploads.remove(&tile.id);
            // GPUI uploads an image the first time it is painted.
            let started = kept.is_none().then(Instant::now);
            let image = kept.unwrap_or_else(|| Arc::new(upload(tile)));
            let bounds = |area: &Rect| device_bounds(area, region.origin, scale);
            let whole = bounds(&tile.destination);
            for part in &tile.parts {
                let piece = Piece {
                    part: bounds(part),
                    whole,
                    image: image.clone(),
                };
                self.paint_piece(tile.id, piece, window);
            }
            if let Some(started) = started {
                *uploading.get_or_insert(Duration::ZERO) += started.elapsed();
            }
            shown.insert(tile.id, image);
        }
        let mut released: Vec<Arc<RenderImage>> = std::mem::replace(&mut self.uploads, shown)
            .into_values()
            .chain(ended.into_iter().map(|piece| piece.image))
            .collect();
        // An image a fade still shows stays; the same one is released once.
        released.retain(|image| !self.holds(image));
        released.sort_by_key(Arc::as_ptr);
        released.dedup_by(|a, b| Arc::ptr_eq(a, b));
        for gone in released {
            let _ = window.drop_image(gone);
        }
        self.shown.clone_from(frame);
        uploading
    }

    /// Fades in what changes within `area` of the page, over `duration`, as
    /// its new pixels arrive. Call it before the change is painted.
    pub fn fade_in(&mut self, area: Rect, projection: &Projection, duration: Duration) {
        if duration.is_zero() {
            return;
        }
        let on_screen = projection.rect_to_window(area);
        let region = projection.region();
        let scale = projection.scale_factor() as f32;
        let mut before = Vec::new();
        let mut tiles = Vec::new();
        for tile in &self.shown.tiles {
            let Some(image) = self.uploads.get(&tile.id) else {
                continue;
            };
            tiles.push(tile.id);
            let whole = device_bounds(&tile.destination, region.origin, scale);
            before.extend(tile.parts.iter().filter_map(|part| {
                let piece = Piece {
                    part: device_bounds(part, region.origin, scale),
                    whole,
                    image: image.clone(),
                };
                piece.within(on_screen)
            }));
        }
        self.next_arrival += 1;
        self.arrivals.push(Arrival {
            id: self.next_arrival,
            area,
            on_screen,
            before,
            tiles,
            registered: Instant::now(),
            duration,
            since: None,
            after: Vec::new(),
        });
    }

    /// The running fades: each one's id and the opacity its new pixels have
    /// now.
    pub fn fades(&self) -> Vec<(u64, f32)> {
        self.arrivals
            .iter()
            .map(|arrival| (arrival.id, arrival.opacity()))
            .collect()
    }

    /// Paints the new pixels of the fade `id`, at the window's current
    /// opacity.
    pub fn paint_fade(&self, id: u64, window: &mut Window) {
        let arrival = self.arrivals.iter().find(|arrival| arrival.id == id);
        for piece in arrival.iter().flat_map(|arrival| &arrival.after) {
            piece.paint(window);
        }
    }

    /// Paints a new tile's part: outside the fading areas as it is; inside
    /// one, the pixels from before, keeping the new ones for its fade. Where
    /// areas overlap the newest has the say.
    fn paint_piece(&mut self, tile: TileId, piece: Piece, window: &mut Window) {
        let mut open = vec![piece.part];
        for arrival in self.arrivals.iter_mut().rev() {
            let area = arrival.on_screen;
            let mut outside = Vec::new();
            for part in open {
                let inside = part.intersect(&area);
                if inside.size.width <= px(0.) || inside.size.height <= px(0.) {
                    outside.push(part);
                    continue;
                }
                if !arrival.tiles.contains(&tile) {
                    arrival.since.get_or_insert_with(Instant::now);
                }
                for old in arrival.before.iter().filter_map(|old| old.within(inside)) {
                    old.paint(window);
                }
                arrival.after.extend(piece.within(inside));
                outside.extend(around(part, inside));
            }
            open = outside;
        }
        for part in open {
            if let Some(piece) = piece.within(part) {
                piece.paint(window);
            }
        }
    }

    fn holds(&self, image: &Arc<RenderImage>) -> bool {
        self.uploads
            .values()
            .chain(
                self.arrivals
                    .iter()
                    .flat_map(|arrival| arrival.before.iter().map(|piece| &piece.image)),
            )
            .any(|held| Arc::ptr_eq(held, image))
    }

    /// The colors the last paint showed in a square of `cells` × `cells`
    /// device pixels centered on the window position `center`, top row
    /// first, for the eyedropper's loupe. Pixels where the page shows
    /// through (no tile, or a page without a background) read as `canvas`
    /// under them, so every color is opaque.
    pub fn pixels_around(
        &self,
        center: ScreenPoint<Pixels>,
        projection: &Projection,
        cells: usize,
        canvas: Color,
    ) -> Vec<Color> {
        let scale = projection.scale_factor();
        let local = center - projection.region().origin;
        let middle = (cells / 2) as f64;
        let left = (f64::from(local.x) * scale).floor() - middle;
        let top = (f64::from(local.y) * scale).floor() - middle;
        let under = self.shown.background.map_or(canvas, |background| {
            over_opaque(&premultiplied(background), canvas)
        });
        (0..cells * cells)
            .map(|index| {
                let x = left + (index % cells) as f64 + 0.5;
                let y = top + (index / cells) as f64 + 0.5;
                self.pixel_at(x, y)
                    .map_or(under, |pixel| over_opaque(&pixel, under))
            })
            .collect()
    }

    /// The premultiplied pixel of the topmost tile at device position
    /// `(x, y)`, relative to the region.
    fn pixel_at(&self, x: f64, y: f64) -> Option<[u8; 4]> {
        let holds = |area: &Rect| x >= area.x0 && x < area.x1 && y >= area.y0 && y < area.y1;
        let tile = self
            .shown
            .tiles
            .iter()
            .rev()
            .find(|tile| tile.parts.iter().any(holds))?;
        let (area, image) = (&tile.destination, &tile.image);
        let column = ((x - area.x0) / area.width() * f64::from(image.width())) as u32;
        let row = ((y - area.y0) / area.height() * f64::from(image.height())) as u32;
        image.premultiplied_rgba_at(column, row)
    }

    /// How many tiles are uploaded right now.
    pub fn len(&self) -> usize {
        self.uploads.len()
    }
}

/// Where `area`, in device pixels from `origin`, lies in the window.
fn device_bounds(area: &Rect, origin: ScreenPoint<Pixels>, scale: f32) -> Bounds<Pixels> {
    Bounds::new(
        origin + point(px(area.x0 as f32 / scale), px(area.y0 as f32 / scale)),
        size(
            px(area.width() as f32 / scale),
            px(area.height() as f32 / scale),
        ),
    )
}

/// What of `part` lies outside `hole`, which is inside it, as up to four
/// rectangles.
fn around(part: Bounds<Pixels>, hole: Bounds<Pixels>) -> impl Iterator<Item = Bounds<Pixels>> {
    let (top, bottom) = (hole.origin.y, hole.origin.y + hole.size.height);
    let (left, right) = (hole.origin.x, hole.origin.x + hole.size.width);
    let end = point(
        part.origin.x + part.size.width,
        part.origin.y + part.size.height,
    );
    [
        Bounds::from_corners(part.origin, point(end.x, top)),
        Bounds::from_corners(point(part.origin.x, bottom), end),
        Bounds::from_corners(point(part.origin.x, top), point(left, bottom)),
        Bounds::from_corners(point(right, top), point(end.x, bottom)),
    ]
    .into_iter()
    .filter(|rest| rest.size.width > px(0.) && rest.size.height > px(0.))
}

/// The tile's pixels as a GPU image. This runs for every new tile on the
/// UI thread, so it does no pixel work: the renderer hands the pixels over
/// as GPUI's sprite shader blends them (straight-alpha BGRA), converted and
/// usually already copied on its drawing threads.
fn upload(tile: &Tile) -> RenderImage {
    let image = &tile.image;
    let buffer = ImageBuffer::from_raw(image.width(), image.height(), image.to_bgra_vec())
        .unwrap_or_else(|| ImageBuffer::new(0, 0));
    RenderImage::new(vec![ImageFrame::new(buffer)])
}

/// `color` (straight alpha) premultiplied.
pub fn premultiplied(color: Color) -> [u8; 4] {
    let alpha = u16::from(color.a);
    let multiply = |channel: u8| ((u16::from(channel) * alpha + 127) / 255) as u8;
    [
        multiply(color.r),
        multiply(color.g),
        multiply(color.b),
        color.a,
    ]
}

/// A premultiplied pixel over an opaque color.
pub fn over_opaque(pixel: &[u8; 4], under: Color) -> Color {
    let rest = 255 - u16::from(pixel[3]);
    let mix = |channel: u8, below: u8| {
        (u16::from(channel) + (u16::from(below) * rest + 127) / 255).min(255) as u8
    };
    Color::rgb(
        mix(pixel[0], under.r),
        mix(pixel[1], under.g),
        mix(pixel[2], under.b),
    )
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
