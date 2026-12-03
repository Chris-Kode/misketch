//! How the inspector changes the file: every change is a command run
//! through the session (DESIGN.md §2), a scrub or a drag is one gesture (one
//! history entry, cancelled by Esc), and previews reach the editor at most
//! once per frame however fast the pointer moves.

use std::{cell::RefCell, rc::Rc};

use gpui::{AnyElement, App, Context, Entity, WeakEntity, Window};
use misketch_core::{BoundProperty, Node, NodeId};
use misketch_editor::{Command, Properties, Targets, commands::LayerSet};

use super::{TextRange, selection::Selection, variable_picker::VariablePicker};
use crate::{components::color_picker::ColorPicker, session::Session};

type WriteFn = dyn Fn(&Selection, &mut Session, &mut Context<Session>);

/// A linked library as the pickers offer it: its id in the file, its name
/// and its contents as last read (read off the UI thread by the owner).
#[derive(Clone)]
pub struct LinkedAssets {
    /// The link's id, passed to `style.apply` and `variable.bind`.
    pub id: misketch_core::LinkedLibraryId,
    /// The library's name, the heading of its assets.
    pub name: gpui::SharedString,
    /// The library's contents.
    pub snapshot: std::sync::Arc<misketch_core::LibrarySnapshot>,
}

type LibrarySource = dyn Fn(&App) -> Vec<LinkedAssets>;

/// One change the inspector makes. It is given the selection as it was when
/// the gesture began, so relative edits (`+10`, a scrub on a mixed value)
/// always start from the original values instead of compounding.
#[derive(Clone)]
pub struct Write(Rc<WriteFn>);

impl Write {
    /// Carries the change out now, inside whatever gesture is running
    /// (for writes made of other writes).
    pub(crate) fn apply(
        &self,
        start: &Selection,
        session: &mut Session,
        cx: &mut Context<Session>,
    ) {
        (self.0)(start, session, cx)
    }

    /// Sets properties on each selected layer: `change` gets the layer as it
    /// was when the gesture began and answers what to set on it (`None`
    /// leaves the layer alone). Layers that get equal properties share one
    /// `layer.set` call.
    pub fn layers(change: impl Fn(&Node) -> Option<Properties> + 'static) -> Self {
        Self(Rc::new(move |start, session, cx| {
            let mut groups: Vec<(Properties, Vec<_>)> = Vec::new();
            for node in start.nodes() {
                let Some(properties) = change(node) else {
                    continue;
                };
                match groups.iter_mut().find(|(group, _)| *group == properties) {
                    Some((_, ids)) => ids.push(node.id()),
                    None => groups.push((properties, vec![node.id()])),
                }
            }
            for (properties, ids) in groups {
                report(session.run(
                    LayerSet {
                        layers: Targets::layers(ids),
                        properties,
                    },
                    cx,
                ));
            }
        }))
    }

    /// Does several things in one change: `change` gets the selection as it
    /// was when the gesture began and runs commands on the session (create
    /// a style, then apply it).
    pub fn steps(
        change: impl Fn(&Selection, &mut Session, &mut Context<Session>) + 'static,
    ) -> Self {
        Self(Rc::new(change))
    }

    /// Runs `command` as it is.
    pub fn command<C: Command + Clone>(command: C) -> Self {
        Self(Rc::new(move |_, session, cx| {
            report(session.run(command.clone(), cx))
        }))
    }
}

/// A failed inspector command changed nothing; the field shows the file's
/// value again on the next refresh, so the message is for developers.
fn report<T>(result: Result<T, misketch_editor::CommandError>) {
    if let Err(error) = result {
        eprintln!("misketch: inspector command failed: {error}");
    }
}

#[derive(Default)]
struct State {
    /// The selection when the current gesture began.
    gesture: Option<Selection>,
    /// The latest preview, waiting for the next frame.
    pending: Option<Write>,
    frame_requested: bool,
}

/// The inspector's one way to change the file. Cheap to clone; clones share
/// the gesture in progress.
#[derive(Clone)]
pub struct Edits {
    session: Entity<Session>,
    state: Rc<RefCell<State>>,
    variables: VariablePicker,
    variables_dialog: Rc<std::cell::Cell<bool>>,
    text_range: Rc<std::cell::Cell<Option<TextRange>>>,
    editing_paint: Rc<std::cell::Cell<Option<(NodeId, usize)>>>,
    color_pick: Rc<RefCell<ColorPick>>,
    play: Rc<std::cell::Cell<Option<NodeId>>>,
    open_interaction: Rc<std::cell::Cell<Option<(NodeId, usize)>>>,
    libraries: Rc<RefCell<Option<Rc<LibrarySource>>>>,
}

/// A request for a color from the canvas' eyedropper.
#[derive(Default)]
struct ColorPick {
    /// Counts requests, so the panel announces each one once.
    requests: u64,
    /// The picker the color goes back to.
    picker: Option<WeakEntity<ColorPicker>>,
}

impl Edits {
    /// Edits through `session`, as the person at this computer.
    pub fn new(session: Entity<Session>) -> Self {
        Self {
            session,
            state: Rc::default(),
            variables: VariablePicker::default(),
            variables_dialog: Rc::default(),
            text_range: Rc::default(),
            editing_paint: Rc::default(),
            color_pick: Rc::default(),
            play: Rc::default(),
            open_interaction: Rc::default(),
            libraries: Rc::default(),
        }
    }

    /// The session the edits go to.
    pub fn session(&self) -> &Entity<Session> {
        &self.session
    }

    /// Opens the variable picker at the pointer, to bind `property` of the
    /// selection to a variable.
    pub fn pick_variable(&self, property: BoundProperty, window: &mut Window, cx: &mut App) {
        self.variables.open(property, self, window, cx);
    }

    /// The variable picker, while it is open. The panel draws it.
    pub fn variable_picker(&self, window: &Window) -> Option<AnyElement> {
        self.variables.render(window)
    }

    /// The fill whose popover is open (layer, fill index), if any: the
    /// canvas shows that paint's gradient handles.
    pub fn editing_paint(&self) -> Option<(NodeId, usize)> {
        self.editing_paint.get()
    }

    /// Records which fill's popover is open; the panel announces it.
    pub fn set_editing_paint(&self, paint: Option<(NodeId, usize)>) {
        self.editing_paint.set(paint);
    }

    /// Asks for a color from the canvas' eyedropper, to go back into
    /// `picker` (which commits it like a swatch, as one history entry).
    pub fn pick_color_into(&self, picker: &Entity<ColorPicker>, window: &mut Window) {
        let mut pick = self.color_pick.borrow_mut();
        pick.requests += 1;
        pick.picker = Some(picker.downgrade());
        window.refresh();
    }

    /// How many eyedropper requests there have been; the panel announces
    /// each new one.
    pub fn color_pick_requests(&self) -> u64 {
        self.color_pick.borrow().requests
    }

    /// Hands the eyedropper's color to the picker that asked for it, or
    /// drops the request when `color` is `None` (cancelled).
    pub fn finish_color_pick(&self, color: Option<misketch_core::Color>, cx: &mut App) {
        let picker = self.color_pick.borrow_mut().picker.take();
        if let (Some(color), Some(picker)) = (color, picker.and_then(|picker| picker.upgrade())) {
            picker.update(cx, |picker, cx| {
                picker.pick(super::color::to_hsva(color), cx)
            });
        }
    }

    /// Asks for the prototype to be presented from the frame `flow_start`;
    /// the panel announces it.
    pub fn request_play(&self, flow_start: NodeId, window: &mut Window) {
        self.play.set(Some(flow_start));
        window.refresh();
    }

    /// Takes the pending request to present a flow, if any.
    pub fn take_play_request(&self) -> Option<NodeId> {
        self.play.take()
    }

    /// Where the linked libraries come from: `source` answers them as last
    /// read, without reading any library itself.
    pub fn set_libraries(&self, source: impl Fn(&App) -> Vec<LinkedAssets> + 'static) {
        *self.libraries.borrow_mut() = Some(Rc::new(source));
    }

    /// The linked libraries that could be read, for the pickers; none
    /// until a source is set.
    pub fn libraries(&self, cx: &App) -> Vec<LinkedAssets> {
        let source = self.libraries.borrow().clone();
        source.map(|source| source(cx)).unwrap_or_default()
    }

    /// Asks the Interactions section to open the popover of interaction
    /// `index` of `layer` once it shows that layer.
    pub fn request_interaction(&self, layer: NodeId, index: usize) {
        self.open_interaction.set(Some((layer, index)));
    }

    /// Takes the pending request to open an interaction's popover.
    pub fn take_interaction_request(&self) -> Option<(NodeId, usize)> {
        self.open_interaction.take()
    }

    /// The text being edited in place, if any (see [`TextRange`]).
    pub fn text_range(&self) -> Option<TextRange> {
        self.text_range.get()
    }

    /// Records the text being edited in place; `None` when editing ends.
    pub fn set_text_range(&self, range: Option<TextRange>) {
        self.text_range.set(range);
    }

    /// Asks the panel to show the variables dialog (or to close it).
    pub fn show_variables_dialog(&self, open: bool, window: &mut Window) {
        self.variables_dialog.set(open);
        window.refresh();
    }

    /// Whether the variables dialog should be showing.
    pub fn wants_variables_dialog(&self) -> bool {
        self.variables_dialog.get()
    }

    /// Whether a scrub or drag the inspector started is in progress.
    pub fn in_gesture(&self) -> bool {
        self.state.borrow().gesture.is_some()
    }

    /// Shows `write` while a scrub or drag is in progress. The first preview
    /// begins a gesture; each later one replaces the last, and the newest is
    /// applied on the next frame.
    pub fn preview(&self, write: Write, window: &mut Window, cx: &mut App) {
        self.begin(cx);
        let mut state = self.state.borrow_mut();
        state.pending = Some(write);
        if !state.frame_requested {
            state.frame_requested = true;
            let edits = self.clone();
            window.on_next_frame(move |_, cx| edits.flush(cx));
        }
    }

    /// Applies `write` and records everything since the gesture began (or
    /// just this change) as one history entry.
    pub fn commit(&self, write: Write, cx: &mut App) {
        self.begin(cx);
        self.state.borrow_mut().pending = None;
        self.apply(&write, cx);
        self.end(cx);
    }

    /// Ends the gesture in progress, applying its last preview, as one
    /// history entry. Nothing happens without a gesture.
    pub fn finish(&self, cx: &mut App) {
        if self.state.borrow().gesture.is_none() {
            return;
        }
        self.flush(cx);
        self.end(cx);
    }

    /// Abandons the gesture in progress and restores the file as it was
    /// when it began (Esc during a scrub or drag).
    pub fn cancel(&self, cx: &mut App) {
        let mut state = self.state.borrow_mut();
        state.pending = None;
        if state.gesture.take().is_some() {
            drop(state);
            self.session
                .update(cx, |session, cx| session.cancel_gesture(cx));
        }
    }

    fn begin(&self, cx: &mut App) {
        if self.state.borrow().gesture.is_some() {
            return;
        }
        let start = Selection::of(self.session.read(cx).editor());
        self.state.borrow_mut().gesture = Some(start);
        self.session
            .update(cx, |session, _| session.begin_gesture());
    }

    fn end(&self, cx: &mut App) {
        if self.state.borrow_mut().gesture.take().is_some() {
            self.session
                .update(cx, |session, cx| session.end_gesture(cx));
        }
    }

    fn flush(&self, cx: &mut App) {
        let write = {
            let mut state = self.state.borrow_mut();
            state.frame_requested = false;
            state.pending.take()
        };
        if let Some(write) = write {
            self.apply(&write, cx);
        }
    }

    fn apply(&self, write: &Write, cx: &mut App) {
        let start = self.state.borrow().gesture.clone();
        let start = start.unwrap_or_else(|| Selection::of(self.session.read(cx).editor()));
        self.session
            .update(cx, |session, cx| (write.0)(&start, session, cx));
    }
}
