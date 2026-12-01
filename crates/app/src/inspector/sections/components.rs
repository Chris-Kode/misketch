//! Components. For instances: the main component's name with "Go to main
//! component", a select per variant property, swap (a searchable list of
//! the file's components), the overridden properties with reset (one or
//! all) and detach. For main components and component sets: the
//! description and, for variants, their properties.

use gpui::{Context, Entity, IntoElement, SharedString, Subscription, Window, div, prelude::*};
use misketch_core::{Document, Node, NodeId, NodeKind};
use misketch_editor::{
    Targets,
    commands::{
        ComponentGoToMain, ComponentSetDescription, InstanceDetach, InstanceResetOverrides,
        InstanceSetVariant, InstanceSwap,
    },
};

use super::{row, side_popover};
use crate::{
    components::{
        Button, ButtonKind, Field, FieldEvent, IconButton, PanelSection, Select,
        field::FieldChange,
        search_list::{SearchItem, SearchList, SearchListEvent},
        select::SelectEvent,
    },
    icons::Icon,
    inspector::{Edits, Inspection, Section, Selection, Shared, Write},
    theme::{Theme, ThemeStyled, TypeStyle, metrics},
};

/// The variant properties of a component set: each property with the
/// values its variants use, in first-seen order.
fn set_properties(document: &Document, set: NodeId) -> Vec<(String, Vec<String>)> {
    let mut properties: Vec<(String, Vec<String>)> = Vec::new();
    for variant in document.children(set) {
        for (property, value) in document.variant_properties(*variant) {
            match properties.iter_mut().find(|(name, _)| *name == property) {
                Some((_, values)) if !values.contains(&value) => values.push(value),
                Some(_) => {}
                None => properties.push((property, vec![value])),
            }
        }
    }
    properties
}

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

struct VariantSelect {
    property: String,
    values: Vec<String>,
    select: Entity<Select>,
    _events: Subscription,
}

/// Instances, main components and component sets.
pub struct ComponentsSection {
    edits: Edits,
    subject: Subject,
    variants: Vec<VariantSelect>,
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
            cx.new(|cx| Field::text("", "", window, cx).placeholder("Add a description", cx));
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
            variants: Vec::new(),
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
                    .common(|node| Some(node.overrides.iter().cloned().collect::<Vec<_>>()))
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
        self.show_variants(selection, window, cx);
        self.show_description(selection, cx);
        self.selection = Some(selection.clone());
        cx.notify();
        true
    }
}

impl ComponentsSection {
    /// Instances of variants get a select per property of their set,
    /// rebuilt only when the set's properties change.
    fn show_variants(
        &mut self,
        selection: &Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = selection.document();
        self.own_properties.clear();
        let properties = match &self.subject {
            Subject::Instances { set: Some(set), .. } => set_properties(document, *set),
            Subject::Mains { set: Some(_), .. } => {
                let main = selection.nodes()[0].id();
                self.own_properties = document.variant_properties(main).into_iter().collect();
                Vec::new()
            }
            _ => Vec::new(),
        };
        let unchanged = properties.len() == self.variants.len()
            && properties
                .iter()
                .zip(&self.variants)
                .all(|((property, values), select)| {
                    *property == select.property && *values == select.values
                });
        if !unchanged {
            self.variants = properties
                .into_iter()
                .map(|(property, values)| self.variant_select(property, values, window, cx))
                .collect();
        }
        for variant in &self.variants {
            let current = selection.common(|node| {
                let main = node.component?;
                document
                    .variant_properties(main)
                    .get(&variant.property)
                    .cloned()
            });
            let index = current.as_ref().and_then(Shared::same).and_then(|value| {
                variant
                    .values
                    .iter()
                    .position(|candidate| candidate == value)
            });
            variant
                .select
                .update(cx, |select, cx| select.set_selected(index, cx));
        }
    }

    fn variant_select(
        &self,
        property: String,
        values: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> VariantSelect {
        let select = cx.new(|cx| Select::new(values.clone(), None, cx));
        let edits = self.edits.clone();
        let (name, choices) = (property.clone(), values.clone());
        let events = cx.subscribe_in(&select, window, move |_, _, event, _, cx| {
            let SelectEvent::Changed(index) = event;
            if let Some(value) = choices.get(*index) {
                let write = Write::command(InstanceSetVariant {
                    layers: Targets::selection(),
                    property: name.clone(),
                    value: value.clone(),
                });
                edits.commit(write, cx);
            }
        });
        VariantSelect {
            property,
            values,
            select,
            _events: events,
        }
    }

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
        let variants = self.variants.iter().map(|variant| {
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Self::label(variant.property.clone(), cx)),
                )
                .child(div().flex_1().min_w_0().child(variant.select.clone()))
        });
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
            .children(variants)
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
            .child(Self::label("Description", cx))
            .child(self.description.clone())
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
            } => PanelSection::new("Instance")
                .child(self.render_instance(main_name, overrides, window, cx))
                .into_any_element(),
            Subject::Mains { is_set, .. } => {
                PanelSection::new(if is_set { "Component set" } else { "Component" })
                    .child(self.render_main(cx))
                    .into_any_element()
            }
            Subject::Nothing => div().into_any_element(),
        }
    }
}
