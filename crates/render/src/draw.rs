//! Draws a document subtree into pixels with Figma's compositing rules:
//! stacked paints, layer opacity and blend modes with isolation, clipping,
//! masks and effects.

use std::cell::Cell;
use std::collections::HashSet;

use kurbo::{Affine, Point, Rect, Vec2};
use misketch_core::{
    BlendMode, Document, Effect, MaskKind, Node, NodeId, NodeKind, PaintKind, Shadow, StrokeCap,
    StrokeJoin,
};
use tiny_skia::{IntRect, Mask, MaskType, Pixmap, PixmapPaint, Transform};

use crate::effects::gaussian_blur;
use crate::filters::{self, add_noise, progressive_blur, ramp_radius, roughen};
use crate::geometry::{max_scale, to_skia_fill_rule, to_skia_path, to_skia_transform};
use crate::images::{ImageCache, LayerKey};
use crate::paint::{Placement, plus_darker, skia_blend, skia_color, source};
use crate::scene::{
    Entry, Region, Scene, Shape, backdrop_effect_reach, blur_sigma, drawing_order, draws_children,
    effect_reach, inner_reach, own_backdrop_reach, paint_groups,
};
use misketch_core::shape::StrokeClip;

/// Pixels being drawn: a pixmap placed at `origin` in device space.
pub(crate) struct Surface {
    pub pixmap: Pixmap,
    pub origin: (i32, i32),
}

impl Surface {
    /// A transparent surface covering `rect` of device space.
    pub(crate) fn new(rect: IntRect) -> Option<Self> {
        Some(Self {
            pixmap: Pixmap::new(rect.width(), rect.height())?,
            origin: (rect.x(), rect.y()),
        })
    }

    /// The device pixels the surface covers.
    pub(crate) fn rect(&self) -> IntRect {
        IntRect::from_xywh(
            self.origin.0,
            self.origin.1,
            self.pixmap.width(),
            self.pixmap.height(),
        )
        .unwrap_or_else(|| IntRect::from_xywh(0, 0, 1, 1).expect("unit rect"))
    }

    /// Maps device coordinates into this surface's pixel coordinates.
    fn to_surface(&self, to_device: Affine) -> Affine {
        Affine::translate(Vec2::new(
            -f64::from(self.origin.0),
            -f64::from(self.origin.1),
        )) * to_device
    }

    /// `rect` (device pixels) in this surface's pixel coordinates, clipped
    /// to the surface.
    fn local_area(&self, rect: IntRect) -> Option<IntRect> {
        let clipped = rect.intersect(&self.rect())?;
        IntRect::from_xywh(
            clipped.x() - self.origin.0,
            clipped.y() - self.origin.1,
            clipped.width(),
            clipped.height(),
        )
    }
}

/// The smallest pixel rectangle containing `rect`; `None` when it is empty
/// or not finite.
pub(crate) fn round_out(rect: Rect) -> Option<IntRect> {
    let clamp = |value: f64| value.clamp(-1e9, 1e9);
    let (x0, y0) = (clamp(rect.x0).floor(), clamp(rect.y0).floor());
    let (x1, y1) = (clamp(rect.x1).ceil(), clamp(rect.y1).ceil());
    if !(x1 > x0 && y1 > y0) {
        return None;
    }
    IntRect::from_ltrb(x0 as i32, y0 as i32, x1 as i32, y1 as i32)
}

/// The reach of a node's effects, in device pixels, up to which they work
/// at full resolution: the node's layer is drawn whole for its shadows and
/// layer blur, and the surface being drawn is made larger by the reach of
/// its backdrop effects (background blur, glass; see
/// [`Painter::backdrop_apron`]). Zoomed far in, a reach is thousands of
/// pixels each way, hundreds of megabytes a tile, so past this the
/// far-reaching parts are drawn smaller and scaled up
/// ([`Painter::draw_reduced`], [`Painter::reduced_backdrop`]): a blur that
/// wide shows no detail finer than the reduction.
const FULL_REACH: f64 = 256.0;

/// `rect` grown by `amount` pixels on every side.
pub(crate) fn outset(rect: IntRect, amount: i32) -> IntRect {
    IntRect::from_ltrb(
        rect.left().saturating_sub(amount),
        rect.top().saturating_sub(amount),
        rect.right().saturating_add(amount),
        rect.bottom().saturating_add(amount),
    )
    .unwrap_or(rect)
}

/// Draws nodes of one document snapshot.
pub(crate) struct Painter<'a> {
    /// The document.
    pub document: &'a Document,
    /// Its cached geometry.
    pub scene: &'a Scene,
    /// Decoded images.
    pub images: &'a ImageCache,
    /// Device pixels per page pixel.
    pub zoom: f64,
    /// Draw only one side of lifted layers; `None` draws everything.
    split: Option<&'a Split>,
    /// Whether layers with effects are kept for reuse (by other tiles of
    /// the same snapshot); pointless for one-off renders.
    shares_layers: bool,
    /// Whether drawing has reached the lifted layers.
    passed: Cell<bool>,
    /// The node being drawn by itself ([`Painter::draw_root`]), with
    /// nothing beneath it; `None` while a page is drawn.
    alone: Cell<Option<NodeId>>,
}

/// Divides a page into what is drawn beneath a set of lifted sibling layers
/// and what is drawn above them, leaving the lifted layers out. Drawing
/// the beneath part, then the lifted layers, then the above part gives the
/// same pixels as drawing the page, provided the lifted layers' ancestors
/// draw straight onto the page (no layers of their own; see
/// [`Painter::draws_directly`]).
pub(crate) struct Split {
    /// The lifted layers.
    pub lifted: HashSet<NodeId>,
    /// Their parent and its ancestors, which are always traversed.
    pub path: HashSet<NodeId>,
    /// The part to draw.
    pub side: Side,
}

/// One part of a [`Split`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Side {
    /// Everything drawn before the first lifted layer, background included.
    Beneath,
    /// Everything drawn after the first lifted layer, except lifted layers.
    Above,
}

/// What holds the pixels a node's backdrop effects read: where the node is
/// composited.
enum Backdrop {
    /// The page, over its canvas color.
    Page(NodeId),
    /// The layer of the nearest ancestor drawn on a layer of its own
    /// (opacity, effects, a blend mode): that ancestor's content.
    Layer(NodeId),
    /// A node drawn by itself ([`Painter::draw_root`]), over nothing.
    Alone(NodeId),
}

impl<'a> Painter<'a> {
    /// A painter for one snapshot at `zoom` device pixels per page pixel.
    pub(crate) fn new(
        document: &'a Document,
        scene: &'a Scene,
        images: &'a ImageCache,
        zoom: f64,
    ) -> Self {
        Self {
            document,
            scene,
            images,
            zoom,
            split: None,
            shares_layers: false,
            passed: Cell::new(false),
            alone: Cell::new(None),
        }
    }

    /// The same painter keeping layers with effects for reuse by the other
    /// tiles drawn from the same snapshot.
    pub(crate) fn sharing_layers(self) -> Self {
        Self {
            shares_layers: true,
            ..self
        }
    }

    /// The same painter drawing only one side of `split`.
    pub(crate) fn split(self, split: &'a Split) -> Self {
        Self {
            split: Some(split),
            ..self
        }
    }
}

impl Painter<'_> {
    /// Draws a page's layers.
    pub(crate) fn draw_page(&self, page: NodeId, page_to_device: Affine, surface: &mut Surface) {
        self.passed.set(false);
        self.alone.set(None);
        self.draw_children(page, page_to_device, surface, None);
    }

    /// Whether what is reached now is drawn under the current split.
    fn drawing(&self) -> bool {
        match self.split.map(|split| split.side) {
            None => true,
            Some(Side::Beneath) => !self.passed.get(),
            Some(Side::Above) => self.passed.get(),
        }
    }

    /// Whether the node is an ancestor of lifted layers in a split.
    fn on_path(&self, id: NodeId) -> bool {
        self.split.is_some_and(|split| split.path.contains(&id))
    }

    /// Whether a node draws straight onto what is beneath it (no layer of
    /// its own), so a split through its children stays exact.
    pub(crate) fn draws_directly(&self, id: NodeId) -> bool {
        match (self.document.node(id), self.scene.get(id)) {
            (Some(node), Some(entry)) => {
                node.visible
                    && node.opacity > 0.0
                    && node.kind != NodeKind::Boolean
                    && !self.needs_layer(id, node, &entry.shape)
            }
            _ => false,
        }
    }

    /// Fills the surface with the page's canvas color (its first fill).
    pub(crate) fn draw_background(&self, page: NodeId, surface: &mut Surface) {
        if self.split.is_some_and(|split| split.side == Side::Above) {
            return;
        }
        if let Some(color) = page_background(self.document, page) {
            surface.pixmap.fill(skia_color(color, 1.0));
        }
    }

    /// How much larger than what is asked for, in device pixels on every
    /// side, a surface must be drawn for the backdrop effects (background
    /// blur, glass) in `root`'s subtree that work at full resolution:
    /// they read that far around each pixel. Effects reaching farther
    /// need nothing: they draw what is beneath them again, reduced
    /// ([`Painter::reduced_backdrop`]).
    pub(crate) fn backdrop_apron(&self, root: NodeId) -> i32 {
        let reach = self
            .scene
            .backdrop_reach_within(self.document, root, self.full_reach());
        if reach > 0.0 {
            (reach * self.zoom).ceil() as i32 + 1
        } else {
            0
        }
    }

    /// [`FULL_REACH`] in page pixels.
    fn full_reach(&self) -> f64 {
        FULL_REACH / self.zoom
    }

    /// Draws one node and its subtree at its place on the page, by itself:
    /// with nothing beneath it.
    pub(crate) fn draw_root(&self, id: NodeId, page_to_device: Affine, surface: &mut Surface) {
        self.alone.set(Some(id));
        let parent = self
            .document
            .parent(id)
            .map(|parent| self.document.world_transform(parent));
        self.draw_node(
            id,
            page_to_device * parent.unwrap_or(Affine::IDENTITY),
            surface,
            None,
        );
    }

    fn draw_node(
        &self,
        id: NodeId,
        parent_to_device: Affine,
        surface: &mut Surface,
        clip: Option<&Mask>,
    ) {
        let (Some(node), Some(entry)) = (self.document.node(id), self.scene.get(id)) else {
            return;
        };
        if let Some(split) = self.split {
            if split.lifted.contains(&id) {
                self.passed.set(true);
                return;
            }
            if split.path.contains(&id) {
                // Ancestors of the lifted layers draw directly (checked when
                // lifting); their children decide the side.
                let to_device = parent_to_device * node.transform;
                self.draw_content(id, node, entry, to_device, surface, clip, node.opacity);
                return;
            }
            if !self.drawing() {
                return;
            }
        }
        if !node.visible || node.opacity <= 0.0 || node.kind == NodeKind::Slice {
            return;
        }
        let Some(bounds) = entry.bounds else {
            return;
        };
        let to_device = parent_to_device * node.transform;
        let Some(device_bounds) = round_out(to_device.transform_rect_bbox(bounds)) else {
            return;
        };
        if device_bounds.intersect(&surface.rect()).is_none() {
            return;
        }
        if !self.needs_layer(id, node, &entry.shape) {
            self.draw_content(id, node, entry, to_device, surface, clip, node.opacity);
            return;
        }
        let blend = match node.blend_mode {
            BlendMode::PassThrough => BlendMode::Normal,
            mode => mode,
        };
        if let Some(layer) = self.cached_layer(id, node, entry, to_device, device_bounds) {
            let origin = (device_bounds.x(), device_bounds.y());
            composite(surface, &layer, origin, node.opacity, blend, clip);
            return;
        }
        // Effects read pixels around what is visible (blur, offset shadows),
        // so the layer extends past the surface by their reach.
        let reach = effect_reach(node).max(inner_reach(node)) * max_scale(to_device);
        let layer = if reach <= FULL_REACH {
            let margin = reach.ceil() as i32 + 2;
            device_bounds
                .intersect(&outset(surface.rect(), margin))
                .and_then(Surface::new)
                .map(|mut layer| {
                    self.draw_content(id, node, entry, to_device, &mut layer, None, 1.0);
                    self.apply_effects(node, &entry.shape, to_device, &mut layer);
                    layer
                })
        } else {
            self.draw_reduced(id, node, entry, to_device, reach, surface.rect())
        };
        let Some(layer) = layer else {
            return;
        };
        self.draw_backdrop_effects(id, entry, to_device, &layer, surface, clip);
        composite(
            surface,
            &layer.pixmap,
            layer.origin,
            node.opacity,
            blend,
            clip,
        );
    }

    /// The whole layer of a node without children whose effects (shadows,
    /// blurs) are worth keeping: drawn once per shape version and placement
    /// and shared by every tile it spans. `None` when the node is not cached
    /// and must be drawn per tile.
    fn cached_layer(
        &self,
        id: NodeId,
        node: &Node,
        entry: &Entry,
        to_device: Affine,
        device_bounds: IntRect,
    ) -> Option<std::sync::Arc<Pixmap>> {
        const LARGEST: u64 = 4096 * 1024;
        let effects = node.effects.iter().filter(|effect| effect.is_visible());
        let worth_it = effects.clone().any(|effect| !effect.reads_backdrop())
            && !effects.clone().any(Effect::reads_backdrop)
            && (!draws_children(node) || self.document.children(id).is_empty())
            && u64::from(device_bounds.width()) * u64::from(device_bounds.height()) <= LARGEST;
        if !worth_it || !self.shares_layers {
            return None;
        }
        let [a, b, c, d, e, f] = to_device.as_coeffs();
        let key = LayerKey {
            node: id,
            version: entry.version,
            placement: [a, b, c, d, e - e.floor(), f - f.floor()].map(f64::to_bits),
        };
        self.images.layer(key, || {
            let mut layer = Surface::new(device_bounds)?;
            self.draw_content(id, node, entry, to_device, &mut layer, None, 1.0);
            self.apply_effects(node, &entry.shape, to_device, &mut layer);
            Some(layer.pixmap)
        })
    }

    /// Whether the node must be drawn on a layer of its own and composited:
    /// whenever drawing it straight onto what is beneath would differ.
    fn needs_layer(&self, id: NodeId, node: &Node, shape: &Shape) -> bool {
        let isolated_blend = !matches!(node.blend_mode, BlendMode::PassThrough | BlendMode::Normal);
        let paints = || {
            node.fills
                .iter()
                .chain(&node.strokes)
                .filter(|paint| paint.visible)
        };
        let paint_blends = paints()
            .any(|paint| !matches!(paint.blend_mode, BlendMode::PassThrough | BlendMode::Normal));
        let has_effects = node.effects.iter().any(Effect::is_visible);
        let children = draws_children(node) && !self.document.children(id).is_empty();
        // A normal (not pass-through) container keeps its children's blend
        // modes from reaching what is beneath it.
        let contains_blends = node.blend_mode == BlendMode::Normal
            && children
            && self.document.children(id).iter().any(|child| {
                self.document.node(*child).is_some_and(|child| {
                    !matches!(child.blend_mode, BlendMode::PassThrough | BlendMode::Normal)
                })
            });
        // Opacity can be folded into the paint when exactly one shape is
        // painted once; overlapping pieces would otherwise show through.
        let visible =
            |paints: &[misketch_core::Paint]| paints.iter().filter(|paint| paint.visible).count();
        let stroke_pieces = usize::from(shape.stroke.outline.is_some())
            + shape.stroke.lines.len()
            + shape.stroke.fills.len();
        let primitives = visible(&node.fills) * usize::from(!shape.regions.is_empty())
            + visible(&node.strokes) * stroke_pieces;
        let single_primitive = !children && node.kind != NodeKind::Text && primitives <= 1;
        isolated_blend
            || paint_blends
            || has_effects
            || contains_blends
            || (node.opacity < 1.0 && !single_primitive)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_content(
        &self,
        id: NodeId,
        node: &Node,
        entry: &Entry,
        to_device: Affine,
        surface: &mut Surface,
        clip: Option<&Mask>,
        opacity: f64,
    ) {
        let shape = &entry.shape;
        let to_surface = surface.to_surface(to_device);
        let area = entry
            .bounds
            .and_then(|bounds| round_out(to_device.transform_rect_bbox(bounds)))
            .and_then(|rect| surface.local_area(rect));
        let on_path = self.on_path(id);
        let Some(area) = area.or_else(|| {
            on_path
                .then(|| surface.local_area(surface.rect()))
                .flatten()
        }) else {
            return;
        };
        let placement = Placement {
            to_surface,
            size: node.size,
            area,
        };
        let transform = to_skia_transform(to_surface);

        if node.kind == NodeKind::Text {
            for run in &shape.runs {
                let Some(path) = &run.path else { continue };
                let paints = run
                    .span
                    .and_then(|span| node.text.spans.get(span))
                    .and_then(|span| span.fills.as_deref())
                    .unwrap_or(&node.fills);
                self.paint_with(
                    surface,
                    paints,
                    placement,
                    opacity,
                    clip,
                    |pixmap, paint, mask| {
                        pixmap.fill_path(
                            path,
                            paint,
                            tiny_skia::FillRule::Winding,
                            transform,
                            mask,
                        );
                    },
                );
            }
            self.draw_color_glyphs(shape, to_device, surface, clip, opacity);
        } else if self.drawing() {
            for (paints, regions) in paint_groups(&shape.regions, &node.fills) {
                self.fill_regions(surface, &regions, paints, placement, opacity, clip);
            }
        }

        if draws_children(node) {
            if !node.clips_content {
                self.draw_children(id, to_device, surface, clip);
            } else if let Some(mask) = shape_mask(surface, clip, &shape.regions, transform, false) {
                self.draw_children(id, to_device, surface, Some(&mask));
            }
        }

        if self.drawing() {
            self.draw_stroke(node, shape, placement, surface, clip, opacity);
        }
    }

    fn draw_stroke(
        &self,
        node: &Node,
        shape: &Shape,
        placement: Placement,
        surface: &mut Surface,
        clip: Option<&Mask>,
        opacity: f64,
    ) {
        let geometry = &shape.stroke;
        if geometry.outline.is_none() && geometry.fills.is_empty() && geometry.lines.is_empty() {
            return;
        }
        let transform = to_skia_transform(placement.to_surface);
        let style = &node.stroke;
        if let (Some(outline), Some(path)) = (&geometry.outline, &shape.stroke_path) {
            let (width, kind) = (outline.width, outline.clip);
            let stroke = skia_stroke(style, width, true);
            let limited = match kind {
                StrokeClip::None => None,
                StrokeClip::Inside => shape_mask(surface, clip, &shape.regions, transform, false),
                StrokeClip::Outside => shape_mask(surface, clip, &shape.regions, transform, true),
            };
            let mask = if kind == StrokeClip::None {
                clip
            } else {
                limited.as_ref()
            };
            if kind == StrokeClip::None || mask.is_some() {
                self.paint_with(
                    surface,
                    &node.strokes,
                    placement,
                    opacity,
                    mask,
                    |pixmap, paint, mask| {
                        pixmap.stroke_path(path, paint, &stroke, transform, mask);
                    },
                );
            }
        }
        for line in geometry.lines.iter().filter_map(to_skia_path) {
            let mut stroke = skia_stroke(style, style.weight, false);
            stroke.line_join = tiny_skia::LineJoin::Miter;
            self.paint_with(
                surface,
                &node.strokes,
                placement,
                opacity,
                clip,
                |pixmap, paint, mask| {
                    pixmap.stroke_path(&line, paint, &stroke, transform, mask);
                },
            );
        }
        for region in geometry.fills.iter().filter_map(to_skia_path) {
            self.paint_with(
                surface,
                &node.strokes,
                placement,
                opacity,
                clip,
                |pixmap, paint, mask| {
                    pixmap.fill_path(
                        &region,
                        paint,
                        tiny_skia::FillRule::Winding,
                        transform,
                        mask,
                    );
                },
            );
        }
    }

    /// Fills a shape's area with a paint stack. A shape made of several
    /// paths is filled through a mask of their union, so overlapping paths
    /// are painted once.
    fn fill_regions(
        &self,
        surface: &mut Surface,
        regions: &[Region],
        paints: &[misketch_core::Paint],
        placement: Placement,
        opacity: f64,
        clip: Option<&Mask>,
    ) {
        let transform = to_skia_transform(placement.to_surface);
        match regions {
            [] => {}
            [region] => {
                let rule = to_skia_fill_rule(region.rule);
                self.paint_with(
                    surface,
                    paints,
                    placement,
                    opacity,
                    clip,
                    |pixmap, paint, mask| {
                        pixmap.fill_path(&region.path, paint, rule, transform, mask);
                    },
                );
            }
            regions => {
                let Some(mask) = shape_mask(surface, clip, regions, transform, false) else {
                    return;
                };
                let area = placement.area;
                let Some(rect) = tiny_skia::Rect::from_xywh(
                    area.x() as f32,
                    area.y() as f32,
                    area.width() as f32,
                    area.height() as f32,
                ) else {
                    return;
                };
                // The area is in surface pixels: draw it untransformed.
                self.paint_with(
                    surface,
                    paints,
                    placement,
                    opacity,
                    Some(&mask),
                    |pixmap, paint, mask| {
                        let mut paint = paint.clone();
                        paint.shader.transform(transform);
                        pixmap.fill_rect(rect, &paint, Transform::identity(), mask);
                    },
                );
            }
        }
    }

    /// Draws emoji and other color glyphs, rasterized for the current scale.
    fn draw_color_glyphs(
        &self,
        shape: &Shape,
        to_device: Affine,
        surface: &mut Surface,
        clip: Option<&Mask>,
        opacity: f64,
    ) {
        let scale = max_scale(to_device);
        let to_surface = surface.to_surface(to_device);
        for glyph in &shape.color_glyphs {
            let Some(image) = glyph.rasterize(scale) else {
                continue;
            };
            let Some(size) = tiny_skia::IntSize::from_wh(image.width, image.height) else {
                continue;
            };
            let Some(pixmap) = Pixmap::from_vec(image.rgba.to_vec(), size) else {
                continue;
            };
            let bounds = image.bounds;
            let place = to_surface
                * Affine::translate(bounds.origin().to_vec2())
                * Affine::scale_non_uniform(
                    bounds.width() / f64::from(image.width),
                    bounds.height() / f64::from(image.height),
                );
            let paint = PixmapPaint {
                opacity: opacity.clamp(0.0, 1.0) as f32,
                quality: tiny_skia::FilterQuality::Bilinear,
                ..Default::default()
            };
            surface.pixmap.draw_pixmap(
                0,
                0,
                pixmap.as_ref(),
                &paint,
                to_skia_transform(place),
                clip,
            );
        }
    }

    /// Paints each visible paint of a stack, bottom first, by calling `draw`
    /// with the rasterizer paint and the mask to respect. `draw` must draw
    /// with the transform `placement.to_surface`.
    fn paint_with(
        &self,
        surface: &mut Surface,
        paints: &[misketch_core::Paint],
        placement: Placement,
        opacity: f64,
        clip: Option<&Mask>,
        draw: impl Fn(&mut Pixmap, &tiny_skia::Paint, Option<&Mask>),
    ) {
        // Sources are placed in surface pixels, but the rasterizer moves
        // shaders along with the path transform; undo that once here.
        if placement.to_surface.determinant().abs() < 1e-12 {
            return;
        }
        let surface_to_local = to_skia_transform(placement.to_surface.inverse());
        for paint in paints {
            let Some(paint_source) = source(paint, placement, opacity, self.images) else {
                continue;
            };
            let limited = paint_source.limit.as_ref().and_then(|limit| {
                let path = to_skia_path(limit)?;
                path_mask(
                    surface,
                    clip,
                    &path,
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    false,
                )
            });
            if paint_source.limit.is_some() && limited.is_none() {
                continue;
            }
            let mask = limited.as_ref().or(clip);
            let mut shader = paint_source.shader();
            shader.transform(surface_to_local);
            let skia_paint = tiny_skia::Paint {
                shader,
                blend_mode: skia_blend(paint.blend_mode),
                anti_alias: true,
                force_hq_pipeline: false,
            };
            if paint.blend_mode == BlendMode::PlusDarker {
                let Some(mut alone) = Pixmap::new(surface.pixmap.width(), surface.pixmap.height())
                else {
                    continue;
                };
                draw(&mut alone, &skia_paint, mask);
                plus_darker(&mut surface.pixmap, &alone);
            } else {
                draw(&mut surface.pixmap, &skia_paint, mask);
            }
        }
    }

    /// Draws children in stacking order. A visible mask child hides the
    /// siblings above it (up to the next mask) outside its shape.
    fn draw_children(
        &self,
        parent: NodeId,
        to_device: Affine,
        surface: &mut Surface,
        clip: Option<&Mask>,
    ) {
        let children = self.children_to_draw(parent, to_device, surface);
        let mask_of = |id: NodeId| {
            self.document
                .node(id)
                .filter(|node| node.visible)
                .and_then(|node| node.mask)
        };
        let mut index = 0;
        while index < children.len() {
            let child = children[index];
            if let Some(kind) = mask_of(child).filter(|_| self.drawing()) {
                let end = children[index + 1..]
                    .iter()
                    .position(|sibling| mask_of(*sibling).is_some())
                    .map_or(children.len(), |offset| index + 1 + offset);
                self.draw_masked(
                    child,
                    kind,
                    &children[index + 1..end],
                    to_device,
                    surface,
                    clip,
                );
                index = end;
            } else {
                self.draw_node(child, to_device, surface, clip);
                index += 1;
            }
        }
    }

    /// The children of `parent` that may show on `surface`, in drawing
    /// order. Containers with many children answer from their spatial
    /// index; masks need every sibling, so their containers list all.
    fn children_to_draw(
        &self,
        parent: NodeId,
        to_device: Affine,
        surface: &Surface,
    ) -> std::borrow::Cow<'_, [NodeId]> {
        let indexed = (to_device.determinant().abs() > 1e-12
            && !self.scene.has_mask_child(self.document, parent))
        .then(|| {
            let rect = surface.rect();
            let device = Rect::new(
                f64::from(rect.left()),
                f64::from(rect.top()),
                f64::from(rect.right()),
                f64::from(rect.bottom()),
            );
            self.scene
                .children_in(parent, to_device.inverse().transform_rect_bbox(device))
        })
        .flatten();
        let Some(mut children) = indexed else {
            return drawing_order(self.document, parent);
        };
        if let Some(split) = self.split {
            // The lifted layers decide which side is drawn, so they are
            // visited even where they do not show.
            let missing: Vec<NodeId> = split
                .lifted
                .iter()
                .chain(&split.path)
                .filter(|id| self.document.parent(**id) == Some(parent) && !children.contains(id))
                .copied()
                .collect();
            if !missing.is_empty() {
                children.extend(missing);
                children.sort_by_key(|child| self.scene.child_index(self.document, *child));
            }
        }
        if self
            .document
            .node(parent)
            .is_some_and(|node| node.layout.first_on_top)
        {
            children.reverse();
        }
        std::borrow::Cow::Owned(children)
    }

    fn draw_masked(
        &self,
        mask_id: NodeId,
        kind: MaskKind,
        masked: &[NodeId],
        to_device: Affine,
        surface: &mut Surface,
        clip: Option<&Mask>,
    ) {
        let (Some(mask_node), Some(entry)) = (self.document.node(mask_id), self.scene.get(mask_id))
        else {
            return;
        };
        let Some(bounds) = entry.bounds.or(entry.shape.ink) else {
            return;
        };
        let device = (to_device * mask_node.transform).transform_rect_bbox(bounds);
        let Some(rect) = round_out(device).and_then(|rect| rect.intersect(&surface.rect())) else {
            return;
        };
        let (Some(mut mask_layer), Some(mut group)) = (Surface::new(rect), Surface::new(rect))
        else {
            return;
        };
        match kind {
            MaskKind::Vector => self.draw_silhouette(mask_id, to_device, &mut mask_layer),
            MaskKind::Alpha | MaskKind::Luminance => {
                self.draw_node(mask_id, to_device, &mut mask_layer, None)
            }
        }
        let mask_type = if kind == MaskKind::Luminance {
            MaskType::Luminance
        } else {
            MaskType::Alpha
        };
        let mask = Mask::from_pixmap(mask_layer.pixmap.as_ref(), mask_type);
        for sibling in masked {
            self.draw_node(*sibling, to_device, &mut group, None);
        }
        group.pixmap.apply_mask(&mask);
        composite(
            surface,
            &group.pixmap,
            group.origin,
            1.0,
            BlendMode::Normal,
            clip,
        );
    }

    /// Fills the outlines of a node and its descendants in opaque white,
    /// ignoring paints and effects: the shape of a vector mask.
    fn draw_silhouette(&self, id: NodeId, parent_to_device: Affine, surface: &mut Surface) {
        let (Some(node), Some(entry)) = (self.document.node(id), self.scene.get(id)) else {
            return;
        };
        if !node.visible {
            return;
        }
        let to_device = parent_to_device * node.transform;
        let transform = to_skia_transform(surface.to_surface(to_device));
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(tiny_skia::Color::WHITE);
        for region in &entry.shape.regions {
            surface.pixmap.fill_path(
                &region.path,
                &paint,
                to_skia_fill_rule(region.rule),
                transform,
                None,
            );
        }
        if draws_children(node) {
            for child in self.document.children(id) {
                self.draw_silhouette(*child, to_device, surface);
            }
        }
    }

    /// Adds shadows below and inside the layer's content and blurs it, as
    /// its effects ask.
    fn apply_effects(&self, node: &Node, shape: &Shape, to_device: Affine, layer: &mut Surface) {
        let effects: Vec<&Effect> = node
            .effects
            .iter()
            .filter(|effect| effect.is_visible())
            .collect();
        if effects.is_empty() {
            return;
        }
        let (width, height) = (layer.pixmap.width(), layer.pixmap.height());
        let to_local = layer.to_surface(to_device).inverse();
        let mut content = layer.pixmap.clone();
        for effect in &effects {
            if let Effect::Texture(texture) = effect {
                content = roughen(&content, texture, to_local);
            }
        }
        let content_alpha: Vec<u8> = content
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[3])
            .collect();
        let Some(mut result) = Pixmap::new(width, height) else {
            return;
        };
        let scale = max_scale(to_device);
        let shadows = self.shadows(node, shape, to_device, layer, &content_alpha);
        compose_shadowed(&mut result, &content, &content_alpha, &shadows, |result| {
            for effect in &effects {
                if let Effect::Noise(noise) = effect {
                    add_noise(result, &content_alpha, noise, to_local);
                }
            }
        });
        for effect in &effects {
            if let Effect::LayerBlur(blur) = effect {
                let (width, height) = (width as usize, height as usize);
                match &blur.progressive {
                    None => gaussian_blur(
                        result.data_mut(),
                        width,
                        height,
                        4,
                        blur_sigma(blur.radius) * scale,
                    ),
                    Some(_) => progressive_blur(
                        result.data_mut(),
                        width,
                        height,
                        4,
                        blur_sigma(blur.largest_radius()) * scale,
                        |x, y| {
                            blur_sigma(ramp_radius(blur, node.size, to_local * Point::new(x, y)))
                                * scale
                        },
                    ),
                }
            }
        }
        layer.pixmap = result;
    }

    /// The blurred coverage of each of the node's shadows over `layer`,
    /// whose content has the coverage `content_alpha`: not yet cut to where
    /// a shadow shows (outside the content for a drop shadow that does not
    /// show behind it, inside it for an inner shadow).
    fn shadows<'n>(
        &self,
        node: &'n Node,
        shape: &Shape,
        to_device: Affine,
        layer: &Surface,
        content_alpha: &[u8],
    ) -> Shadows<'n> {
        let (width, height) = (
            layer.pixmap.width() as usize,
            layer.pixmap.height() as usize,
        );
        let scale = max_scale(to_device);
        let mut shadows = Shadows::default();
        for effect in node.effects.iter().filter(|effect| effect.is_visible()) {
            let (shadow, inner) = match effect {
                Effect::DropShadow(shadow) => (shadow, false),
                Effect::InnerShadow(shadow) => (shadow, true),
                _ => continue,
            };
            let mut alpha =
                self.shadow_alpha(node, shape, to_device, layer, content_alpha, shadow, inner);
            if inner {
                for value in alpha.iter_mut() {
                    *value = 255 - *value;
                }
            }
            gaussian_blur(
                &mut alpha,
                width,
                height,
                1,
                blur_sigma(shadow.blur) * scale,
            );
            if inner {
                shadows.inner.push((shadow, alpha));
            } else {
                shadows.drop.push((shadow, alpha));
            }
        }
        shadows
    }

    /// The layer of a node whose effects reach more than [`FULL_REACH`]
    /// device pixels (`reach`), for the part of it that `view` shows.
    ///
    /// Zoomed far in, a soft shadow reaches thousands of pixels past the
    /// tile being drawn, and a layer holding all of that at full
    /// resolution takes hundreds of megabytes. So the node is drawn twice:
    /// sharp, just where `view` shows it, and reduced by a power of two
    /// over everything the effects reach. Shadows are blurred on the
    /// reduced copy and scaled up, then cut along the sharp content's
    /// edge; a blurred layer is the reduced copy scaled up. The reduced
    /// pixels sit on a grid fixed to the page, so neighbouring tiles agree.
    fn draw_reduced(
        &self,
        id: NodeId,
        node: &Node,
        entry: &Entry,
        to_device: Affine,
        reach: f64,
        view: IntRect,
    ) -> Option<Surface> {
        let bounds = entry.bounds?;
        let device_bounds = round_out(to_device.transform_rect_bbox(bounds))?;
        let mut sharp = Surface::new(device_bounds.intersect(&view)?)?;

        let factor = 2f64.powf((reach / FULL_REACH).log2().ceil());
        let reduced = Painter {
            zoom: self.zoom / factor,
            passed: Cell::new(self.passed.get()),
            alone: Cell::new(self.alone.get()),
            ..*self
        };
        let to_reduced = Affine::scale(1.0 / factor) * to_device;
        let reduced_view = round_out(Rect::new(
            f64::from(view.left()) / factor,
            f64::from(view.top()) / factor,
            f64::from(view.right()) / factor,
            f64::from(view.bottom()) / factor,
        ))?;
        let margin = (reach / factor).ceil() as i32 + 2;
        let mut small = round_out(to_reduced.transform_rect_bbox(bounds))?
            .intersect(&outset(reduced_view, margin))
            .and_then(Surface::new)?;
        reduced.draw_content(id, node, entry, to_reduced, &mut small, None, 1.0);

        let effects = || node.effects.iter().filter(|effect| effect.is_visible());
        if effects().any(|effect| matches!(effect, Effect::LayerBlur(_))) {
            // Everything the node draws is blurred: nothing sharp is left.
            reduced.apply_effects(node, &entry.shape, to_reduced, &mut small);
            let data = enlarge(small.pixmap.data(), 4, small.rect(), sharp.rect(), factor);
            sharp.pixmap.data_mut().copy_from_slice(&data);
            return Some(sharp);
        }

        self.draw_content(id, node, entry, to_device, &mut sharp, None, 1.0);
        let texture = |layer: &Surface, to_device: Affine| {
            let to_local = layer.to_surface(to_device).inverse();
            let mut content = layer.pixmap.clone();
            for effect in effects() {
                if let Effect::Texture(texture) = effect {
                    content = roughen(&content, texture, to_local);
                }
            }
            content
        };
        let small_alpha = alpha_plane(&texture(&small, to_reduced));
        let content = texture(&sharp, to_device);
        let content_alpha = alpha_plane(&content);
        let mut shadows = reduced.shadows(node, &entry.shape, to_reduced, &small, &small_alpha);
        for (_, plane) in shadows.drop.iter_mut().chain(&mut shadows.inner) {
            *plane = enlarge(plane, 1, small.rect(), sharp.rect(), factor);
        }
        let mut result = Pixmap::new(sharp.pixmap.width(), sharp.pixmap.height())?;
        let to_local = sharp.to_surface(to_device).inverse();
        compose_shadowed(&mut result, &content, &content_alpha, &shadows, |result| {
            for effect in effects() {
                if let Effect::Noise(noise) = effect {
                    add_noise(result, &content_alpha, noise, to_local);
                }
            }
        });
        sharp.pixmap = result;
        Some(sharp)
    }

    /// The silhouette that casts a shadow, offset and grown by its spread,
    /// as an alpha plane the size of the layer. Inner shadows grow inward.
    #[allow(clippy::too_many_arguments)]
    fn shadow_alpha(
        &self,
        node: &Node,
        shape: &Shape,
        to_device: Affine,
        layer: &Surface,
        content_alpha: &[u8],
        shadow: &Shadow,
        inner: bool,
    ) -> Vec<u8> {
        let (width, height) = (layer.pixmap.width(), layer.pixmap.height());
        // Offsets stay in page directions when layers rotate, as in Figma.
        let offset = Vec2::new(shadow.x, shadow.y) * self.zoom;
        let spread = if inner { -shadow.spread } else { shadow.spread };
        let geometric = shape
            .path
            .as_ref()
            .filter(|_| spread != 0.0 && node.kind != NodeKind::Text);
        if let (Some(path), Some(mut pixmap)) = (geometric, Pixmap::new(width, height)) {
            let transform =
                to_skia_transform(Affine::translate(offset) * layer.to_surface(to_device));
            let mut paint = tiny_skia::Paint::default();
            paint.set_color(tiny_skia::Color::WHITE);
            for region in &shape.regions {
                pixmap.fill_path(
                    &region.path,
                    &paint,
                    to_skia_fill_rule(region.rule),
                    transform,
                    None,
                );
            }
            let stroke = tiny_skia::Stroke {
                width: (spread.abs() * 2.0) as f32,
                line_join: tiny_skia::LineJoin::Round,
                ..Default::default()
            };
            if spread < 0.0 {
                paint.blend_mode = tiny_skia::BlendMode::DestinationOut;
            }
            pixmap.stroke_path(path, &paint, &stroke, transform, None);
            return pixmap
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[3])
                .collect();
        }
        let (dx, dy) = (offset.x.round() as i64, offset.y.round() as i64);
        let mut shifted = vec![0u8; content_alpha.len()];
        let (width, height) = (i64::from(width), i64::from(height));
        for y in 0..height {
            let source_y = y - dy;
            if !(0..height).contains(&source_y) {
                continue;
            }
            for x in 0..width {
                let source_x = x - dx;
                if (0..width).contains(&source_x) {
                    shifted[(y * width + x) as usize] =
                        content_alpha[(source_y * width + source_x) as usize];
                }
            }
        }
        shifted
    }

    /// Draws what the layer's backdrop effects (background blurs, glass)
    /// make of what is beneath it, inside the layer's shape, before the
    /// layer itself is composited on top.
    fn draw_backdrop_effects(
        &self,
        id: NodeId,
        entry: &Entry,
        to_device: Affine,
        layer: &Surface,
        surface: &mut Surface,
        clip: Option<&Mask>,
    ) {
        let Some(node) = self.document.node(id) else {
            return;
        };
        let shape = &entry.shape;
        let effects: Vec<&Effect> = backdrop_effects(node).collect();
        if effects.is_empty() {
            return;
        }
        let scale = max_scale(to_device);
        let Some(region) = layer.rect().intersect(&surface.rect()) else {
            return;
        };
        let transform = to_skia_transform(surface.to_surface(to_device));
        let inside = match shape.regions.is_empty() {
            false => shape_mask(surface, clip, &shape.regions, transform, false),
            true => {
                let Some(mut placed) = Pixmap::new(surface.pixmap.width(), surface.pixmap.height())
                else {
                    return;
                };
                let (dx, dy) = (
                    layer.origin.0 - surface.origin.0,
                    layer.origin.1 - surface.origin.1,
                );
                placed.draw_pixmap(
                    dx,
                    dy,
                    layer.pixmap.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    clip,
                );
                Some(Mask::from_pixmap(placed.as_ref(), MaskType::Alpha))
            }
        };
        let Some(inside) = inside else {
            return;
        };
        // The same measure decides how large the surface was made
        // (`backdrop_apron`), so what is read here is always there.
        if own_backdrop_reach(node) > self.full_reach() {
            let made = self.reduced_backdrop(id, entry, to_device, region);
            if let (Some(made), Some(local)) = (made, surface.local_area(region)) {
                replace_beneath(surface, local, &made, inside.data());
            }
            return;
        }
        let surface_to_local = surface.to_surface(to_device).inverse();
        for effect in effects {
            let pad = (backdrop_effect_reach(effect) * scale).ceil() as i32 + 1;
            let Some(sample) = outset(region, pad).intersect(&surface.rect()) else {
                continue;
            };
            let Some(local) = surface.local_area(sample) else {
                continue;
            };
            let Some(backdrop) = surface.pixmap.clone_rect(local) else {
                continue;
            };
            let width = backdrop.width() as usize;
            // Backdrop pixels to the layer's local coordinates.
            let to_local =
                surface_to_local * Affine::translate((f64::from(local.x()), f64::from(local.y())));
            let surface_width = surface.pixmap.width() as usize;
            let coverage = || -> Option<Vec<u8>> {
                let plane = inside.data();
                Some(
                    (0..backdrop.height() as usize)
                        .flat_map(|row| {
                            let start =
                                (local.y() as usize + row) * surface_width + local.x() as usize;
                            plane[start..start + width].iter().copied()
                        })
                        .collect(),
                )
            };
            let made = backdrop_effect(effect, node, &backdrop, coverage, scale, to_local);
            replace_beneath(surface, local, &made, inside.data());
        }
    }

    /// What the node's backdrop effects make of what is beneath it over
    /// `region` (device pixels), as premultiplied RGBA, when they reach
    /// more than [`FULL_REACH`] device pixels: farther than the surface
    /// being drawn holds.
    ///
    /// What is beneath the node, where the node is composited
    /// ([`Backdrop`]), is drawn again, reduced by a power of two, over the
    /// region and the reach around it; the effects work on that and the
    /// result is scaled up. `None` when nothing is beneath the node, or
    /// when what is beneath it cannot be told apart (above lifted layers).
    fn reduced_backdrop(
        &self,
        id: NodeId,
        entry: &Entry,
        to_device: Affine,
        region: IntRect,
    ) -> Option<Vec<u8>> {
        let node = self.document.node(id)?;
        let (backdrop, split) = self.backdrop_of(id)?;
        let reach = own_backdrop_reach(node) * max_scale(to_device);
        let factor = 2f64.powf((reach / FULL_REACH).log2().ceil()).max(1.0);
        let reduced = Painter {
            zoom: self.zoom / factor,
            split: Some(&split),
            passed: Cell::new(false),
            alone: Cell::new(self.alone.get()),
            ..*self
        };
        let to_reduced = Affine::scale(1.0 / factor) * to_device;
        let page_to_reduced = to_reduced * self.document.world_transform(id).inverse();
        let reduced_region = round_out(Rect::new(
            f64::from(region.left()) / factor,
            f64::from(region.top()) / factor,
            f64::from(region.right()) / factor,
            f64::from(region.bottom()) / factor,
        ))?;
        let margin = (reach / factor).ceil() as i32 + 2;
        let mut small = Surface::new(outset(reduced_region, margin))?;
        match backdrop {
            Backdrop::Page(page) => {
                reduced.draw_background(page, &mut small);
                reduced.draw_page(page, page_to_reduced, &mut small);
            }
            Backdrop::Layer(layer) => {
                let (layer_node, layer_entry) =
                    (self.document.node(layer)?, self.scene.get(layer)?);
                let layer_to_reduced = page_to_reduced * self.document.world_transform(layer);
                reduced.draw_content(
                    layer,
                    layer_node,
                    layer_entry,
                    layer_to_reduced,
                    &mut small,
                    None,
                    1.0,
                );
            }
            Backdrop::Alone(root) => reduced.draw_root(root, page_to_reduced, &mut small),
        }

        let to_small = small.to_surface(to_reduced);
        let scale = max_scale(to_reduced);
        for effect in backdrop_effects(node) {
            let coverage = || {
                let transform = to_skia_transform(to_small);
                match shape_mask(&small, None, &entry.shape.regions, transform, false) {
                    Some(mask) => Some(mask.data().to_vec()),
                    // No outline of its own (text): what it paints.
                    None => {
                        let content = Painter {
                            split: None,
                            passed: Cell::new(false),
                            alone: Cell::new(Some(id)),
                            ..reduced
                        };
                        let mut painted = Surface::new(small.rect())?;
                        content.draw_content(id, node, entry, to_reduced, &mut painted, None, 1.0);
                        Some(alpha_plane(&painted.pixmap))
                    }
                }
            };
            let made = backdrop_effect(
                effect,
                node,
                &small.pixmap,
                coverage,
                scale,
                to_small.inverse(),
            );
            small.pixmap.data_mut().copy_from_slice(&made);
        }
        Some(enlarge(
            small.pixmap.data(),
            4,
            small.rect(),
            region,
            factor,
        ))
    }

    /// What holds the pixels the node's backdrop effects read, and the
    /// split that draws only what is beneath the node there. `None` when
    /// nothing is beneath the node (it is the node drawn by itself), or
    /// when this painter draws what is above lifted layers, which leaves
    /// out some of what is beneath the node.
    fn backdrop_of(&self, id: NodeId) -> Option<(Backdrop, Split)> {
        let above = self.split.is_some_and(|split| split.side == Side::Above);
        if above || self.alone.get() == Some(id) {
            return None;
        }
        let page = self.document.page_of(id)?;
        // The ancestors that draw straight onto the backdrop.
        let mut path = HashSet::new();
        let mut backdrop = Backdrop::Page(page);
        for ancestor in self.document.ancestors(id) {
            if ancestor == page {
                break;
            }
            // Ancestors of lifted layers draw directly whatever they are.
            if !self.on_path(ancestor) && !self.draws_directly(ancestor) {
                backdrop = Backdrop::Layer(ancestor);
                break;
            }
            path.insert(ancestor);
            if self.alone.get() == Some(ancestor) {
                backdrop = Backdrop::Alone(ancestor);
                break;
            }
        }
        let split = Split {
            lifted: HashSet::from([id]),
            path,
            side: Side::Beneath,
        };
        Some((backdrop, split))
    }
}

/// The node's visible effects that read what is beneath it.
fn backdrop_effects(node: &Node) -> impl Iterator<Item = &Effect> {
    node.effects
        .iter()
        .filter(|effect| effect.is_visible() && effect.reads_backdrop())
}

/// What a backdrop effect of `node` makes of `backdrop`, as premultiplied
/// RGBA of the same size. `scale` is device pixels per pixel of the node,
/// `to_local` maps the backdrop's pixels to the node's coordinates, and
/// `coverage` gives how much of each pixel the node's shape covers (asked
/// for by glass only; without it glass leaves the backdrop as it is).
fn backdrop_effect(
    effect: &Effect,
    node: &Node,
    backdrop: &Pixmap,
    coverage: impl FnOnce() -> Option<Vec<u8>>,
    scale: f64,
    to_local: Affine,
) -> Vec<u8> {
    let (width, height) = (backdrop.width() as usize, backdrop.height() as usize);
    let mut pixels = backdrop.data().to_vec();
    match effect {
        Effect::BackgroundBlur(blur) => match &blur.progressive {
            None => gaussian_blur(
                &mut pixels,
                width,
                height,
                4,
                blur_sigma(blur.radius) * scale,
            ),
            Some(_) => progressive_blur(
                &mut pixels,
                width,
                height,
                4,
                blur_sigma(blur.largest_radius()) * scale,
                |x, y| {
                    blur_sigma(ramp_radius(blur, node.size, to_local * Point::new(x, y))) * scale
                },
            ),
        },
        Effect::Glass(glass) => {
            if let Some(coverage) = coverage() {
                let angle = glass.light_angle.to_radians();
                let light = Vec2::new(angle.cos(), -angle.sin());
                pixels = filters::glass(&pixels, &coverage, width, height, glass, scale, light);
            }
        }
        _ => {}
    }
    pixels
}

/// Replaces what `surface` holds in `area` (in its own pixels) by `made`
/// (premultiplied RGBA the size of `area`), in proportion to `coverage`, a
/// plane the size of the surface.
fn replace_beneath(surface: &mut Surface, area: IntRect, made: &[u8], coverage: &[u8]) {
    let surface_width = surface.pixmap.width() as usize;
    let (width, height) = (area.width() as usize, area.height() as usize);
    let target = surface.pixmap.data_mut();
    for row in 0..height {
        for column in 0..width {
            let at = (area.y() as usize + row) * surface_width + area.x() as usize + column;
            let amount = coverage[at];
            if amount == 0 {
                continue;
            }
            let from = (row * width + column) * 4;
            for channel in 0..4 {
                let mixed = u16::from(mul_u8(made[from + channel], amount))
                    + u16::from(mul_u8(target[at * 4 + channel], 255 - amount));
                target[at * 4 + channel] = mixed.min(255) as u8;
            }
        }
    }
}

/// The page's canvas color: its first fill, when that is a visible solid.
pub(crate) fn page_background(document: &Document, page: NodeId) -> Option<misketch_core::Color> {
    let paint = document.node(page)?.fills.first()?;
    match &paint.kind {
        PaintKind::Solid { color } if paint.visible => Some(
            color.with_alpha((f64::from(color.a) * paint.opacity.clamp(0.0, 1.0)).round() as u8),
        ),
        _ => None,
    }
}

/// A stroke description for the rasterizer.
fn skia_stroke(style: &misketch_core::StrokeStyle, width: f64, dashed: bool) -> tiny_skia::Stroke {
    let dash = if dashed {
        dash_pattern(&style.dashes)
    } else {
        None
    };
    tiny_skia::Stroke {
        width: width as f32,
        miter_limit: style.miter_limit.max(1.0) as f32,
        line_cap: match style.cap {
            StrokeCap::Butt => tiny_skia::LineCap::Butt,
            StrokeCap::Round => tiny_skia::LineCap::Round,
            StrokeCap::Square => tiny_skia::LineCap::Square,
        },
        line_join: match style.join {
            StrokeJoin::Miter => tiny_skia::LineJoin::Miter,
            StrokeJoin::Bevel => tiny_skia::LineJoin::Bevel,
            StrokeJoin::Round => tiny_skia::LineJoin::Round,
        },
        dash,
    }
}

/// The dash pattern for the rasterizer: odd lists repeat once (as in SVG),
/// and patterns without any length draw solid.
fn dash_pattern(dashes: &[f64]) -> Option<tiny_skia::StrokeDash> {
    if dashes.is_empty()
        || dashes.iter().any(|dash| *dash < 0.0)
        || dashes.iter().sum::<f64>() <= 0.0
    {
        return None;
    }
    let mut pattern: Vec<f32> = dashes.iter().map(|dash| *dash as f32).collect();
    if pattern.len() % 2 == 1 {
        pattern.extend_from_within(..);
    }
    tiny_skia::StrokeDash::new(pattern, 0.0)
}

/// A mask the size of `surface` that is the inside (or outside, when
/// `invert`) of `path`, further limited by `clip`.
fn path_mask(
    surface: &Surface,
    clip: Option<&Mask>,
    path: &tiny_skia::Path,
    rule: tiny_skia::FillRule,
    transform: Transform,
    invert: bool,
) -> Option<Mask> {
    let mut mask = Mask::new(surface.pixmap.width(), surface.pixmap.height())?;
    mask.fill_path(path, rule, true, transform);
    limit_mask(&mut mask, clip, invert);
    Some(mask)
}

/// A mask the size of `surface` that is the inside (or outside, when
/// `invert`) of a shape's filled area, further limited by `clip`. `None`
/// when the shape has no area.
pub(crate) fn shape_mask(
    surface: &Surface,
    clip: Option<&Mask>,
    regions: &[Region],
    transform: Transform,
    invert: bool,
) -> Option<Mask> {
    if regions.is_empty() {
        return None;
    }
    let mut mask = Mask::new(surface.pixmap.width(), surface.pixmap.height())?;
    fill_regions_mask(&mut mask, regions, transform);
    limit_mask(&mut mask, clip, invert);
    Some(mask)
}

/// Adds a shape's filled area to `mask`.
pub(crate) fn fill_regions_mask(mask: &mut Mask, regions: &[Region], transform: Transform) {
    for region in regions {
        mask.fill_path(
            &region.path,
            to_skia_fill_rule(region.rule),
            true,
            transform,
        );
    }
}

/// Inverts `mask` when asked, then keeps only what `clip` lets through.
fn limit_mask(mask: &mut Mask, clip: Option<&Mask>, invert: bool) {
    if invert {
        mask.invert();
    }
    if let Some(clip) = clip {
        for (value, limit) in mask.data_mut().iter_mut().zip(clip.data()) {
            *value = mul_u8(*value, *limit);
        }
    }
}

/// Composites a layer surface onto a surface with opacity, blend mode and
/// an optional mask (the size of `surface`).
/// The blurred coverage of a node's shadows, in the order its effects list
/// them; see [`Painter::shadows`].
#[derive(Default)]
struct Shadows<'n> {
    drop: Vec<(&'n Shadow, Vec<u8>)>,
    inner: Vec<(&'n Shadow, Vec<u8>)>,
}

/// Builds a layer in `result` from its `content`: the drop shadows beneath
/// it, the content, what `grain` adds to it (noise), then the inner shadows
/// inside it.
fn compose_shadowed(
    result: &mut Pixmap,
    content: &Pixmap,
    content_alpha: &[u8],
    shadows: &Shadows,
    grain: impl FnOnce(&mut Pixmap),
) {
    let (width, height) = (result.width(), result.height());
    for (shadow, plane) in &shadows.drop {
        let mut alpha = plane.clone();
        if !shadow.show_behind {
            for (value, cover) in alpha.iter_mut().zip(content_alpha) {
                *value = mul_u8(*value, 255 - cover);
            }
        }
        composite_pixmap(
            result,
            &colorize(&alpha, width, height, shadow),
            shadow.blend_mode,
        );
    }
    composite_pixmap(result, content, BlendMode::Normal);
    grain(result);
    for (shadow, plane) in &shadows.inner {
        let mut alpha = plane.clone();
        for (value, cover) in alpha.iter_mut().zip(content_alpha) {
            *value = mul_u8(*value, *cover);
        }
        composite_pixmap(
            result,
            &colorize(&alpha, width, height, shadow),
            shadow.blend_mode,
        );
    }
}

/// The coverage of each pixel of `pixmap`.
fn alpha_plane(pixmap: &Pixmap) -> Vec<u8> {
    pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .collect()
}

/// Pixels covering `to` (device pixels) scaled up, with linear filtering,
/// from `data`: `channels` bytes a pixel covering `from`, where one pixel
/// is `factor` device pixels wide and pixel `(x, y)` covers the device
/// pixels from `(x, y) * factor`. Outside `from` the source is empty.
fn enlarge(data: &[u8], channels: usize, from: IntRect, to: IntRect, factor: f64) -> Vec<u8> {
    // For each target row or column: the first of the two source pixels it
    // lies between, and the weight (of 256) of the second.
    let taps = |start: i32, count: u32, origin: i32| -> Vec<(i64, u32)> {
        (0..count)
            .map(|index| {
                let center = (f64::from(start) + f64::from(index) + 0.5) / factor - 0.5;
                let first = center.floor();
                let weight = ((center - first) * 256.0).round() as u32;
                (first as i64 - i64::from(origin), weight)
            })
            .collect()
    };
    let columns = taps(to.x(), to.width(), from.x());
    let rows = taps(to.y(), to.height(), from.y());
    let (width, height) = (i64::from(from.width()), i64::from(from.height()));
    let at = |x: i64, y: i64, channel: usize| -> u32 {
        if (0..width).contains(&x) && (0..height).contains(&y) {
            u32::from(data[(y * width + x) as usize * channels + channel])
        } else {
            0
        }
    };
    let mut out = Vec::with_capacity(columns.len() * rows.len() * channels);
    for (y, down) in &rows {
        for (x, across) in &columns {
            for channel in 0..channels {
                let top = at(*x, *y, channel) * (256 - across) + at(x + 1, *y, channel) * across;
                let bottom =
                    at(*x, y + 1, channel) * (256 - across) + at(x + 1, y + 1, channel) * across;
                out.push(((top * (256 - down) + bottom * down + (1 << 15)) >> 16) as u8);
            }
        }
    }
    out
}

fn composite(
    surface: &mut Surface,
    layer: &Pixmap,
    origin: (i32, i32),
    opacity: f64,
    blend: BlendMode,
    clip: Option<&Mask>,
) {
    let (mut dx, mut dy) = (origin.0 - surface.origin.0, origin.1 - surface.origin.1);
    // The rasterizer paints one column or row too many when a pixmap is
    // placed at a negative offset, so only the part on the surface is drawn.
    let cropped;
    let mut layer = layer;
    if dx < 0 || dy < 0 {
        let (left, top) = ((-dx).max(0), (-dy).max(0));
        let Some(visible) = IntRect::from_xywh(
            left,
            top,
            (layer.width() as i32 - left).max(0) as u32,
            (layer.height() as i32 - top).max(0) as u32,
        ) else {
            return;
        };
        let Some(part) = layer.clone_rect(visible) else {
            return;
        };
        cropped = part;
        layer = &cropped;
        dx = dx.max(0);
        dy = dy.max(0);
    }
    let opacity = opacity.clamp(0.0, 1.0) as f32;
    if blend == BlendMode::PlusDarker {
        let Some(mut placed) = Pixmap::new(surface.pixmap.width(), surface.pixmap.height()) else {
            return;
        };
        let paint = PixmapPaint {
            opacity,
            ..Default::default()
        };
        placed.draw_pixmap(dx, dy, layer.as_ref(), &paint, Transform::identity(), clip);
        plus_darker(&mut surface.pixmap, &placed);
        return;
    }
    let paint = PixmapPaint {
        opacity,
        blend_mode: skia_blend(blend),
        quality: tiny_skia::FilterQuality::Nearest,
    };
    surface
        .pixmap
        .draw_pixmap(dx, dy, layer.as_ref(), &paint, Transform::identity(), clip);
}

/// Composites `source` onto `target` (same size, same place).
fn composite_pixmap(target: &mut Pixmap, source: &Pixmap, blend: BlendMode) {
    if matches!(blend, BlendMode::Normal | BlendMode::PassThrough) {
        over(target, source, (0, 0), None);
        return;
    }
    if blend == BlendMode::PlusDarker {
        plus_darker(target, source);
        return;
    }
    let paint = PixmapPaint {
        blend_mode: skia_blend(blend),
        ..Default::default()
    };
    target.draw_pixmap(0, 0, source.as_ref(), &paint, Transform::identity(), None);
}

/// A shadow-colored pixmap whose coverage is `alpha`.
fn colorize(alpha: &[u8], width: u32, height: u32, shadow: &Shadow) -> Pixmap {
    let mut pixmap = Pixmap::new(width, height).expect("layer sizes are valid");
    let color = shadow.color;
    let premultiplied = [color.r, color.g, color.b].map(|channel| mul_u8(channel, color.a));
    for (pixel, coverage) in pixmap
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(alpha)
    {
        for (channel, value) in pixel.iter_mut().zip(premultiplied) {
            *channel = mul_u8(value, *coverage);
        }
        pixel[3] = mul_u8(color.a, *coverage);
    }
    pixmap
}

/// `a × b / 255`, rounded.
fn mul_u8(a: u8, b: u8) -> u8 {
    let product = u16::from(a) * u16::from(b) + 128;
    ((product + (product >> 8)) >> 8) as u8
}

/// Composites premultiplied `source` over `target`, with the source's
/// top-left corner at `offset` in the target, keeping only what `coverage`
/// (the target's size) lets through. Written out because it runs for every
/// tile of a gesture and the general pipeline is several times slower.
pub(crate) fn over(
    target: &mut Pixmap,
    source: &Pixmap,
    offset: (i32, i32),
    coverage: Option<&Mask>,
) {
    let (target_width, target_height) = (target.width() as i32, target.height() as i32);
    let (source_width, source_height) = (source.width() as i32, source.height() as i32);
    let (x0, y0) = (offset.0.max(0), offset.1.max(0));
    let x1 = (offset.0 + source_width).min(target_width);
    let y1 = (offset.1 + source_height).min(target_height);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let source_data = source.data();
    let coverage = coverage.map(Mask::data);
    let target_data = target.data_mut();
    for y in y0..y1 {
        for x in x0..x1 {
            let from = (((y - offset.1) * source_width + (x - offset.0)) * 4) as usize;
            let at = (y * target_width + x) as usize;
            let amount = coverage.map_or(255, |coverage| coverage[at]);
            let alpha = source_data[from + 3];
            if alpha == 0 || amount == 0 {
                continue;
            }
            let to = at * 4;
            if alpha == 255 && amount == 255 {
                target_data[to..to + 4].copy_from_slice(&source_data[from..from + 4]);
                continue;
            }
            let alpha = mul_u8(alpha, amount);
            let keep = 255 - alpha;
            for channel in 0..4 {
                let value = mul_u8(source_data[from + channel], amount);
                target_data[to + channel] =
                    value.saturating_add(mul_u8(target_data[to + channel], keep));
            }
        }
    }
}
