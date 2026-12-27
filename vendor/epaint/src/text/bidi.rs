//! Rustgram: layout of right-to-left text and of scripts whose letters join or change places.
//!
//! [`layout`](super::text_layout::layout) comes here only for a job [`needs_complex_layout`] says yes to.
//! All other text takes the untouched code of upstream epaint.
//!
//! The steps:
//! 1. The levels of the Unicode bidirectional algorithm (UAX #9) for every char, one paragraph at a time.
//! 2. Runs of one font, one level and one script are shaped by `harfrust` in their own direction. The shaper
//!    sees the letters around a run, so a bold or linked part of a word keeps its joined forms.
//! 3. The clusters go into the paragraph in *logical* order, and upstream's code breaks the lines and cuts the
//!    text at `…` as for any other text, only never inside a cluster.
//! 4. Every row is put into *visual* order (rules L1 and L2), and only now the glyphs get their place and pixels.
//!
//! `Row::glyphs` keeps exactly one glyph per char in logical order, which is what every cursor and selection
//! relies on. The *position* of a glyph is visual, so in right-to-left text it falls from glyph to glyph.

use alloc::sync::Arc;
use core::ops::Range;

use emath::{Align, GuiRounding as _, pos2};
use unicode_bidi::BidiInfo;
use unicode_script::{Script, UnicodeScript as _};

use super::{
    ByteRangeExt as _, FontPriority, Glyph, LayoutJob, PlacedRow, Row,
    face_store::FontFaceKey,
    font_face::ShapedGlyph,
    fonts::FontsImpl,
    glyph_atlas::{GlyphAllocation, OutlineGlyph},
    styled_metrics::StyledMetrics,
    text_layout::{Paragraph, ShapingContext, segment_into_runs},
    unicode::{is_cjk, is_combining_mark},
};

/// [`Glyph::first_vertex`] of a glyph during layout: not the first char of its cluster.
///
/// The first char of a cluster holds the index into [`ComplexText::clusters`] plus one, the `…` of a cut line and
/// everything upstream lays out holds zero.
pub(super) const CLUSTER_TAIL: u32 = u32::MAX;

/// Does `text` have a char that upstream's layout, left to right and char by char, gets wrong?
///
/// Text without one costs a look at its bytes: everything before the Hebrew block (Latin, Greek, Cyrillic,
/// Armenian) is encoded without a byte of `0xD6` or above.
pub(super) fn needs_complex_layout(text: &str) -> bool {
    text.bytes().any(|byte| 0xD6 <= byte) && text.chars().any(is_complex_char)
}

fn is_complex_char(c: char) -> bool {
    matches!(
        c,
        '\u{0590}'..='\u{109F}' // Hebrew, Arabic, Syriac, Thaana, N'Ko, the scripts of India, Thai, Lao, Tibetan, Myanmar
            | '\u{1780}'..='\u{18AF}' // Khmer, Mongolian
            | '\u{1900}'..='\u{1CFF}' // Limbu, Tai, Balinese, Sundanese, Lepcha, Vedic marks
            | '\u{200F}' // RIGHT-TO-LEFT MARK
            | '\u{202A}'..='\u{202E}' // embeddings and overrides
            | '\u{2066}'..='\u{2069}' // isolates
            | '\u{A800}'..='\u{A8FF}' // Syloti Nagri, Saurashtra, Devanagari Extended
            | '\u{A980}'..='\u{ABFF}' // Javanese, Myanmar Extended, Cham, Meetei Mayek
            | '\u{FB1D}'..='\u{FDFF}' // Hebrew and Arabic presentation forms
            | '\u{FE70}'..='\u{FEFC}' // Arabic presentation forms
            | '\u{10800}'..='\u{11FFF}' // historic right-to-left scripts, Brahmic scripts
            | '\u{1E800}'..='\u{1EFFF}' // Mende Kikakui, Adlam, Arabic mathematical letters
    )
}

/// What the visual step needs to know about a text whose lines are broken in logical order.
pub(super) struct ComplexText {
    /// The embedding level of every char of the job.
    levels: Vec<u8>,

    /// The level of the paragraph every char belongs to.
    paragraph_levels: Vec<u8>,

    clusters: Vec<Cluster>,
    pieces: Vec<Piece>,
    metrics: Vec<StyledMetrics>,

    /// Making a plan takes longer than shaping a word with it, and a text is mostly words of one font: the
    /// spaces between them are of another one.
    plans: Vec<(PlanKey, harfrust::ShapePlan)>,
}

type PlanKey = (FontFaceKey, harfrust::Script, harfrust::Direction);

/// The smallest part of a shaped run that stands on its own: a letter with its marks, a ligature, a syllable.
struct Cluster {
    pieces: Range<usize>,

    /// Without `lead_px`.
    advance_px: f32,

    /// Empty space before the cluster (letter spacing, `LayoutSection::leading_space`).
    lead_px: f32,
}

/// One image of a cluster.
#[derive(Clone, Copy)]
struct Piece {
    source: PieceSource,

    /// Index into [`ComplexText::metrics`].
    metrics: usize,

    /// From the left edge of the cluster.
    x_px: f32,

    /// Downwards.
    y_px: f32,
}

#[derive(Clone, Copy)]
enum PieceSource {
    Outline {
        face: FontFaceKey,
        glyph_id: skrifa::GlyphId,
        is_cjk: bool,
    },
    Raster(GlyphAllocation),
    Nothing,
}

/// What shaping a run needs besides the run itself.
struct RunText<'a> {
    text: &'a str,
    before: &'a str,
    after: &'a str,
    level: u8,
}

impl ComplexText {
    pub fn new(job: &LayoutJob) -> Self {
        let info = BidiInfo::new(&job.text, None);
        let mut levels = Vec::with_capacity(job.text.len());
        let mut paragraph_levels = Vec::with_capacity(job.text.len());
        for paragraph in &info.paragraphs {
            for (at, _) in job.text[paragraph.range.clone()].char_indices() {
                levels.push(info.levels[paragraph.range.start + at].number());
                paragraph_levels.push(paragraph.level.number());
            }
        }
        Self {
            levels,
            paragraph_levels,
            clusters: Vec::new(),
            pieces: Vec::new(),
            metrics: Vec::new(),
            plans: Vec::new(),
        }
    }

    /// The level of a paragraph without any text takes the direction of the one before it.
    fn paragraph_is_rtl(&self, char_index: usize) -> bool {
        self.paragraph_levels
            .get(char_index)
            .or(self.paragraph_levels.last())
            .is_some_and(|level| level % 2 == 1)
    }

    /// Shape one segment (without line breaks) of a section and add it to `paragraph`.
    ///
    /// `first_char` and `segment_start` say where the segment is in the text of the job, in chars and bytes.
    #[expect(clippy::too_many_arguments)]
    pub fn layout_segment(
        &mut self,
        fonts: &mut FontsImpl,
        mut buffer: harfrust::UnicodeBuffer,
        job: &LayoutJob,
        format: &super::TextFormat,
        ctx: &mut ShapingContext,
        segment: Range<usize>,
        first_char: usize,
        mut leading_px: f32,
        paragraph: &mut Paragraph,
    ) -> harfrust::UnicodeBuffer {
        let text = &job.text[segment.clone()];
        let mut font_runs = Vec::new();
        segment_into_runs(fonts, ctx, text, &mut font_runs);

        let mut char_index = first_char;
        for font_run in &font_runs {
            let run_start = font_run.byte_range.start.0;
            let run_text = &text[font_run.byte_range.as_usize()];

            if let Some(raster) = &font_run.raster {
                let metrics = self.metrics.len();
                self.metrics.push(ctx.font_metrics.clone());
                let piece = self.pieces.len();
                self.pieces.push(Piece {
                    source: PieceSource::Raster(raster.allocation),
                    metrics,
                    x_px: 0.0,
                    y_px: 0.0,
                });
                let cluster = Cluster {
                    pieces: piece..piece + 1,
                    advance_px: raster.advance_px,
                    lead_px: 0.0,
                };
                self.push_cluster(ctx, paragraph, run_text, cluster, metrics, &mut leading_px, true);
                char_index += run_text.chars().count();
                continue;
            }

            let Some(face) = fonts.face(font_run.font_key) else {
                continue;
            };
            let metrics = self.metrics.len();
            self.metrics
                .push(face.styled_metrics(ctx.pixels_per_point, ctx.font_size, &format.coords));

            for part in split_by_level_and_script(run_text, &self.levels[char_index..]) {
                let start = segment.start + run_start + part.start;
                let end = segment.start + run_start + part.end;
                let run = RunText {
                    text: &job.text[start..end],
                    before: &job.text[..start],
                    after: &job.text[end..],
                    level: self.levels[char_index],
                };
                char_index += run.text.chars().count();
                buffer = self.layout_run(
                    fonts,
                    buffer,
                    format,
                    ctx,
                    font_run.font_key,
                    metrics,
                    &run,
                    &mut leading_px,
                    paragraph,
                );
            }
        }
        paragraph.cursor_x_px += leading_px;
        buffer
    }

    #[expect(clippy::too_many_arguments)]
    fn layout_run(
        &mut self,
        fonts: &mut FontsImpl,
        mut buffer: harfrust::UnicodeBuffer,
        format: &super::TextFormat,
        ctx: &mut ShapingContext,
        face_key: FontFaceKey,
        metrics: usize,
        run: &RunText<'_>,
        leading_px: &mut f32,
        paragraph: &mut Paragraph,
    ) -> harfrust::UnicodeBuffer {
        let rtl = run.level % 2 == 1;
        let Some(face) = fonts.face(face_key) else {
            return buffer;
        };
        let tweak = face.tweak();
        let (tab_size, thin_space_width) = (tweak.tab_size, tweak.thin_space_width);
        let variations: Vec<harfrust::Variation> =
            core::iter::chain(tweak.coords.as_ref(), format.coords.as_ref())
                .map(|&(tag, value)| harfrust::Variation { tag, value })
                .collect();
        let font_ref = face.skrifa_font_ref();
        let instance = (!variations.is_empty())
            .then(|| harfrust::ShaperInstance::from_variations(font_ref, variations));
        let shaper = face
            .shaper_data()
            .shaper(font_ref)
            .instance(instance.as_ref())
            .build();

        let first_script = run.text.chars().map(|c| c.script()).find(|script| {
            !matches!(script, Script::Common | Script::Inherited | Script::Unknown)
        });
        if first_script == Some(Script::Arabic) && !has_joining_rules(font_ref) {
            push_presentation_forms(&mut buffer, font_ref, run);
        } else {
            buffer.push_str(run.text);
        }
        buffer.set_pre_context(run.before);
        buffer.set_post_context(run.after);
        buffer.set_direction(if rtl {
            harfrust::Direction::RightToLeft
        } else {
            harfrust::Direction::LeftToRight
        });
        buffer.guess_segment_properties();
        let mut flags = harfrust::BufferFlags::empty();
        if run.before.is_empty() || run.before.ends_with('\n') {
            flags |= harfrust::BufferFlags::BEGINNING_OF_TEXT;
        }
        if run.after.is_empty() || run.after.starts_with('\n') {
            flags |= harfrust::BufferFlags::END_OF_TEXT;
        }
        buffer.set_flags(flags);
        let shaped = if instance.is_none() {
            let key = (face_key, buffer.script(), buffer.direction());
            let known = self.plans.iter().position(|(plan_key, _)| *plan_key == key);
            let known = known.unwrap_or_else(|| {
                let plan = harfrust::ShapePlan::new(&shaper, key.2, Some(key.1), None, &[]);
                self.plans.push((key, plan));
                self.plans.len() - 1
            });
            let options = harfrust::ShapeOptions::new().plan(Some(&self.plans[known].1));
            shaper.shape(buffer, options)
        } else {
            shaper.shape(buffer, harfrust::ShapeOptions::new())
        };

        // The glyphs come from left to right, also for right-to-left text: there the clusters fall.
        let px_scale = self.metrics[metrics].px_scale_factor;
        let mut found: Vec<(usize, Cluster)> = Vec::new();
        for (info, pos) in
            core::iter::zip(shaped.glyph_infos(), shaped.glyph_positions())
        {
            let start = info.cluster as usize;
            let is_new = found.last().is_none_or(|(last, _)| *last != start);
            if is_new {
                let piece = self.pieces.len();
                found.push((
                    start,
                    Cluster {
                        pieces: piece..piece,
                        advance_px: 0.0,
                        lead_px: 0.0,
                    },
                ));
            }
            let Some((_, cluster)) = found.last_mut() else {
                continue;
            };
            let chr = run
                .text
                .get(start..)
                .and_then(|text| text.chars().next())
                .unwrap_or(char::REPLACEMENT_CHARACTER);
            let glyph_id = skrifa::GlyphId::new(info.glyph_id);
            let mut advance_px = pos.x_advance as f32 * px_scale;
            let mut piece = Piece {
                source: PieceSource::Outline {
                    face: face_key,
                    glyph_id,
                    is_cjk: is_cjk(chr),
                },
                metrics,
                x_px: cluster.advance_px + pos.x_offset as f32 * px_scale,
                y_px: -(pos.y_offset as f32 * px_scale),
            };

            // The special widths of upstream's `layout_shaped_run`.
            let spaces = match chr {
                '\t' => Some(tab_size),
                '\u{2009}' | '\u{202F}' => Some(thin_space_width),
                _ => None,
            };
            if let Some(spaces) = spaces {
                let (_, space) = fonts.glyph_info(ctx.family, ' ', &self.metrics[metrics]);
                advance_px = spaces * space.advance_width_unscaled.0 * px_scale;
            }

            if glyph_id == skrifa::GlyphId::NOTDEF {
                if is_combining_mark(chr) || !is_new {
                    continue;
                }
                (piece, advance_px) =
                    self.missing_glyph(fonts, ctx, &run.text[start..], chr, spaces.map(|_| advance_px));
            }

            self.pieces.push(piece);
            cluster.pieces.end = self.pieces.len();
            cluster.advance_px += advance_px;
        }

        if rtl {
            // Back to reading order, also inside the clusters: a letter in front of its marks.
            found.reverse();
            for (_, cluster) in &found {
                self.pieces[cluster.pieces.clone()].reverse();
            }
        }
        let ends: Vec<usize> = found
            .iter()
            .skip(1)
            .map(|(start, _)| *start)
            .chain([run.text.len()])
            .collect();
        let mut covered = 0;
        for ((_, cluster), end) in core::iter::zip(found, ends) {
            // `covered` and not the start the shaper gives: no char may get lost, whatever a font does.
            let Some(text) = run.text.get(covered..end).filter(|text| !text.is_empty()) else {
                continue;
            };
            covered = end;
            self.push_cluster(ctx, paragraph, text, cluster, metrics, leading_px, !rtl);
        }
        if covered < run.text.len() {
            // A font that deletes everything it is given.
            let piece = self.pieces.len();
            let nothing = Cluster {
                pieces: piece..piece,
                advance_px: 0.0,
                lead_px: 0.0,
            };
            self.push_cluster(ctx, paragraph, &run.text[covered..], nothing, metrics, leading_px, !rtl);
        }
        shaped.clear()
    }

    /// A char the font of the run has no glyph for: as in upstream's `layout_shaped_run`.
    fn missing_glyph(
        &mut self,
        fonts: &mut FontsImpl,
        ctx: &ShapingContext,
        text: &str,
        chr: char,
        fixed_advance_px: Option<f32>,
    ) -> (Piece, f32) {
        let cluster_text = unicode_segmentation::UnicodeSegmentation::graphemes(text, true)
            .next()
            .unwrap_or_default();
        let metrics = self.metrics.len();
        if let Some(raster) = fonts.rasterize_cluster(
            FontPriority::Lowest,
            ctx.family,
            cluster_text,
            ctx.pixels_per_point,
            ctx.font_size,
        ) {
            self.metrics.push(ctx.font_metrics.clone());
            let piece = Piece {
                source: PieceSource::Raster(raster.allocation),
                metrics,
                x_px: 0.0,
                y_px: 0.0,
            };
            return (piece, raster.advance_px);
        }

        let face = fonts.resolve_face(ctx.family, chr);
        let face_metrics = fonts
            .face(face)
            .map(|face| {
                face.styled_metrics(ctx.pixels_per_point, ctx.font_size, &Default::default())
            })
            .unwrap_or_default();
        let (_, info) = fonts.glyph_info(ctx.family, chr, &face_metrics);
        if info.id == Some(skrifa::GlyphId::NOTDEF) {
            fonts.on_missing_glyph(ctx.family, cluster_text);
        }
        let advance_px = fixed_advance_px
            .unwrap_or(info.advance_width_unscaled.0 * face_metrics.px_scale_factor);
        self.metrics.push(face_metrics);
        let piece = Piece {
            source: match info.id {
                Some(glyph_id) => PieceSource::Outline {
                    face,
                    glyph_id,
                    is_cjk: is_cjk(chr),
                },
                None => PieceSource::Nothing,
            },
            metrics,
            x_px: 0.0,
            y_px: 0.0,
        };
        (piece, advance_px)
    }

    /// One glyph per char of the cluster; the first one holds its whole width until the rows are known.
    #[expect(clippy::too_many_arguments)]
    fn push_cluster(
        &mut self,
        ctx: &mut ShapingContext,
        paragraph: &mut Paragraph,
        text: &str,
        mut cluster: Cluster,
        metrics: usize,
        leading_px: &mut f32,
        letter_spacing: bool,
    ) {
        cluster.lead_px = core::mem::take(leading_px);
        // Space between joined letters would tear them apart.
        if letter_spacing && !ctx.is_first_glyph_in_section {
            cluster.lead_px += ctx.extra_letter_spacing * ctx.pixels_per_point;
        }
        ctx.is_first_glyph_in_section = false;
        paragraph.cursor_x_px += cluster.lead_px;

        let metrics = &self.metrics[metrics];
        for (i, chr) in text.chars().enumerate() {
            let advance_px = if i == 0 { cluster.advance_px } else { 0.0 };
            let mut glyph = ctx.glyph(chr, 0, advance_px, metrics, GlyphAllocation::default());
            glyph.pos.x = paragraph.cursor_x_px / ctx.pixels_per_point;
            glyph.first_vertex = if i == 0 {
                self.clusters.len() as u32 + 1
            } else {
                CLUSTER_TAIL
            };
            paragraph.glyphs.push(glyph);
            paragraph.cursor_x_px += advance_px;
        }
        self.clusters.push(cluster);
    }

    /// Put the glyphs of every row into visual order and give them their pixels.
    pub fn reorder_rows(
        &self,
        fonts: &mut FontsImpl,
        pixels_per_point: f32,
        job: &LayoutJob,
        rows: &mut [PlacedRow],
    ) {
        let mut char_index = 0;
        for placed_row in rows {
            let row = Arc::make_mut(&mut placed_row.row);
            row.complex = true;
            row.rtl = self.paragraph_is_rtl(char_index);
            let first_char = char_index;
            char_index += row.glyphs.len() + usize::from(placed_row.ends_with_newline);
            if !row.glyphs.is_empty() {
                self.reorder_row(fonts, pixels_per_point, first_char, row);
            }
            place_complex_row(pixels_per_point, placed_row, job);
        }
    }

    fn reorder_row(
        &self,
        fonts: &mut FontsImpl,
        pixels_per_point: f32,
        first_char: usize,
        row: &mut Row,
    ) {
        let paragraph_level = u8::from(row.rtl);
        let char_count = row.glyphs.len();

        // Rule L1: white space at the end of the line and before a tab, and the `…`, go with the paragraph.
        let mut levels: Vec<u8> = (0..char_count)
            .map(|i| self.levels.get(first_char + i).copied().unwrap_or(paragraph_level))
            .collect();
        let mut trailing = true;
        for (level, glyph) in core::iter::zip(&mut levels, &row.glyphs).rev() {
            let is_overflow = glyph.first_vertex == 0;
            trailing = is_overflow || glyph.chr == '\t' || (trailing && glyph.chr.is_whitespace());
            if trailing {
                *level = paragraph_level;
            }
            trailing &= !is_overflow;
        }

        // The clusters of the row in logical order.
        let mut items: Vec<(Range<usize>, u8)> = Vec::with_capacity(char_count);
        for (i, glyph) in row.glyphs.iter().enumerate() {
            match items.last_mut() {
                Some((chars, _)) if glyph.first_vertex == CLUSTER_TAIL => chars.end = i + 1,
                _ => items.push((i..i + 1, levels[i])),
            }
        }
        reorder_by_level(&mut items);

        let mut glyphs = core::mem::take(&mut row.glyphs);
        let mut pen_px: f32 = 0.0;
        for (chars, level) in items {
            let rtl = level % 2 == 1;
            let is_first = chars.start == 0;
            let glyph = glyphs[chars.start];
            if glyph.first_vertex == 0 {
                // The `…` already has its pixels.
                let advance_px = glyph.advance_width * pixels_per_point;
                let glyph = &mut glyphs[chars.start];
                glyph.pos.x = pen_px.round() / pixels_per_point;
                glyph.rtl = rtl;
                pen_px += advance_px;
                continue;
            }
            let Some(cluster) = self.clusters.get(glyph.first_vertex as usize - 1) else {
                // The rest of a cluster whose start is on another row. The line breaks do not make this.
                for glyph in &mut glyphs[chars] {
                    glyph.pos.x = pen_px / pixels_per_point;
                    glyph.first_vertex = 0;
                }
                continue;
            };

            // The line break already took away the space at the start of a row, except in front of a paragraph.
            let lead_px = if is_first {
                glyph.pos.x * pixels_per_point
            } else {
                cluster.lead_px
            };
            if !rtl {
                pen_px += lead_px;
            }
            self.place_cluster(
                fonts,
                pixels_per_point,
                cluster,
                pen_px,
                rtl,
                chars.start,
                &mut glyphs[chars],
                &mut row.extra_glyphs,
            );
            pen_px += cluster.advance_px;
            if rtl {
                pen_px += lead_px;
            }
        }
        // Painting goes through them next to `row.glyphs`.
        row.extra_glyphs.sort_by_key(|(owner, _)| *owner);
        row.glyphs = glyphs;
        row.size.x = pen_px / pixels_per_point;
    }

    /// `glyphs`: the chars of the cluster, whose left edge is at `left_px`.
    #[expect(clippy::too_many_arguments)]
    fn place_cluster(
        &self,
        fonts: &mut FontsImpl,
        pixels_per_point: f32,
        cluster: &Cluster,
        left_px: f32,
        rtl: bool,
        first_index: usize,
        glyphs: &mut [Glyph],
        extra_glyphs: &mut Vec<(u32, Glyph)>,
    ) {
        // Where the cursor may stand: before every letter, also inside a ligature, but not between a letter and
        // its marks. The width is shared out evenly, as Qt does.
        let text: String = glyphs.iter().map(|glyph| glyph.chr).collect();
        let mut starts = Vec::new();
        for grapheme in unicode_segmentation::UnicodeSegmentation::graphemes(text.as_str(), true) {
            starts.extend((0..grapheme.chars().count()).map(|i| i == 0));
        }
        let letters = starts.iter().filter(|is_start| **is_start).count().max(1);
        let letter_px = cluster.advance_px / letters as f32;
        let mut letter = 0;
        for (glyph, is_start) in core::iter::zip(glyphs.iter_mut(), starts) {
            letter += usize::from(is_start);
            let after = (letter as f32) * letter_px;
            let (x_px, width_px) = match (is_start, rtl) {
                (true, false) => (after - letter_px, letter_px),
                (true, true) => (cluster.advance_px - after, letter_px),
                (false, false) => (after, 0.0),
                (false, true) => (cluster.advance_px - after, 0.0),
            };
            glyph.pos.x = (left_px + x_px).round() / pixels_per_point;
            glyph.advance_width = width_px / pixels_per_point;
            glyph.rtl = rtl;
            glyph.cluster_tail = !is_start;
            glyph.first_vertex = 0;
        }

        for (i, piece) in self.pieces[cluster.pieces.clone()].iter().enumerate() {
            let metrics = &self.metrics[piece.metrics];
            let OutlineGlyph { allocation, x_px } = match piece.source {
                PieceSource::Outline {
                    face,
                    glyph_id,
                    is_cjk,
                } => fonts.allocate_glyph(
                    face,
                    metrics,
                    &ShapedGlyph {
                        glyph_id,
                        h_pos: left_px + piece.x_px,
                        is_cjk,
                    },
                ),
                PieceSource::Raster(allocation) => OutlineGlyph {
                    allocation,
                    x_px: (left_px + piece.x_px).round() as i32,
                },
                PieceSource::Nothing => continue,
            };
            if allocation.uv_rect.is_nothing() {
                continue;
            }
            let x = x_px as f32 / pixels_per_point;
            let draw = |glyph: &mut Glyph| {
                if !rtl && glyphs_is_single(cluster, letters) {
                    glyph.pos.x = x;
                }
                glyph.uv_rect = allocation.uv_rect;
                glyph.uv_rect.offset.x += x - glyph.pos.x;
                glyph.uv_rect.offset.y += piece.y_px / pixels_per_point;
                glyph.is_color = allocation.is_color;
                glyph.font_face_ascent = metrics.ascent;
                glyph.font_face_height = metrics.row_height;
            };
            if let Some(glyph) = glyphs.get_mut(i) {
                draw(glyph);
            } else if let Some(last) = glyphs.last() {
                // More images than chars, like a vowel sign of Tamil that stands on both sides of its letter.
                let mut extra = *last;
                draw(&mut extra);
                extra_glyphs.push(((first_index + glyphs.len() - 1) as u32, extra));
            }
        }
    }
}

/// Does the font say itself how Arabic letters join?
fn has_joining_rules(font: &skrifa::FontRef<'_>) -> bool {
    use skrifa::raw::TableProvider as _;
    font.gsub()
        .and_then(|gsub| gsub.feature_list())
        .is_ok_and(|features| {
            let mut records = features.feature_records().iter();
            records.any(|record| record.feature_tag() == skrifa::Tag::new(b"init"))
        })
}

/// Arabic, Persian and Urdu letters and the first of their presentation forms, which stand in the order alone,
/// end, start, middle. Letters with two forms join only to the letter before them.
const PRESENTATION_FORMS: [(char, u32, u32); 48] = [
    ('\u{0621}', 0xFE80, 1),
    ('\u{0622}', 0xFE81, 2),
    ('\u{0623}', 0xFE83, 2),
    ('\u{0624}', 0xFE85, 2),
    ('\u{0625}', 0xFE87, 2),
    ('\u{0626}', 0xFE89, 4),
    ('\u{0627}', 0xFE8D, 2),
    ('\u{0628}', 0xFE8F, 4),
    ('\u{0629}', 0xFE93, 2),
    ('\u{062A}', 0xFE95, 4),
    ('\u{062B}', 0xFE99, 4),
    ('\u{062C}', 0xFE9D, 4),
    ('\u{062D}', 0xFEA1, 4),
    ('\u{062E}', 0xFEA5, 4),
    ('\u{062F}', 0xFEA9, 2),
    ('\u{0630}', 0xFEAB, 2),
    ('\u{0631}', 0xFEAD, 2),
    ('\u{0632}', 0xFEAF, 2),
    ('\u{0633}', 0xFEB1, 4),
    ('\u{0634}', 0xFEB5, 4),
    ('\u{0635}', 0xFEB9, 4),
    ('\u{0636}', 0xFEBD, 4),
    ('\u{0637}', 0xFEC1, 4),
    ('\u{0638}', 0xFEC5, 4),
    ('\u{0639}', 0xFEC9, 4),
    ('\u{063A}', 0xFECD, 4),
    ('\u{0641}', 0xFED1, 4),
    ('\u{0642}', 0xFED5, 4),
    ('\u{0643}', 0xFED9, 4),
    ('\u{0644}', 0xFEDD, 4),
    ('\u{0645}', 0xFEE1, 4),
    ('\u{0646}', 0xFEE5, 4),
    ('\u{0647}', 0xFEE9, 4),
    ('\u{0648}', 0xFEED, 2),
    ('\u{0649}', 0xFEEF, 2),
    ('\u{064A}', 0xFEF1, 4),
    ('\u{0679}', 0xFB66, 4),
    ('\u{067E}', 0xFB56, 4),
    ('\u{0686}', 0xFB7A, 4),
    ('\u{0688}', 0xFB88, 2),
    ('\u{0691}', 0xFB8C, 2),
    ('\u{0698}', 0xFB8A, 2),
    ('\u{06A9}', 0xFB8E, 4),
    ('\u{06AF}', 0xFB92, 4),
    ('\u{06BE}', 0xFBAA, 4),
    ('\u{06C1}', 0xFBA6, 4),
    ('\u{06CC}', 0xFBFC, 4),
    ('\u{06D2}', 0xFBAE, 2),
];

fn presentation_forms(chr: char) -> Option<(u32, u32)> {
    let at = PRESENTATION_FORMS.binary_search_by_key(&chr, |(letter, ..)| *letter);
    at.ok().map(|at| (PRESENTATION_FORMS[at].1, PRESENTATION_FORMS[at].2))
}

/// For a font with Arabic letters but without rules for them (GNU Unifont, old fonts): `harfrust` would show
/// every letter as if it stood alone, HarfBuzz and Qt take the ready-made forms of Unicode, and so does this.
///
/// It knows only the common letters, and lam and alef stay two signs.
fn push_presentation_forms(
    buffer: &mut harfrust::UnicodeBuffer,
    font: &skrifa::FontRef<'_>,
    run: &RunText<'_>,
) {
    use skrifa::MetadataProvider as _;

    // The kashida and the zero-width joiner join on both sides.
    let forms_of = |chr: char| match chr {
        '\u{0640}' | '\u{200D}' => 4,
        _ => presentation_forms(chr).map_or(0, |(_, forms)| forms),
    };
    let not_a_mark = |chr: &char| *chr == '\u{200D}' || *chr == '\u{200C}' || !is_combining_mark(*chr);
    let charmap = font.charmap();
    let mut joins_before =
        run.before.chars().rev().find(not_a_mark).is_some_and(|chr| forms_of(chr) == 4);
    for (at, chr) in run.text.char_indices() {
        let mut shown = chr;
        if not_a_mark(&chr) {
            let mut rest = run.text[at + chr.len_utf8()..].chars().chain(run.after.chars());
            let joins_after =
                forms_of(chr) == 4 && rest.find(not_a_mark).is_some_and(|next| 2 <= forms_of(next));
            if let Some((first, forms)) = presentation_forms(chr) {
                let form = match (joins_before && 2 <= forms, joins_after) {
                    (false, false) => 0,
                    (true, false) => 1,
                    (false, true) => 2,
                    (true, true) => 3,
                };
                shown = char::from_u32(first + form)
                    .filter(|form| charmap.map(*form).is_some())
                    .unwrap_or(chr);
            }
            joins_before = forms_of(chr) == 4;
        }
        buffer.add(shown, at as u32);
    }
}

/// One letter, one image: its place is the place of the image, as in upstream's layout.
fn glyphs_is_single(cluster: &Cluster, letters: usize) -> bool {
    letters == 1 && cluster.pieces.len() == 1
}

/// Split `text` where the level or the script changes. `levels` starts at the first char of `text`.
fn split_by_level_and_script(text: &str, levels: &[u8]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut current: Option<(u8, Script)> = None;
    for ((at, chr), &level) in core::iter::zip(text.char_indices(), levels) {
        let script = match chr.script() {
            Script::Common | Script::Inherited | Script::Unknown => None,
            script => Some(script),
        };
        let Some((run_level, run_script)) = &mut current else {
            current = Some((level, script.unwrap_or(Script::Common)));
            continue;
        };
        let same_script = script.is_none_or(|script| {
            *run_script == Script::Common || *run_script == script
        });
        // A mark never leaves its letter.
        if (*run_level == level && same_script) || is_combining_mark(chr) {
            if *run_script == Script::Common
                && let Some(script) = script
            {
                *run_script = script;
            }
        } else {
            parts.push(start..at);
            start = at;
            current = Some((level, script.unwrap_or(Script::Common)));
        }
    }
    if start < text.len() {
        parts.push(start..text.len());
    }
    parts
}

/// Rule L2 of the bidirectional algorithm: from the highest level to the lowest odd one, turn every part of that
/// level or above around.
fn reorder_by_level<T>(items: &mut [(T, u8)]) {
    let highest = items.iter().map(|(_, level)| *level).max().unwrap_or(0);
    for level in (1..=highest).rev() {
        let mut at = 0;
        while at < items.len() {
            let len = items[at..]
                .iter()
                .take_while(|(_, item_level)| level <= *item_level)
                .count();
            items[at..at + len].reverse();
            at += len + 1;
        }
    }
}

/// `LayoutJob::halign` for a row in visual order. The white space at the end of the line does not count.
///
/// `LayoutJob::justify` is not done for these rows: space between joined letters would tear them apart.
fn place_complex_row(pixels_per_point: f32, placed_row: &mut PlacedRow, job: &LayoutJob) {
    if job.halign == Align::LEFT {
        return; // Right-to-left rows go to the right edge in `align_rtl_rows`.
    }
    let row = Arc::make_mut(&mut placed_row.row);
    if row.glyphs.is_empty() {
        return;
    }
    if !job.keep_trailing_whitespace {
        let ink = |glyph: &&Glyph| !glyph.chr.is_whitespace() && 0.0 < glyph.advance_width;
        let left = row.glyphs.iter().filter(ink).map(|g| g.pos.x).reduce(f32::min);
        let right = row.glyphs.iter().filter(ink).map(|g| g.max_x()).reduce(f32::max);
        if let (Some(left), Some(right)) = (left, right) {
            for glyph in &mut row.glyphs {
                glyph.pos.x -= left;
            }
            for (_, glyph) in &mut row.extra_glyphs {
                glyph.pos.x -= left;
            }
            row.size.x = right - left;
        }
    }
    let x = match job.halign {
        Align::LEFT => 0.0,
        Align::Center => -0.5 * row.size.x,
        Align::RIGHT => -row.size.x,
    };
    placed_row.pos.x = x.round_to_pixels(pixels_per_point);
}

/// Start the rows of right-to-left paragraphs at the right edge of the text, which is `width` wide.
///
/// Returns `false` if there are none.
pub(super) fn align_rtl_rows(
    rows: &mut [PlacedRow],
    halign: Align,
    width: f32,
    pixels_per_point: f32,
) -> bool {
    if halign != Align::LEFT {
        return false;
    }
    let mut any = false;
    for placed_row in rows.iter_mut().filter(|placed_row| placed_row.row.rtl) {
        any = true;
        placed_row.pos = pos2(
            (width - placed_row.row.size.x).max(0.0),
            placed_row.pos.y,
        )
        .round_to_pixels(pixels_per_point);
    }
    any
}

/// ## Cursors and selections in rows that may have right-to-left parts
impl Row {
    /// The parts of the row, from left to right, that show the chars `chars` of it: `(left, right)` pairs in
    /// the coordinates of the row. Text in one direction gives one part, mixed text can give several.
    pub fn char_range_spans(&self, chars: Range<usize>) -> Vec<(f32, f32)> {
        let end = chars.end.min(self.glyphs.len());
        let Some(glyphs) = self.glyphs.get(chars.start.min(end)..end) else {
            return Vec::new();
        };
        let (Some(first), Some(last)) = (glyphs.first(), glyphs.last()) else {
            return Vec::new();
        };
        if !self.complex {
            return vec![(first.pos.x, last.max_x())];
        }
        let mut spans: Vec<(f32, f32)> = glyphs
            .iter()
            .filter(|glyph| 0.0 < glyph.advance_width)
            .map(|glyph| (glyph.pos.x, glyph.max_x()))
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        spans.dedup_by(|next, span| {
            // The places are rounded to pixels and the widths are not.
            let joined = next.0 <= span.1 + 1.0;
            if joined {
                span.1 = span.1.max(next.1);
            }
            joined
        });
        spans
    }

    /// [`Self::char_at`] in visual order.
    pub(super) fn complex_char_at(&self, desired_x: f32) -> usize {
        let distance = |glyph: &Glyph| (glyph.pos.x - desired_x).max(desired_x - glyph.max_x());
        let Some((index, glyph)) = self
            .glyphs
            .iter()
            .enumerate()
            .filter(|(_, glyph)| !glyph.cluster_tail)
            .min_by(|(_, a), (_, b)| {
                // Inside of a glyph is as near as it gets; the wider one wins over an invisible one.
                distance(a)
                    .max(0.0)
                    .total_cmp(&distance(b).max(0.0))
                    .then(b.advance_width.total_cmp(&a.advance_width))
            })
        else {
            return 0;
        };
        let in_left_half = desired_x < glyph.logical_rect().center().x;
        if in_left_half == glyph.rtl {
            self.next_cursor_column(index)
        } else {
            index
        }
    }

    /// [`Self::x_offset`] in visual order: the edge where the char at `column` starts.
    pub(super) fn complex_x_offset(&self, column: usize) -> f32 {
        if let Some(glyph) = self.glyphs.get(column) {
            if glyph.rtl { glyph.max_x() } else { glyph.pos.x }
        } else if let Some(last) = self.glyphs.last() {
            if last.rtl { last.pos.x } else { last.max_x() }
        } else {
            0.0
        }
    }

    /// The next column the cursor can stand at: not between a letter and its marks.
    pub(super) fn next_cursor_column(&self, column: usize) -> usize {
        let tail = self
            .glyphs
            .iter()
            .skip(column + 1)
            .take_while(|glyph| glyph.cluster_tail)
            .count();
        column + 1 + tail
    }

    /// See [`Self::next_cursor_column`].
    pub(super) fn previous_cursor_column(&self, column: usize) -> usize {
        let tail = self
            .glyphs
            .iter()
            .take(column)
            .rev()
            .take_while(|glyph| glyph.cluster_tail)
            .count();
        column.saturating_sub(1 + tail)
    }
}
