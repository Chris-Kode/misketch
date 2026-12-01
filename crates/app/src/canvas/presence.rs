//! Other actors on the canvas (DESIGN.md §7): their cursors with name tags
//! and status lines, gliding between updates, and their selections, solid
//! while editing and dashed while reading. The status rides on the cursor's
//! tag; the selection's tag carries the name only (or the status too when
//! the actor shows no cursor). When a run finishes, the outline clears
//! after 600ms and the tag returns to the name after 4s (DESIGN.md §7.3);
//! a stopped run's outline clears at once.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{AnyElement, App, IntoElement, Pixels, SharedString, point, px};
use misketch_core::NodeId;
use misketch_core::geometry::Point;
use misketch_editor::{ActorId, ActorKind, Editor, PresenceColor as EditorColor, Status};

use super::viewport::Projection;
use crate::actor::{Actor, ActorCursor, CursorGlide, SelectionMode, SelectionOutline};
use crate::theme::{PresenceColor, motion};

/// Everyone else on your page, with gliding cursors.
#[derive(Default)]
pub struct Presence {
    /// Cursor positions in page coordinates, gliding toward their targets.
    glides: HashMap<ActorId, CursorGlide>,
    /// When each actor's run ended, for clearing its outline and status.
    finished: HashMap<ActorId, (Status, Instant)>,
}

impl Presence {
    /// Follows the editor's actors: cursors that moved start gliding to
    /// their new positions, and finished runs start their clearing timers.
    /// Call when an actor changes. Returns how long until the next timed
    /// change (an outline or status clearing), if one is pending: redraw
    /// then.
    pub fn update(&mut self, editor: &Editor, cx: &App) -> Option<Duration> {
        self.track_finished(editor);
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
        self.next_change()
    }

    fn track_finished(&mut self, editor: &Editor) {
        let mut ended = HashMap::new();
        for actor in editor.actors() {
            if matches!(actor.status, Status::Done { .. } | Status::Stopped) {
                let since = match self.finished.get(&actor.id) {
                    Some((status, since)) if *status == actor.status => *since,
                    _ => Instant::now(),
                };
                ended.insert(actor.id, (actor.status.clone(), since));
            }
        }
        self.finished = ended;
    }

    /// How long until a finished run's outline or status clears.
    pub fn next_change(&self) -> Option<Duration> {
        self.finished
            .values()
            .filter_map(|(status, since)| {
                let elapsed = since.elapsed();
                let deadline = match status {
                    Status::Done { .. } if elapsed < motion::DONE_OUTLINE => motion::DONE_OUTLINE,
                    Status::Done { .. } => motion::DONE_STATUS,
                    _ => return None,
                };
                deadline.checked_sub(elapsed)
            })
            .min()
    }

    /// Whether `actor`'s selection outline shows, and its status line.
    fn shown_state(&self, actor: ActorId, status: &Status) -> (bool, Option<SharedString>) {
        let elapsed = self.finished.get(&actor).map(|(_, since)| since.elapsed());
        match (status, elapsed) {
            (Status::Done { .. }, Some(elapsed)) => (
                elapsed < motion::DONE_OUTLINE,
                (elapsed < motion::DONE_STATUS)
                    .then(|| status_text(status))
                    .flatten(),
            ),
            (Status::Stopped, _) => (false, status_text(status)),
            _ => (true, status_text(status)),
        }
    }

    /// Whether a cursor is still gliding (request another frame).
    pub fn is_moving(&self) -> bool {
        self.glides.values().any(CursorGlide::is_moving)
    }

    /// The layers on `page` whose top-left corner carries another actor's
    /// selection tag right now. A frame's title would sit under that tag.
    pub fn tagged_layers(&self, editor: &Editor, page: NodeId) -> Vec<NodeId> {
        let document = editor.document();
        let mut tagged = Vec::new();
        for actor in editor.actors() {
            if actor.id == editor.you() || actor.page != page {
                continue;
            }
            let (outlined, _) = self.shown_state(actor.id, &actor.status);
            let (layers, _) = outlined_layers(actor);
            let Some(outline) = document
                .bounds_of(layers.iter().copied())
                .filter(|_| outlined)
            else {
                continue;
            };
            tagged.extend(layers.iter().copied().filter(|layer| {
                let bounds = document.world_bounds(*layer);
                bounds.x0 == outline.x0 && bounds.y0 == outline.y0
            }));
        }
        tagged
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
            let (outlined, status) = self.shown_state(actor.id, &actor.status);
            let (layers, mode) = outlined_layers(actor);
            let glide = self.glides.get(&actor.id);
            if outlined && let Some(bounds) = document.bounds_of(layers.iter().copied()) {
                let window = projection.rect_to_window(bounds);
                let mut bounds = window;
                bounds.origin -= region;
                let tag_status = glide.is_none().then(|| status.clone()).flatten();
                selections.push(
                    SelectionOutline::new(&shown, bounds, mode)
                        .status(tag_status)
                        .into_any_element(),
                );
            }
            if let Some(glide) = glide {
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

/// The layers an actor's selection outline goes around, and how it is drawn:
/// what it is reading while it reads, otherwise what it has selected.
fn outlined_layers(actor: &misketch_editor::Actor) -> (&[NodeId], SelectionMode) {
    match &actor.status {
        Status::Reading { layers } => (layers.as_slice(), SelectionMode::Reading),
        _ => (actor.selection.as_slice(), SelectionMode::Editing),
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
