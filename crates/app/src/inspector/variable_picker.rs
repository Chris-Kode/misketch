//! The variable picker: a searchable list of the variables of one type,
//! the file's grouped by collection and then each linked library's under
//! its name, opened at the pointer from a bindable field. Choosing one
//! binds it to the selection (`variable.bind`, which copies a library's
//! variable into the file in the same history entry).
//! There is one per inspector; [`crate::inspector::Edits`] opens it and the
//! panel draws it.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Anchor, AnyElement, App, AppContext, Entity, IntoElement, MouseButton, ParentElement, Pixels,
    Point, SharedString, Styled, Subscription, Window, anchored, deferred, div, point, prelude::*,
    px,
};
use misketch_core::{
    BoundProperty, Document, LibraryAsset, LinkedLibraryId, VariableId, VariableValue,
};
use misketch_editor::{Targets, commands::VariableBind};

use super::{Edits, LinkedAssets, Write, color};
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

/// A variable's list item: in `group`, colors with a swatch of their
/// collection's default mode.
fn variable_item(
    library: &misketch_core::Library,
    variable: &misketch_core::Variable,
    group: SharedString,
    checked: bool,
) -> SearchItem {
    let swatch = library
        .collection(variable.collection)
        .and_then(|collection| collection.default_mode())
        .and_then(|mode| variable.values.get(&mode))
        .and_then(|value| match value {
            VariableValue::Color(value) => Some(color::to_hsla(*value)),
            _ => None,
        });
    SearchItem {
        group: Some(group),
        swatch,
        checked,
        ..SearchItem::new(variable.name.clone())
    }
}

/// The variables `property` can be bound to, with their list items: the
/// file's grouped by collection, then each linked library's under its name.
fn choices(
    document: &Document,
    libraries: &[LinkedAssets],
    property: BoundProperty,
    bound: Option<VariableId>,
) -> Vec<((Option<LinkedLibraryId>, VariableId), SearchItem)> {
    let library = document.library();
    let kind = property.kind();
    let local = library
        .collections()
        .into_iter()
        .flat_map(|(collection_id, collection)| {
            library
                .variables(collection_id)
                .into_iter()
                .filter(move |(_, variable)| variable.kind == kind)
                .map(move |(id, variable)| {
                    let item = variable_item(
                        library,
                        variable,
                        collection.name.clone().into(),
                        Some(id) == bound,
                    );
                    ((None, id), item)
                })
        });
    let linked = libraries.iter().flat_map(|linked| {
        let library = linked.snapshot.document().library();
        linked
            .snapshot
            .assets()
            .into_iter()
            .filter_map(|asset| match asset.asset {
                LibraryAsset::Variable(id) => Some(id),
                _ => None,
            })
            .filter_map(|id| {
                let variable = library
                    .variable(id)
                    .filter(|variable| variable.kind == kind)?;
                let item = variable_item(library, variable, linked.name.clone(), false);
                Some(((Some(linked.id), id), item))
            })
            .collect::<Vec<_>>()
    });
    local.chain(linked).collect()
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
        let libraries = edits.libraries(cx);
        let choices = choices(document, &libraries, property, bound);
        let ids: Vec<(Option<LinkedLibraryId>, VariableId)> =
            choices.iter().map(|(id, _)| *id).collect();
        let items = choices.into_iter().map(|(_, item)| item).collect();
        let list = cx.new(|cx| SearchList::new("Search variables", items, window, cx));
        let edits = edits.clone();
        let open = self.open.clone();
        let events = cx.subscribe(&list, move |_, event: &SearchListEvent, cx| {
            let SearchListEvent::Chosen(index) = event;
            if let Some((library, variable)) = ids.get(*index).copied() {
                // A library's variable is copied into the file in the same
                // history entry, then binds as a local one.
                let write = Write::command(VariableBind {
                    layers: Targets::selection(),
                    property,
                    variable,
                    library,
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
