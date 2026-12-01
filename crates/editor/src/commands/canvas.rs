//! Seeing the canvas: screenshots rendered by the same code that draws the
//! person's canvas, and what lies under a point.

use base64::Engine;
use kurbo::{Point, Rect};
use misketch_core::{Color, HitPart, NodeId, NodeKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, describe};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<CanvasScreenshot>();
    registry.add::<LayerAtPoint>();
    registry.add::<CanvasColorAt>();
}

/// A rendered image of the canvas.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Screenshot {
    /// The PNG file, base64-encoded.
    pub png_base64: String,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The page area shown, `[x, y, width, height]` in page coordinates.
    pub area: [f64; 4],
    /// Image pixels per page pixel.
    pub scale: f64,
}

/// Renders part of the canvas.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct CanvasScreenshot {
    /// Render this layer alone, on a transparent background. Omit to render
    /// an area of the current page.
    pub layer: Option<NodeId>,
    /// The page area to render, `[x, y, width, height]` in page
    /// coordinates. Defaults to what your view shows.
    pub area: Option<[f64; 4]>,
    /// The longest side of the image in pixels; the image is scaled down to
    /// fit. Defaults to 1024.
    pub max_size: Option<u32>,
}

impl Command for CanvasScreenshot {
    type Output = Screenshot;
    const ID: &'static str = "canvas.screenshot";
    const LABEL: &'static str = "Take screenshot";
    const DESCRIPTION: &'static str = "Renders a layer, an area of the current page, or your current view to a PNG exactly as the canvas draws it, to check your work visually. Returns the PNG as base64 with its size, area and scale.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Screenshot, CommandError> {
        let document = context.document();
        let page = context.actor().page;
        let area = match (self.layer, self.area) {
            (Some(layer), _) => document.render_bounds(layer).ok_or_else(|| {
                CommandError::failed(format!(
                    "Layer {layer} draws nothing (it is missing, hidden or empty). Pick a visible layer."
                ))
            })?,
            (None, Some([x, y, width, height])) => Rect::new(x, y, x + width, y + height),
            (None, None) => context.actor().viewport.visible_rect(),
        };
        if area.width() <= 0.0 || area.height() <= 0.0 {
            return Err(CommandError::failed(
                "The area to render is empty. Give a width and height above 0.",
            ));
        }
        let max_size = f64::from(self.max_size.unwrap_or(1024).clamp(16, 4096));
        let scale = (max_size / area.width().max(area.height())).min(4.0);
        let renderer = context.renderer();
        let image = match self.layer {
            Some(layer) => renderer.render_node(document, layer, scale),
            None => renderer.render_area(document, page, area, scale),
        };
        let screenshot = Screenshot {
            png_base64: base64::engine::general_purpose::STANDARD.encode(image.to_png()),
            width: image.width(),
            height: image.height(),
            area: [area.x0, area.y0, area.width(), area.height()],
            scale,
        };
        context.note_read(self.layer);
        Ok(screenshot)
    }
}

/// Lists the layers under a point.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct LayerAtPoint {
    /// X in page coordinates.
    pub x: f64,
    /// Y in page coordinates.
    pub y: f64,
}

impl Command for LayerAtPoint {
    type Output = Value;
    const ID: &'static str = "layer.at_point";
    const LABEL: &'static str = "Find layers at point";
    const DESCRIPTION: &'static str = "Lists the visible layers under a point on the current page. Returns them topmost first, each with its id, kind, name and box and what was hit: fill, stroke, or only its box.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        let document = context.document();
        let page = context.actor().page;
        let tolerance = 2.0 / context.actor().viewport.zoom;
        let hits = document.hit_test(page, Point::new(self.x, self.y), tolerance);
        let layers: Vec<Value> = hits
            .iter()
            .filter(|hit| {
                document
                    .node(hit.id)
                    .is_some_and(|node| node.kind != NodeKind::Page)
            })
            .filter_map(|hit| {
                let mut brief = describe::brief(document, hit.id)?;
                let part = match hit.part {
                    HitPart::Fill => "fill",
                    HitPart::Stroke => "stroke",
                    HitPart::Box => "box",
                };
                brief.as_object_mut()?.insert("hit".into(), json!(part));
                Some(brief)
            })
            .collect();
        let read: Vec<NodeId> = hits.iter().map(|hit| hit.id).collect();
        context.note_read(read);
        Ok(Value::Array(layers))
    }
}

/// Reads the color the canvas shows at a point.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CanvasColorAt {
    /// X in page coordinates.
    pub x: f64,
    /// Y in page coordinates.
    pub y: f64,
}

impl Command for CanvasColorAt {
    type Output = Color;
    const ID: &'static str = "canvas.color_at";
    const LABEL: &'static str = "Pick color";
    const DESCRIPTION: &'static str = "Reads the color drawn at a point of the current page, as the eyedropper does: the one screen pixel under it at your zoom, rendered with everything that covers it over the page's background. Returns the color as `#RRGGBB`, or `#RRGGBBAA` where a page without a background color shows through (`#00000000` on empty canvas).";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Color, CommandError> {
        let zoom = context.actor().viewport.zoom;
        let pixel = 1.0 / zoom;
        let area = Rect::new(self.x, self.y, self.x + pixel, self.y + pixel);
        let image =
            context
                .renderer()
                .render_area(context.document(), context.actor().page, area, zoom);
        let [r, g, b, a] = image.to_rgba().first_chunk::<4>().copied().ok_or_else(|| {
            CommandError::failed("The current page could not be drawn. Open a page and try again.")
        })?;
        Ok(Color::rgba(r, g, b, a))
    }
}
