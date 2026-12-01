//! The one abstraction that binds "a property of the selection" to a
//! control. A [`Property`] says how to read a value from a layer and what to
//! set to change it; a control ([`NumberControl`], [`TextControl`],
//! [`Choice`], [`Toggle`]) shows the property's common value (or "Mixed")
//! and writes changes through [`Edits`], per layer, as one gesture.
//!
//! Sections declare properties and controls and call `show` on each
//! refresh; controls touch their widgets only when the value or its holder
//! changed, so another actor's edit never resets a field you are typing in
//! unless it changes that very field.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, App, Context, ElementId, Entity, IntoElement, SharedString, Subscription, Window,
    div, prelude::*, relative,
};
use misketch_core::{BoundProperty, Node};
use misketch_editor::{Properties, Targets, commands::VariableUnbind};

use super::{
    Inspection,
    edits::{Edits, Write},
    selection::{Selection, Shared},
};
use crate::{
    actor::{Actor, NameTag},
    components::{
        CheckState, Checkbox, Field, FieldEvent, IconButton, Select, expression::NumberEdit,
        field::FieldChange, segmented::Segmented, select::SelectEvent,
    },
    icons::Icon,
    theme::{metrics, radius},
};

type Read<T> = Rc<dyn Fn(&Node) -> Option<T>>;
type Change<T> = Rc<dyn Fn(&Node, &T) -> Option<Properties>>;
type Route<T> = Rc<dyn Fn(&Node, &T) -> Option<Write>>;
type Varies = Rc<dyn Fn(&Node) -> bool>;

/// A property of the selected layers.
pub struct Property<T> {
    fields: &'static [&'static str],
    read: Read<T>,
    write: Change<T>,
    variable: Option<BoundProperty>,
    route: Option<Route<T>>,
    varies: Option<Varies>,
}

impl<T> Clone for Property<T> {
    fn clone(&self) -> Self {
        Self {
            fields: self.fields,
            read: self.read.clone(),
            write: self.write.clone(),
            variable: self.variable,
            route: self.route.clone(),
            varies: self.varies.clone(),
        }
    }
}

impl<T> Property<T> {
    /// Lets the property be bound to a variable as `property` (its field
    /// offers the variable button and shows a bound variable by name).
    pub fn bindable(mut self, property: BoundProperty) -> Self {
        self.variable = Some(property);
        self
    }

    /// What the property is bound as, if it can be bound.
    pub fn variable(&self) -> Option<BoundProperty> {
        self.variable
    }

    /// The name of the variable every selected layer binds the property to,
    /// if they agree on one.
    fn bound_name(&self, selection: &Selection) -> Option<SharedString> {
        let key = self.variable?;
        let bound = selection.common(|node| Some(node.bindings.get(&key).copied()))?;
        let id = (*bound.same()?)?;
        let variable = selection.document().library().variable(id)?;
        // The last part of a grouped name fits a field; the picker shows
        // the whole path.
        let name = variable.name.rsplit('/').next().unwrap_or(&variable.name);
        Some(name.trim().to_string().into())
    }
}

impl<T: Clone + PartialEq + 'static> Property<T> {
    /// A property stored in the node fields `fields` (as history records
    /// them, for presence). `read` gives a layer's value, or `None` when the
    /// property does not apply to that layer; `write` answers what to set on
    /// a layer to give it a value (`None` for nothing). Values are in the
    /// units the control shows (percent for opacity, degrees for rotation).
    /// A number property whose parts disagree within one layer (four
    /// different corner radii) reads as `f64::NAN`, which shows as Mixed.
    pub fn new(
        fields: &'static [&'static str],
        read: impl Fn(&Node) -> Option<T> + 'static,
        write: impl Fn(&Node, &T) -> Option<Properties> + 'static,
    ) -> Self {
        Self {
            fields,
            read: Rc::new(read),
            write: Rc::new(write),
            variable: None,
            route: None,
            varies: None,
        }
    }

    /// The value across `selection`: `None` when it applies to no layer.
    pub fn value(&self, selection: &Selection) -> Option<Shared<T>> {
        let value = selection.common(|node| (self.read)(node))?;
        let varies = self
            .varies
            .as_ref()
            .is_some_and(|varies| selection.nodes().iter().any(|node| varies(node)));
        Some(if varies { Shared::Mixed } else { value })
    }

    /// Shows the property as Mixed whenever `varies` says a layer's value
    /// differs within the layer (a text whose characters have different
    /// sizes); `read` then gives the value a relative edit starts from.
    pub fn varying(mut self, varies: impl Fn(&Node) -> bool + 'static) -> Self {
        self.varies = Some(Rc::new(varies));
        self
    }

    /// The node fields the property is stored in.
    pub fn fields(&self) -> &'static [&'static str] {
        self.fields
    }

    /// Sends a layer's new value through `route` instead of the layer's
    /// properties whenever it answers a write: styling the range of text
    /// being edited in place rather than the whole layer.
    pub fn routed(mut self, route: impl Fn(&Node, &T) -> Option<Write> + 'static) -> Self {
        self.route = Some(Rc::new(route));
        self
    }

    /// Gives every selected layer that has the property the value `value`.
    pub fn set(&self, value: T) -> Write {
        let read = self.read.clone();
        self.write_each(move |node| read(node).map(|_| value.clone()))
    }

    /// Changes each selected layer's value with `change`, given the layer's
    /// own value (as it was when the gesture began).
    pub fn update(&self, change: impl Fn(&T) -> T + 'static) -> Write {
        let read = self.read.clone();
        self.write_each(move |node| read(node).map(|value| change(&value)))
    }

    /// Gives each layer the value `value_for` answers for it, through the
    /// route where it takes the layer, else through the layer's properties.
    fn write_each(&self, value_for: impl Fn(&Node) -> Option<T> + 'static) -> Write {
        let value_for = Rc::new(value_for);
        let write = self.write.clone();
        let route = self.route.clone();
        let unrouted = {
            let (value_for, route) = (value_for.clone(), route.clone());
            Write::layers(move |node| {
                let value = value_for(node)?;
                if route
                    .as_ref()
                    .is_some_and(|route| route(node, &value).is_some())
                {
                    return None;
                }
                write(node, &value)
            })
        };
        let Some(route) = route else {
            return unrouted;
        };
        Write::steps(move |start, session, cx| {
            for node in start.nodes() {
                if let Some(routed) = value_for(node).and_then(|value| route(node, &value)) {
                    routed.apply(start, session, cx);
                }
            }
            unrouted.apply(start, session, cx);
        })
    }
}

impl Property<f64> {
    /// Applies a typed or scrubbed edit to each layer's own value, so `+10`
    /// moves every layer by 10.
    pub fn edit(&self, edit: NumberEdit) -> Write {
        self.update(move |value| edit.apply(*value))
    }
}

/// What a control last showed, to skip work when nothing changed.
struct Shown<T> {
    value: Option<Shared<T>>,
    holder: Option<Actor>,
}

impl<T> Default for Shown<T> {
    fn default() -> Self {
        Self {
            value: None,
            holder: None,
        }
    }
}

/// A numeric [`Field`] bound to a property: scrubs preview, typing and
/// stepping commit, Esc during a scrub cancels.
pub struct NumberControl {
    field: Entity<Field>,
    property: Property<f64>,
    shown: Shown<f64>,
    _events: Subscription,
}

impl NumberControl {
    /// Binds `field` (made with [`Field::number`]) to `property`.
    pub fn new<V: 'static>(
        field: Entity<Field>,
        property: Property<f64>,
        edits: &Edits,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let edits = edits.clone();
        let target = property.clone();
        let events = cx.subscribe_in(&field, window, move |_, _, event, window, cx| match event {
            FieldEvent::Preview(FieldChange::Number(edit)) => {
                edits.preview(target.edit(*edit), window, cx)
            }
            FieldEvent::Commit(FieldChange::Number(edit)) => edits.commit(target.edit(*edit), cx),
            FieldEvent::Cancel => edits.cancel(cx),
            FieldEvent::BindVariable | FieldEvent::UnbindVariable => {
                on_binding(event, target.variable(), &edits, window, cx)
            }
            FieldEvent::Preview(FieldChange::Text(_))
            | FieldEvent::Commit(FieldChange::Text(_)) => {}
        });
        Self {
            field,
            property,
            shown: Shown::default(),
            _events: events,
        }
    }

    /// Shows the property for `inspection`. Returns whether it applies to
    /// any selected layer.
    pub fn show(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut App) -> bool {
        let value = self.property.value(&inspection.selection);
        if value != self.shown.value {
            self.field.update(cx, |field, cx| match &value {
                Some(Shared::Same(number)) if !number.is_nan() => field.set_number(*number, cx),
                Some(_) => field.set_mixed(cx),
                None => {}
            });
        }
        let applies = value.is_some();
        self.shown.value = value;
        show_holder(
            &self.field,
            &mut self.shown,
            &self.property,
            inspection,
            window,
            cx,
        );
        show_variable(&self.field, &self.property, inspection, cx);
        applies
    }

    /// The field, to place in a layout.
    pub fn field(&self) -> Entity<Field> {
        self.field.clone()
    }

    /// Whether another actor is changing the property right now.
    pub fn is_held(&self) -> bool {
        self.shown.holder.is_some()
    }
}

/// Opens the variable picker for, or unbinds, a bindable property.
fn on_binding(
    event: &FieldEvent,
    property: Option<BoundProperty>,
    edits: &Edits,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(property) = property else { return };
    match event {
        FieldEvent::BindVariable => edits.pick_variable(property, window, cx),
        FieldEvent::UnbindVariable => edits.commit(
            Write::command(VariableUnbind {
                layers: Targets::selection(),
                property,
            }),
            cx,
        ),
        _ => {}
    }
}

/// Shows the bound variable's name in a bindable field.
fn show_variable<T: Clone + PartialEq + 'static>(
    field: &Entity<Field>,
    property: &Property<T>,
    inspection: &Inspection,
    cx: &mut App,
) {
    if property.variable().is_some() {
        let name = property.bound_name(&inspection.selection);
        field.update(cx, |field, cx| field.set_variable(name, cx));
    }
}

/// A text [`Field`] bound to a property (hex colors, names, suffixes).
pub struct TextControl {
    field: Entity<Field>,
    property: Property<SharedString>,
    shown: Shown<SharedString>,
    _events: Subscription,
}

impl TextControl {
    /// Binds `field` (made with [`Field::text`]) to `property`.
    pub fn new<V: 'static>(
        field: Entity<Field>,
        property: Property<SharedString>,
        edits: &Edits,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let edits = edits.clone();
        let target = property.clone();
        let events = cx.subscribe_in(&field, window, move |_, _, event, window, cx| match event {
            FieldEvent::Commit(FieldChange::Text(text)) => {
                edits.commit(target.set(text.clone()), cx)
            }
            FieldEvent::BindVariable | FieldEvent::UnbindVariable => {
                on_binding(event, target.variable(), &edits, window, cx)
            }
            _ => {}
        });
        Self {
            field,
            property,
            shown: Shown::default(),
            _events: events,
        }
    }

    /// Shows the property for `inspection`. Returns whether it applies.
    pub fn show(&mut self, inspection: &Inspection, window: &mut Window, cx: &mut App) -> bool {
        let value = self.property.value(&inspection.selection);
        if value != self.shown.value {
            self.field.update(cx, |field, cx| match &value {
                Some(Shared::Same(text)) => field.set_text(text.clone(), cx),
                Some(Shared::Mixed) => field.set_mixed(cx),
                None => {}
            });
        }
        let applies = value.is_some();
        self.shown.value = value;
        show_holder(
            &self.field,
            &mut self.shown,
            &self.property,
            inspection,
            window,
            cx,
        );
        show_variable(&self.field, &self.property, inspection, cx);
        applies
    }

    /// The field, to place in a layout.
    pub fn field(&self) -> Entity<Field> {
        self.field.clone()
    }

    /// Whether another actor is changing the property right now.
    pub fn is_held(&self) -> bool {
        self.shown.holder.is_some()
    }
}

fn show_holder<T: Clone + PartialEq + 'static, U>(
    field: &Entity<Field>,
    shown: &mut Shown<U>,
    property: &Property<T>,
    inspection: &Inspection,
    window: &mut Window,
    cx: &mut App,
) {
    let holder = inspection.holders.holder(property.fields());
    if holder != shown.holder {
        field.update(cx, |field, cx| {
            field.set_held_by(holder.clone(), window, cx)
        });
        shown.holder = holder;
    }
}

/// One option of a [`Choice`]: its value, its name, and for segmented
/// choices its icon.
#[derive(Clone)]
pub struct Opt<T> {
    value: T,
    name: SharedString,
    icon: Option<Icon>,
}

impl<T> Opt<T> {
    /// An option named `name`.
    pub fn new(value: T, name: impl Into<SharedString>) -> Self {
        Self {
            value,
            name: name.into(),
            icon: None,
        }
    }

    /// An option drawn as `icon`, named in its tooltip.
    pub fn icon(value: T, icon: Icon, name: impl Into<SharedString>) -> Self {
        Self {
            value,
            name: name.into(),
            icon: Some(icon),
        }
    }
}

enum Presentation {
    Select {
        select: Entity<Select>,
        _events: Subscription,
    },
    Segmented,
}

/// A choice among a few values bound to a property, shown as a select menu
/// or as a segmented row of icons or labels.
pub struct Choice<T> {
    /// Shared with the select's subscription, so options can change.
    options: Rc<RefCell<Rc<[Opt<T>]>>>,
    property: Property<T>,
    edits: Edits,
    presentation: Presentation,
    shown: Shown<T>,
}

impl<T: Clone + PartialEq + 'static> Choice<T> {
    /// A select menu of `options` bound to `property`.
    pub fn select<V: 'static>(
        options: Vec<Opt<T>>,
        property: Property<T>,
        edits: &Edits,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let options: Rc<RefCell<Rc<[Opt<T>]>>> = Rc::new(RefCell::new(options.into()));
        let names: Vec<SharedString> = options
            .borrow()
            .iter()
            .map(|option| option.name.clone())
            .collect();
        let select = cx.new(|cx| Select::new(names, None, cx));
        let events = {
            let options = options.clone();
            let property = property.clone();
            let edits = edits.clone();
            cx.subscribe_in(&select, window, move |_, _, event, _, cx| {
                let SelectEvent::Changed(index) = event;
                let value = options
                    .borrow()
                    .get(*index)
                    .map(|option| option.value.clone());
                if let Some(value) = value {
                    edits.commit(property.set(value), cx);
                }
            })
        };
        Self {
            options,
            property,
            edits: edits.clone(),
            presentation: Presentation::Select {
                select,
                _events: events,
            },
            shown: Shown::default(),
        }
    }

    /// A segmented row of `options` bound to `property`.
    pub fn segmented(options: Vec<Opt<T>>, property: Property<T>, edits: &Edits) -> Self {
        Self {
            options: Rc::new(RefCell::new(options.into())),
            property,
            edits: edits.clone(),
            presentation: Presentation::Segmented,
            shown: Shown::default(),
        }
    }

    /// Shows the property for `inspection`. Returns whether it applies.
    pub fn show(&mut self, inspection: &Inspection, cx: &mut App) -> bool {
        let value = self.property.value(&inspection.selection);
        if value != self.shown.value
            && let Presentation::Select { select, .. } = &self.presentation
        {
            let index = self.index_of(value.as_ref());
            select.update(cx, |select, cx| select.set_selected(index, cx));
        }
        let applies = value.is_some();
        self.shown.value = value;
        self.shown.holder = inspection.holders.holder(self.property.fields());
        applies
    }

    /// The value shown, if the selection agrees on one.
    pub fn value(&self) -> Option<&T> {
        self.shown.value.as_ref()?.same()
    }

    /// Replaces the options, for choices among things in the file (the
    /// frames a prototype can lead to).
    pub fn set_options(&mut self, options: Vec<Opt<T>>, cx: &mut App) {
        let names: Vec<SharedString> = options.iter().map(|option| option.name.clone()).collect();
        *self.options.borrow_mut() = options.into();
        if let Presentation::Select { select, .. } = &self.presentation {
            let index = self.index_of(self.shown.value.as_ref());
            select.update(cx, |select, cx| {
                select.set_options(names, cx);
                select.set_selected(index, cx);
            });
        }
    }

    fn index_of(&self, value: Option<&Shared<T>>) -> Option<usize> {
        let value = value?.same()?;
        self.options
            .borrow()
            .iter()
            .position(|option| option.value == *value)
    }

    /// The control, to place in a layout. Read-only, outlined and tagged
    /// while another actor holds the property.
    pub fn element(&self, id: impl Into<ElementId>) -> AnyElement {
        held(self.control(id), self.shown.holder.as_ref())
    }

    fn control(&self, id: impl Into<ElementId>) -> AnyElement {
        match &self.presentation {
            Presentation::Select { select, .. } => select.clone().into_any_element(),
            Presentation::Segmented => {
                let held = self.shown.holder.is_some();
                let mut row = Segmented::new(id).selected(self.index_of(self.shown.value.as_ref()));
                let options = self.options.borrow().clone();
                for option in options.iter() {
                    row = match option.icon {
                        Some(icon) => row.icon(icon, option.name.clone()),
                        None => row.label(option.name.clone()),
                    };
                }
                if held {
                    return row.disabled(true).into_any_element();
                }
                let property = self.property.clone();
                let edits = self.edits.clone();
                row.on_change(move |index, _, cx| {
                    if let Some(option) = options.get(*index) {
                        edits.commit(property.set(option.value.clone()), cx);
                    }
                })
                .into_any_element()
            }
        }
    }
}

enum ToggleLook {
    Checkbox(SharedString),
    Pressed {
        icon: Icon,
        name: SharedString,
    },
    Swapping {
        on: Icon,
        off: Icon,
        name: SharedString,
    },
}

/// A yes/no property shown as a checkbox with a label or as an icon button.
pub struct Toggle {
    property: Property<bool>,
    edits: Edits,
    look: ToggleLook,
    shown: Shown<bool>,
}

impl Toggle {
    /// A labelled checkbox bound to `property`.
    pub fn checkbox(
        label: impl Into<SharedString>,
        property: Property<bool>,
        edits: &Edits,
    ) -> Self {
        Self::with_look(ToggleLook::Checkbox(label.into()), property, edits)
    }

    /// An icon button bound to `property`, drawn pressed while true (an
    /// option that is on, such as space between).
    pub fn pressed(
        icon: Icon,
        name: impl Into<SharedString>,
        property: Property<bool>,
        edits: &Edits,
    ) -> Self {
        let name = name.into();
        Self::with_look(ToggleLook::Pressed { icon, name }, property, edits)
    }

    /// An icon button bound to `property` whose icon tells the state: `on`
    /// while true, `off` otherwise (show/hide).
    pub fn swapping(
        on: Icon,
        off: Icon,
        name: impl Into<SharedString>,
        property: Property<bool>,
        edits: &Edits,
    ) -> Self {
        let name = name.into();
        Self::with_look(ToggleLook::Swapping { on, off, name }, property, edits)
    }

    fn with_look(look: ToggleLook, property: Property<bool>, edits: &Edits) -> Self {
        Self {
            property,
            edits: edits.clone(),
            look,
            shown: Shown::default(),
        }
    }

    /// Shows the property for `inspection`. Returns whether it applies.
    pub fn show(&mut self, inspection: &Inspection) -> bool {
        self.shown.value = self.property.value(&inspection.selection);
        self.shown.holder = inspection.holders.holder(self.property.fields());
        self.shown.value.is_some()
    }

    /// Whether the property is true on every layer.
    pub fn is_on(&self) -> bool {
        matches!(self.shown.value, Some(Shared::Same(true)))
    }

    /// The control, to place in a layout. Read-only, outlined and tagged
    /// while another actor holds the property.
    pub fn element(&self, id: impl Into<ElementId>) -> AnyElement {
        held(self.control(id), self.shown.holder.as_ref())
    }

    fn control(&self, id: impl Into<ElementId>) -> AnyElement {
        let target = !self.is_on();
        let held = self.shown.holder.is_some();
        let property = self.property.clone();
        let edits = self.edits.clone();
        match &self.look {
            ToggleLook::Checkbox(label) => {
                let state = match self.shown.value {
                    Some(Shared::Same(true)) => CheckState::Checked,
                    Some(Shared::Same(false)) | None => CheckState::Unchecked,
                    Some(Shared::Mixed) => CheckState::Mixed,
                };
                Checkbox::new(id, state)
                    .label(label.clone())
                    .disabled(held)
                    .on_toggle(move |state, _, cx| {
                        edits.commit(property.set(*state == CheckState::Checked), cx)
                    })
                    .into_any_element()
            }
            ToggleLook::Pressed { icon, name } => IconButton::new(id, *icon, name.clone())
                .active(self.is_on())
                .disabled(held)
                .on_click(move |_, _, cx| edits.commit(property.set(target), cx))
                .into_any_element(),
            ToggleLook::Swapping { on, off, name } => {
                IconButton::new(id, if self.is_on() { *on } else { *off }, name.clone())
                    .disabled(held)
                    .on_click(move |_, _, cx| edits.commit(property.set(target), cx))
                    .into_any_element()
            }
        }
    }
}

/// `control` as another actor holds it (DESIGN.md §7.4): a 1px outline in
/// their color, their tag above (clipped to the control's width so it never
/// covers a neighbour), and nothing under it reachable.
fn held(control: AnyElement, holder: Option<&Actor>) -> AnyElement {
    let Some(actor) = holder else {
        return control;
    };
    div()
        .relative()
        .rounded(radius::R2)
        .border_1()
        .border_color(actor.fill())
        .child(control)
        .child(
            div()
                .absolute()
                .left(-metrics::HAIRLINE)
                .right(-metrics::HAIRLINE)
                .bottom(relative(1.))
                .flex()
                .overflow_hidden()
                .child(NameTag::new(actor)),
        )
        .child(div().id("held-cover").absolute().size_full().occlude())
        .into_any_element()
}
