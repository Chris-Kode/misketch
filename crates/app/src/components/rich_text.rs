//! Wrapped text with spans set apart inside it: another color or font, a
//! rounded `--surface-active` fill (layer tags, inline code), and spans that
//! can be pressed and hovered. The text takes the type style and color of
//! the box around it.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ElementId, Font, Hsla, InteractiveText, IntoElement, Pixels, Point, RenderOnce,
    SharedString, StyledText, TextLayout, TextRun, Window, canvas, div, fill, point, prelude::*,
};

use super::text_editing::span_rows;
use crate::theme::{Theme, radius};

/// A stretch of a [`RichText`] that looks or acts unlike the rest. Spans are
/// given in text order and do not overlap.
#[derive(Clone, Debug, Default)]
pub struct Span {
    /// The bytes of the text it covers.
    pub range: Range<usize>,
    /// Its color, where it differs.
    pub color: Option<Hsla>,
    /// Its font, where it differs.
    pub font: Option<Font>,
    /// Whether it sits on a fill.
    pub filled: bool,
    /// Whether it can be pressed.
    pub pressable: bool,
}

type PressHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type HoverHandler = Rc<dyn Fn(Option<usize>, &mut Window, &mut App)>;

/// Text with [`Span`]s.
///
/// ```ignore
/// RichText::new("message", text)
///     .spans(vec![Span { range: tag, filled: true, pressable: true, ..Span::default() }])
///     .on_press(move |span, window, cx| select(span, window, cx))
/// ```
#[derive(IntoElement)]
pub struct RichText {
    id: ElementId,
    text: SharedString,
    spans: Vec<Span>,
    on_press: Option<PressHandler>,
    on_hover: Option<HoverHandler>,
}

impl RichText {
    /// `text` with no spans.
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            spans: Vec::new(),
            on_press: None,
            on_hover: None,
        }
    }

    /// Sets the spans.
    pub fn spans(mut self, spans: Vec<Span>) -> Self {
        self.spans = spans;
        self
    }

    /// Runs `handler` with the index of a pressable span that is pressed.
    pub fn on_press(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(handler));
        self
    }

    /// Runs `handler` as the pointer moves over the text, with the index of
    /// the pressable span under it, if any.
    pub fn on_hover(
        mut self,
        handler: impl Fn(Option<usize>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }

    /// The whole text as runs, each span with its own color and font.
    fn runs(&self, window: &Window) -> Vec<TextRun> {
        let style = window.text_style();
        let plain = |length: usize| style.to_run(length);
        let mut runs = Vec::new();
        let mut at = 0;
        for span in &self.spans {
            if span.range.start > at {
                runs.push(plain(span.range.start - at));
            }
            let mut run = plain(span.range.len());
            if let Some(color) = span.color {
                run.color = color;
            }
            if let Some(font) = &span.font {
                run.font = font.clone();
            }
            runs.push(run);
            at = span.range.end;
        }
        if at < self.text.len() {
            runs.push(plain(self.text.len() - at));
        }
        runs.retain(|run| run.len > 0);
        runs
    }
}

impl RenderOnce for RichText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let styled = StyledText::new(self.text.clone()).with_runs(self.runs(window));
        let layout = styled.layout().clone();
        let filled: Vec<Range<usize>> = self
            .spans
            .iter()
            .filter(|span| span.filled)
            .map(|span| span.range.clone())
            .collect();
        let text = self.text.clone();
        let color = Theme::of(cx).colors().surface_active;
        // Drawn before the text, so the fills lie under it.
        let fills = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                for range in &filled {
                    for row in rows(&layout, &text, range.clone()) {
                        window.paint_quad(fill(row, color).corner_radii(radius::R1));
                    }
                }
            },
        )
        .absolute()
        .size_full();
        let pressable: Vec<(usize, Range<usize>)> = self
            .spans
            .iter()
            .enumerate()
            .filter(|(_, span)| span.pressable)
            .map(|(index, span)| (index, span.range.clone()))
            .collect();
        let mut interactive = InteractiveText::new("rich-text", styled);
        if let Some(handler) = self.on_press {
            let indices: Vec<usize> = pressable.iter().map(|(index, _)| *index).collect();
            let ranges = pressable.iter().map(|(_, range)| range.clone()).collect();
            interactive = interactive.on_click(ranges, move |clicked, window, cx| {
                if let Some(index) = indices.get(clicked) {
                    handler(*index, window, cx);
                }
            });
        }
        let left = self.on_hover.clone();
        if let Some(handler) = self.on_hover {
            interactive = interactive.on_hover(move |character, _, window, cx| {
                let span = character.and_then(|character| {
                    pressable
                        .iter()
                        .find(|(_, range)| range.contains(&character))
                        .map(|(index, _)| *index)
                });
                handler(span, window, cx);
            });
        }
        div()
            .id(self.id)
            .relative()
            .w_full()
            .min_w_0()
            // The text hears no move once the pointer is off it.
            .when_some(left, |this, handler| {
                this.on_hover(move |over, window, cx| {
                    if !*over {
                        handler(None, window, cx);
                    }
                })
            })
            .child(fills)
            .child(interactive)
    }
}

/// The fill behind `range`, one rectangle per visual row it covers.
fn rows(layout: &TextLayout, text: &str, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    // A span that begins a wrapped line is placed by its second character:
    // the offset before it also names the end of the line above.
    let second = text[range.start..]
        .chars()
        .next()
        .map_or(range.start, |first| range.start + first.len_utf8());
    let position = |index| layout.position_for_index(index);
    let (Some(start), Some(after), Some(end)) =
        (position(range.start), position(second), position(range.end))
    else {
        return Vec::new();
    };
    let bounds = layout.bounds();
    let start: Point<Pixels> = if start.y < after.y {
        point(bounds.left(), after.y)
    } else {
        start
    };
    span_rows(
        start,
        end,
        layout.line_height(),
        bounds.left(),
        bounds.right(),
    )
}
