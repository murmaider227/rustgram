//! Text with right-to-left parts on top of `egui::Galley`.
//!
//! The layout itself (Unicode bidirectional algorithm, joined letters, cursor places) is in `vendor/epaint`, see
//! its `README.md`. A galley keeps one glyph per char in reading order, but in right-to-left text the *places* of
//! the glyphs fall from glyph to glyph, and in mixed text a range of chars can cover several pieces of a line. Code
//! that needs the place of a range of chars asks [`char_range_rects`] and does not look at glyphs itself.

use std::sync::Arc;

use egui::{Galley, Pos2, Rect};

/// Whether `text` is read from right to left: its first letter decides, as in `QString::isRightToLeft`.
#[must_use]
pub fn is_rtl(text: &str) -> bool {
    // Everything before the Hebrew block is encoded without these bytes.
    text.bytes().any(|byte| byte >= 0xD6)
        && text
            .split('\n')
            .map(unicode_bidi::get_base_direction)
            .find(|direction| *direction != unicode_bidi::Direction::Mixed)
            == Some(unicode_bidi::Direction::Rtl)
}

/// Whether a selection in `text` may consist of pieces that egui's own selection painting gets wrong.
#[must_use]
pub fn needs_own_selection(text: &str) -> bool {
    text.bytes().any(|byte| byte >= 0xD6)
        && text.chars().any(|c| {
            matches!(
                unicode_bidi::bidi_class(c),
                unicode_bidi::BidiClass::R
                    | unicode_bidi::BidiClass::AL
                    | unicode_bidi::BidiClass::AN
                    | unicode_bidi::BidiClass::RLE
                    | unicode_bidi::BidiClass::RLO
                    | unicode_bidi::BidiClass::RLI
            )
        })
}

/// Whether the last line of `text` that has any text is read from right to left.
#[must_use]
pub fn ends_rtl(text: &str) -> bool {
    text.trim_end().rsplit('\n').next().is_some_and(is_rtl)
}

/// `galley` with the lines of right-to-left paragraphs moved to the right edge of `width`, where tdesktop starts
/// them (`Renderer::initNextLine`: `Qt::AlignLeft` in a right-to-left paragraph is the right edge).
///
/// A galley without such lines, and one that already fills `width`, is returned as it is.
#[must_use]
pub fn align_rtl_rows(galley: Arc<Galley>, width: f32) -> Arc<Galley> {
    let shift = width - galley.rect.right();
    if !width.is_finite() || shift <= 0.0 || !galley.rows.iter().any(|row| row.row.rtl) {
        return galley;
    }
    let mut galley = Arc::unwrap_or_clone(galley);
    let pixels_per_point = galley.pixels_per_point.max(f32::MIN_POSITIVE);
    let shift = (shift * pixels_per_point).floor() / pixels_per_point;
    let mut mesh_bounds = Rect::NOTHING;
    for row in &mut galley.rows {
        if row.row.rtl {
            row.pos.x += shift;
        }
        mesh_bounds |= row.row.visuals.mesh_bounds.translate(row.pos.to_vec2());
    }
    galley.mesh_bounds = mesh_bounds;
    galley.rect.max.x = width;
    Arc::new(galley)
}

/// The rectangles that cover the chars `from..to` of a galley painted at `origin`: one per line in text of one
/// direction, more where the range is torn apart by the other direction.
#[must_use]
pub fn char_range_rects(galley: &Galley, origin: Pos2, from: usize, to: usize) -> Vec<Rect> {
    let mut rects = Vec::new();
    let mut row_start = 0usize;
    for placed in &galley.rows {
        let row_end = row_start + placed.row.glyphs.len();
        let start = from.max(row_start);
        let end = to.min(row_end);
        if start < end {
            let top = origin.y + placed.pos.y;
            let bottom = top + placed.row.size.y;
            for (left, right) in placed
                .row
                .char_range_spans(start - row_start..end - row_start)
            {
                let left = origin.x + placed.pos.x + left;
                let right = origin.x + placed.pos.x + right;
                if right > left {
                    rects.push(Rect::from_min_max(
                        Pos2::new(left, top),
                        Pos2::new(right, bottom),
                    ));
                }
            }
        }
        row_start = row_end + usize::from(placed.ends_with_newline);
    }
    rects
}

#[cfg(test)]
#[path = "bidi_tests.rs"]
mod tests;
