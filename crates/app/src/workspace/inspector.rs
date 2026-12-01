//! The Inspector panel: the current selection's properties as sections of
//! fields, plus the alignment row. Fields are kept across updates (matched by
//! property), so focus and in-progress typing survive another actor's edits.

use std::collections::HashMap;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, SharedString,
    Subscription, Window, div, prelude::*,
};

use crate::{
    components::{Field, FieldEvent, IconButton, PanelSection, ScrollArea, field::FieldLabel},
    icons::Icon,
    seams::{InspectorField, InspectorSection, InspectorValue},
    session::Session,
    theme::metrics,
};

const ALIGNMENT: [(Icon, &str, &str, &str); 8] = [
    (Icon::AlignLeft, "Align left", "align.left", "alt-a"),
    (
        Icon::AlignCenterHorizontal,
        "Align horizontal centers",
        "align.center_horizontal",
        "alt-h",
    ),
    (Icon::AlignRight, "Align right", "align.right", "alt-d"),
    (Icon::AlignTop, "Align top", "align.top", "alt-w"),
    (
        Icon::AlignCenterVertical,
        "Align vertical centers",
        "align.center_vertical",
        "alt-v",
    ),
    (Icon::AlignBottom, "Align bottom", "align.bottom", "alt-s"),
    (
        Icon::DistributeHorizontal,
        "Distribute horizontal spacing",
        "distribute.horizontal",
        "alt-shift-h",
    ),
    (
        Icon::DistributeVertical,
        "Distribute vertical spacing",
        "distribute.vertical",
        "alt-shift-v",
    ),
];

/// What the inspector asks its owner to do.
#[derive(Clone, Debug, PartialEq)]
pub enum InspectorEvent {
    /// A field previewed or committed a change to `property`.
    Field {
        /// The property, as a command argument (`x`, `fill.0.color`).
        property: SharedString,
        /// The field's event.
        event: FieldEvent,
    },
    /// A button asked to run this command id.
    Command(SharedString),
}

/// The inspector. Feed it with [`InspectorPanel::set_sections`].
pub struct InspectorPanel {
    _session: Entity<Session>,
    focus_handle: FocusHandle,
    sections: Vec<InspectorSection>,
    fields: HashMap<SharedString, (Entity<Field>, Subscription)>,
}

impl EventEmitter<InspectorEvent> for InspectorPanel {}

impl Focusable for InspectorPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InspectorPanel {
    /// An empty inspector.
    pub fn new(session: Entity<Session>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            _session: session,
            focus_handle: cx.focus_handle(),
            sections: Vec::new(),
            fields: HashMap::new(),
        }
    }

    /// Shows `sections`, updating fields that already exist.
    pub fn set_sections(
        &mut self,
        sections: Vec<InspectorSection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut wanted: Vec<InspectorField> = Vec::new();
        for section in &sections {
            wanted.extend(section.rows.iter().flatten().cloned());
            for (index, paint) in section.paints.iter().enumerate() {
                wanted.push(InspectorField {
                    property: paint_property(&section.title, index, "color"),
                    label: FieldLabel::Swatch(paint.color),
                    value: InspectorValue::Text(paint.hex.clone()),
                    unit: None,
                    held_by: None,
                });
                wanted.push(InspectorField {
                    property: paint_property(&section.title, index, "opacity"),
                    label: "%".into(),
                    value: InspectorValue::Number(paint.opacity),
                    unit: Some("%".into()),
                    held_by: None,
                });
            }
        }
        self.fields
            .retain(|property, _| wanted.iter().any(|field| field.property == *property));
        for spec in wanted {
            match self.fields.get(&spec.property) {
                Some((field, _)) => field.update(cx, |field, cx| show(field, &spec, window, cx)),
                None => {
                    let field = create_field(&spec, window, cx);
                    let property = spec.property.clone();
                    let subscription = cx.subscribe(&field, move |_, _, event: &FieldEvent, cx| {
                        cx.emit(InspectorEvent::Field {
                            property: property.clone(),
                            event: event.clone(),
                        })
                    });
                    self.fields
                        .insert(spec.property.clone(), (field, subscription));
                }
            }
        }
        self.sections = sections;
        cx.notify();
    }

    fn field(&self, property: &SharedString) -> Option<Entity<Field>> {
        self.fields.get(property).map(|(field, _)| field.clone())
    }
}

fn paint_property(section: &str, index: usize, part: &str) -> SharedString {
    format!("{}.{index}.{part}", section.to_lowercase()).into()
}

fn create_field(spec: &InspectorField, window: &mut Window, cx: &mut App) -> Entity<Field> {
    cx.new(|cx| {
        let mut field = match &spec.value {
            InspectorValue::Text(text) => {
                let field = Field::text(spec.label.clone(), text.clone(), window, cx);
                if matches!(spec.label, FieldLabel::Swatch(_)) {
                    field.mono()
                } else {
                    field
                }
            }
            _ => Field::number(spec.label.clone(), 0., window, cx),
        };
        if let Some(unit) = spec.unit.clone() {
            field = field.unit(unit, cx);
        }
        show(&mut field, spec, window, cx);
        field
    })
}

fn show(field: &mut Field, spec: &InspectorField, window: &mut Window, cx: &mut Context<Field>) {
    match &spec.value {
        InspectorValue::Number(number) => field.set_number(*number, cx),
        InspectorValue::Text(text) => field.set_text(text.clone(), cx),
        InspectorValue::Mixed => field.set_mixed(cx),
    }
    field.set_held_by(spec.held_by.clone(), window, cx);
}

impl Render for InspectorPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = cx.entity();
        let on_command = move |command: SharedString| {
            let panel = panel.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                panel.update(cx, |_, cx| {
                    cx.emit(InspectorEvent::Command(command.clone()))
                })
            }
        };
        let alignment =
            PanelSection::new("Alignment")
                .first()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .children(ALIGNMENT.iter().map(|(icon, name, command, keys)| {
                            let command = SharedString::from(*command);
                            IconButton::new(command.clone(), *icon, *name)
                                .shortcut(*keys)
                                .on_click(on_command(command))
                        })),
                );
        let sections = self.sections.iter().map(|section| {
            let mut panel_section = PanelSection::new(section.title.clone());
            for action in &section.actions {
                let command = action.command.id.clone();
                let mut button =
                    IconButton::new(command.clone(), action.icon, action.command.label.clone())
                        .on_click(on_command(command));
                if let Some(keys) = action.command.shortcut.clone() {
                    button = button.shortcut(keys);
                }
                panel_section = panel_section.action(button);
            }
            let rows = section.rows.iter().map(|row| {
                let held = row.iter().any(|spec| spec.held_by.is_some());
                div()
                    .when(held, |this| this.mt(metrics::HELD_TAG_CLEARANCE))
                    .grid()
                    .grid_cols(2)
                    .gap(metrics::SPACE_2)
                    .children(row.iter().filter_map(|spec| self.field(&spec.property)))
            });
            let paints = (0..section.paints.len()).map(|index| {
                let color = self.field(&paint_property(&section.title, index, "color"));
                let opacity = self.field(&paint_property(&section.title, index, "opacity"));
                div()
                    .grid()
                    .grid_cols(2)
                    .gap(metrics::SPACE_2)
                    .children(color)
                    .children(opacity)
            });
            panel_section.children(rows).children(paints)
        });
        div()
            .id("inspector")
            .track_focus(&self.focus_handle)
            .size_full()
            .child(
                ScrollArea::new("inspector-scroll")
                    .child(div().flex().flex_col().child(alignment).children(sections)),
            )
    }
}
