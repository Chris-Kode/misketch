//! Export files: raster encoders, vector output, and file names.

use misketch_core::{Document, ExportConstraint, ExportFormat, ExportSetting, NodeId};

use crate::Image;

/// JPEG quality, 1–100. High enough that exported designs show no blocking.
const JPEG_QUALITY: u8 = 92;

/// Encodes an image as PNG, JPG or WebP (lossless). JPG has no
/// transparency, so the image is placed on white first, as Figma does.
/// Vector formats fall back to PNG. An empty image is encoded as one
/// transparent (or white) pixel.
pub(crate) fn encode_raster(image: &Image, format: ExportFormat) -> Vec<u8> {
    let (width, height, rgba) = if image.is_empty() {
        (1, 1, vec![0; 4])
    } else {
        (image.width(), image.height(), image.to_rgba())
    };
    let mut bytes = Vec::new();
    let result = match format {
        ExportFormat::Jpg => {
            let rgb: Vec<u8> = image_on_white(image, width, height);
            let encoder =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY);
            image::ImageEncoder::write_image(
                encoder,
                &rgb,
                width,
                height,
                image::ExtendedColorType::Rgb8,
            )
        }
        ExportFormat::Webp => {
            let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut bytes);
            image::ImageEncoder::write_image(
                encoder,
                &rgba,
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )
        }
        ExportFormat::Png | ExportFormat::Svg | ExportFormat::Pdf => {
            let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
            image::ImageEncoder::write_image(
                encoder,
                &rgba,
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )
        }
    };
    // Encoding to memory fails only on dimensions the renderer never makes.
    debug_assert!(result.is_ok(), "encoding failed: {result:?}");
    bytes
}

fn image_on_white(image: &Image, width: u32, height: u32) -> Vec<u8> {
    if image.is_empty() {
        return vec![255; (width * height * 3) as usize];
    }
    image
        .premultiplied_rgba()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| {
            let uncovered = 255 - u16::from(pixel[3]);
            [0, 1, 2].map(|channel| (u16::from(pixel[channel]) + uncovered).min(255) as u8)
        })
        .collect()
}

/// The scale at which `setting` exports a node whose export bounds measure
/// `width × height` page pixels.
pub(crate) fn export_scale(setting: &ExportSetting, width: f64, height: f64) -> f64 {
    let scale = match setting.constraint {
        ExportConstraint::Scale(scale) => scale,
        ExportConstraint::Width(target) if width > 0.0 => target / width,
        ExportConstraint::Height(target) if height > 0.0 => target / height,
        ExportConstraint::Width(_) | ExportConstraint::Height(_) => 1.0,
    };
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// The file name for exporting `node` with `setting`: the layer name, the
/// setting's suffix and the format's extension, such as `Card@2x.png`.
///
/// Characters that are not allowed in file names on any major system are
/// replaced by `_`, and an empty name becomes the layer kind (`Frame.png`).
pub fn export_file_name(document: &Document, node: NodeId, setting: &ExportSetting) -> String {
    let layer = document.node(node);
    let name = layer.map(|layer| layer.name.as_str()).unwrap_or_default();
    let extension = match setting.format {
        ExportFormat::Png => "png",
        ExportFormat::Jpg => "jpg",
        ExportFormat::Webp => "webp",
        ExportFormat::Svg => "svg",
        ExportFormat::Pdf => "pdf",
    };
    let sanitize = |text: &str| -> String {
        text.chars()
            .map(|character| match character {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                character if character.is_control() => '_',
                character => character,
            })
            .collect()
    };
    let mut stem = sanitize(name.trim()).trim_matches(['.', ' ']).to_owned();
    if stem.is_empty() {
        stem = layer
            .map_or("Export", |layer| layer.kind.label())
            .to_owned();
    }
    // Leave room for the suffix and extension under common 255-byte limits.
    while stem.len() > 200 {
        stem.pop();
    }
    format!("{stem}{}.{extension}", sanitize(&setting.suffix))
}
