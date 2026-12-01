//! Components. For instances: the main component's name with "Go to main
//! component", a control per component property (see
//! [`super::instance_properties`]), swap (a searchable list of the file's
//! components), the overridden properties with reset (one or all) and
//! detach; nested in a main component, the apply-property icon for
//! instance swap. For main components and component sets: the
//! description and, for variants, their properties.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{Document, Node, NodeId, NodeKind, PropertyTarget};
use misketch_editor::{
    Targets,
    commands::{
        ComponentGoToMain, ComponentSetDescription, InstanceDetach, InstanceResetOverrides,
        InstanceSwap,
    },
};

use super::{
    instance_properties::InstanceProperties, property_binding::PropertyBinding, row, side_popover,
};
use crate::{
    components::{
        Button, ButtonKind, Field, FieldEvent, IconButton, PanelSection,
        field::FieldChange,
        search_list::{SearchItem, SearchList, SearchListEvent},
    },
    icons::Icon,
    inspector::{Edits, Inspection, Section, Selection, Shared, Write},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// Fields that record component properties rather than design overrides:
/// property values have their own reset, and bindings and exposure belong
/// to the main component.
const PROPERTY_FIELDS: [&str; 3] = ["property_values", "property_refs", "exposed"];

/// The component set a component belongs to, if any.
fn set_of(document: &Document, component: NodeId) -> Option<NodeId> {
    let parent = document.parent(component)?;
    (document.node(parent)?.kind == NodeKind::ComponentSet).then_some(parent)
}

/// A node field as people read it: `corner_radii` → "Corner radii".
fn property_name(field: &str) -> SharedString {
    let words = field.replace('_', " ");
    let mut letters = words.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect::<String>())
        .unwrap_or_default()
        .into()
}

/// What the selection is, as this section sees it.
#[derive(Clone, PartialEq)]
enum Subject {
    Nothing,
    Instances {
        main: Option<NodeId>,
        main_name: Option<SharedString>,
        set: Option<NodeId>,
        overrides: Option<Vec<String>>,
    },
    Mains {
        set: Option<NodeId>,
        is_set: bool,
    },
}

/// Instances, main components and component sets.
pub struct ComponentsSection {
    edits: Edits,
    subject: Subject,
    instance_properties: InstanceProperties,
    /// Binds a nested instance's component to an instance swap property.
    swap_property: PropertyBinding<ComponentsSection>,
    /// Main components' own variant properties, shown read-only.
    own_properties: Vec<(String, String)>,
    description: Entity<Field>,
    swap: Option<(Entity<SearchList>, Subscription)>,
    selection: Option<Selection>,
    _description_events: Subscription,
}

impl Section for ComponentsSection {
    fn new(edits: &Edits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let description =
            cx.new(|cx| Field::text("", "", window, cx).placeholder("Description", cx));
        let events = cx.subscribe_in(
            &description,
            window,
            |section: &mut Self, _, event, _, cx| {
                if let FieldEvent::Commit(FieldChange::Text(text)) = event {
                    let write = Write::command(ComponentSetDescription {
                        layers: Targets::selection(),
                        description: text.to_string(),
                    });
                    section.edits.commit(write, cx);
                }
            },
        );
        Self {
            edits: edits.clone(),
            subject: Subject::Nothing,
            instance_properties: InstanceProperties::default(),
            swap_property: PropertyBinding::new(PropertyTarget::MainComponent, edits, |section| {
                &mut section.swap_property
            }),
            own_properties: Vec::new(),
            description,
            swap: None,
            selection: None,
            _description_events: events,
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
        self.subject = if selection.all_kinds(&[NodeKind::Instance]) {
            let main = selection
                .common(|node| node.component)
                .and_then(|main| main.same().copied());
            Subject::Instances {
                main,
                main_name: main
                    .and_then(|main| document.node(main))
                    .map(|node| SharedString::from(node.name.clone())),
                set: main.and_then(|main| set_of(document, main)),
                overrides: selection
                    .common(|node| {
                        Some(
                            node.overrides
                                .iter()
                                .filter(|field| !PROPERTY_FIELDS.contains(&field.as_str()))
                                .cloned()
                                .collect::<Vec<_>>(),
                        )
                    })
                    .and_then(|overrides| overrides.same().cloned()),
            }
        } else if selection.all_kinds(&[NodeKind::Component, NodeKind::ComponentSet]) {
            let first = selection.nodes()[0].id();
            Subject::Mains {
                set: set_of(document, first).filter(|_| selection.nodes().len() == 1),
                is_set: selection.all_kinds(&[NodeKind::ComponentSet]),
            }
        } else {
            Subject::Nothing
        };
        if self.subject == Subject::Nothing {
            self.swap = None;
            return false;
        }
        self.own_properties = match self.subject {
            Subject::Mains { set: Some(_), .. } => document
                .variant_properties(selection.nodes()[0].id())
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        if matches!(self.subject, Subject::Instances { .. }) {
            self.instance_properties
                .show(&self.edits, selection, window, cx);
        }
        self.swap_property.show(selection);
        self.show_description(selection, cx);
        self.selection = Some(selection.clone());
        cx.notify();
        true
    }
}

impl ComponentsSection {
    fn show_description(&mut self, selection: &Selection, cx: &mut Context<Self>) {
        if !matches!(self.subject, Subject::Mains { .. }) {
            return;
        }
        let description = selection.common(|node| Some(node.description.clone()));
        self.description.update(cx, |field, cx| match description {
            Some(Shared::Same(text)) => field.set_text(text, cx),
            _ => field.set_mixed(cx),
        });
    }

    fn open_swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.swap.take().is_some() {
            cx.notify();
            return;
        }
        let Some(selection) = &self.selection else {
            return;
        };
        let document = selection.document();
        let current = match &self.subject {
            Subject::Instances { main, .. } => *main,
            _ => None,
        };
        let mut components: Vec<(Option<SharedString>, &Node)> = document
            .descendants(document.root())
            .filter_map(|id| document.node(id))
            .filter(|node| node.kind == NodeKind::Component)
            .map(|node| {
                let group = set_of(document, node.id())
                    .and_then(|set| document.node(set))
                    .map(|set| SharedString::from(set.name.clone()));
                (group, node)
            })
            .collect();
        components.sort_by(|a, b| (&a.0, &a.1.name).cmp(&(&b.0, &b.1.name)));
        let ids: Vec<NodeId> = components.iter().map(|(_, node)| node.id()).collect();
        let items = components
            .iter()
            .map(|(group, node)| SearchItem {
                group: group.clone(),
                checked: Some(node.id()) == current,
                ..SearchItem::new(node.name.clone())
            })
            .collect();
        let list = cx.new(|cx| SearchList::new("Search components", items, window, cx));
        let edits = self.edits.clone();
        let events = cx.subscribe(&list, move |section, _, event, cx| {
            let SearchListEvent::Chosen(index) = event;
            if let Some(component) = ids.get(*index).copied() {
                let write = Write::command(InstanceSwap {
                    layers: Targets::selection(),
                    component,
                });
                edits.commit(write, cx);
            }
            section.swap = None;
            cx.notify();
        });
        self.swap = Some((list, events));
        cx.notify();
    }

    fn label(text: impl Into<SharedString>, cx: &Context<Self>) -> impl IntoElement {
        div()
            .type_style(TypeStyle::Label)
            .text_color(Theme::of(cx).colors().text_2)
            .child(text.into())
    }

    fn render_instance(
        &self,
        main_name: Option<SharedString>,
        overrides: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let go_edits = self.edits.clone();
        let detach_edits = self.edits.clone();
        let reset_edits = self.edits.clone();
        let popover = self.swap.as_ref().map(|(list, _)| {
            side_popover(
                "swap-instance",
                div()
                    .w(metrics::INSPECTOR_POPOVER_WIDTH)
                    .p(metrics::SPACE_2)
                    .child(list.clone()),
                cx.listener(|section, _, _, cx| {
                    section.swap = None;
                    cx.notify();
                }),
                window,
                cx,
            )
        });
        let main_row = div()
            .relative()
            .flex()
            .items_center()
            .gap(metrics::SPACE_1)
            .child(Icon::Instance.element().text_color(colors.text_2))
            .child(
                div()
                    .id("swap-instance-trigger")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .type_style(TypeStyle::Ui)
                    .text_color(colors.text)
                    .cursor_pointer()
                    .on_click(cx.listener(|section, _, window, cx| section.open_swap(window, cx)))
                    .child(main_name.unwrap_or_else(|| "Mixed".into())),
            )
            .child(
                IconButton::new("swap-instance", Icon::ChevronDown, "Swap instance")
                    .active(self.swap.is_some())
                    .on_click(cx.listener(|section, _, window, cx| section.open_swap(window, cx))),
            )
            .child(
                IconButton::new("go-to-main", Icon::Component, "Go to main component").on_click(
                    move |_, _, cx| {
                        go_edits.commit(Write::command(ComponentGoToMain::default()), cx)
                    },
                ),
            )
            .children(popover);
        let properties = (!self.instance_properties.is_empty())
            .then(|| self.instance_properties.render(&self.edits, cx));
        let overrides = overrides.unwrap_or_default();
        let override_rows = overrides.iter().map(|field| {
            let edits = reset_edits.clone();
            let property = field.clone();
            div()
                .flex()
                .items_center()
                .justify_between()
                .type_style(TypeStyle::Ui)
                .text_color(colors.text)
                .child(property_name(field))
                .child(
                    IconButton::new(
                        SharedString::from(format!("reset-{field}")),
                        Icon::Undo,
                        "Reset override",
                    )
                    .on_click(move |_, _, cx| {
                        let write = Write::command(InstanceResetOverrides {
                            layers: Targets::selection(),
                            property: Some(property.clone()),
                        });
                        edits.commit(write, cx);
                    }),
                )
        });
        let has_overrides = !overrides.is_empty();
        let reset_all = self.edits.clone();
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(main_row)
            .children(properties)
            .when(has_overrides, |this| {
                this.child(Self::label("Overrides", cx))
                    .children(override_rows)
            })
            .child(row([
                Button::new("reset-overrides", "Reset all")
                    .kind(ButtonKind::Default)
                    .disabled(!has_overrides)
                    .on_click(move |_, _, cx| {
                        reset_all.commit(Write::command(InstanceResetOverrides::default()), cx)
                    })
                    .into_any_element(),
                Button::new("detach-instance", "Detach")
                    .kind(ButtonKind::Default)
                    .on_click(move |_, _, cx| {
                        detach_edits.commit(Write::command(InstanceDetach::default()), cx)
                    })
                    .into_any_element(),
            ]))
    }

    fn render_main(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let properties = self.own_properties.iter().map(|(property, value)| {
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Self::label(property.clone(), cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_style(TypeStyle::Ui)
                        .text_color(colors.text)
                        .child(value.clone()),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(metrics::GROUP_GAP)
            .child(row([self.description.clone().into_any_element()]))
            .children(properties)
    }
}

impl Render for ComponentsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.subject.clone() {
            Subject::Instances {
                main_name,
                overrides,
                ..
            } => {
                let mut section = PanelSection::new("Instance");
                if let Some(apply) = self.swap_property.button(cx) {
                    section = section.action(apply);
                }
                section
                    .children(self.swap_property.bound(cx))
                    .child(self.render_instance(main_name, overrides, window, cx))
                    .into_any_element()
            }
            Subject::Mains { is_set, .. } => {
                PanelSection::new(if is_set { "Component set" } else { "Component" })
                    .child(self.render_main(cx))
                    .into_any_element()
            }
            Subject::Nothing => div().into_any_element(),
        }
    }
}
