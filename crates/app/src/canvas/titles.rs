//! Frame titles (DESIGN.md §8): the name of each top-level frame above its
//! top-left corner in `--type-ui` and `--text-2`, followed by its Dev Mode
//! status ("Ready for dev", "Completed") when it has one. A click on a title
//! selects the frame; a double-click renames it in place.

use std::collections::HashMap;

use gpui::{App, Bounds, Pixels, Point as ScreenPoint, SharedString, Window, point, size};
use misketch_core::geometry::Point;
use misketch_core::{DevStatus, Document, NodeId, NodeKind};

use super::overlay::Painter;
use super::picking::Picker;
use super::viewport::Projection;
use crate::theme::{TypeStyle, metrics};

/// Frames narrower than this on screen show no title (DESIGN.md §8).
const MIN_TITLED_WIDTH: Pixels = metrics::FRAME_TITLE_MIN;

/// How long one frame may spend laying out titles it has not shown yet; the
/// rest appear over the next frames. Laying a line out the first time costs
/// far more than painting it, and a page can bring hundreds at once.
const LAYOUT_BUDGET: std::time::Duration = std::time::Duration::from_millis(1);

/// The titles painted in the last frame, for hit testing.
#[derive(Default)]
pub struct FrameTitles {
    painted: Vec<(NodeId, Bounds<Pixels>)>,
    cache: Option<Cache>,
    /// Each titled frame's laid-out name, kept until the name or the
    /// theme's text color changes: a zoomed-out page shows hundreds.
    lines: HashMap<NodeId, TitleLine>,
}

/// A frame's name as laid out for painting.
struct TitleLine {
    name: String,
    color: gpui::Hsla,
    line: gpui::ShapedLine,
}

/// The titled frames of a page, kept while the child lists they came from
/// are unchanged.
struct Cache {
    page: NodeId,
    /// The page and each section on it, with their child lists' identity.
    lists: Vec<(NodeId, ListKey)>,
    frames: Vec<NodeId>,
}

/// Identifies a list of children without copying it: the document shares
/// unchanged nodes between versions, so an unchanged list keeps its
/// address. Moving or resizing layers leaves it alone; adding, removing or
/// reordering layers in it replaces it.
#[derive(Clone, Copy, PartialEq)]
struct ListKey {
    address: usize,
    len: usize,
}

impl ListKey {
    fn of(document: &Document, parent: NodeId) -> Self {
        let children = document.children(parent);
        Self {
            address: children.as_ptr() as usize,
            len: children.len(),
        }
    }
}

impl Cache {
    fn build(document: &Document, page: NodeId, picker: &Picker) -> Self {
        let mut lists = vec![(page, ListKey::of(document, page))];
        lists.extend(
            document
                .children(page)
                .iter()
                .filter(|child| {
                    document
                        .node(**child)
                        .is_some_and(|node| node.kind == NodeKind::Section)
                })
                .map(|section| (*section, ListKey::of(document, *section))),
        );
        Self {
            page,
            lists,
            frames: top_level_frames(document, page, picker),
        }
    }

    fn is_current(&self, document: &Document, page: NodeId) -> bool {
        self.page == page
            && self
                .lists
                .iter()
                .all(|(parent, key)| ListKey::of(document, *parent) == *key)
    }
}

impl FrameTitles {
    /// Paints the titles of the top-level frames visible in `projection`,
    /// skipping `hidden` (the title being renamed in place, frames whose
    /// title another actor's name tag covers).
    pub fn paint(
        &mut self,
        document: &Document,
        projection: &Projection,
        hidden: &[NodeId],
        window: &mut Window,
        cx: &mut App,
    ) {
        self.painted.clear();
        let painter = Painter::new(projection, cx);
        let colors = *crate::theme::Theme::of(cx).colors();
        let picker = Picker::new(document, projection.page(), &[], 0.0);
        let visible = projection.visible_page();
        let font = TypeStyle::Ui.font();
        let page = projection.page();
        if !self
            .cache
            .as_ref()
            .is_some_and(|cache| cache.is_current(document, page))
        {
            let cache = Cache::build(document, page, &picker);
            self.lines.retain(|frame, _| cache.frames.contains(frame));
            self.cache = Some(cache);
        }
        let frames = self
            .cache
            .as_ref()
            .map(|cache| cache.frames.clone())
            .unwrap_or_default();
        let laying_out_since = std::time::Instant::now();
        let mut laid_out = false;
        for frame in frames {
            let bounds = document.world_bounds(frame);
            if bounds.x1 < visible.x0
                || bounds.x0 > visible.x1
                || bounds.y1 < visible.y0
                || bounds.y0 > visible.y1 + 1.0
            {
                continue;
            }
            let Some(node) = document.node(frame).filter(|node| node.visible) else {
                continue;
            };
            let corner = projection.to_window(Point::new(bounds.x0, bounds.y0));
            let width = projection.rect_to_window(bounds).size.width;
            if width < MIN_TITLED_WIDTH {
                continue;
            }
            let origin = point(corner.x, corner.y - font.line_height - metrics::SPACE_1);
            let rect = Bounds::new(origin, size(width, font.line_height));
            self.painted.push((frame, rect));
            if hidden.contains(&frame) {
                continue;
            }
            let current = self
                .lines
                .get(&frame)
                .is_some_and(|title| title.name == node.name && title.color == colors.text_2);
            // Always one, so a slow machine still gets there.
            if !current && laid_out && laying_out_since.elapsed() >= LAYOUT_BUDGET {
                // The rest appear over the next frames.
                window.request_animation_frame();
                continue;
            }
            if !current {
                laid_out = true;
                let name: SharedString = node.name.clone().into();
                let title = TitleLine {
                    name: node.name.clone(),
                    color: colors.text_2,
                    line: painter.title_line(&name, window),
                };
                self.lines.insert(frame, title);
            }
            let line = &self.lines[&frame].line;
            painter.frame_title(line, origin, width, window, cx);
            let title = line.width;
            let status = match node.dev_status {
                DevStatus::None => None,
                DevStatus::ReadyForDev => Some(("Ready for dev", colors.success)),
                DevStatus::Completed => Some(("Completed", colors.text_2)),
            };
            if let Some((label, color)) = status {
                let offset = title.min(width) + metrics::SPACE_2;
                let at = point(origin.x + offset, origin.y);
                let room = width - offset;
                painter.status_badge(&label.into(), color, at, font.line_height, room, window, cx);
            }
        }
    }

    /// Where the title of `frame` was painted in the last frame.
    pub fn bounds(&self, frame: NodeId) -> Option<Bounds<Pixels>> {
        self.painted
            .iter()
            .find(|(id, _)| *id == frame)
            .map(|(_, bounds)| *bounds)
    }

    /// The titled (top-level) frames as of the last paint.
    pub fn frames(&self) -> &[NodeId] {
        self.cache
            .as_ref()
            .map(|cache| cache.frames.as_slice())
            .unwrap_or_default()
    }

    /// The frame whose title is under `position`, if any.
    pub fn at(&self, position: ScreenPoint<Pixels>) -> Option<NodeId> {
        self.painted
            .iter()
            .rev()
            .find(|(_, bounds)| bounds.contains(&position))
            .map(|(frame, _)| *frame)
    }
}

/// The frames that show a title: frames on the page or directly in a
/// section on it.
fn top_level_frames(document: &Document, page: NodeId, picker: &Picker) -> Vec<NodeId> {
    let mut frames = Vec::new();
    for child in document.children(page) {
        let Some(node) = document.node(*child) else {
            continue;
        };
        if node.kind == NodeKind::Section {
            frames.extend(
                document
                    .children(*child)
                    .iter()
                    .filter(|id| picker.is_top_level_frame(**id)),
            );
        } else if picker.is_top_level_frame(*child) {
            frames.push(*child);
        }
    }
    frames
}
