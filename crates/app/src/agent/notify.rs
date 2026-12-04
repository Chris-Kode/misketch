//! System notifications about threads while misketch is not in front
//! (DESIGN.md §8, *Notifications*). Pressing one opens its thread.

use std::path::{Path, PathBuf};

use gpui::{App, Entity, Global, SystemNotification};

use super::{Agent, AgentEvent, News, ThreadId};
use crate::settings::Settings;

/// Between a notification tag's project folder and its thread: a character
/// no path holds in practice.
const SEPARATOR: char = '\u{1f}';

/// Posts `agent`'s news, from now on.
pub(super) fn watch(agent: &Entity<Agent>, folder: PathBuf, cx: &mut App) {
    answer_presses(cx);
    cx.subscribe(agent, move |_, event: &AgentEvent, cx| {
        if let AgentEvent::News(news) = event {
            post(&folder, news, cx);
        }
    })
    .detach();
}

fn post(folder: &Path, news: &News, cx: &mut App) {
    let wanted = news.ends_a_wait()
        && cx
            .try_global::<Settings>()
            .is_some_and(|settings| settings.notify);
    if !wanted || in_front(cx) {
        return;
    }
    cx.show_system_notification(SystemNotification {
        tag: format!("{}{SEPARATOR}{}", folder.display(), news.thread.0).into(),
        title: "misketch".into(),
        body: news.words().into(),
        actions: Vec::new(),
    });
}

/// Whether one of misketch's windows has the keyboard.
fn in_front(cx: &mut App) -> bool {
    cx.windows().into_iter().any(|window| {
        window
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false)
    })
}

/// A pressed notification brings its thread forward. Installed once.
fn answer_presses(cx: &mut App) {
    if cx.try_global::<Answering>().is_some() {
        return;
    }
    cx.set_global(Answering);
    cx.on_system_notification_response(|response, cx| {
        let Some((folder, thread)) = response.tag.split_once(SEPARATOR) else {
            return;
        };
        let Ok(thread) = thread.parse() else {
            return;
        };
        cx.activate(true);
        crate::workspace::show_thread(Path::new(folder), ThreadId(thread), cx);
    });
}

struct Answering;

impl Global for Answering {}
