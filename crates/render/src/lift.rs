//! Lifting: while consecutive changes touch only the same few sibling layers
//! (a drag, a resize, a scrubbed property), the canvas caches what is drawn
//! beneath and above those layers and redraws only the lifted layers, or,
//! when they only moved, reuses their pixels shifted by the move. A tile is
//! then a composition of three cached rasters instead of a redraw of
//! everything under it.
//!
//! Lifting is only used where it is exact: the lifted layers' ancestors must
//! draw straight onto the page (no opacity, effects or isolated blending),
//! nothing may mask them, and nothing in the lifted layers may read what is
//! beneath them (blend modes, background blurs). Anywhere else, tiles are
//! drawn normally.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use kurbo::{Affine, Rect, Vec2};
use misketch_core::{BlendMode, Change, Document, NodeId, NodeKind, Op};
use tiny_skia::{IntRect, Mask, Pixmap};

use crate::canvas::{Snapshot, TILE_SIZE};
use crate::draw::{Painter, Side, Split, Surface, fill_regions_mask, over};
use crate::geometry::{overlaps, to_skia_transform};
use crate::images::ImageCache;
use crate::render_region;

/// A raster made once and shared by the threads that need it; `None` when
/// nothing is painted there.
type Slot<T = Pixmap> = Arc<OnceLock<Option<Arc<T>>>>;

/// An ongoing lift. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Lift {
    base: Arc<Base>,
    sprite: Arc<Sprite>,
}

/// What stays fixed while layers are lifted: everything else on the page.
struct Base {
    page: NodeId,
    /// The lifted layers, in drawing order.
    roots: Vec<NodeId>,
    beneath: Split,
    above: Split,
    /// The page as it is apart from the lifted layers.
    snapshot: Arc<Snapshot>,
    /// Page areas of layers drawn between lifted ones, where composing
    /// would put them in the wrong order.
    tangled: Vec<Rect>,
    /// Cached beneath and above tiles by side, zoom level and position.
    layers: Mutex<HashMap<(Side, u64, i32, i32), Slot>>,
    /// Cached ancestor clipping by zoom level and tile position.
    clips: Mutex<HashMap<(u64, i32, i32), Slot<Mask>>>,
}

/// The lifted layers drawn from one snapshot, by tile.
struct Sprite {
    snapshot: Arc<Snapshot>,
    tiles: Mutex<HashMap<(u64, i32, i32), Slot>>,
}

/// Follows lifting across changes.
#[derive(Default)]
pub(crate) struct Lifting {
    current: Option<Lift>,
    /// The layers the previous change touched, to recognize a gesture.
    previous: Option<Vec<NodeId>>,
}

impl Lifting {
    /// The lift in effect, if any.
    pub(crate) fn current(&self) -> Option<&Lift> {
        self.current.as_ref()
    }

    /// Stops lifting (for changes that redraw everything).
    pub(crate) fn stop(&mut self) {
        self.current = None;
        self.previous = None;
    }

    /// Updates lifting for `change`, which turned `old` into `new`.
    pub(crate) fn follow(
        &mut self,
        old: &Snapshot,
        new: &Arc<Snapshot>,
        change: &Change,
        images: &ImageCache,
    ) {
        let touched = change.touched();
        let roots = lifted_roots(new, change);
        if let Some(lift) = self.current.take() {
            let inside = touched.iter().all(|id| {
                std::iter::once(*id)
                    .chain(new.document.ancestors(*id))
                    .any(|id| lift.base.roots.contains(&id))
            });
            if inside
                && lift
                    .base
                    .roots
                    .iter()
                    .all(|root| new.document.contains(*root))
                && eligible(new, &lift.base.roots, images)
            {
                let moved_only = moved_only(old, new, change, &lift.base.roots)
                    && same_offsets(
                        &lift.sprite.snapshot.document,
                        &new.document,
                        &lift.base.roots,
                    );
                self.current = Some(if moved_only {
                    lift
                } else {
                    Lift {
                        sprite: Arc::new(Sprite::new(new.clone())),
                        base: lift.base,
                    }
                });
                self.previous = roots;
                return;
            }
        }
        if let Some(roots) = &roots
            && self.previous.as_ref() == Some(roots)
            && eligible(new, roots, images)
        {
            self.current = Base::new(new, roots.clone()).map(|base| Lift {
                base: Arc::new(base),
                sprite: Arc::new(Sprite::new(new.clone())),
            });
        }
        self.previous = roots;
    }
}

impl Lift {
    /// Whether a tile of `page` showing `area` (page coordinates) can be
    /// composed from the lift's rasters.
    /// Whether the cached parts of tile `(x, y)` at `scale` are drawn, so
    /// composing it is cheap.
    pub(crate) fn prepared(&self, scale: f64, x: i32, y: i32) -> bool {
        let layers = self
            .base
            .layers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        [Side::Beneath, Side::Above].iter().all(|side| {
            layers
                .get(&(*side, scale.to_bits(), x, y))
                .is_some_and(|slot| slot.get().is_some())
        })
    }

    /// Draws the cached parts of tile `(x, y)` at `scale` ahead of use.
    pub(crate) fn prepare(&self, images: &ImageCache, scale: f64, x: i32, y: i32) {
        self.base.layer(Side::Beneath, images, scale, x, y);
        self.base.layer(Side::Above, images, scale, x, y);
    }

    pub(crate) fn composes(&self, page: NodeId, area: Rect) -> bool {
        page == self.base.page
            && !self
                .base
                .tangled
                .iter()
                .any(|tangled| overlaps(*tangled, area))
    }

    /// The tile at grid position `(x, y)` and `scale` device pixels per page
    /// pixel, with the lifted layers where `current` has them. Also returns
    /// whether the result is exact: moves by fractions of a device pixel are
    /// rounded, and need a real redraw once things settle.
    pub(crate) fn compose(
        &self,
        current: &Document,
        images: &ImageCache,
        scale: f64,
        x: i32,
        y: i32,
    ) -> Option<(Pixmap, bool)> {
        let tile = TILE_SIZE as i32;
        let level = scale.to_bits();
        let beneath = self.base.layer(Side::Beneath, images, scale, x, y);
        let above = self.base.layer(Side::Above, images, scale, x, y);
        let mut pixmap = match beneath {
            Some(beneath) => beneath.as_ref().clone(),
            None => Pixmap::new(TILE_SIZE, TILE_SIZE)?,
        };

        let root = self.base.roots[0];
        let moved = current.world_transform(root).translation()
            - self
                .sprite
                .snapshot
                .document
                .world_transform(root)
                .translation();
        let offset = moved * scale;
        let shift = Vec2::new(offset.x.round(), offset.y.round());
        let exact = (offset - shift).hypot() < 1e-3;
        let (shift_x, shift_y) = (shift.x as i32, shift.y as i32);

        let clip = self.base.clip(scale, x, y);
        // Sprite tiles under this tile once moved back by the shift.
        let left = x * tile - shift_x;
        let top = y * tile - shift_y;
        for sprite_y in top.div_euclid(tile)..=(top + tile - 1).div_euclid(tile) {
            for sprite_x in left.div_euclid(tile)..=(left + tile - 1).div_euclid(tile) {
                let Some(piece) =
                    self.sprite
                        .tile(&self.base.roots, images, level, sprite_x, sprite_y)
                else {
                    continue;
                };
                over(
                    &mut pixmap,
                    &piece,
                    (
                        sprite_x * tile + shift_x - x * tile,
                        sprite_y * tile + shift_y - y * tile,
                    ),
                    clip.as_deref(),
                );
            }
        }
        if let Some(above) = above {
            over(&mut pixmap, &above, (0, 0), None);
        }
        Some((pixmap, exact))
    }
}

impl Base {
    fn new(snapshot: &Arc<Snapshot>, roots: Vec<NodeId>) -> Option<Self> {
        let document = &snapshot.document;
        let parent = document.parent(roots[0])?;
        let page = document.page_of(parent)?;
        let lifted: HashSet<NodeId> = roots.iter().copied().collect();
        let path: HashSet<NodeId> = std::iter::once(parent)
            .chain(document.ancestors(parent))
            .collect();
        let indexes: Vec<usize> = roots
            .iter()
            .filter_map(|root| snapshot.scene.child_index(document, *root))
            .collect();
        let (first, last) = (*indexes.iter().min()?, *indexes.iter().max()?);
        let tangled = document.children(parent)[first..=last]
            .iter()
            .filter(|id| !lifted.contains(id))
            .filter_map(|id| snapshot.scene.page_bounds(document, *id))
            .collect();
        let split = |side| Split {
            lifted: lifted.clone(),
            path: path.clone(),
            side,
        };
        Some(Self {
            page,
            roots,
            beneath: split(Side::Beneath),
            above: split(Side::Above),
            snapshot: snapshot.clone(),
            tangled,
            layers: Mutex::new(HashMap::new()),
            clips: Mutex::new(HashMap::new()),
        })
    }

    /// The beneath or above part of a tile, drawn on first use.
    fn layer(
        &self,
        side: Side,
        images: &ImageCache,
        scale: f64,
        x: i32,
        y: i32,
    ) -> Option<Arc<Pixmap>> {
        let slot = {
            let mut layers = self
                .layers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            layers
                .entry((side, scale.to_bits(), x, y))
                .or_default()
                .clone()
        };
        slot.get_or_init(|| {
            let split = if side == Side::Beneath {
                &self.beneath
            } else {
                &self.above
            };
            let painter =
                Painter::new(&self.snapshot.document, &self.snapshot.scene, images, scale)
                    .sharing_layers()
                    .split(split);
            let offset = Vec2::new(f64::from(x), f64::from(y)) * f64::from(TILE_SIZE);
            let page_to_device = Affine::translate(-offset) * Affine::scale(scale);
            let rect = IntRect::from_xywh(0, 0, TILE_SIZE, TILE_SIZE)?;
            render_region(&painter, self.page, page_to_device, rect).and_then(painted)
        })
        .clone()
    }

    /// The clipping the lifted layers' ancestors apply, over a tile; `None`
    /// when nothing clips there.
    fn clip(&self, scale: f64, x: i32, y: i32) -> Option<Arc<Mask>> {
        let slot = {
            let mut clips = self
                .clips
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            clips.entry((scale.to_bits(), x, y)).or_default().clone()
        };
        slot.get_or_init(|| self.draw_clip(scale, x, y).map(Arc::new))
            .clone()
    }

    fn draw_clip(&self, scale: f64, x: i32, y: i32) -> Option<Mask> {
        let document = &self.snapshot.document;
        let offset = Vec2::new(f64::from(x), f64::from(y)) * f64::from(TILE_SIZE);
        let page_to_device = Affine::translate(-offset) * Affine::scale(scale);
        let mut mask: Option<Mask> = None;
        let parent = document.parent(self.roots[0])?;
        for ancestor in std::iter::once(parent).chain(document.ancestors(parent)) {
            let (Some(node), Some(entry)) =
                (document.node(ancestor), self.snapshot.scene.get(ancestor))
            else {
                continue;
            };
            if !node.clips_content || node.kind == NodeKind::Page {
                continue;
            }
            if entry.shape.regions.is_empty() {
                continue;
            }
            let transform = to_skia_transform(page_to_device * document.world_transform(ancestor));
            let mut region = Mask::new(TILE_SIZE, TILE_SIZE)?;
            fill_regions_mask(&mut region, &entry.shape.regions, transform);
            match &mut mask {
                Some(mask) => {
                    for (value, limit) in mask.data_mut().iter_mut().zip(region.data()) {
                        *value = ((u16::from(*value) * u16::from(*limit) + 127) / 255) as u8;
                    }
                }
                None => mask = Some(region),
            }
        }
        mask.filter(|mask| mask.data().iter().any(|coverage| *coverage != 255))
    }
}

impl Sprite {
    fn new(snapshot: Arc<Snapshot>) -> Self {
        Self {
            snapshot,
            tiles: Mutex::new(HashMap::new()),
        }
    }

    /// The lifted layers over one tile of the sprite snapshot's device
    /// space, drawn on first use.
    fn tile(
        &self,
        roots: &[NodeId],
        images: &ImageCache,
        level: u64,
        x: i32,
        y: i32,
    ) -> Option<Arc<Pixmap>> {
        let slot = {
            let mut tiles = self
                .tiles
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            tiles.entry((level, x, y)).or_default().clone()
        };
        slot.get_or_init(|| {
            let scale = f64::from_bits(level);
            let painter =
                Painter::new(&self.snapshot.document, &self.snapshot.scene, images, scale)
                    .sharing_layers();
            let tile = TILE_SIZE as i32;
            let mut surface = Surface::new(IntRect::from_xywh(
                x * tile,
                y * tile,
                TILE_SIZE,
                TILE_SIZE,
            )?)?;
            for root in roots {
                painter.draw_root(*root, Affine::scale(scale), &mut surface);
            }
            painted(surface.pixmap)
        })
        .clone()
    }
}

/// The layers a change acts on, without those inside another one, in
/// drawing order; `None` unless the change only edits properties of
/// existing siblings.
fn lifted_roots(snapshot: &Snapshot, change: &Change) -> Option<Vec<NodeId>> {
    let document = &snapshot.document;
    if change
        .ops()
        .iter()
        .any(|op| !matches!(op, Op::Patch { .. }))
    {
        return None;
    }
    let touched = change.touched();
    let roots: HashSet<NodeId> = touched
        .iter()
        .copied()
        .filter(|id| {
            !document
                .ancestors(*id)
                .any(|ancestor| touched.contains(&ancestor))
        })
        .collect();
    let parent = document.parent(*roots.iter().next()?)?;
    if roots
        .iter()
        .any(|root| document.parent(*root) != Some(parent))
    {
        return None;
    }
    let mut roots: Vec<NodeId> = roots.into_iter().collect();
    roots.sort_by_key(|root| snapshot.scene.drawing_position(document, *root));
    Some(roots)
}

/// Whether `change` only moved the lifted layers, without turning or
/// resizing them.
fn moved_only(old: &Snapshot, new: &Snapshot, change: &Change, roots: &[NodeId]) -> bool {
    change.ops().iter().all(|op| match op {
        Op::Patch { id, patch } => {
            roots.contains(id)
                && patch.fields() == ["transform"]
                && match (old.document.node(*id), new.document.node(*id)) {
                    (Some(before), Some(after)) => {
                        let linear = |transform: Affine| {
                            let [a, b, c, d, ..] = transform.as_coeffs();
                            [a, b, c, d]
                        };
                        linear(before.transform) == linear(after.transform)
                    }
                    _ => false,
                }
        }
        _ => false,
    })
}

/// Whether every lifted layer moved by the same page offset between two
/// documents, so one shifted raster shows them all.
fn same_offsets(before: &Document, after: &Document, roots: &[NodeId]) -> bool {
    let offset = |root: NodeId| {
        after.world_transform(root).translation() - before.world_transform(root).translation()
    };
    let first = offset(roots[0]);
    roots
        .iter()
        .all(|root| (offset(*root) - first).hypot() < 1e-9)
}

/// Whether drawing `roots` separately from the rest of their page gives the
/// same pixels as drawing the page.
fn eligible(snapshot: &Snapshot, roots: &[NodeId], images: &ImageCache) -> bool {
    let document = &snapshot.document;
    let Some(parent) = roots.first().and_then(|root| document.parent(*root)) else {
        return false;
    };
    let Some(page) = document.page_of(parent) else {
        return false;
    };
    // Background blurs read what is beneath them, which a split page lacks.
    if snapshot.scene.backdrop_reach(document, page) > 0.0 {
        return false;
    }
    let painter = Painter::new(document, &snapshot.scene, images, 1.0);
    let ancestors: Vec<NodeId> = std::iter::once(parent)
        .chain(document.ancestors(parent))
        .take_while(|id| *id != page)
        .collect();
    let ancestors_direct = ancestors.iter().all(|id| {
        painter.draws_directly(*id)
            && document.node(*id).is_some_and(|node| {
                !node.clips_content
                    || snapshot
                        .scene
                        .get(*id)
                        .is_some_and(|entry| !entry.shape.regions.is_empty())
            })
    });
    let masked = roots
        .iter()
        .chain(&ancestors)
        .any(|id| snapshot.scene.masked(document, *id));
    let self_contained = roots.iter().all(|root| {
        std::iter::once(*root)
            .chain(document.descendants(*root))
            .all(|id| {
                document.node(id).is_some_and(|node| {
                    matches!(node.blend_mode, BlendMode::PassThrough | BlendMode::Normal)
                        && node.fills.iter().chain(&node.strokes).all(|paint| {
                            matches!(paint.blend_mode, BlendMode::PassThrough | BlendMode::Normal)
                        })
                })
            })
            && document.node(*root).is_some_and(|node| node.mask.is_none())
    });
    ancestors_direct && !masked && self_contained
}

/// The pixmap, unless nothing is painted on it.
fn painted(pixmap: Pixmap) -> Option<Arc<Pixmap>> {
    pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .any(|pixel| pixel[3] != 0)
        .then(|| Arc::new(pixmap))
}
