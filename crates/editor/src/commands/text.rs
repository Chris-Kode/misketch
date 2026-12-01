//! Text content and typography.

use std::ops::Range;

use misketch_core::{
    NodeKind, Paint, TextAlign, TextAutoResize, TextData, TextSpan, TextStyle, TextVerticalAlign,
};
use schemars::JsonSchema;
use serde::Deserialize;

use super::shared::update_targets;
use crate::properties::{PaintInput, TextStyleArgs, paints};
use crate::registry::Registry;
use crate::{Category, Command, CommandError, CommandKind, Context, Targets};

pub(super) fn register(registry: &mut Registry) {
    registry.add::<TextSetCharacters>();
    registry.add::<TextSetStyle>();
    registry.add::<TextSetAlign>();
    registry.add::<TextSetAutoResize>();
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
    const LABEL: &'static str = "Edit text";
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

/// Styles text, whole or a range.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct TextSetStyle {
    /// Text layers to change. Omit to use the selection.
    #[serde(default)]
    pub layers: Targets,
    /// First character to style, counting from 0. Omit `start` and `end`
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
            if whole {
                self.style.apply(&mut node.text.style);
                for span in &mut node.text.spans {
                    self.style.apply(&mut span.style);
                }
                if let Some(fills) = &fills {
                    node.fills.clone_from(fills);
                    for span in &mut node.text.spans {
                        span.fills = None;
                    }
                }
            } else {
                let characters = &node.text.characters;
                let start = byte_index(characters, self.start.unwrap_or(0));
                let end = self
                    .end
                    .map_or(characters.len(), |end| byte_index(characters, end));
                style_range(
                    &mut node.text,
                    start..end.max(start),
                    &self.style,
                    fills.as_ref(),
                );
            }
        })?;
        Ok(())
    }
}

/// The byte offset of the character at `index`, or the text's length.
fn byte_index(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Applies `style` (and `fills`) to the bytes in `range`, splitting and
/// merging spans so they stay ordered, non-overlapping and minimal.
fn style_range(
    text: &mut TextData,
    range: Range<usize>,
    style: &TextStyleArgs,
    fills: Option<&Vec<Paint>>,
) {
    if range.is_empty() {
        return;
    }
    let length = text.characters.len();
    let mut cuts = vec![0, length, range.start.min(length), range.end.min(length)];
    for span in &text.spans {
        cuts.push(span.start.min(length));
        cuts.push(span.end.min(length));
    }
    cuts.sort_unstable();
    cuts.dedup();

    let base = (text.style.clone(), None::<Vec<Paint>>);
    let mut segments: Vec<(Range<usize>, TextStyle, Option<Vec<Paint>>)> = Vec::new();
    for pair in cuts.windows(2) {
        let segment = pair[0]..pair[1];
        let (mut segment_style, mut segment_fills) = text
            .spans
            .iter()
            .find(|span| span.start <= segment.start && segment.start < span.end)
            .map_or_else(
                || base.clone(),
                |span| (span.style.clone(), span.fills.clone()),
            );
        if range.start <= segment.start && segment.end <= range.end {
            style.apply(&mut segment_style);
            if let Some(fills) = fills {
                segment_fills = Some(fills.clone());
            }
        }
        if (segment_style.clone(), segment_fills.clone()) == base {
            continue;
        }
        match segments.last_mut() {
            Some((previous, previous_style, previous_fills))
                if previous.end == segment.start
                    && *previous_style == segment_style
                    && *previous_fills == segment_fills =>
            {
                previous.end = segment.end;
            }
            _ => segments.push((segment, segment_style, segment_fills)),
        }
    }
    text.spans = segments
        .into_iter()
        .map(|(range, style, fills)| TextSpan {
            start: range.start,
            end: range.end,
            style,
            fills,
        })
        .collect();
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
