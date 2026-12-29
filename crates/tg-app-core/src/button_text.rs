//! Buttons as wide as their words: a translation can be much longer than the English text.

use egui::{Align2, Color32, FontId, Painter, Rect};

/// Between the words of a button and its sides.
pub const BUTTON_PADDING: f32 = 10.0;

/// Truncates `text` with `'…'` so it fits strictly within `max_width` pixels.
///
/// Returns `(display_text, was_truncated)`.
#[must_use]
pub fn ellipsize_to_width(
    painter: &Painter,
    text: &str,
    font: &FontId,
    max_width: f32,
) -> (String, bool) {
    if max_width <= 4.0 || text.is_empty() {
        return (String::new(), !text.is_empty());
    }
    let full = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
    if full.size().x <= max_width {
        return (text.to_owned(), false);
    }
    let ellipsis = "…";
    let kept = tg_history::text_cut::longest_fitting_prefix(text, |prefix| {
        painter
            .layout_no_wrap(format!("{prefix}{ellipsis}"), font.clone(), Color32::WHITE)
            .size()
            .x
            <= max_width
    });
    (format!("{}{ellipsis}", text[..kept].trim_end()), true)
}

/// How wide buttons beside each other are: as their words need, at least `min`. When that is more
/// than `room`, with `gap` between them, each gives up a part, and its words end with "…"
/// ([`paint_button_label`]).
#[must_use]
pub fn button_widths(
    painter: &Painter,
    labels: &[&str],
    font: &FontId,
    min: f32,
    gap: f32,
    room: f32,
) -> Vec<f32> {
    let of = |label: &&str| {
        let galley = painter.layout_no_wrap((*label).to_owned(), font.clone(), Color32::WHITE);
        (galley.size().x + 2.0 * BUTTON_PADDING).ceil().max(min)
    };
    let mut widths: Vec<f32> = labels.iter().map(of).collect();
    let room = room - gap * labels.len().saturating_sub(1) as f32;
    let wanted: f32 = widths.iter().sum();
    if wanted > room {
        let part = (room / wanted).max(0.0);
        for width in &mut widths {
            *width = (*width * part).floor();
        }
    }
    widths
}

/// Writes the words of a button into its middle, cut where its sides are.
pub fn paint_button_label(
    painter: &Painter,
    rect: Rect,
    label: &str,
    font: FontId,
    color: Color32,
) {
    let (label, _) = ellipsize_to_width(painter, label, &font, rect.width() - BUTTON_PADDING);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, color);
}

/// How wide one button is: as `label` needs, at least `min` and never more than `room`.
#[must_use]
pub fn button_width(painter: &Painter, label: &str, font: &FontId, min: f32, room: f32) -> f32 {
    button_widths(painter, &[label], font, min, 0.0, room.max(min))[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_is_as_wide_as_its_words_until_there_is_no_room() {
        let ctx = egui::Context::default();
        let font = FontId::proportional(12.0);
        let long = "Beitrittsanfrage ablehnen";
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let of = |label: &str, room| button_width(painter, label, &font, 50.0, room);
            assert_eq!(of("Ok", 400.0), 50.0);
            let words = painter.layout_no_wrap(long.to_owned(), font.clone(), Color32::WHITE);
            assert!(of(long, 400.0) >= words.size().x + BUTTON_PADDING);
            assert_eq!(of(long, 80.0), 80.0);
            let (cut, is_cut) = ellipsize_to_width(painter, long, &font, 80.0 - BUTTON_PADDING);
            assert!(is_cut && cut.ends_with('…'));
        });
        output.textures_delta.clear();
    }
}
