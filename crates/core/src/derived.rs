//! Geometry derived from the document and cached inside it: each node's
//! outline and local bounds, and each page's hit-testing index.
//!
//! Nodes are immutable values behind `Arc`s and every edit replaces the
//! `Arc` of the node it changes, so a cached value stays valid exactly as
//! long as the allocations it was computed from are the ones in the
//! document. Entries remember those allocations (weakly, so the cache never
//! keeps old node contents alive) and are recomputed on mismatch. Callers
//! never invalidate anything.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use kurbo::Rect;

use crate::page_index::{Changed, PageIndex};
use crate::shape::{self, Outline, OutlinePath, StrokeGeometry};
use crate::text::fonts;
use crate::{Document, FillRule, Node, NodeId, NodeKind, VectorShape};

/// Geometry of one node in its local coordinates, without its children.
#[derive(Debug)]
pub(crate) struct NodeGeometry {
    /// See [`shape::outline`].
    pub(crate) outline: Outline,
    /// The region hit tests treat as filled: the outline with every subpath
    /// closed, the box for text, nothing for lines.
    pub(crate) fill: Outline,
    /// The node's box together with its outline's bounding box.
    pub(crate) shape_bounds: Rect,
    /// What the node itself draws (fills and strokes, without effects or
    /// children), or `None` if it draws nothing.
    pub(crate) drawn_bounds: Option<Rect>,
    /// Everything a hit on the node can touch: shape and stroke bounds.
    pub(crate) reach_bounds: Rect,
    /// See [`shape::stroke_geometry`].
    pub(crate) stroke: StrokeGeometry,
    /// Vector layers only: the editable view of their paths, which their
    /// outline is made from.
    pub(crate) vector: Option<Arc<VectorShape>>,
}

impl NodeGeometry {
    /// The geometry of `node`; `vector` is its editable view when the
    /// caller already has it (vector layers only), saving a parse.
    fn compute(document: &Document, node: &Node, vector: Option<Arc<VectorShape>>) -> Self {
        let vector = (node.kind == NodeKind::Vector)
            .then(|| vector.unwrap_or_else(|| Arc::new(VectorShape::from_data(&node.vector))));
        let outline = match &vector {
            Some(vector) => vector.to_outline(),
            None => shape::compute_outline(document, node),
        };
        let local_box = node.local_bounds();
        let fill = match node.kind {
            NodeKind::Line => Outline::default(),
            NodeKind::Text => Outline {
                paths: vec![OutlinePath {
                    path: kurbo::Shape::to_path(&local_box, shape::CURVE_TOLERANCE),
                    fill_rule: FillRule::NonZero,
                    fills: None,
                }],
            },
            _ => Outline {
                paths: outline
                    .paths
                    .iter()
                    .map(|path| OutlinePath {
                        path: shape::close_subpaths(&path.path),
                        fill_rule: path.fill_rule,
                        fills: path.fills.clone(),
                    })
                    .collect(),
            },
        };
        let outline_bounds = outline.bounding_box();
        let shape_bounds = outline_bounds.map_or(local_box, |bounds| bounds.union(local_box));
        let stroke = match &vector {
            Some(vector) if vector.is_network() => StrokeGeometry::of_network(node, vector),
            _ => StrokeGeometry::of(node, &outline),
        };
        // Expanding a stroke nobody sees (text has a default weight) would
        // cost far more than everything else here.
        let stroke_bounds = node
            .strokes
            .iter()
            .any(|paint| paint.visible)
            .then(|| stroke.bounds(node, fill.bounding_box()))
            .flatten();
        let fill_bounds = match node.kind {
            // A frame's box is its export region and its background.
            kind if shape::has_box_outline(kind) => Some(local_box),
            NodeKind::Line => None,
            NodeKind::Text => outline_bounds,
            _ => outline_bounds.filter(|_| node.fills.iter().any(|paint| paint.visible)),
        };
        let drawn_bounds = union(fill_bounds, stroke_bounds);
        let reach_bounds = stroke_bounds.map_or(shape_bounds, |bounds| bounds.union(shape_bounds));
        Self {
            outline,
            fill,
            shape_bounds,
            drawn_bounds,
            reach_bounds,
            stroke,
            vector,
        }
    }
}

/// The geometry of node `id`, from the cache when the node (and, for
/// boolean groups, everything below it) is unchanged. `None` if the node
/// does not exist.
pub(crate) fn geometry(document: &Document, id: NodeId) -> Option<Arc<NodeGeometry>> {
    let cache = document.derived();
    if let Some(entry) = cache.lock().nodes.get(&id)
        && entry.is_current(document, id)
    {
        return Some(entry.geometry.clone());
    }
    // Computed without holding the lock: boolean groups recurse into here.
    let node = document.node(id)?;
    let fonts_revision = fonts::revision();
    let geometry = Arc::new(NodeGeometry::compute(document, node, None));
    let uses_fonts = sources_of(document, id).any(|source| source.kind == NodeKind::Text);
    let entry = CachedGeometry {
        node: document.node_arc(id)?.clone(),
        sources: sources(document, id).collect(),
        fonts: uses_fonts.then_some(fonts_revision),
        geometry: geometry.clone(),
    };
    let mut state = cache.lock();
    state.nodes.insert(id, entry);
    if state.nodes.len() > 2 * document.len() + 1024 {
        state.nodes.retain(|id, entry| {
            document
                .node_arc(*id)
                .is_some_and(|node| node.kind == entry.node.kind)
        });
    }
    Some(geometry)
}

/// Caches the geometry of vector layer `id` from `vector`, its editable view
/// as just written to the layer, so the edit is not parsed back.
pub(crate) fn seed_vector(document: &Document, id: NodeId, vector: Arc<VectorShape>) {
    let Some(node) = document
        .node(id)
        .filter(|node| node.kind == NodeKind::Vector)
    else {
        return;
    };
    let geometry = Arc::new(NodeGeometry::compute(document, node, Some(vector)));
    let Some(node) = document.node_arc(id).cloned() else {
        return;
    };
    let entry = CachedGeometry {
        node,
        sources: sources(document, id).collect(),
        fonts: None,
        geometry,
    };
    document.derived().lock().nodes.insert(id, entry);
}

/// The spatial index of `page`; `None` if `page` is not a page.
///
/// Indexes are kept per document step, a few per page, so the live
/// document and the snapshots other threads hold each find their own.
/// After an edit the index is updated from an earlier one: the step log
/// says which nodes changed, and only their branches are revisited.
pub(crate) fn page_index(document: &Document, page: NodeId) -> Option<Arc<PageIndex>> {
    if document.parent(page) != Some(document.root()) {
        return None;
    }
    let cache = document.derived();
    // Read before building, so fonts arriving meanwhile cause a rebuild.
    let fonts_revision = fonts::revision();
    let step = document.step();
    let (base, changed) = {
        let mut state = cache.lock();
        let state = &mut *state;
        if let Some(position) = state.pages.iter().position(|cached| {
            cached.page == page && cached.step == step && cached.fonts == fonts_revision
        }) {
            // Most recently used last.
            let cached = state.pages.remove(position);
            let index = cached.index.clone();
            state.pages.push(cached);
            return Some(index);
        }
        let candidates = state
            .pages
            .iter()
            .rev()
            .filter(|cached| cached.page == page && cached.fonts == fonts_revision);
        let mut base = None;
        for cached in candidates {
            if let Some(changed) = state.steps.changed_between(cached.step, step) {
                base = Some((cached.index.clone(), Some(changed)));
                break;
            }
        }
        // Without a known path from an earlier step, any earlier index of
        // the page still saves recomputing unchanged geometry.
        base.or_else(|| {
            state
                .pages
                .iter()
                .rev()
                .find(|cached| cached.page == page)
                .map(|cached| (cached.index.clone(), None))
        })
        .map_or((None, None), |(index, changed)| (Some(index), changed))
    };
    let changed = changed.map(|ids| Changed::new(document, ids));
    let index = Arc::new(PageIndex::build(
        document,
        page,
        base.as_deref(),
        changed.as_ref(),
    )?);
    let mut state = cache.lock();
    let of_page = state
        .pages
        .iter()
        .filter(|cached| cached.page == page)
        .count();
    if of_page >= VERSIONS_PER_PAGE
        && let Some(oldest) = state.pages.iter().position(|cached| cached.page == page)
    {
        state.pages.remove(oldest);
    }
    if state.pages.len() >= MAX_CACHED_INDEXES {
        state.pages.remove(0);
    }
    state.pages.push(CachedPage {
        page,
        step,
        fonts: fonts_revision,
        index: index.clone(),
    });
    Some(index)
}

/// How many versions of one page's index are kept: the live document's and
/// those of snapshots held by other threads.
const VERSIONS_PER_PAGE: usize = 4;

/// How many indexes are kept in all.
const MAX_CACHED_INDEXES: usize = 16;

/// A new step, never handed out before in this process.
pub(crate) fn new_step() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl DerivedGeometry {
    /// Logs that the step after `previous` touched `touched` (nodes created,
    /// changed, moved or removed, and the parents that gained or lost them)
    /// and returns that new step.
    pub(crate) fn record_step(
        &self,
        previous: u64,
        touched: impl IntoIterator<Item = NodeId>,
    ) -> u64 {
        let step = new_step();
        self.lock()
            .steps
            .record(previous, step, touched.into_iter().collect());
        step
    }
}

/// Which nodes recent steps touched, for the last few thousand steps of
/// every document sharing the cache.
#[derive(Default)]
struct StepLog {
    steps: HashMap<u64, LoggedStep>,
    order: VecDeque<u64>,
}

struct LoggedStep {
    previous: u64,
    touched: Vec<NodeId>,
}

impl StepLog {
    const CAPACITY: usize = 8192;

    fn record(&mut self, previous: u64, step: u64, touched: Vec<NodeId>) {
        if self.order.len() >= Self::CAPACITY
            && let Some(oldest) = self.order.pop_front()
        {
            self.steps.remove(&oldest);
        }
        self.steps.insert(step, LoggedStep { previous, touched });
        self.order.push_back(step);
    }

    /// The nodes whose state may differ between steps `from` and `to`: those
    /// touched on the way from their latest common step to each of them.
    /// Works in both directions and across diverging clones. `None` if no
    /// common step is in the log, or so much changed that starting over is
    /// as cheap.
    fn changed_between(&self, from: u64, to: u64) -> Option<Vec<NodeId>> {
        // Every step is newer than the one it follows, so stepping back from
        // whichever side is newer meets at the latest common step.
        let (mut from, mut to) = (from, to);
        let mut changed = Vec::new();
        while from != to {
            let newer = if from > to { &mut from } else { &mut to };
            let logged = self.steps.get(newer)?;
            changed.extend_from_slice(&logged.touched);
            if changed.len() > Self::CAPACITY {
                return None;
            }
            *newer = logged.previous;
        }
        Some(changed)
    }
}

/// The cache itself, owned by [`Document`] and shared by its clones.
#[derive(Clone, Default)]
pub(crate) struct DerivedGeometry {
    state: Arc<Mutex<CacheState>>,
}

impl DerivedGeometry {
    fn lock(&self) -> MutexGuard<'_, CacheState> {
        // The cache holds no invariants a panic could break mid-update.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl fmt::Debug for DerivedGeometry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DerivedGeometry")
    }
}

#[derive(Default)]
struct CacheState {
    nodes: HashMap<NodeId, CachedGeometry>,
    /// Page indexes, least recently used first.
    pages: Vec<CachedPage>,
    steps: StepLog,
}

struct CachedGeometry {
    /// The node the geometry was computed for, as it was then.
    node: Arc<Node>,
    /// The node allocations the geometry was computed from, in the order of
    /// [`sources`].
    sources: Vec<Weak<Node>>,
    /// For geometry made from glyphs: the font revision it was made with.
    fonts: Option<u64>,
    geometry: Arc<NodeGeometry>,
}

impl CachedGeometry {
    fn is_current(&self, document: &Document, id: NodeId) -> bool {
        if self
            .fonts
            .is_some_and(|revision| revision != fonts::revision())
        {
            return false;
        }
        let mut current = sources_of(document, id);
        // The node itself may have changed in ways its geometry ignores (a
        // drag changes only its transform); what it depends on must not.
        let Some(node) = current.next() else {
            return false;
        };
        if !Arc::ptr_eq(&self.node, node) && !same_geometry_inputs(&self.node, node) {
            return false;
        }
        self.sources.iter().skip(1).all(|source| {
            current
                .next()
                .is_some_and(|node| std::ptr::eq(source.as_ptr(), Arc::as_ptr(node)))
        }) && current.next().is_none()
    }
}

struct CachedPage {
    page: NodeId,
    step: u64,
    /// Text geometry depends on the fonts as well as the document.
    fonts: u64,
    index: Arc<PageIndex>,
}

/// Whether `a` and `b` (two versions of one node) have the same geometry:
/// everything [`NodeGeometry::compute`] reads from the node itself.
fn same_geometry_inputs(a: &Node, b: &Node) -> bool {
    let visible = |paints: &[crate::Paint]| paints.iter().any(|paint| paint.visible);
    a.kind == b.kind
        && a.size == b.size
        && a.corner_radii == b.corner_radii
        && a.corner_smoothing == b.corner_smoothing
        && a.arc == b.arc
        && a.point_count == b.point_count
        && a.star_ratio == b.star_ratio
        && a.boolean_op == b.boolean_op
        && a.stroke == b.stroke
        && visible(&a.fills) == visible(&b.fills)
        && visible(&a.strokes) == visible(&b.strokes)
        && a.children() == b.children()
        && a.text == b.text
        && a.vector == b.vector
}

/// The nodes a node's geometry depends on: itself, and for boolean groups
/// everything below it.
fn sources_of(document: &Document, id: NodeId) -> impl Iterator<Item = &Arc<Node>> + '_ {
    let below = document
        .node(id)
        .filter(|node| node.kind == NodeKind::Boolean)
        .map(|_| document.descendants(id));
    std::iter::once(id)
        .chain(below.into_iter().flatten())
        .filter_map(|id| document.node_arc(id))
}

fn sources(document: &Document, id: NodeId) -> impl Iterator<Item = Weak<Node>> + '_ {
    sources_of(document, id).map(Arc::downgrade)
}

/// The union of two optional rectangles.
pub(crate) fn union(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, b) => a.or(b),
    }
}
