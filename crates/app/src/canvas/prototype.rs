//! Prototype mode on the canvas (FEATURES.md, prototyping): connection
//! noodles from each layer with an interaction to the frame or layer it
//! leads to, the connection handle you drag from a layer to connect it, and
//! the flow starting points of the page as tags above their frames.
//!
//! [`Prototype`] keeps what the page's interactions and flows are (read
//! again whenever the document changes) and what it painted, for hit
//! testing. The geometry is in page coordinates and drawn at a constant
//! screen size by [`crate::canvas::overlay::Painter`].

use gpui::{App, Bounds, Pixels, Point as ScreenPoint, SharedString, Window, point, size};
use misketch_core::geometry::{Point, Rect, Vec2};
use misketch_core::prototype::screen_of;
use misketch_core::{Document, NodeId};

use super::overlay::{Noodle, Painter};
use super::viewport::Projection;
use crate::theme::{TypeStyle, metrics};

/// One interaction of a layer, by its position in the layer's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectionRef {
    /// The layer with the interaction.
    pub source: NodeId,
    /// The interaction's index in the layer's interactions.
    pub index: usize,
}

/// A press on a flow's tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowPress {
    /// On the play icon: present the flow starting at this frame.
    Play(NodeId),
    /// On the name: the flow starting at this frame.
    Name(NodeId),
}

/// An interaction that leads somewhere on the page.
#[derive(Clone, Copy)]
struct Link {
    connection: ConnectionRef,
    target: NodeId,
}

/// A flow's tag as painted, for hit testing.
struct PaintedTag {
    start: NodeId,
    play: Bounds<Pixels>,
    tag: Bounds<Pixels>,
}

/// The page's prototype as the canvas shows it. See the module
/// documentation.
#[derive(Default)]
pub struct Prototype {
    /// The links of a page at a document revision.
    links: Option<(NodeId, u64, Vec<Link>)>,
    /// The noodles last handed out, for hit testing.
    noodles: Vec<(ConnectionRef, Noodle)>,
    tags: Vec<PaintedTag>,
}

impl Prototype {
    /// The noodles of the page's connections. Connections from or to your
    /// selection, and `selected`, are emphasized.
    pub fn noodles(
        &mut self,
        document: &Document,
        page: NodeId,
        selection: &[NodeId],
        selected: Option<ConnectionRef>,
    ) -> Vec<Noodle> {
        let current = self
            .links
            .as_ref()
            .is_some_and(|(at, revision, _)| *at == page && *revision == document.revision());
        if !current {
            self.links = Some((page, document.revision(), links(document, page)));
        }
        let links = self.links.as_ref().map(|(_, _, links)| links.as_slice());
        let touches = |id: NodeId| {
            selection
                .iter()
                .any(|selected| *selected == id || document.ancestors(id).any(|a| a == *selected))
        };
        self.noodles = links
            .unwrap_or_default()
            .iter()
            .map(|link| {
                let is_selected = Some(link.connection) == selected;
                let emphasized =
                    is_selected || touches(link.connection.source) || touches(link.target);
                let rect = document.world_bounds(link.target);
                let mut noodle = noodle(
                    document.world_bounds(link.connection.source),
                    rect,
                    emphasized,
                );
                noodle.selected = is_selected;
                (link.connection, noodle)
            })
            .collect();
        self.noodles
            .iter()
            .map(|(_, noodle)| noodle.clone())
            .collect()
    }

    /// The connection whose noodle passes under a window position.
    pub fn connection_at(
        &self,
        projection: &Projection,
        position: ScreenPoint<Pixels>,
    ) -> Option<ConnectionRef> {
        let reach = f64::from(metrics::NOODLE_REACH);
        self.noodles
            .iter()
            .rev()
            .find(|(_, noodle)| noodle.distance(projection, position) <= reach)
            .map(|(connection, _)| *connection)
    }

    /// Paints a tag above each flow's starting frame: a play icon and the
    /// flow's name, in `--accent`, above the frame's title.
    pub fn paint_flows(
        &mut self,
        document: &Document,
        projection: &Projection,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.tags.clear();
        let Some(page) = document.node(projection.page()) else {
            return;
        };
        let painter = Painter::new(projection, cx);
        let title = TypeStyle::Ui.font().line_height;
        for flow in &page.prototype.flows {
            if !document.contains(flow.start) {
                continue;
            }
            let corner = document.world_bounds(flow.start);
            let at = projection.to_window(Point::new(corner.x0, corner.y0));
            let origin = point(
                at.x,
                at.y - title - metrics::SPACE_1 * 2. - metrics::TAG_HEIGHT,
            );
            let name: SharedString = flow.name.clone().into();
            let tag = painter.flow_tag(&name, origin, window, cx);
            let play = Bounds::new(tag.origin, size(metrics::TAG_HEIGHT, tag.size.height));
            self.tags.push(PaintedTag {
                start: flow.start,
                play,
                tag,
            });
        }
    }

    /// The flow tag under a window position, and which part of it.
    pub fn flow_at(&self, position: ScreenPoint<Pixels>) -> Option<FlowPress> {
        let tag = self.tags.iter().find(|tag| tag.tag.contains(&position))?;
        Some(if tag.play.contains(&position) {
            FlowPress::Play(tag.start)
        } else {
            FlowPress::Name(tag.start)
        })
    }

    /// The window bounds of `start`'s flow tag as last painted.
    pub fn tag_bounds(&self, start: NodeId) -> Option<Bounds<Pixels>> {
        self.tags
            .iter()
            .find(|tag| tag.start == start)
            .map(|tag| tag.tag)
    }
}

/// Every interaction on `page` that leads to a frame or layer that exists.
fn links(document: &Document, page: NodeId) -> Vec<Link> {
    let mut links = Vec::new();
    for source in document.descendants(page) {
        let Some(node) = document.node(source) else {
            continue;
        };
        for (index, interaction) in node.interactions.iter().enumerate() {
            if let Some(target) = interaction
                .action
                .target()
                .filter(|t| document.contains(*t))
            {
                links.push(Link {
                    connection: ConnectionRef { source, index },
                    target,
                });
            }
        }
    }
    links
}

/// Where the connection handle of `layer` sits: just outside the middle of
/// its right edge, in window coordinates.
pub fn handle_position(
    document: &Document,
    layer: NodeId,
    projection: &Projection,
) -> ScreenPoint<Pixels> {
    let bounds = document.world_bounds(layer);
    let edge = projection.to_window(Point::new(bounds.x1, bounds.center().y));
    point(edge.x + metrics::CONNECTION_HANDLE, edge.y)
}

/// Whether a window position is on `layer`'s connection handle.
pub fn is_on_handle(
    document: &Document,
    layer: NodeId,
    projection: &Projection,
    position: ScreenPoint<Pixels>,
) -> bool {
    let center = handle_position(document, layer, projection);
    let reach = f64::from(metrics::CONNECTION_HANDLE);
    let offset = position - center;
    f64::from(offset.x).hypot(f64::from(offset.y)) <= reach
}

/// What a connection dragged from `source` and dropped on `layer` (the
/// deepest layer under the pointer) leads to: the layer's screen when that
/// is another screen, the layer itself when it is inside the source's own
/// screen (a scroll-to), and nothing on the source's own screen or the
/// source itself.
pub fn destination(document: &Document, source: NodeId, layer: NodeId) -> Option<NodeId> {
    let screen = screen_of(document, layer)?;
    let own = screen_of(document, source);
    if Some(screen) != own {
        return Some(screen);
    }
    let inside_source = layer == source || document.ancestors(layer).any(|a| a == source);
    (layer != screen && !inside_source).then_some(layer)
}

/// The noodle from a source's box to a target's box: it leaves the side of
/// the source facing the target and enters the near side of the target,
/// level with the source where the target spans it. A target beside the
/// source on neither side (inside the same screen) is entered from the
/// right, the curve looping out.
pub fn noodle(source: Rect, target: Rect, emphasized: bool) -> Noodle {
    let level = source.center().y.clamp(target.y0, target.y1);
    let (from, to, out, back) = if target.x0 >= source.x1 {
        (
            Point::new(source.x1, source.center().y),
            Point::new(target.x0, level),
            1.0,
            -1.0,
        )
    } else if target.x1 <= source.x0 {
        (
            Point::new(source.x0, source.center().y),
            Point::new(target.x1, level),
            -1.0,
            1.0,
        )
    } else {
        (
            Point::new(source.x1, source.center().y),
            Point::new(target.x1, level),
            1.0,
            1.0,
        )
    };
    let reach = ((to.x - from.x).abs() / 2.0).max((to.y - from.y).abs() / 4.0);
    Noodle {
        curve: [
            from,
            from + Vec2::new(out * reach, 0.0),
            to + Vec2::new(back * reach, 0.0),
            to,
        ],
        emphasized,
        selected: false,
    }
}

/// A noodle from a source's box to a point (while dragging a connection).
pub fn noodle_to_point(source: Rect, to: Point) -> Noodle {
    noodle(source, Rect::new(to.x, to.y, to.x, to.y), true)
}
