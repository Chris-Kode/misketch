//! Flow starting point (Prototype mode): with one top-level frame
//! selected, whether a flow starts on it and the flow's name. Adding,
//! renaming and removing run `flow.add`, `flow.rename` and `flow.remove`.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, prelude::*};
use misketch_core::{Document, Node, NodeId, NodeKind, prototype};
use misketch_editor::commands::{FlowAdd, FlowRemove, FlowRename};

use super::row_with;
use crate::{
    components::{Field, FieldEvent, IconButton, PanelSection, field::FieldChange},
    icons::Icon,
    inspector::{Edits, Inspection, Section, Write},
};

/// The page `id` is on.
pub(crate) fn page_of(document: &Document, id: NodeId) -> Option<&Node> {
    document
        .ancestors(id)
        .filter_map(|ancestor| document.node(ancestor))
        .find(|node| node.kind == NodeKind::Page)
}

/// The flow starting on one selected top-level frame.
pub struct FlowStartSection {
    edits: Edits,
    /// The selected top-level frame.
    frame: Option<NodeId>,
    /// The name of the flow starting on it, if one does.
    flow: Option<String>,
    name: Entity<Field>,
    _name_events: Subscription,
}

impl Section for FlowStartSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| Field::text("", "", window, cx).placeholder("Flow name", cx));
        let name_events = cx.subscribe_in(&name, window, |section: &mut Self, _, event, _, cx| {
            if let (FieldEvent::Commit(FieldChange::Text(text)), Some(start)) =
                (event, section.frame)
            {
                let name = text.trim().to_string();
                if !name.is_empty() {
                    section
                        .edits
                        .commit(Write::command(FlowRename { start, name }), cx);
                }
            }
        });
        Self {
            edits: edits.clone(),
            frame: None,
            flow: None,
            name,
            _name_events: name_events,
        }
    }

    fn show(&mut self, inspection: &Inspection, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = &inspection.selection;
        let document = selection.document();
        let frame = match selection.single() {
            Some(node) if prototype::screen_of(document, node.id()) == Some(node.id()) => {
                Some(node.id())
            }
            _ => None,
        };
        let flow = frame.and_then(|frame| {
            page_of(document, frame)?
                .prototype
                .flows
                .iter()
                .find(|flow| flow.start == frame)
                .map(|flow| flow.name.clone())
        });
        if (frame, &flow) != (self.frame, &self.flow) {
            if let Some(name) = &flow {
                let name = SharedString::from(name.clone());
                self.name.update(cx, |field, cx| field.set_text(name, cx));
            }
            self.frame = frame;
            self.flow = flow;
            cx.notify();
        }
        frame.is_some()
    }
}

impl Render for FlowStartSection {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let section = PanelSection::new("Flow starting point");
        let Some(start) = self.frame else {
            return section;
        };
        let edits = self.edits.clone();
        if self.flow.is_none() {
            return section.action(
                IconButton::new("add-flow", Icon::Plus, "Add starting point").on_click(
                    move |_, _, cx| edits.commit(Write::command(FlowAdd { start, name: None }), cx),
                ),
            );
        }
        let remove = IconButton::new("remove-flow", Icon::Minus, "Remove starting point")
            .on_click(move |_, _, cx| edits.commit(Write::command(FlowRemove { start }), cx));
        section.child(row_with([self.name.clone().into_any_element()], remove))
    }
}
