//! Pointer capture for gestures that start on one element and continue
//! anywhere in the window (scrubbing a field label, dragging a splitter or a
//! scrollbar thumb).

use gpui::{
    App, CursorStyle, DispatchPhase, FocusHandle, IntoElement, KeyBinding, MouseMoveEvent,
    MouseUpEvent, Window, actions, canvas, div, prelude::*,
};

/// While rendered, holds the pointer for one gesture: every pointer move in
/// the window goes to `on_move`, the release goes to `on_release`, and the
/// window shows `cursor` throughout, wherever the pointer is.
///
/// Render it only while the gesture is in progress (from the element's mouse
/// down until `on_release` runs).
pub fn pointer_capture(
    cursor: CursorStyle,
    on_move: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
    on_release: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div().absolute().size_0().child(
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.set_window_cursor_style(cursor);
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        on_move(event, window, cx);
                        window.refresh();
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        on_release(event, window, cx);
                        window.refresh();
                    }
                });
            },
        )
        .size_0(),
    )
}

actions!(gesture, [CancelGesture]);

/// The key context in which Esc means [`CancelGesture`]; a modal view can
/// use it too, so Esc closes it ahead of Esc's other meanings.
pub const ESCAPE_CONTEXT: &str = "Gesture";

/// Binds Esc to cancelling a gesture in progress. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "escape",
        CancelGesture,
        Some(ESCAPE_CONTEXT),
    )]);
}

/// Calls `on_escape` when Esc is pressed while `focus` is focused, ahead of
/// Esc's other meanings. Render it during a gesture that Esc cancels (a
/// scrub, a drag in a color picker) and focus `focus` when the gesture
/// starts: keys only travel along the focus path.
pub fn escape_capture(
    focus: &FocusHandle,
    on_escape: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .absolute()
        .size_0()
        .key_context(ESCAPE_CONTEXT)
        .track_focus(focus)
        .on_action(move |_: &CancelGesture, window, cx| on_escape(window, cx))
}
