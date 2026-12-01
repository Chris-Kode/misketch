//! The variable picker: a searchable list of the file's variables of one
//! type, grouped by collection, opened at the pointer from a bindable
//! field. Choosing one binds it to the selection (`variable.bind`).
//! There is one per inspector; [`crate::inspector::Edits`] opens it and the
//! panel draws it.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Anchor, AnyElement, App, AppContext, Entity, IntoElement, MouseButton, ParentElement, Pixels,
    Point, Styled, Subscription, Window, anchored, deferred, div, point, prelude::*, px,
};
use misketch_core::{BoundProperty, Document, VariableId, VariableValue};
use misketch_editor::{Targets, commands::VariableBind};

use super::{Edits, Write, color};
use crate::{
    components::{
        drag::{CancelGesture, ESCAPE_CONTEXT},
        popover::Popover,
        search_list::{SearchItem, SearchList, SearchListEvent},
    },
    theme::metrics,
};

struct Open {
    at: Point<Pixels>,
    list: Entity<SearchList>,
    _events: Subscription,
}

/// The open picker, if any. Cheap to clone; clones share it.
#[derive(Clone, Default)]
pub struct VariablePicker {
    open: Rc<RefCell<Option<Open>>>,
}

/// The variables `property` can be bound to, with their list items: grouped
/// by collection, colors with a swatch of their first mode's value.
fn choices(
    document: &Document,
    property: BoundProperty,
    bound: Option<VariableId>,
) -> Vec<(VariableId, SearchItem)> {
    let library = document.library();
    let kind = property.kind();
    library
        .collections()
        .into_iter()
        .flat_map(|(collection_id, collection)| {
            let default_mode = collection.default_mode();
            library
                .variables(collection_id)
                .into_iter()
                .filter(move |(_, variable)| variable.kind == kind)
                .map(move |(id, variable)| {
                    let swatch = default_mode
                        .and_then(|mode| variable.values.get(&mode))
                        .and_then(|value| match value {
                            VariableValue::Color(value) => Some(color::to_hsla(*value)),
                            _ => None,
                        });
                    let item = SearchItem {
                        group: Some(collection.name.clone().into()),
                        swatch,
                        checked: Some(id) == bound,
                        ..SearchItem::new(variable.name.clone())
                    };
                    (id, item)
                })
        })
        .collect()
}

impl VariablePicker {
    /// Opens the picker at the pointer for `property` of the selection.
    pub fn open(&self, property: BoundProperty, edits: &Edits, window: &mut Window, cx: &mut App) {
        let editor = edits.session().read(cx).editor();
        let document = editor.document();
        let bound = editor
            .actor(editor.you())
            .and_then(|you| you.selection.first().copied())
            .and_then(|id| document.node(id))
            .and_then(|node| node.bindings.get(&property).copied());
        let choices = choices(document, property, bound);
        let ids: Vec<VariableId> = choices.iter().map(|(id, _)| *id).collect();
        let items = choices.into_iter().map(|(_, item)| item).collect();
        let list = cx.new(|cx| SearchList::new("Search variables", items, window, cx));
        let edits = edits.clone();
        let open = self.open.clone();
        let events = cx.subscribe(&list, move |_, event: &SearchListEvent, cx| {
            let SearchListEvent::Chosen(index) = event;
            if let Some(variable) = ids.get(*index).copied() {
                let write = Write::command(VariableBind {
                    layers: Targets::selection(),
                    property,
                    variable,
                    library: None,
                });
                edits.commit(write, cx);
            }
            open.borrow_mut().take();
            cx.refresh_windows();
        });
        *self.open.borrow_mut() = Some(Open {
            at: window.mouse_position(),
            list,
            _events: events,
        });
        window.refresh();
    }

    /// The open picker, with a backdrop that closes it on a press outside.
    pub fn render(&self, window: &Window) -> Option<AnyElement> {
        let open = self.open.borrow();
        let open = open.as_ref()?;
        let viewport = window.viewport_size();
        let state = self.open.clone();
        let backdrop = div()
            .w(viewport.width)
            .h(viewport.height)
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                state.borrow_mut().take();
                window.refresh();
            });
        Some(
            div()
                .child(deferred(
                    anchored().position(point(px(0.), px(0.))).child(backdrop),
                ))
                .child(
                    Popover::new("variable-picker")
                        .at(open.at)
                        .anchor(Anchor::TopRight)
                        .child({
                            let state = self.open.clone();
                            div()
                                .key_context(ESCAPE_CONTEXT)
                                .on_action(move |_: &CancelGesture, window, _| {
                                    state.borrow_mut().take();
                                    window.refresh();
                                })
                                .w(metrics::INSPECTOR_POPOVER_WIDTH)
                                .p(metrics::SPACE_2)
                                .child(open.list.clone())
                        }),
                )
                .into_any_element(),
        )
    }
}
