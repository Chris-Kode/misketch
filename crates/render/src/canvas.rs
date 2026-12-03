//! The interactive canvas: raster tiles drawn on background threads from
//! document snapshots, served to the client without ever waiting.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use kurbo::{Affine, Point, Rect, Vec2};
use misketch_core::{Change, Color, Document, NodeId};
use tiny_skia::IntRect;

use crate::draw::{Painter, page_background};
use crate::geometry::overlaps;
use crate::image::TileImage;
use crate::images::ImageCache;
use crate::lift::{Lift, Lifting};
use crate::scene::{Damage, EVERYWHERE, Scene};
use crate::{Renderer, render_region};

/// Edge length of a tile in device pixels.
pub(crate) const TILE_SIZE: u32 = 256;
/// Memory kept for tiles, visible or not.
const TILE_BUDGET_BYTES: usize = 384 * 1024 * 1024;
/// Tiles drawn ahead around the viewport, in tiles.
const PREFETCH_RING: i32 = 1;
/// How many cached zoom levels may stand in for a missing tile.
const FALLBACK_LEVELS: usize = 4;
/// Tiles a frame brings in that the client did not show the frame before
/// (redrawn tiles replacing shown ones aside), until the client says how
/// long its uploads take: each costs it an upload on its UI thread.
const NEW_TILES_PER_FRAME: usize = 4;
/// The most a frame brings in, however quick the client's uploads are.
const MOST_NEW_TILES_PER_FRAME: usize = 8;
/// Time the uploads of one frame should fit in.
const UPLOAD_TIME: Duration = Duration::from_millis(2);
/// Frames a tile's spare upload copy is kept for once the tile is no
/// longer in or next to the view, if the client does not take it.
const SPARE_FRAMES: u64 = 30;

/// What the canvas shows this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// The page shown.
    pub page: NodeId,
    /// Zoom: logical pixels per page pixel (1.0 is 100%).
    pub zoom: f64,
    /// The page point at the viewport's top-left corner.
    pub origin: Point,
    /// Width of the viewport in device pixels.
    pub width: u32,
    /// Height of the viewport in device pixels.
    pub height: u32,
    /// Device pixels per logical pixel (2.0 on most high-density displays).
    pub scale_factor: f64,
}

impl Viewport {
    /// Device pixels per page pixel.
    fn device_scale(&self) -> f64 {
        let scale = self.zoom * self.scale_factor;
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        }
    }
}

/// Identifies one tile's pixels. A tile that is drawn again gets a new id,
/// so a client can keep GPU textures keyed by id and drop ids it no longer
/// receives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId(pub u64);

/// A tile to paint.
#[derive(Clone, Debug)]
pub struct Tile {
    /// Stable for as long as these pixels are current.
    pub id: TileId,
    /// The pixels, ready to upload.
    pub image: Arc<TileImage>,
    /// Where to paint the image, in device pixels relative to the viewport's
    /// top-left corner. Tiles at the current zoom land on whole pixels and
    /// match the image size; tiles from another zoom, shown until sharper
    /// ones arrive, are scaled to fit (paint them with linear filtering).
    pub destination: Rect,
}

/// Everything to paint for one viewport, in order.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    /// Paint first: the page's canvas color, for areas no tile covers yet.
    pub background: Option<Color>,
    /// Tiles in painting order: coarse stand-ins first, sharp tiles last.
    /// Tiles include the page background, so they cover what is beneath
    /// them.
    pub tiles: Vec<Tile>,
    /// Whether better tiles for this viewport are still being drawn. The
    /// ready callback fires as they arrive; ask for a new frame then.
    pub pending: bool,
}

/// A source of canvas tiles for one document.
///
/// Create it once per open document, tell it about every change with
/// [`Canvas::update`], and ask for a [`Frame`] whenever the canvas paints.
/// Neither call waits for drawing: tiles are drawn on background threads
/// from snapshots of the document, and the `on_ready` callback given to
/// [`Canvas::new`] fires (on a background thread) whenever new tiles are
/// ready, so the client can schedule a repaint.
///
/// Panning reuses tiles. While zooming, tiles from nearby zoom levels stand
/// in, scaled, until tiles at the exact zoom arrive. Changes redraw only the
/// tiles where the changed layers were or are, nearest to the viewport
/// first; until then the previous tiles stay on screen.
pub struct Canvas {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl Canvas {
    /// A canvas for `document`, drawing with `renderer`'s image cache.
    /// `on_ready` is called from background threads when new tiles can be
    /// shown.
    pub fn new(
        renderer: &Renderer,
        document: &Document,
        on_ready: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        // The scene is built on a thread of its own: for large documents it
        // takes long enough to be felt. Until it is in, frames are empty.
        let snapshot = Snapshot {
            document: document.clone(),
            scene: Scene::default(),
            generation: 0,
        };
        let shared = Arc::new(Shared {
            images: renderer.images.clone(),
            on_ready: Box::new(on_ready),
            state: Mutex::new(State {
                snapshot: Arc::new(snapshot),
                tiles: HashMap::new(),
                queue: VecDeque::new(),
                in_flight: HashMap::new(),
                damage_log: Vec::new(),
                viewport: None,
                previous_scale: None,
                clock: 0,
                bytes: 0,
                next_id: 0,
                lifting: Lifting::default(),
                loading: Some(Vec::new()),
                warm: Vec::new(),
                spares: Vec::new(),
                unspared: Vec::new(),
                sparing: HashSet::new(),
                discarded: Discarded::default(),
                new_tiles: NEW_TILES_PER_FRAME,
                brought_in: 0,
                upload_cost: None,
                shutdown: false,
            }),
            work: Condvar::new(),
        });
        // Two cores stay free: one for the thread that paints the window,
        // one for the system compositing it. With every core drawing tiles,
        // waking the drawing threads cost the painting thread whole frames.
        let threads = std::thread::available_parallelism()
            .map_or(2, |count| count.get())
            .saturating_sub(2)
            .clamp(1, 8);
        let workers = (0..threads)
            .map(|index| {
                let shared = shared.clone();
                std::thread::Builder::new()
                    .name(format!("misketch-tiles-{index}"))
                    .spawn(move || shared.work())
                    .expect("spawning a tile thread")
            })
            .collect();
        let loader = shared.clone();
        let base = document.clone();
        std::thread::Builder::new()
            .name("misketch-scene".to_owned())
            .spawn(move || loader.load(base))
            .expect("spawning the scene thread");
        Self { shared, workers }
    }

    /// Tells the canvas that `document` is the result of `change`. Tiles
    /// where the changed layers were or now are get redrawn; the rest stay.
    ///
    /// Pass every change in order. A document that differs in other ways
    /// (another file) needs a new canvas.
    pub fn update(&mut self, document: &Document, change: &Change) {
        if change.is_empty() {
            return;
        }
        let previous = {
            let mut state = self.shared.lock();
            if let Some(pending) = &mut state.loading {
                pending.push((document.clone(), change.clone()));
                return;
            }
            state.refresh_fonts();
            state.snapshot.clone()
        };
        // Updating the scene is most of the work of a change to hundreds
        // of layers, and the tile threads need the lock to hand in every
        // tile: it is done without the lock. Once loading is over only the
        // canvas's owner replaces the snapshot, so it is still `previous`
        // when the lock is taken again.
        let mut scene = previous.scene.clone();
        let damage = scene.update(&previous.document, document, change);
        let mut state = self.shared.lock();
        state.replace_snapshot(document.clone(), scene, damage);
        let current = state.snapshot.clone();
        state
            .lifting
            .follow(&previous, &current, change, &self.shared.images);
        state.plan();
        drop(state);
        self.shared.work.notify_all();
    }

    /// Tells the canvas that the client spent `elapsed` uploading the
    /// tiles new in the last [`Canvas::frame`]. Later frames then bring in
    /// as many new tiles as fit in two milliseconds at that pace: one on a
    /// machine with slow uploads, up to eight on a fast one. Without these
    /// reports every frame brings in at most four.
    pub fn uploads_took(&mut self, elapsed: Duration) {
        self.shared.lock().learn_upload_cost(elapsed);
    }

    /// The tiles to paint for `viewport` right now. Never waits.
    pub fn frame(&mut self, viewport: &Viewport) -> Frame {
        let mut state = self.shared.lock();
        state.refresh_fonts();
        let scale = viewport.device_scale();
        let settled = state.previous_scale == Some(scale);
        state.previous_scale = Some(scale);
        state.viewport = Some(Settled {
            viewport: *viewport,
            settled,
        });
        state.clock += 1;
        let composed = state.compose(viewport);
        state.plan();
        state.release_spares();
        state.evict();
        drop(state);
        self.shared.work.notify_all();
        if composed.held_back {
            // The held tiles are ready: ask for the next frame now.
            (self.shared.on_ready)();
        }
        composed.frame
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.shared.lock().shutdown = true;
        self.shared.work.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// A consistent document state that workers draw from.
pub(crate) struct Snapshot {
    pub document: Document,
    pub scene: Scene,
    pub generation: u64,
}

/// A tile position: a page, a zoom level (device pixels per page pixel) and
/// grid coordinates at that level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct TileKey {
    page: NodeId,
    level: u64,
    x: i32,
    y: i32,
}

impl TileKey {
    fn scale(&self) -> f64 {
        f64::from_bits(self.level)
    }

    /// Whether pixels of this tile may show `damage`, anti-aliasing included.
    fn touches(&self, damage: &Damage) -> bool {
        let pixel = 1.0 / self.scale();
        self.page == damage.page && overlaps(self.page_rect().inflate(pixel, pixel), damage.area)
    }

    /// The tiles at `level` that together cover this tile's area.
    fn covering(&self, level: u64) -> Vec<TileKey> {
        if level == self.level {
            return vec![*self];
        }
        let area = self.page_rect();
        let size = f64::from(TILE_SIZE) / f64::from_bits(level);
        // Shared edges must not count the neighbor beyond them.
        const EDGE: f64 = 1e-9;
        let x0 = (area.x0 / size + EDGE).floor() as i32;
        let y0 = (area.y0 / size + EDGE).floor() as i32;
        let x1 = ((area.x1 / size - EDGE).ceil() as i32 - 1).max(x0);
        let y1 = ((area.y1 / size - EDGE).ceil() as i32 - 1).max(y0);
        (y0..=y1)
            .flat_map(|y| {
                (x0..=x1).map(move |x| TileKey {
                    page: self.page,
                    level,
                    x,
                    y,
                })
            })
            .collect()
    }

    /// The page area the tile shows.
    fn page_rect(&self) -> Rect {
        let size = f64::from(TILE_SIZE) / self.scale();
        Rect::new(
            f64::from(self.x) * size,
            f64::from(self.y) * size,
            f64::from(self.x + 1) * size,
            f64::from(self.y + 1) * size,
        )
    }
}

struct CachedTile {
    id: TileId,
    image: Arc<TileImage>,
    /// The document changed under the tile; it needs redrawing.
    stale: bool,
    /// Composed from lifted layers moved by a rounded amount; it needs an
    /// exact redraw once nothing more urgent is left.
    approximate: bool,
    last_used: u64,
    /// The frame (clock) that last showed the tile, or 0 if none has.
    shown: u64,
    /// Replaces a tile the client showed in the last frame: it must not
    /// wait for an upload budget.
    replaces_shown: bool,
    /// Bytes counted for the image's spare upload copy, and the frame it
    /// was counted in.
    spare: Option<(usize, u64)>,
}

impl CachedTile {
    /// Memory the tile holds, as counted against the budget.
    fn bytes(&self) -> usize {
        tile_bytes(&self.image) + self.spare.map_or(0, |(bytes, _)| bytes)
    }

    /// Whether the client showed the tile in the frame before `clock`, so
    /// it still has it uploaded.
    fn uploaded(&self, clock: u64) -> bool {
        self.shown != 0 && self.shown + 1 >= clock
    }
}

/// The last viewport and whether its zoom had stopped changing.
#[derive(Clone, Copy)]
struct Settled {
    viewport: Viewport,
    settled: bool,
}

struct State {
    snapshot: Arc<Snapshot>,
    tiles: HashMap<TileKey, CachedTile>,
    queue: VecDeque<TileKey>,
    /// Tiles being drawn, with the generation they are drawn from.
    in_flight: HashMap<TileKey, u64>,
    /// Damage since the oldest drawing in flight started, to tell whether a
    /// finished tile is already out of date.
    damage_log: Vec<(u64, Damage)>,
    viewport: Option<Settled>,
    previous_scale: Option<f64>,
    clock: u64,
    bytes: usize,
    next_id: u64,
    lifting: Lifting,
    /// While the first scene is being built: the changes that arrived
    /// meanwhile, each with the document it produced.
    loading: Option<Vec<(Document, Change)>>,
    /// Tiles drawn normally during a lift, whose lift parts are prepared
    /// when there is nothing more urgent, so later changes compose them.
    warm: Vec<TileKey>,
    /// Tiles whose images hold a spare upload copy.
    spares: Vec<TileKey>,
    /// Cached tiles in or next to the view that the client would have to
    /// copy to show: their spare copies are made when no tile is waiting
    /// to be drawn.
    unspared: Vec<TileKey>,
    /// Tiles whose spare copy is being made.
    sparing: HashSet<TileKey>,
    discarded: Discarded,
    /// New tiles a frame may bring in, and how many the last one did.
    new_tiles: usize,
    brought_in: usize,
    /// What the client's upload of one tile costs, as last reported.
    upload_cost: Option<Duration>,
    shutdown: bool,
}

impl State {
    /// The tiles covering the viewport at the exact zoom, nearest to the
    /// center first, plus the prefetch ring around them (after).
    fn grid(viewport: &Viewport, scale: f64, ring: i32) -> (Vec<TileKey>, Vec<TileKey>) {
        let tile = f64::from(TILE_SIZE);
        let origin = (viewport.origin.to_vec2() * scale).round();
        let first_x = (origin.x / tile).floor() as i32;
        let first_y = (origin.y / tile).floor() as i32;
        let last_x = ((origin.x + f64::from(viewport.width.max(1)) - 1.0) / tile).floor() as i32;
        let last_y = ((origin.y + f64::from(viewport.height.max(1)) - 1.0) / tile).floor() as i32;
        let center = Vec2::new(
            (origin.x + f64::from(viewport.width) / 2.0) / tile - 0.5,
            (origin.y + f64::from(viewport.height) / 2.0) / tile - 0.5,
        );
        let level = scale.to_bits();
        let key = |x, y| TileKey {
            page: viewport.page,
            level,
            x,
            y,
        };
        let by_distance = |keys: &mut Vec<TileKey>| {
            keys.sort_by(|a, b| {
                let distance = |key: &TileKey| {
                    (Vec2::new(f64::from(key.x), f64::from(key.y)) - center).hypot2()
                };
                distance(a).total_cmp(&distance(b))
            });
        };
        let mut visible = Vec::new();
        let mut around = Vec::new();
        for y in first_y - ring..=last_y + ring {
            for x in first_x - ring..=last_x + ring {
                if (first_x..=last_x).contains(&x) && (first_y..=last_y).contains(&y) {
                    visible.push(key(x, y));
                } else {
                    around.push(key(x, y));
                }
            }
        }
        by_distance(&mut visible);
        by_distance(&mut around);
        (visible, around)
    }

    /// Makes `document` (with its `scene`) the current snapshot and marks
    /// the tiles showing `damage` for redrawing.
    fn replace_snapshot(&mut self, document: Document, scene: Scene, damage: Vec<Damage>) {
        let generation = self.snapshot.generation + 1;
        self.snapshot = Arc::new(Snapshot {
            document,
            scene,
            generation,
        });
        // Dragging many layers damages hundreds of regions on every frame,
        // and most cached tiles are far from all of them: one test against
        // everything that changed on the tile's page settles those.
        let mut reach: HashMap<NodeId, Rect> = HashMap::new();
        for area in &damage {
            reach
                .entry(area.page)
                .and_modify(|all| *all = all.union(area.area))
                .or_insert(area.area);
        }
        for (key, tile) in self.tiles.iter_mut().filter(|(_, tile)| !tile.stale) {
            let near = reach.get(&key.page).is_some_and(|all| {
                key.touches(&Damage {
                    page: key.page,
                    area: *all,
                })
            });
            if near && damage.iter().any(|area| key.touches(area)) {
                tile.stale = true;
            }
        }
        if !self.in_flight.is_empty() {
            self.damage_log
                .extend(damage.into_iter().map(|damage| (generation, damage)));
        }
    }

    /// Reshapes all text when fonts were registered since the snapshot was
    /// made, and redraws everything.
    fn refresh_fonts(&mut self) {
        if self.loading.is_some() || !self.snapshot.scene.fonts_changed() {
            return;
        }
        let document = self.snapshot.document.clone();
        let scene = Scene::build(&document, document.root());
        let damage = document
            .pages()
            .iter()
            .map(|page| Damage {
                page: *page,
                area: EVERYWHERE,
            })
            .collect();
        self.replace_snapshot(document, scene, damage);
        self.lifting.stop();
        self.plan();
    }

    /// Picks the tiles to show for `viewport`: for each part of it, tiles
    /// at the exact zoom, or else from the nearest zoom levels that have
    /// it, nearest painted last. Tiles the client was not shown last frame
    /// each cost it an upload, so a frame brings in only as many of them
    /// as the client uploads quickly ([`Canvas::uploads_took`]), filling gaps before sharpening
    /// stand-ins, nearest to the center first; the rest come in the next
    /// frames, with other levels standing in where they can. Redrawn tiles
    /// replacing what the client shows always come in at once, so edits
    /// never leave a gap.
    fn compose(&mut self, viewport: &Viewport) -> Composed {
        let scale = viewport.device_scale();
        let exact = scale.to_bits();
        let (visible, _) = Self::grid(viewport, scale, 0);
        let origin = (viewport.origin.to_vec2() * scale).round();
        let mut levels: Vec<u64> = self
            .tiles
            .keys()
            .filter(|key| key.page == viewport.page && key.level != exact)
            .map(|key| key.level)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        // Nearest zoom first; prefer sharper levels on ties.
        levels.sort_by(|a, b| {
            let distance = |level: &u64| (f64::from_bits(*level) / scale).ln().abs();
            distance(a).total_cmp(&distance(b)).then(b.cmp(a))
        });
        levels.truncate(FALLBACK_LEVELS);
        levels.insert(0, exact);

        let clock = self.clock;
        let mut budget = self.new_tiles;
        let mut brought_in = 0;
        let mut chosen = HashSet::new();
        let mut by_level: Vec<Vec<TileKey>> = vec![Vec::new(); levels.len()];
        let mut pending = false;
        let mut held_back = false;
        // Gaps first: parts nothing the client has can cover get the
        // budget before parts that only get sharper.
        let mut areas = visible.clone();
        // Cached: the key looks tiles up at every fallback level.
        areas.sort_by_cached_key(|area| {
            levels.iter().any(|level| {
                area.covering(*level).iter().all(|key| {
                    self.tiles
                        .get(key)
                        .is_some_and(|tile| tile.uploaded(clock) || tile.replaces_shown)
                })
            })
        });
        for area in &areas {
            match self.tiles.get(area) {
                Some(tile) => pending |= tile.stale || tile.approximate,
                None => pending = true,
            }
            for (index, level) in levels.iter().enumerate() {
                let mut complete = true;
                for key in area.covering(*level) {
                    let Some(tile) = self.tiles.get_mut(&key) else {
                        complete = false;
                        continue;
                    };
                    if chosen.contains(&key) {
                        continue;
                    }
                    let uploaded = tile.uploaded(clock);
                    if uploaded || tile.replaces_shown || budget > 0 {
                        if !uploaded && !tile.replaces_shown {
                            budget -= 1;
                        }
                        if !uploaded {
                            brought_in += 1;
                        }
                        tile.last_used = clock;
                        tile.shown = clock;
                        tile.replaces_shown = false;
                        chosen.insert(key);
                        by_level[index].push(key);
                    } else {
                        complete = false;
                        held_back = true;
                    }
                }
                if complete {
                    break;
                }
            }
        }
        pending |= held_back || self.in_flight.keys().any(|key| visible.contains(key));
        self.brought_in = brought_in;

        // Farthest level first, so nearer levels paint over it.
        let tiles = by_level
            .iter()
            .rev()
            .flatten()
            .filter_map(|key| {
                let tile = self.tiles.get(key)?;
                let destination = if key.level == exact {
                    Rect::from_origin_size(
                        (
                            f64::from(key.x) * f64::from(TILE_SIZE) - origin.x,
                            f64::from(key.y) * f64::from(TILE_SIZE) - origin.y,
                        ),
                        (f64::from(TILE_SIZE), f64::from(TILE_SIZE)),
                    )
                } else {
                    let page_rect = key.page_rect();
                    Rect::from_points(
                        (page_rect.origin().to_vec2() * scale - origin).to_point(),
                        (Point::new(page_rect.x1, page_rect.y1).to_vec2() * scale - origin)
                            .to_point(),
                    )
                };
                Some(Tile {
                    id: tile.id,
                    image: tile.image.clone(),
                    destination,
                })
            })
            .collect();
        Composed {
            frame: Frame {
                background: page_background(&self.snapshot.document, viewport.page),
                tiles,
                pending,
            },
            held_back,
        }
    }

    /// Replaces the queue with what the last viewport needs, most urgent
    /// first. Work no longer needed is dropped.
    fn plan(&mut self) {
        self.queue.clear();
        self.unspared.clear();
        if self.loading.is_some() {
            return;
        }
        let Some(Settled { viewport, settled }) = self.viewport else {
            return;
        };
        let exact = viewport.device_scale();
        let needs = |state: &Self, key: &TileKey| {
            !state.in_flight.contains_key(key) && state.tiles.get(key).is_none_or(|tile| tile.stale)
        };
        let mut wanted = Vec::new();
        if !settled {
            // While zooming, draw at a nearby fixed level that stays useful
            // for the whole gesture, then at the exact zoom.
            let snapped = 2f64.powf((exact.log2() * 2.0).ceil() / 2.0);
            let (visible, _) = Self::grid(&viewport, snapped, 0);
            wanted.extend(visible);
        }
        let (visible, around) = Self::grid(&viewport, exact, PREFETCH_RING);
        wanted.extend(visible.iter().copied());
        wanted.extend(around);
        let mut queued = HashSet::new();
        let clock = self.clock;
        for key in wanted {
            if needs(self, &key) {
                if queued.insert(key) {
                    self.queue.push_back(key);
                }
            } else if self.tiles.get(&key).is_some_and(|tile| {
                tile.spare.is_none() && !tile.uploaded(clock) && !self.sparing.contains(&key)
            }) {
                // A tile panned out of view and back, or one that waited
                // long next to it: the copy is made here, not by the client.
                self.unspared.push(key);
            }
        }
        // Handed out from the end: nearest to the view's center first.
        self.unspared.reverse();
        // Then exact redraws of tiles composed during a gesture.
        for key in visible {
            let approximate = self
                .tiles
                .get(&key)
                .is_some_and(|tile| tile.approximate && !tile.stale);
            if approximate && !self.in_flight.contains_key(&key) && queued.insert(key) {
                self.queue.push_back(key);
            }
        }
    }

    /// The most urgent work: memory to free (quick, and it makes room),
    /// queued tiles, spare copies, then lift parts to prepare. Marks a tile
    /// as in flight when handing it out.
    fn next_job(&mut self) -> Option<Job> {
        if !self.discarded.is_empty() {
            return Some(Job::Discard(std::mem::take(&mut self.discarded)));
        }
        if let Some(key) = self.queue.pop_front() {
            let snapshot = self.snapshot.clone();
            self.in_flight.insert(key, snapshot.generation);
            // Tiles the gesture made stale are composed from the lift;
            // new and approximate tiles are drawn.
            let stale = self.tiles.get(&key).is_some_and(|tile| tile.stale);
            let lift = self
                .lifting
                .current()
                .filter(|lift| stale && lift.composes(key.page, key.page_rect()))
                .cloned();
            return Some(Job::Draw {
                key,
                snapshot,
                lift,
            });
        }
        while let Some(key) = self.unspared.pop() {
            if let Some(tile) = self.tiles.get(&key) {
                self.sparing.insert(key);
                return Some(Job::Spare(key, tile.image.clone()));
            }
        }
        while let Some(key) = self.warm.pop() {
            if let Some(lift) = self
                .lifting
                .current()
                .filter(|lift| lift.composes(key.page, key.page_rect()))
            {
                return Some(Job::Prepare(lift.clone(), key));
            }
        }
        None
    }

    /// Drops least recently shown tiles beyond the memory budget.
    fn evict(&mut self) {
        if self.bytes <= TILE_BUDGET_BYTES {
            return;
        }
        let mut by_age: Vec<(u64, TileKey)> = self
            .tiles
            .iter()
            .filter(|(_, tile)| tile.last_used < self.clock)
            .map(|(key, tile)| (tile.last_used, *key))
            .collect();
        by_age.sort_unstable_by_key(|(age, _)| *age);
        for (_, key) in by_age {
            if self.bytes <= TILE_BUDGET_BYTES {
                break;
            }
            if let Some(tile) = self.tiles.remove(&key) {
                self.bytes -= tile.bytes();
                self.discarded.images.push(tile.image);
            }
        }
    }

    /// Stops counting spare upload copies the client took, and discards
    /// those of tiles that left the view and its surroundings a while ago.
    fn release_spares(&mut self) {
        let released = &mut self.discarded.spares;
        let clock = self.clock;
        let near: HashSet<TileKey> = self
            .viewport
            .map(|last| {
                let scale = last.viewport.device_scale();
                let (visible, around) = Self::grid(&last.viewport, scale, PREFETCH_RING);
                visible.into_iter().chain(around).collect()
            })
            .unwrap_or_default();
        let tiles = &mut self.tiles;
        let bytes = &mut self.bytes;
        self.spares.retain(|key| {
            let Some(tile) = tiles.get_mut(key) else {
                return false;
            };
            let Some((counted, since)) = &mut tile.spare else {
                return false;
            };
            let counted = *counted;
            if tile.image.spare_bytes() > 0 {
                if near.contains(key) {
                    *since = clock;
                }
                if clock < *since + SPARE_FRAMES {
                    return true;
                }
                released.extend(tile.image.take_spare());
            }
            *bytes -= counted;
            tile.spare = None;
            false
        });
    }

    /// Sets the pace of new tiles from what uploading the last frame's
    /// cost the client. A slow upload counts at once and a quick one only
    /// half: where uploads are quick most of the time and slow now and
    /// then, a full batch that turns out slow costs several frames.
    fn learn_upload_cost(&mut self, elapsed: Duration) {
        let Ok(count) = u32::try_from(self.brought_in) else {
            return;
        };
        if count == 0 {
            return;
        }
        self.brought_in = 0;
        let latest = elapsed / count;
        let cost = match self.upload_cost {
            Some(known) if latest < known => (known + latest) / 2,
            _ => latest,
        };
        self.upload_cost = Some(cost);
        let fit = UPLOAD_TIME.as_nanos() / cost.as_nanos().max(1);
        self.new_tiles = usize::try_from(fit)
            .unwrap_or(MOST_NEW_TILES_PER_FRAME)
            .clamp(1, MOST_NEW_TILES_PER_FRAME);
    }

    /// Counts the spare copy made for the tile at `key`, if the tile is
    /// still the one it was made for and the client has not taken it yet.
    fn spared(&mut self, key: TileKey, image: &Arc<TileImage>) {
        self.sparing.remove(&key);
        let clock = self.clock;
        let Some(tile) = self.tiles.get_mut(&key) else {
            return;
        };
        let bytes = image.spare_bytes();
        if Arc::ptr_eq(&tile.image, image) && tile.spare.is_none() && bytes > 0 {
            tile.spare = Some((bytes, clock));
            self.bytes += bytes;
            self.spares.push(key);
        }
    }

    /// Stores a drawn tile. It is stale if the document changed under it
    /// since `generation`.
    fn finish(&mut self, key: TileKey, generation: u64, drawn: Drawn) {
        self.in_flight.remove(&key);
        let stale = self
            .damage_log
            .iter()
            .any(|(at, damage)| *at > generation && key.touches(damage));
        let oldest = self.in_flight.values().min().copied();
        match oldest {
            Some(oldest) => self.damage_log.retain(|(at, _)| *at > oldest),
            None => self.damage_log.clear(),
        }
        let image = Arc::new(drawn.image);
        let spare = Some(image.spare_bytes())
            .filter(|bytes| *bytes > 0)
            .map(|bytes| (bytes, self.clock));
        if spare.is_some() {
            self.spares.push(key);
        }
        self.next_id += 1;
        let replaced = self.tiles.get(&key);
        let replaces_shown =
            replaced.is_some_and(|tile| tile.uploaded(self.clock) || tile.replaces_shown);
        let tile = CachedTile {
            id: TileId(self.next_id),
            image,
            stale,
            approximate: !drawn.exact,
            last_used: self.clock,
            shown: 0,
            replaces_shown,
            spare,
        };
        self.bytes += tile.bytes();
        if let Some(previous) = self.tiles.insert(key, tile) {
            self.bytes -= previous.bytes();
            self.discarded.images.push(previous.image);
        }
        if stale {
            self.plan();
        }
    }
}

/// A frame, and whether tiles ready for it were held back for later frames.
struct Composed {
    frame: Frame,
    held_back: bool,
}

/// Work for a tile thread.
enum Job {
    /// Draw a tile from a snapshot, composing it from the lift if possible.
    Draw {
        key: TileKey,
        snapshot: Arc<Snapshot>,
        lift: Option<Lift>,
    },
    /// Make the spare upload copy of a cached tile.
    Spare(TileKey, Arc<TileImage>),
    /// Free memory the canvas no longer needs.
    Discard(Discarded),
    /// Draw the lift's cached parts of a tile ahead of use.
    Prepare(Lift, TileKey),
}

/// Tile memory the canvas let go of. A zoom lets go of hundreds of tiles in
/// one frame, and returning that much memory takes the thread doing it
/// milliseconds, so a drawing thread does it.
#[derive(Default)]
struct Discarded {
    spares: Vec<Vec<u8>>,
    images: Vec<Arc<TileImage>>,
}

impl Discarded {
    fn is_empty(&self) -> bool {
        self.spares.is_empty() && self.images.is_empty()
    }
}

/// A finished tile.
struct Drawn {
    image: TileImage,
    /// False when lifted layers were moved by a rounded amount.
    exact: bool,
}

fn tile_bytes(image: &TileImage) -> usize {
    image.bgra().len()
}

struct Shared {
    images: Arc<ImageCache>,
    on_ready: Box<dyn Fn() + Send + Sync>,
    state: Mutex<State>,
    work: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Builds the first scene for `document`, catches up with the changes
    /// made meanwhile, and makes it current.
    fn load(&self, mut document: Document) {
        let mut scene = Scene::build(&document, document.root());
        loop {
            let pending = {
                let mut state = self.lock();
                if state.shutdown {
                    return;
                }
                let pending = state
                    .loading
                    .as_mut()
                    .map(std::mem::take)
                    .unwrap_or_default();
                if pending.is_empty() {
                    state.loading = None;
                    state.snapshot = Arc::new(Snapshot {
                        document,
                        scene,
                        generation: state.snapshot.generation + 1,
                    });
                    state.plan();
                    break;
                }
                pending
            };
            for (next, change) in pending {
                scene.update(&document, &next, &change);
                document = next;
            }
        }
        self.work.notify_all();
        (self.on_ready)();
    }

    /// A worker thread: draws queued tiles until the canvas is dropped.
    fn work(&self) {
        loop {
            let job = {
                let mut state = self.lock();
                loop {
                    if state.shutdown {
                        return;
                    }
                    if let Some(job) = state.next_job() {
                        break job;
                    }
                    state = self
                        .work
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            };
            // A layer the painter cannot draw must not take the canvas
            // down with it: the thread goes on, and a tile it could not
            // draw is left blank rather than waited for.
            let blank = match &job {
                Job::Draw { key, snapshot, .. } => Some((*key, snapshot.generation)),
                Job::Spare(..) | Job::Discard(..) | Job::Prepare(..) => None,
            };
            let running = std::panic::AssertUnwindSafe(|| self.run(job));
            if std::panic::catch_unwind(running).is_err()
                && let Some((key, generation)) = blank
            {
                self.leave_blank(key, generation);
            }
        }
    }

    fn run(&self, job: Job) {
        match job {
            Job::Prepare(lift, key) => lift.prepare(&self.images, key.scale(), key.x, key.y),
            Job::Discard(discarded) => drop(discarded),
            Job::Spare(key, image) => {
                image.make_spare();
                self.lock().spared(key, &image);
            }
            Job::Draw {
                key,
                snapshot,
                lift,
            } => self.draw_tile(key, &snapshot, lift),
        }
    }

    /// Publishes an empty tile in place of one that could not be drawn, so
    /// nothing waits for it.
    fn leave_blank(&self, key: TileKey, generation: u64) {
        let blank = tiny_skia::Pixmap::new(TILE_SIZE, TILE_SIZE).expect("tile size is valid");
        let drawn = Drawn {
            image: TileImage::from_pixmap(blank),
            exact: true,
        };
        self.lock().finish(key, generation, drawn);
        self.work.notify_all();
        (self.on_ready)();
    }

    /// Draws a tile, composing it from the lift when its parts are ready,
    /// and publishes it with its spare upload copy.
    fn draw_tile(&self, key: TileKey, snapshot: &Snapshot, lift: Option<Lift>) {
        let ready = lift
            .as_ref()
            .filter(|lift| lift.prepared(key.scale(), key.x, key.y));
        let composed = ready.as_ref().and_then(|lift| {
            let (pixmap, exact) =
                lift.compose(&snapshot.document, &self.images, key.scale(), key.x, key.y)?;
            Some(Drawn {
                image: TileImage::from_pixmap(pixmap),
                exact,
            })
        });
        let warm = composed.is_none() && lift.is_some();
        let drawn = composed.unwrap_or_else(|| Drawn {
            image: self.draw(snapshot, key),
            exact: true,
        });
        drawn.image.make_spare();
        let visible = {
            let mut state = self.lock();
            state.finish(key, snapshot.generation, drawn);
            if warm && !state.warm.contains(&key) {
                state.warm.push(key);
            }
            state
                .viewport
                .is_some_and(|last| last.viewport.page == key.page)
        };
        self.work.notify_all();
        if visible {
            (self.on_ready)();
        }
    }

    fn draw(&self, snapshot: &Snapshot, key: TileKey) -> TileImage {
        let scale = key.scale();
        let painter =
            Painter::new(&snapshot.document, &snapshot.scene, &self.images, scale).sharing_layers();
        let offset = Vec2::new(f64::from(key.x), f64::from(key.y)) * f64::from(TILE_SIZE);
        let page_to_device = Affine::translate(-offset) * Affine::scale(scale);
        let rect = IntRect::from_xywh(0, 0, TILE_SIZE, TILE_SIZE).expect("tile size is valid");
        render_region(&painter, key.page, page_to_device, rect)
            .map(TileImage::from_pixmap)
            .unwrap_or_default()
    }
}
