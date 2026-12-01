//! Text content and typography.

use misketch_core::text::{FontAxis, FontFeature, LeadingTrim, ListKind, ListStyle, Mixed, fonts};
use misketch_core::{
    NodeId, NodeKind, TextAlign, TextAutoResize, TextDecoration, TextVerticalAlign,
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::update_targets;
use crate::properties::{PaintInput, TextStyleArgs, paints};
use crate::registry::Registry;
use crate::text_index::{byte_offset, character_index};
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<TextSetCharacters>();
    registry.add::<TextReplace>();
    registry.add::<TextSetStyle>();
    registry.add::<TextSetAlign>();
    registry.add::<TextSetAutoResize>();
    registry.add::<TextToggle>();
    registry.add::<TextAdjustFontSize>();
    registry.add::<TextSetList>();
    registry.add::<TextChangeListLevel>();
    registry.add::<TextSetLink>();
    registry.add::<TextSetParagraphOptions>();
    registry.add::<TextParagraphs>();
    registry.add::<TextFontFeatures>();
    registry.add::<TextFontAxes>();
}

/// The text layers among the targets.
///
/// # Errors
///
/// Fails if none of the targets is a text layer.
fn text_layers(context: &Context, targets: &Targets) -> Result<Targets, CommandError> {
    let layers = context.targets(targets)?;
    let document = context.document();
    let texts: Vec<_> = layers
        .into_iter()
        .filter(|id| {
            document
                .node(*id)
                .is_some_and(|node| node.kind == NodeKind::Text)
        })
        .collect();
    if texts.is_empty() {
        return Err(CommandError::failed(
            "None of these layers is a text layer. Select text layers or pass their ids.",
        ));
    }
    Ok(Targets::layers(texts))
}

/// Replaces the text of text layers.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TextSetCharacters {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The new text. `\n` starts a new paragraph.
    pub characters: String,
}

impl Command for TextSetCharacters {
    type Output = ();
    const ID: &'static str = "text.set_characters";
    const LABEL: &'static str = "Replace text";
    const DESCRIPTION: &'static str = "Replaces the whole text of text layers, keeping the layer's base style and dropping range styles. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        update_targets(context, &texts, |node| {
            node.text.characters.clone_from(&self.characters);
            node.text.spans.clear();
        })?;
        Ok(())
    }
}

/// Replaces a range of a text layer's characters.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct TextReplace {
    /// The text layer to edit.
    pub layer: NodeId,
    /// First character to replace: a character index (Unicode scalar
    /// values, not bytes), from 0.
    pub start: usize,
    /// One past the last character to replace; equal to `start` to insert.
    pub end: usize,
    /// The text to put there; empty to delete the range.
    pub characters: String,
}

/// Where replaced text ended up, in character indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TextRange {
    /// First character of the new text.
    pub start: usize,
    /// One past its last character: the caret position after typing.
    pub end: usize,
}

impl Command for TextReplace {
    type Output = TextRange;
    const ID: &'static str = "text.replace";
    const LABEL: &'static str = "Type text";
    const DESCRIPTION: &'static str = "Replaces the characters from `start` to `end` of a text layer (insert with start = end, delete with empty characters); inserted text takes the style of the text it replaces or follows, and other range styles stay. Returns the new text's range in character indices.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;

    fn run(self, context: &mut Context) -> Result<TextRange, CommandError> {
        let texts = text_layers(context, &Targets::layers([self.layer]))?;
        let mut range = None;
        update_targets(context, &texts, |node| {
            let text = &mut node.text;
            let start = byte_offset(&text.characters, self.start);
            let end = byte_offset(&text.characters, self.end.max(self.start));
            let inserted = text.replace(start..end, &self.characters);
            range = Some(TextRange {
                start: character_index(&text.characters, inserted.start),
                end: character_index(&text.characters, inserted.end),
            });
        })?;
        range.ok_or_else(|| CommandError::failed("The text could not be edited."))
    }
}

/// Styles text, whole or a range.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TextSetStyle {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// First character to style: a character index (Unicode scalar values,
    /// not bytes), from 0. Omit `start` and `end`
    /// to style the whole text.
    pub start: Option<usize>,
    /// One past the last character to style. Defaults to the end.
    pub end: Option<usize>,
    /// The styling to apply; omitted fields keep their value.
    #[serde(flatten)]
    pub style: TextStyleArgs,
    /// Text color for the range, as paints. Omit to keep.
    pub fills: Option<Vec<PaintInput>>,
}

impl Command for TextSetStyle {
    type Output = ();
    const ID: &'static str = "text.set_style";
    const LABEL: &'static str = "Set text style";
    const DESCRIPTION: &'static str = "Sets font family, weight, size, line height, letter spacing, paragraph spacing, decoration, case and color of text layers, for the whole text or a character range. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        let fills = self.fills.as_deref().map(paints);
        let whole = self.start.unwrap_or(0) == 0 && self.end.is_none();
        update_targets(context, &texts, |node| {
            let text = &mut node.text;
            let range = if whole {
                0..text.characters.len()
            } else {
                let start = byte_offset(&text.characters, self.start.unwrap_or(0));
                let end = self.end.map_or(text.characters.len(), |end| {
                    byte_offset(&text.characters, end)
                });
                start..end.max(start)
            };
            text.update_style(range.clone(), |style| self.style.apply(style));
            match &fills {
                // The whole text's color is the layer's fills.
                Some(fills) if whole => {
                    text.set_fills(range, None);
                    node.fills.clone_from(fills);
                }
                Some(fills) => text.set_fills(range, Some(fills.clone())),
                None => {}
            }
        })?;
        Ok(())
    }
}

/// Aligns text inside its box.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TextSetAlign {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `left`, `center`, `right` or `justified`. Omit to keep.
    pub horizontal: Option<TextAlign>,
    /// `top`, `center` or `bottom`. Omit to keep.
    pub vertical: Option<TextVerticalAlign>,
}

impl Command for TextSetAlign {
    type Output = ();
    const ID: &'static str = "text.set_align";
    const LABEL: &'static str = "Align text";
    const DESCRIPTION: &'static str = "Sets horizontal and/or vertical alignment of text inside text layers' boxes. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [crate::Shortcut] = &[
        crate::Shortcut::with("cmd-alt-l", r#"{"horizontal":"left"}"#),
        crate::Shortcut::with("cmd-alt-t", r#"{"horizontal":"center"}"#),
        crate::Shortcut::with("cmd-alt-r", r#"{"horizontal":"right"}"#),
        crate::Shortcut::with("cmd-alt-j", r#"{"horizontal":"justified"}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        update_targets(context, &texts, |node| {
            if let Some(horizontal) = self.horizontal {
                node.text.align = horizontal;
            }
            if let Some(vertical) = self.vertical {
                node.text.vertical_align = vertical;
            }
        })?;
        Ok(())
    }
}

/// Sets how text boxes follow their content.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct TextSetAutoResize {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `width_and_height` (grow to fit, no wrapping), `height` (fixed
    /// width, wrap and grow down) or `fixed`.
    pub auto_resize: TextAutoResize,
}

impl Command for TextSetAutoResize {
    type Output = ();
    const ID: &'static str = "text.set_auto_resize";
    const LABEL: &'static str = "Set text resizing";
    const DESCRIPTION: &'static str = "Sets whether text layers grow to fit their text, wrap at a fixed width, or keep a fixed box. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        update_targets(context, &texts, |node| {
            node.text.auto_resize = self.auto_resize
        })?;
        Ok(())
    }
}

/// The range of `text` that character indices `start`..`end` cover, in
/// bytes; the whole text when both are omitted.
fn byte_range(text: &str, start: Option<usize>, end: Option<usize>) -> std::ops::Range<usize> {
    let start = byte_offset(text, start.unwrap_or(0));
    let end = end.map_or(text.len(), |end| byte_offset(text, end));
    start..end.max(start)
}

/// A style a text toggle turns on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextToggleStyle {
    /// Weight 700, or back to 400.
    Bold,
    /// The italic face.
    Italic,
    /// An underline.
    Underline,
    /// A line through.
    Strikethrough,
}

/// Toggles bold, italic, underline or strikethrough.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct TextToggle {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// What to toggle.
    pub property: TextToggleStyle,
    /// First character of the range (character index, not bytes). Omit
    /// `start` and `end` for the whole text.
    pub start: Option<usize>,
    /// One past the last character. Defaults to the end.
    pub end: Option<usize>,
}

impl Command for TextToggle {
    type Output = ();
    const ID: &'static str = "text.toggle";
    const LABEL: &'static str = "Toggle text style";
    const DESCRIPTION: &'static str = "Turns bold, italic, underline or strikethrough on for a text range (or whole layers), or off if the whole range already has it. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [crate::Shortcut] = &[
        crate::Shortcut::with("cmd-b", r#"{"property":"bold"}"#),
        crate::Shortcut::with("cmd-i", r#"{"property":"italic"}"#),
        crate::Shortcut::with("cmd-u", r#"{"property":"underline"}"#),
        crate::Shortcut::with("cmd-shift-x", r#"{"property":"strikethrough"}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        update_targets(context, &texts, |node| {
            let text = &mut node.text;
            let range = byte_range(&text.characters, self.start, self.end);
            let current = text.style_in(range.clone());
            let decoration = |wanted| match current.decoration {
                Mixed::Same(decoration) if decoration == wanted => TextDecoration::None,
                _ => wanted,
            };
            match self.property {
                TextToggleStyle::Bold => {
                    let weight = match current.font_weight {
                        Mixed::Same(weight) if weight >= 600 => 400,
                        _ => 700,
                    };
                    text.update_style(range, |style| style.font_weight = weight);
                }
                TextToggleStyle::Italic => {
                    let italic = current.italic != Mixed::Same(true);
                    text.update_style(range, |style| style.italic = italic);
                }
                TextToggleStyle::Underline => {
                    let value = decoration(TextDecoration::Underline);
                    text.update_style(range, |style| style.decoration = value);
                }
                TextToggleStyle::Strikethrough => {
                    let value = decoration(TextDecoration::Strikethrough);
                    text.update_style(range, |style| style.decoration = value);
                }
            }
        })?;
        Ok(())
    }
}

/// Makes text bigger or smaller.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct TextAdjustFontSize {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Pixels to add to every font size in the range; negative shrinks.
    pub delta: f64,
    /// First character of the range (character index). Omit `start` and
    /// `end` for the whole text.
    pub start: Option<usize>,
    /// One past the last character. Defaults to the end.
    pub end: Option<usize>,
}

impl Command for TextAdjustFontSize {
    type Output = ();
    const ID: &'static str = "text.adjust_font_size";
    const LABEL: &'static str = "Step font size";
    const DESCRIPTION: &'static str = "Adds `delta` pixels to every font size in a text range or whole layers (never below 1px), keeping mixed sizes mixed. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;
    const SHORTCUTS: &'static [crate::Shortcut] = &[
        crate::Shortcut::with("cmd-shift-.", r#"{"delta":1}"#),
        crate::Shortcut::with("cmd-shift-,", r#"{"delta":-1}"#),
    ];

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        update_targets(context, &texts, |node| {
            let text = &mut node.text;
            let range = byte_range(&text.characters, self.start, self.end);
            text.update_style(range, |style| {
                style.font_size = (style.font_size + self.delta).max(1.0);
            });
        })?;
        Ok(())
    }
}

/// Turns paragraphs into list items, or back into plain paragraphs.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TextSetList {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// `bulleted` or `numbered`; `null` makes the paragraphs plain again.
    pub kind: Option<ListKind>,
    /// A character index (not bytes) in the first paragraph to change. Omit
    /// `start` and `end` for every paragraph.
    pub start: Option<usize>,
    /// A character index in the last paragraph to change. Defaults to the
    /// end.
    pub end: Option<usize>,
}

impl Command for TextSetList {
    type Output = ();
    const ID: &'static str = "text.set_list";
    const LABEL: &'static str = "Set list";
    const DESCRIPTION: &'static str = "Makes every paragraph touched by a character range (or all paragraphs of the layers) a bulleted or numbered list item, keeping each item's nesting level, or with kind null a plain paragraph again. Numbers count consecutive items per level. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        update_targets(context, &texts, |node| {
            let range = byte_range(&node.text.characters, self.start, self.end);
            node.text.set_list(range, self.kind);
        })?;
        Ok(())
    }
}

/// Indents or outdents list items.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct TextChangeListLevel {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Levels to add: 1 nests one level deeper (Tab), -1 one level out
    /// (Shift-Tab). The level stays between 0 and 8.
    pub delta: i32,
    /// A character index in the first paragraph to change. Omit `start`
    /// and `end` for every paragraph.
    pub start: Option<usize>,
    /// A character index in the last paragraph to change. Defaults to the
    /// end.
    pub end: Option<usize>,
}

impl Command for TextChangeListLevel {
    type Output = ();
    const ID: &'static str = "text.change_list_level";
    const LABEL: &'static str = "Change list level";
    const DESCRIPTION: &'static str = "Nests the list items touched by a character range deeper (delta 1) or less deep (delta -1), between level 0 and 8; plain paragraphs are left alone. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        update_targets(context, &texts, |node| {
            let range = byte_range(&node.text.characters, self.start, self.end);
            node.text.change_list_level(range, self.delta);
        })?;
        Ok(())
    }
}

/// Links a range of text to a URL, or removes the link.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TextSetLink {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// The URL to link to; `null` removes links from the range.
    pub url: Option<String>,
    /// First character of the range (character index). Omit `start` and
    /// `end` for the whole text.
    pub start: Option<usize>,
    /// One past the last character. Defaults to the end.
    pub end: Option<usize>,
}

impl Command for TextSetLink {
    type Output = ();
    const ID: &'static str = "text.set_link";
    const LABEL: &'static str = "Set link";
    const DESCRIPTION: &'static str = "Links a character range (or whole text layers) to a URL, or with url null removes the link. A link keeps the range's own style; underline or color it with text.set_style. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        let url = self.url.filter(|url| !url.trim().is_empty());
        update_targets(context, &texts, |node| {
            let range = byte_range(&node.text.characters, self.start, self.end);
            node.text.set_link(range, url.clone());
        })?;
        Ok(())
    }
}

/// Layer-wide paragraph settings.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TextSetParagraphOptions {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// Let opening quotes, brackets and dashes hang into the left margin.
    /// Omit to keep.
    pub hanging_punctuation: Option<bool>,
    /// Let list markers hang into the margin so list text aligns with plain
    /// paragraphs. Omit to keep.
    pub hanging_list: Option<bool>,
    /// `none` (full line boxes) or `cap_height` (from the first line's cap
    /// height to the last baseline, Figma's vertical trim). Omit to keep.
    pub leading_trim: Option<LeadingTrim>,
}

impl Command for TextSetParagraphOptions {
    type Output = ();
    const ID: &'static str = "text.set_paragraph_options";
    const LABEL: &'static str = "Set paragraph options";
    const DESCRIPTION: &'static str = "Sets hanging punctuation, hanging list markers and vertical trim (leading trim) of text layers. Returns nothing.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Edit;
    const NEEDS_SELECTION: bool = true;

    fn run(self, context: &mut Context) -> Result<(), CommandError> {
        let texts = text_layers(context, &self.layers)?;
        update_targets(context, &texts, |node| {
            if let Some(hanging) = self.hanging_punctuation {
                node.text.hanging_punctuation = hanging;
            }
            if let Some(hanging) = self.hanging_list {
                node.text.hanging_list = hanging;
            }
            if let Some(trim) = self.leading_trim {
                node.text.leading_trim = trim;
            }
        })?;
        Ok(())
    }
}

/// Lists a text layer's paragraphs.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct TextParagraphs {
    /// The text layer to read.
    pub layer: NodeId,
}

/// One paragraph, in character indices.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ParagraphInfo {
    /// First character of the paragraph.
    pub start: usize,
    /// One past its last character, before the line break.
    pub end: usize,
    /// Its list settings (`kind` and nesting `level`), or null.
    pub list: Option<ListStyle>,
    /// The link at the paragraph's first character, if any.
    pub link: Option<String>,
}

impl Command for TextParagraphs {
    type Output = Vec<ParagraphInfo>;
    const ID: &'static str = "text.paragraphs";
    const LABEL: &'static str = "List paragraphs";
    const DESCRIPTION: &'static str = "Returns a text layer's paragraphs with their character ranges (indices, not bytes), list settings and the link at their start.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, context: &mut Context) -> Result<Vec<ParagraphInfo>, CommandError> {
        text_layers(context, &Targets::layers([self.layer]))?;
        let document = context.document();
        let text = &document
            .node(self.layer)
            .ok_or_else(|| CommandError::failed("The text layer no longer exists."))?
            .text;
        Ok(text
            .paragraphs()
            .into_iter()
            .map(|paragraph| ParagraphInfo {
                start: character_index(&text.characters, paragraph.range.start),
                end: character_index(&text.characters, paragraph.range.end),
                list: paragraph.list,
                link: text.link_at(paragraph.range.start).map(str::to_owned),
            })
            .collect())
    }
}

/// Lists the OpenType features a font offers.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct TextFontFeatures {
    /// Font family, such as `Inter`. Missing families answer for the
    /// default family.
    pub family: String,
    /// Weight of the face to ask about. Defaults to 400.
    pub weight: Option<u16>,
    /// Ask about the italic face. Defaults to false.
    #[serde(default)]
    pub italic: bool,
}

/// The features a face offers.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct FontFeatures {
    /// Feature tags the face supports, as accepted by `features` in
    /// `text.set_style`.
    pub features: Vec<FontFeature>,
    /// Whether the face has real small capitals (`small_caps` and
    /// `all_small_caps` cases).
    pub small_caps: bool,
}

impl Command for TextFontFeatures {
    type Output = FontFeatures;
    const ID: &'static str = "text.font_features";
    const LABEL: &'static str = "List font features";
    const DESCRIPTION: &'static str = "Returns the OpenType features (tags such as tnum, frac, zero, ss01) a font face offers, and whether it has small capitals.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, _context: &mut Context) -> Result<FontFeatures, CommandError> {
        let weight = self.weight.unwrap_or(400);
        Ok(FontFeatures {
            features: fonts::features(&self.family, weight, self.italic),
            small_caps: fonts::has_small_caps(&self.family, weight, self.italic),
        })
    }
}

/// Lists a font family's variable axes.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct TextFontAxes {
    /// Font family, such as `Roboto Flex`. Missing families answer for the
    /// default family.
    pub family: String,
}

impl Command for TextFontAxes {
    type Output = Vec<FontAxis>;
    const ID: &'static str = "text.font_axes";
    const LABEL: &'static str = "List font axes";
    const DESCRIPTION: &'static str = "Returns the variable axes of a font family (tag, name, min, default, max), for `variations` in text.set_style. Empty for families without variable fonts.";
    const CATEGORY: Category = Category::Text;
    const KIND: CommandKind = CommandKind::Query;

    fn run(self, _context: &mut Context) -> Result<Vec<FontAxis>, CommandError> {
        Ok(fonts::axes(&self.family))
    }
}
