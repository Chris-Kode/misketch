//! The History panel (DESIGN.md §7.4): one list for every actor. Each row is
//! `actor marker · command label · time`; an agent run is one collapsible
//! group headed by the request that started it, with Revert run on hover.

use std::{collections::HashSet, ops::Range};

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, SharedString,
    UniformListScrollHandle, Window, div, prelude::*,
};

use crate::{
    actor::{Actor, ActorMarker},
    components::{Button, ButtonKind, Row, VirtualList},
    seams::HistoryItem,
    session::Session,
};

enum FlatEntry {
    Entry {
        actor: Actor,
        label: SharedString,
        time: SharedString,
        in_run: bool,
    },
    Run {
        id: u64,
        actor: Actor,
        request: SharedString,
        time: SharedString,
        count: usize,
        expanded: bool,
    },
}

/// What the history list asks its owner to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryEvent {
    /// Revert the agent run with this id as one step.
    RevertRun(u64),
}

/// The history list. Feed it with [`HistoryPanel::set_items`].
pub struct HistoryPanel {
    _session: Entity<Session>,
    focus_handle: FocusHandle,
    items: Vec<HistoryItem>,
    expanded: HashSet<u64>,
    rows: Vec<FlatEntry>,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<HistoryEvent> for HistoryPanel {}

impl Focusable for HistoryPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HistoryPanel {
    /// An empty panel.
    pub fn new(session: Entity<Session>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            _session: session,
            focus_handle: cx.focus_handle(),
            items: Vec::new(),
            expanded: HashSet::new(),
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Shows `items`, oldest first, and scrolls to the newest.
    pub fn set_items(&mut self, items: Vec<HistoryItem>, cx: &mut Context<Self>) {
        self.items = items;
        self.flatten();
        if let Some(last) = self.rows.len().checked_sub(1) {
            VirtualList::reveal(&self.scroll, last);
        }
        cx.notify();
    }

    fn flatten(&mut self) {
        let mut rows = Vec::new();
        for item in &self.items {
            match item {
                HistoryItem::Entry(entry) => rows.push(FlatEntry::Entry {
                    actor: entry.actor.clone(),
                    label: entry.label.clone(),
                    time: entry.time.clone(),
                    in_run: false,
                }),
                HistoryItem::Run {
                    id,
                    actor,
                    request,
                    time,
                    entries,
                } => {
                    let expanded = self.expanded.contains(id);
                    rows.push(FlatEntry::Run {
                        id: *id,
                        actor: actor.clone(),
                        request: request.clone(),
                        time: time.clone(),
                        count: entries.len(),
                        expanded,
                    });
                    if expanded {
                        rows.extend(entries.iter().map(|entry| FlatEntry::Entry {
                            actor: entry.actor.clone(),
                            label: entry.label.clone(),
                            time: entry.time.clone(),
                            in_run: true,
                        }));
                    }
                }
            }
        }
        self.rows = rows;
    }

    fn toggle(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.flatten();
        cx.notify();
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        range
            .map(|index| match &self.rows[index] {
                FlatEntry::Entry {
                    actor,
                    label,
                    time,
                    in_run,
                } => Row::new(("history", index), label.clone())
                    .depth(usize::from(*in_run))
                    .leaf()
                    .leading(ActorMarker::new(actor))
                    .trailing(time.clone())
                    .into_any_element(),
                FlatEntry::Run {
                    id,
                    actor,
                    request,
                    time,
                    count,
                    expanded,
                } => {
                    let id = *id;
                    let panel = cx.entity();
                    Row::new(
                        ("run", id),
                        SharedString::from(format!("\u{201C}{request}\u{201D}")),
                    )
                    .disclosure(*expanded)
                    .leading(ActorMarker::new(actor))
                    .on_disclosure(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
                    .hover_control(
                        Button::new(("revert", id), "Revert run")
                            .kind(ButtonKind::Quiet)
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                panel.update(cx, |_, cx| cx.emit(HistoryEvent::RevertRun(id)))
                            }),
                    )
                    .trailing(if *expanded {
                        time.clone()
                    } else {
                        SharedString::from(format!("{count} changes"))
                    })
                    .into_any_element()
                }
            })
            .collect()
    }
}

impl Render for HistoryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("history")
            .track_focus(&self.focus_handle)
            .size_full()
            .child(VirtualList::new(
                "history-rows",
                self.rows.len(),
                &self.scroll,
                cx.processor(Self::render_rows),
            ))
    }
}
