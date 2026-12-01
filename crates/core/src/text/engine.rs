//! Turns [`TextData`] into a [`TextLayout`]: case transforms, shaping and
//! line breaking (cosmic-text), Figma's vertical metrics, truncation, glyph
//! outlines, and the cache in front of all of it.

use std::ops::Range;
use std::sync::Arc;

use cosmic_text::fontdb::{Family, Query, Stretch, Style, Weight};
use cosmic_text::{
    Align, Attrs, AttrsList, BufferLine, CacheKeyFlags, Ellipsize, EllipsizeHeightLimit, Hinting,
    LayoutGlyph, LayoutLine, LineEnding, Metrics, Shaping, UnderlineStyle, Wrap,
};
use kurbo::{Affine, BezPath, Point, Rect, Shape as _, Size};

use super::editing::StyleRun;
use super::fonts::{self, Worker, with_worker};
use super::glyphs::{BoundedCache, ColorGlyph, GlyphKey, GlyphShape, glyph_shape};
use super::{
    Cluster, GlyphRun, LetterSpacing, LineHeight, TextAlign, TextAutoResize, TextCase, TextData,
    TextDecoration, TextLayout, TextLine, TextVerticalAlign,
};

const ELLIPSIS: &str = "\u{2026}";
const LINE_SEPARATOR: char = '\u{2028}';
/// Slack added to wrapping widths so that a box sized to fit its text
/// exactly does not wrap because of floating-point rounding.
const WIDTH_TOLERANCE: f32 = 0.01;
/// Slant of synthesized italics, as in cosmic-text's renderer.
const FAKE_ITALIC_DEGREES: f64 = 14.0;

pub(super) fn layout_cached(text: &TextData, box_size: Size) -> Arc<TextLayout> {
    static LAYOUTS: BoundedCache<[u8; 32], Arc<TextLayout>> = BoundedCache::new(1_024);
    let key = cache_key(text, box_size);
    if let Some(layout) = LAYOUTS.get(&key) {
        return layout;
    }
    let layout = Arc::new(with_worker(|worker| {
        Engine::new(worker, text, box_size).run()
    }));
    LAYOUTS.insert(key, layout.clone());
    layout
}

/// A digest of everything a layout depends on: the text with its styles,
/// the box dimensions its mode uses, and the set of fonts.
fn cache_key(text: &TextData, box_size: Size) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    serde_json::to_writer(&mut hasher, text).expect("text data serializes");
    if text.auto_resize != TextAutoResize::WidthAndHeight {
        hasher.update(&box_size.width.to_le_bytes());
    }
    if text.auto_resize == TextAutoResize::Fixed {
        hasher.update(&box_size.height.to_le_bytes());
    }
    hasher.update(&fonts::revision().to_le_bytes());
    *hasher.finalize().as_bytes()
}

/// Everything layout needs to know about one style run, resolved once.
struct RunFormat {
    span: Option<usize>,
    family: String,
    weight: u16,
    italic: bool,
    font_size: f32,
    letter_spacing_em: f32,
    decoration: TextDecoration,
    /// Distance between baselines, in pixels.
    line_height: f64,
    /// The primary font's extent above and below the baseline, in pixels.
    ascent: f64,
    descent: f64,
    paragraph_spacing: f64,
}

impl RunFormat {
    fn attrs(&self, index: usize) -> Attrs<'_> {
        let mut attrs = Attrs::new()
            .family(Family::Name(&self.family))
            .weight(Weight(self.weight))
            .style(if self.italic {
                Style::Italic
            } else {
                Style::Normal
            })
            .metrics(Metrics::new(self.font_size, self.line_height as f32))
            .letter_spacing(self.letter_spacing_em)
            .metadata(index);
        match self.decoration {
            TextDecoration::None => {}
            TextDecoration::Underline => attrs = attrs.underline(UnderlineStyle::Single),
            TextDecoration::Strikethrough => attrs = attrs.strikethrough(),
        }
        attrs
    }
}

/// A piece of text laid out as one cosmic-text line: a paragraph, or part of
/// one when it contains line separators.
struct Piece {
    /// Range in the display string.
    display: Range<usize>,
    /// Where the paragraph this piece belongs to starts, in the display
    /// string.
    paragraph_start: usize,
    /// Whether a paragraph break (`\n`) follows.
    ends_paragraph: bool,
    /// Whether an ellipsis is appended because the lines after it are cut.
    appended_ellipsis: bool,
}

/// One line as cosmic-text laid it out, before vertical placement.
struct ShapedLine {
    piece: usize,
    layout: LayoutLine,
    wrapped: bool,
}

struct Engine<'a> {
    worker: &'a mut Worker,
    text: &'a TextData,
    box_size: Size,
    runs: Vec<StyleRun>,
    formats: Vec<RunFormat>,
    /// The characters as displayed, after case transforms.
    display: String,
    /// For each display byte, the source range of the character it came from.
    display_source: Vec<Range<usize>>,
    pieces: Vec<Piece>,
}

impl<'a> Engine<'a> {
    fn new(worker: &'a mut Worker, text: &'a TextData, box_size: Size) -> Self {
        let mut runs = text.style_runs();
        if runs.is_empty() {
            // Empty text still needs the base style's metrics for its line.
            runs.push(StyleRun {
                range: 0..0,
                span: None,
            });
        }
        let mut engine = Self {
            worker,
            text,
            box_size,
            formats: Vec::new(),
            display: String::new(),
            display_source: Vec::new(),
            pieces: Vec::new(),
            runs,
        };
        engine.formats = (0..engine.runs.len())
            .map(|index| engine.resolve_format(engine.runs[index].span))
            .collect();
        engine.build_display();
        engine.split_pieces();
        engine
    }

    fn run(mut self) -> TextLayout {
        let lines = match self.text.auto_resize {
            TextAutoResize::WidthAndHeight => self.shape_unwrapped(),
            TextAutoResize::Height | TextAutoResize::Fixed => self.shape_wrapped(),
        };
        self.finish(lines)
    }

    fn resolve_format(&mut self, span: Option<usize>) -> RunFormat {
        let style = self.text.style_of(span);
        let family = fonts::resolve_family(&style.font_family);
        let face = fonts::family(&family)
            .map(|family| family.nearest(style.font_weight, style.italic))
            .unwrap_or(fonts::FontFace {
                weight: 400,
                italic: false,
            });
        let font_size = style.font_size.max(0.0);
        let (ascent, descent, natural_height) =
            self.font_extents(&family, face.weight, face.italic, font_size);
        let line_height = match style.line_height {
            LineHeight::Auto => natural_height,
            LineHeight::Px(pixels) => pixels,
            LineHeight::Percent(percent) => font_size * percent / 100.0,
        };
        let letter_spacing_px = match style.letter_spacing {
            LetterSpacing::Px(pixels) => pixels,
            LetterSpacing::Percent(percent) => font_size * percent / 100.0,
        };
        RunFormat {
            span,
            family,
            weight: face.weight,
            italic: face.italic,
            font_size: font_size as f32,
            letter_spacing_em: if font_size > 0.0 {
                (letter_spacing_px / font_size) as f32
            } else {
                0.0
            },
            decoration: style.decoration,
            line_height,
            ascent,
            descent,
            paragraph_spacing: style.paragraph_spacing,
        }
    }

    /// Ascent, descent and natural line height (ascent + descent + line
    /// gap) of a face at `font_size`, in pixels.
    fn font_extents(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
        font_size: f64,
    ) -> (f64, f64, f64) {
        let id = self.worker.fonts.db().query(&Query {
            families: &[Family::Name(family)],
            weight: Weight(weight),
            stretch: Stretch::Normal,
            style: if italic { Style::Italic } else { Style::Normal },
        });
        let Some(font) = id.and_then(|id| self.worker.fonts.get_font(id, Weight(weight))) else {
            return (font_size * 0.8, font_size * 0.2, font_size * 1.2);
        };
        let metrics = font.metrics();
        let scale = font_size / f64::from(metrics.units_per_em.max(1));
        let ascent = f64::from(metrics.ascent) * scale;
        let descent = -f64::from(metrics.descent) * scale;
        let gap = f64::from(metrics.leading) * scale;
        (ascent, descent, ascent + descent + gap)
    }

    /// Applies case transforms, remembering where each displayed byte came
    /// from so that everything reported refers to the stored characters.
    fn build_display(&mut self) {
        let characters = &self.text.characters;
        for run in &self.runs {
            let case = self.text.style_of(run.span).case;
            let mut previous: Option<char> = characters[..run.range.start].chars().next_back();
            for (offset, character) in characters[run.range.clone()].char_indices() {
                let start = run.range.start + offset;
                let source = start..start + character.len_utf8();
                let before = self.display.len();
                match case {
                    TextCase::Original => self.display.push(character),
                    TextCase::Upper => self.display.extend(character.to_uppercase()),
                    TextCase::Lower => self.display.extend(character.to_lowercase()),
                    TextCase::Title => {
                        if starts_word(previous, character) {
                            self.display.extend(character.to_uppercase());
                        } else {
                            self.display.push(character);
                        }
                    }
                }
                let added = self.display.len() - before;
                self.display_source
                    .extend(std::iter::repeat_n(source, added));
                previous = Some(character);
            }
        }
    }

    fn split_pieces(&mut self) {
        let mut start = 0;
        let mut paragraph_start = 0;
        for (offset, character) in self.display.char_indices() {
            if character == '\n' || character == LINE_SEPARATOR {
                self.pieces.push(Piece {
                    display: start..offset,
                    paragraph_start,
                    ends_paragraph: character == '\n',
                    appended_ellipsis: false,
                });
                start = offset + character.len_utf8();
                if character == '\n' {
                    paragraph_start = start;
                }
            }
        }
        self.pieces.push(Piece {
            display: start..self.display.len(),
            paragraph_start,
            ends_paragraph: false,
            appended_ellipsis: false,
        });
    }

    /// Lays out text that never wraps (auto width): one line per piece,
    /// aligned within the widest line.
    fn shape_unwrapped(&mut self) -> Vec<ShapedLine> {
        if self.text.truncate
            && let Some(max_lines) = self.text.max_lines
        {
            let visible = (max_lines.max(1) as usize).min(self.pieces.len());
            if visible < self.pieces.len() {
                self.pieces.truncate(visible);
                if let Some(last) = self.pieces.last_mut() {
                    last.appended_ellipsis = true;
                }
            }
        }
        let widest = (0..self.pieces.len())
            .flat_map(|piece| self.shape_piece(piece, None, Ellipsize::None))
            .map(|line| line.layout.w)
            .fold(0.0, f32::max);
        (0..self.pieces.len())
            .flat_map(|piece| self.shape_piece(piece, Some(widest), Ellipsize::None))
            .collect()
    }

    /// Lays out text that wraps at the box width, then truncates it.
    fn shape_wrapped(&mut self) -> Vec<ShapedLine> {
        let width = self.box_size.width.max(0.0) as f32 + WIDTH_TOLERANCE;
        let mut lines: Vec<ShapedLine> = (0..self.pieces.len())
            .flat_map(|piece| self.shape_piece(piece, Some(width), Ellipsize::None))
            .collect();
        let visible = self.visible_line_count(&lines);
        if visible >= lines.len() {
            return lines;
        }
        // Ellipsize only the last visible line, laid out on its own from
        // where it starts, so the lines above keep their wrapping.
        let last = &lines[visible - 1];
        let original = &self.pieces[last.piece];
        let line_start = last
            .layout
            .glyphs
            .iter()
            .map(|glyph| glyph.start)
            .min()
            .unwrap_or(0)
            .min(original.display.len());
        let ends_piece = lines
            .get(visible)
            .is_none_or(|next| next.piece != last.piece);
        let wrapped_before = last.wrapped;
        self.pieces.push(Piece {
            display: original.display.start + line_start..original.display.end,
            paragraph_start: original.paragraph_start,
            ends_paragraph: original.ends_paragraph,
            appended_ellipsis: ends_piece,
        });
        let index = self.pieces.len() - 1;
        let mut ellipsized = self.shape_piece(
            index,
            Some(width),
            Ellipsize::End(EllipsizeHeightLimit::Lines(1)),
        );
        ellipsized.truncate(1);
        if let Some(line) = ellipsized.first_mut() {
            line.wrapped = wrapped_before;
        }
        lines.truncate(visible - 1);
        lines.extend(ellipsized);
        lines
    }

    /// How many lines truncation keeps: at most `max_lines`, and for fixed
    /// boxes without a line limit, the lines that fit the box height (at
    /// least one).
    fn visible_line_count(&self, lines: &[ShapedLine]) -> usize {
        if !self.text.truncate {
            return lines.len();
        }
        if let Some(max_lines) = self.text.max_lines {
            return (max_lines.max(1) as usize).min(lines.len());
        }
        if self.text.auto_resize != TextAutoResize::Fixed {
            return lines.len();
        }
        let mut bottom = 0.0;
        let mut fitting = 0;
        for (index, line) in lines.iter().enumerate() {
            bottom += self.line_metrics(line).height;
            if bottom > self.box_size.height + 0.01 {
                break;
            }
            fitting = index + 1;
            bottom += self.spacing_after(lines, index);
        }
        fitting.max(1)
    }

    fn shape_piece(
        &mut self,
        index: usize,
        width: Option<f32>,
        ellipsize: Ellipsize,
    ) -> Vec<ShapedLine> {
        let piece = &self.pieces[index];
        let mut text = self.display[piece.display.clone()].to_owned();
        let mut attrs_list = AttrsList::new(&self.base_attrs(piece));
        for (run, format) in self.formats.iter().enumerate() {
            let range = self.display_range_of(run);
            let start = range.start.max(piece.display.start);
            let end = range.end.min(piece.display.end);
            if start < end {
                attrs_list.add_span(
                    start - piece.display.start..end - piece.display.start,
                    &format.attrs(run),
                );
            }
        }
        if piece.appended_ellipsis {
            let run = self.run_index_before(self.source_offset(piece.display.end));
            let start = text.len();
            text.push_str(ELLIPSIS);
            attrs_list.add_span(start..text.len(), &self.formats[run].attrs(run));
        }
        let wrap = if width.is_some() && self.text.auto_resize != TextAutoResize::WidthAndHeight {
            Wrap::WordOrGlyph
        } else {
            Wrap::None
        };
        let mut line = BufferLine::new(text, LineEnding::None, attrs_list, Shaping::Advanced);
        line.set_align(Some(match self.text.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
            TextAlign::Justified => Align::Justified,
        }));
        let base_size = self.formats.first().map_or(12.0, |format| format.font_size);
        let layouts = line.layout(
            &mut self.worker.fonts,
            base_size,
            width,
            wrap,
            ellipsize,
            None,
            8,
            Hinting::Disabled,
        );
        let count = layouts.len();
        layouts
            .iter()
            .enumerate()
            .map(|(position, layout)| ShapedLine {
                piece: index,
                layout: layout.clone(),
                wrapped: position + 1 < count,
            })
            .collect()
    }

    /// Attributes for characters no run covers in a piece; with runs
    /// covering all text, this only matters for empty pieces.
    fn base_attrs(&self, piece: &Piece) -> Attrs<'_> {
        let run = self.run_index_before(self.source_offset(piece.display.start));
        match self.formats.get(run) {
            Some(format) => format.attrs(run),
            None => Attrs::new().family(Family::Name(fonts::DEFAULT_FAMILY)),
        }
    }

    /// The display range of a style run.
    fn display_range_of(&self, run: usize) -> Range<usize> {
        let source = &self.runs[run].range;
        let start = self
            .display_source
            .partition_point(|range| range.start < source.start);
        let end = self
            .display_source
            .partition_point(|range| range.start < source.end);
        start..end
    }

    /// The source offset where display offset `offset` begins.
    fn source_offset(&self, offset: usize) -> usize {
        self.display_source
            .get(offset)
            .map_or(self.text.characters.len(), |range| range.start)
    }

    /// The source range shown by display bytes `range` of a piece. Empty
    /// ranges and appended ellipses map to an empty range at their position.
    fn source_range(&self, piece: &Piece, range: Range<usize>) -> Range<usize> {
        let piece_length = piece.display.len();
        if range.is_empty() || range.start >= piece_length {
            let at = self.source_offset(piece.display.start + range.start.min(piece_length));
            return at..at;
        }
        let end = range.end.min(piece_length);
        let start = self.display_source[piece.display.start + range.start].start;
        let end = self.display_source[piece.display.start + end - 1].end;
        start..end
    }

    /// The style run used for an empty position at `offset`: the run of the
    /// character before it, as for typing.
    fn run_index_before(&self, offset: usize) -> usize {
        let probe = offset.saturating_sub(1);
        self.runs
            .iter()
            .position(|run| run.range.contains(&probe))
            .unwrap_or(self.runs.len().saturating_sub(1))
    }

    fn glyph_run(&self, line: &ShapedLine, glyph: &LayoutGlyph) -> usize {
        if glyph.start == glyph.end || glyph.metadata >= self.formats.len() {
            let piece = &self.pieces[line.piece];
            let at = self.source_range(piece, glyph.start..glyph.end).start;
            return self.run_index_before(at);
        }
        glyph.metadata
    }

    fn line_metrics(&self, line: &ShapedLine) -> LineMetrics {
        let mut runs: Vec<usize> = line
            .layout
            .glyphs
            .iter()
            .map(|glyph| self.glyph_run(line, glyph))
            .collect();
        if runs.is_empty() {
            let piece = &self.pieces[line.piece];
            runs.push(self.run_index_before(self.source_offset(piece.display.start)));
        }
        let mut metrics = LineMetrics::default();
        for run in runs {
            let Some(format) = self.formats.get(run) else {
                continue;
            };
            metrics.height = metrics.height.max(format.line_height);
            metrics.ascent = metrics.ascent.max(format.ascent);
            metrics.descent = metrics.descent.max(format.descent);
        }
        if self.formats.is_empty() {
            let size = self.text.style.font_size;
            metrics = LineMetrics {
                height: size * 1.2,
                ascent: size * 0.8,
                descent: size * 0.2,
            };
        }
        metrics
    }

    /// Paragraph spacing after line `index`: the spacing of the paragraph's
    /// first character, between paragraphs only.
    fn spacing_after(&self, lines: &[ShapedLine], index: usize) -> f64 {
        let line = &lines[index];
        let piece = &self.pieces[line.piece];
        if line.wrapped || !piece.ends_paragraph || index + 1 >= lines.len() {
            return 0.0;
        }
        let run = self.run_index_before(self.source_offset(piece.paragraph_start) + 1);
        self.formats
            .get(run)
            .map_or(0.0, |format| format.paragraph_spacing)
    }

    fn alignment_width(&self, lines: &[ShapedLine]) -> f64 {
        match self.text.auto_resize {
            TextAutoResize::WidthAndHeight => lines
                .iter()
                .map(|line| f64::from(line.layout.w))
                .fold(0.0, f64::max),
            TextAutoResize::Height | TextAutoResize::Fixed => self.box_size.width.max(0.0),
        }
    }

    fn finish(mut self, shaped: Vec<ShapedLine>) -> TextLayout {
        let align_width = self.alignment_width(&shaped);
        let mut placed = Vec::with_capacity(shaped.len());
        let mut top = 0.0;
        for index in 0..shaped.len() {
            let metrics = self.line_metrics(&shaped[index]);
            let baseline =
                top + (metrics.height - (metrics.ascent + metrics.descent)) / 2.0 + metrics.ascent;
            placed.push((top, baseline, metrics));
            top += metrics.height + self.spacing_after(&shaped, index);
        }
        let content_height = top;
        let offset = match (self.text.auto_resize, self.text.vertical_align) {
            (TextAutoResize::Fixed, TextVerticalAlign::Center) => {
                (self.box_size.height - content_height) / 2.0
            }
            (TextAutoResize::Fixed, TextVerticalAlign::Bottom) => {
                self.box_size.height - content_height
            }
            _ => 0.0,
        };

        let mut output = Output::default();
        let mut lines = Vec::with_capacity(shaped.len());
        for (line, &(top, baseline, metrics)) in shaped.iter().zip(&placed) {
            let (top, baseline) = (top + offset, baseline + offset);
            self.draw_line(line, baseline, &mut output);
            lines.push(self.text_line(line, top, baseline, metrics, align_width));
        }
        self.tile_line_ranges(&mut lines, &shaped);

        let width = shaped
            .iter()
            .map(|line| f64::from(line.layout.w))
            .fold(0.0, f64::max);
        let color_glyphs = std::mem::take(&mut output.color_glyphs);
        TextLayout {
            size: Size::new(width, content_height),
            lines,
            runs: output.into_runs(),
            color_glyphs,
            characters: Arc::from(self.text.characters.as_str()),
        }
    }

    /// Makes each piece's lines cover it without gaps (whitespace at a wrap
    /// belongs to the line before), so that every offset has a line. A line
    /// ending in an ellipsis ends where the hidden text starts.
    fn tile_line_ranges(&self, lines: &mut [TextLine], shaped: &[ShapedLine]) {
        for index in 0..lines.len() {
            let piece = &self.pieces[shaped[index].piece];
            let first_of_piece = index == 0 || shaped[index - 1].piece != shaped[index].piece;
            if first_of_piece {
                lines[index].range.start = self.source_offset(piece.display.start);
            }
            // A truncated last line is a piece of its own that continues
            // the piece before it.
            let next_in_piece = shaped.get(index + 1).is_some_and(|next| {
                let next_start = self.pieces[next.piece].display.start;
                next.piece == shaped[index].piece
                    || (piece.display.start < next_start && next_start <= piece.display.end)
            });
            let has_ellipsis = shaped[index]
                .layout
                .glyphs
                .iter()
                .any(|glyph| glyph.start == glyph.end || glyph.start >= piece.display.len());
            if next_in_piece {
                lines[index].range.end = lines[index + 1].range.start;
            } else if !has_ellipsis {
                lines[index].range.end = self.source_range(piece, 0..piece.display.len()).end;
            }
            lines[index].range.end = lines[index].range.end.max(lines[index].range.start);
        }
    }

    fn text_line(
        &self,
        line: &ShapedLine,
        top: f64,
        baseline: f64,
        metrics: LineMetrics,
        align_width: f64,
    ) -> TextLine {
        let piece = &self.pieces[line.piece];
        let mut clusters: Vec<Cluster> = Vec::new();
        for glyph in &line.layout.glyphs {
            let source = self.source_range(piece, glyph.start..glyph.end);
            let left = f64::from(glyph.x);
            let right = left + f64::from(glyph.w);
            match clusters.last_mut() {
                Some(last) if last.source == source => {
                    last.left = last.left.min(left);
                    last.right = last.right.max(right);
                }
                _ => clusters.push(Cluster {
                    source,
                    left,
                    right,
                    right_to_left: glyph.level.is_rtl(),
                }),
            }
        }
        let (left, right) = if clusters.is_empty() {
            let x = match self.text.align {
                TextAlign::Left | TextAlign::Justified => 0.0,
                TextAlign::Center => align_width / 2.0,
                TextAlign::Right => align_width,
            };
            (x, x)
        } else {
            clusters
                .iter()
                .fold((f64::MAX, f64::MIN), |(left, right), cluster| {
                    (left.min(cluster.left), right.max(cluster.right))
                })
        };
        let range = clusters
            .iter()
            .map(|cluster| cluster.source.clone())
            .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
            .unwrap_or_else(|| {
                let at = self.source_offset(piece.display.start);
                at..at
            });
        TextLine {
            range,
            bounds: Rect::new(left, top, right, top + metrics.height),
            baseline,
            ascent: metrics.ascent,
            descent: metrics.descent,
            wrapped: line.wrapped,
            clusters,
        }
    }

    fn draw_line(&mut self, line: &ShapedLine, baseline: f64, output: &mut Output) {
        for glyph in &line.layout.glyphs {
            let run = self.glyph_run(line, glyph);
            let span = self.formats.get(run).and_then(|format| format.span);
            let size = f64::from(glyph.font_size);
            let origin = Point::new(
                f64::from(glyph.x) + size * f64::from(glyph.x_offset),
                baseline + f64::from(glyph.y) - size * f64::from(glyph.y_offset),
            );
            let key = GlyphKey {
                font: glyph.font_id,
                glyph: glyph.glyph_id,
                weight: glyph.font_weight.0,
            };
            match glyph_shape(self.worker, key) {
                GlyphShape::Outline { path, units_per_em } => {
                    let scale = size / units_per_em;
                    let mut transform = Affine::translate(origin.to_vec2())
                        * Affine::scale_non_uniform(scale, -scale);
                    if glyph.cache_key_flags.contains(CacheKeyFlags::FAKE_ITALIC) {
                        let slant = FAKE_ITALIC_DEGREES.to_radians().tan();
                        transform *= Affine::new([1.0, 0.0, slant, 1.0, 0.0, 0.0]);
                    }
                    let outline = output.outline(span);
                    for element in path.elements() {
                        outline.push(transform * *element);
                    }
                }
                GlyphShape::Color => {
                    let format = self.formats.get(run);
                    let ascent = format.map_or(size * 0.8, |format| format.ascent);
                    let descent = format.map_or(size * 0.2, |format| format.descent);
                    output.color_glyphs.push(ColorGlyph {
                        origin,
                        font_size: size,
                        bounds: Rect::new(
                            origin.x,
                            origin.y - ascent,
                            origin.x + f64::from(glyph.w),
                            origin.y + descent,
                        ),
                        key,
                    });
                }
                GlyphShape::Blank => {}
            }
        }
        for decoration in &line.layout.decorations {
            let glyphs = &line.layout.glyphs[decoration.glyph_range.clone()];
            let Some(first) = glyphs.first() else {
                continue;
            };
            let left = glyphs
                .iter()
                .map(|glyph| f64::from(glyph.x))
                .fold(f64::MAX, f64::min);
            let right = glyphs
                .iter()
                .map(|glyph| f64::from(glyph.x + glyph.w))
                .fold(f64::MIN, f64::max);
            let span = self
                .formats
                .get(self.glyph_run(line, first))
                .and_then(|format| format.span);
            let size = f64::from(decoration.font_size);
            let data = &decoration.data;
            let mut lines = Vec::new();
            if data.text_decoration.underline != UnderlineStyle::None {
                lines.push(data.underline_metrics);
            }
            if data.text_decoration.strikethrough {
                lines.push(data.strikethrough_metrics);
            }
            for metrics in lines {
                let center = baseline - size * f64::from(metrics.offset);
                let thickness = (size * f64::from(metrics.thickness)).max(0.5);
                let rect = Rect::new(
                    left,
                    center - thickness / 2.0,
                    right,
                    center + thickness / 2.0,
                );
                output.decoration(span).extend(rect.path_elements(0.1));
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct LineMetrics {
    height: f64,
    ascent: f64,
    descent: f64,
}

/// Outlines collected per span, in order of first appearance.
#[derive(Default)]
struct Output {
    glyphs: Vec<(Option<usize>, BezPath)>,
    decorations: Vec<(Option<usize>, BezPath)>,
    color_glyphs: Vec<ColorGlyph>,
}

impl Output {
    fn outline(&mut self, span: Option<usize>) -> &mut BezPath {
        path_for(&mut self.glyphs, span)
    }

    fn decoration(&mut self, span: Option<usize>) -> &mut BezPath {
        path_for(&mut self.decorations, span)
    }

    fn into_runs(self) -> Vec<GlyphRun> {
        self.glyphs
            .into_iter()
            .chain(self.decorations)
            .filter(|(_, outline)| !outline.elements().is_empty())
            .map(|(span, outline)| GlyphRun { outline, span })
            .collect()
    }
}

fn path_for(paths: &mut Vec<(Option<usize>, BezPath)>, span: Option<usize>) -> &mut BezPath {
    let index = match paths.iter().position(|(existing, _)| *existing == span) {
        Some(index) => index,
        None => {
            paths.push((span, BezPath::new()));
            paths.len() - 1
        }
    };
    &mut paths[index].1
}

/// Whether `character` begins a word, for title case.
fn starts_word(previous: Option<char>, character: char) -> bool {
    character.is_alphabetic()
        && !previous.is_some_and(|previous| {
            previous.is_alphanumeric() || previous == '\'' || previous == '’'
        })
}
