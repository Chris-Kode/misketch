//! Text: the text tool (click for an auto-width text, drag for a
//! fixed-width box) and in-place editing of a text layer.
//!
//! While editing, the layer keeps rendering through the normal tiles, so
//! what you see is exactly what exports; only the caret and the selection
//! are drawn as overlays, from the text layout's caret API. Every change is
//! a text command inside a gesture; a burst of typing (ended by a pause or
//! a caret move) is one history entry. An emptied new text layer is deleted when editing ends, as in
//! Figma.
//!
//! Lists behave as in Figma: Enter continues a list and, on an empty item,
//! outdents it or ends the list; typing `- `, `* `, `• `, `1. ` or `1) ` at
//! the start of a paragraph begins one; Tab and shift-Tab nest list items
//! (Tab elsewhere types a tab); Backspace at the start of an item leaves
//! the list one level; ⌘⇧7 and ⌘⇧8 toggle numbered and bulleted lists.
//! ⌘-click on linked text opens the link.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{ClipboardItem, CursorStyle, Keystroke};
use misketch_core::geometry::{Point, Rect};
use misketch_core::text::{Caret, ListKind, Movement, Paragraph, TextData, TextLayout};
use misketch_core::{Document, NodeId, NodeKind, TextAutoResize};
use misketch_editor::commands::{
    LayerDelete, LayerSet, Placement, TextChangeListLevel, TextCreate, TextReplace,
    TextSetAutoResize, TextSetList,
};
use misketch_editor::snap::Segment;
use misketch_editor::{Properties, Targets};

use super::{Pointer, Tool, ToolContext, ToolView};
use crate::canvas::overlay::{Overlay, TextMarks};
use crate::canvas::picking::Picker;

/// Pointer travel, in screen pixels, that turns a press into a drag.
const DRAG_THRESHOLD: f32 = 4.;
/// A pause in typing this long starts a new history entry.
const TYPING_PAUSE: Duration = Duration::from_secs(1);
/// Font size of new text, in pixels (Figma's default).
const NEW_TEXT_SIZE: f64 = 12.;

/// The text tool: click or drag to place a text layer, then type.
#[derive(Default)]
pub struct TextTool {
    press: Option<Pointer>,
    current: Option<Point>,
}

impl Tool for TextTool {
    fn press(&mut self, pointer: &Pointer, _: &mut ToolContext) {
        self.press = Some(*pointer);
        self.current = Some(pointer.page);
    }

    fn moved(&mut self, pointer: &Pointer, _: &mut ToolContext) {
        if self.press.is_some() {
            self.current = Some(pointer.page);
        }
    }

    fn release(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        let Some(press) = self.press.take() else {
            return;
        };
        self.current = None;
        let dragged = (pointer.position - press.position).magnitude() as f32 >= DRAG_THRESHOLD;
        let page = cx.projection().page();
        let parent = Picker::new(cx.document(), page, &[], 0.0).drop_target(press.page, &[]);
        let box_rect = Rect::from_points(press.page, pointer.page);
        let origin = cx.document().page_to_local(parent, box_rect.origin());
        cx.begin_gesture();
        let created = cx.run(TextCreate {
            placement: Placement {
                parent: (parent != page).then_some(parent),
                x: Some(origin.x.round()),
                y: Some(origin.y.round()),
                ..Placement::default()
            },
            characters: String::new(),
            font_size: Some(NEW_TEXT_SIZE),
            ..TextCreate::default()
        });
        let Some(created) = created else {
            cx.cancel_gesture();
            cx.finish();
            return;
        };
        if dragged {
            cx.run(TextSetAutoResize {
                layers: Targets::layers([created.id]),
                auto_resize: TextAutoResize::Height,
            });
            cx.run(LayerSet {
                layers: Targets::layers([created.id]),
                properties: Properties {
                    width: Some(box_rect.width().round().max(1.0)),
                    ..Properties::default()
                },
            });
        }
        cx.end_gesture();
        cx.edit_text(created.id);
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        self.press = None;
        cx.finish();
        true
    }

    fn is_busy(&self) -> bool {
        self.press.is_some()
    }

    fn cursor(&self, _: &ToolView) -> CursorStyle {
        CursorStyle::IBeam
    }

    fn overlay(&self, overlay: &mut Overlay, _: &ToolView) {
        overlay.handles = false;
        if let (Some(press), Some(current)) = (self.press, self.current) {
            overlay.marquee = Some(Rect::from_points(press.page, current));
        }
    }
}

/// Editing one text layer in place: a caret, a selection, typing and the
/// clipboard.
pub struct TextEditing {
    layer: NodeId,
    /// Where the selection started (equal to the caret when nothing is
    /// selected), as a byte offset.
    anchor: usize,
    caret: Caret,
    /// The press that started a mouse selection, by its granularity.
    selecting: Option<Granularity>,
    /// Text being composed by an input method, as byte offsets.
    marked: Option<Range<usize>>,
    /// Whether the gesture holding the current typing burst is open.
    gesture: bool,
    /// When the text last changed, to tell bursts apart.
    last_edit: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq)]
enum Granularity {
    Character,
    Word(usize),
    All,
}

impl TextEditing {
    /// Starts editing `layer` with the caret at the end of its text.
    pub fn new(layer: NodeId, document: &Document) -> Self {
        let end = document
            .node(layer)
            .map_or(0, |node| node.text.characters.len());
        Self {
            layer,
            anchor: 0,
            caret: Caret::new(end),
            selecting: None,
            marked: None,
            gesture: false,
            last_edit: None,
        }
    }

    /// The layer being edited.
    pub fn layer(&self) -> NodeId {
        self.layer
    }

    /// Ends editing: closes the gesture and deletes the layer if it is
    /// empty, as Figma does.
    pub fn end(&mut self, cx: &mut ToolContext) {
        let empty = cx
            .document()
            .node(self.layer)
            .is_some_and(|node| node.text.characters.is_empty());
        if empty {
            self.open_gesture(cx);
            cx.run(LayerDelete {
                layers: Targets::layers([self.layer]),
            });
        }
        if self.gesture {
            cx.end_gesture();
            self.gesture = false;
        }
    }

    /// Replaces the selection with `text`, as typing or pasting does.
    pub fn insert(&mut self, text: &str, cx: &mut ToolContext) {
        let range = self.selection();
        self.replace(range, text, cx);
    }

    /// The input method's view of the text: replaces `range` (byte
    /// offsets; the composition or the selection when `None`) with `text`
    /// and ends any composition.
    pub fn commit_text(&mut self, range: Option<Range<usize>>, text: &str, cx: &mut ToolContext) {
        let range = range
            .or(self.marked.take())
            .unwrap_or_else(|| self.selection());
        self.marked = None;
        self.replace(range, text, cx);
        if text == " " {
            self.start_list_from_marker(cx);
        }
    }

    /// Replaces `range` (as in [`TextEditing::commit_text`]) with `text`
    /// still being composed, selecting `selected` within it (byte offsets
    /// relative to `text`), or placing the caret after it.
    pub fn compose_text(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        cx: &mut ToolContext,
    ) {
        let range = range
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        self.replace(range.clone(), text, cx);
        let start = floor_boundary(&self.characters(cx.document()), range.start);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        if let Some(selected) = selected {
            self.anchor = start + selected.start.min(text.len());
            self.caret = Caret::new(start + selected.end.min(text.len()));
        }
    }

    /// Ends the input method's composition, keeping its text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// The text being composed, as byte offsets.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Whether the caret is before the anchor (the selection was made
    /// backward).
    pub fn is_reversed(&self) -> bool {
        self.caret.offset < self.anchor
    }

    /// Selects `range` (byte offsets).
    pub fn select(&mut self, range: Range<usize>) {
        self.anchor = range.start;
        self.caret = Caret::new(range.end);
    }

    /// The page corners of the box around `range` (byte offsets), for the
    /// input method's candidate window.
    pub fn range_corners(&self, document: &Document, range: Range<usize>) -> Option<[Point; 4]> {
        let layout = self.layout(document)?;
        let rect = layout
            .selection_rects(range.clone())
            .into_iter()
            .reduce(|union, rect| union.union(rect))
            .unwrap_or_else(|| layout.caret_rect(Caret::new(range.start)));
        let to_page = document.world_transform(self.layer);
        Some(
            [
                Point::new(rect.x0, rect.y0),
                Point::new(rect.x1, rect.y0),
                Point::new(rect.x1, rect.y1),
                Point::new(rect.x0, rect.y1),
            ]
            .map(|corner| to_page * corner),
        )
    }

    /// The caret offset under a page point.
    pub fn offset_at(&self, document: &Document, page: Point) -> Option<usize> {
        Some(
            self.layout(document)?
                .hit(self.local_point(document, page))
                .offset,
        )
    }

    /// The selected range, in byte offsets.
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret.offset)..self.anchor.max(self.caret.offset)
    }

    /// The layer's text as it is now.
    pub fn characters(&self, document: &Document) -> String {
        document
            .node(self.layer)
            .map(|node| node.text.characters.clone())
            .unwrap_or_default()
    }

    fn layout(&self, document: &Document) -> Option<std::sync::Arc<TextLayout>> {
        let node = document.node(self.layer)?;
        Some(misketch_core::text::layout(&node.text, node.size))
    }

    /// Opens the gesture typing joins. A pause in typing, or moving the
    /// caret, ends a burst, so each burst is its own history entry.
    fn open_gesture(&mut self, cx: &mut ToolContext) {
        let paused = self
            .last_edit
            .is_some_and(|last| last.elapsed() >= TYPING_PAUSE);
        if self.gesture && paused {
            self.close_burst(cx);
        }
        if !self.gesture {
            cx.begin_gesture();
            self.gesture = true;
        }
        self.last_edit = Some(Instant::now());
    }

    /// Ends the current typing burst's history entry, if one is open.
    fn close_burst(&mut self, cx: &mut ToolContext) {
        if self.gesture {
            cx.end_gesture();
            self.gesture = false;
        }
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut ToolContext) {
        let characters = self.characters(cx.document());
        let start = floor_boundary(&characters, range.start);
        let end = floor_boundary(&characters, range.end).max(start);
        self.open_gesture(cx);
        let replaced = cx.run(TextReplace {
            layer: self.layer,
            start: characters[..start].chars().count(),
            end: characters[..end].chars().count(),
            characters: text.to_string(),
        });
        let caret = match replaced {
            Some(replaced) => {
                let characters = self.characters(cx.document());
                byte_offset(&characters, replaced.end)
            }
            None => start,
        };
        self.caret = Caret::new(caret);
        self.anchor = caret;
    }

    fn text(&self, document: &Document) -> Option<TextData> {
        document.node(self.layer).map(|node| node.text.clone())
    }

    /// The paragraph containing the caret.
    fn caret_paragraph(&self, document: &Document) -> Option<Paragraph> {
        let offset = self.caret.offset;
        self.text(document)?
            .paragraphs()
            .into_iter()
            .find(|paragraph| paragraph.range.start <= offset && offset <= paragraph.range.end)
    }

    /// The character indices (as commands take them) of a byte range.
    fn character_range(&self, document: &Document, range: Range<usize>) -> (usize, usize) {
        let characters = self.characters(document);
        let index = |offset: usize| {
            characters[..floor_boundary(&characters, offset)]
                .chars()
                .count()
        };
        (index(range.start), index(range.end))
    }

    /// Typing a space after a list marker at a paragraph's start turns the
    /// paragraph into a list item (see [`TextData::start_list_from_marker`]),
    /// as `text.replace` removing the marker and `text.set_list`.
    fn start_list_from_marker(&mut self, cx: &mut ToolContext) {
        let Some(mut text) = self.text(cx.document()) else {
            return;
        };
        let caret = self.caret.offset;
        let Some(start) = text.start_list_from_marker(caret) else {
            return;
        };
        let kind = text
            .paragraphs()
            .into_iter()
            .find(|paragraph| paragraph.range.start == start)
            .and_then(|paragraph| paragraph.list)
            .map(|list| list.kind);
        let Some(kind) = kind else {
            return;
        };
        self.replace(start..caret, "", cx);
        let (index, _) = self.character_range(cx.document(), start..start);
        cx.run(TextSetList {
            layers: Targets::layers([self.layer]),
            kind: Some(kind),
            start: Some(index),
            end: Some(index),
        });
    }

    /// Whether the caret, with nothing selected, is at the start of a list
    /// item (where Backspace leaves the list instead of deleting).
    fn at_list_item_start(&self, document: &Document) -> bool {
        self.selection().is_empty()
            && self.caret_paragraph(document).is_some_and(|paragraph| {
                paragraph.list.is_some() && paragraph.range.start == self.caret.offset
            })
    }

    /// Moves the list item at the caret one level out, or out of the list
    /// at level 0. Returns whether the caret was in a list item.
    fn leave_list(&mut self, cx: &mut ToolContext) -> bool {
        let Some(list) = self
            .caret_paragraph(cx.document())
            .and_then(|paragraph| paragraph.list)
        else {
            return false;
        };
        let (index, _) = self.character_range(cx.document(), self.caret.offset..self.caret.offset);
        self.open_gesture(cx);
        if list.level > 0 {
            cx.run(TextChangeListLevel {
                layers: Targets::layers([self.layer]),
                delta: -1,
                start: Some(index),
                end: Some(index),
            });
        } else {
            cx.run(TextSetList {
                layers: Targets::layers([self.layer]),
                kind: None,
                start: Some(index),
                end: Some(index),
            });
        }
        true
    }

    /// Enter: a new paragraph (continuing the list), or on an empty list
    /// item, out of the list one level.
    fn break_paragraph(&mut self, cx: &mut ToolContext) {
        let empty_item = self.selection().is_empty()
            && self
                .caret_paragraph(cx.document())
                .is_some_and(|paragraph| paragraph.range.is_empty() && paragraph.list.is_some());
        if !(empty_item && self.leave_list(cx)) {
            self.insert("\n", cx);
        }
    }

    /// Tab or shift-Tab: nests the list items the selection touches by
    /// `delta`. Returns whether any of them is a list item.
    fn change_list_level(&mut self, delta: i32, cx: &mut ToolContext) -> bool {
        let selection = self.selection();
        let in_list = self.text(cx.document()).is_some_and(|text| {
            text.paragraphs().into_iter().any(|paragraph| {
                paragraph.list.is_some()
                    && paragraph.range.start <= selection.end
                    && selection.start <= paragraph.range.end
            })
        });
        if !in_list {
            return false;
        }
        let (start, end) = self.character_range(cx.document(), selection);
        self.open_gesture(cx);
        cx.run(TextChangeListLevel {
            layers: Targets::layers([self.layer]),
            delta,
            start: Some(start),
            end: Some(end),
        });
        true
    }

    /// ⌘⇧7 / ⌘⇧8: makes the selected paragraphs a `kind` list, or plain
    /// again when the caret's paragraph already is one.
    fn toggle_list(&mut self, kind: ListKind, cx: &mut ToolContext) {
        let already = self
            .caret_paragraph(cx.document())
            .and_then(|paragraph| paragraph.list)
            .is_some_and(|list| list.kind == kind);
        let (start, end) = self.character_range(cx.document(), self.selection());
        self.open_gesture(cx);
        cx.run(TextSetList {
            layers: Targets::layers([self.layer]),
            kind: (!already).then_some(kind),
            start: Some(start),
            end: Some(end),
        });
    }

    fn move_caret(&mut self, movement: Movement, extend: bool, cx: &ToolContext) {
        let Some(layout) = self.layout(cx.document()) else {
            return;
        };
        let selection = self.selection();
        self.caret = if !extend && !selection.is_empty() {
            match movement {
                Movement::PreviousGrapheme => Caret::new(selection.start),
                Movement::NextGrapheme => Caret::new(selection.end),
                _ => layout.move_caret(self.caret, movement),
            }
        } else {
            layout.move_caret(self.caret, movement)
        };
        if !extend {
            self.anchor = self.caret.offset;
        }
    }

    fn local_point(&self, document: &Document, page: Point) -> Point {
        document.page_to_local(self.layer, page)
    }

    fn contains(&self, document: &Document, page: Point) -> bool {
        document.node(self.layer).is_some_and(|node| {
            node.local_bounds()
                .inflate(2.0, 2.0)
                .contains(self.local_point(document, page))
        })
    }

    fn select_at(&mut self, page: Point, cx: &ToolContext) {
        let Some(layout) = self.layout(cx.document()) else {
            return;
        };
        let hit = layout.hit(self.local_point(cx.document(), page));
        match self.selecting {
            Some(Granularity::Character) => self.caret = hit,
            Some(Granularity::Word(anchor)) => {
                let word = layout.word_range(hit.offset);
                let first = layout.word_range(anchor);
                if hit.offset >= anchor {
                    self.anchor = first.start;
                    self.caret = Caret::new(word.end);
                } else {
                    self.anchor = first.end;
                    self.caret = Caret::new(word.start);
                }
            }
            Some(Granularity::All) | None => {}
        }
    }
}

impl Tool for TextEditing {
    fn press(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        self.close_burst(cx);
        if !self.contains(cx.document(), pointer.page) {
            cx.stop_editing();
            return;
        }
        let Some(layout) = self.layout(cx.document()) else {
            return;
        };
        let hit = layout.hit(self.local_point(cx.document(), pointer.page));
        if super::command_held(&pointer.modifiers)
            && let Some(url) = self
                .text(cx.document())
                .and_then(|text| text.link_at(hit.offset).map(str::to_owned))
        {
            cx.app().open_url(&url);
            return;
        }
        match pointer.clicks {
            1 => {
                self.caret = hit;
                if !pointer.modifiers.shift {
                    self.anchor = hit.offset;
                }
                self.selecting = Some(Granularity::Character);
            }
            2 => {
                let word = layout.word_range(hit.offset);
                self.anchor = word.start;
                self.caret = Caret::new(word.end);
                self.selecting = Some(Granularity::Word(hit.offset));
            }
            _ => {
                self.anchor = 0;
                self.caret = Caret::new(self.characters(cx.document()).len());
                self.selecting = Some(Granularity::All);
            }
        }
    }

    fn moved(&mut self, pointer: &Pointer, cx: &mut ToolContext) {
        if self.selecting.is_some() {
            self.select_at(pointer.page, cx);
        }
    }

    fn release(&mut self, _: &Pointer, _: &mut ToolContext) {
        self.selecting = None;
    }

    fn cancel(&mut self, cx: &mut ToolContext) -> bool {
        cx.stop_editing();
        true
    }

    fn is_busy(&self) -> bool {
        self.selecting.is_some()
    }

    fn cursor(&self, view: &ToolView) -> CursorStyle {
        let over_text = view
            .pointer
            .is_some_and(|pointer| self.contains(view.editor.document(), pointer.page));
        if over_text {
            CursorStyle::IBeam
        } else {
            CursorStyle::Arrow
        }
    }

    fn overlay(&self, overlay: &mut Overlay, view: &ToolView) {
        overlay.handles = false;
        overlay.badge = None;
        let document = view.editor.document();
        let Some(layout) = self.layout(document) else {
            return;
        };
        let to_page = document.world_transform(self.layer);
        let corners = |rect: Rect| {
            [
                Point::new(rect.x0, rect.y0),
                Point::new(rect.x1, rect.y0),
                Point::new(rect.x1, rect.y1),
                Point::new(rect.x0, rect.y1),
            ]
            .map(|corner| to_page * corner)
        };
        let selection = self.selection();
        let caret = selection.is_empty().then(|| {
            let rect = layout.caret_rect(self.caret);
            Segment {
                from: to_page * Point::new(rect.x0, rect.y0),
                to: to_page * Point::new(rect.x0, rect.y1),
            }
        });
        let composing = self
            .marked
            .clone()
            .map(|marked| {
                layout
                    .selection_rects(marked)
                    .into_iter()
                    .map(|rect| Segment {
                        from: to_page * Point::new(rect.x0, rect.y1),
                        to: to_page * Point::new(rect.x1, rect.y1),
                    })
                    .collect()
            })
            .unwrap_or_default();
        overlay.text = Some(TextMarks {
            composing,
            selection: layout
                .selection_rects(selection)
                .into_iter()
                .map(corners)
                .collect(),
            caret,
        });
    }

    fn key(&mut self, keystroke: &Keystroke, cx: &mut ToolContext) -> bool {
        let modifiers = keystroke.modifiers;
        let word = if cfg!(target_os = "macos") {
            modifiers.alt
        } else {
            modifiers.control
        };
        let extend = modifiers.shift;
        let movement = match keystroke.key.as_str() {
            "left" if modifiers.platform => Some(Movement::LineStart),
            "right" if modifiers.platform => Some(Movement::LineEnd),
            "up" if modifiers.platform => Some(Movement::TextStart),
            "down" if modifiers.platform => Some(Movement::TextEnd),
            "left" if word => Some(Movement::PreviousWord),
            "right" if word => Some(Movement::NextWord),
            "left" => Some(Movement::PreviousGrapheme),
            "right" => Some(Movement::NextGrapheme),
            "up" => Some(Movement::LineUp),
            "down" => Some(Movement::LineDown),
            "home" => Some(Movement::LineStart),
            "end" => Some(Movement::LineEnd),
            _ => None,
        };
        if let Some(movement) = movement {
            self.close_burst(cx);
            self.move_caret(movement, extend, cx);
            return true;
        }
        let secondary = super::command_held(&modifiers);
        if keystroke.key == "backspace" && self.at_list_item_start(cx.document()) {
            self.leave_list(cx);
            return true;
        }
        match keystroke.key.as_str() {
            "escape" => cx.stop_editing(),
            "backspace" | "delete" => {
                let mut range = self.selection();
                if range.is_empty() {
                    let movement = match (keystroke.key.as_str(), word || secondary) {
                        ("backspace", false) => Movement::PreviousGrapheme,
                        ("backspace", true) => Movement::PreviousWord,
                        (_, false) => Movement::NextGrapheme,
                        (_, true) => Movement::NextWord,
                    };
                    if let Some(layout) = self.layout(cx.document()) {
                        let other = layout.move_caret(self.caret, movement).offset;
                        range = other.min(self.caret.offset)..other.max(self.caret.offset);
                    }
                }
                if !range.is_empty() {
                    self.replace(range, "", cx);
                }
            }
            "enter" if !secondary => self.break_paragraph(cx),
            "tab" => {
                let delta = if modifiers.shift { -1 } else { 1 };
                if !self.change_list_level(delta, cx) && !modifiers.shift {
                    self.insert("\t", cx);
                }
            }
            // ⌘⇧7 / ⌘⇧8; some platforms report the shifted symbol instead.
            "7" if secondary && modifiers.shift => self.toggle_list(ListKind::Numbered, cx),
            "&" if secondary => self.toggle_list(ListKind::Numbered, cx),
            "8" if secondary && modifiers.shift => self.toggle_list(ListKind::Bulleted, cx),
            "*" if secondary => self.toggle_list(ListKind::Bulleted, cx),
            "a" if secondary => {
                self.anchor = 0;
                self.caret = Caret::new(self.characters(cx.document()).len());
            }
            "c" | "x" if secondary => {
                let range = self.selection();
                let characters = self.characters(cx.document());
                if let Some(text) = characters
                    .get(range.clone())
                    .filter(|text| !text.is_empty())
                {
                    cx.app()
                        .write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                    if keystroke.key == "x" {
                        self.replace(range, "", cx);
                    }
                }
            }
            "v" if secondary => {
                if let Some(text) = cx.app().read_from_clipboard().and_then(|item| item.text()) {
                    self.insert(&text, cx);
                }
            }
            // Typed text arrives through the input handler, so input
            // methods can compose it.
            _ => return false,
        }
        true
    }
}

/// The largest char boundary of `text` at or before `offset`.
fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The byte offset of character `index` of `text` (its end if past it).
fn byte_offset(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(offset, _)| offset)
}

/// Whether a layer can be edited as text.
pub fn is_text(document: &Document, layer: NodeId) -> bool {
    document
        .node(layer)
        .is_some_and(|node| node.kind == NodeKind::Text)
}
