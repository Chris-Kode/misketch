//! The History panel (DESIGN.md §7.4): one list for every actor, read from
//! the editor's history. Each row is `actor marker · command label · time`;
//! an agent run is one collapsible group headed by the request that started
//! it, with Revert run on hover (and Follow while it is in progress).
//! Clicking an entry selects what it changed and never rewinds the file.

use std::{collections::HashSet, ops::Range};

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, SharedString,
    UniformListScrollHandle, Window, div, prelude::*,
};
use misketch_core::NodeId;
use misketch_editor::{ActorId, Editor, EntryId, RunId};
use serde_json::json;

use crate::{
    actor::{Actor, ActorMarker},
    agent::Agent,
    components::{Button, ButtonKind, Row, VirtualList},
    dates,
    keymap::RunCommand,
    session::{Session, SessionEvent},
    theme::metrics,
};

enum FlatEntry {
    Entry {
        id: EntryId,
        actor: Actor,
        label: SharedString,
        time: SharedString,
        in_run: bool,
        undone: bool,
    },
    Run {
        id: RunId,
        agent: ActorId,
        actor: Actor,
        request: SharedString,
        time: SharedString,
        count: usize,
        expanded: bool,
        state: RunState,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunState {
    Working,
    Finished,
    Reverted,
}

/// The history list. It follows the session's history by itself.
pub struct HistoryPanel {
    session: Entity<Session>,
    /// Which runs a thread works on, so Stop shows only where it applies.
    agent: Entity<Agent>,
    focus_handle: FocusHandle,
    expanded: HashSet<RunId>,
    selected: Option<EntryId>,
    rows: Vec<FlatEntry>,
    scroll: UniformListScrollHandle,
    _session_events: gpui::Subscription,
    _agent_changes: gpui::Subscription,
}

impl Focusable for HistoryPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HistoryPanel {
    /// The history of `session`'s file, scrolled to the newest entry.
    pub fn new(session: Entity<Session>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session_events = cx.subscribe(&session, |this, _, event, cx| {
            if matches!(event, SessionEvent::History) {
                this.rebuild(cx);
            }
        });
        let agent = Agent::for_session(&session, cx);
        let agent_changes = cx.observe(&agent, |_, _, cx| cx.notify());
        let mut panel = Self {
            session,
            agent,
            focus_handle: cx.focus_handle(),
            expanded: HashSet::new(),
            selected: None,
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            _session_events: session_events,
            _agent_changes: agent_changes,
        };
        panel.rebuild(cx);
        panel
    }

    /// Reads the history again and reveals the newest row.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.rows = flatten(self.session.read(cx).editor(), &self.expanded);
        if let Some(last) = self.rows.len().checked_sub(1) {
            VirtualList::reveal(&self.scroll, last);
        }
        cx.notify();
    }

    /// Expands `run` and scrolls its group into view, as "view in history"
    /// from the thread does. Does nothing for a run the history no longer
    /// holds.
    pub fn reveal_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.expanded.insert(run);
        self.rows = flatten(self.session.read(cx).editor(), &self.expanded);
        let header = self
            .rows
            .iter()
            .position(|row| matches!(row, FlatEntry::Run { id, .. } if *id == run));
        if let Some(header) = header {
            let last = self.rows[header + 1..]
                .iter()
                .take_while(|row| matches!(row, FlatEntry::Entry { in_run: true, .. }))
                .count();
            VirtualList::reveal(&self.scroll, header + last);
            VirtualList::reveal(&self.scroll, header);
        }
        cx.notify();
    }

    fn toggle(&mut self, run: RunId, cx: &mut Context<Self>) {
        if !self.expanded.remove(&run) {
            self.expanded.insert(run);
        }
        self.rows = flatten(self.session.read(cx).editor(), &self.expanded);
        cx.notify();
    }

    /// Highlights `entry` and selects the layers it changed that are still on
    /// your page.
    fn select(&mut self, entry: EntryId, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(entry);
        cx.notify();
        let layers = changed_layers_on_your_page(self.session.read(cx).editor(), entry);
        if !layers.is_empty() {
            let select = RunCommand::with_arguments("selection.set", json!({ "layers": layers }));
            window.dispatch_action(Box::new(select), cx);
        }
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
                    id,
                    actor,
                    label,
                    time,
                    in_run,
                    undone,
                } => {
                    let id = *id;
                    Row::new(("history", id.0), label.clone())
                        .depth(usize::from(*in_run))
                        .leaf()
                        .leading(ActorMarker::new(actor))
                        .trailing(time.clone())
                        .muted(*undone)
                        .selected(self.selected == Some(id))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.select(id, window, cx)),
                        )
                        .into_any_element()
                }
                FlatEntry::Run {
                    id,
                    agent,
                    actor,
                    request,
                    time,
                    count,
                    expanded,
                    state,
                } => {
                    let run = *id;
                    // A run no thread owns (an MCP client's) cannot be
                    // stopped from here.
                    let stop = (*state == RunState::Working
                        && self.agent.read(cx).can_stop_run(run))
                    .then(|| RunCommand::with_arguments("agent.stop", json!({ "run": run })));
                    let trailing = match (state, expanded) {
                        (RunState::Working, _) => SharedString::from("working"),
                        (RunState::Reverted, _) => SharedString::from("reverted"),
                        (RunState::Finished, true) => time.clone(),
                        (RunState::Finished, false) => {
                            format!("{count} {}", if *count == 1 { "change" } else { "changes" })
                                .into()
                        }
                    };
                    Row::new(
                        ("run", run.0),
                        SharedString::from(format!("\u{201C}{request}\u{201D}")),
                    )
                    .disclosure(*expanded)
                    .leading(ActorMarker::new(actor))
                    .muted(*state == RunState::Reverted)
                    .on_disclosure(cx.listener(move |this, _, _, cx| this.toggle(run, cx)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(run, cx)))
                    .when(*state != RunState::Reverted, |row| {
                        row.hover_control(run_controls(run, *agent, *state, stop))
                    })
                    .trailing(trailing)
                    .into_any_element()
                }
            })
            .collect()
    }
}

/// The run actions shown on hover (DESIGN.md §7.5): Follow while the
/// agent works, Stop with the command that stops its thread (`None` where
/// no thread owns the run), and Revert run.
fn run_controls(
    run: RunId,
    agent: ActorId,
    state: RunState,
    stop: Option<RunCommand>,
) -> impl IntoElement {
    let follow = RunCommand::with_arguments("view.follow", json!({ "actor": agent }));
    let revert = RunCommand::with_arguments("history.revert_run", json!({ "run": run }));
    let compare = RunCommand::with_arguments("run.compare", json!({ "run": run.0 }));
    div()
        .flex()
        .gap(metrics::SPACE_1)
        .when(state == RunState::Working, |this| {
            this.child(
                Button::new(("follow-run", run.0), "Follow")
                    .kind(ButtonKind::Quiet)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        window.dispatch_action(Box::new(follow.clone()), cx)
                    }),
            )
        })
        .children(stop.map(|stop| {
            Button::new(("stop-run", run.0), "Stop")
                .kind(ButtonKind::Quiet)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    window.dispatch_action(Box::new(stop.clone()), cx)
                })
        }))
        // A working run already has Follow and Stop here.
        .when(state != RunState::Working, |this| {
            this.child(
                Button::new(("compare-run", run.0), "Compare")
                    .kind(ButtonKind::Quiet)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        window.dispatch_action(Box::new(compare.clone()), cx)
                    }),
            )
        })
        .child(
            Button::new(("revert-run", run.0), "Revert run")
                .kind(ButtonKind::Quiet)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    window.dispatch_action(Box::new(revert.clone()), cx)
                }),
        )
}

/// The history as rows, oldest first. A run's header stands where its first
/// entry was made (or at the end while it has none); its entries follow it
/// only when it is expanded.
fn flatten(editor: &Editor, expanded: &HashSet<RunId>) -> Vec<FlatEntry> {
    let history = editor.history();
    let actor = |id: ActorId| {
        editor.participant(id).map_or_else(
            || Actor::agent(misketch_editor::AGENT_NAME),
            Actor::from_editor,
        )
    };
    let run_header = |run: RunId| {
        let details = history.run(run)?;
        let state = if details.reverted {
            RunState::Reverted
        } else if details.outcome.is_none() {
            RunState::Working
        } else {
            RunState::Finished
        };
        Some(FlatEntry::Run {
            id: run,
            agent: details.actor,
            actor: actor(details.actor),
            request: details.request.clone().into(),
            time: dates::when(details.started),
            count: history.run_entries(run).count(),
            expanded: expanded.contains(&run),
            state,
        })
    };
    let mut rows = Vec::new();
    let mut headed = HashSet::new();
    for entry in history.entries() {
        if let Some(run) = entry.run {
            if headed.insert(run) {
                rows.extend(run_header(run));
            }
            if !expanded.contains(&run) {
                continue;
            }
        }
        rows.push(FlatEntry::Entry {
            id: entry.id,
            actor: actor(entry.actor),
            label: match entry.subject(editor.document()) {
                Some(subject) => format!("{} · {subject}", entry.label).into(),
                None => entry.label.into(),
            },
            time: dates::when(entry.time),
            in_run: entry.run.is_some(),
            undone: entry.undone,
        });
    }
    let unheaded: Vec<RunId> = history
        .runs()
        .map(|run| run.id)
        .filter(|run| !headed.contains(run))
        .collect();
    rows.extend(unheaded.into_iter().filter_map(run_header));
    rows
}

/// The layers `entry` changed that still exist on your page.
fn changed_layers_on_your_page(editor: &Editor, entry: EntryId) -> Vec<NodeId> {
    let Some(page) = editor.actor(editor.you()).map(|you| you.page) else {
        return Vec::new();
    };
    let document = editor.document();
    editor
        .history()
        .entry(entry)
        .map(|entry| {
            entry
                .change()
                .touched()
                .into_iter()
                .filter(|&layer| layer != page && document.ancestors(layer).any(|a| a == page))
                .collect()
        })
        .unwrap_or_default()
}

impl Render for HistoryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("history")
            .track_focus(&self.focus_handle)
            .size_full()
            .map(|this| {
                if self.rows.is_empty() {
                    this.child(crate::components::EmptyState::new(
                        "Changes to this file appear here, yours and Claude's.",
                    ))
                } else {
                    this.child(VirtualList::new(
                        "history-rows",
                        self.rows.len(),
                        &self.scroll,
                        cx.processor(Self::render_rows),
                    ))
                }
            })
    }
}
