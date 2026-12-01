//! The Inspector panel (DESIGN.md §6): the properties of your selection as a
//! column of sections, or the page's properties when nothing is selected.
//!
//! The panel only orders sections and keeps them current: on any change to
//! the file, your selection or another actor's activity it takes one
//! [`Inspection`] per frame and shows it to every section, and each section
//! updates only the controls whose value changed. Sections are kept alive
//! while hidden, so fields keep focus and typing across updates.

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Subscription, Window, anchored,
    deferred, div, point, prelude::*, px,
};

use crate::{
    components::{EmptyState, ScrollArea},
    inspector::{
        Edits, Holders, Inspection, SectionSlot, Selection, sections,
        variables_dialog::{CloseVariables, VariablesDialog},
    },
    session::{Session, SessionEvent},
};

/// The inspector.
pub struct InspectorPanel {
    focus_handle: FocusHandle,
    session: Entity<Session>,
    edits: Edits,
    sections: Vec<SectionSlot>,
    nothing_selected: bool,
    refresh_requested: bool,
    variables_dialog: Option<(Entity<VariablesDialog>, Subscription)>,
    _session_events: Subscription,
}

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
        let sections = sections::all(&edits, window, cx);
        let session_events = cx.subscribe_in(
            &session,
            window,
            |panel, _, event: &SessionEvent, window, cx| match event {
                SessionEvent::Document | SessionEvent::Selection(_) | SessionEvent::Actor(_) => {
                    panel.request_refresh(window, cx)
                }
                _ => {}
            },
        );
        let mut panel = Self {
            focus_handle: cx.focus_handle(),
            session,
            edits,
            sections,
            nothing_selected: true,
            refresh_requested: false,
            variables_dialog: None,
            _session_events: session_events,
        };
        panel.refresh(window, cx);
        panel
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
        let editor = self.session.read(cx).editor();
        let selection = Selection::of(editor);
        let holders = Holders::of(editor, &selection);
        let inspection = Inspection { selection, holders };
        for section in &mut self.sections {
            section.show(&inspection, window, cx);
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
        let dialog = self.variables_dialog.as_ref().map(|(dialog, _)| {
            deferred(
                anchored()
                    .position(point(px(0.), px(0.)))
                    .child(dialog.clone()),
            )
            .priority(3)
        });
        let views = self.sections.iter().filter_map(SectionSlot::view);
        div()
            .id("inspector")
            .track_focus(&self.focus_handle)
            .size_full()
            .child(
                ScrollArea::new("inspector-scroll").child(
                    div()
                        .flex()
                        .flex_col()
                        .children(views)
                        .when(self.nothing_selected, |this| {
                            this.child(EmptyState::new("Select a layer to see its properties"))
                        }),
                ),
            )
            .children(self.edits.variable_picker(window))
            .children(dialog)
    }
}
