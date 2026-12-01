//! Binding a layer inside a main component to one of the component's
//! properties, as Figma's "apply property" icon: its visibility to a
//! boolean property, a text layer's characters to a text property, a
//! nested instance's component to an instance swap property. The icon
//! opens a menu of the component's properties of that type and "Create
//! property", which creates one from the layer's current value and binds
//! it in one step. A bound layer shows the property's name in the token
//! treatment, with unbind beside it.

use gpui::{AnyElement, Context, Div, SharedString, Window, div, prelude::*};
use misketch_core::{
    ComponentProperty, ComponentPropertyKind, Document, Node, NodeId, NodeKind, PropertyTarget,
};
use misketch_editor::{
    Targets,
    commands::{ComponentPropertyBind, ComponentPropertySet},
};

use crate::{
    components::{IconButton, Menu, MenuSlot},
    icons::Icon,
    inspector::{Edits, Selection, Shared, Write},
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// What a binding control knows about the selection.
struct Bindable {
    /// The main component the selected layers are in.
    component: NodeId,
    layers: Vec<NodeId>,
    /// The property the layers are bound to (`None` inside: not bound).
    bound: Shared<Option<String>>,
    /// The component's properties that fit the target.
    candidates: Vec<String>,
    /// What "Create property" adds.
    new_property: ComponentProperty,
}

/// The apply-property affordance of one target, owned by the section `V`,
/// which reaches it with `owner`.
pub(crate) struct PropertyBinding<V: 'static> {
    target: PropertyTarget,
    edits: Edits,
    owner: fn(&mut V) -> &mut PropertyBinding<V>,
    menu: MenuSlot,
    bindable: Option<Bindable>,
}

impl<V: 'static> PropertyBinding<V> {
    /// The affordance for `target`.
    pub fn new(
        target: PropertyTarget,
        edits: &Edits,
        owner: fn(&mut V) -> &mut PropertyBinding<V>,
    ) -> Self {
        Self {
            target,
            edits: edits.clone(),
            owner,
            menu: MenuSlot::default(),
            bindable: None,
        }
    }

    /// Brings the affordance up to date with `selection`: it applies when
    /// every selected layer fits the target and sits directly in the same
    /// main component (not inside an instance in it).
    pub fn show(&mut self, selection: &Selection) {
        self.bindable = self.bindable_in(selection);
    }

    fn bindable_in(&self, selection: &Selection) -> Option<Bindable> {
        let document = selection.document();
        let first = selection.nodes().first()?;
        let component = owning_component(document, first)?;
        let fits = selection
            .all(|node| self.fits(node) && owning_component(document, node) == Some(component));
        if !fits {
            return None;
        }
        let properties = document.component_properties(component);
        let candidates: Vec<String> = properties
            .iter()
            .filter(|property| self.accepts(&property.kind))
            .map(|property| property.name.clone())
            .collect();
        let bound = selection.common(|node| Some(node.property_refs.get(&self.target).cloned()))?;
        let taken = |name: &str| properties.iter().any(|property| property.name == name);
        Some(Bindable {
            component,
            layers: selection.ids().collect(),
            bound,
            candidates,
            new_property: ComponentProperty {
                name: unique_name(&self.base_name(first), taken),
                kind: self.default_kind(first),
            },
        })
    }

    fn fits(&self, node: &Node) -> bool {
        match self.target {
            PropertyTarget::Visible => true,
            PropertyTarget::Characters => node.kind == NodeKind::Text,
            PropertyTarget::MainComponent => node.kind == NodeKind::Instance,
        }
    }

    fn accepts(&self, kind: &ComponentPropertyKind) -> bool {
        matches!(
            (self.target, kind),
            (
                PropertyTarget::Visible,
                ComponentPropertyKind::Boolean { .. }
            ) | (
                PropertyTarget::Characters,
                ComponentPropertyKind::Text { .. }
            ) | (
                PropertyTarget::MainComponent,
                ComponentPropertyKind::InstanceSwap { .. }
            )
        )
    }

    fn base_name(&self, layer: &Node) -> String {
        match self.target {
            PropertyTarget::Visible => format!("Show {}", layer.name),
            PropertyTarget::Characters | PropertyTarget::MainComponent => layer.name.clone(),
        }
    }

    /// The new property's type, defaulting to the layer's current value.
    fn default_kind(&self, layer: &Node) -> ComponentPropertyKind {
        match self.target {
            PropertyTarget::Visible => ComponentPropertyKind::Boolean {
                default: layer.visible,
            },
            PropertyTarget::Characters => ComponentPropertyKind::Text {
                default: layer.text.characters.clone(),
            },
            PropertyTarget::MainComponent => ComponentPropertyKind::InstanceSwap {
                default: layer.component,
                preferred: Vec::new(),
            },
        }
    }

    /// The property every selected layer is bound to, if they agree.
    fn bound_name(&self) -> Option<&String> {
        self.bindable.as_ref()?.bound.same()?.as_ref()
    }

    fn bind(&self, property: Option<String>) -> Option<Write> {
        let bindable = self.bindable.as_ref()?;
        Some(Write::command(ComponentPropertyBind {
            layers: Targets::layers(bindable.layers.clone()),
            target: self.target,
            property,
        }))
    }

    fn create_and_bind(&self) -> Option<Write> {
        let bindable = self.bindable.as_ref()?;
        let (component, property, target) = (
            bindable.component,
            bindable.new_property.clone(),
            self.target,
        );
        let layers = bindable.layers.clone();
        Some(Write::steps(move |_, session, cx| {
            let name = property.name.clone();
            let created = session.run(
                ComponentPropertySet {
                    component,
                    property: property.clone(),
                },
                cx,
            );
            if created.is_ok() {
                let _ = session.run(
                    ComponentPropertyBind {
                        layers: Targets::layers(layers.clone()),
                        target,
                        property: Some(name),
                    },
                    cx,
                );
            }
        }))
    }

    fn open_menu(&mut self, window: &mut Window, cx: &mut Context<V>) {
        let Some(bindable) = &self.bindable else {
            return;
        };
        let bound = bindable.bound.same().cloned().flatten();
        let choices: Vec<(String, Option<Write>)> = bindable
            .candidates
            .iter()
            .map(|name| (name.clone(), self.bind(Some(name.clone()))))
            .collect();
        let create = self.create_and_bind();
        let edits = self.edits.clone();
        let menu = Menu::build(window, cx, move |mut menu| {
            for (name, write) in choices {
                let checked = bound.as_ref() == Some(&name);
                let (edits, write) = (edits.clone(), write.clone());
                menu = menu
                    .item(name, move |_, cx| {
                        if let Some(write) = &write {
                            edits.commit(write.clone(), cx);
                        }
                    })
                    .checked(checked);
            }
            if let Some(create) = create {
                menu = menu.separator().item("Create property", move |_, cx| {
                    edits.commit(create.clone(), cx)
                });
            }
            menu
        });
        let owner = self.owner;
        self.menu.open(menu, None, window, cx, move |view: &mut V| {
            &mut owner(view).menu
        });
    }

    /// The apply-property icon with its menu, while the layers can be
    /// bound. Place it in the title row of the section.
    pub fn button(&self, cx: &mut Context<V>) -> Option<AnyElement> {
        self.bindable.as_ref()?;
        let owner = self.owner;
        let tooltip = match self.target {
            PropertyTarget::Visible => "Apply boolean property",
            PropertyTarget::Characters => "Apply text property",
            PropertyTarget::MainComponent => "Apply instance swap property",
        };
        let id = SharedString::from(format!("apply-property-{:?}", self.target));
        Some(
            div()
                .child(
                    IconButton::new(id, Icon::Component, tooltip)
                        .active(self.bound_name().is_some())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            owner(view).open_menu(window, cx)
                        })),
                )
                .children(
                    self.menu
                        .render(cx, move |view: &mut V| &mut owner(view).menu),
                )
                .into_any_element(),
        )
    }

    /// The bound property's name in the token treatment, with unbind,
    /// while the layers are bound to one. Place it first in the section.
    pub fn bound(&self, cx: &mut Context<V>) -> Option<Div> {
        let bindable = self.bindable.as_ref()?;
        let name = match &bindable.bound {
            Shared::Same(Some(name)) => SharedString::from(name.clone()),
            Shared::Same(None) => return None,
            Shared::Mixed => "Mixed".into(),
        };
        let colors = *Theme::of(cx).colors();
        let (edits, unbind) = (self.edits.clone(), self.bind(None));
        let id = SharedString::from(format!("unbind-property-{:?}", self.target));
        Some(
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_1)
                .h(metrics::CONTROL_HEIGHT)
                .child(Icon::Component.element().text_color(colors.text_2))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .px(metrics::SPACE_1)
                        .rounded(radius::R1)
                        .bg(colors.surface_active)
                        .type_style(TypeStyle::Label)
                        .text_color(colors.text)
                        .child(name),
                )
                .child(div().flex_1())
                .child(
                    IconButton::new(id, Icon::Unlink, "Detach property").on_click(
                        move |_, _, cx| {
                            if let Some(unbind) = &unbind {
                                edits.commit(unbind.clone(), cx);
                            }
                        },
                    ),
                ),
        )
    }
}

/// The main component whose properties can control `node`: its nearest
/// component or instance ancestor, when that is a component.
fn owning_component(document: &Document, node: &Node) -> Option<NodeId> {
    let owner = document.ancestors(node.id()).find(|ancestor| {
        document
            .node(*ancestor)
            .is_some_and(|node| matches!(node.kind, NodeKind::Component | NodeKind::Instance))
    })?;
    document
        .node(owner)
        .is_some_and(|node| node.kind == NodeKind::Component)
        .then_some(owner)
}

/// `base`, or `base 2`, `base 3`… when that name is taken.
pub(crate) fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = base.trim();
    let base = if base.is_empty() { "Property" } else { base };
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken(name))
        .expect("an unused name exists")
}
