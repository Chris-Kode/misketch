//! Variables to and from a codebase's design tokens.

use std::collections::{HashMap, HashSet};

use misketch_core::{CollectionId, ModeId, VariableId, VariableKind, VariableValue};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::registry::Registry;
use crate::tokens::{self, Token};
use crate::{Category, Command, CommandError, CommandKind, Context};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<TokensImport>();
    registry.add::<TokensExport>();
}

/// The collection new variables go in unless one is named.
const COLLECTION: &str = "Tokens";

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct TokensImported {
    /// Variables created.
    pub created: usize,
    /// Variables whose values changed.
    pub updated: usize,
    /// Variables that already had the file's values.
    pub unchanged: usize,
    /// Tokens left out, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
}

/// Creates and updates variables from design tokens.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TokensImport {
    /// The token file's text: CSS with custom properties (`:root`, `.dark`,
    /// `[data-theme="…"]`, Tailwind `@theme`) or design token JSON.
    pub text: String,
    /// The collection for variables that do not exist yet. Defaults to
    /// `Tokens`.
    pub collection: Option<String>,
}

impl Command for TokensImport {
    type Output = TokensImported;
    const ID: &'static str = "tokens.import";
    const LABEL: &'static str = "Import tokens";
    const DESCRIPTION: &'static str = "Syncs a codebase's design tokens into variables: pass a CSS file's text (custom properties; theme blocks become modes) or design token JSON. A token updates the variable whose name makes the same custom property (`Colors/Primary` is `--colors-primary`), else creates one; nothing is deleted. Returns counts of created, updated and unchanged variables, and what was skipped.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<TokensImported, CommandError> {
        let file = tokens::read(&self.text).map_err(CommandError::failed)?;
        if file.tokens.is_empty() {
            return Err(CommandError::failed(
                "No tokens found. Give CSS with custom properties in :root, a theme selector or @theme, or design token JSON.",
            ));
        }
        let mut import = Import::new(context, file.tokens);
        import.skipped = file.skipped;
        let collection = self.collection.unwrap_or_else(|| COLLECTION.to_owned());
        import.create(context, &collection);
        import.set_values(context);
        Ok(import.summary())
    }
}

/// One import: the tokens by name, and the variable each name stands for.
struct Import {
    /// Names in the file's order, with their values per mode.
    tokens: Vec<(String, Vec<Token>)>,
    /// Every variable by its token key, existing and created.
    named: HashMap<String, VariableId>,
    created: HashSet<VariableId>,
    changed: HashSet<VariableId>,
    skipped: Vec<String>,
}

impl Import {
    fn new(context: &Context, file: Vec<Token>) -> Self {
        let mut tokens: Vec<(String, Vec<Token>)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for token in file {
            let key = tokens::key(&token.name);
            let index = *at.entry(key).or_insert_with(|| {
                tokens.push((token.name.clone(), Vec::new()));
                tokens.len() - 1
            });
            tokens[index].1.push(token);
        }
        let library = context.document().library();
        let mut named = HashMap::new();
        for (collection, _) in library.collections() {
            for (id, variable) in library.variables(collection) {
                named.entry(tokens::key(&variable.name)).or_insert(id);
            }
        }
        Self {
            tokens,
            named,
            created: HashSet::new(),
            changed: HashSet::new(),
            skipped: Vec::new(),
        }
    }

    /// Creates the variables no existing one stands for. An alias takes the
    /// type of what it names, so those wait until their target is there.
    fn create(&mut self, context: &mut Context, collection: &str) {
        let mut waiting: Vec<usize> = (0..self.tokens.len())
            .filter(|index| {
                !self
                    .named
                    .contains_key(&tokens::key(&self.tokens[*index].0))
            })
            .collect();
        if waiting.is_empty() {
            return;
        }
        let existing = context
            .document()
            .library()
            .collections()
            .into_iter()
            .find(|(_, details)| details.name == collection)
            .map(|(id, _)| id);
        let dark = self
            .tokens
            .iter()
            .flat_map(|(_, values)| values)
            .any(|token| token.mode.as_deref() == Some("Dark"));
        let collection = existing.unwrap_or_else(|| {
            context.edit(|edit| {
                let id = edit.create_collection(collection);
                if dark {
                    edit.update_collection(id, |collection| {
                        collection.modes[0].name = "Light".to_owned();
                    });
                }
                id
            })
        });
        loop {
            let before = waiting.len();
            waiting.retain(|index| {
                let (name, values) = &self.tokens[*index];
                let kind = values.iter().find_map(|token| {
                    token.value.kind().or_else(|| {
                        let target = token.value.to_variable(&self.named)?;
                        let VariableValue::Alias(target) = target else {
                            return None;
                        };
                        Some(context.document().library().variable(target)?.kind)
                    })
                });
                let Some(kind) = kind else {
                    return true;
                };
                let name = name.clone();
                let id = context.edit(|edit| {
                    edit.create_variable(collection, name.clone(), VariableValue::default_of(kind))
                });
                if let Some(id) = id {
                    self.named.insert(tokens::key(&name), id);
                    self.created.insert(id);
                }
                false
            });
            if waiting.len() == before {
                break;
            }
        }
        for index in waiting {
            self.skipped.push(format!(
                "{}: it refers to a token that is not in the file",
                self.tokens[index].0
            ));
        }
    }

    /// Gives every token's variable the file's value in each mode.
    fn set_values(&mut self, context: &mut Context) {
        for (name, values) in &self.tokens {
            let Some(&id) = self.named.get(&tokens::key(name)) else {
                continue;
            };
            // The default first: a new mode starts from it.
            let mut ordered: Vec<&Token> = values.iter().collect();
            ordered.sort_by_key(|token| token.mode.is_some());
            for token in ordered {
                let Some(variable) = context.document().library().variable(id).cloned() else {
                    break;
                };
                let value = token.value.to_variable(&self.named);
                let Some(value) = value.filter(|value| fits(context, value, variable.kind)) else {
                    self.skipped.push(format!(
                        "{name}: its value is not a {} like the variable",
                        kind_word(variable.kind)
                    ));
                    break;
                };
                let modes = modes_for(context, variable.collection, token.mode.as_deref());
                // A new variable starts with this value everywhere; the
                // theme values that follow replace it where they differ.
                let modes = if token.mode.is_none() && self.created.contains(&id) {
                    all_modes(context, variable.collection)
                } else {
                    modes
                };
                let Some(current) = context.document().library().variable(id) else {
                    break;
                };
                if modes
                    .iter()
                    .all(|mode| current.values.get(mode) == Some(&value))
                {
                    continue;
                }
                context.edit(|edit| {
                    edit.update_variable(id, |variable| {
                        for mode in &modes {
                            variable.values.insert(*mode, value.clone());
                        }
                    });
                });
                self.changed.insert(id);
            }
        }
    }

    fn summary(self) -> TokensImported {
        let found = self
            .tokens
            .iter()
            .filter(|(name, _)| self.named.contains_key(&tokens::key(name)))
            .count();
        let updated = self.changed.difference(&self.created).count();
        TokensImported {
            created: self.created.len(),
            updated,
            unchanged: found.saturating_sub(self.created.len() + updated),
            skipped: self.skipped,
        }
    }
}

fn fits(context: &Context, value: &VariableValue, kind: VariableKind) -> bool {
    match value {
        VariableValue::Alias(target) => context
            .document()
            .library()
            .variable(*target)
            .is_some_and(|target| target.kind == kind),
        concrete => concrete.kind() == Some(kind),
    }
}

fn kind_word(kind: VariableKind) -> &'static str {
    match kind {
        VariableKind::Color => "color",
        VariableKind::Number => "number",
        VariableKind::String => "text",
        VariableKind::Boolean => "true or false value",
    }
}

fn all_modes(context: &Context, collection: CollectionId) -> Vec<ModeId> {
    context
        .document()
        .library()
        .collection(collection)
        .map(|collection| collection.modes.iter().map(|mode| mode.id).collect())
        .unwrap_or_default()
}

/// The mode of `collection` a token of mode `name` sets: the default for
/// `None`, else the one of that name, added if there is none.
fn modes_for(context: &mut Context, collection: CollectionId, name: Option<&str>) -> Vec<ModeId> {
    let Some(details) = context.document().library().collection(collection) else {
        return Vec::new();
    };
    let found = match name {
        None => details.default_mode(),
        Some(name) => details
            .modes
            .iter()
            .find(|mode| tokens::key(&mode.name) == tokens::key(name))
            .map(|mode| mode.id),
    };
    found
        .or_else(|| context.edit(|edit| edit.add_mode(collection, name?)))
        .into_iter()
        .collect()
}

/// The format tokens are written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TokenFormat {
    /// CSS custom properties.
    #[default]
    Css,
    /// Design token JSON.
    Json,
}

/// Token text, as [`TokensExport`] returns it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TokenText {
    /// The file's contents.
    pub text: String,
}

/// Writes the variables as design tokens.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TokensExport {
    /// `css` (the default) or `json`.
    #[serde(default)]
    pub format: TokenFormat,
    /// With `css`: the codebase's token file as it is now. It comes back
    /// with only the values that differ replaced, and new variables added at
    /// the end.
    pub base: Option<String>,
}

impl Command for TokensExport {
    type Output = TokenText;
    const ID: &'static str = "tokens.export";
    const LABEL: &'static str = "Export tokens";
    const DESCRIPTION: &'static str = "Writes the file's variables as CSS custom properties (modes as theme blocks) or design token JSON. To sync back into a codebase, pass its CSS token file as `base`: only differing values change, keeping its units, comments and order. Returns `text`; write it to the codebase yourself.";
    const CATEGORY: Category = Category::Library;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<TokenText, CommandError> {
        let document = context.document();
        if document.library().collections().is_empty() {
            return Err(CommandError::failed(
                "This file has no variables. Create some, or import tokens first.",
            ));
        }
        let text = match (self.format, self.base) {
            (TokenFormat::Css, base) => tokens::write_css(document, base.as_deref()),
            (TokenFormat::Json, None) => tokens::write_json(document),
            (TokenFormat::Json, Some(_)) => {
                return Err(CommandError::failed("`base` is for CSS. Omit it for JSON."));
            }
        };
        Ok(TokenText { text })
    }
}
