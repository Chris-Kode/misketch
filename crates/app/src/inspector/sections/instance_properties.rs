//! The component properties of selected instances, one control per
//! property: a checkbox (boolean), a text field (text), a component select
//! with the preferred components first (instance swap) and a select of
//! values (variant), each with reset while the instance sets its own value.
//! Properties of exposed nested instances follow, under the nested
//! instance's name. Changes run `instance.set_property`; reset runs
//! `instance.reset_property`.

use gpui::{AnyElement, Context, Div, Entity, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{
    ComponentProperty, ComponentPropertyKind, Document, NodeId, NodeKind, PropertyValue,
};
use misketch_editor::{
    Targets,
    commands::{InstanceResetProperty, InstanceSetProperty},
};

use super::labeled;
use crate::{
    components::{
        Checkbox, Field, FieldEvent, IconButton, Select, checkbox::CheckState, field::FieldChange,
        select::SelectEvent,
    },
    icons::Icon,
    inspector::{Edits, Selection, Shared, Write},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// One property as the selected instances have it.
#[derive(Clone, PartialEq)]
struct Entry {
    /// The instances the value is set on: the selected ones, or the
    /// exposed nested instance.
    instances: Vec<NodeId>,
    /// The nested instance's name, for properties of an exposed instance.
    nested: Option<SharedString>,
    property: ComponentProperty,
}

enum Control {
    Boolean,
    Text(Entity<Field>),
    /// A select and the value of each option.
    Choice(Entity<Select>, Vec<PropertyValue>),
}

struct Row {
    entry: Entry,
    control: Control,
    value: Option<Shared<PropertyValue>>,
    /// Whether an instance sets its own value (reset applies).
    overridden: bool,
    _events: Option<Subscription>,
}

fn set_value(instances: &[NodeId], name: &str, value: PropertyValue) -> Write {
    Write::command(InstanceSetProperty {
        layers: Targets::layers(instances.to_vec()),
        name: name.to_string(),
        value,
    })
}

/// The controls of the selected instances' properties.
#[derive(Default)]
pub(crate) struct InstanceProperties {
    rows: Vec<Row>,
}

impl InstanceProperties {
    /// Brings the controls up to date with `selection` (instances):
    /// rebuilt when the properties change, values updated otherwise. With
    /// several instances, only the properties they share by name are
    /// listed, and nested instances' only for one.
    pub fn show<V: 'static>(
        &mut self,
        edits: &Edits,
        selection: &Selection,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let document = selection.document();
        let entries = entries(document, selection);
        let same = entries.len() == self.rows.len()
            && entries
                .iter()
                .zip(&self.rows)
                .all(|(entry, row)| *entry == row.entry);
        if !same {
            self.rows = entries
                .into_iter()
                .map(|entry| build_row(entry, edits, document, window, cx))
                .collect();
        }
        for row in &mut self.rows {
            let values = row.entry.instances.iter().filter_map(|instance| {
                document
                    .instance_properties(*instance)
                    .into_iter()
                    .find(|listed| {
                        listed.instance == *instance
                            && listed.property.name == row.entry.property.name
                    })
                    .map(|listed| listed.value)
            });
            row.value = Shared::of(values);
            row.overridden = row.entry.instances.iter().any(|instance| {
                document
                    .node(*instance)
                    .is_some_and(|node| node.property_values.contains_key(&row.entry.property.name))
            });
            match &row.control {
                Control::Boolean => {}
                Control::Text(field) => {
                    let value = row.value.clone();
                    field.update(cx, |field, cx| match value {
                        Some(Shared::Same(PropertyValue::Text(text))) => field.set_text(text, cx),
                        _ => field.set_mixed(cx),
                    });
                }
                Control::Choice(select, values) => {
                    let index =
                        row.value.as_ref().and_then(Shared::same).and_then(|value| {
                            values.iter().position(|candidate| candidate == value)
                        });
                    select.update(cx, |select, cx| select.set_selected(index, cx));
                }
            }
        }
    }

    /// Whether there are properties to show.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The controls, nested instances' under their names.
    pub fn render<V: 'static>(&self, edits: &Edits, cx: &mut Context<V>) -> Div {
        let colors = *Theme::of(cx).colors();
        let mut list = div().flex().flex_col().gap(metrics::GROUP_GAP);
        let mut heading: Option<&SharedString> = None;
        for (index, row) in self.rows.iter().enumerate() {
            if let Some(nested) = &row.entry.nested
                && heading != Some(nested)
            {
                heading = Some(nested);
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(metrics::SPACE_1)
                        .pt(metrics::SPACE_1)
                        .child(Icon::Instance.element().text_color(colors.text_2))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .type_style(TypeStyle::UiStrong)
                                .text_color(colors.text)
                                .child(nested.clone()),
                        ),
                );
            }
            list = list.child(render_row(index, row, edits, cx));
        }
        list
    }
}

/// The properties of the selection, in the order the inspector lists
/// them.
fn entries(document: &Document, selection: &Selection) -> Vec<Entry> {
    let instances: Vec<NodeId> = selection.ids().collect();
    let Some(first) = instances.first() else {
        return Vec::new();
    };
    let listed = document.instance_properties(*first);
    listed
        .into_iter()
        .filter_map(|listed| {
            let own = listed.instance == *first;
            if own {
                // Every selected instance must offer the property.
                let shared = instances.iter().all(|instance| {
                    document.instance_properties(*instance).iter().any(|other| {
                        other.instance == *instance && other.property == listed.property
                    })
                });
                return shared.then(|| Entry {
                    instances: instances.clone(),
                    nested: None,
                    property: listed.property,
                });
            }
            (instances.len() == 1).then(|| Entry {
                instances: vec![listed.instance],
                nested: document
                    .node(listed.instance)
                    .map(|node| SharedString::from(node.name.clone())),
                property: listed.property,
            })
        })
        .collect()
}

/// The components an instance swap property offers: the preferred ones
/// first, then the rest of the file's components by name. `excluded` (the
/// instances' own components, which cannot contain themselves) is left out.
fn swap_choices(
    document: &Document,
    preferred: &[NodeId],
    excluded: &[NodeId],
) -> Vec<(NodeId, String)> {
    let named = |id: NodeId| document.node(id).map(|node| (id, node.name.clone()));
    let mut others: Vec<(NodeId, String)> = document
        .descendants(document.root())
        .filter_map(|id| document.node(id))
        .filter(|node| {
            node.kind == NodeKind::Component
                && !preferred.contains(&node.id())
                && !excluded.contains(&node.id())
        })
        .map(|node| (node.id(), node.name.clone()))
        .collect();
    others.sort_by(|a, b| a.1.cmp(&b.1));
    preferred
        .iter()
        .filter_map(|id| named(*id))
        .chain(others)
        .collect()
}

fn build_row<V: 'static>(
    entry: Entry,
    edits: &Edits,
    document: &Document,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Row {
    let (instances, name) = (entry.instances.clone(), entry.property.name.clone());
    let edits = edits.clone();
    let excluded: Vec<NodeId> = instances
        .iter()
        .flat_map(|instance| {
            std::iter::once(*instance)
                .chain(document.ancestors(*instance))
                .filter_map(|id| document.node(id)?.component)
                .collect::<Vec<_>>()
        })
        .collect();
    let (control, events) = match &entry.property.kind {
        ComponentPropertyKind::Boolean { .. } => (Control::Boolean, None),
        ComponentPropertyKind::Text { .. } => {
            let field = cx.new(|cx| Field::text("", "", window, cx));
            let events = cx.subscribe_in(&field, window, move |_, _, event, _, cx| {
                if let FieldEvent::Commit(FieldChange::Text(text)) = event {
                    edits.commit(
                        set_value(&instances, &name, PropertyValue::Text(text.to_string())),
                        cx,
                    );
                }
            });
            (Control::Text(field), Some(events))
        }
        kind => {
            let (names, values): (Vec<SharedString>, Vec<PropertyValue>) = match kind {
                ComponentPropertyKind::InstanceSwap { preferred, .. } => {
                    swap_choices(document, preferred, &excluded)
                        .into_iter()
                        .map(|(id, name)| (name.into(), PropertyValue::InstanceSwap(Some(id))))
                        .unzip()
                }
                ComponentPropertyKind::Variant { values } => values
                    .iter()
                    .map(|value| {
                        (
                            SharedString::from(value.clone()),
                            PropertyValue::Variant(value.clone()),
                        )
                    })
                    .unzip(),
                _ => (Vec::new(), Vec::new()),
            };
            let select = cx.new(|cx| Select::new(names, None, cx));
            let choices = values.clone();
            let events = cx.subscribe_in(&select, window, move |_, _, event, _, cx| {
                let SelectEvent::Changed(index) = event;
                if let Some(value) = choices.get(*index) {
                    edits.commit(set_value(&instances, &name, value.clone()), cx);
                }
            });
            (Control::Choice(select, values), Some(events))
        }
    };
    Row {
        entry,
        control,
        value: None,
        overridden: false,
        _events: events,
    }
}

fn render_row<V: 'static>(index: usize, row: &Row, edits: &Edits, cx: &mut Context<V>) -> Div {
    let entry = &row.entry;
    let control: AnyElement = match &row.control {
        Control::Boolean => {
            let state = match &row.value {
                Some(Shared::Same(PropertyValue::Boolean(true))) => CheckState::Checked,
                Some(Shared::Same(_)) | None => CheckState::Unchecked,
                Some(Shared::Mixed) => CheckState::Mixed,
            };
            let (edits, instances, name) = (
                edits.clone(),
                entry.instances.clone(),
                entry.property.name.clone(),
            );
            Checkbox::new(("instance-property-check", index), state)
                .on_toggle(move |state, _, cx| {
                    let on = *state == CheckState::Checked;
                    edits.commit(set_value(&instances, &name, PropertyValue::Boolean(on)), cx);
                })
                .into_any_element()
        }
        Control::Text(field) => field.clone().into_any_element(),
        Control::Choice(select, _) => select.clone().into_any_element(),
    };
    let reset = row.overridden.then(|| {
        let (edits, instances, name) = (
            edits.clone(),
            entry.instances.clone(),
            entry.property.name.clone(),
        );
        IconButton::new(
            ("reset-instance-property", index),
            Icon::Undo,
            "Reset property",
        )
        .on_click(move |_, _, cx| {
            edits.commit(
                Write::command(InstanceResetProperty {
                    layers: Targets::layers(instances.clone()),
                    name: name.clone(),
                }),
                cx,
            )
        })
    });
    div()
        .flex()
        .items_center()
        .gap(metrics::SPACE_2)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(labeled(entry.property.name.clone(), control, cx)),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(metrics::HIT_TARGET)
                .children(reset),
        )
}
