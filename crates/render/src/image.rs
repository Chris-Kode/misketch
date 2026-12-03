use std::fmt;
use std::sync::{Mutex, OnceLock};

/// A rendered raster image: 8-bit RGBA with **premultiplied** alpha, rows
/// top to bottom, no padding between rows. Colors are sRGB, as in the
/// document.
///
/// An image can be empty (zero by zero), which is what rendering something
/// that draws nothing returns.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Image {
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Whether the image has no pixels.
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// The pixels as premultiplied RGBA, `width × height × 4` bytes.
    pub fn premultiplied_rgba(&self) -> &[u8] {
        &self.pixels
    }

    /// The pixels as straight (non-premultiplied) RGBA, `width × height × 4`
    /// bytes.
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut straight = self.pixels.clone();
        for pixel in straight.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);
            if alpha != 0 && alpha != 255 {
                for channel in &mut pixel[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        straight
    }

    /// The image as a PNG file. An empty image becomes a single transparent
    /// pixel, since PNG cannot store zero pixels.
    pub fn to_png(&self) -> Vec<u8> {
        crate::export::encode_raster(self, misketch_core::ExportFormat::Png)
    }

    pub(crate) fn from_pixmap(pixmap: tiny_skia::Pixmap) -> Self {
        Self {
            width: pixmap.width(),
            height: pixmap.height(),
            pixels: pixmap.take(),
        }
    }
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Image")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// A canvas tile's pixels in the form GPUs take them: 8-bit BGRA with
/// **straight** (not premultiplied) alpha, rows top to bottom, no padding
/// between rows. Tiles are drawn premultiplied and converted on the
/// drawing thread, so a client uploads the bytes as they are.
#[derive(Default)]
pub struct TileImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    /// A copy of the pixels made on the drawing thread for a tile about to
    /// be shown, so the client's first upload does not copy (or fault in
    /// fresh memory) on its UI thread.
    spare: Mutex<Option<Vec<u8>>>,
}

impl TileImage {
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The pixels as straight-alpha BGRA, `width × height × 4` bytes.
    pub fn bgra(&self) -> &[u8] {
        &self.pixels
    }

    /// The pixels as an owned buffer, for GPU APIs that take ownership.
    /// Usually free: the first call for a tile that was about to be shown
    /// gets a copy made on the drawing thread; other calls copy.
    pub fn to_bgra_vec(&self) -> Vec<u8> {
        self.lock_spare()
            .take()
            .unwrap_or_else(|| self.pixels.clone())
    }

    /// The premultiplied RGBA color of the pixel in column `x`, row `y`, or
    /// `None` outside the image. Partly transparent colors may differ from
    /// the drawn ones by rounding.
    pub fn premultiplied_rgba_at(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        let [blue, green, red, alpha]: [u8; 4] = self.pixels.get(at..at + 4)?.try_into().ok()?;
        let multiply = |channel: u8| ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8;
        Some([multiply(red), multiply(green), multiply(blue), alpha])
    }

    /// Converts premultiplied RGBA pixels in place. Opaque and empty
    /// pixels, most of a tile, only swap channels; partly covered ones are
    /// divided by their alpha through a table.
    pub(crate) fn from_pixmap(pixmap: tiny_skia::Pixmap) -> Self {
        let (width, height) = (pixmap.width(), pixmap.height());
        let mut pixels = pixmap.take();
        let table = unpremultiply_table();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let [red, green, blue, alpha] = *pixel;
            *pixel = if alpha == u8::MAX || alpha == 0 {
                [blue, green, red, alpha]
            } else {
                let row = &table[usize::from(alpha) * 256..][..256];
                [
                    row[usize::from(blue)],
                    row[usize::from(green)],
                    row[usize::from(red)],
                    alpha,
                ]
            };
        }
        Self {
            width,
            height,
            pixels,
            spare: Mutex::default(),
        }
    }

    /// Makes the copy [`TileImage::to_bgra_vec`] hands out next.
    pub(crate) fn make_spare(&self) {
        *self.lock_spare() = Some(self.pixels.clone());
    }

    /// The bytes held for the next [`TileImage::to_bgra_vec`] (0 once it
    /// has been taken).
    pub(crate) fn spare_bytes(&self) -> usize {
        self.lock_spare().as_ref().map_or(0, Vec::len)
    }

    /// Removes the spare copy, for the caller to drop when convenient.
    pub(crate) fn take_spare(&self) -> Option<Vec<u8>> {
        self.lock_spare().take()
    }

    fn lock_spare(&self) -> std::sync::MutexGuard<'_, Option<Vec<u8>>> {
        self.spare
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl fmt::Debug for TileImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TileImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// `table[alpha * 256 + channel]` is the straight value of a premultiplied
/// `channel` at `alpha`, rounded to nearest.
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
