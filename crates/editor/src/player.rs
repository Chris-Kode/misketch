//! Playing a prototype: a headless state machine that a presentation
//! window (or the agent, through commands) drives with pointer and key
//! events and asks what to draw.
//!
//! Time is always passed in, in milliseconds on any clock that only moves
//! forward; nothing here runs on its own.

use std::collections::HashMap;

use kurbo::{Point, Rect, Size, Vec2};
use misketch_core::prototype::{
    Action, Direction, FramePlacement, OverlayPosition, ScreenRef, Side, Stage, StageItem, Staged,
    Transition, TransitionFrame, TransitionKind, Trigger, screen_of, stage, transition_frame,
};
use misketch_core::{Color, Document, NodeId, NodeKind, PaintKind};

/// How far the pointer moves while pressed before it counts as a drag, in
/// pixels.
const DRAG_DISTANCE: f64 = 4.0;

/// Why a prototype cannot be played.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlayerError {
    /// The starting layer is not a top-level frame.
    #[error(
        "Layer {0} is not a top-level frame, so a prototype cannot start on it. Start on a frame placed directly on the page."
    )]
    NotAScreen(NodeId),
}

/// A prototype being played: the screen shown, open overlays, the way back,
/// scroll offsets and the effect of variable and variant changes, which
/// stay inside the player and never change the file.
#[derive(Clone, Debug)]
pub struct Player {
    start: NodeId,
    state: PlayState,
    page: NodeId,
    animation: Option<Animation>,
    scrolling: Option<ScrollAnimation>,
    timers: Vec<Timer>,
    pointer: Pointer,
    /// What to go back to when the pointer leaves a layer with a hover
    /// interaction, by layer.
    hover_restore: Vec<(NodeId, Box<PlayState>)>,
    /// What to go back to when the pointer is released after a press
    /// interaction.
    press_restore: Option<Box<PlayState>>,
    links: Vec<String>,
}

/// Everything a hover or press interaction undoes.
#[derive(Clone, Debug)]
struct PlayState {
    document: Document,
    screen: NodeId,
    overlays: Vec<OpenOverlay>,
    history: Vec<Visit>,
    scroll: HashMap<NodeId, Vec2>,
}

/// An open overlay.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenOverlay {
    /// The frame shown.
    pub frame: NodeId,
    /// Its top-left corner on the screen.
    pub position: Point,
    /// Whether clicking outside it closes it.
    pub close_on_click_outside: bool,
    /// The color drawn over what is behind it.
    pub background: Option<Color>,
}

/// A screen to go back to.
#[derive(Clone, Debug)]
struct Visit {
    screen: NodeId,
    scroll: HashMap<NodeId, Vec2>,
    transition: Transition,
}

/// What is shown changing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    Base,
    Overlay(usize),
}

/// A running change of screen or overlay.
#[derive(Clone, Debug)]
struct Animation {
    layer: Layer,
    /// What was shown before; `None` when the frame appears.
    from: Option<Outgoing>,
    to: NodeId,
    transition: Transition,
    started: f64,
}

/// The side of a transition being left.
#[derive(Clone, Debug)]
struct Outgoing {
    /// The document it was in, when that was another state (a variant
    /// change); `None` for the player's own document.
    document: Option<Box<Document>>,
    frame: NodeId,
    scroll: HashMap<NodeId, Vec2>,
}

impl Animation {
    fn progress(&self, now: f64) -> f64 {
        progress(&self.transition, self.started, now)
    }
}

/// A running scroll to a layer.
#[derive(Clone, Debug)]
struct ScrollAnimation {
    frame: NodeId,
    from: Vec2,
    to: Vec2,
    transition: Transition,
    started: f64,
}

/// An after-delay interaction waiting for its time.
#[derive(Clone, Debug)]
struct Timer {
    due: f64,
    frame: NodeId,
    source: NodeId,
    action: Action,
}

#[derive(Clone, Debug, Default)]
struct Pointer {
    down: Option<Point>,
    last: Option<Point>,
    dragged: bool,
    hovered: Vec<NodeId>,
}

/// A transition that is running, as reported by [`Player::transition`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunningTransition {
    /// The transition.
    pub transition: Transition,
    /// The share of its duration that has passed, 0 to 1.
    pub progress: f64,
}

fn progress(transition: &Transition, started: f64, now: f64) -> f64 {
    if transition.is_instant() {
        return 1.0;
    }
    ((now - started) / f64::from(transition.duration_ms)).clamp(0.0, 1.0)
}

impl Player {
    /// Starts playing on `screen`, a top-level frame of `document`, at time
    /// `now`. The player keeps its own copy of the document.
    ///
    /// # Errors
    ///
    /// Fails if `screen` is not a top-level frame.
    pub fn new(document: &Document, screen: NodeId, now: f64) -> Result<Self, PlayerError> {
        if screen_of(document, screen) != Some(screen) {
            return Err(PlayerError::NotAScreen(screen));
        }
        let page = document.page_of(screen).expect("screens are on pages");
        let mut player = Self {
            start: screen,
            state: PlayState {
                document: document.clone(),
                screen,
                overlays: Vec::new(),
                history: Vec::new(),
                scroll: HashMap::new(),
            },
            page,
            animation: None,
            scrolling: None,
            timers: Vec::new(),
            pointer: Pointer::default(),
            hover_restore: Vec::new(),
            press_restore: None,
            links: Vec::new(),
        };
        player.schedule_timers(screen, now);
        Ok(player)
    }

    /// The player's copy of the document, with the variable and variant
    /// changes made while playing.
    pub fn document(&self) -> &Document {
        &self.state.document
    }

    /// The frame the player started on, to restart from.
    pub fn start(&self) -> NodeId {
        self.start
    }

    /// The top-level frame shown (the one being shown, during a transition).
    pub fn screen(&self) -> NodeId {
        self.state.screen
    }

    /// The open overlays, bottom first.
    pub fn overlays(&self) -> &[OpenOverlay] {
        &self.state.overlays
    }

    /// Whether [`Player::back`] has anything to do: an overlay to close or
    /// a screen to return to.
    pub fn can_go_back(&self) -> bool {
        !self.state.overlays.is_empty() || !self.state.history.is_empty()
    }

    /// The size of the presentation screen: the page's device, or the
    /// current frame's size without one.
    pub fn size(&self) -> Size {
        let document = &self.state.document;
        match document
            .node(self.page)
            .and_then(|page| page.prototype.device.as_ref())
        {
            Some(device) => Size::new(device.width, device.height),
            None => document
                .node(self.state.screen)
                .map(|node| node.size)
                .unwrap_or_default(),
        }
    }

    /// The color around and behind the screen: the page's presentation
    /// background, else its canvas color.
    pub fn background(&self) -> Color {
        let page = self.state.document.node(self.page);
        page.and_then(|page| page.prototype.background)
            .or_else(|| {
                page.and_then(|page| page.fills.first())
                    .and_then(|paint| match &paint.kind {
                        PaintKind::Solid { color } => Some(*color),
                        _ => None,
                    })
            })
            .unwrap_or(Color::rgb(0x1E, 0x1E, 0x1E))
    }

    /// The transition running at `now`, if any.
    pub fn transition(&self, now: f64) -> Option<RunningTransition> {
        let animation = self.animation.as_ref()?;
        let progress = animation.progress(now);
        (progress < 1.0).then_some(RunningTransition {
            transition: animation.transition,
            progress,
        })
    }

    /// Whether anything is still moving at `now` (a transition or a
    /// scroll), so the window should keep drawing frames.
    pub fn is_animating(&self, now: f64) -> bool {
        self.transition(now).is_some()
            || self
                .scrolling
                .as_ref()
                .is_some_and(|scroll| progress(&scroll.transition, scroll.started, now) < 1.0)
    }

    /// When everything moving at `now` has finished: the end of the
    /// running transition and scroll, or `now` if nothing moves.
    pub fn idle_at(&self, now: f64) -> f64 {
        let end = |transition: &Transition, started: f64| {
            if transition.is_instant() {
                now
            } else {
                started + f64::from(transition.duration_ms)
            }
        };
        let transition = self.animation.as_ref().map_or(now, |animation| {
            end(&animation.transition, animation.started)
        });
        let scroll = self
            .scrolling
            .as_ref()
            .map_or(now, |scroll| end(&scroll.transition, scroll.started));
        now.max(transition).max(scroll)
    }

    /// When the next after-delay interaction fires, if one is waiting.
    pub fn next_timer(&self) -> Option<f64> {
        self.timers.iter().map(|timer| timer.due).reduce(f64::min)
    }

    /// Web addresses opened by interactions since the last call, for the
    /// window to open.
    pub fn take_opened_links(&mut self) -> Vec<String> {
        std::mem::take(&mut self.links)
    }

    /// What to draw at `now`: draw `screen` of the returned document at the
    /// presentation size.
    pub fn view(&self, now: f64) -> Staged {
        let morphed = self.animation.as_ref().and_then(|animation| {
            let outgoing = animation.from.as_ref()?;
            let from = ScreenRef {
                document: outgoing.document.as_deref().unwrap_or(&self.state.document),
                frame: outgoing.frame,
            };
            let to = ScreenRef {
                document: &self.state.document,
                frame: animation.to,
            };
            match transition_frame(from, to, &animation.transition, animation.progress(now)) {
                TransitionFrame::Animated { document, frame } => Some((document, frame)),
                TransitionFrame::Frames(_) => None,
            }
        });
        let scroll = self.scroll_at(now);
        let mut items = Vec::new();
        self.push_layer(&mut items, Layer::Base, Point::ZERO, &scroll, &morphed, now);
        for (index, overlay) in self.state.overlays.iter().enumerate() {
            if let Some(color) = overlay.background {
                items.push(StageItem::Dim { color });
            }
            self.push_layer(
                &mut items,
                Layer::Overlay(index),
                overlay.position,
                &scroll,
                &morphed,
                now,
            );
        }
        stage(&Stage {
            size: self.size(),
            background: self.background(),
            items,
        })
    }

    /// Adds what `layer` shows to `items`, mid-transition when it is the
    /// animated one.
    fn push_layer<'a>(
        &'a self,
        items: &mut Vec<StageItem<'a>>,
        layer: Layer,
        position: Point,
        scroll: &'a HashMap<NodeId, Vec2>,
        morphed: &'a Option<(Box<Document>, NodeId)>,
        now: f64,
    ) {
        let frame = match layer {
            Layer::Base => self.state.screen,
            Layer::Overlay(index) => self.state.overlays[index].frame,
        };
        let document = &self.state.document;
        let still = StageItem::Layer {
            document,
            node: frame,
            position,
            opacity: 1.0,
            scroll: Some(scroll),
        };
        let Some(animation) = self
            .animation
            .as_ref()
            .filter(|animation| animation.layer == layer && animation.progress(now) < 1.0)
        else {
            items.push(still);
            return;
        };
        if let Some((morphed, frame)) = morphed {
            items.push(StageItem::Layer {
                document: morphed,
                node: *frame,
                position,
                opacity: 1.0,
                scroll: None,
            });
            return;
        }
        let progress = animation.progress(now);
        let to = ScreenRef {
            document,
            frame: animation.to,
        };
        let Some(outgoing) = &animation.from else {
            // Appearing: only the incoming side of the transition.
            if let TransitionFrame::Frames(placements) =
                transition_frame(to, to, &animation.transition, progress)
            {
                for placement in placements
                    .iter()
                    .filter(|placement| placement.side == Side::To)
                {
                    items.push(placed(to, placement, position, Some(scroll)));
                }
            }
            return;
        };
        let from = ScreenRef {
            document: outgoing.document.as_deref().unwrap_or(document),
            frame: outgoing.frame,
        };
        if let TransitionFrame::Frames(placements) =
            transition_frame(from, to, &animation.transition, progress)
        {
            for placement in &placements {
                let (screen, scroll) = match placement.side {
                    Side::From => (from, &outgoing.scroll),
                    Side::To => (to, scroll),
                };
                items.push(placed(screen, placement, position, Some(scroll)));
            }
        }
    }

    /// The scroll offsets at `now`, with a running scroll animation applied.
    fn scroll_at(&self, now: f64) -> HashMap<NodeId, Vec2> {
        let mut scroll = self.state.scroll.clone();
        if let Some(animation) = &self.scrolling {
            let t = animation.transition.easing.apply(progress(
                &animation.transition,
                animation.started,
                now,
            ));
            scroll.insert(animation.frame, animation.from.lerp(animation.to, t));
        }
        scroll
    }

    /// Finishes what is done by `now` and fires after-delay interactions
    /// that are due. Every event method calls this first.
    pub fn advance(&mut self, now: f64) {
        if self
            .animation
            .as_ref()
            .is_some_and(|animation| animation.progress(now) >= 1.0)
        {
            self.animation = None;
        }
        if let Some(animation) = &self.scrolling
            && progress(&animation.transition, animation.started, now) >= 1.0
        {
            self.state.scroll.insert(animation.frame, animation.to);
            self.scrolling = None;
        }
        loop {
            let visible = self.visible_frames();
            self.timers.retain(|timer| visible.contains(&timer.frame));
            let Some(index) = self.timers.iter().position(|timer| timer.due <= now) else {
                break;
            };
            let timer = self.timers.remove(index);
            self.run(timer.source, &timer.action, timer.due);
        }
    }

    /// The pointer moved to `point` (screen coordinates): hover, mouse
    /// enter and leave, and drags.
    pub fn pointer_move(&mut self, point: Point, now: f64) {
        self.advance(now);
        if let (Some(down), false) = (self.pointer.down, self.pointer.dragged)
            && (point - down).hypot() > DRAG_DISTANCE
        {
            self.pointer.dragged = true;
            let chain = self.chain_at(down);
            if !self.fire(&chain, |trigger| matches!(trigger, Trigger::Drag), now) {
                self.scroll_chain(&chain, down - point);
            }
        } else if let (Some(last), true) = (self.pointer.last, self.pointer.dragged) {
            let chain = self.chain_at(point);
            self.scroll_chain(&chain, last - point);
        }
        self.pointer.last = Some(point);
        let chain = self.chain_at(point);
        let left: Vec<NodeId> = self
            .pointer
            .hovered
            .iter()
            .copied()
            .filter(|id| !chain.contains(id))
            .collect();
        let entered: Vec<NodeId> = chain
            .iter()
            .copied()
            .filter(|id| !self.pointer.hovered.contains(id))
            .collect();
        self.pointer.hovered = chain;
        for id in left {
            if let Some(index) = self
                .hover_restore
                .iter()
                .position(|(layer, _)| *layer == id)
            {
                let (_, state) = self.hover_restore.remove(index);
                self.restore(*state);
            }
            self.fire(&[id], |trigger| matches!(trigger, Trigger::MouseLeave), now);
        }
        for id in entered {
            self.fire(&[id], |trigger| matches!(trigger, Trigger::MouseEnter), now);
            if self.has_trigger(id, |trigger| matches!(trigger, Trigger::Hover)) {
                self.hover_restore.push((id, Box::new(self.state.clone())));
                self.fire(&[id], |trigger| matches!(trigger, Trigger::Hover), now);
            }
        }
    }

    /// The pointer was pressed at `point`: press interactions.
    pub fn pointer_down(&mut self, point: Point, now: f64) {
        self.advance(now);
        self.pointer.down = Some(point);
        self.pointer.last = Some(point);
        self.pointer.dragged = false;
        let chain = self.chain_at(point);
        if let Some(id) = self.first_with(&chain, |trigger| matches!(trigger, Trigger::Press)) {
            self.press_restore = Some(Box::new(self.state.clone()));
            self.fire(&[id], |trigger| matches!(trigger, Trigger::Press), now);
        }
    }

    /// The pointer was released at `point`: undoes a press interaction, and
    /// clicks unless the pointer was dragged.
    pub fn pointer_up(&mut self, point: Point, now: f64) {
        self.advance(now);
        if let Some(state) = self.press_restore.take() {
            self.restore(*state);
        }
        let clicked = !self.pointer.dragged;
        self.pointer.down = None;
        self.pointer.dragged = false;
        if clicked {
            self.click(point, now);
        }
    }

    /// A click (press and release) at `point`. Outside the topmost overlay
    /// it closes that overlay when it allows, and does nothing else.
    pub fn click(&mut self, point: Point, now: f64) {
        self.advance(now);
        if let Some(top) = self.state.overlays.last() {
            let size = self
                .state
                .document
                .node(top.frame)
                .map(|node| node.size)
                .unwrap_or_default();
            if !Rect::from_origin_size(top.position, size).contains(point) {
                if top.close_on_click_outside {
                    self.state.overlays.pop();
                }
                return;
            }
        }
        let chain = self.chain_at(point);
        self.fire(&chain, |trigger| matches!(trigger, Trigger::Click), now);
    }

    /// Goes back, as a back action does: closes the topmost overlay, or
    /// returns to the previous screen with the reverse of the transition
    /// that led here. Does nothing when there is nowhere to go back to.
    pub fn back(&mut self, now: f64) {
        self.advance(now);
        let screen = self.state.screen;
        self.run(screen, &Action::Back, now);
    }

    /// A key was pressed: key press interactions of the topmost overlay,
    /// else of the screen. `key` is matched without regard to case, such as
    /// `a`, `enter`, `escape` or `left`.
    pub fn key(&mut self, key: &str, now: f64) {
        self.advance(now);
        let frame = self
            .state
            .overlays
            .last()
            .map_or(self.state.screen, |overlay| overlay.frame);
        let document = &self.state.document;
        let layers: Vec<NodeId> = std::iter::once(frame)
            .chain(document.descendants(frame))
            .collect();
        let pressed = |trigger: &Trigger| matches!(trigger, Trigger::KeyPress { key: wanted } if wanted.eq_ignore_ascii_case(key));
        if let Some(id) = layers
            .iter()
            .copied()
            .find(|id| self.has_trigger(*id, pressed))
        {
            self.fire(&[id], pressed, now);
        }
    }

    /// Scrolls the innermost scrollable frame under `point` by `delta`
    /// pixels (positive scrolls content up and left, as a wheel does).
    pub fn scroll(&mut self, point: Point, delta: Vec2, now: f64) {
        self.advance(now);
        let chain = self.chain_at(point);
        self.scroll_chain(&chain, delta);
    }

    fn restore(&mut self, state: PlayState) {
        self.state = state;
        self.animation = None;
        self.scrolling = None;
    }

    /// The layer under `point` and its ancestors up to its screen or
    /// overlay frame, innermost first.
    fn chain_at(&self, point: Point) -> Vec<NodeId> {
        let staged = self.view(f64::INFINITY);
        let Some((_, hit)) = staged.layers_at(point).into_iter().next() else {
            return Vec::new();
        };
        let document = &self.state.document;
        let frame = screen_of(document, hit);
        std::iter::once(hit)
            .chain(document.ancestors(hit))
            .take_while(|id| {
                document
                    .node(*id)
                    .is_some_and(|node| node.kind != NodeKind::Page)
            })
            .take_while(|id| Some(*id) != frame.and_then(|frame| document.parent(frame)))
            .collect()
    }

    fn has_trigger(&self, id: NodeId, wanted: impl Fn(&Trigger) -> bool) -> bool {
        self.state.document.node(id).is_some_and(|node| {
            node.interactions
                .iter()
                .any(|interaction| wanted(&interaction.trigger))
        })
    }

    fn first_with(&self, chain: &[NodeId], wanted: impl Fn(&Trigger) -> bool) -> Option<NodeId> {
        chain
            .iter()
            .copied()
            .find(|id| self.has_trigger(*id, &wanted))
    }

    /// Runs the matching interactions of the first layer in `chain` that
    /// has any; returns whether one ran.
    fn fire(&mut self, chain: &[NodeId], wanted: impl Fn(&Trigger) -> bool, now: f64) -> bool {
        let Some(source) = self.first_with(chain, &wanted) else {
            return false;
        };
        let actions: Vec<Action> = self
            .state
            .document
            .node(source)
            .map_or_else(Vec::new, |node| {
                node.interactions
                    .iter()
                    .filter(|interaction| wanted(&interaction.trigger))
                    .map(|interaction| interaction.action.clone())
                    .collect()
            });
        for action in actions {
            self.run(source, &action, now);
        }
        true
    }

    /// Carries out `action` of layer `source` at `now`.
    fn run(&mut self, source: NodeId, action: &Action, now: f64) {
        let document = &self.state.document;
        let is_screen = |id: NodeId| screen_of(document, id) == Some(id);
        match action {
            Action::Navigate {
                destination,
                transition,
            } if is_screen(*destination) => {
                let from = self.state.screen;
                let scroll = std::mem::take(&mut self.state.scroll);
                self.state.history.push(Visit {
                    screen: from,
                    scroll: scroll.clone(),
                    transition: *transition,
                });
                self.show_screen(*destination, (from, scroll), *transition, now);
            }
            Action::OpenOverlay {
                overlay,
                position,
                close_on_click_outside,
                background,
                transition,
            } if is_screen(*overlay) => {
                let position = self.overlay_position(*overlay, *position);
                self.state.overlays.push(OpenOverlay {
                    frame: *overlay,
                    position,
                    close_on_click_outside: *close_on_click_outside,
                    background: *background,
                });
                self.animation = Some(Animation {
                    layer: Layer::Overlay(self.state.overlays.len() - 1),
                    from: None,
                    to: *overlay,
                    transition: *transition,
                    started: now,
                });
                self.schedule_timers(*overlay, now);
            }
            Action::SwapOverlay {
                overlay,
                transition,
            } if is_screen(*overlay) => {
                let Some(top) = self.state.overlays.last_mut() else {
                    let open = Action::OpenOverlay {
                        overlay: *overlay,
                        position: OverlayPosition::Center,
                        close_on_click_outside: true,
                        background: None,
                        transition: *transition,
                    };
                    return self.run(source, &open, now);
                };
                let old = std::mem::replace(&mut top.frame, *overlay);
                self.animation = Some(Animation {
                    layer: Layer::Overlay(self.state.overlays.len() - 1),
                    from: Some(Outgoing {
                        document: None,
                        frame: old,
                        scroll: self.state.scroll.clone(),
                    }),
                    to: *overlay,
                    transition: *transition,
                    started: now,
                });
                self.schedule_timers(*overlay, now);
            }
            Action::CloseOverlay => {
                self.state.overlays.pop();
            }
            Action::Back => {
                if self.state.overlays.pop().is_some() {
                    return;
                }
                if let Some(visit) = self.state.history.pop() {
                    let from = self.state.screen;
                    let scroll = std::mem::replace(&mut self.state.scroll, visit.scroll);
                    let transition = reversed(visit.transition);
                    self.show_screen(visit.screen, (from, scroll), transition, now);
                }
            }
            Action::ScrollTo { layer, transition } => self.scroll_to(*layer, *transition, now),
            Action::OpenLink { url } => self.links.push(url.clone()),
            Action::SetVariable { variable, value } => {
                let mut edit = self.state.document.edit();
                edit.update_variable(*variable, |variable| {
                    for mode_value in variable.values.values_mut() {
                        *mode_value = value.clone();
                    }
                });
                edit.finish();
            }
            Action::ChangeTo {
                variant,
                transition,
            } => self.change_variant(source, *variant, *transition, now),
            Action::Navigate { .. } | Action::OpenOverlay { .. } | Action::SwapOverlay { .. } => {}
        }
    }

    /// Shows `screen` in place of `from` (a frame and its scroll offsets),
    /// closing overlays.
    fn show_screen(
        &mut self,
        screen: NodeId,
        (from, from_scroll): (NodeId, HashMap<NodeId, Vec2>),
        transition: Transition,
        now: f64,
    ) {
        self.state.screen = screen;
        self.state.overlays.clear();
        self.scrolling = None;
        self.animation = Some(Animation {
            layer: Layer::Base,
            from: Some(Outgoing {
                document: None,
                frame: from,
                scroll: from_scroll,
            }),
            to: screen,
            transition,
            started: now,
        });
        self.schedule_timers(screen, now);
    }

    fn change_variant(
        &mut self,
        source: NodeId,
        variant: NodeId,
        transition: Transition,
        now: f64,
    ) {
        let document = &self.state.document;
        let Some(instance) = document.instance_of(source) else {
            return;
        };
        let Some(frame) = screen_of(document, instance) else {
            return;
        };
        let before = document.clone();
        let mut edit = self.state.document.edit();
        edit.swap_component(instance, variant);
        edit.finish();
        let layer = self
            .state
            .overlays
            .iter()
            .position(|overlay| overlay.frame == frame)
            .map_or(Layer::Base, Layer::Overlay);
        self.animation = Some(Animation {
            layer,
            from: Some(Outgoing {
                document: Some(Box::new(before)),
                frame,
                scroll: self.state.scroll.clone(),
            }),
            to: frame,
            transition,
            started: now,
        });
    }

    /// Where an overlay of `frame` goes on the screen.
    fn overlay_position(&self, frame: NodeId, position: OverlayPosition) -> Point {
        let size = self
            .state
            .document
            .node(frame)
            .map(|node| node.size)
            .unwrap_or_default();
        let screen = self.size();
        let (left, center_x, right) = (
            0.0,
            (screen.width - size.width) / 2.0,
            screen.width - size.width,
        );
        let (top, center_y, bottom) = (
            0.0,
            (screen.height - size.height) / 2.0,
            screen.height - size.height,
        );
        match position {
            OverlayPosition::Center => Point::new(center_x, center_y),
            OverlayPosition::TopCenter => Point::new(center_x, top),
            OverlayPosition::TopLeft => Point::new(left, top),
            OverlayPosition::TopRight => Point::new(right, top),
            OverlayPosition::BottomCenter => Point::new(center_x, bottom),
            OverlayPosition::BottomLeft => Point::new(left, bottom),
            OverlayPosition::BottomRight => Point::new(right, bottom),
            OverlayPosition::Manual { x, y } => Point::new(x, y),
        }
    }

    /// The frames shown: the screen and the overlays.
    fn visible_frames(&self) -> Vec<NodeId> {
        std::iter::once(self.state.screen)
            .chain(self.state.overlays.iter().map(|overlay| overlay.frame))
            .collect()
    }

    /// Starts the clocks of the after-delay interactions in `frame`.
    fn schedule_timers(&mut self, frame: NodeId, now: f64) {
        let document = &self.state.document;
        self.timers.retain(|timer| timer.frame != frame);
        for source in std::iter::once(frame).chain(document.descendants(frame)) {
            let Some(node) = document.node(source) else {
                continue;
            };
            for interaction in &node.interactions {
                if let Trigger::AfterDelay { delay_ms } = interaction.trigger {
                    self.timers.push(Timer {
                        due: now + f64::from(delay_ms),
                        frame,
                        source,
                        action: interaction.action.clone(),
                    });
                }
            }
        }
    }

    /// How far `frame` can scroll each way. The screen also scrolls along
    /// any side where it is larger than the device, as in Figma.
    fn scroll_range(&self, frame: NodeId) -> Vec2 {
        let document = &self.state.document;
        let Some(node) = document.node(frame) else {
            return Vec2::ZERO;
        };
        let is_screen = frame == self.state.screen;
        let viewport = if is_screen { self.size() } else { node.size };
        let origin = document.world_transform(frame).inverse();
        let extent = document
            .children(frame)
            .iter()
            .map(|child| origin.transform_rect_bbox(document.world_bounds(*child)))
            .fold(node.size.to_rect(), |union, rect| union.union(rect));
        let room = Vec2::new(
            (extent.x1 - viewport.width).max(0.0),
            (extent.y1 - viewport.height).max(0.0),
        );
        let auto =
            |screen_side: f64, device_side: f64| is_screen && screen_side > device_side + 0.5;
        let horizontal = node.overflow.horizontal() || auto(node.size.width, viewport.width);
        let vertical = node.overflow.vertical() || auto(node.size.height, viewport.height);
        Vec2::new(
            if horizontal { room.x } else { 0.0 },
            if vertical { room.y } else { 0.0 },
        )
    }

    /// Scrolls the innermost frame of `chain` that can move by `delta`.
    fn scroll_chain(&mut self, chain: &[NodeId], delta: Vec2) {
        for frame in chain {
            let range = self.scroll_range(*frame);
            let current = self.state.scroll.get(frame).copied().unwrap_or(Vec2::ZERO);
            let next = Vec2::new(
                (current.x + delta.x).clamp(0.0, range.x),
                (current.y + delta.y).clamp(0.0, range.y),
            );
            if next != current {
                self.state.scroll.insert(*frame, next);
                return;
            }
        }
    }

    /// Scrolls the frames around `layer` so it comes into view at their
    /// top-left.
    fn scroll_to(&mut self, layer: NodeId, transition: Transition, now: f64) {
        let document = &self.state.document;
        let Some(frame) = document
            .ancestors(layer)
            .find(|frame| self.scroll_range(*frame) != Vec2::ZERO)
        else {
            return;
        };
        let range = self.scroll_range(frame);
        let inside = document
            .world_transform(frame)
            .inverse()
            .transform_rect_bbox(document.world_bounds(layer));
        let target = Vec2::new(inside.x0.clamp(0.0, range.x), inside.y0.clamp(0.0, range.y));
        let from = self.state.scroll.get(&frame).copied().unwrap_or(Vec2::ZERO);
        self.state.scroll.insert(frame, target);
        self.scrolling = (!transition.is_instant()).then_some(ScrollAnimation {
            frame,
            from,
            to: target,
            transition,
            started: now,
        });
    }
}

/// A screen of a transition placed on the stage.
fn placed<'a>(
    screen: ScreenRef<'a>,
    placement: &FramePlacement,
    position: Point,
    scroll: Option<&'a HashMap<NodeId, Vec2>>,
) -> StageItem<'a> {
    StageItem::Layer {
        document: screen.document,
        node: screen.frame,
        position: position + placement.offset,
        opacity: placement.opacity,
        scroll,
    }
}

/// The transition that undoes `transition`, for going back.
fn reversed(transition: Transition) -> Transition {
    let opposite = |direction: Direction| match direction {
        Direction::Left => Direction::Right,
        Direction::Right => Direction::Left,
        Direction::Up => Direction::Down,
        Direction::Down => Direction::Up,
    };
    let kind = match transition.kind {
        TransitionKind::MoveIn { direction } => TransitionKind::MoveOut {
            direction: opposite(direction),
        },
        TransitionKind::MoveOut { direction } => TransitionKind::MoveIn {
            direction: opposite(direction),
        },
        TransitionKind::Push { direction } => TransitionKind::Push {
            direction: opposite(direction),
        },
        TransitionKind::SlideIn { direction } => TransitionKind::SlideOut {
            direction: opposite(direction),
        },
        TransitionKind::SlideOut { direction } => TransitionKind::SlideIn {
            direction: opposite(direction),
        },
        other => other,
    };
    Transition { kind, ..transition }
}
