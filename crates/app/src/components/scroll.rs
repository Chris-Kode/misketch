//! Scroll areas with an unobtrusive scrollbar: a thin `--rule-strong` thumb
//! that appears only when content overflows and can be dragged.

use gpui::{
    AnyElement, App, Bounds, CursorStyle, DispatchPhase, ElementId, IntoElement, MouseButton,
    MouseDownEvent, Pixels, ScrollHandle, Window, canvas, div, fill, point, prelude::*, px,
};

use super::drag::pointer_capture;
use crate::theme::{Theme, metrics};

/// A vertically scrolling region with a scrollbar.
#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    handle: Option<ScrollHandle>,
    children: Vec<AnyElement>,
}

impl ScrollArea {
    /// A scroll area filling its parent.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            handle: None,
            children: Vec::new(),
        }
    }

    /// Shares a handle so the owner can read or set the scroll position.
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = self.handle.unwrap_or_else(|| {
            window
                .use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::new())
                .read(cx)
                .clone()
        });
        div()
            .relative()
            .size_full()
            .min_h_0()
            .child(
                div()
                    .id(self.id.clone())
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&handle)
                    .children(self.children),
            )
            .child(Scrollbar::new(self.id, handle))
    }
}

/// The scrollbar of a region scrolled by `handle`. Place it as the last child
/// of a relatively positioned container that the region fills.
#[derive(IntoElement)]
pub struct Scrollbar {
    id: ElementId,
    handle: ScrollHandle,
}

#[derive(Default)]
struct ThumbDrag {
    /// Pointer y and scroll offset when the drag began.
    origin: Option<(Pixels, Pixels)>,
}

impl Scrollbar {
    /// A scrollbar for `handle`. `id` must be unique among siblings.
    pub fn new(id: impl Into<ElementId>, handle: ScrollHandle) -> Self {
        Self {
            id: id.into(),
            handle,
        }
    }
}

/// Where the thumb sits inside `track`, or `None` when nothing overflows.
fn thumb_bounds(handle: &ScrollHandle, track: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    let viewport = handle.bounds().size.height;
    let overflow = handle.max_offset().y;
    if overflow <= px(0.) || viewport <= px(0.) {
        return None;
    }
    let length = (viewport * (viewport / (viewport + overflow))).max(metrics::SPACE_5);
    let progress = (-handle.offset().y / overflow).clamp(0., 1.);
    let top = track.top() + (track.size.height - length) * progress;
    Some(Bounds::new(
        point(track.right() - metrics::SCROLLBAR - metrics::HAIRLINE, top),
        gpui::size(metrics::SCROLLBAR, length),
    ))
}

impl RenderOnce for Scrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let drag = window.use_keyed_state(
            ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "scrollbar".into()),
            cx,
            |_, _| ThumbDrag::default(),
        );
        let color = Theme::of(cx).colors().rule_strong;
        let handle = self.handle.clone();
        let dragging = drag.read(cx).origin;
        let start_drag = drag.clone();
        div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(metrics::SCROLLBAR + metrics::HAIRLINE * 2.)
            .child(
                canvas(
                    {
                        let handle = handle.clone();
                        move |bounds, _, _| thumb_bounds(&handle, bounds)
                    },
                    move |_, thumb, window, _| {
                        let Some(thumb) = thumb else { return };
                        window.paint_quad(fill(thumb, color));
                        let handle = handle.clone();
                        let start_drag = start_drag.clone();
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble
                                && event.button == MouseButton::Left
                                && thumb.dilate(metrics::HAIRLINE).contains(&event.position)
                            {
                                let offset = handle.offset().y;
                                start_drag.update(cx, |drag, _| {
                                    drag.origin = Some((event.position.y, offset))
                                });
                                cx.stop_propagation();
                                window.refresh();
                            }
                        });
                    },
                )
                .size_full(),
            )
            .when_some(dragging, |this, (pointer_origin, offset_origin)| {
                let handle = self.handle.clone();
                let end_drag = drag.clone();
                this.child(pointer_capture(
                    CursorStyle::Arrow,
                    move |event, _, _| {
                        let viewport = handle.bounds().size.height;
                        let overflow = handle.max_offset().y;
                        if viewport <= px(0.) {
                            return;
                        }
                        let ratio = (viewport + overflow) / viewport;
                        let moved = (event.position.y - pointer_origin) * ratio;
                        let y = (offset_origin - moved).clamp(-overflow, px(0.));
                        handle.set_offset(point(handle.offset().x, y));
                    },
                    move |_, _, cx| end_drag.update(cx, |drag, _| drag.origin = None),
                ))
            })
    }
}
