//! Claude on the canvas (DESIGN.md §7): its cursors with name tags and
//! status lines, gliding between updates, and its selections, solid while
//! editing and dashed while reading. The status rides on the cursor's tag;
//! the selection's tag carries the name only (or the status too when the
//! actor shows no cursor). An agent's tag names what it is doing
//! (`reading Header`, `creating 12 layers`) while its run works. When a run
//! finishes, the outline clears after 600ms and the tag returns to the name
//! after 4s (DESIGN.md §7.3); a stopped run's outline clears at once.
//!
//! Agents come and go (DESIGN.md §9): an agent's cursor and tag fade in over
//! `--duration-2` when it joins, and fade out over `--duration-2` after it
//! has left the file, so this keeps drawing a departed agent's cursor for
//! that long. With reduced motion both are instant.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{AnyElement, App, IntoElement, Pixels, SharedString, point, px};
use misketch_core::NodeId;
use misketch_core::geometry::{Point, Rect};
use misketch_editor::{ActorId, ActorKind, Editor, Status};

use super::viewport::Projection;
use crate::actor::{Actor, ActorCursor, CursorGlide, SelectionMode, SelectionOutline};
use crate::theme::{Theme, motion};

/// The agents on your page, with gliding cursors.
#[derive(Default)]
pub struct Presence {
    /// Cursor positions in page coordinates, gliding toward their targets.
    glides: HashMap<ActorId, CursorGlide>,
    /// When each actor's run ended, for clearing its outline and status.
    finished: HashMap<ActorId, (Status, Instant)>,
    /// Agents whose cursor is fading in: when it appeared, and over how
    /// long.
    arriving: HashMap<ActorId, Fade>,
    /// How each cursor on your page was last drawn, to draw it fading out
    /// once its agent has left.
    last_seen: HashMap<ActorId, (Actor, Status)>,
    /// Agents that have left the file, their cursors fading out.
    departing: Vec<Departing>,
    /// Which cursor moved when: each one's latest move, numbered.
    moved: HashMap<ActorId, u64>,
    moves: u64,
}

/// A fade in or out over `duration`, from `started`.
#[derive(Clone, Copy)]
struct Fade {
    started: Instant,
    duration: Duration,
}

impl Fade {
    fn new(cx: &App) -> Self {
        Self {
            started: Instant::now(),
            duration: Theme::of(cx).duration(motion::DURATION_2),
        }
    }

    /// How far along it is, eased, from 0 to 1.
    fn progress(&self) -> f32 {
        if self.duration.is_zero() {
            return 1.;
        }
        motion::ease(self.started.elapsed().as_secs_f32() / self.duration.as_secs_f32())
    }

    fn is_running(&self) -> bool {
        self.started.elapsed() < self.duration
    }
}

/// An agent's cursor drawn after the agent left the file, fading out.
struct Departing {
    actor: Actor,
    status: Option<SharedString>,
    /// Where the cursor was, in page coordinates.
    at: gpui::Point<Pixels>,
    fade: Fade,
}

impl Presence {
    /// Follows the editor's actors: cursors that moved start gliding to
    /// their new positions, agents that joined start fading in and agents
    /// that left start fading out, and finished runs start their clearing
    /// timers. Call when an actor changes. Returns how long until the next
    /// timed change (an outline or status clearing), if one is pending:
    /// redraw then.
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
            let joined = !self.glides.contains_key(&actor.id);
            if self
                .glides
                .get(&actor.id)
                .is_none_or(|glide| glide.target() != target)
            {
                self.moves += 1;
                self.moved.insert(actor.id, self.moves);
            }
            self.glides
                .entry(actor.id)
                .and_modify(|glide| {
                    if glide.target() != target {
                        glide.travel_to(target, cx);
                    }
                })
                .or_insert_with(|| CursorGlide::at(target));
            if joined && actor.kind == ActorKind::Agent {
                self.arriving.insert(actor.id, Fade::new(cx));
            }
            self.last_seen
                .insert(actor.id, (Actor::from_editor(actor), actor.status.clone()));
        }
        let present: Vec<ActorId> = editor.actors().map(|actor| actor.id).collect();
        let fade = Fade::new(cx);
        for (id, glide) in &self.glides {
            if seen.contains(id) || present.contains(id) || fade.duration.is_zero() {
                continue;
            }
            // Left the file (not just your page): an agent fades out.
            if let Some((actor, status)) = self.last_seen.get(id)
                && actor.is_agent()
            {
                self.departing.push(Departing {
                    actor: actor.clone(),
                    status: status_text(status),
                    at: glide.position(),
                    fade,
                });
            }
        }
        self.glides.retain(|id, _| seen.contains(id));
        self.moved.retain(|id, _| seen.contains(id));
        self.last_seen.retain(|id, _| seen.contains(id));
        self.arriving
            .retain(|id, fade| seen.contains(id) && fade.is_running());
        self.departing
            .retain(|departing| departing.fade.is_running());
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

    /// Whether a cursor is still gliding or fading (request another frame).
    pub fn is_moving(&self) -> bool {
        self.glides.values().any(CursorGlide::is_moving)
            || self.arriving.values().any(Fade::is_running)
            || self
                .departing
                .iter()
                .any(|departing| departing.fade.is_running())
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

    /// The working agent whose cursor lies outside `visible` (a page area)
    /// and moved last, with where its cursor is: whom *Jump to Claude* goes
    /// to.
    pub fn away(&self, editor: &Editor, visible: Rect) -> Option<(ActorId, Point)> {
        let you = editor.actor(editor.you())?;
        editor
            .actors()
            .filter(|actor| {
                actor.kind == ActorKind::Agent
                    && actor.page == you.page
                    && matches!(actor.status, Status::Reading { .. } | Status::Editing)
            })
            .filter_map(|actor| Some((actor.id, actor.cursor?)))
            .filter(|(_, cursor)| !visible.contains(*cursor))
            .max_by_key(|(actor, _)| self.moved.get(actor).copied())
    }

    /// The selections and cursors of everyone else on your page, positioned
    /// inside the canvas region for `projection`. Selections come first so
    /// cursors draw over them. `activity` names what an agent actor is
    /// doing while its run works (`creating 12 layers`), or `None` where it
    /// does not know; its tag then reads as the editor's status
    /// (`editing`, `reading 3 layers`). `thread` names the actor's thread
    /// where the tag should say it, before the status.
    pub fn elements(
        &self,
        editor: &Editor,
        projection: &Projection,
        activity: &dyn Fn(ActorId) -> Option<String>,
        thread: &dyn Fn(ActorId) -> Option<String>,
    ) -> Vec<AnyElement> {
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
            let shown = Actor::from_editor(actor);
            let (outlined, mut status) = self.shown_state(actor.id, &actor.status);
            if actor.kind == ActorKind::Agent
                && matches!(actor.status, Status::Reading { .. } | Status::Editing)
                && let Some(doing) = activity(actor.id)
            {
                status = Some(doing.into());
            }
            if let Some(thread) = thread(actor.id) {
                status = Some(match status {
                    Some(status) => format!("{thread} · {status}").into(),
                    None => thread.into(),
                });
            }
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
                let opacity = self.arriving.get(&actor.id).map_or(1., Fade::progress);
                cursors.push(
                    ActorCursor::new(&shown, position)
                        .status(status)
                        .opacity(opacity)
                        .into_any_element(),
                );
            }
        }
        for departing in &self.departing {
            let position = to_region(Point::new(
                f64::from(departing.at.x),
                f64::from(departing.at.y),
            ));
            cursors.push(
                ActorCursor::new(&departing.actor, position)
                    .status(departing.status.clone())
                    .opacity(1. - departing.fade.progress())
                    .into_any_element(),
            );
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
