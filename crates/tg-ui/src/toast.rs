//! Transient toast notifications with fade and edge-slide transitions.
//!
//! Port of `Telegram/lib_ui/ui/toast/toast.h`,
//! `Telegram/lib_ui/ui/toast/toast.cpp`, and
//! `Telegram/lib_ui/ui/toast/toast_widget.cpp`.

use std::collections::VecDeque;

use egui::{Area, CornerRadius, Id, Order, Pos2, Rect, Vec2};

use crate::anim::{Transition, interpolate_f32, with_alpha};
use crate::style::ToastStyle;
use crate::text::{RichText, build_layout_job};
use crate::widgets::buttons::{IconKind, paint_icon};

/// Screen edge where a toast attaches (or center fade when `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastAttach {
    /// Centered fade-in / fade-out toast.
    #[default]
    None,
    Top,
    Bottom,
    Left,
    Right,
}

/// Configuration for a toast notification (`Ui::Toast::Config`).
#[derive(Debug, Clone)]
pub struct ToastConfig {
    pub title: Option<String>,
    pub text: RichText,
    pub icon: Option<IconKind>,
    pub attach: ToastAttach,
    /// Hold duration in ms before fade/slide-out begins (tdesktop default: 2500ms).
    pub duration_ms: u32,
}

impl ToastConfig {
    /// Simple text toast with default hold duration (2500ms).
    pub fn simple(text: impl Into<String>) -> Self {
        Self {
            title: None,
            text: RichText::plain(text),
            icon: None,
            attach: ToastAttach::Bottom,
            duration_ms: 2500,
        }
    }

    /// Optional bold title above body text.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Optional leading icon.
    pub fn with_icon(mut self, icon: IconKind) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Set attachment edge (or `ToastAttach::None` for centered fade).
    pub fn with_attach(mut self, attach: ToastAttach) -> Self {
        self.attach = attach;
        self
    }

    /// Set hold duration in milliseconds.
    pub fn with_duration_ms(mut self, duration_ms: u32) -> Self {
        self.duration_ms = duration_ms;
        self
    }
}

/// Notes that come within this time after the shown one belong to the same moment, in seconds.
const SAME_MOMENT: f64 = 0.5;
/// So many notes wait at most: a longer row would tell of things long gone.
const MAX_WAITING: usize = 4;

/// One note of a [`NoteQueue`].
#[derive(Debug, Clone)]
struct Queued<T> {
    note: T,
    /// It is about money: it is never dropped, and has its whole time on screen.
    is_payment: bool,
    /// When it came.
    came: f64,
    /// Its place in the order they came.
    number: u64,
}

/// The notes of one place. Those of one moment are shown one after the other, each for its own
/// time; a note that comes later takes the place of the one on screen, and goes before older ones
/// that still wait. Notes about payments are always shown. Times are in seconds.
#[derive(Debug, Clone)]
pub struct NoteQueue<T> {
    shown: Option<(Queued<T>, f64)>,
    waiting: VecDeque<Queued<T>>,
    last_number: u64,
}

impl<T> Default for NoteQueue<T> {
    fn default() -> Self {
        Self {
            shown: None,
            waiting: VecDeque::new(),
            last_number: 0,
        }
    }
}

impl<T: PartialEq> NoteQueue<T> {
    /// Shows `note` now, or after the others of this moment. The same note is not shown twice.
    pub fn show(&mut self, note: T, now: f64) {
        self.push(note, false, now);
    }

    /// [`Self::show`] for a note about a payment: no other note takes its place.
    pub fn show_payment(&mut self, note: T, now: f64) {
        self.push(note, true, now);
    }

    fn push(&mut self, note: T, is_payment: bool, now: f64) {
        self.last_number += 1;
        let mut new = Queued {
            note,
            is_payment,
            came: now,
            number: self.last_number,
        };
        let Some((shown, since)) = &self.shown else {
            self.shown = Some((new, now));
            return;
        };
        if shown.note == new.note {
            // It was said again: it is read from the beginning.
            new.is_payment |= shown.is_payment;
            self.shown = Some((new, now));
            return;
        }
        if let Some(same) = self.waiting.iter_mut().find(|w| w.note == new.note) {
            same.is_payment |= is_payment;
            return;
        }
        if !shown.is_payment && now - since >= SAME_MOMENT {
            self.shown = Some((new, now));
            return;
        }
        if self.waiting.len() >= MAX_WAITING {
            let ordinary = self.waiting.iter().enumerate();
            let ordinary = ordinary.filter(|(_, waiting)| !waiting.is_payment);
            let oldest = ordinary.min_by_key(|(_, waiting)| waiting.number);
            if let Some((at, _)) = oldest {
                self.waiting.remove(at);
            } else if !is_payment {
                return;
            }
        }
        // Behind payments and its own moment, before what is older.
        let is_older = |w: &Queued<T>| !w.is_payment && now - w.came >= SAME_MOMENT;
        let at = self.waiting.iter().position(is_older);
        self.waiting.insert(at.unwrap_or(self.waiting.len()), new);
    }

    /// The note on screen and since when.
    pub fn shown(&self) -> Option<(&T, f64)> {
        self.shown
            .as_ref()
            .map(|(shown, since)| (&shown.note, *since))
    }

    /// The note that came last, on screen or still waiting.
    pub fn last(&self) -> Option<&T> {
        let shown = self.shown.iter().map(|(shown, _)| shown);
        let last = shown.chain(&self.waiting).max_by_key(|note| note.number);
        last.map(|last| &last.note)
    }

    /// The time of the shown note is over: the next one begins.
    pub fn next(&mut self, now: f64) {
        self.shown = self.waiting.pop_front().map(|note| (note, now));
    }

    /// Goes on when the shown note was there for the seconds `time_of` gives; returns what is on
    /// screen then.
    pub fn at(&mut self, now: f64, time_of: impl Fn(&T) -> f64) -> Option<&T> {
        if self
            .shown
            .as_ref()
            .is_some_and(|(shown, since)| now - since >= time_of(&shown.note))
        {
            self.next(now);
        }
        self.shown.as_ref().map(|(shown, _)| &shown.note)
    }
}

#[derive(Debug, Clone)]
struct ActiveToast {
    id: u64,
    config: ToastConfig,
}

impl PartialEq for ActiveToast {
    fn eq(&self, other: &Self) -> bool {
        let of = |toast: &Self| (toast.config.title.clone(), toast.config.text.text.clone());
        of(self) == of(other)
    }
}

/// Manages active toast notifications and paints them above window content.
#[derive(Debug, Default)]
pub struct ToastManager {
    /// The notes of each edge.
    places: Vec<(ToastAttach, NoteQueue<ActiveToast>)>,
    next_id: u64,
}

impl ToastManager {
    /// Create an empty toast manager.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows a toast on its edge: after the others of the same moment, or in the place of an older
    /// one ([`NoteQueue`]).
    pub fn show_toast(&mut self, ctx: &egui::Context, config: ToastConfig) {
        let now = ctx.input(|i| i.time);
        self.next_id += 1;
        let toast = ActiveToast {
            id: self.next_id,
            config,
        };
        let attach = toast.config.attach;
        let at = self.places.iter().position(|(place, _)| *place == attach);
        let at = at.unwrap_or_else(|| {
            self.places.push((attach, NoteQueue::default()));
            self.places.len() - 1
        });
        self.places[at].1.show(toast, now);
        ctx.request_repaint();
    }

    /// Clear all active toasts.
    pub fn clear(&mut self) {
        self.places.clear();
    }

    /// The text of the toast that came last.
    pub fn last_text(&self) -> Option<&str> {
        let last = self.places.iter().filter_map(|(_, notes)| notes.last());
        let last = last.max_by_key(|toast| toast.id);
        last.map(|toast| toast.config.text.text.as_str())
    }

    /// Number of currently live toasts.
    pub fn active_count(&self) -> usize {
        let shown = self.places.iter().filter(|(_, n)| n.shown().is_some());
        shown.count()
    }

    /// Advance and render all active toasts within `bounds` (normally `ctx.viewport_rect()`).
    pub fn paint(&mut self, ctx: &egui::Context, bounds: Rect, style: &ToastStyle) {
        let now = ctx.input(|i| i.time);
        for (_, notes) in &mut self.places {
            let Some((toast, since)) = notes.shown() else {
                continue;
            };
            let (in_ms, out_ms) = if toast.config.attach == ToastAttach::None {
                (
                    f64::from(style.duration_fade_in_ms.max(1)),
                    f64::from(style.duration_fade_out_ms.max(1)),
                )
            } else {
                let s = f64::from(style.duration_slide_ms.max(1));
                (s, s)
            };
            let hold = f64::from(toast.config.duration_ms);
            let mut elapsed_ms = ((now - since).max(0.0)) * 1000.0;
            if elapsed_ms >= in_ms + hold + out_ms {
                notes.next(now);
                elapsed_ms = 0.0;
            }
            let Some((toast, _)) = notes.shown() else {
                continue;
            };
            let hold = f64::from(toast.config.duration_ms);

            let level = if elapsed_ms < in_ms {
                let dt = (elapsed_ms / in_ms).clamp(0.0, 1.0);
                Transition::EaseOutCirc.eval(1.0, dt)
            } else if elapsed_ms < in_ms + hold {
                1.0
            } else {
                let dt = ((elapsed_ms - in_ms - hold) / out_ms).clamp(0.0, 1.0);
                1.0 - Transition::SineInOut.eval(1.0, dt)
            };

            paint_single_toast(ctx, bounds, toast, style, level);

            if elapsed_ms < in_ms || elapsed_ms >= in_ms + hold {
                ctx.request_repaint();
            } else {
                let rem = (in_ms + hold - elapsed_ms) / 1000.0;
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(rem.max(0.02)));
            }
        }
        self.places.retain(|(_, notes)| notes.shown().is_some());
    }
}

fn paint_single_toast(
    ctx: &egui::Context,
    bounds: Rect,
    toast: &ActiveToast,
    style: &ToastStyle,
    level: f64,
) {
    let mut combined = RichText::new();
    if let Some(title) = &toast.config.title {
        combined = combined.push_bold(title).push_plain("\n");
    }
    let offset = combined.text.len();
    combined.text.push_str(&toast.config.text.text);
    for sp in &toast.config.text.spans {
        combined.spans.push(crate::text::TextSpan {
            start: sp.start + offset,
            end: sp.end + offset,
            kind: sp.kind.clone(),
        });
    }

    let icon_pad = if toast.config.icon.is_some() {
        28.0
    } else {
        0.0
    };
    let max_text_w = (style.max_width - style.padding.horizontal() - icon_pad)
        .min(
            (bounds.width() - style.margin.horizontal() - style.padding.horizontal() - icon_pad)
                .max(60.0),
        )
        .max(60.0);

    let opacity = if toast.config.attach == ToastAttach::None {
        level
    } else {
        level.clamp(0.0, 1.0)
    };
    let fg = with_alpha(style.fg, opacity);
    let bg = with_alpha(style.bg, opacity);

    let job = build_layout_job(
        &combined,
        &style.style,
        &style.palette,
        fg,
        max_text_w,
        None,
        true,
    );
    let galley = ctx.fonts_mut(|f| f.layout_job(job));

    let width = (galley.size().x + style.padding.horizontal() + icon_pad)
        .clamp(style.min_width, style.max_width);
    let height = (galley.size().y + style.padding.vertical()).max(36.0);

    let middle_x = bounds.center().x - width * 0.5;
    let middle_y = bounds.center().y - height * 0.5;
    let t = level as f32;

    let pos = match toast.config.attach {
        ToastAttach::None => Pos2::new(middle_x, middle_y),
        ToastAttach::Top => Pos2::new(
            middle_x,
            interpolate_f32(bounds.min.y - height, bounds.min.y + style.margin.top, t),
        ),
        ToastAttach::Bottom => Pos2::new(
            middle_x,
            interpolate_f32(bounds.max.y, bounds.max.y - height - style.margin.bottom, t),
        ),
        ToastAttach::Left => Pos2::new(
            interpolate_f32(bounds.min.x - width, bounds.min.x + style.margin.left, t),
            middle_y,
        ),
        ToastAttach::Right => Pos2::new(
            interpolate_f32(bounds.max.x, bounds.max.x - width - style.margin.right, t),
            middle_y,
        ),
    };

    Area::new(Id::unique(("tg_toast", toast.id)))
        .order(Order::Foreground)
        .interactable(false)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
            let r = style.radius.round().clamp(0.0, 255.0) as u8;
            ui.painter().rect_filled(rect, CornerRadius::same(r), bg);

            if let Some(icon) = toast.config.icon {
                let icon_rect = Rect::from_center_size(
                    Pos2::new(rect.min.x + style.padding.left + 8.0, rect.center().y),
                    Vec2::splat(16.0),
                );
                paint_icon(ui.painter(), icon_rect, icon, fg);
            }

            let text_pos = Pos2::new(
                rect.min.x + style.padding.left + icon_pad,
                rect.center().y - galley.size().y * 0.5,
            );
            ui.painter().galley(text_pos, galley, fg);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(notes: &mut NoteQueue<&'static str>, from: f64, till: f64) -> Vec<(&'static str, f64)> {
        let mut seen: Vec<(&str, f64)> = Vec::new();
        let mut now = from;
        while now < till {
            // A long note has more time.
            let shown = notes.at(now, |note| if note.len() > 5 { 6.0 } else { 3.0 });
            let shown = shown.copied().unwrap_or("-");
            if seen.last().is_none_or(|(last, _)| *last != shown) {
                seen.push((shown, now - from));
            }
            now += 0.5;
        }
        seen
    }

    #[test]
    fn notes_of_one_moment_come_one_after_the_other_each_for_its_own_time() {
        let mut notes = NoteQueue::default();
        for note in ["one", "a long one", "one", "three", "three"] {
            notes.show(note, 10.0);
        }
        assert_eq!(notes.last(), Some(&"three"));
        let seen = row(&mut notes, 10.0, 24.0);
        assert_eq!(
            seen,
            [
                ("one", 0.0),
                ("a long one", 3.0),
                ("three", 9.0),
                ("-", 12.0)
            ]
        );
    }

    #[test]
    fn a_later_note_takes_the_place_of_the_one_on_screen() {
        let mut notes = NoteQueue::default();
        notes.show("old", 0.0);
        notes.show("new", 1.5);
        assert_eq!(notes.shown(), Some((&"new", 1.5)));
        assert_eq!(notes.last(), Some(&"new"));
    }

    #[test]
    fn a_note_about_a_payment_is_never_lost() {
        let mut notes = NoteQueue::default();
        notes.show("0", 0.0);
        notes.show_payment("paid?", 0.0);
        for note in ["1", "2", "3", "4", "5", "6"] {
            notes.show(note, 0.1);
        }
        let seen = row(&mut notes, 0.1, 2.0);
        assert_eq!(seen, [("0", 0.0)]);
        // A later one does not take its place either.
        assert_eq!(notes.at(3.0, |_| 3.0), Some(&"paid?"));
        notes.show("7", 4.0);
        assert_eq!(notes.at(5.9, |_| 3.0), Some(&"paid?"));
        assert_eq!(notes.at(6.1, |_| 3.0), Some(&"7"), "and not after 4, 5, 6");
        assert_eq!(notes.at(9.2, |_| 3.0), Some(&"4"));

        let mut notes = NoteQueue::default();
        let all = ["a", "b", "c", "d", "e", "f", "g"];
        for note in all {
            notes.show_payment(note, 0.0);
        }
        let seen = row(&mut notes, 0.0, 30.0);
        let seen: Vec<_> = seen.into_iter().map(|s| s.0).collect();
        assert_eq!(seen, ["a", "b", "c", "d", "e", "f", "g", "-"]);
    }

    #[test]
    fn a_later_note_does_not_wait_for_the_older_ones() {
        let mut notes = NoteQueue::default();
        for note in ["1", "2", "3", "4"] {
            notes.show(note, 0.0);
        }
        notes.show("new", 1.0);
        assert_eq!(notes.shown(), Some((&"new", 1.0)));
        assert_eq!(notes.last(), Some(&"new"));
        assert_eq!(notes.at(4.0, |_| 3.0), Some(&"2"), "then the others");
        // One that has just begun is still seen, but nothing else before the new one.
        notes.show("newer", 4.2);
        assert_eq!(notes.last(), Some(&"newer"));
        assert_eq!(notes.at(7.0, |_| 3.0), Some(&"newer"));
    }

    #[test]
    fn the_row_does_not_grow_without_an_end() {
        let mut notes = NoteQueue::default();
        for note in ["0", "1", "2", "3", "4", "5", "6", "7"] {
            notes.show(note, 0.0);
        }
        let seen: Vec<_> = row(&mut notes, 0.0, 60.0)
            .into_iter()
            .map(|s| s.0)
            .collect();
        assert_eq!(
            seen,
            ["0", "4", "5", "6", "7", "-"],
            "the first and the newest"
        );
    }
}
