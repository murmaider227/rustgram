//! Notes over the content (`Ui::Toast`, `ui/toast/toast_widget.cpp`): lines are wrapped inside the place
//! they are shown in.

use egui::{Color32, CornerRadius, FontId, Painter, Pos2, Rect, Vec2};
use tg_ui::toast::NoteQueue;

/// `st::defaultToast`: margins, padding and the widest note.
pub const MARGIN: f32 = 13.0;
const PADDING_X: f32 = 19.0;
const PADDING_Y: f32 = 12.5;
const MAX_WIDTH: f32 = 480.0;

/// The width a note may have in a place `available` wide, with its padding.
#[must_use]
pub fn max_width(available: f32) -> f32 {
    MAX_WIDTH.min(available - 2.0 * MARGIN).max(1.0)
}

/// The width of the text in [`max_width`].
#[must_use]
pub fn max_text_width(available: f32) -> f32 {
    (max_width(available) - 2.0 * PADDING_X).max(1.0)
}

/// Notes of a chat or a window: those of one moment are shown one after the other, each for its own
/// time ([`NoteQueue`]).
#[derive(Debug, Clone, Default)]
pub struct Notes(NoteQueue<Note>);

#[derive(Debug, Clone)]
struct Note {
    text: String,
    seconds: f64,
}

impl PartialEq for Note {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Notes {
    /// Shows `text` for `seconds`; `now` is in seconds too.
    pub fn show(&mut self, text: String, seconds: f64, now: f64) {
        self.0.show(Note { text, seconds }, now);
    }

    /// [`Self::show`] for a note about a payment: it is never dropped.
    pub fn show_payment(&mut self, text: String, seconds: f64, now: f64) {
        self.0.show_payment(Note { text, seconds }, now);
    }

    /// What is on screen now.
    pub fn at(&mut self, now: f64) -> Option<&str> {
        let note = self.0.at(now, |note| note.seconds)?;
        Some(&note.text)
    }

    /// The note that came last, on screen or still to come.
    #[must_use]
    pub fn last(&self) -> Option<&str> {
        self.0.last().map(|note| note.text.as_str())
    }

    /// How long that one is shown.
    #[must_use]
    pub fn last_seconds(&self) -> Option<f64> {
        self.0.last().map(|note| note.seconds)
    }
}

/// How long `text` is shown, in seconds: the time to read it, 2.6 to 8. tdesktop has no rule, its callers
/// give long notes more time one by one.
#[must_use]
pub fn seconds(text: &str) -> f64 {
    (1.2 + 0.06 * text.chars().count() as f64).clamp(2.6, 8.0)
}

/// Paints `text` at the bottom of `area`; more lines grow upwards. Returns the place of the note.
pub fn paint(painter: &Painter, area: Rect, text: &str) -> Rect {
    let galley = painter.layout(
        text.to_owned(),
        FontId::proportional(13.0),
        Color32::WHITE,
        max_text_width(area.width()),
    );
    let size = galley.size() + 2.0 * Vec2::new(PADDING_X, PADDING_Y);
    let note = Rect::from_min_size(
        Pos2::new(
            area.center().x - size.x / 2.0,
            (area.bottom() - MARGIN - size.y).max(area.top() + MARGIN),
        ),
        size,
    );
    painter.rect_filled(
        note,
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(28, 32, 36, 224),
    );
    painter.galley(
        note.min + Vec2::new(PADDING_X, PADDING_Y),
        galley,
        Color32::WHITE,
    );
    note
}
