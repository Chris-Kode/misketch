//! Annotations on the canvas (Dev Mode): a pin at the top-right corner of
//! each annotated layer that shows the note and its pointed-out property
//! values on hover, or kept open by a click. Pins are canvas chrome: they
//! are never exported or presented.
//!
//! [`Annotations`] reads the page's notes with `annotation.list` only when
//! the document changes.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Entity, IntoElement, ParentElement, Pixels, Point as ScreenPoint, Styled,
    Window, div, point, prelude::*,
};
use misketch_core::NodeId;
use misketch_core::geometry::Point;
use misketch_editor::commands::{AnnotationEntry, AnnotationList};

use super::viewport::Projection;
use crate::icons::Icon;
use crate::session::Session;
use crate::theme::{Theme, ThemeStyled, TypeStyle, metrics};

/// One annotation: its layer and position in the layer's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinRef {
    /// The annotated layer.
    pub layer: NodeId,
    /// The annotation's index in the layer's list.
    pub index: usize,
}

/// Called with a pin when it is clicked (`true`) or hovered (`true` on
/// enter, `false` on leave).
pub type PinHandler = Rc<dyn Fn(PinRef, bool, &mut Window, &mut App)>;

/// The page's annotations. See the module documentation.
///
/// Reading every layer of a page for notes costs about as much as the page
/// is large, so the full read happens when the page changes or edits pause
/// ([`Annotations::rescan`]); on every other revision only the layers known
/// to carry notes are read again, so pins follow a drag at no cost.
#[derive(Default)]
pub struct Annotations {
    cache: Option<Cached>,
}

struct Cached {
    page: NodeId,
    revision: u64,
    /// Whether the next read covers the whole page.
    rescan: bool,
    entries: Vec<AnnotationEntry>,
}

impl Annotations {
    /// The annotations of `page` as of the current revision, for the layers
    /// known to carry notes (the whole page after [`Annotations::rescan`]
    /// or on a new page).
    pub fn entries(
        &mut self,
        session: &Entity<Session>,
        page: NodeId,
        cx: &mut App,
    ) -> &[AnnotationEntry] {
        let revision = session.read(cx).editor().document().revision();
        let (scan, known) = match &self.cache {
            Some(cached) if cached.page == page && !cached.rescan => {
                if cached.revision == revision {
                    return &self.cache.as_ref().expect("just matched").entries;
                }
                let mut layers: Vec<NodeId> =
                    cached.entries.iter().map(|entry| entry.layer).collect();
                layers.dedup();
                (false, layers)
            }
            _ => (true, Vec::new()),
        };
        let entries = session.update(cx, |session, cx| {
            if scan {
                return session
                    .run(
                        AnnotationList {
                            layer: None,
                            page: Some(page),
                        },
                        cx,
                    )
                    .unwrap_or_default();
            }
            known
                .into_iter()
                .flat_map(|layer| {
                    session
                        .run(
                            AnnotationList {
                                layer: Some(layer),
                                page: None,
                            },
                            cx,
                        )
                        .unwrap_or_default()
                })
                .collect()
        });
        &self
            .cache
            .insert(Cached {
                page,
                revision,
                rescan: false,
                entries,
            })
            .entries
    }

    /// Reads the whole page again on the next call to
    /// [`Annotations::entries`], to find notes added or removed anywhere.
    pub fn rescan(&mut self) {
        if let Some(cached) = &mut self.cache {
            cached.rescan = true;
        }
    }
}

/// The pins of `entries` in the canvas region, and the card of `shown`.
/// `on_click` toggles a pin open; `on_hover` reports the pointer entering
/// or leaving one.
pub fn pins(
    entries: &[AnnotationEntry],
    projection: &Projection,
    shown: Option<PinRef>,
    on_click: PinHandler,
    on_hover: PinHandler,
    cx: &App,
) -> Vec<AnyElement> {
    let colors = *Theme::of(cx).colors();
    let visible = projection.visible_page();
    let mut elements = Vec::new();
    for entry in entries {
        let [x, y, width, _] = entry.bounds;
        let corner = Point::new(x + width, y);
        if corner.x < visible.x0 || corner.x > visible.x1 + 1.0 || corner.y < visible.y0 - 1.0 {
            continue;
        }
        if corner.y > visible.y1 {
            continue;
        }
        let pin = PinRef {
            layer: entry.layer,
            index: entry.index,
        };
        let at = to_region(projection, corner);
        // Several notes on one layer line up to the right of its corner.
        let offset = (metrics::TAG_HEIGHT + metrics::SPACE_1) * entry.index as f32;
        let origin = point(at.x + metrics::SPACE_1 + offset, at.y - metrics::TAG_HEIGHT);
        let (click, hover) = (on_click.clone(), on_hover.clone());
        elements.push(
            div()
                .id(("annotation-pin", entry.layer.0 * 64 + entry.index as u64))
                .occlude()
                .absolute()
                .left(origin.x)
                .top(origin.y)
                .size(metrics::TAG_HEIGHT)
                .flex()
                .items_center()
                .justify_center()
                .bg(colors.surface_raised)
                .border(metrics::HAIRLINE)
                .border_color(if shown == Some(pin) {
                    colors.accent
                } else {
                    colors.rule_strong
                })
                .text_color(colors.text_2)
                .child(Icon::Text.element().size(metrics::FLOW_ICON))
                .on_click(move |_, window, cx| click(pin, true, window, cx))
                .on_hover(move |hovered, window, cx| hover(pin, *hovered, window, cx))
                .into_any_element(),
        );
        if shown == Some(pin) {
            elements.push(card(
                entry,
                point(origin.x, origin.y + metrics::TAG_HEIGHT + metrics::SPACE_1),
                cx,
            ));
        }
    }
    elements
}

/// The note's card under its pin: the text, then each pointed-out property
/// and its value in mono.
fn card(entry: &AnnotationEntry, origin: ScreenPoint<Pixels>, cx: &App) -> AnyElement {
    let theme = Theme::of(cx);
    let colors = theme.colors();
    let values = entry.values.iter().map(|(name, value)| {
        let value = shown_value(value);
        div()
            .flex()
            .justify_between()
            .type_style(TypeStyle::Tag)
            .child(
                div()
                    .text_color(colors.text_2)
                    .child(name.replace('_', " ")),
            )
            .child(div().text_color(colors.text).child(value))
    });
    div()
        .id(("annotation-card", entry.layer.0 * 64 + entry.index as u64))
        .occlude()
        .absolute()
        .left(origin.x)
        .top(origin.y)
        .w(metrics::INSPECTOR_POPOVER_WIDTH)
        .p(metrics::SPACE_2)
        .flex()
        .flex_col()
        .gap(metrics::SPACE_1)
        .floating(theme)
        .child(
            div()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text)
                .child(entry.text.clone()),
        )
        .children(values)
        .into_any_element()
}

fn to_region(projection: &Projection, at: Point) -> ScreenPoint<Pixels> {
    let window = projection.to_window(at);
    let origin = projection.region().origin;
    point(window.x - origin.x, window.y - origin.y)
}

/// A property value as the card shows it: strings without quotes, lists
/// joined with commas.
fn shown_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(items) => {
            items.iter().map(shown_value).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}
