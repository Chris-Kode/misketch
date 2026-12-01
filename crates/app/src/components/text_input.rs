//! Single-line text editing: caret, selection, words, clipboard and IME.
//!
//! [`TextInput`] is the editing core behind every place a person types (fields,
//! the command bar, in-place rename). It draws only the text, caret and
//! selection in the inherited text style; the surrounding view decides the box,
//! border and type. Owners listen to [`TextInputEvent`]s.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ShapedLine,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, actions, fill,
    point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::{Theme, metrics};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Home,
        End,
        SelectToHome,
        SelectToEnd,
        Copy,
        Cut,
        Paste,
        Submit,
        Cancel,
    ]
);

/// The key context every text input sets. Keymap entries that must not fire
/// while a person is typing (single-key tool shortcuts) exclude it.
pub const KEY_CONTEXT: &str = "TextInput";

/// What a [`TextInput`] tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The text changed by typing, pasting, cutting or IME composition.
    Changed,
    /// Enter was pressed.
    Submitted,
    /// Escape was pressed.
    Cancelled,
    /// Focus left the input.
    Blurred,
}

/// An editable single line of text. Create it with `cx.new(TextInput::new)`
/// and render the entity inside a box that sets the type style.
pub struct TextInput {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    alignment: TextAlign,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    scroll_x: Pixels,
    last_layout: Option<ShapedLine>,
    last_text_origin: Option<Point<Pixels>>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    selecting_words_from: Option<Range<usize>>,
    selects_all_on_focus: bool,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    /// Binds the editing keys. Call once at startup.
    pub fn bind_keys(cx: &mut App) {
        let context = Some(KEY_CONTEXT);
        cx.bind_keys([
            KeyBinding::new("backspace", Backspace, context),
            KeyBinding::new("shift-backspace", Backspace, context),
            KeyBinding::new("delete", Delete, context),
            KeyBinding::new("left", Left, context),
            KeyBinding::new("right", Right, context),
            KeyBinding::new("shift-left", SelectLeft, context),
            KeyBinding::new("shift-right", SelectRight, context),
            KeyBinding::new("home", Home, context),
            KeyBinding::new("end", End, context),
            KeyBinding::new("shift-home", SelectToHome, context),
            KeyBinding::new("shift-end", SelectToEnd, context),
            KeyBinding::new("enter", Submit, context),
            KeyBinding::new("escape", Cancel, context),
        ]);
        if cfg!(target_os = "macos") {
            cx.bind_keys([
                KeyBinding::new("alt-left", WordLeft, context),
                KeyBinding::new("alt-right", WordRight, context),
                KeyBinding::new("alt-shift-left", SelectWordLeft, context),
                KeyBinding::new("alt-shift-right", SelectWordRight, context),
                KeyBinding::new("alt-backspace", DeleteWordLeft, context),
                KeyBinding::new("alt-delete", DeleteWordRight, context),
                KeyBinding::new("cmd-left", Home, context),
                KeyBinding::new("cmd-right", End, context),
                KeyBinding::new("cmd-shift-left", SelectToHome, context),
                KeyBinding::new("cmd-shift-right", SelectToEnd, context),
                KeyBinding::new("cmd-a", SelectAll, context),
                KeyBinding::new("cmd-c", Copy, context),
                KeyBinding::new("cmd-x", Cut, context),
                KeyBinding::new("cmd-v", Paste, context),
            ]);
        } else {
            cx.bind_keys([
                KeyBinding::new("ctrl-left", WordLeft, context),
                KeyBinding::new("ctrl-right", WordRight, context),
                KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
                KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
                KeyBinding::new("ctrl-backspace", DeleteWordLeft, context),
                KeyBinding::new("ctrl-delete", DeleteWordRight, context),
                KeyBinding::new("ctrl-a", SelectAll, context),
                KeyBinding::new("ctrl-c", Copy, context),
                KeyBinding::new("ctrl-x", Cut, context),
                KeyBinding::new("ctrl-v", Paste, context),
                KeyBinding::new("shift-insert", Paste, context),
                KeyBinding::new("ctrl-insert", Copy, context),
            ]);
        }
    }

    /// An empty, left-aligned input.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        cx.on_focus(&focus_handle, window, |this, _, cx| {
            if this.selects_all_on_focus {
                this.select_all_text(cx);
            }
        })
        .detach();
        cx.on_blur(&focus_handle, window, |this, _window, cx| {
            this.is_selecting = false;
            cx.emit(TextInputEvent::Blurred);
            cx.notify();
        })
        .detach();
        Self {
            focus_handle,
            content: String::new(),
            placeholder: SharedString::default(),
            alignment: TextAlign::Left,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            scroll_x: px(0.),
            last_layout: None,
            last_text_origin: None,
            last_bounds: None,
            is_selecting: false,
            selecting_words_from: None,
            selects_all_on_focus: false,
        }
    }

    /// The current text.
    pub fn text(&self) -> &str {
        &self.content
    }

    /// Replaces the text without emitting [`TextInputEvent::Changed`]; the caret
    /// moves to the end.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.content = text.into().replace('\n', " ");
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    /// Sets the text shown in `--text-3` while the input is empty.
    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// Sets the horizontal alignment of the text (numbers are right-aligned).
    pub fn set_alignment(&mut self, alignment: TextAlign) {
        self.alignment = alignment;
    }

    /// Includes the input in Tab order or leaves it out (an input another
    /// actor holds).
    pub fn set_tab_stop(&mut self, tab_stop: bool) {
        self.focus_handle = self.focus_handle.clone().tab_stop(tab_stop);
    }

    /// Selects the whole text whenever the input gains focus, by click or by
    /// Tab (numeric fields: typing replaces the value).
    pub fn select_all_on_focus(&mut self) {
        self.selects_all_on_focus = true;
    }

    /// Selects the whole text.
    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    /// Whether the input has keyboard focus.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_word_start(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_word_end(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.previous_word_start(self.cursor_offset()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next_word_end(self.cursor_offset()), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_word_start(self.cursor_offset()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_word_end(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn select_to_home(&mut self, _: &SelectToHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), cx);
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
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace('\n', " "), window, cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Submitted);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Cancelled);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gaining_focus = !self.focus_handle.is_focused(window);
        window.focus(&self.focus_handle, cx);
        if gaining_focus && self.selects_all_on_focus && !event.modifiers.shift {
            self.select_all_text(cx);
            return;
        }
        let offset = self.index_for_mouse_position(event.position);
        match event.click_count {
            2 => {
                let word = self.word_range_at(offset);
                self.selecting_words_from = Some(word.clone());
                self.selected_range = word;
                self.selection_reversed = false;
                cx.notify();
            }
            count if count >= 3 => {
                self.selecting_words_from = None;
                self.select_all_text(cx);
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
        let offset = self.index_for_mouse_position(event.position);
        match self.selecting_words_from.clone() {
            Some(anchor) => {
                let word = self.word_range_at(offset);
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

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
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

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(origin), Some(line)) = (self.last_text_origin, self.last_layout.as_ref()) else {
            return self.content.len();
        };
        if self.content.is_empty() {
            return 0;
        }
        line.closest_index_for_x(position.x - origin.x)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.content.len())
    }

    fn previous_word_start(&self, offset: usize) -> usize {
        self.content
            .unicode_word_indices()
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_word_end(&self, offset: usize) -> usize {
        self.content
            .unicode_word_indices()
            .find_map(|(index, word)| (index + word.len() > offset).then_some(index + word.len()))
            .unwrap_or(self.content.len())
    }

    /// The word (or run of punctuation or spaces) touching `offset`.
    fn word_range_at(&self, offset: usize) -> Range<usize> {
        self.content
            .split_word_bound_indices()
            .map(|(index, word)| index..index + word.len())
            .find(|range| {
                range.contains(&offset) || range.end == offset && offset == self.content.len()
            })
            .unwrap_or(offset..offset)
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for character in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += character.len_utf16();
            utf8_offset += character.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for character in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += character.len_utf8();
            utf16_offset += character.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn replace_range(&mut self, range: Range<usize>, new_text: &str) {
        self.content.replace_range(range, new_text);
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let new_text = new_text.replace('\n', " ");
        self.replace_range(range.clone(), &new_text);
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range = None;
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.replace_range(range.clone(), new_text);
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.last_layout.as_ref()?;
        let origin = self.last_text_origin?;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(origin.x + layout.x_for_index(range.start), bounds.top()),
            point(origin.x + layout.x_for_index(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let origin = self.last_text_origin?;
        let layout = self.last_layout.as_ref()?;
        let index = layout.closest_index_for_x(point.x - origin.x);
        Some(self.offset_to_utf16(index))
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::div()
            .id("text-input")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .w_full()
            .flex()
            .items_center()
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
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextLine { input: cx.entity() })
    }
}

/// Paints one input's text, selection and caret, and registers it with the
/// platform input handler (IME).
struct TextLine {
    input: Entity<TextInput>,
}

struct TextLinePrepaint {
    line: ShapedLine,
    text_origin: Point<Pixels>,
    scroll_x: Pixels,
    selection: Option<Bounds<Pixels>>,
    caret: Bounds<Pixels>,
}

impl Element for TextLine {
    type RequestLayoutState = ();
    type PrepaintState = TextLinePrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let colors = *Theme::of(cx).colors();
        let input = self.input.read(cx);
        let style = window.text_style();
        let (display_text, color) = if input.content.is_empty() {
            (input.placeholder.clone(), colors.text_3)
        } else {
            (SharedString::from(input.content.clone()), style.color)
        };
        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match input.marked_range.as_ref() {
            Some(marked) if !input.content.is_empty() => [
                (0..marked.start, None),
                (
                    marked.clone(),
                    Some(UnderlineStyle {
                        color: Some(color),
                        thickness: metrics::HAIRLINE,
                        wavy: false,
                    }),
                ),
                (marked.end..display_text.len(), None),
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
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let caret_x = if input.content.is_empty() {
            px(0.)
        } else {
            line.x_for_index(input.cursor_offset())
        };
        let text_width = if input.content.is_empty() {
            px(0.)
        } else {
            line.width
        };
        let available = bounds.size.width - metrics::CARET;
        let mut scroll_x = input.scroll_x;
        if text_width <= available {
            scroll_x = px(0.);
        } else {
            if caret_x - scroll_x > available {
                scroll_x = caret_x - available;
            }
            if caret_x < scroll_x {
                scroll_x = caret_x;
            }
            scroll_x = scroll_x.clamp(px(0.), text_width - available);
        }
        let shown_width = line.width.max(text_width);
        let align_offset = match input.alignment {
            TextAlign::Right if shown_width <= available => available - shown_width,
            TextAlign::Center if shown_width <= available => (available - shown_width) / 2.,
            _ => px(0.),
        };
        let text_origin = point(bounds.left() + align_offset - scroll_x, bounds.top());
        let caret_origin_x = if input.content.is_empty() && input.alignment == TextAlign::Right {
            bounds.right() - metrics::CARET
        } else {
            text_origin.x + caret_x
        };
        let selection = (!input.selected_range.is_empty()).then(|| {
            Bounds::from_corners(
                point(
                    text_origin.x + line.x_for_index(input.selected_range.start),
                    bounds.top(),
                ),
                point(
                    text_origin.x + line.x_for_index(input.selected_range.end),
                    bounds.bottom(),
                ),
            )
        });
        let caret = Bounds::new(
            point(caret_origin_x, bounds.top()),
            size(metrics::CARET, bounds.size.height),
        );
        TextLinePrepaint {
            line,
            text_origin,
            scroll_x,
            selection,
            caret,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let colors = *Theme::of(cx).colors();
        let focus_handle = self.input.read(cx).focus_handle.clone();
        let focused = focus_handle.is_focused(window);
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        window.with_content_mask(
            Some(gpui::ContentMask {
                bounds: bounds.extend(gpui::Edges {
                    left: px(0.),
                    right: metrics::CARET,
                    top: px(0.),
                    bottom: px(0.),
                }),
            }),
            |window| {
                if focused && let Some(selection) = prepaint.selection {
                    window.paint_quad(fill(selection, colors.accent_wash));
                }
                prepaint
                    .line
                    .paint(
                        prepaint.text_origin,
                        window.line_height(),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
                if focused && prepaint.selection.is_none() {
                    window.paint_quad(fill(prepaint.caret, colors.text));
                }
            },
        );
        let line = prepaint.line.clone();
        let text_origin = prepaint.text_origin;
        let scroll_x = prepaint.scroll_x;
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_text_origin = Some(text_origin);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}
