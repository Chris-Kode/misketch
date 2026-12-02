//! The Inspector panel (DESIGN.md §6): the properties of your selection as a
//! column of sections, or the page's properties when nothing is selected.
//! Its title row switches between two modes: *Design* (how layers look) and
//! *Prototype* (what they do when the prototype is played).
//!
//! The panel only orders sections and keeps them current: on any change to
//! the file, your selection or another actor's activity it takes one
//! [`Inspection`] per frame and shows it to every section, and each section
//! updates only the controls whose value changed. Sections are kept alive
//! while hidden, so fields keep focus and typing across updates.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Subscription, Window,
    anchored, deferred, div, point, prelude::*, px,
};

use misketch_core::{Color, NodeId};
use misketch_editor::commands::SelectionSet;

use super::canvas::TextSelection;
use crate::{
    components::{EmptyState, PanelSection, ScrollArea},
    inspector::{
        Edits, Holders, Inspection, LinkedAssets, SectionSlot, Selection, TextRange, sections,
        variables_dialog::{CloseVariables, VariablesDialog},
    },
    session::{Session, SessionEvent},
};

/// What the inspector tells its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorEvent {
    /// A fill's popover opened (layer, fill index counted from the bottom)
    /// or closed (`None`): the canvas shows that paint's gradient handles
    /// while it is open, editing through the same fill commands.
    EditingPaint(Option<(NodeId, usize)>),
    /// A color picker's eyedropper was pressed: the canvas picks a color
    /// and hands it back with [`InspectorPanel::set_picked_color`].
    PickColor,
    /// The panel switched between Design and Prototype; the canvas shows
    /// prototype connections while it is in Prototype.
    ModeChanged(InspectorMode),
    /// A flow's Play button was pressed: present the prototype from the
    /// top-level frame `flow_start`.
    Play {
        /// The frame the flow starts on.
        flow_start: NodeId,
    },
}

/// What the inspector shows: how layers look, or what they do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InspectorMode {
    /// Layout, fills, text and the rest of a layer's design.
    #[default]
    Design,
    /// Interactions, scroll behavior, flows and presentation settings.
    Prototype,
}

/// The inspector.
pub struct InspectorPanel {
    focus_handle: FocusHandle,
    session: Entity<Session>,
    edits: Edits,
    mode: InspectorMode,
    design: Vec<SectionSlot>,
    prototype: Vec<SectionSlot>,
    nothing_selected: bool,
    refresh_requested: bool,
    /// Whether the last refresh skipped sections during a canvas drag.
    behind: bool,
    variables_dialog: Option<(Entity<VariablesDialog>, Subscription)>,
    /// The paint last announced with [`InspectorEvent::EditingPaint`].
    announced_paint: Option<(NodeId, usize)>,
    /// The eyedropper requests announced with [`InspectorEvent::PickColor`].
    announced_picks: u64,
    _session_events: Subscription,
}

impl EventEmitter<InspectorEvent> for InspectorPanel {}

impl Focusable for InspectorPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InspectorPanel {
    /// An inspector of `session`'s selection, as the person at this computer.
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        #[cfg(debug_assertions)]
        crate::inspector::demo::build(&session, cx);
        let edits = Edits::new(session.clone());
        let design = sections::design(&edits, window, cx);
        let prototype = sections::prototype(&edits, window, cx);
        let session_events = cx.subscribe_in(
            &session,
            window,
            |panel, _, event: &SessionEvent, window, cx| match event {
                SessionEvent::Document | SessionEvent::Selection(_) | SessionEvent::Actor(_) => {
                    panel.request_refresh(window, cx)
                }
                // Sections skipped during a canvas drag catch up when it ends.
                SessionEvent::GestureEnded if panel.behind => panel.request_refresh(window, cx),
                _ => {}
            },
        );
        let mut panel = Self {
            focus_handle: cx.focus_handle(),
            session,
            edits,
            mode: InspectorMode::Design,
            design,
            prototype,
            nothing_selected: true,
            refresh_requested: false,
            behind: false,
            variables_dialog: None,
            announced_paint: None,
            announced_picks: 0,
            _session_events: session_events,
        };
        panel.refresh(window, cx);
        panel
    }

    /// The text selected on the canvas while a text layer is edited in
    /// place, or `None` when editing ends: the Text section then shows and
    /// styles that range instead of the whole layer.
    pub fn set_text_selection(
        &mut self,
        selection: Option<TextSelection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = selection.map(|selection| TextRange {
            layer: selection.layer,
            start: selection.start,
            end: selection.end,
        });
        if range != self.edits.text_range() {
            self.edits.set_text_range(range);
            self.request_refresh(window, cx);
        }
    }

    /// The color the canvas' eyedropper picked after
    /// [`InspectorEvent::PickColor`], or `None` if it was cancelled. It goes
    /// to the paint, stop or color being edited, as one history entry.
    pub fn set_picked_color(
        &mut self,
        color: Option<Color>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edits.finish_color_pick(color, cx);
    }

    /// Shows `mode`'s sections and tells the owner.
    pub fn set_mode(&mut self, mode: InspectorMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        cx.emit(InspectorEvent::ModeChanged(mode));
        self.refresh(window, cx);
    }

    /// Offers the styles and variables of linked libraries in the pickers:
    /// `source` answers the libraries as last read (it must not read them).
    pub fn set_libraries(&mut self, source: impl Fn(&App) -> Vec<LinkedAssets> + 'static) {
        self.edits.set_libraries(source);
    }

    /// Selects `source`, switches to Prototype mode and opens the popover
    /// of its interaction `index` (a connection chosen on the canvas).
    pub fn show_interaction(
        &mut self,
        source: NodeId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected: Vec<NodeId> = Selection::of(self.session.read(cx).editor())
            .ids()
            .collect();
        if selected != [source] {
            let result = self.session.update(cx, |session, cx| {
                session.run(
                    SelectionSet {
                        layers: vec![source],
                    },
                    cx,
                )
            });
            if let Err(error) = result {
                eprintln!("misketch: inspector could not select layer {source}: {error}");
                return;
            }
        }
        self.edits.request_interaction(source, index);
        if self.mode == InspectorMode::Prototype {
            self.refresh(window, cx);
        } else {
            self.set_mode(InspectorMode::Prototype, window, cx);
        }
    }

    fn sections_mut(&mut self) -> &mut Vec<SectionSlot> {
        match self.mode {
            InspectorMode::Design => &mut self.design,
            InspectorMode::Prototype => &mut self.prototype,
        }
    }

    /// Events arrive in bursts (one per command during a drag); the panel
    /// catches up once per frame.
    fn request_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refresh_requested {
            return;
        }
        self.refresh_requested = true;
        cx.on_next_frame(window, |panel, window, cx| {
            panel.refresh_requested = false;
            panel.refresh(window, cx);
        });
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        // During a canvas drag only the sections whose numbers follow it
        // are brought up to date; the rest catch up when it ends. The
        // inspector's own scrubs keep every section current.
        let dragging = session.in_gesture() && !self.edits.in_gesture();
        let editor = session.editor();
        let selection = Selection::of(editor);
        let holders = Holders::of(editor, &selection);
        let inspection = Inspection { selection, holders };
        self.behind = dragging;
        // Hidden sections catch up when their mode is shown again.
        for section in self.sections_mut() {
            if dragging {
                section.show_during_drag(&inspection, window, cx);
            } else {
                section.show(&inspection, window, cx);
            }
        }
        if dragging {
            cx.notify();
            return;
        }
        self.nothing_selected = inspection.selection.is_empty();
        if let Some((dialog, _)) = &self.variables_dialog {
            let document = inspection.selection.document().clone();
            dialog.update(cx, |dialog, cx| dialog.show(&document, window, cx));
        }
        cx.notify();
    }

    /// Opens or drops the variables dialog as [`Edits`] asks.
    fn sync_variables_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (
            self.edits.wants_variables_dialog(),
            self.variables_dialog.is_some(),
        ) {
            (true, false) => {
                let dialog = cx.new(|cx| VariablesDialog::new(&self.edits, cx));
                let document = self.session.read(cx).editor().document().clone();
                dialog.update(cx, |dialog, cx| dialog.show(&document, window, cx));
                let focus = dialog.focus_handle(cx);
                window.focus(&focus, cx);
                let events = cx.subscribe_in(
                    &dialog,
                    window,
                    |panel, _, _: &CloseVariables, window, _| {
                        panel.edits.show_variables_dialog(false, window);
                    },
                );
                self.variables_dialog = Some((dialog, events));
            }
            (false, true) => self.variables_dialog = None,
            _ => {}
        }
    }
}

impl Render for InspectorPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_variables_dialog(window, cx);
        let picks = self.edits.color_pick_requests();
        if picks != self.announced_picks {
            self.announced_picks = picks;
            cx.emit(InspectorEvent::PickColor);
        }
        if let Some(flow_start) = self.edits.take_play_request() {
            cx.emit(InspectorEvent::Play { flow_start });
        }
        let paint = self.edits.editing_paint();
        if paint != self.announced_paint {
            self.announced_paint = paint;
            cx.emit(InspectorEvent::EditingPaint(paint));
        }
        let dialog = self.variables_dialog.as_ref().map(|(dialog, _)| {
            deferred(
                anchored()
                    .position(point(px(0.), px(0.)))
                    .child(dialog.clone()),
            )
            .priority(3)
        });
        let sections = match self.mode {
            InspectorMode::Design => &self.design,
            InspectorMode::Prototype => &self.prototype,
        };
        let views = sections.iter().filter_map(SectionSlot::view);
        let panel = cx.entity();
        let modes = PanelSection::new("Design")
            .modes(
                &["Design", "Prototype"],
                usize::from(self.mode == InspectorMode::Prototype),
                move |index, window, cx| {
                    let mode = if index == 1 {
                        InspectorMode::Prototype
                    } else {
                        InspectorMode::Design
                    };
                    panel.update(cx, |panel, cx| panel.set_mode(mode, window, cx));
                },
            )
            .first()
            .flush();
        div()
            .id("inspector")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .child(modes)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(ScrollArea::new("inspector-scroll").child(
                        div().flex().flex_col().children(views).when(
                            self.nothing_selected && self.mode == InspectorMode::Design,
                            |this| {
                                this.child(EmptyState::new("Select a layer to see its properties"))
                            },
                        ),
                    )),
            )
            .children(self.edits.variable_picker(window))
            .children(dialog)
    }
}
