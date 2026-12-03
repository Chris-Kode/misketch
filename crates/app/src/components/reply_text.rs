//! Claude's reply with its light formatting (DESIGN.md §8, *Open thread*):
//! paragraphs, bulleted and numbered lists, bold and inline code. Anything
//! else shows as written. The text takes the type style and color of the box
//! around it.

use std::ops::Range;

use gpui::{
    App, ElementId, Font, FontWeight, IntoElement, RenderOnce, SharedString, Window, div,
    prelude::*,
};

use super::{RichText, Span};
use crate::theme::{Theme, TypeStyle, metrics};

/// A reply, formatted.
#[derive(IntoElement)]
pub struct ReplyText {
    id: ElementId,
    source: SharedString,
}

impl ReplyText {
    /// `source`, a reply as Claude wrote it.
    pub fn new(id: impl Into<ElementId>, source: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            source: source.into(),
        }
    }
}

impl RenderOnce for ReplyText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let marker_color = Theme::of(cx).colors().text_2;
        let base = window.text_style().font();
        let mut index = 0;
        let mut text = |line: &str| {
            index += 1;
            rich_text(index, line, &base)
        };
        let blocks = blocks(&self.source).into_iter().map(|block| match block {
            Block::Paragraph(lines) => text(&lines).into_any_element(),
            Block::List(items) => div()
                .flex()
                .flex_col()
                .gap(metrics::SPACE_1)
                .children(items.into_iter().map(|item| {
                    div()
                        .flex()
                        .gap(metrics::SPACE_1)
                        .child(
                            div()
                                .flex_none()
                                .min_w(metrics::ICON)
                                .text_color(marker_color)
                                .child(item.marker),
                        )
                        .child(div().flex_1().min_w_0().child(text(&item.text)))
                }))
                .into_any_element(),
        });
        div()
            .id(self.id)
            .flex()
            .flex_col()
            .min_w_0()
            .gap(metrics::SPACE_2)
            .children(blocks.collect::<Vec<_>>())
    }
}

/// `source` with its bold and inline code set apart.
fn rich_text(index: usize, source: &str, base: &Font) -> RichText {
    let code = TypeStyle::Code.font();
    let (text, marks) = inline(source);
    let spans = marks
        .into_iter()
        .map(|(range, mark)| match mark {
            Mark::Bold => Span {
                range,
                font: Some(Font {
                    weight: FontWeight::MEDIUM,
                    ..base.clone()
                }),
                ..Span::default()
            },
            Mark::Code => Span {
                range,
                font: Some(Font {
                    family: code.family.clone(),
                    features: code.features.clone(),
                    ..base.clone()
                }),
                filled: true,
                ..Span::default()
            },
        })
        .collect();
    RichText::new(("reply-block", index), text).spans(spans)
}

enum Block {
    /// Lines that belong together, with their breaks.
    Paragraph(String),
    List(Vec<Item>),
}

struct Item {
    marker: SharedString,
    text: String,
}

fn blocks(source: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut apart = true;
    for line in source.lines() {
        if line.trim().is_empty() {
            apart = true;
            continue;
        }
        let indented = line.starts_with(char::is_whitespace);
        match (list_item(line), blocks.last_mut()) {
            (Some(item), Some(Block::List(items))) => items.push(item),
            (Some(item), _) => blocks.push(Block::List(vec![item])),
            // An indented line goes on with the item above it.
            (None, Some(Block::List(items))) if indented && !apart => {
                if let Some(item) = items.last_mut() {
                    item.text.push(' ');
                    item.text.push_str(line.trim());
                }
            }
            (None, Some(Block::Paragraph(lines))) if !apart => {
                lines.push('\n');
                lines.push_str(line);
            }
            (None, _) => blocks.push(Block::Paragraph(line.to_owned())),
        }
        apart = false;
    }
    blocks
}

/// `line` as a list item: `- `, `* ` or `• ` bullets, `1. ` or `1) `
/// numbers.
fn list_item(line: &str) -> Option<Item> {
    let line = line.trim_start();
    let bullet = ["- ", "* ", "• "]
        .iter()
        .find_map(|bullet| line.strip_prefix(bullet));
    if let Some(text) = bullet {
        return Some(Item {
            marker: "•".into(),
            text: text.trim().to_owned(),
        });
    }
    let digits = line.find(|c: char| !c.is_ascii_digit())?;
    let rest = &line[digits..];
    let text = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))?;
    (digits > 0).then(|| Item {
        marker: format!("{}.", &line[..digits]).into(),
        text: text.trim().to_owned(),
    })
}

#[derive(Clone, Copy)]
enum Mark {
    Bold,
    Code,
}

/// `source` without the marks of bold and inline code, and where they were.
/// A mark without its pair stays as written.
fn inline(source: &str) -> (String, Vec<(Range<usize>, Mark)>) {
    let mut text = String::new();
    let mut marks = Vec::new();
    let mut bold: Option<usize> = None;
    let mut rest = source;
    let close_bold = |from: Option<usize>, to: usize, marks: &mut Vec<_>| {
        if let Some(from) = from.filter(|from| *from < to) {
            marks.push((from..to, Mark::Bold));
        }
    };
    while let Some(next) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("```") {
            text.push_str("```");
            rest = after;
        } else if let Some((code, after)) = rest
            .strip_prefix('`')
            .and_then(|after| after.split_once('`'))
            .filter(|(code, _)| !code.is_empty())
        {
            // Code inside bold interrupts it.
            let start = text.len();
            let was_bold = bold.is_some();
            close_bold(bold.take(), start, &mut marks);
            text.push_str(code);
            marks.push((start..text.len(), Mark::Code));
            bold = was_bold.then_some(text.len());
            rest = after;
        } else if let Some(after) = rest.strip_prefix("**")
            && (bold.is_some() || after.contains("**"))
        {
            match bold.take() {
                Some(from) => close_bold(Some(from), text.len(), &mut marks),
                None => bold = Some(text.len()),
            }
            rest = after;
        } else {
            text.push(next);
            rest = &rest[next.len_utf8()..];
        }
    }
    (text, marks)
}
