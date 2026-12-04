//! The open thread (DESIGN.md §7.4, §8 *Open thread*): its messages as the
//! [`Transcript`] draws them, kept scrolled to the newest while a reply
//! streams.

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement, div, point, prelude::*, px};

use super::{
    ThreadsEvent, ThreadsPanel,
    list::{EMPTY, example_rows},
    transcript::Transcript,
    usage_line,
};
use crate::{
    agent,
    components::{EmptyState, ScrollArea},
    theme::metrics,
};

impl ThreadsPanel {
    /// The open thread's messages, or the empty state line for a thread
    /// with none.
    pub(super) fn render_open(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = self
            .open_id()
            .and_then(|id| self.agent.read(cx).thread(id, cx));
        let panel = cx.weak_entity();
        let transcript = Transcript {
            session: self.session.clone(),
            agent: self.agent.clone(),
            reveal_run: Rc::new(move |run, _, cx| {
                let _ = panel.update(cx, |_, cx| cx.emit(ThreadsEvent::RevealRun(run)));
            }),
        };
        let messages: Vec<AnyElement> = view
            .iter()
            .flat_map(|view| transcript.messages(view, cx))
            .collect();
        let usage = self
            .open_id()
            .and_then(|id| self.agent.read(cx).usage(Some(id)))
            .map(|spent| usage_line(format!("This thread · {spent}"), cx));
        if messages.is_empty() {
            let problem = agent::claude_problem(cx);
            let offered = problem.is_none() && self.selection(cx).is_empty();
            let line = EmptyState::new(problem.unwrap_or_else(|| EMPTY.to_owned())).marked();
            return if offered {
                line.rows(example_rows())
            } else {
                line
            }
            .into_any_element();
        }
        ScrollArea::new("thread-messages")
            .track_scroll(&self.messages_scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(metrics::SPACE_4)
                    .px(metrics::PANEL_PADDING)
                    .pt(metrics::SPACE_2)
                    .pb(metrics::SPACE_3)
                    .children(messages)
                    .children(usage),
            )
            .into_any_element()
    }

    /// Scrolls to the newest message when one arrives or the reply grows.
    pub(super) fn follow_newest(&mut self, cx: &gpui::App) {
        let view = self
            .open_id()
            .and_then(|id| self.agent.read(cx).thread(id, cx));
        let seen = view.map_or((0, 0), |view| view.extent());
        if seen != self.seen {
            self.seen = seen;
            self.messages_scroll.set_offset(point(px(0.), px(f32::MIN)));
        }
    }
}
