//! Styles and variables: the file's shared library.

use misketch_core::{
    BoundProperty, CollectionId, ModeId, NodeId, StyleId, StyleSlot, StyleValue, VariableId,
    VariableValue,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<StyleCreate>();
    registry.add::<StyleUpdate>();
    registry.add::<StyleDelete>();
    registry.add::<StyleDuplicate>();
    registry.add::<StyleMove>();
    registry.add::<StyleApply>();
    registry.add::<StyleDetach>();
    registry.add::<StyleList>();
    registry.add::<CollectionCreate>();
    registry.add::<CollectionRename>();
    registry.add::<CollectionDelete>();
    registry.add::<ModeAdd>();
    registry.add::<ModeRename>();
    registry.add::<ModeDelete>();
    registry.add::<VariableCreate>();
    registry.add::<VariableUpdate>();
    registry.add::<VariableDelete>();
    registry.add::<VariableBind>();
    registry.add::<VariableUnbind>();
    registry.add::<VariableSetMode>();
    registry.add::<VariableList>();
    registry.add::<VariableResolve>();
}

/// The schema of a style value, written out for a language model instead
/// of the generated schema of every paint, text style and effect.
fn style_value_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": ["object", "null"],
        "description": "A style value. Paint: {\"type\": \"paint\", \"paints\": [paint objects as in fills]}. Text: {\"type\": \"text\", \"style\": {\"font_family\": \"Inter\", \"font_weight\": 400, \"font_size\": 16, \"line_height\": {\"unit\": \"percent\", \"value\": 140}, \"letter_spacing\": {\"unit\": \"px\", \"value\": 0}}}. Effect: {\"type\": \"effect\", \"effects\": [effect objects as in effect.add]}. Grid: {\"type\": \"grid\", \"grids\": [grids as in layout_grid.add]}.",
        "properties": { "type": { "enum": ["paint", "text", "effect", "grid"] } },
        "required": ["type"],
        "additionalProperties": true
    })
}

/// A JSON result holding a library id: `{"id": 3}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LibraryId {
    /// The id of the style, collection, mode or variable.
    pub id: u64,
}

fn style_exists(context: &Context, style: StyleId) -> Result<(), CommandError> {
    context
        .document()
        .library()
        .style(style)
        .map(|_| ())
        .ok_or_else(|| {
            CommandError::failed(format!(
                "There is no style {style}. List styles with style.list."
            ))
        })
}

fn collection_exists(context: &Context, collection: CollectionId) -> Result<(), CommandError> {
    context
        .document()
        .library()
        .collection(collection)
        .map(|_| ())
        .ok_or_else(|| {
            CommandError::failed(format!(
                "There is no variable collection {collection}. List them with variable.list."
            ))
        })
}

fn variable_exists(context: &Context, variable: VariableId) -> Result<(), CommandError> {
    context
        .document()
        .library()
        .variable(variable)
        .map(|_| ())
        .ok_or_else(|| {
            CommandError::failed(format!(
                "There is no variable {variable}. List variables with variable.list."
            ))
        })
}

/// Creates a style.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StyleCreate {
    /// The style's name; `/` groups, such as `Brand/Primary`.
    pub name: String,
    /// The value: `{"type": "paint", "paints": [...]}`, `{"type": "text",
    /// "style": {...}}`, `{"type": "effect", "effects": [...]}` or
    /// `{"type": "grid", "grids": [...]}`. Omit when using `from_layer`.
    #[serde(default)]
    #[schemars(schema_with = "style_value_schema")]
    pub value: Option<StyleValue>,
    /// Take the value from this layer's `slot` instead, and apply the new
    /// style to it.
    pub from_layer: Option<NodeId>,
    /// With `from_layer`: which of its properties to take.
    pub slot: Option<StyleSlot>,
    /// Documentation shown wherever the style is offered.
    pub description: Option<String>,
}

impl Command for StyleCreate {
    type Output = LibraryId;
    const ID: &'static str = "style.create";
    const LABEL: &'static str = "Create style";
    const DESCRIPTION: &'static str = "Creates a named paint, text, effect or grid style from a value, or from a layer's fills, strokes, text, effects or grids (which then uses it). Returns the style's id.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<LibraryId, CommandError> {
        let description = self.description.unwrap_or_default();
        let id = match (self.value, self.from_layer, self.slot) {
            (Some(value), None, _) => context.edit(|edit| {
                let id = edit.create_style(self.name, value);
                edit.update_style(id, |style| style.description = description);
                Some(id)
            }),
            (None, Some(layer), Some(slot)) => context.edit(|edit| {
                let id = edit.create_style_from_node(layer, slot, self.name)?;
                edit.update_style(id, |style| style.description = description);
                Some(id)
            }),
            _ => {
                return Err(CommandError::failed(
                    "Give either `value`, or `from_layer` with `slot`.",
                ));
            }
        };
        let id = id.ok_or_else(|| {
            CommandError::failed("That layer does not exist. Pass an existing layer id.")
        })?;
        Ok(LibraryId { id: id.0 })
    }
}

/// Changes a style.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StyleUpdate {
    /// The style to change.
    pub style: StyleId,
    /// A new name. Omit to keep.
    pub name: Option<String>,
    /// New documentation. Omit to keep.
    pub description: Option<String>,
    /// A new value of the same kind. Omit to keep.
    #[serde(default)]
    #[schemars(schema_with = "style_value_schema")]
    pub value: Option<StyleValue>,
}

impl Command for StyleUpdate {
    type Output = ();
    const ID: &'static str = "style.update";
    const LABEL: &'static str = "Edit style";
    const DESCRIPTION: &'static str = "Renames a style, changes its description, or changes its value (same kind); every layer using it updates. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        style_exists(context, self.style)?;
        if let Some(value) = &self.value {
            let kind = context
                .document()
                .library()
                .style(self.style)
                .map(|style| style.value.kind());
            if kind != Some(value.kind()) {
                return Err(CommandError::failed(
                    "A style keeps its kind. Give a value of the same type, or create a new style.",
                ));
            }
        }
        context.edit(|edit| {
            edit.update_style(self.style, |style| {
                if let Some(name) = self.name {
                    style.name = name;
                }
                if let Some(description) = self.description {
                    style.description = description;
                }
                if let Some(value) = self.value {
                    style.value = value;
                }
            });
        });
        Ok(())
    }
}

/// Deletes a style.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StyleDelete {
    /// The style to delete.
    pub style: StyleId,
}

impl Command for StyleDelete {
    type Output = ();
    const ID: &'static str = "style.delete";
    const LABEL: &'static str = "Delete style";
    const DESCRIPTION: &'static str =
        "Deletes a style; layers that used it keep their values. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        style_exists(context, self.style)?;
        context.edit(|edit| edit.delete_style(self.style));
        Ok(())
    }
}

/// Duplicates a style.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StyleDuplicate {
    /// The style to copy.
    pub style: StyleId,
}

impl Command for StyleDuplicate {
    type Output = LibraryId;
    const ID: &'static str = "style.duplicate";
    const LABEL: &'static str = "Duplicate style";
    const DESCRIPTION: &'static str =
        "Copies a style as `<name> copy`, listed right after it. Returns the copy's id.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<LibraryId, CommandError> {
        style_exists(context, self.style)?;
        let id = context
            .edit(|edit| edit.duplicate_style(self.style))
            .ok_or_else(|| CommandError::failed("The style could not be copied."))?;
        Ok(LibraryId { id: id.0 })
    }
}

/// Reorders a style.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StyleMove {
    /// The style to move.
    pub style: StyleId,
    /// Its new position in the style list, from 0.
    pub index: usize,
}

impl Command for StyleMove {
    type Output = ();
    const ID: &'static str = "style.move";
    const LABEL: &'static str = "Reorder style";
    const DESCRIPTION: &'static str =
        "Moves a style to another position in the style list. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        style_exists(context, self.style)?;
        context.edit(|edit| edit.move_style(self.style, self.index));
        Ok(())
    }
}

/// Applies a style.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StyleApply {
    /// Layers to style. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The style to apply. With `library`, a style of that library (from
    /// library.assets).
    pub style: StyleId,
    /// A linked library (from library.list) whose style to apply: it is
    /// copied into this file first and follows the library's updates.
    pub library: Option<misketch_core::LinkedLibraryId>,
    /// Where: `fills` or `strokes` for paint styles, `text`, `effects` or
    /// `grids`. Omit to use the style's natural slot (fills for paints).
    pub slot: Option<StyleSlot>,
}

impl Command for StyleApply {
    type Output = ();
    const ID: &'static str = "style.apply";
    const LABEL: &'static str = "Apply style";
    const DESCRIPTION: &'static str = "Makes layers use a style in a slot, taking its value and following its changes. With `library`, uses a linked library's style. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(mut self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        if let Some(library) = self.library {
            let asset = misketch_core::LibraryAsset::Style(self.style);
            if let misketch_core::LibraryAsset::Style(local) =
                super::linked_library::import(context, library, asset)?
            {
                self.style = local;
            }
        }
        let kind = context
            .document()
            .library()
            .style(self.style)
            .map(|style| style.value.kind())
            .ok_or_else(|| {
                CommandError::failed(format!(
                    "There is no style {}. List styles with style.list.",
                    self.style
                ))
            })?;
        let slot = match self.slot {
            Some(slot) if slot.kind() != kind => {
                return Err(CommandError::failed(format!(
                    "A {kind:?} style cannot go in the {slot:?} slot. Pick a matching slot."
                )));
            }
            Some(slot) => slot,
            None => *StyleSlot::ALL
                .iter()
                .find(|slot| slot.kind() == kind)
                .expect("every kind has a slot"),
        };
        context.edit(|edit| {
            for id in layers {
                edit.set_style(id, slot, Some(self.style));
            }
        });
        Ok(())
    }
}

/// Detaches a style.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct StyleDetach {
    /// Layers to detach. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The slot to detach: `fills`, `strokes`, `text`, `effects` or
    /// `grids`.
    pub slot: StyleSlot,
}

impl Command for StyleDetach {
    type Output = ();
    const ID: &'static str = "style.detach";
    const LABEL: &'static str = "Detach style";
    const DESCRIPTION: &'static str =
        "Stops layers following the style in a slot; they keep its current value. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        context.edit(|edit| {
            for id in layers {
                edit.set_style(id, self.slot, None);
            }
        });
        Ok(())
    }
}

/// Lists styles.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct StyleList {}

impl Command for StyleList {
    type Output = Vec<Value>;
    const ID: &'static str = "style.list";
    const LABEL: &'static str = "List styles";
    const DESCRIPTION: &'static str = "Lists the file's styles in order. Returns each style's id, name, description, kind, value and how many layers use it.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Value>, CommandError> {
        let library = context.document().library();
        Ok(library
            .styles()
            .into_iter()
            .map(|(id, style)| {
                json!({
                    "id": id,
                    "name": style.name,
                    "description": style.description,
                    "kind": style.value.kind(),
                    "value": style.value,
                    "users": library.style_users(id).len(),
                })
            })
            .collect())
    }
}

/// Creates a variable collection.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CollectionCreate {
    /// The collection's name, such as `Colors`.
    pub name: String,
}

impl Command for CollectionCreate {
    type Output = LibraryId;
    const ID: &'static str = "collection.create";
    const LABEL: &'static str = "Create variable collection";
    const DESCRIPTION: &'static str = "Creates a variable collection with one mode, `Mode 1`. Returns its id; add modes with mode.add.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<LibraryId, CommandError> {
        let id = context.edit(|edit| edit.create_collection(self.name));
        Ok(LibraryId { id: id.0 })
    }
}

/// Renames a variable collection.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CollectionRename {
    /// The collection.
    pub collection: CollectionId,
    /// Its new name.
    pub name: String,
}

impl Command for CollectionRename {
    type Output = ();
    const ID: &'static str = "collection.rename";
    const LABEL: &'static str = "Rename variable collection";
    const DESCRIPTION: &'static str = "Renames a variable collection. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        collection_exists(context, self.collection)?;
        context.edit(|edit| {
            edit.update_collection(self.collection, |collection| collection.name = self.name)
        });
        Ok(())
    }
}

/// Deletes a variable collection.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct CollectionDelete {
    /// The collection.
    pub collection: CollectionId,
}

impl Command for CollectionDelete {
    type Output = ();
    const ID: &'static str = "collection.delete";
    const LABEL: &'static str = "Delete variable collection";
    const DESCRIPTION: &'static str = "Deletes a variable collection and its variables; layers keep their current values. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        collection_exists(context, self.collection)?;
        context.edit(|edit| edit.delete_collection(self.collection));
        Ok(())
    }
}

/// Adds a mode.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ModeAdd {
    /// The collection.
    pub collection: CollectionId,
    /// The mode's name, such as `Dark`.
    pub name: String,
}

impl Command for ModeAdd {
    type Output = LibraryId;
    const ID: &'static str = "mode.add";
    const LABEL: &'static str = "Add mode";
    const DESCRIPTION: &'static str = "Adds a mode to a variable collection, starting with the default mode's values. Returns the mode's id.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<LibraryId, CommandError> {
        collection_exists(context, self.collection)?;
        let id = context
            .edit(|edit| edit.add_mode(self.collection, self.name))
            .ok_or_else(|| CommandError::failed("The mode could not be added."))?;
        Ok(LibraryId { id: id.0 })
    }
}

/// Renames a mode.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ModeRename {
    /// The collection.
    pub collection: CollectionId,
    /// The mode.
    pub mode: ModeId,
    /// Its new name.
    pub name: String,
}

impl Command for ModeRename {
    type Output = ();
    const ID: &'static str = "mode.rename";
    const LABEL: &'static str = "Rename mode";
    const DESCRIPTION: &'static str = "Renames a mode of a variable collection. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        collection_exists(context, self.collection)?;
        context.edit(|edit| {
            edit.update_collection(self.collection, |collection| {
                if let Some(mode) = collection
                    .modes
                    .iter_mut()
                    .find(|mode| mode.id == self.mode)
                {
                    mode.name = self.name;
                }
            });
        });
        Ok(())
    }
}

/// Deletes a mode.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ModeDelete {
    /// The collection.
    pub collection: CollectionId,
    /// The mode to delete. A collection keeps at least one mode.
    pub mode: ModeId,
}

impl Command for ModeDelete {
    type Output = ();
    const ID: &'static str = "mode.delete";
    const LABEL: &'static str = "Delete mode";
    const DESCRIPTION: &'static str = "Deletes a mode of a variable collection; layers set to it fall back to the inherited or default mode. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        collection_exists(context, self.collection)?;
        let modes = context
            .document()
            .library()
            .collection(self.collection)
            .map_or(0, |collection| collection.modes.len());
        if modes <= 1 {
            return Err(CommandError::failed(
                "This is the collection's only mode, and a collection needs one. Add another mode first.",
            ));
        }
        context.edit(|edit| {
            edit.update_collection(self.collection, |collection| {
                collection.modes.retain(|mode| mode.id != self.mode);
            });
        });
        Ok(())
    }
}

/// Creates a variable.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VariableCreate {
    /// The collection to add it to.
    pub collection: CollectionId,
    /// The variable's name; `/` groups, such as `Text/Primary`.
    pub name: String,
    /// Its value in every mode: `{"color": "#1F5EFF"}`, `{"number": 16}`,
    /// `{"string": "Hello"}`, `{"boolean": true}` or `{"alias": <variable
    /// id>}`. The value's type is the variable's type.
    pub value: VariableValue,
    /// Documentation shown wherever the variable is offered.
    pub description: Option<String>,
}

impl Command for VariableCreate {
    type Output = LibraryId;
    const ID: &'static str = "variable.create";
    const LABEL: &'static str = "Create variable";
    const DESCRIPTION: &'static str = "Creates a color, number, string or boolean variable in a collection with one value for every mode (set per-mode values with variable.update). Returns its id.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<LibraryId, CommandError> {
        collection_exists(context, self.collection)?;
        let description = self.description.unwrap_or_default();
        let id = context
            .edit(|edit| {
                let id = edit.create_variable(self.collection, self.name, self.value)?;
                edit.update_variable(id, |variable| variable.description = description);
                Some(id)
            })
            .ok_or_else(|| {
                CommandError::failed(
                    "The aliased variable does not exist. Check its id with variable.list.",
                )
            })?;
        Ok(LibraryId { id: id.0 })
    }
}

/// Changes a variable.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VariableUpdate {
    /// The variable.
    pub variable: VariableId,
    /// A new name. Omit to keep.
    pub name: Option<String>,
    /// New documentation. Omit to keep.
    pub description: Option<String>,
    /// A new value of the same type (or an alias). Omit to keep.
    pub value: Option<VariableValue>,
    /// The mode `value` is for. Omit to set it in every mode.
    pub mode: Option<ModeId>,
}

impl Command for VariableUpdate {
    type Output = ();
    const ID: &'static str = "variable.update";
    const LABEL: &'static str = "Edit variable";
    const DESCRIPTION: &'static str = "Renames a variable, changes its description, or sets its value in one mode or all modes; layers bound to it update. Values must keep the variable's type. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        variable_exists(context, self.variable)?;
        let library = context.document().library();
        let variable = library.variable(self.variable).expect("checked above");
        let modes: Vec<ModeId> = match self.mode {
            Some(mode) => vec![mode],
            None => library
                .collection(variable.collection)
                .map(|collection| collection.modes.iter().map(|mode| mode.id).collect())
                .unwrap_or_default(),
        };
        let before = variable.clone();
        context.edit(|edit| {
            edit.update_variable(self.variable, |variable| {
                if let Some(name) = self.name {
                    variable.name = name;
                }
                if let Some(description) = self.description {
                    variable.description = description;
                }
                if let Some(value) = &self.value {
                    for mode in &modes {
                        variable.values.insert(*mode, value.clone());
                    }
                }
            });
        });
        let after = context.document().library().variable(self.variable);
        if self.value.is_some() && after.map(|variable| &variable.values) == Some(&before.values) {
            return Err(CommandError::failed(
                "The value was not set: it must have the variable's type, and an alias must name an existing variable of that type that does not lead back here.",
            ));
        }
        Ok(())
    }
}

/// Deletes a variable.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VariableDelete {
    /// The variable.
    pub variable: VariableId,
}

impl Command for VariableDelete {
    type Output = ();
    const ID: &'static str = "variable.delete";
    const LABEL: &'static str = "Delete variable";
    const DESCRIPTION: &'static str = "Deletes a variable; bound layers keep their values, and variables aliasing it take its current value. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        variable_exists(context, self.variable)?;
        context.edit(|edit| edit.delete_variable(self.variable));
        Ok(())
    }
}

/// Binds a property to a variable.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VariableBind {
    /// Layers to bind. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The property, as a path: `fills/0/color`, `strokes/0/color`, `width`,
    /// `height`, `corner_radius/top_left`, `opacity`, `visible`, `gap`,
    /// `padding/left`, `stroke_weight`, `characters`, `font_size`,
    /// `font_weight`, `effects/0/color`, `effects/0/blur`, ...
    pub property: BoundProperty,
    /// The variable to take the value from. With `library`, a variable of
    /// that library (from library.assets).
    pub variable: VariableId,
    /// A linked library (from library.list) whose variable to bind: it is
    /// copied into this file first (with its collection) and follows the
    /// library's updates.
    pub library: Option<misketch_core::LinkedLibraryId>,
}

impl Command for VariableBind {
    type Output = ();
    const ID: &'static str = "variable.bind";
    const LABEL: &'static str = "Bind variable";
    const DESCRIPTION: &'static str = "Makes a property of layers take its value from a variable (of the matching type), following it in every mode. With `library`, binds a linked library's variable. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(mut self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        if let Some(library) = self.library {
            let asset = misketch_core::LibraryAsset::Variable(self.variable);
            if let misketch_core::LibraryAsset::Variable(local) =
                super::linked_library::import(context, library, asset)?
            {
                self.variable = local;
            }
        }
        variable_exists(context, self.variable)?;
        let kind = context
            .document()
            .library()
            .variable(self.variable)
            .map(|variable| variable.kind);
        if kind != Some(self.property.kind()) {
            return Err(CommandError::failed(format!(
                "`{}` needs a {:?} variable, and this one is a {:?} variable.",
                self.property,
                self.property.kind(),
                kind.expect("checked above")
            )));
        }
        context.edit(|edit| {
            for id in layers {
                edit.bind(id, self.property, Some(self.variable));
            }
        });
        Ok(())
    }
}

/// Unbinds a property.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VariableUnbind {
    /// Layers to unbind. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The property path, as in variable.bind.
    pub property: BoundProperty,
}

impl Command for VariableUnbind {
    type Output = ();
    const ID: &'static str = "variable.unbind";
    const LABEL: &'static str = "Detach variable";
    const DESCRIPTION: &'static str = "Stops a property of layers following its variable; it keeps its current value. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let layers = context.targets(&self.layers)?;
        context.edit(|edit| {
            for id in layers {
                edit.bind(id, self.property, None);
            }
        });
        Ok(())
    }
}

/// Chooses the mode layers use.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VariableSetMode {
    /// Layers to change (their descendants follow). Omit to use the
    /// selection.
    #[serde(default)]
    pub layers: Targets,
    /// The collection whose mode to choose.
    pub collection: CollectionId,
    /// The mode, such as the `Dark` mode's id. Omit to inherit from the
    /// parent again.
    pub mode: Option<ModeId>,
}

impl Command for VariableSetMode {
    type Output = ();
    const ID: &'static str = "variable.set_mode";
    const LABEL: &'static str = "Set variable mode";
    const DESCRIPTION: &'static str = "Sets which mode of a collection layers and everything inside them use (for example Dark), or returns them to the inherited mode. Returns nothing.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        collection_exists(context, self.collection)?;
        let layers = context.targets(&self.layers)?;
        context.edit(|edit| {
            for id in layers {
                edit.set_mode(id, self.collection, self.mode);
            }
        });
        Ok(())
    }
}

/// Lists variables.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct VariableList {}

impl Command for VariableList {
    type Output = Vec<Value>;
    const ID: &'static str = "variable.list";
    const LABEL: &'static str = "List variables";
    const DESCRIPTION: &'static str = "Lists variable collections with their modes and variables. Returns each collection's modes and, per variable, its id, name, type, description, value per mode id and number of bound layers.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<Value>, CommandError> {
        let library = context.document().library();
        Ok(library
            .collections()
            .into_iter()
            .map(|(id, collection)| {
                let variables: Vec<Value> = library
                    .variables(id)
                    .into_iter()
                    .map(|(variable_id, variable)| {
                        json!({
                            "id": variable_id,
                            "name": variable.name,
                            "type": variable.kind,
                            "description": variable.description,
                            "values": variable.values,
                            "users": library.variable_users(variable_id).len(),
                        })
                    })
                    .collect();
                json!({
                    "id": id,
                    "name": collection.name,
                    "modes": collection.modes,
                    "variables": variables,
                })
            })
            .collect())
    }
}

/// Resolves a variable's value.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct VariableResolve {
    /// The variable.
    pub variable: VariableId,
    /// Resolve in the modes this layer uses. Omit for the default modes.
    pub layer: Option<NodeId>,
}

impl Command for VariableResolve {
    type Output = Value;
    const ID: &'static str = "variable.resolve";
    const LABEL: &'static str = "Resolve variable";
    const DESCRIPTION: &'static str = "Returns the concrete value a variable has for a layer (following aliases, in the modes the layer uses), or in the default modes.";
    const CATEGORY: Category = Category::Read;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Value, CommandError> {
        variable_exists(context, self.variable)?;
        let document = context.document();
        let node = self.layer.unwrap_or(document.root());
        let value = document
            .resolve_variable(self.variable, node)
            .ok_or_else(|| {
                CommandError::failed(
                    "The variable's aliases loop, so it has no value. Fix the alias.",
                )
            })?;
        Ok(json!(value))
    }
}
