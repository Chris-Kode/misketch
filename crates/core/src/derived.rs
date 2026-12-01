//! Geometry derived from the document and cached inside it: each node's
//! outline and local bounds, and each page's hit-testing index.
//!
//! Nodes are immutable values behind `Arc`s and every edit replaces the
//! `Arc` of the node it changes, so a cached value stays valid exactly as
//! long as the allocations it was computed from are the ones in the
//! document. Entries remember those allocations (weakly, so the cache never
//! keeps old node contents alive) and are recomputed on mismatch. Callers
//! never invalidate anything.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use kurbo::Rect;

use crate::document::DocumentVersion;
use crate::page_index::PageIndex;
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
                }],
            },
            _ => Outline {
                paths: outline
                    .paths
                    .iter()
                    .map(|path| OutlinePath {
                        path: shape::close_subpaths(&path.path),
                        fill_rule: path.fill_rule,
                    })
                    .collect(),
            },
        };
        let outline_bounds = outline.bounding_box();
        let shape_bounds = outline_bounds.map_or(local_box, |bounds| bounds.union(local_box));
        let stroke = StrokeGeometry::of(node, &outline);
        let all_stroke_bounds = stroke.bounds(node, fill.bounding_box());
        let stroke_bounds =
            all_stroke_bounds.filter(|_| node.strokes.iter().any(|paint| paint.visible));
        let fill_bounds = match node.kind {
            // A frame's box is its export region and its background.
            kind if shape::has_box_outline(kind) => Some(local_box),
            NodeKind::Line => None,
            NodeKind::Text => outline_bounds,
            _ => outline_bounds.filter(|_| node.fills.iter().any(|paint| paint.visible)),
        };
        let drawn_bounds = union(fill_bounds, stroke_bounds);
        let reach_bounds =
            all_stroke_bounds.map_or(shape_bounds, |bounds| bounds.union(shape_bounds));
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
        sources: sources(document, id).collect(),
        fonts: uses_fonts.then_some(fonts_revision),
        geometry: geometry.clone(),
    };
    let mut state = cache.lock();
    state.nodes.insert(id, entry);
    if state.nodes.len() > 2 * document.len() + 1024 {
        state.nodes.retain(|_, entry| {
            entry
                .sources
                .first()
                .is_some_and(|source| source.strong_count() > 0)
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
    let entry = CachedGeometry {
        sources: sources(document, id).collect(),
        fonts: None,
        geometry,
    };
    document.derived().lock().nodes.insert(id, entry);
}

/// The spatial index of `page`, rebuilt (from the most recent index of the
/// page, sharing what is unchanged) when anything in the document changed. `None` if `page` is not a page.
pub(crate) fn page_index(document: &Document, page: NodeId) -> Option<Arc<PageIndex>> {
    if document.parent(page) != Some(document.root()) {
        return None;
    }
    let cache = document.derived();
    if let Some(cached) = cache.lock().pages.iter().find(|cached| {
        cached.page == page
            && cached.version.is_current(document)
            && cached.fonts == fonts::revision()
    }) {
        return Some(cached.index.clone());
    }
    // Read before building, so fonts arriving meanwhile cause a rebuild.
    let fonts_revision = fonts::revision();
    let previous = cache
        .lock()
        .pages
        .iter()
        .rev()
        .find(|cached| cached.page == page)
        .map(|cached| cached.index.clone());
    let index = Arc::new(PageIndex::build(document, page, previous.as_deref())?);
    let mut state = cache.lock();
    // The new index supersedes older versions of the page; other pages keep
    // theirs, up to a few.
    state.pages.retain(|cached| cached.page != page);
    if state.pages.len() >= MAX_CACHED_PAGES {
        state.pages.remove(0);
    }
    state.pages.push(CachedPage {
        page,
        version: document.version(),
        fonts: fonts_revision,
        index: index.clone(),
    });
    Some(index)
}

const MAX_CACHED_PAGES: usize = 4;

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
    pages: Vec<CachedPage>,
}

struct CachedGeometry {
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
        self.sources.iter().all(|source| {
            current
                .next()
                .is_some_and(|node| std::ptr::eq(source.as_ptr(), Arc::as_ptr(node)))
        }) && current.next().is_none()
    }
}

struct CachedPage {
    page: NodeId,
    version: DocumentVersion,
    /// Text geometry depends on the fonts as well as the document.
    fonts: u64,
    index: Arc<PageIndex>,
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
