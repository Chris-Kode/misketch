//! Other actors on the canvas (DESIGN.md §7): their cursors with name tags
//! and status lines, gliding between updates, and their selections, solid
//! while editing and dashed while reading.

use std::collections::HashMap;

use gpui::{AnyElement, App, IntoElement, Pixels, SharedString, point, px};
use misketch_core::geometry::Point;
use misketch_editor::{ActorId, ActorKind, Editor, PresenceColor as EditorColor, Status};

use super::viewport::Projection;
use crate::actor::{Actor, ActorCursor, CursorGlide, SelectionMode, SelectionOutline};
use crate::theme::PresenceColor;

/// Everyone else on your page, with gliding cursors.
#[derive(Default)]
pub struct Presence {
    /// Cursor positions in page coordinates, gliding toward their targets.
    glides: HashMap<ActorId, CursorGlide>,
}

impl Presence {
    /// Follows the editor's actors: cursors that moved start gliding to
    /// their new positions. Call when an actor changes.
    pub fn update(&mut self, editor: &Editor, cx: &App) {
        let you = editor.you();
        let page = editor.actor(you).map(|actor| actor.page);
        let mut seen = Vec::new();
        for actor in editor.actors() {
            if actor.id == you || Some(actor.page) != page {
                continue;
            }
            let Some(cursor) = actor.cursor else { continue };
            let target = as_pixels(cursor);
            seen.push(actor.id);
            self.glides
                .entry(actor.id)
                .and_modify(|glide| {
                    if glide.target() != target {
                        glide.travel_to(target, cx);
                    }
                })
                .or_insert_with(|| CursorGlide::at(target));
        }
        self.glides.retain(|id, _| seen.contains(id));
    }

    /// Whether a cursor is still gliding (request another frame).
    pub fn is_moving(&self) -> bool {
        self.glides.values().any(CursorGlide::is_moving)
    }

    /// The selections and cursors of everyone else on your page, positioned
    /// inside the canvas region for `projection`. Selections come first so
    /// cursors draw over them.
    pub fn elements(&self, editor: &Editor, projection: &Projection) -> Vec<AnyElement> {
        let you = editor.you();
        let document = editor.document();
        let region = projection.region().origin;
        let to_region = |page: Point| projection.to_window(page) - region;
        let mut selections = Vec::new();
        let mut cursors = Vec::new();
        for actor in editor.actors() {
            if actor.id == you || actor.page != projection.page() {
                continue;
            }
            let shown = shown_actor(actor.kind, &actor.name, actor.color);
            let status = status_text(&actor.status);
            let (layers, mode) = match &actor.status {
                Status::Reading { layers } => (layers.as_slice(), SelectionMode::Reading),
                _ => (actor.selection.as_slice(), SelectionMode::Editing),
            };
            if let Some(bounds) = document.bounds_of(layers.iter().copied()) {
                let window = projection.rect_to_window(bounds);
                let mut bounds = window;
                bounds.origin -= region;
                selections.push(
                    SelectionOutline::new(&shown, bounds, mode)
                        .status(status.clone())
                        .into_any_element(),
                );
            }
            if let Some(glide) = self.glides.get(&actor.id) {
                let at = glide.position();
                let position = to_region(Point::new(f64::from(at.x), f64::from(at.y)));
                cursors.push(
                    ActorCursor::new(&shown, position)
                        .status(status)
                        .idle(actor.status == Status::Idle)
                        .into_any_element(),
                );
            }
        }
        selections.extend(cursors);
        selections
    }
}

/// How the shell's Actor component draws an editor actor.
pub fn shown_actor(kind: ActorKind, name: &str, color: EditorColor) -> Actor {
    match kind {
        ActorKind::Agent => Actor::agent(name.to_string()),
        ActorKind::Human => Actor {
            name: name.to_string().into(),
            kind: crate::actor::ActorKind::Human,
            color: match color {
                EditorColor::Agent => PresenceColor::Agent,
                EditorColor::Human(order) => {
                    PresenceColor::Human(usize::from(order.saturating_sub(1)))
                }
            },
        },
    }
}

/// The status line after an actor's name (DESIGN.md §7.3).
pub fn status_text(status: &Status) -> Option<SharedString> {
    let text = match status {
        Status::Idle => return None,
        Status::Reading { layers } => format!(
            "reading {} {}",
            layers.len(),
            if layers.len() == 1 { "layer" } else { "layers" }
        ),
        Status::Editing => "editing".into(),
        Status::Typing => "typing".into(),
        Status::NeedsAnswer => "needs an answer".into(),
        Status::Done { changes } => format!(
            "done · {changes} {}",
            if *changes == 1 { "change" } else { "changes" }
        ),
        Status::Stopped => "stopped".into(),
    };
    Some(text.into())
}

/// A page point carried in GPUI's point type, so the shell's cursor glide
/// can interpolate it.
fn as_pixels(page: Point) -> gpui::Point<Pixels> {
    point(px(page.x as f32), px(page.y as f32))
}
