//! The layer picker (DESIGN.md §8, *Layer picker*): typing `@` in the
//! composer lists the layers of your page, filtered by the letters after it,
//! to put one in the message as a tag.

use std::rc::Rc;

use gpui::{
    Anchor, App, IntoElement, MouseButton, Pixels, Point, SharedString, UniformListScrollHandle,
    Window, div, point, prelude::*, px,
};
use misketch_core::{Document, NodeId};
use misketch_editor::Editor;

use super::super::layers::icon_for;
use crate::{
    components::{TextArea, VirtualList, popover::Popover},
    fuzzy::fuzzy_match,
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

#[derive(Clone)]
struct PickerRow {
    layer: NodeId,
    name: SharedString,
    parent: SharedString,
    icon: Icon,
}

/// The open picker: where its `@` is and the layers that match.
pub(super) struct LayerPicker {
    /// The byte offset of the `@`.
    at: usize,
    /// The caret the matches are for.
    caret: usize,
    rows: Rc<[PickerRow]>,
    highlighted: usize,
    scroll: UniformListScrollHandle,
}

impl LayerPicker {
    /// The picker for what is before the caret of `area`: `None` unless an
    /// `@` at the start or after a space is followed by letters with no
    /// space, and some layer of your page matches them.
    pub(super) fn at_caret(editor: &Editor, area: &TextArea) -> Option<Self> {
        let caret = area.caret();
        let typed = area.text().get(..caret)?;
        let at = typed.rfind('@')?;
        let query = &typed[at + 1..];
        let starts_word = typed[..at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        let in_tag = area.tokens().iter().any(|token| token.range.contains(&at));
        if !starts_word || in_tag || query.contains(char::is_whitespace) {
            return None;
        }
        let page = editor.actor(editor.you())?.page;
        let mut layers = Vec::new();
        collect(editor.document(), page, &mut layers);
        let mut matches: Vec<(i32, PickerRow)> = layers
            .into_iter()
            .filter_map(|row| fuzzy_match(query, &row.name).map(|found| (found.score, row)))
            .collect();
        if !query.is_empty() {
            // Best first; equals keep the layer list's order.
            matches.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        }
        let rows: Rc<[PickerRow]> = matches.into_iter().map(|(_, row)| row).collect();
        (!rows.is_empty()).then(|| Self {
            at,
            caret,
            rows,
            highlighted: 0,
            scroll: UniformListScrollHandle::new(),
        })
    }

    /// Whether the caret is still where the matches were found.
    pub(super) fn is_current(&self, area: &TextArea) -> bool {
        area.caret() == self.caret
    }

    /// The bytes a chosen tag replaces: the `@` and the letters after it.
    pub(super) fn replaces(&self) -> std::ops::Range<usize> {
        self.at..self.caret
    }

    /// Moves the highlight by `step`, wrapping.
    pub(super) fn move_by(&mut self, step: isize) {
        let count = self.rows.len() as isize;
        self.highlighted = (self.highlighted as isize + step).rem_euclid(count) as usize;
        VirtualList::reveal(&self.scroll, self.highlighted);
    }

    /// The highlighted layer.
    pub(super) fn highlighted(&self) -> NodeId {
        self.rows[self.highlighted].layer
    }

    /// The list, floating at the `@` in `area`: above its line, or below
    /// where there is no room above. `choose` takes a pressed layer.
    pub(super) fn render<F: Fn(NodeId, &mut Window, &mut App) + 'static>(
        &self,
        area: &TextArea,
        choose: F,
        cx: &App,
    ) -> Option<impl IntoElement + use<F>> {
        let (origin, line_height) = area.line_position(self.at)?;
        let colors = *Theme::of(cx).colors();
        let shown = self.rows.len().min(metrics::LAYER_PICKER_ROWS);
        let height = metrics::ROW_HEIGHT * shown as f32;
        let above = origin.y - metrics::SPACE_1;
        let (anchor, position): (Anchor, Point<Pixels>) =
            if above - height - metrics::SPACE_2 > px(0.) {
                (Anchor::BottomLeft, point(origin.x, above))
            } else {
                (
                    Anchor::TopLeft,
                    point(origin.x, origin.y + line_height + metrics::SPACE_1),
                )
            };
        let rows = self.rows.clone();
        let highlighted = self.highlighted;
        let choose = Rc::new(choose);
        let list = VirtualList::new(
            "layer-picker-rows",
            rows.len(),
            &self.scroll,
            move |range, _, _| {
                range
                    .map(|index| {
                        let row = rows[index].clone();
                        let choose = choose.clone();
                        let layer = row.layer;
                        div()
                            .id(("layer-picker-row", index))
                            .flex()
                            .items_center()
                            .gap(metrics::SPACE_2)
                            .h(metrics::ROW_HEIGHT)
                            .px(metrics::SPACE_2)
                            .rounded(radius::R2)
                            .cursor_pointer()
                            .when(index == highlighted, |this| this.bg(colors.surface_hover))
                            .hover(|style| style.bg(colors.surface_hover))
                            // Before the press moves focus out of the field.
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                choose(layer, window, cx)
                            })
                            .child(row.icon.element().text_color(colors.text_2))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .type_style(TypeStyle::Ui)
                                    .text_color(colors.text)
                                    .child(row.name),
                            )
                            .child(
                                div()
                                    .max_w(metrics::LAYER_PICKER_WIDTH / 2.)
                                    .truncate()
                                    .type_style(TypeStyle::Ui)
                                    .text_color(colors.text_3)
                                    .child(row.parent),
                            )
                    })
                    .collect()
            },
        );
        Some(
            Popover::new("layer-picker")
                .at(position)
                .anchor(anchor)
                .child(
                    div()
                        .w(metrics::LAYER_PICKER_WIDTH)
                        .p(metrics::SPACE_1)
                        .child(div().h(height).child(list)),
                ),
        )
    }
}

/// The layers under `parent` in the layer list's order, top of the stack
/// first, each before what it holds.
fn collect(document: &Document, parent: NodeId, rows: &mut Vec<PickerRow>) {
    let parent_name: SharedString = document
        .node(parent)
        .map(|node| node.name.clone())
        .unwrap_or_default()
        .into();
    for id in document.children(parent).iter().rev() {
        let Some(node) = document.node(*id) else {
            continue;
        };
        rows.push(PickerRow {
            layer: *id,
            name: if node.name.is_empty() {
                node.kind.label().into()
            } else {
                node.name.clone().into()
            },
            parent: parent_name.clone(),
            icon: icon_for(node),
        });
        collect(document, *id, rows);
    }
}
