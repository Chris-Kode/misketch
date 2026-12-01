//! Rulers, ruler guides and layout grids (FEATURES.md §2), each shown when
//! the matching view option of your actor is on.
//!
//! Rulers run along the top and left edges of the canvas region with ticks
//! at round page distances and your selection's extent marked. Guides are
//! the page's own (`node.guides`), drawn across the region; they are dragged
//! out of a ruler, moved, and dragged back onto it to remove (see
//! [`crate::canvas::tools::GuideTool`]). Layout grids are drawn over the
//! frames that define them.

use gpui::{
    App, Bounds, Hsla, Pixels, Point as ScreenPoint, SharedString, Window, fill, point, px, size,
};
use misketch_core::geometry::{Point, Rect};
use misketch_core::{Document, GuideAxis, LayoutGrid, NodeId};

use super::overlay::Painter;
use super::tiles::color;
use super::viewport::Projection;
use crate::theme::{Theme, metrics};

/// The rulers' thickness. DESIGN.md sets none; this is the control height,
/// which fits a mono label with room for ticks.
pub const RULER: Pixels = metrics::CONTROL_HEIGHT;
/// Ticks are at least this far apart on screen.
const TICK_SPACING: f64 = 48.;
/// How close, in screen pixels, the pointer must be to grab a guide.
const GUIDE_REACH: f32 = 4.;

/// A guide on the page: its axis and index in the page's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuideRef {
    /// The axis it runs along.
    pub axis: GuideAxis,
    /// Its index in the page's guides.
    pub index: usize,
}

/// The ruler under a window position, by the axis of guides it makes: the
/// top ruler makes horizontal guides (`y`), the left one vertical (`x`).
pub fn ruler_at(projection: &Projection, position: ScreenPoint<Pixels>) -> Option<GuideAxis> {
    let region = projection.region();
    if !region.contains(&position) {
        return None;
    }
    let local = position - region.origin;
    if local.y < RULER {
        Some(GuideAxis::Y)
    } else if local.x < RULER {
        Some(GuideAxis::X)
    } else {
        None
    }
}

/// The page guide under a window position, if any.
pub fn guide_at(
    document: &Document,
    projection: &Projection,
    position: ScreenPoint<Pixels>,
) -> Option<GuideRef> {
    let page = document.node(projection.page())?;
    let at = projection.to_page(position);
    let reach = projection.page_length(px(GUIDE_REACH));
    page.guides
        .iter()
        .enumerate()
        .find(|(_, guide)| {
            let along = match guide.axis {
                GuideAxis::X => at.x,
                GuideAxis::Y => at.y,
            };
            (along - guide.position).abs() <= reach
        })
        .map(|(index, guide)| GuideRef {
            axis: guide.axis,
            index,
        })
}

/// Paints the page's guides across the region, and `dragged` (a guide being
/// placed) on top.
pub fn paint_guides(
    document: &Document,
    projection: &Projection,
    dragged: Option<(GuideAxis, f64)>,
    window: &mut Window,
    cx: &App,
) {
    let danger = Theme::of(cx).colors().danger;
    let guides = document
        .node(projection.page())
        .map(|page| page.guides.clone())
        .unwrap_or_default();
    let all = guides
        .iter()
        .map(|guide| (guide.axis, guide.position))
        .chain(dragged);
    for (axis, position) in all {
        paint_line(projection, axis, position, danger, window);
    }
}

fn paint_line(
    projection: &Projection,
    axis: GuideAxis,
    position: f64,
    color: Hsla,
    window: &mut Window,
) {
    let region = projection.region();
    let bounds = match axis {
        GuideAxis::X => {
            let x = projection.to_window(Point::new(position, 0.0)).x;
            Bounds::new(
                point(x, region.origin.y),
                size(metrics::HAIRLINE, region.size.height),
            )
        }
        GuideAxis::Y => {
            let y = projection.to_window(Point::new(0.0, position)).y;
            Bounds::new(
                point(region.origin.x, y),
                size(region.size.width, metrics::HAIRLINE),
            )
        }
    };
    window.paint_quad(fill(bounds, color));
}

/// Paints the rulers along the top and left edges, with `marked` (your
/// selection's bounds) shaded on both.
pub fn paint_rulers(
    projection: &Projection,
    marked: Option<Rect>,
    window: &mut Window,
    cx: &mut App,
) {
    let colors = *Theme::of(cx).colors();
    let region = projection.region();
    let top = Bounds::new(region.origin, size(region.size.width, RULER));
    let left = Bounds::new(region.origin, size(RULER, region.size.height));
    for bar in [top, left] {
        window.paint_quad(fill(bar, colors.surface));
    }
    if let Some(marked) = marked {
        let window_rect = projection.rect_to_window(marked);
        window.paint_quad(fill(
            Bounds::new(
                point(window_rect.origin.x, region.origin.y),
                size(window_rect.size.width, RULER),
            ),
            colors.accent_wash,
        ));
        window.paint_quad(fill(
            Bounds::new(
                point(region.origin.x, window_rect.origin.y),
                size(RULER, window_rect.size.height),
            ),
            colors.accent_wash,
        ));
    }
    let step = tick_step(projection.zoom());
    let visible = projection.visible_page();
    let painter = Painter::new(projection, cx);
    let mut x = (visible.x0 / step).ceil() * step;
    while x <= visible.x1 {
        let at = projection.to_window(Point::new(x, 0.0)).x;
        if at > region.origin.x + RULER {
            window.paint_quad(fill(
                Bounds::new(
                    point(at, region.origin.y + RULER - metrics::SPACE_2),
                    size(metrics::HAIRLINE, metrics::SPACE_2),
                ),
                colors.rule_strong,
            ));
            painter.ruler_label(
                &label(x),
                point(at + metrics::SPACE_1, region.origin.y + metrics::SPACE_1),
                window,
                cx,
            );
        }
        x += step;
    }
    let mut y = (visible.y0 / step).ceil() * step;
    while y <= visible.y1 {
        let at = projection.to_window(Point::new(0.0, y)).y;
        if at > region.origin.y + RULER {
            window.paint_quad(fill(
                Bounds::new(
                    point(region.origin.x + RULER - metrics::SPACE_2, at),
                    size(metrics::SPACE_2, metrics::HAIRLINE),
                ),
                colors.rule_strong,
            ));
            painter.ruler_label(
                &label(y),
                point(
                    region.origin.x + metrics::SPACE_1 / 2.,
                    at + metrics::SPACE_1 / 2.,
                ),
                window,
                cx,
            );
        }
        y += step;
    }
    // Hairlines between the rulers and the canvas.
    window.paint_quad(fill(
        Bounds::new(
            point(region.origin.x, region.origin.y + RULER),
            size(region.size.width, metrics::HAIRLINE),
        ),
        colors.rule,
    ));
    window.paint_quad(fill(
        Bounds::new(
            point(region.origin.x + RULER, region.origin.y),
            size(metrics::HAIRLINE, region.size.height),
        ),
        colors.rule,
    ));
    window.paint_quad(fill(
        Bounds::new(region.origin, size(RULER, RULER)),
        colors.surface,
    ));
}

/// The page distance between ticks: 1, 2 or 5 times a power of ten, the
/// smallest that keeps ticks [`TICK_SPACING`] apart on screen.
fn tick_step(zoom: f64) -> f64 {
    let minimum = TICK_SPACING / zoom;
    let power = 10f64.powf(minimum.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * power)
        .find(|step| *step >= minimum)
        .unwrap_or(power * 10.0)
}

fn label(value: f64) -> SharedString {
    super::tools::number(value).into()
}

/// Paints the layout grids of `frames` (axis-aligned ones), clipped to each
/// frame.
pub fn paint_layout_grids(
    document: &Document,
    projection: &Projection,
    frames: &[NodeId],
    window: &mut Window,
) {
    let visible = projection.visible_page();
    for frame in frames {
        let Some(node) = document.node(*frame) else {
            continue;
        };
        if node.layout_grids.is_empty() || !node.visible {
            continue;
        }
        let transform = document.world_transform(*frame);
        let [_, b, c, _, _, _] = transform.as_coeffs();
        if b.abs() > 1e-9 || c.abs() > 1e-9 {
            continue;
        }
        let bounds = document.world_bounds(*frame);
        if bounds.intersect(visible).is_zero_area() {
            continue;
        }
        let clip = projection.rect_to_window(bounds);
        window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
            for grid in &node.layout_grids {
                paint_grid(projection, bounds, grid, window);
            }
        });
    }
}

fn paint_grid(projection: &Projection, frame: Rect, grid: &LayoutGrid, window: &mut Window) {
    match grid {
        LayoutGrid::Grid {
            size: cell,
            color: line,
        } => {
            if *cell * projection.zoom() < f64::from(metrics::SPACE_1) {
                return;
            }
            let line = color(*line);
            let mut x = frame.x0 + cell;
            while x < frame.x1 {
                paint_line_within(
                    projection,
                    Rect::new(x, frame.y0, x, frame.y1),
                    line,
                    window,
                );
                x += cell;
            }
            let mut y = frame.y0 + cell;
            while y < frame.y1 {
                paint_line_within(
                    projection,
                    Rect::new(frame.x0, y, frame.x1, y),
                    line,
                    window,
                );
                y += cell;
            }
        }
        LayoutGrid::Columns {
            count,
            gutter,
            margin,
            color: band,
        } => {
            for (start, end) in bands(frame.x0, frame.x1, *count, *gutter, *margin) {
                window.paint_quad(fill(
                    projection.rect_to_window(Rect::new(start, frame.y0, end, frame.y1)),
                    color(*band),
                ));
            }
        }
        LayoutGrid::Rows {
            count,
            gutter,
            margin,
            color: band,
        } => {
            for (start, end) in bands(frame.y0, frame.y1, *count, *gutter, *margin) {
                window.paint_quad(fill(
                    projection.rect_to_window(Rect::new(frame.x0, start, frame.x1, end)),
                    color(*band),
                ));
            }
        }
    }
}

/// A one-pixel line along a degenerate page rectangle.
fn paint_line_within(projection: &Projection, line: Rect, color: Hsla, window: &mut Window) {
    let mut bounds = projection.rect_to_window(line);
    if bounds.size.width < metrics::HAIRLINE {
        bounds.size.width = metrics::HAIRLINE;
    }
    if bounds.size.height < metrics::HAIRLINE {
        bounds.size.height = metrics::HAIRLINE;
    }
    window.paint_quad(fill(bounds, color));
}

/// `count` equal bands between `low` and `high`, inset by `margin` and
/// separated by `gutter`.
fn bands(low: f64, high: f64, count: u32, gutter: f64, margin: f64) -> Vec<(f64, f64)> {
    if count == 0 {
        return Vec::new();
    }
    let count_f = f64::from(count);
    let width = ((high - low) - 2.0 * margin - gutter * (count_f - 1.0)) / count_f;
    if width <= 0.0 {
        return Vec::new();
    }
    (0..count)
        .map(|index| {
            let start = low + margin + f64::from(index) * (width + gutter);
            (start, start + width)
        })
        .collect()
}
