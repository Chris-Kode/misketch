//! Multi-line text editing: wrapped lines, caret, selection, words,
//! clipboard and IME.
//!
//! [`TextArea`] is the multi-line sibling of [`super::TextInput`]: the same
//! keys (it answers the input's actions under the same key context, so
//! single-key tool shortcuts stay off while typing), plus Shift-Enter for a
//! new line and Up/Down between visual lines. Enter submits. It grows with
//! its text up to a number of lines, then scrolls. Like the input, it draws
//! only text, caret and selection in the inherited text style; the owner
//! draws the box.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine,
    actions, fill, point, prelude::*, px, size,
};

use super::text_editing::{
    next_boundary, next_word_end, previous_boundary, previous_word_start, range_from_utf16,
    range_to_utf16, word_range_at,
};
use super::text_input::{
    Backspace, Cancel, Copy, Cut, Delete, DeleteWordLeft, DeleteWordRight, End, Home, KEY_CONTEXT,
    Left, Paste, Right, SelectAll, SelectLeft, SelectRight, SelectToEnd, SelectToHome,
    SelectWordLeft, SelectWordRight, Submit, WordLeft, WordRight,
};
use crate::theme::{Theme, metrics};

actions!(text_area, [Newline, Up, Down, SelectUp, SelectDown]);

/// The key context only text areas set, for their own keys.
const AREA_CONTEXT: &str = "TextArea";

/// Lines shown before the area scrolls, unless set with
/// [`TextArea::set_max_lines`].
const DEFAULT_MAX_LINES: usize = 6;

/// What a [`TextArea`] tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextAreaEvent {
    /// The text changed by typing, pasting, cutting or IME composition.
    Changed,
    /// Enter was pressed (Shift-Enter adds a line instead).
    Submitted,
    /// Escape was pressed.
    Cancelled,
    /// Backspace was pressed with no text to delete (the owner may remove
    /// what sits before the text, such as an attached chip).
    BackspaceWhenEmpty,
    /// An encoded image (PNG, JPEG, GIF, WebP, ...) was pasted; the owner
    /// decides whether to take it. Text pasted with it is inserted as usual.
    PastedImage(Vec<u8>),
}

/// Editable, wrapping, multi-line text. Create it with
/// `cx.new(|cx| TextArea::new(window, cx))` and render the entity inside a
/// box that sets the type style.
pub struct TextArea {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    max_lines: usize,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    scroll_y: Pixels,
    /// The last layout: each hard line's start offset and its wrapped
    /// shape, the text origin and the line height.
    layout: Option<Rc<Layout>>,
    is_selecting: bool,
    selecting_words_from: Option<Range<usize>>,
}

struct Layout {
    lines: Vec<(usize, WrappedLine)>,
    origin: Point<Pixels>,
    line_height: Pixels,
}

impl Layout {
    /// Where the caret for `offset` goes, relative to the text origin.
    fn position(&self, offset: usize) -> Point<Pixels> {
        let mut y = px(0.);
        for (start, line) in &self.lines {
            if offset <= start + line.len() {
                let local = line
                    .position_for_index(offset - start, self.line_height)
                    .unwrap_or_default();
                return point(local.x, y + local.y);
            }
            y += line.size(self.line_height).height;
        }
        point(px(0.), (y - self.line_height).max(px(0.)))
    }

    /// The offset closest to `position`, relative to the text origin.
    fn offset(&self, position: Point<Pixels>) -> usize {
        let mut y = px(0.);
        for (index, (start, line)) in self.lines.iter().enumerate() {
            let height = line.size(self.line_height).height;
            let last = index + 1 == self.lines.len();
            if position.y < y + height || last {
                let local = point(
                    position.x.max(px(0.)),
                    (position.y - y).clamp(px(0.), height - metrics::HAIRLINE),
                );
                let index = match line.closest_index_for_position(local, self.line_height) {
                    Ok(index) | Err(index) => index,
                };
                return start + index.min(line.len());
            }
            y += height;
        }
        0
    }

    fn height(&self) -> Pixels {
        self.lines
            .iter()
            .map(|(_, line)| line.size(self.line_height).height)
            .fold(px(0.), |total, height| total + height)
    }
}

impl EventEmitter<TextAreaEvent> for TextArea {}

impl TextArea {
    /// Binds the keys only text areas have. Call once at startup, after
    /// [`super::TextInput::bind_keys`].
    pub fn bind_keys(cx: &mut App) {
        let context = Some(AREA_CONTEXT);
        cx.bind_keys([
            KeyBinding::new("shift-enter", Newline, context),
            KeyBinding::new("up", Up, context),
            KeyBinding::new("down", Down, context),
            KeyBinding::new("shift-up", SelectUp, context),
            KeyBinding::new("shift-down", SelectDown, context),
        ]);
    }

    /// An empty area.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            content: String::new(),
            placeholder: SharedString::default(),
            max_lines: DEFAULT_MAX_LINES,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            scroll_y: px(0.),
            layout: None,
            is_selecting: false,
            selecting_words_from: None,
        }
    }

    /// The current text; lines are separated by `\n`.
    pub fn text(&self) -> &str {
        &self.content
    }

    /// Replaces the text without emitting [`TextAreaEvent::Changed`]; the
    /// caret moves to the end.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.content = text.into();
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    /// Sets the text shown in `--text-3` while the area is empty.
    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// Sets how many lines show before the area scrolls (at least 1).
    pub fn set_max_lines(&mut self, lines: usize) {
        self.max_lines = lines.max(1);
    }

    /// Whether the area has keyboard focus.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify()
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify()
    }

    fn replace_selection(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, text, window, cx);
    }

    /// The start and end of the hard line holding `offset`.
    fn line_bounds(&self, offset: usize) -> Range<usize> {
        let start = self.content[..offset]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let end = self.content[offset..]
            .find('\n')
            .map_or(self.content.len(), |index| offset + index);
        start..end
    }

    /// The offset one visual line above (`-1`) or below (`1`) the caret.
    fn vertical(&self, direction: f32) -> usize {
        let Some(layout) = &self.layout else {
            return self.cursor_offset();
        };
        let caret = layout.position(self.cursor_offset());
        let target = caret.y + layout.line_height * direction + layout.line_height / 2.;
        if target < px(0.) {
            return 0;
        }
        if target >= layout.height() {
            return self.content.len();
        }
        layout.offset(point(caret.x, target))
    }

    fn offset_for_mouse(&self, position: Point<Pixels>) -> usize {
        match &self.layout {
            Some(layout) if !self.content.is_empty() => layout.offset(position - layout.origin),
            _ => self.content.len(),
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.content.is_empty() {
            cx.emit(TextAreaEvent::BackspaceWhenEmpty);
            return;
        }
        if self.selected_range.is_empty() {
            self.select_to(previous_boundary(&self.content, self.cursor_offset()), cx);
        }
        self.replace_selection("", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(next_boundary(&self.content, self.cursor_offset()), cx);
        }
        self.replace_selection("", window, cx)
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            self.select_to(previous_word_start(&self.content, self.cursor_offset()), cx);
        }
        self.replace_selection("", window, cx)
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            self.select_to(next_word_end(&self.content, self.cursor_offset()), cx);
        }
        self.replace_selection("", window, cx)
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(previous_boundary(&self.content, self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(next_boundary(&self.content, self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(previous_word_start(&self.content, self.cursor_offset()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(next_word_end(&self.content, self.cursor_offset()), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(previous_boundary(&self.content, self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(next_boundary(&self.content, self.cursor_offset()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(previous_word_start(&self.content, self.cursor_offset()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(next_word_end(&self.content, self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_bounds(self.cursor_offset()).start, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_bounds(self.cursor_offset()).end, cx);
    }

    fn select_to_home(&mut self, _: &SelectToHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_bounds(self.cursor_offset()).start, cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_bounds(self.cursor_offset()).end, cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical(-1.), cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical(1.), cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(-1.), cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(1.), cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_selection("\n", window, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            let selected = self.content[self.selected_range.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            let selected = self.content[self.selected_range.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
            self.replace_selection("", window, cx)
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        for entry in item.entries() {
            if let gpui::ClipboardEntry::Image(image) = entry {
                cx.emit(TextAreaEvent::PastedImage(image.bytes.clone()));
            }
        }
        if let Some(text) = item.text() {
            self.replace_selection(&text.replace("\r\n", "\n"), window, cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextAreaEvent::Submitted);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextAreaEvent::Cancelled);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let offset = self.offset_for_mouse(event.position);
        match event.click_count {
            2 => {
                let word = word_range_at(&self.content, offset);
                self.selecting_words_from = Some(word.clone());
                self.selected_range = word;
                self.selection_reversed = false;
                cx.notify();
            }
            count if count >= 3 => {
                self.selecting_words_from = None;
                self.selected_range = self.line_bounds(offset);
                self.selection_reversed = false;
                cx.notify();
                return;
            }
            _ => {
                self.selecting_words_from = None;
                if event.modifiers.shift {
                    self.select_to(offset, cx);
                } else {
                    self.move_to(offset, cx)
                }
            }
        }
        self.is_selecting = true;
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
        self.selecting_words_from = None;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_selecting {
            return;
        }
        let offset = self.offset_for_mouse(event.position);
        match self.selecting_words_from.clone() {
            Some(anchor) => {
                let word = word_range_at(&self.content, offset);
                if offset < anchor.start {
                    self.selected_range = word.start..anchor.end;
                    self.selection_reversed = true;
                } else {
                    self.selected_range = anchor.start..word.end.max(anchor.end);
                    self.selection_reversed = false;
                }
                cx.notify();
            }
            None => self.select_to(offset, cx),
        }
    }
}

impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = range_from_utf16(&self.content, &range_utf16);
        actual_range.replace(range_to_utf16(&self.content, &range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: range_to_utf16(&self.content, &self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = range_from_utf16(&self.content, &range_utf16);
        self.selection_reversed = false;
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| range_to_utf16(&self.content, range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| range_from_utf16(&self.content, range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.content.replace_range(range.clone(), new_text);
        let caret = range.start + new_text.len();
        self.selected_range = caret..caret;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.emit(TextAreaEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| range_from_utf16(&self.content, range))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.content.replace_range(range.clone(), new_text);
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let inserted = &self.content[range.start..range.start + new_text.len()];
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                let local = range_from_utf16(inserted, &selected);
                range.start + local.start..range.start + local.end
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        cx.emit(TextAreaEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = range_from_utf16(&self.content, &range_utf16);
        let start = layout.origin + layout.position(range.start);
        let end = layout.origin + layout.position(range.end);
        Some(Bounds::from_corners(
            start,
            point(end.x.max(start.x), start.y + layout.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let offset = layout.offset(point - layout.origin);
        Some(range_to_utf16(&self.content, &(offset..offset)).start)
    }
}

impl Focusable for TextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::div()
            .id("text-area")
            .key_context(format!("{KEY_CONTEXT} {AREA_CONTEXT}").as_str())
            .track_focus(&self.focus_handle)
            .w_full()
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_to_home))
            .on_action(cx.listener(Self::select_to_end))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextBlock { area: cx.entity() })
    }
}

/// Paints one area's wrapped text, selection and caret, and registers it
/// with the platform input handler (IME).
struct TextBlock {
    area: Entity<TextArea>,
}

struct TextBlockPrepaint {
    layout: Rc<Layout>,
    selection: Vec<Bounds<Pixels>>,
    caret: Bounds<Pixels>,
}

impl TextBlock {
    /// The text to shape (the placeholder when empty) and its runs.
    fn runs(&self, window: &Window, cx: &App) -> (SharedString, Vec<TextRun>) {
        let colors = Theme::of(cx).colors();
        let area = self.area.read(cx);
        let style = window.text_style();
        let (text, color) = if area.content.is_empty() {
            (area.placeholder.clone(), colors.text_3)
        } else {
            (SharedString::from(area.content.clone()), style.color)
        };
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match area.marked_range.as_ref() {
            Some(marked) if !area.content.is_empty() => [
                (0..marked.start, None),
                (
                    marked.clone(),
                    Some(UnderlineStyle {
                        color: Some(color),
                        thickness: metrics::HAIRLINE,
                        wavy: false,
                    }),
                ),
                (marked.end..text.len(), None),
            ]
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .map(|(range, underline)| TextRun {
                len: range.len(),
                underline,
                ..run.clone()
            })
            .collect(),
            _ => vec![run],
        };
        (text, runs)
    }
}

/// Shapes `text` wrapped at `width` (unwrapped for `None`) into hard lines with their start
/// offsets.
fn shape(
    text: SharedString,
    runs: &[TextRun],
    width: Option<Pixels>,
    window: &Window,
) -> Vec<(usize, WrappedLine)> {
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    let lines = window
        .text_system()
        .shape_text(text, font_size, runs, width, None)
        .map(|lines| lines.into_vec())
        .unwrap_or_default();
    let mut start = 0;
    lines
        .into_iter()
        .map(|line| {
            let line_start = start;
            start += line.len() + 1;
            (line_start, line)
        })
        .collect()
}

impl Element for TextBlock {
    type RequestLayoutState = ();
    type PrepaintState = TextBlockPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (text, runs) = self.runs(window, cx);
        let max_lines = self.area.read(cx).max_lines;
        let line_height = window.line_height();
        let mut style = Style::default();
        style.size.width = gpui::relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            // Without a width to fill, the area is as wide as its longest
            // line.
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let lines = shape(
                text.clone(),
                &runs,
                width.map(|width| width - metrics::CARET),
                window,
            );
            let width = width.unwrap_or_else(|| {
                lines
                    .iter()
                    .map(|(_, line)| line.width())
                    .fold(px(0.), Pixels::max)
                    + metrics::CARET
            });
            let rows: usize = lines
                .iter()
                .map(|(_, line)| line.wrap_boundaries().len() + 1)
                .sum();
            size(width, line_height * rows.clamp(1, max_lines))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (text, runs) = self.runs(window, cx);
        let line_height = window.line_height();
        let lines = shape(
            text,
            &runs,
            Some(bounds.size.width - metrics::CARET),
            window,
        );
        let area = self.area.read(cx);
        let mut layout = Layout {
            lines,
            origin: bounds.origin,
            line_height,
        };

        // Keep the caret in view when the text is taller than the box.
        let caret_offset = if area.content.is_empty() {
            0
        } else {
            area.cursor_offset()
        };
        let caret_local = layout.position(caret_offset);
        let mut scroll_y = area.scroll_y;
        if caret_local.y - scroll_y + line_height > bounds.size.height {
            scroll_y = caret_local.y + line_height - bounds.size.height;
        }
        if caret_local.y < scroll_y {
            scroll_y = caret_local.y;
        }
        scroll_y = scroll_y.clamp(px(0.), (layout.height() - bounds.size.height).max(px(0.)));
        layout.origin = point(bounds.left(), bounds.top() - scroll_y);

        let selection = if area.selected_range.is_empty() || area.content.is_empty() {
            Vec::new()
        } else {
            selection_rows(&layout, area.selected_range.clone(), bounds)
        };
        let caret = Bounds::new(
            layout.origin + caret_local,
            size(metrics::CARET, line_height),
        );
        TextBlockPrepaint {
            layout: Rc::new(layout),
            selection,
            caret,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let colors = *Theme::of(cx).colors();
        let focus_handle = self.area.read(cx).focus_handle.clone();
        let focused = focus_handle.is_focused(window);
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.area.clone()),
            cx,
        );
        let mask = bounds.extend(gpui::Edges {
            left: px(0.),
            right: metrics::CARET,
            top: px(0.),
            bottom: px(0.),
        });
        window.with_content_mask(Some(gpui::ContentMask { bounds: mask }), |window| {
            if focused {
                for row in &prepaint.selection {
                    window.paint_quad(fill(*row, colors.accent_wash));
                }
            }
            let line_height = prepaint.layout.line_height;
            let mut y = prepaint.layout.origin.y;
            for (_, line) in &prepaint.layout.lines {
                let origin = point(prepaint.layout.origin.x, y);
                line.paint(origin, line_height, TextAlign::Left, None, window, cx)
                    .ok();
                y += line.size(line_height).height;
            }
            if focused && prepaint.selection.is_empty() {
                window.paint_quad(fill(prepaint.caret, colors.text));
            }
        });
        let layout = prepaint.layout.clone();
        let scroll_y = bounds.top() - layout.origin.y;
        self.area.update(cx, |area, _| {
            area.layout = Some(layout);
            area.scroll_y = scroll_y;
        });
    }
}

/// The selection as one rectangle per visual row it covers.
fn selection_rows(
    layout: &Layout,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
) -> Vec<Bounds<Pixels>> {
    let start = layout.position(range.start);
    let end = layout.position(range.end);
    let height = layout.line_height;
    let row = |left: Pixels, right: Pixels, top: Pixels| {
        Bounds::from_corners(
            point(layout.origin.x + left, layout.origin.y + top),
            point(
                layout.origin.x + right.max(left + metrics::CARET),
                layout.origin.y + top + height,
            ),
        )
    };
    if start.y == end.y {
        return vec![row(start.x, end.x, start.y)];
    }
    let full = bounds.size.width;
    let mut rows = vec![row(start.x, full, start.y)];
    let mut top = start.y + height;
    while top < end.y {
        rows.push(row(px(0.), full, top));
        top += height;
    }
    rows.push(row(px(0.), end.x, end.y));
    rows
}
