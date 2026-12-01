//! Viewport math: which part of the page the canvas region shows, how page
//! points map to region pixels, and animated viewport moves.
//!
//! The region's top-left corner is snapped to whole device pixels so that
//! the renderer's tiles, which land on whole device pixels, and the overlays
//! drawn on top of them line up exactly at every zoom and scale factor.

use std::time::{Duration, Instant};

use gpui::{Bounds, Pixels, Point as ScreenPoint, Size as ScreenSize, point, px, size};
use misketch_core::NodeId;
use misketch_core::geometry::{Point, Rect, Size, Vec2};
use misketch_editor::Viewport as ActorViewport;
use misketch_render::Viewport as RenderViewport;

use crate::theme::motion;

/// Where the canvas looks: the page point at the region's center and the
/// zoom (screen pixels per page pixel). The same model as the editor's
/// actor viewport, so the agent and follow mode see what the person sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The page point at the center of the region.
    pub center: Point,
    /// Screen pixels per page pixel; 1.0 is 100%.
    pub zoom: f64,
}

impl View {
    /// The smallest zoom, 2%.
    pub const MIN_ZOOM: f64 = ActorViewport::MIN_ZOOM;
    /// The largest zoom, 25600%.
    pub const MAX_ZOOM: f64 = ActorViewport::MAX_ZOOM;

    /// The view an actor's viewport describes.
    pub fn of(viewport: &ActorViewport) -> Self {
        Self {
            center: viewport.center,
            zoom: viewport.zoom,
        }
    }

    /// This view zoomed to `zoom` (clamped to 2%–25600%), keeping the page
    /// point under `anchor` where it is. `anchor` is in region pixels and
    /// `region` is the region's size.
    pub fn zoomed_at(
        self,
        zoom: f64,
        anchor: ScreenPoint<Pixels>,
        region: ScreenSize<Pixels>,
    ) -> Self {
        let zoom = zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        let from_center = Vec2::new(
            f64::from(anchor.x) - f64::from(region.width) / 2.0,
            f64::from(anchor.y) - f64::from(region.height) / 2.0,
        );
        let page_anchor = self.center + from_center / self.zoom;
        Self {
            center: page_anchor - from_center / zoom,
            zoom,
        }
    }

    /// This view moved so the page slides by `delta` region pixels (a
    /// two-finger pan moves the content with the fingers).
    pub fn panned(self, delta: ScreenPoint<Pixels>) -> Self {
        Self {
            center: self.center - Vec2::new(f64::from(delta.x), f64::from(delta.y)) / self.zoom,
            zoom: self.zoom,
        }
    }

    /// The point between `self` and `target` at `progress` (0 to 1, already
    /// eased): zoom moves geometrically and the center so that the motion
    /// reads as one smooth camera move.
    fn interpolate(self, target: Self, progress: f64) -> Self {
        let zoom = (self.zoom.ln() + (target.zoom.ln() - self.zoom.ln()) * progress).exp();
        Self {
            center: self.center.lerp(target.center, progress),
            zoom,
        }
    }
}

/// How page coordinates map onto the canvas region for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projection {
    page: NodeId,
    view: View,
    region: Bounds<Pixels>,
    scale_factor: f64,
    /// The page point at the region's top-left, snapped so that it lands on
    /// a whole device pixel.
    origin: Point,
}

impl Projection {
    /// The projection of `view` of `page` onto `region` (window coordinates)
    /// on a display with `scale_factor` device pixels per logical pixel.
    pub fn new(page: NodeId, view: View, region: Bounds<Pixels>, scale_factor: f32) -> Self {
        let scale_factor = f64::from(scale_factor).max(f64::MIN_POSITIVE);
        let half = Vec2::new(
            f64::from(region.size.width) / 2.0,
            f64::from(region.size.height) / 2.0,
        ) / view.zoom;
        let device = view.zoom * scale_factor;
        let unsnapped = view.center - half;
        let origin = Point::new(
            (unsnapped.x * device).round() / device,
            (unsnapped.y * device).round() / device,
        );
        Self {
            page,
            view,
            region,
            scale_factor,
            origin,
        }
    }

    /// The page shown.
    pub fn page(&self) -> NodeId {
        self.page
    }

    /// The view this projects.
    pub fn view(&self) -> View {
        self.view
    }

    /// Screen pixels per page pixel.
    pub fn zoom(&self) -> f64 {
        self.view.zoom
    }

    /// The region, in window coordinates.
    pub fn region(&self) -> Bounds<Pixels> {
        self.region
    }

    /// Device pixels per logical pixel.
    pub fn scale_factor(&self) -> f64 {
        self.scale_factor
    }

    /// A length of `screen` logical pixels in page pixels (handle sizes,
    /// snap thresholds, hit tolerances).
    pub fn page_length(&self, screen: Pixels) -> f64 {
        f64::from(screen) / self.view.zoom
    }

    /// Where a page point appears, in window coordinates.
    pub fn to_window(self, page: Point) -> ScreenPoint<Pixels> {
        let local = (page - self.origin) * self.view.zoom;
        point(
            self.region.origin.x + px(local.x as f32),
            self.region.origin.y + px(local.y as f32),
        )
    }

    /// The page point under a window position.
    pub fn to_page(self, window: ScreenPoint<Pixels>) -> Point {
        let local = Vec2::new(
            f64::from(window.x - self.region.origin.x),
            f64::from(window.y - self.region.origin.y),
        );
        self.origin + local / self.view.zoom
    }

    /// Where an axis-aligned page rectangle appears, in window coordinates.
    pub fn rect_to_window(&self, rect: Rect) -> Bounds<Pixels> {
        let origin = self.to_window(Point::new(rect.x0, rect.y0));
        let far = self.to_window(Point::new(rect.x1, rect.y1));
        Bounds::new(origin, size(far.x - origin.x, far.y - origin.y))
    }

    /// The page area the region shows.
    pub fn visible_page(&self) -> Rect {
        let far = self
            .to_page(self.region.origin + point(self.region.size.width, self.region.size.height));
        Rect::from_points(self.origin, far)
    }

    /// The renderer's viewport for this projection, in device pixels.
    pub fn render_viewport(&self) -> RenderViewport {
        RenderViewport {
            page: self.page,
            zoom: self.view.zoom,
            origin: self.origin,
            width: (f64::from(self.region.size.width) * self.scale_factor)
                .ceil()
                .max(1.0) as u32,
            height: (f64::from(self.region.size.height) * self.scale_factor)
                .ceil()
                .max(1.0) as u32,
            scale_factor: self.scale_factor,
        }
    }

    /// The actor viewport for this projection, as the editor stores it.
    pub fn actor_viewport(&self) -> ActorViewport {
        ActorViewport {
            center: self.view.center,
            zoom: self.view.zoom,
            size: Size::new(
                f64::from(self.region.size.width),
                f64::from(self.region.size.height),
            ),
        }
    }
}

/// An animated viewport move (zoom to fit, follow, jump to a layer): from
/// where the view was to where a command put it, over `--duration-3` with
/// the standard ease. Direct gestures never animate.
#[derive(Clone, Copy, Debug)]
pub struct ViewMotion {
    from: View,
    to: View,
    started: Instant,
    duration: Duration,
}

impl ViewMotion {
    /// A move from `from` to `to`, lasting `--duration-3` (zero with
    /// reduced motion: pass the theme's duration).
    pub fn new(from: View, to: View, duration: Duration) -> Self {
        Self {
            from,
            to,
            started: Instant::now(),
            duration,
        }
    }

    /// The standard duration of a viewport move.
    pub const DURATION: Duration = motion::DURATION_3;

    /// The view now.
    pub fn current(&self) -> View {
        if self.duration.is_zero() {
            return self.to;
        }
        let progress = self.started.elapsed().as_secs_f32() / self.duration.as_secs_f32();
        if progress >= 1.0 {
            return self.to;
        }
        self.from
            .interpolate(self.to, f64::from(motion::ease(progress)))
    }

    /// Whether the move has reached its target.
    pub fn is_finished(&self) -> bool {
        self.started.elapsed() >= self.duration
    }
}
