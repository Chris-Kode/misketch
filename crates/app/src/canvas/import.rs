//! Images and SVG arriving on the canvas: files dropped from the Finder and
//! images or SVG text pasted from the clipboard are placed at the pointer,
//! inside the frame there. Images go into the project's assets
//! (`image.import`); SVG becomes editable layers (`import.svg`).

use std::path::PathBuf;

use gpui::{App, ClipboardEntry, ClipboardItem, Entity, ImageFormat};
use misketch_core::NodeId;
use misketch_core::geometry::{Point, Vec2};
use misketch_editor::commands::{ImageImport, ImportSvg};

use super::picking::Picker;
use crate::session::Session;

/// Space between several files dropped at once, in page pixels.
const CASCADE: f64 = 24.;

/// Something the canvas can place.
enum Incoming {
    /// An image file on disk.
    ImageFile(PathBuf),
    /// SVG text.
    Svg(String),
}

/// Places dropped files at `at` (page coordinates, or the center of your
/// view when `None`), cascading several. Files that are neither images nor
/// SVG are skipped. Returns whether anything was placed.
pub fn drop_files(
    session: &Entity<Session>,
    paths: &[PathBuf],
    at: Option<Point>,
    cx: &mut App,
) -> bool {
    let incoming = paths.iter().filter_map(|path| {
        let extension = path.extension()?.to_string_lossy().to_lowercase();
        match extension.as_str() {
            "svg" => std::fs::read_to_string(path).ok().map(Incoming::Svg),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => {
                Some(Incoming::ImageFile(path.clone()))
            }
            _ => None,
        }
    });
    let mut placed = false;
    for (index, item) in incoming.enumerate() {
        let offset = Vec2::new(CASCADE, CASCADE) * index as f64;
        placed |= place(session, item, at.map(|at| at + offset), cx);
    }
    placed
}

/// Places a clipboard image or SVG text at `at` (as in [`drop_files`]).
/// Returns `false` when the clipboard holds neither, so the editor's own
/// paste (layers) can run.
pub fn paste(
    session: &Entity<Session>,
    item: &ClipboardItem,
    at: Option<Point>,
    cx: &mut App,
) -> bool {
    for entry in item.entries() {
        match entry {
            ClipboardEntry::Image(image) if image.format == ImageFormat::Svg => {
                let Ok(svg) = String::from_utf8(image.bytes.clone()) else {
                    continue;
                };
                return place(session, Incoming::Svg(svg), at, cx);
            }
            ClipboardEntry::Image(image) => {
                let Some(file) = temporary_file(&image.bytes, extension(image.format)) else {
                    continue;
                };
                let placed = place(session, Incoming::ImageFile(file.clone()), at, cx);
                let _ = std::fs::remove_file(file);
                return placed;
            }
            ClipboardEntry::String(text) if looks_like_svg(text.text()) => {
                return place(session, Incoming::Svg(text.text().clone()), at, cx);
            }
            ClipboardEntry::ExternalPaths(paths) => {
                return drop_files(session, paths.paths(), at, cx);
            }
            ClipboardEntry::String(_) => {}
        }
    }
    false
}

fn place(session: &Entity<Session>, item: Incoming, at: Option<Point>, cx: &mut App) -> bool {
    // Whole pixels, as everything placed by hand.
    let at = at.map(|at| Point::new(at.x.round(), at.y.round()));
    let parent = at.and_then(|at| frame_at(session, at, cx));
    let local = at.map(|at| {
        let document = session.read(cx).editor().document();
        parent.map_or(at, |parent| document.page_to_local(parent, at))
    });
    session.update(cx, |session, cx| match item {
        Incoming::Svg(svg) => session
            .run(
                ImportSvg {
                    svg,
                    parent,
                    x: local.map(|point| point.x),
                    y: local.map(|point| point.y),
                },
                cx,
            )
            .is_ok(),
        Incoming::ImageFile(path) => {
            let Ok(asset) = session.insert_asset(&path) else {
                return false;
            };
            session
                .run(
                    ImageImport {
                        asset: Some(asset),
                        data: None,
                        parent,
                        x: at.map(|point| point.x),
                        y: at.map(|point| point.y),
                        max_width: None,
                    },
                    cx,
                )
                .is_ok()
        }
    })
}

/// The frame under a page point, if any.
fn frame_at(session: &Entity<Session>, at: Point, cx: &App) -> Option<NodeId> {
    let editor = session.read(cx).editor();
    let page = editor.actor(editor.you())?.page;
    let target = Picker::new(editor.document(), page, &[], 0.0).drop_target(at, &[]);
    (target != page).then_some(target)
}

fn looks_like_svg(text: &str) -> bool {
    let start = text.trim_start();
    (start.starts_with("<svg") || start.starts_with("<?xml")) && start.contains("<svg")
}

fn extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Bmp => "bmp",
        _ => "png",
    }
}

/// Writes pasted bytes to a file the asset store can copy from.
fn temporary_file(bytes: &[u8], extension: &str) -> Option<PathBuf> {
    let path: PathBuf =
        std::env::temp_dir().join(format!("misketch-paste-{}.{extension}", std::process::id()));
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}
