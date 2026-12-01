//! Pointer capture for gestures that start on one element and continue
//! anywhere in the window (scrubbing a field label, dragging a splitter or a
//! scrollbar thumb).

use gpui::{
    App, CursorStyle, DispatchPhase, IntoElement, MouseMoveEvent, MouseUpEvent, Window, canvas,
    div, prelude::*,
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
