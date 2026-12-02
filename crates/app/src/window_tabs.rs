//! Windows tabbed together (macOS).
//!
//! The system tab bar is hidden by the transparent, full-size title bar, so
//! the project window draws its own strip (DESIGN.md §6, Window tabs). The
//! tab group is read from the window itself rather than from GPUI's
//! `SystemWindowTabController`, which only learns about a group when the
//! window was already tabbed as it opened or when the system's own menu
//! items run. Off macOS a window is never tabbed, so every function here is
//! a no-op there.

use std::time::Duration;

use gpui::{AnyWindowHandle, App, SharedString, Window};

/// How long the system takes to regroup windows after a merge or a move.
const REGROUP_DELAY: Duration = Duration::from_millis(250);

/// One window in a tab group.
#[derive(Clone)]
pub struct WindowTab {
    /// The window the tab shows.
    pub handle: AnyWindowHandle,
    /// The window's title as the system knows it.
    pub title: SharedString,
    /// Whether this is the window asking.
    pub current: bool,
}

/// The tabs of `window`'s group in tab order, or none when it stands alone.
///
/// In debug builds, `MISKETCH_FAKE_TABS=1` adds a second tab pointing at
/// `window` itself, to see the strip where windows are never tabbed.
pub fn group(window: &Window) -> Vec<WindowTab> {
    let current = window.window_handle();
    let mut tabs: Vec<WindowTab> = window
        .tabbed_windows()
        .unwrap_or_default()
        .into_iter()
        .map(|tab| WindowTab {
            current: tab.id == current.window_id(),
            handle: tab.handle,
            title: tab.title,
        })
        .collect();
    #[cfg(debug_assertions)]
    if tabs.is_empty() && std::env::var_os("MISKETCH_FAKE_TABS").is_some() {
        tabs = ["", "Second project"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| WindowTab {
                handle: current,
                title: title.into(),
                current: index == 0,
            })
            .collect();
    }
    if tabs.len() < 2 {
        tabs.clear();
    }
    tabs
}

/// Brings the tab after `window`'s forward, wrapping around.
pub fn select_next(window: &Window, cx: &mut App) {
    select_relative(window, 1, cx);
}

/// Brings the tab before `window`'s forward, wrapping around.
pub fn select_previous(window: &Window, cx: &mut App) {
    select_relative(window, -1, cx);
}

/// Brings the window of `tab` forward.
pub fn select(tab: &WindowTab, cx: &mut App) {
    let handle = tab.handle;
    // Deferred: called from a click in some window of the group, which is
    // mid-update and could not itself be updated from here.
    cx.defer(move |cx| {
        let outcome = handle.update(cx, |_, window, _| window.activate_window());
        eprintln!("TABDEBUG activate {:?} ok {}", handle.window_id(), outcome.is_ok());
    });
}

/// Closes the window of `tab` (the window asking included), then redraws
/// the strips of its group.
pub fn close(tab: &WindowTab, cx: &mut App) {
    let handle = tab.handle;
    // Deferred for the same reason as `select`: closing the asking window's
    // own tab would otherwise be dropped.
    cx.defer(move |cx| {
        let outcome = handle.update(cx, |_, window, _| window.remove_window());
        eprintln!("TABDEBUG remove {:?} ok {}", handle.window_id(), outcome.is_ok());
        redraw_after_regrouping(cx);
    });
}

/// Redraws every window once the system has regrouped them (after a merge,
/// a move to a new window, or a close), so each strip shows the new group.
pub fn redraw_after_regrouping(cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(REGROUP_DELAY).await;
        cx.update(|cx| {
            for handle in cx.windows() {
                handle.update(cx, |_, window, _| window.refresh()).ok();
            }
        });
    })
    .detach();
}

fn select_relative(window: &Window, step: isize, cx: &mut App) {
    let tabs = group(window);
    let Some(current) = tabs.iter().position(|tab| tab.current) else {
        return;
    };
    let next = (current as isize + step).rem_euclid(tabs.len() as isize) as usize;
    select(&tabs[next], cx);
}
