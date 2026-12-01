//! The eyedropper: a loupe follows the pointer with the pixels under it
//! magnified and the color's hex; a click picks the color the canvas shows
//! there (`canvas.color_at`, over the theme's canvas color where the page
//! has no background) and either fills your selection with it or hands it
//! to whoever asked (the color picker). Esc cancels.

use gpui::{App, CursorStyle};
use misketch_core::Color;
use misketch_core::geometry::Rect;
use misketch_editor::Targets;
use misketch_editor::commands::{CanvasColorAt, FillSet};

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::{Loupe, Overlay};
use crate::theme::{Theme, metrics};

/// Receives the picked color, or `None` when picking was cancelled.
pub type ColorCallback = Box<dyn FnOnce(Option<Color>, &mut App)>;

/// Where a picked color goes.
enum Destination {
    /// The first fill of each selected layer.
    SelectionFill,
    /// A callback (the color picker).
    Callback(ColorCallback),
}

/// The eyedropper. See the module documentation.
pub struct Eyedropper {
    destination: Option<Destination>,
    loupe: Option<Loupe>,
}

impl Eyedropper {
    /// An eyedropper that fills your selection's first fill with the color.
    pub fn for_selection() -> Self {
        Self::to(Destination::SelectionFill)
    }

    /// An eyedropper that hands the color to `picked`.
    pub fn for_callback(picked: ColorCallback) -> Self {
        Self::to(Destination::Callback(picked))
    }

    fn to(destination: Destination) -> Self {
        Self {
            destination: Some(destination),
            loupe: None,
        }
    }

    /// Whether a color was picked or picking was cancelled: the canvas then
    /// puts the eyedropper away.
    pub fn is_done(&self) -> bool {
        self.destination.is_none()
    }
}

impl Tool for Eyedropper {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let Some(destination) = self.destination.take() else {
            return;
        };
        let canvas = canvas_color(cx.app());
        let picked = cx
            .run(CanvasColorAt {
                x: pointer.page.x,
                y: pointer.page.y,
            })
            .map(|color| over(color, canvas));
        match destination {
            Destination::SelectionFill => {
                if let Some(color) = picked {
                    fill_selection(color, cx);
                }
            }
            Destination::Callback(callback) => callback(picked, cx.app()),
        }
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        self.loupe = Some(sample(pointer, cx));
    }

    fn release(&mut self, _pointer: &Pointer, _cx: &mut ToolContext) {}

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        match self.destination.take() {
            Some(Destination::Callback(callback)) => {
                callback(None, cx.app());
                true
            }
            Some(Destination::SelectionFill) => true,
            None => false,
        }
    }

    fn is_busy(&self) -> bool {
        false
    }

    fn cursor(&self, _view: &ToolView) -> CursorStyle {
        CursorStyle::Crosshair
    }

    fn overlay(&self, overlay: &mut Overlay, view: &ToolView) {
        if view.pointer.is_some() {
            overlay.loupe.clone_from(&self.loupe);
        }
    }
}

/// The pixels around the pointer, one per screen pixel at your zoom, the
/// center one being the pixel `canvas.color_at` reads.
fn sample(pointer: &Pointer, cx: &ToolContext) -> Loupe {
    let zoom = cx.projection().zoom();
    let cells = metrics::LOUPE_CELLS;
    let reach = (cells / 2) as f64 / zoom;
    let side = cells as f64 / zoom;
    let origin = pointer.page - misketch_core::geometry::Vec2::new(reach, reach);
    let area = Rect::new(origin.x, origin.y, origin.x + side, origin.y + side);
    let image = cx.render_area(area);
    let canvas = canvas_color(cx.app_ref());
    let width = image.width() as usize;
    let pixels = image.premultiplied_rgba();
    let pixels = (0..cells * cells)
        .map(|index| {
            let (column, row) = (index % cells, index / cells);
            let at = (row * width + column) * 4;
            pixels
                .get(at..at + 4)
                .map_or(canvas, |pixel| premultiplied_over(pixel, canvas))
        })
        .collect();
    Loupe {
        at: pointer.page,
        pixels,
    }
}

/// Sets the first fill of each selected layer to `color` (adding one to
/// layers without fills), as one history entry.
fn fill_selection(color: Color, cx: &mut ToolContext) {
    let selection = cx.selection();
    cx.begin_gesture();
    for layer in selection {
        let Some(node) = cx.document().node(layer) else {
            continue;
        };
        let mut fills: Vec<_> = node.fills.iter().cloned().map(Into::into).collect();
        match fills.first_mut() {
            Some(first) => *first = color.into(),
            None => fills.push(color.into()),
        }
        cx.run(FillSet {
            layers: Targets::layers([layer]),
            fills,
        });
    }
    cx.end_gesture();
}

/// The theme's canvas color, where the page shows nothing.
fn canvas_color(cx: &App) -> Color {
    let rgba = gpui::Rgba::from(Theme::of(cx).colors().canvas);
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::rgb(channel(rgba.r), channel(rgba.g), channel(rgba.b))
}

/// `color` (straight alpha) over the opaque `canvas`.
fn over(color: Color, canvas: Color) -> Color {
    let alpha = u16::from(color.a);
    let premultiply = |channel: u8| ((u16::from(channel) * alpha + 127) / 255) as u8;
    premultiplied_over(
        &[
            premultiply(color.r),
            premultiply(color.g),
            premultiply(color.b),
            color.a,
        ],
        canvas,
    )
}

/// A premultiplied RGBA pixel over the opaque `canvas`.
fn premultiplied_over(pixel: &[u8], canvas: Color) -> Color {
    let rest = 255 - u16::from(pixel[3]);
    let mix = |channel: u8, under: u8| {
        (u16::from(channel) + (u16::from(under) * rest + 127) / 255).min(255) as u8
    };
    Color::rgb(
        mix(pixel[0], canvas.r),
        mix(pixel[1], canvas.g),
        mix(pixel[2], canvas.b),
    )
}
