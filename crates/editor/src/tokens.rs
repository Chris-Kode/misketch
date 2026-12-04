//! A codebase's design tokens and the file's variables: reading and writing
//! CSS custom properties (including Tailwind's `@theme`) and design token
//! JSON (the W3C Design Tokens format).
//!
//! A token and a variable are the same thing when their names make the same
//! custom property, so `Colors/Brand primary` is `--colors-brand-primary` in
//! CSS and `colors/brand-primary` in JSON. Writing into an existing CSS file
//! changes only the values that differ, so the file keeps its own units,
//! color notation, comments and order.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use misketch_core::{
    CollectionId, Color, Document, ModeId, Variable, VariableId, VariableKind, VariableValue,
};
use serde_json::{Map, Value, json};

use crate::css::{css_color, custom_property, number};

/// Pixels in one `rem`.
const REM: f64 = 16.0;

/// One value a token file gives one token.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Token {
    /// The token's name as the file writes it, `/` separating groups.
    pub(crate) name: String,
    /// The mode the value is for; `None` is the default.
    pub(crate) mode: Option<String>,
    pub(crate) value: TokenValue,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TokenValue {
    Color(Color),
    Number(f64),
    Text(String),
    Flag(bool),
    /// The value of the token with this [`key`].
    Alias(String),
}

impl TokenValue {
    pub(crate) fn kind(&self) -> Option<VariableKind> {
        match self {
            TokenValue::Color(_) => Some(VariableKind::Color),
            TokenValue::Number(_) => Some(VariableKind::Number),
            TokenValue::Text(_) => Some(VariableKind::String),
            TokenValue::Flag(_) => Some(VariableKind::Boolean),
            TokenValue::Alias(_) => None,
        }
    }

    /// The variable value this is, given the variable each key names.
    pub(crate) fn to_variable(&self, named: &HashMap<String, VariableId>) -> Option<VariableValue> {
        Some(match self {
            TokenValue::Color(color) => VariableValue::Color(*color),
            TokenValue::Number(value) => VariableValue::Number(*value),
            TokenValue::Text(text) => VariableValue::String(text.clone()),
            TokenValue::Flag(flag) => VariableValue::Boolean(*flag),
            TokenValue::Alias(target) => VariableValue::Alias(*named.get(target)?),
        })
    }

    fn matches(&self, other: &TokenValue) -> bool {
        match (self, other) {
            (TokenValue::Number(a), TokenValue::Number(b)) => (a - b).abs() < 0.005,
            _ => self == other,
        }
    }
}

/// What a token file holds.
#[derive(Debug, Default)]
pub(crate) struct TokenFile {
    pub(crate) tokens: Vec<Token>,
    /// What was left out, and why.
    pub(crate) skipped: Vec<String>,
}

/// How a token and a variable of different files are told to be the same.
pub(crate) fn key(name: &str) -> String {
    custom_property(name)
}

/// Reads CSS or design token JSON.
///
/// # Errors
///
/// Fails if text that starts as JSON does not parse.
pub(crate) fn read(text: &str) -> Result<TokenFile, String> {
    if text.trim_start().starts_with('{') {
        read_json(text)
    } else {
        Ok(read_css(text))
    }
}

/// A `--name: value` in a block that holds tokens.
struct Declaration {
    property: String,
    mode: Option<String>,
    /// The rules around it, outermost first: what to wrap more declarations
    /// of the same mode in.
    rules: Vec<String>,
    /// Where the value is in the text.
    value: Range<usize>,
}

/// The custom properties of `css` in blocks that hold tokens: the root, a
/// theme selector, `@theme` or a color scheme query.
fn declarations(css: &str) -> Vec<Declaration> {
    // Comments are blanked rather than removed, so positions still hold.
    let mut clean = css.as_bytes().to_vec();
    let mut at = 0;
    while let Some(start) = css[at..].find("/*").map(|found| found + at) {
        let end = css[start + 2..]
            .find("*/")
            .map_or(css.len(), |found| start + 2 + found + 2);
        clean[start..end].fill(b' ');
        at = end;
    }

    let mut found = Vec::new();
    let mut blocks: Vec<&str> = Vec::new();
    let (mut from, mut depth, mut quote) = (0, 0usize, None);
    for (at, byte) in clean.iter().copied().enumerate() {
        if let Some(open) = quote {
            if byte == open && clean.get(at.wrapping_sub(1)) != Some(&b'\\') {
                quote = None;
            }
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'{' => {
                blocks.push(
                    std::str::from_utf8(&clean[from..at])
                        .unwrap_or_default()
                        .trim(),
                );
                from = at + 1;
            }
            b';' | b'}' if depth == 0 => {
                if let Some(declaration) = declaration(css, &clean, from..at, &blocks) {
                    found.push(declaration);
                }
                if byte == b'}' {
                    blocks.pop();
                }
                from = at + 1;
            }
            _ => {}
        }
    }
    found
}

fn declaration(css: &str, clean: &[u8], at: Range<usize>, blocks: &[&str]) -> Option<Declaration> {
    let segment = std::str::from_utf8(&clean[at.clone()]).ok()?;
    let colon = segment.find(':')?;
    let property = segment[..colon].trim();
    if !property.starts_with("--") || property.contains(char::is_whitespace) {
        return None;
    }
    let (mode, rules) = block_mode(blocks)?;
    let value = &segment[colon + 1..];
    let start = at.start + colon + 1 + (value.len() - value.trim_start().len());
    let end = start + value.trim().len();
    css.get(start..end)?;
    Some(Declaration {
        property: property.to_owned(),
        mode,
        rules,
        value: start..end,
    })
}

/// The mode the blocks around a declaration give it, and the rules that say
/// so; `None` if they are not token blocks.
fn block_mode(blocks: &[&str]) -> Option<(Option<String>, Vec<String>)> {
    let mut mode = None;
    let mut rules = Vec::new();
    let mut holds_tokens = false;
    for prelude in blocks {
        let lower = prelude.to_ascii_lowercase();
        if lower.starts_with("@media") {
            let compact: String = lower.split_whitespace().collect();
            if compact.contains("prefers-color-scheme:dark") {
                mode = Some("Dark".to_owned());
            } else if !compact.contains("prefers-color-scheme:light") {
                // Values for some screen sizes are not tokens.
                return None;
            }
            rules.push((*prelude).to_owned());
        } else if lower.starts_with("@theme") {
            holds_tokens = true;
            rules.push((*prelude).to_owned());
        } else if prelude.starts_with('@') {
            // Layers and feature queries do not change what a value is for.
            if !lower.starts_with("@layer") && !lower.starts_with("@supports") {
                return None;
            }
        } else {
            let (theme, selector) = prelude
                .split(',')
                .find_map(|part| theme_of(part.trim()).map(|theme| (theme, part.trim())))?;
            mode = theme.or(mode);
            holds_tokens = true;
            rules.push(selector.to_owned());
        }
    }
    holds_tokens.then_some((mode, rules))
}

/// Whether `selector` is one a theme's tokens are declared on, and which
/// mode it is for.
fn theme_of(selector: &str) -> Option<Option<String>> {
    let rest = selector
        .strip_prefix(":root")
        .or_else(|| selector.strip_prefix("html"))
        .or_else(|| selector.strip_prefix(":host"))
        .unwrap_or(selector);
    if rest.is_empty() || rest == "*" || rest == "body" {
        return Some(None);
    }
    if let Some(class) = rest.strip_prefix('.') {
        let name = class.strip_prefix("theme-").unwrap_or(class);
        let theme = class.starts_with("theme-") || matches!(class, "dark" | "light");
        return (theme && plain(name)).then(|| Some(capitalized(name)));
    }
    let attribute = rest.strip_prefix('[')?.strip_suffix(']')?;
    let (attribute, value) = attribute.split_once('=')?;
    let name = value.trim_matches(['"', '\'']);
    (matches!(attribute, "data-theme" | "data-mode") && plain(name))
        .then(|| Some(capitalized(name)))
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_alphanumeric() || matches!(character, '-' | '_'))
}

fn capitalized(name: &str) -> String {
    let mut characters = name.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + characters.as_str()
    })
}

fn read_css(css: &str) -> TokenFile {
    let mut file = TokenFile::default();
    for declaration in declarations(css) {
        let raw = &css[declaration.value.clone()];
        match css_value(raw) {
            Some(value) => file.tokens.push(Token {
                name: declaration.property.trim_start_matches('-').to_owned(),
                mode: declaration.mode,
                value,
            }),
            None => file.skipped.push(format!(
                "{}: `{raw}` is not a color, number or text",
                declaration.property
            )),
        }
    }
    file
}

/// The value of a custom property, or `None` for what a variable cannot
/// hold (shadows, `calc()`, gradients).
fn css_value(raw: &str) -> Option<TokenValue> {
    let raw = raw.trim().trim_end_matches("!important").trim();
    if raw.is_empty() || matches!(raw, "initial" | "inherit" | "unset") {
        return None;
    }
    if let Some(inner) = raw
        .strip_prefix("var(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let target = inner.split(',').next().unwrap_or_default().trim();
        return target
            .starts_with("--")
            .then(|| TokenValue::Alias(key(target)));
    }
    if let Some(color) = css_color_value(raw) {
        return Some(TokenValue::Color(color));
    }
    if let Some((value, unit)) = dimension(raw) {
        let scale = if unit == "rem" || unit == "em" {
            REM
        } else {
            1.0
        };
        return Some(TokenValue::Number(value * scale));
    }
    match raw {
        "true" => return Some(TokenValue::Flag(true)),
        "false" => return Some(TokenValue::Flag(false)),
        _ => {}
    }
    let quoted = |quote: char| {
        raw.strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
            .filter(|inner| !inner.contains(quote))
    };
    if let Some(inner) = quoted('"').or_else(|| quoted('\'')) {
        return Some(TokenValue::Text(inner.to_owned()));
    }
    // A word, or a list of font families.
    (!raw.contains('(') && (plain(raw) || raw.contains(',')))
        .then(|| TokenValue::Text(raw.to_owned()))
}

/// A number and its unit: `px`, `rem`, `em` or none.
fn dimension(raw: &str) -> Option<(f64, &str)> {
    let unit_at = ["rem", "px", "em"]
        .iter()
        .find(|unit| raw.ends_with(**unit))
        .map_or(raw.len(), |unit| raw.len() - unit.len());
    let (value, unit) = raw.split_at(unit_at);
    let value: f64 = value.parse().ok()?;
    value.is_finite().then_some((value, unit))
}

/// A color in hex, `rgb()`, `hsl()`, `oklab()`, `oklch()` or one of the
/// names token files use.
fn css_color_value(raw: &str) -> Option<Color> {
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "white" => return Some(Color::WHITE),
        "black" => return Some(Color::BLACK),
        "transparent" => return Some(Color::TRANSPARENT),
        _ => {}
    }
    if lower.starts_with('#') {
        return Color::from_hex(&lower);
    }
    let (function, rest) = lower.split_once('(')?;
    let parts: Vec<&str> = rest
        .strip_suffix(')')?
        .split([' ', ',', '/'])
        .filter(|part| !part.is_empty())
        .collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    // A percentage is of `full`.
    let part = |index: usize, full: f64| -> Option<f64> {
        let part = parts[index].trim_end_matches("deg");
        match part.strip_suffix('%') {
            Some(percent) => Some(percent.parse::<f64>().ok()? / 100.0 * full),
            None if part == "none" => Some(0.0),
            None => part.parse().ok(),
        }
    };
    let alpha = if parts.len() == 4 { part(3, 1.0)? } else { 1.0 };
    let [r, g, b] = match function {
        "rgb" | "rgba" => [
            part(0, 255.0)? / 255.0,
            part(1, 255.0)? / 255.0,
            part(2, 255.0)? / 255.0,
        ],
        "hsl" | "hsla" => hsl(part(0, 360.0)?, part(1, 1.0)?, part(2, 1.0)?),
        "oklab" => oklab(part(0, 1.0)?, part(1, 0.4)?, part(2, 0.4)?),
        "oklch" => {
            let (chroma, hue) = (part(1, 0.4)?, part(2, 360.0)?.to_radians());
            oklab(part(0, 1.0)?, chroma * hue.cos(), chroma * hue.sin())
        }
        _ => return None,
    };
    let byte = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Color::rgba(byte(r), byte(g), byte(b), byte(alpha)))
}

/// sRGB from hue in degrees, saturation and lightness from 0 to 1.
fn hsl(hue: f64, saturation: f64, lightness: f64) -> [f64; 3] {
    let amplitude = saturation * lightness.min(1.0 - lightness);
    [0.0, 8.0, 4.0].map(|offset| {
        let turn = (offset + hue / 30.0).rem_euclid(12.0);
        lightness - amplitude * (turn - 3.0).min(9.0 - turn).clamp(-1.0, 1.0)
    })
}

/// sRGB from OKLab (Björn Ottosson's matrices).
fn oklab(lightness: f64, a: f64, b: f64) -> [f64; 3] {
    let l = (lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (lightness - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ]
    .map(|linear| {
        if linear <= 0.003_130_8 {
            12.92 * linear
        } else {
            1.055 * linear.powf(1.0 / 2.4) - 0.055
        }
    })
}

/// A variable as a token file writes it.
struct Exported<'a> {
    /// The name, with the collection's in front where two would collide.
    name: String,
    variable: &'a Variable,
    /// The default value, then each other mode whose value differs from it.
    values: Vec<(Option<&'a str>, TokenValue)>,
}

/// The file's variables, in the order their collections list them.
fn exported(document: &Document) -> Vec<Exported<'_>> {
    let library = document.library();
    let mut named: HashMap<VariableId, String> = HashMap::new();
    let mut taken: HashMap<String, VariableId> = HashMap::new();
    let mut all: Vec<(VariableId, CollectionId, &Variable)> = Vec::new();
    for (collection, details) in library.collections() {
        for (id, variable) in library.variables(collection) {
            let mut name = variable.name.clone();
            if taken.contains_key(&key(&name)) {
                name = format!("{}/{name}", details.name);
            }
            taken.insert(key(&name), id);
            named.insert(id, name);
            all.push((id, collection, variable));
        }
    }
    all.into_iter()
        .filter_map(|(id, collection, variable)| {
            let modes = &library.collection(collection)?.modes;
            let value_in = |mode: ModeId| {
                Some(match variable.values.get(&mode)? {
                    VariableValue::Color(color) => TokenValue::Color(*color),
                    VariableValue::Number(value) => TokenValue::Number(*value),
                    VariableValue::String(text) => TokenValue::Text(text.clone()),
                    VariableValue::Boolean(flag) => TokenValue::Flag(*flag),
                    VariableValue::Alias(target) => TokenValue::Alias(key(named.get(target)?)),
                })
            };
            let (first, others) = modes.split_first()?;
            let default = value_in(first.id)?;
            let mut values = vec![(None, default.clone())];
            values.extend(others.iter().filter_map(|mode| {
                let value = value_in(mode.id)?;
                (value != default).then_some((Some(mode.name.as_str()), value))
            }));
            Some(Exported {
                name: named[&id].clone(),
                variable,
                values,
            })
        })
        .collect()
}

/// Whether a number named `name` is a plain number rather than a length.
fn unitless(name: &str) -> bool {
    let name = name.to_lowercase();
    [
        "weight", "opacity", "z-index", "zindex", "column", "count", "ratio",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// A value in CSS. `written` is what the file says now, whose unit a new
/// number keeps.
fn css_text(value: &TokenValue, name: &str, written: Option<&str>) -> String {
    match value {
        TokenValue::Color(color) => css_color(*color, 1.0),
        TokenValue::Number(value) => match written.and_then(dimension) {
            Some((_, unit @ ("rem" | "em"))) => format!("{}{unit}", number(value / REM)),
            Some((_, unit)) if unit.is_empty() && written != Some("0") => number(*value),
            Some((_, "px")) => format!("{}px", number(*value)),
            _ if unitless(name) => number(*value),
            _ => format!("{}px", number(*value)),
        },
        TokenValue::Text(text) => {
            if text.contains(',') || plain(text) {
                text.clone()
            } else {
                format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
            }
        }
        TokenValue::Flag(flag) => flag.to_string(),
        TokenValue::Alias(target) => format!("var({target})"),
    }
}

/// The variables as CSS. With `base`, that text with the values that differ
/// replaced, and variables it does not have added at its end.
pub(crate) fn write_css(document: &Document, base: Option<&str>) -> String {
    let base = base.unwrap_or_default();
    let written = declarations(base);
    let mut replaced: Vec<(Range<usize>, String)> = Vec::new();
    // By the rules they go in: the declarations `base` lacks.
    let mut missing: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for exported in exported(document) {
        let property = key(&exported.name);
        let default = &exported.values[0].1;
        for declaration in written.iter().filter(|each| each.property == property) {
            // A mode whose value is the default's is not listed, but the base
            // may still say otherwise.
            let value = exported
                .values
                .iter()
                .find(|(mode, _)| same_mode(*mode, declaration.mode.as_deref()))
                .map(|(_, value)| value)
                .or_else(|| {
                    has_mode(document, &exported, declaration.mode.as_deref()).then_some(default)
                });
            let Some(value) = value else {
                continue;
            };
            let current = &base[declaration.value.clone()];
            if !css_value(current).is_some_and(|current| current.matches(value)) {
                replaced.push((
                    declaration.value.clone(),
                    css_text(value, &exported.name, Some(current)),
                ));
            }
        }
        for (mode, value) in &exported.values {
            let there = written
                .iter()
                .any(|each| each.property == property && same_mode(*mode, each.mode.as_deref()));
            if there {
                continue;
            }
            // Beside the file's other values of this mode, if it has any:
            // in `:root` before a theme block of the same mode.
            let mut beside = written
                .iter()
                .filter(|each| same_mode(*mode, each.mode.as_deref()));
            let rules = beside
                .clone()
                .find(|each| each.rules.iter().any(|rule| rule == ":root"))
                .or_else(|| beside.next())
                .map(|each| each.rules.clone())
                .unwrap_or_else(|| match mode {
                    None => vec![":root".to_owned()],
                    Some(mode) => vec![format!(
                        "[data-theme=\"{}\"]",
                        key(mode).trim_start_matches('-')
                    )],
                });
            let line = format!("{property}: {};", css_text(value, &exported.name, None));
            match missing.iter_mut().find(|(known, _)| *known == rules) {
                Some((_, lines)) => lines.push(line),
                None => missing.push((rules, vec![line])),
            }
        }
    }
    let mut css = base.to_owned();
    replaced.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, value) in replaced {
        css.replace_range(range, &value);
    }
    for (rules, lines) in missing {
        if !css.is_empty() && !css.ends_with("\n\n") {
            css.push_str(if css.ends_with('\n') { "\n" } else { "\n\n" });
        }
        for (depth, rule) in rules.iter().enumerate() {
            let _ = writeln!(css, "{}{rule} {{", "  ".repeat(depth));
        }
        for line in lines {
            let _ = writeln!(css, "{}{line}", "  ".repeat(rules.len()));
        }
        for depth in (0..rules.len()).rev() {
            let _ = writeln!(css, "{}}}", "  ".repeat(depth));
        }
    }
    css
}

fn same_mode(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => key(a) == key(b),
        _ => false,
    }
}

/// Whether the variable's collection has the mode, default included.
fn has_mode(document: &Document, exported: &Exported, mode: Option<&str>) -> bool {
    let Some(mode) = mode else {
        return true;
    };
    document
        .library()
        .collection(exported.variable.collection)
        .is_some_and(|collection| {
            collection
                .modes
                .iter()
                .any(|each| same_mode(Some(&each.name), Some(mode)))
        })
}

/// The variables as design token JSON. Modes other than the default are
/// under `$extensions.misketch.modes`, which the format leaves to tools.
pub(crate) fn write_json(document: &Document) -> String {
    let tokens = exported(document);
    let paths: HashMap<String, String> = tokens
        .iter()
        .map(|token| (key(&token.name), token.name.replace('/', ".")))
        .collect();
    let json_value = |value: &TokenValue, name: &str| match value {
        TokenValue::Color(color) => json!(color.to_string().to_lowercase()),
        TokenValue::Number(value) if unitless(name) => json!(value),
        TokenValue::Number(value) => json!(format!("{}px", number(*value))),
        // A font stack is a list of families.
        TokenValue::Text(text) if name.to_lowercase().contains("font") && text.contains(',') => {
            json!(
                text.split(',')
                    .map(|family| family.trim().trim_matches(['"', '\'']))
                    .collect::<Vec<_>>()
            )
        }
        TokenValue::Text(text) => json!(text),
        TokenValue::Flag(flag) => json!(flag),
        TokenValue::Alias(target) => {
            json!(format!(
                "{{{}}}",
                paths.get(target).cloned().unwrap_or_default()
            ))
        }
    };
    let mut root = Map::new();
    for token in &tokens {
        let mut leaf = Map::new();
        let kind = match token.variable.kind {
            VariableKind::Color => Some("color"),
            VariableKind::Number if unitless(&token.name) => Some("number"),
            VariableKind::Number => Some("dimension"),
            VariableKind::String if token.name.to_lowercase().contains("font") => {
                Some("fontFamily")
            }
            VariableKind::String | VariableKind::Boolean => None,
        };
        if let Some(kind) = kind {
            leaf.insert("$type".into(), json!(kind));
        }
        leaf.insert("$value".into(), json_value(&token.values[0].1, &token.name));
        if !token.variable.description.is_empty() {
            leaf.insert("$description".into(), json!(token.variable.description));
        }
        if token.values.len() > 1 {
            let modes: Map<String, Value> = token.values[1..]
                .iter()
                .filter_map(|(mode, value)| {
                    Some(((*mode)?.to_owned(), json_value(value, &token.name)))
                })
                .collect();
            leaf.insert(
                "$extensions".into(),
                json!({ "misketch": { "modes": modes } }),
            );
        }
        insert(&mut root, &token.name.split('/').collect::<Vec<_>>(), leaf);
    }
    serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default() + "\n"
}

/// Puts `leaf` at `path`. A name that is both a token and a group keeps the
/// token under `DEFAULT` in the group.
fn insert(group: &mut Map<String, Value>, path: &[&str], leaf: Map<String, Value>) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    let entry = group
        .entry((*first).to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(inner) = entry else {
        return;
    };
    if rest.is_empty() {
        if inner.is_empty() {
            *inner = leaf;
        } else {
            inner.insert("DEFAULT".into(), Value::Object(leaf));
        }
        return;
    }
    if inner.contains_key("$value") {
        let token = std::mem::take(inner);
        inner.insert("DEFAULT".into(), Value::Object(token));
    }
    insert(inner, rest, leaf);
}

fn read_json(text: &str) -> Result<TokenFile, String> {
    let root: Map<String, Value> =
        serde_json::from_str(text).map_err(|error| format!("The JSON does not parse: {error}."))?;
    let mut file = TokenFile::default();
    read_group(&root, &mut Vec::new(), None, &mut file);
    Ok(file)
}

fn read_group(
    group: &Map<String, Value>,
    path: &mut Vec<String>,
    kind: Option<&str>,
    file: &mut TokenFile,
) {
    let kind = group.get("$type").and_then(Value::as_str).or(kind);
    if let Some(value) = group.get("$value") {
        let name = match path.split_last() {
            Some((last, rest)) if last == "DEFAULT" => rest.join("/"),
            _ => path.join("/"),
        };
        let modes = group
            .get("$extensions")
            .and_then(|extensions| extensions["misketch"]["modes"].as_object());
        let values = std::iter::once((None, value)).chain(
            modes
                .into_iter()
                .flatten()
                .map(|(mode, value)| (Some(mode.clone()), value)),
        );
        for (mode, value) in values {
            match json_token(value, kind) {
                Some(value) => file.tokens.push(Token {
                    name: name.clone(),
                    mode,
                    value,
                }),
                None => file
                    .skipped
                    .push(format!("{name}: `{value}` is not a color, number or text")),
            }
        }
        return;
    }
    for (name, child) in group {
        if let Value::Object(child) = child
            && !name.starts_with('$')
        {
            path.push(name.clone());
            read_group(child, path, kind, file);
            path.pop();
        }
    }
}

fn json_token(value: &Value, kind: Option<&str>) -> Option<TokenValue> {
    match value {
        Value::Number(value) => value.as_f64().map(TokenValue::Number),
        Value::Bool(flag) => Some(TokenValue::Flag(*flag)),
        Value::String(text) => {
            if let Some(path) = text
                .strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
            {
                return Some(TokenValue::Alias(key(&path.replace('.', "/"))));
            }
            match kind {
                Some("color") => css_color_value(text).map(TokenValue::Color),
                Some("dimension" | "number" | "fontWeight") => match css_value(text)? {
                    number @ TokenValue::Number(_) => Some(number),
                    _ => None,
                },
                Some("fontFamily" | "string") => Some(TokenValue::Text(text.clone())),
                _ => css_value(text).or_else(|| Some(TokenValue::Text(text.clone()))),
            }
        }
        // A list of font families, most wanted first.
        Value::Array(families) if kind == Some("fontFamily") => {
            let families: Option<Vec<&str>> = families.iter().map(Value::as_str).collect();
            Some(TokenValue::Text(families?.join(", ")))
        }
        Value::Object(object) if kind == Some("color") => {
            if let Some(hex) = object.get("hex").and_then(Value::as_str) {
                return Color::from_hex(hex).map(TokenValue::Color);
            }
            let components = object.get("components")?.as_array()?;
            let byte = |index: usize| {
                let value = components.get(index)?.as_f64()?;
                Some((value.clamp(0.0, 1.0) * 255.0).round() as u8)
            };
            let srgb = object.get("colorSpace").and_then(Value::as_str) == Some("srgb");
            srgb.then_some(())?;
            Some(TokenValue::Color(Color::rgb(byte(0)?, byte(1)?, byte(2)?)))
        }
        Value::Object(object) => {
            let value = object.get("value")?.as_f64()?;
            let scale = if object.get("unit").and_then(Value::as_str) == Some("rem") {
                REM
            } else {
                1.0
            };
            Some(TokenValue::Number(value * scale))
        }
        Value::Array(_) | Value::Null => None,
    }
}
