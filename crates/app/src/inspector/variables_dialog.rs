//! The variables dialog (modal level, DESIGN.md §5.3): collections on the
//! left; on the right a table of the chosen collection's variables, one
//! column per mode. Collections, modes and variables are created, renamed
//! and deleted here, and values edited per mode. A value typed as
//! `{Name}` becomes an alias of the variable called `Name`.
//!
//! Every change is a library command (`collection.*`, `mode.*`,
//! `variable.*`) run through [`Edits`].

use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    SharedString, Subscription, Window, div, prelude::*,
};
use misketch_core::{CollectionId, Document, ModeId, VariableId, VariableKind, VariableValue};
use misketch_editor::commands::{
    CollectionCreate, CollectionDelete, CollectionRename, ModeAdd, ModeDelete, ModeRename,
    VariableCreate, VariableDelete, VariableUpdate,
};

use super::{Edits, Write, color};
use crate::{
    components::{
        Button, ButtonKind, CheckState, Checkbox, Field, FieldEvent, IconButton, Swatch,
        drag::{CancelGesture, ESCAPE_CONTEXT},
        field::{FieldChange, format_number},
    },
    icons::Icon,
    theme::{Theme, ThemeStyled, TypeStyle, metrics, radius},
};

/// What a field of the dialog edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Slot {
    CollectionName(CollectionId),
    ModeName(CollectionId, ModeId),
    VariableName(VariableId),
    Value(VariableId, ModeId),
}

/// The dialog asks to be closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseVariables;

struct Cell {
    field: Entity<Field>,
    shown: String,
    _events: Subscription,
}

/// One variable as the table shows it.
#[derive(Clone)]
struct Row {
    id: VariableId,
    kind: VariableKind,
    values: Vec<(ModeId, Option<VariableValue>)>,
}

/// The variables dialog.
pub struct VariablesDialog {
    edits: Edits,
    focus_handle: FocusHandle,
    collections: Vec<CollectionId>,
    chosen: Option<CollectionId>,
    modes: Vec<ModeId>,
    rows: Vec<Row>,
    /// Names of every variable, for aliases.
    names: Vec<(VariableId, String, VariableKind)>,
    cells: HashMap<Slot, Cell>,
}

impl EventEmitter<CloseVariables> for VariablesDialog {}

impl Focusable for VariablesDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// How a value reads in a cell.
fn value_text(value: &VariableValue, names: &[(VariableId, String, VariableKind)]) -> String {
    match value {
        VariableValue::Color(value) => color::hex(*value),
        VariableValue::Number(value) => format_number(*value),
        VariableValue::String(value) => value.clone(),
        VariableValue::Boolean(value) => value.to_string(),
        VariableValue::Alias(id) => names
            .iter()
            .find(|(candidate, _, _)| candidate == id)
            .map_or_else(|| "{?}".to_string(), |(_, name, _)| format!("{{{name}}}")),
    }
}

impl VariablesDialog {
    /// A dialog over the library, editing through `edits`.
    pub fn new(edits: &Edits, cx: &mut Context<Self>) -> Self {
        Self {
            edits: edits.clone(),
            focus_handle: cx.focus_handle(),
            collections: Vec::new(),
            chosen: None,
            modes: Vec::new(),
            rows: Vec::new(),
            names: Vec::new(),
            cells: HashMap::new(),
        }
    }

    /// Brings the dialog up to date with `document`.
    pub fn show(&mut self, document: &Document, window: &mut Window, cx: &mut Context<Self>) {
        let library = document.library();
        let collections = library.collections();
        self.collections = collections.iter().map(|(id, _)| *id).collect();
        if !self
            .chosen
            .is_some_and(|chosen| self.collections.contains(&chosen))
        {
            self.chosen = self.collections.first().copied();
        }
        self.names = collections
            .iter()
            .flat_map(|(id, _)| library.variables(*id))
            .map(|(id, variable)| (id, variable.name.clone(), variable.kind))
            .collect();
        let mut wanted: Vec<(Slot, String)> = collections
            .iter()
            .map(|(id, collection)| (Slot::CollectionName(*id), collection.name.clone()))
            .collect();
        self.modes.clear();
        self.rows.clear();
        if let Some((chosen, collection)) =
            collections.iter().find(|(id, _)| Some(*id) == self.chosen)
        {
            self.modes = collection.modes.iter().map(|mode| mode.id).collect();
            for mode in &collection.modes {
                wanted.push((Slot::ModeName(*chosen, mode.id), mode.name.clone()));
            }
            for (id, variable) in library.variables(*chosen) {
                wanted.push((Slot::VariableName(id), variable.name.clone()));
                let values: Vec<(ModeId, Option<VariableValue>)> = self
                    .modes
                    .iter()
                    .map(|mode| (*mode, variable.values.get(mode).cloned()))
                    .collect();
                for (mode, value) in &values {
                    if variable.kind != VariableKind::Boolean {
                        let text = value
                            .as_ref()
                            .map(|value| value_text(value, &self.names))
                            .unwrap_or_default();
                        wanted.push((Slot::Value(id, *mode), text));
                    }
                }
                self.rows.push(Row {
                    id,
                    kind: variable.kind,
                    values,
                });
            }
        }
        self.cells
            .retain(|slot, _| wanted.iter().any(|(wanted, _)| wanted == slot));
        for (slot, text) in wanted {
            self.show_cell(slot, text, window, cx);
        }
        cx.notify();
    }

    fn show_cell(&mut self, slot: Slot, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cell) = self.cells.get_mut(&slot) {
            if cell.shown != text {
                cell.shown = text.clone();
                cell.field.update(cx, |field, cx| field.set_text(text, cx));
            }
            return;
        }
        let mono = matches!(slot, Slot::Value(..));
        let field = cx.new(|cx| {
            let field = Field::text("", text.clone(), window, cx);
            if mono { field.mono() } else { field }
        });
        let events = cx.subscribe_in(&field, window, move |dialog: &mut Self, _, event, _, cx| {
            if let FieldEvent::Commit(FieldChange::Text(typed)) = event {
                dialog.commit(slot, typed.to_string(), cx);
            }
        });
        self.cells.insert(
            slot,
            Cell {
                field,
                shown: text,
                _events: events,
            },
        );
    }

    /// Reads typed text as a value of `kind`, or an alias for `{Name}`.
    fn parse_value(
        &self,
        kind: VariableKind,
        typed: &str,
        current: Option<&VariableValue>,
    ) -> Option<VariableValue> {
        let typed = typed.trim();
        if let Some(name) = typed
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            let (id, _, _) = self.names.iter().find(|(_, candidate, candidate_kind)| {
                candidate == name.trim() && *candidate_kind == kind
            })?;
            return Some(VariableValue::Alias(*id));
        }
        match kind {
            VariableKind::Color => {
                let base = match current {
                    Some(VariableValue::Color(value)) => *value,
                    _ => misketch_core::Color::BLACK,
                };
                color::parse_hex(typed, base).map(VariableValue::Color)
            }
            VariableKind::Number => crate::components::expression::parse(typed).map(|edit| {
                VariableValue::Number(edit.apply(match current {
                    Some(VariableValue::Number(value)) => *value,
                    _ => 0.,
                }))
            }),
            VariableKind::String => Some(VariableValue::String(typed.to_string())),
            VariableKind::Boolean => Some(VariableValue::Boolean(typed == "true")),
        }
    }

    fn commit(&mut self, slot: Slot, typed: String, cx: &mut Context<Self>) {
        let write = match slot {
            Slot::CollectionName(collection) => Write::command(CollectionRename {
                collection,
                name: typed,
            }),
            Slot::ModeName(collection, mode) => Write::command(ModeRename {
                collection,
                mode,
                name: typed,
            }),
            Slot::VariableName(variable) => Write::command(VariableUpdate {
                variable,
                name: Some(typed),
                description: None,
                value: None,
                mode: None,
            }),
            Slot::Value(variable, mode) => {
                let Some(row) = self.rows.iter().find(|row| row.id == variable) else {
                    return;
                };
                let current = row
                    .values
                    .iter()
                    .find(|(candidate, _)| *candidate == mode)
                    .and_then(|(_, value)| value.as_ref());
                let Some(value) = self.parse_value(row.kind, &typed, current) else {
                    // Not a value of this type: show the stored one again.
                    if let Some(cell) = self.cells.get_mut(&slot) {
                        cell.shown.clear();
                    }
                    return;
                };
                Write::command(VariableUpdate {
                    variable,
                    name: None,
                    description: None,
                    value: Some(value),
                    mode: Some(mode),
                })
            }
        };
        self.edits.commit(write, cx);
    }

    fn create_variable(&self, kind: VariableKind, cx: &mut App) {
        let Some(collection) = self.chosen else {
            return;
        };
        let taken = |name: &str| self.names.iter().any(|(_, candidate, _)| candidate == name);
        let base = match kind {
            VariableKind::Color => "Color",
            VariableKind::Number => "Number",
            VariableKind::String => "String",
            VariableKind::Boolean => "Boolean",
        };
        let name = (1..)
            .map(|index| {
                if index == 1 {
                    base.to_string()
                } else {
                    format!("{base} {index}")
                }
            })
            .find(|name| !taken(name))
            .unwrap_or_default();
        let write = Write::command(VariableCreate {
            collection,
            name,
            value: VariableValue::default_of(kind),
            description: None,
        });
        self.edits.commit(write, cx);
    }

    fn cell(&self, slot: Slot) -> Option<Entity<Field>> {
        self.cells.get(&slot).map(|cell| cell.field.clone())
    }

    fn render_collections(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let rows = self.collections.iter().map(|collection| {
            let collection = *collection;
            let chosen = self.chosen == Some(collection);
            let edits = self.edits.clone();
            div()
                .id(("collection", collection.0 as usize))
                .flex()
                .items_center()
                .gap(metrics::SPACE_1)
                .p(metrics::HAIRLINE)
                .rounded(radius::R2)
                .when(chosen, |this| this.bg(colors.accent_wash))
                .on_click(cx.listener(move |dialog, _, _, cx| {
                    dialog.chosen = Some(collection);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .children(self.cell(Slot::CollectionName(collection))),
                )
                .child(
                    IconButton::new(
                        ("delete-collection", collection.0 as usize),
                        Icon::Minus,
                        "Delete collection",
                    )
                    .on_click(move |_, _, cx| {
                        edits.commit(Write::command(CollectionDelete { collection }), cx)
                    }),
                )
        });
        let edits = self.edits.clone();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(metrics::LEFT_PANEL_MIN)
            .gap(metrics::SPACE_1)
            .pr(metrics::SPACE_3)
            .border_r(metrics::HAIRLINE)
            .border_color(colors.rule)
            .child(
                div()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child("Collections"),
            )
            .children(rows)
            .child(
                Button::new("new-collection", "New collection")
                    .kind(ButtonKind::Quiet)
                    .on_click(move |_, _, cx| {
                        edits.commit(
                            Write::command(CollectionCreate {
                                name: "Collection".into(),
                            }),
                            cx,
                        )
                    }),
            )
    }

    fn render_value(&self, row: &Row, mode: ModeId, colors: &crate::theme::Colors) -> AnyElement {
        let value = row
            .values
            .iter()
            .find(|(candidate, _)| *candidate == mode)
            .and_then(|(_, value)| value.clone());
        match (row.kind, value) {
            (VariableKind::Boolean, value) => {
                let on = matches!(value, Some(VariableValue::Boolean(true)));
                let edits = self.edits.clone();
                let variable = row.id;
                Checkbox::new(
                    ("variable-bool", (row.id.0 as usize) * 64 + mode.0 as usize),
                    if on {
                        CheckState::Checked
                    } else {
                        CheckState::Unchecked
                    },
                )
                .on_toggle(move |state, _, cx| {
                    let write = Write::command(VariableUpdate {
                        variable,
                        name: None,
                        description: None,
                        value: Some(VariableValue::Boolean(*state == CheckState::Checked)),
                        mode: Some(mode),
                    });
                    edits.commit(write, cx);
                })
                .into_any_element()
            }
            (VariableKind::Color, Some(VariableValue::Color(value))) => div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_1)
                .child(Swatch::new(color::to_hsla(value)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .children(self.cell(Slot::Value(row.id, mode))),
                )
                .into_any_element(),
            _ => div()
                .flex_1()
                .min_w_0()
                .text_color(colors.text)
                .children(self.cell(Slot::Value(row.id, mode)))
                .into_any_element(),
        }
    }

    fn render_table(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *Theme::of(cx).colors();
        let Some(collection) = self.chosen else {
            return div()
                .flex_1()
                .type_style(TypeStyle::Body)
                .text_color(colors.text_2)
                .child("No variable collections yet")
                .into_any_element();
        };
        let can_delete_mode = self.modes.len() > 1;
        let header = div()
            .flex()
            .items_center()
            .gap(metrics::SPACE_2)
            .child(
                div()
                    .flex_1()
                    .type_style(TypeStyle::Label)
                    .text_color(colors.text_2)
                    .child("Name"),
            )
            .children(self.modes.iter().map(|mode| {
                let mode = *mode;
                let edits = self.edits.clone();
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(metrics::SPACE_1)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .children(self.cell(Slot::ModeName(collection, mode))),
                    )
                    .when(can_delete_mode, |this| {
                        this.child(
                            IconButton::new(
                                ("delete-mode", mode.0 as usize),
                                Icon::Minus,
                                "Delete mode",
                            )
                            .on_click(move |_, _, cx| {
                                edits.commit(Write::command(ModeDelete { collection, mode }), cx)
                            }),
                        )
                    })
            }))
            .child({
                let edits = self.edits.clone();
                IconButton::new("add-mode", Icon::Plus, "Add mode").on_click(move |_, _, cx| {
                    edits.commit(
                        Write::command(ModeAdd {
                            collection,
                            name: "Mode".into(),
                        }),
                        cx,
                    )
                })
            });
        let rows = self.rows.iter().map(|row| {
            let variable = row.id;
            let edits = self.edits.clone();
            div()
                .flex()
                .items_center()
                .gap(metrics::SPACE_2)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .children(self.cell(Slot::VariableName(row.id))),
                )
                .children(self.modes.iter().map(|mode| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.render_value(row, *mode, &colors))
                }))
                .child(
                    IconButton::new(
                        ("delete-variable", row.id.0 as usize),
                        Icon::Minus,
                        "Delete variable",
                    )
                    .on_click(move |_, _, cx| {
                        edits.commit(Write::command(VariableDelete { variable }), cx)
                    }),
                )
        });
        let kinds = [
            (VariableKind::Color, "Color"),
            (VariableKind::Number, "Number"),
            (VariableKind::String, "String"),
            (VariableKind::Boolean, "Boolean"),
        ];
        let create = kinds.map(|(kind, label)| {
            Button::new(
                SharedString::from(format!("new-{label}")),
                format!("+ {label}"),
            )
            .kind(ButtonKind::Quiet)
            .on_click(cx.listener(move |dialog, _, _, cx| dialog.create_variable(kind, cx)))
        });
        div()
            .id("variables-table")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(metrics::SPACE_1)
            .overflow_y_scroll()
            .child(header)
            .children(rows)
            .child(div().flex().gap(metrics::SPACE_1).children(create))
            .into_any_element()
    }
}

impl Render for VariablesDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let colors = *theme.colors();
        let viewport = window.viewport_size();
        let focus = self.focus_handle.clone();
        let panel = div()
            .id("variables-dialog")
            .key_context(ESCAPE_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &CancelGesture, _, cx| cx.emit(CloseVariables)))
            // Pressing the dialog's background takes focus back from a
            // field, so Esc keeps closing it.
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                window.focus(&focus, cx)
            })
            .occlude()
            .w(metrics::VARIABLES_DIALOG_WIDTH)
            .h(metrics::VARIABLES_DIALOG_HEIGHT)
            .p(metrics::DIALOG_PADDING)
            .flex()
            .flex_col()
            .gap(metrics::SPACE_3)
            .floating(theme)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .type_style(TypeStyle::Title)
                            .text_color(colors.text)
                            .child("Local variables"),
                    )
                    .child(
                        IconButton::new("close-variables", Icon::Close, "Close")
                            .shortcut("escape")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseVariables))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(metrics::SPACE_3)
                    .type_style(TypeStyle::Ui)
                    .child(self.render_collections(cx))
                    .child(self.render_table(cx)),
            );
        div()
            .id("variables-scrim")
            .w(viewport.width)
            .h(viewport.height)
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(colors.scrim)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseVariables)))
            .child(panel)
    }
}
