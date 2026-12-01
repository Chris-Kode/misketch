use std::fmt;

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
