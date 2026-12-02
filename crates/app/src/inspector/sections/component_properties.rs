//! Properties (Design mode, one main component or component set): the
//! properties the component offers its instances. Each is listed with its
//! type icon and name (rename by typing), its default (a checkbox, a text, a component)
//! or, for variant properties, its values (rename by typing), and buttons
//! to move it up and delete it. "+" adds a boolean, text, instance swap or
//! (on sets) variant property. Every change is a `component_property.*`
//! command; a variant stands for its set.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{ComponentProperty, ComponentPropertyKind, Document, NodeId, NodeKind};
use misketch_editor::commands::{
    ComponentPropertyDelete, ComponentPropertyMove, ComponentPropertyRename,
    ComponentPropertyRenameValue, ComponentPropertySet,
};

use super::{labeled, property_binding::unique_name, row_with};
use crate::{
    components::{
        Checkbox, Field, FieldEvent, IconButton, Menu, MenuSlot, PanelSection, Select,
        checkbox::CheckState, field::FieldChange, select::SelectEvent,
    },
    icons::Icon,
    inspector::{Edits, Inspection, Section, Write},
    theme::metrics,
};

/// The default's control.
enum DefaultControl {
    Boolean,
    Text(Entity<Field>),
    /// A component select; the first option keeps each nested instance's
    /// own component.
    Swap(Entity<Select>),
    /// One field per variant value.
    Values(Vec<Entity<Field>>),
}

struct Row {
    property: ComponentProperty,
    name: Entity<Field>,
    default: DefaultControl,
    _events: Vec<Subscription>,
}

/// The component properties of a main component or set.
pub struct ComponentPropertiesSection {
    edits: Edits,
    /// The component or set the definitions belong to.
    component: Option<NodeId>,
    /// Whether variant properties can be added (the component is a set or
    /// a variant).
    in_set: bool,
    rows: Vec<Row>,
    menu: MenuSlot,
}

fn set_property(component: NodeId, property: ComponentProperty) -> Write {
    Write::command(ComponentPropertySet {
        component,
        property,
    })
}

/// The file's components by name, for instance swap defaults.
fn components(document: &Document) -> Vec<(NodeId, String)> {
    let mut components: Vec<(NodeId, String)> = document
        .descendants(document.root())
        .filter_map(|id| document.node(id))
        .filter(|node| node.kind == NodeKind::Component)
        .map(|node| (node.id(), node.name.clone()))
        .collect();
    components.sort_by(|a, b| a.1.cmp(&b.1));
    components
}

impl Section for ComponentPropertiesSection {
    fn new(edits: &Edits, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            component: None,
            in_set: false,
            rows: Vec::new(),
            menu: MenuSlot::default(),
        }
    }

    fn show(
        &mut self,
        inspection: &Inspection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = &inspection.selection;
        let document = selection.document();
        let component = match selection.single() {
            Some(node) if matches!(node.kind, NodeKind::Component | NodeKind::ComponentSet) => {
                node.id()
            }
            _ => {
                self.component = None;
                return false;
            }
        };
        self.in_set = document.node(component).is_some_and(|node| {
            node.kind == NodeKind::ComponentSet
                || selection
                    .parent_of(node)
                    .is_some_and(|parent| parent.kind == NodeKind::ComponentSet)
        });
        let properties = document.component_properties(component);
        let same = self.component == Some(component)
            && properties.len() == self.rows.len()
            && properties
                .iter()
                .zip(&self.rows)
                .all(|(property, row)| *property == row.property);
        if !same {
            self.component = Some(component);
            let swap_choices = components(document);
            self.rows = properties
                .into_iter()
                .map(|property| self.build_row(component, property, &swap_choices, window, cx))
                .collect();
            cx.notify();
        }
        true
    }
}

impl ComponentPropertiesSection {
    fn build_row(
        &self,
        component: NodeId,
        property: ComponentProperty,
        swap_choices: &[(NodeId, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let mut events = Vec::new();
        let icon = match property.kind {
            ComponentPropertyKind::Boolean { .. } => Icon::Visible,
            ComponentPropertyKind::Text { .. } => Icon::Text,
            ComponentPropertyKind::InstanceSwap { .. } => Icon::Instance,
            ComponentPropertyKind::Variant { .. } => Icon::Component,
        };
        let name = cx.new(|cx| Field::text(icon, property.name.clone(), window, cx));
        {
            let (edits, current) = (self.edits.clone(), property.name.clone());
            events.push(cx.subscribe_in(&name, window, move |_, _, event, _, cx| {
                if let FieldEvent::Commit(FieldChange::Text(text)) = event {
                    let new_name = text.trim().to_string();
                    if !new_name.is_empty() && new_name != current {
                        edits.commit(
                            Write::command(ComponentPropertyRename {
                                component,
                                name: current.clone(),
                                new_name,
                            }),
                            cx,
                        );
                    }
                }
            }));
        }
        let default = match &property.kind {
            ComponentPropertyKind::Boolean { .. } => DefaultControl::Boolean,
            ComponentPropertyKind::Text { default } => {
                let field = cx.new(|cx| Field::text("", default.clone(), window, cx));
                let (edits, property) = (self.edits.clone(), property.clone());
                events.push(cx.subscribe_in(&field, window, move |_, _, event, _, cx| {
                    if let FieldEvent::Commit(FieldChange::Text(text)) = event {
                        let property = ComponentProperty {
                            kind: ComponentPropertyKind::Text {
                                default: text.to_string(),
                            },
                            ..property.clone()
                        };
                        edits.commit(set_property(component, property), cx);
                    }
                }));
                DefaultControl::Text(field)
            }
            ComponentPropertyKind::InstanceSwap { default, preferred } => {
                let options: Vec<Option<NodeId>> = std::iter::once(None)
                    .chain(swap_choices.iter().map(|(id, _)| Some(*id)))
                    .collect();
                let names: Vec<SharedString> = std::iter::once(SharedString::from("Own component"))
                    .chain(swap_choices.iter().map(|(_, name)| name.clone().into()))
                    .collect();
                let selected = options.iter().position(|option| option == default);
                let select = cx.new(|cx| Select::new(names, selected, cx));
                let (edits, name, preferred) =
                    (self.edits.clone(), property.name.clone(), preferred.clone());
                events.push(cx.subscribe_in(&select, window, move |_, _, event, _, cx| {
                    let SelectEvent::Changed(index) = *event;
                    if let Some(default) = options.get(index) {
                        let property = ComponentProperty {
                            name: name.clone(),
                            kind: ComponentPropertyKind::InstanceSwap {
                                default: *default,
                                preferred: preferred.clone(),
                            },
                        };
                        edits.commit(set_property(component, property), cx);
                    }
                }));
                DefaultControl::Swap(select)
            }
            ComponentPropertyKind::Variant { values } => DefaultControl::Values(
                values
                    .iter()
                    .map(|value| {
                        let field = cx.new(|cx| Field::text("", value.clone(), window, cx));
                        let (edits, name, value) =
                            (self.edits.clone(), property.name.clone(), value.clone());
                        events.push(cx.subscribe_in(&field, window, move |_, _, event, _, cx| {
                            if let FieldEvent::Commit(FieldChange::Text(text)) = event {
                                let new_value = text.trim().to_string();
                                if !new_value.is_empty() && new_value != value {
                                    edits.commit(
                                        Write::command(ComponentPropertyRenameValue {
                                            component,
                                            name: name.clone(),
                                            value: value.clone(),
                                            new_value,
                                        }),
                                        cx,
                                    );
                                }
                            }
                        }));
                        field
                    })
                    .collect(),
            ),
        };
        Row {
            property,
            name,
            default,
            _events: events,
        }
    }

    fn open_add_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(component) = self.component else {
            return;
        };
        let taken: Vec<String> = self
            .rows
            .iter()
            .map(|row| row.property.name.clone())
            .collect();
        let new = |base: &str, kind: ComponentPropertyKind| ComponentProperty {
            name: unique_name(base, |name| taken.iter().any(|taken| taken == name)),
            kind,
        };
        let mut choices = vec![
            (
                "Boolean",
                new("Show", ComponentPropertyKind::Boolean { default: true }),
            ),
            (
                "Text",
                new(
                    "Text",
                    ComponentPropertyKind::Text {
                        default: "Text".into(),
                    },
                ),
            ),
            (
                "Instance swap",
                new(
                    "Instance",
                    ComponentPropertyKind::InstanceSwap {
                        default: None,
                        preferred: Vec::new(),
                    },
                ),
            ),
        ];
        if self.in_set {
            choices.push((
                "Variant",
                new(
                    "Property",
                    ComponentPropertyKind::Variant {
                        values: vec!["Default".into()],
                    },
                ),
            ));
        }
        let edits = self.edits.clone();
        let menu = Menu::build(window, cx, move |mut menu| {
            for (label, property) in choices {
                let edits = edits.clone();
                menu = menu.item(label, move |_, cx| {
                    edits.commit(set_property(component, property.clone()), cx)
                });
            }
            menu
        });
        self.menu
            .open(menu, None, window, cx, |section: &mut Self| {
                &mut section.menu
            });
    }

    fn render_row(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(component) = self.component else {
            return div();
        };
        let name = row.property.name.clone();
        let (move_edits, delete_edits, move_name) =
            (self.edits.clone(), self.edits.clone(), name.clone());
        let move_up = (index > 0).then(|| {
            IconButton::new(("move-property", index), Icon::ChevronUp, "Move up").on_click(
                move |_, _, cx| {
                    move_edits.commit(
                        Write::command(ComponentPropertyMove {
                            component,
                            name: move_name.clone(),
                            index: index - 1,
                        }),
                        cx,
                    )
                },
            )
        });
        let delete_name = name.clone();
        let delete = IconButton::new(("delete-property", index), Icon::Minus, "Delete property")
            .on_click(move |_, _, cx| {
                delete_edits.commit(
                    Write::command(ComponentPropertyDelete {
                        component,
                        name: delete_name.clone(),
                    }),
                    cx,
                )
            });
        let default = match &row.default {
            DefaultControl::Boolean => {
                let checked = matches!(
                    row.property.kind,
                    ComponentPropertyKind::Boolean { default: true }
                );
                let (edits, name) = (self.edits.clone(), name.clone());
                let checkbox = Checkbox::new(
                    ("property-default", index),
                    if checked {
                        CheckState::Checked
                    } else {
                        CheckState::Unchecked
                    },
                )
                .on_toggle(move |state, _, cx| {
                    let property = ComponentProperty {
                        name: name.clone(),
                        kind: ComponentPropertyKind::Boolean {
                            default: *state == CheckState::Checked,
                        },
                    };
                    edits.commit(set_property(component, property), cx)
                });
                labeled("Default", checkbox, cx)
            }
            DefaultControl::Text(field) => labeled("Default", field.clone(), cx),
            DefaultControl::Swap(select) => labeled("Default", select.clone(), cx),
            DefaultControl::Values(fields) => labeled(
                "Values",
                div()
                    .flex()
                    .flex_col()
                    .gap(metrics::SPACE_1)
                    .children(fields.iter().cloned()),
                cx,
            )
            .items_start(),
        };
        div()
            .flex()
            .flex_col()
            .gap(metrics::SPACE_1)
            .child(row_with([row.name.clone().into_any_element()], delete))
            .child(row_with(
                [default.into_any_element()],
                div().children(move_up),
            ))
    }
}

impl Render for ComponentPropertiesSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let add = div()
            .child(
                IconButton::new("add-component-property", Icon::Plus, "Add property").on_click(
                    cx.listener(|section, _, window, cx| section.open_add_menu(window, cx)),
                ),
            )
            .children(self.menu.render(cx, |section: &mut Self| &mut section.menu));
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_row(index, row, cx).into_any_element())
            .collect();
        let has_rows = !rows.is_empty();
        PanelSection::new("Properties")
            .action(add)
            .when(has_rows, |this| {
                this.child(div().flex().flex_col().gap(metrics::SPACE_3).children(rows))
            })
    }
}
