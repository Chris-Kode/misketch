//! Shaping glyph runs again with exact OpenType features and variable axis
//! values, which cosmic-text cannot apply per span: it varies only the
//! weight axis, and takes a run's features from its first span.
//!
//! Line breaking keeps cosmic-text's measurements; the re-shaped glyphs
//! replace the old ones in place and the rest of the line shifts by the
//! difference in width.

use std::ops::Range;

use cosmic_text::harfrust::{
    Direction, Feature, FontRef, ShaperData, ShaperInstance, Tag, UnicodeBuffer, Variation,
};
use cosmic_text::{LayoutGlyph, fontdb};

use super::{Engine, ShapedLine};

impl Engine<'_> {
    /// Shapes again every run of glyphs in `line` whose format needs it
    /// (see `RunFormat::needs_reshaping`); `text` is the text the line was
    /// laid out from. Returns how much wider the line became (negative when
    /// narrower).
    pub(super) fn reshape_line(&mut self, line: &mut ShapedLine, text: &str) -> f32 {
        let groups = self.reshape_groups(line, text.len());
        if groups.is_empty() {
            return 0.0;
        }
        let old = std::mem::take(&mut line.layout.glyphs);
        let mut glyphs = Vec::with_capacity(old.len());
        // Where each old glyph index starts and ends in the new list.
        let mut starts = vec![0; old.len() + 1];
        let mut ends = vec![0; old.len() + 1];
        let mut shift = 0.0;
        let mut cursor = 0;
        for group in groups {
            for (index, glyph) in old.iter().enumerate().take(group.start).skip(cursor) {
                starts[index] = glyphs.len();
                glyphs.push(LayoutGlyph {
                    x: glyph.x + shift,
                    ..glyph.clone()
                });
                ends[index] = glyphs.len();
            }
            let originals = &old[group.clone()];
            let left = originals
                .iter()
                .map(|glyph| glyph.x)
                .fold(f32::MAX, f32::min);
            let right = originals
                .iter()
                .map(|glyph| glyph.x + glyph.w)
                .fold(f32::MIN, f32::max);
            let begin = glyphs.len();
            match self.shape_group(originals, text, left + shift) {
                Some((shaped, width)) => {
                    glyphs.extend(shaped);
                    shift += width - (right - left);
                }
                None => glyphs.extend(originals.iter().map(|glyph| LayoutGlyph {
                    x: glyph.x + shift,
                    ..glyph.clone()
                })),
            }
            for index in group.clone() {
                starts[index] = begin;
                ends[index] = glyphs.len();
            }
            cursor = group.end;
        }
        for (index, glyph) in old.iter().enumerate().skip(cursor) {
            starts[index] = glyphs.len();
            glyphs.push(LayoutGlyph {
                x: glyph.x + shift,
                ..glyph.clone()
            });
            ends[index] = glyphs.len();
        }
        starts[old.len()] = glyphs.len();
        ends[old.len()] = glyphs.len();
        for decoration in &mut line.layout.decorations {
            let range = decoration.glyph_range.clone();
            let end = range.end.max(1) - 1;
            decoration.glyph_range = starts[range.start]..ends[end.min(old.len())];
        }
        line.layout.glyphs = glyphs;
        line.layout.w += shift;
        shift
    }

    /// Ranges of consecutive glyphs (in visual order) that share a format
    /// needing re-shaping, a font and a direction. Ellipses are left alone.
    fn reshape_groups(&self, line: &ShapedLine, text_length: usize) -> Vec<Range<usize>> {
        let glyphs = &line.layout.glyphs;
        let needs = |glyph: &LayoutGlyph| {
            glyph.start < glyph.end
                && glyph.end <= text_length
                && self
                    .formats
                    .get(self.glyph_run(line, glyph))
                    .is_some_and(|format| format.needs_reshaping())
        };
        let same_group = |a: &LayoutGlyph, b: &LayoutGlyph| {
            self.glyph_run(line, a) == self.glyph_run(line, b)
                && a.font_id == b.font_id
                && a.level == b.level
        };
        let mut groups: Vec<Range<usize>> = Vec::new();
        for (index, glyph) in glyphs.iter().enumerate() {
            if !needs(glyph) {
                continue;
            }
            match groups.last_mut() {
                Some(group) if group.end == index && same_group(&glyphs[group.start], glyph) => {
                    group.end = index + 1;
                }
                _ => groups.push(index..index + 1),
            }
        }
        groups
    }

    /// Shapes the text of `originals` with harfrust at its format's exact
    /// features and axis values, placing the glyphs from `left`. Returns
    /// the glyphs and their total advance, or `None` if the font cannot be
    /// read.
    fn shape_group(
        &mut self,
        originals: &[LayoutGlyph],
        text: &str,
        left: f32,
    ) -> Option<(Vec<LayoutGlyph>, f32)> {
        let template = originals.first()?;
        let start = originals.iter().map(|glyph| glyph.start).min()?;
        let end = originals.iter().map(|glyph| glyph.end).max()?;
        let run = template.metadata;
        let format = self.formats.get(run)?;
        let features: Vec<Feature> = format
            .features
            .iter()
            .map(|(tag, value)| Feature::new(Tag::new(tag), *value, ..))
            .collect();
        let mut variations = vec![Variation {
            tag: Tag::new(b"wght"),
            value: f32::from(template.font_weight.0),
        }];
        variations.extend(format.variations.iter().map(|(tag, value)| Variation {
            tag: Tag::new(tag),
            value: *value,
        }));
        let letter_spacing = format.letter_spacing_em * template.font_size;

        let font = self
            .worker
            .fonts
            .get_font(template.font_id, fontdb::Weight(template.font_weight.0))?;
        let index = self.worker.fonts.db().face(template.font_id)?.index;
        let font_ref = FontRef::from_index(font.data(), index).ok()?;
        let units_per_em = f32::from(font.metrics().units_per_em.max(1));
        let data = ShaperData::new(&font_ref);
        let instance = ShaperInstance::from_variations(&font_ref, variations);
        let shaper = data.shaper(&font_ref).instance(Some(&instance)).build();

        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text.get(start..end)?);
        buffer.set_direction(if template.level.is_rtl() {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        });
        buffer.guess_segment_properties();
        let output = shaper.shape(buffer, &features);

        let size = template.font_size;
        let scale = size / units_per_em;
        let mut clusters: Vec<usize> = output
            .glyph_infos()
            .iter()
            .map(|info| start + info.cluster as usize)
            .collect();
        clusters.sort_unstable();
        clusters.dedup();
        let cluster_end = |cluster: usize| {
            clusters
                .iter()
                .copied()
                .find(|other| *other > cluster)
                .unwrap_or(end)
        };
        let mut x = left;
        let glyphs = output
            .glyph_infos()
            .iter()
            .zip(output.glyph_positions())
            .map(|(info, position)| {
                let cluster = start + info.cluster as usize;
                let advance = position.x_advance as f32 * scale + letter_spacing;
                let glyph = LayoutGlyph {
                    start: cluster,
                    end: cluster_end(cluster),
                    glyph_id: info.glyph_id as u16,
                    x,
                    w: advance,
                    x_offset: position.x_offset as f32 / units_per_em,
                    y_offset: position.y_offset as f32 / units_per_em,
                    ..template.clone()
                };
                x += advance;
                glyph
            })
            .collect();
        Some((glyphs, x - left))
    }
}
