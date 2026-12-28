//! The date that floats at the top of the messages while they are scrolled
//! (`HistoryInner::scrollDateCheck`, `enumerateDates`).

use super::*;

/// `kScrollDateHideTimeout`.
const HIDE_AFTER_MS: i64 = 1000;
/// `st::historyDateFadeDuration`.
const FADE_MS: i64 = 200;

/// What was at the top of the view when its date was looked at last.
#[derive(Debug, Default)]
pub(super) struct ScrollDate {
    /// The chat, the message at the top and how far into it the view starts.
    top: Option<(PeerId, MsgId, i32)>,
    /// When the date began to show.
    shown_at: Option<i64>,
    /// When the messages moved last.
    moved_at: i64,
    /// How visible it was on the last frame.
    painted: f32,
}

impl ScrollDate {
    /// How visible the date is at `now_ms`, and when that changes next.
    fn opacity(&mut self, now_ms: i64) -> f32 {
        let Some(shown_at) = self.shown_at else {
            return 0.0;
        };
        let hides_at = self.moved_at + HIDE_AFTER_MS;
        if now_ms >= hides_at + FADE_MS {
            self.shown_at = None;
            return 0.0;
        }
        let part = |since: i64| ((now_ms - since) as f32 / FADE_MS as f32).clamp(0.0, 1.0);
        part(shown_at).min(1.0 - part(hides_at))
    }

    /// How long nothing changes from `now_ms` on: only the fades need every frame.
    fn still_for(&self, now_ms: i64) -> i64 {
        let whole = self.shown_at.unwrap_or(now_ms) + FADE_MS;
        let hides_at = self.moved_at + HIDE_AFTER_MS;
        if (whole..hides_at).contains(&now_ms) {
            hides_at - now_ms
        } else {
            16
        }
    }
}

impl HistoryInnerWidget {
    /// How visible the date above the item is that starts at `item_top`: once the view starts below
    /// that, the date that floats is painted instead of it (`dateInPlace` in `paintDate`).
    pub(super) fn date_in_place(&self, item_top: f32, view_top: f32) -> f32 {
        if item_top < view_top {
            1.0 - self.scroll_date.painted
        } else {
            1.0
        }
    }

    /// Paints the date of the message at the top of the view for as long as the messages move, and
    /// a second longer. A date that is whole in the view already is not painted twice.
    pub(super) fn paint_scroll_date(
        &mut self,
        ui: &Ui,
        list_rect: Rect,
        now_ms: i64,
        now_unix: i64,
        colors: &HistoryColors,
        fonts: &FontMetrics,
    ) {
        self.scroll_date.painted = 0.0;
        if self.is_scheduled() {
            return;
        }
        let view_top = self.scroll_offset_y.round() as i32;
        let badge = date_badge_height(fonts);
        let rows = self
            .list
            .visible_items_top_to_bottom(view_top, view_top + badge);
        let Some(first) = rows.first() else {
            self.scroll_date = ScrollDate::default();
            return;
        };
        let msg = &self.messages[first.index];
        let top = (self.peer_id, msg.id, view_top - first.top);
        let before = self.scroll_date.top.replace(top);
        // Not the place a chat opens at.
        if let Some(before) = before
            && before != top
        {
            if before.0 == top.0 {
                self.scroll_date.moved_at = now_ms;
                self.scroll_date.shown_at.get_or_insert(now_ms);
            } else {
                self.scroll_date.shown_at = None;
            }
        }
        let opacity = self.scroll_date.opacity(now_ms);
        if self.scroll_date.shown_at.is_none() {
            return;
        }
        let still = self.scroll_date.still_for(now_ms).cast_unsigned();
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(still));
        let shows_date = |index: usize| {
            let items = self.list.items();
            items
                .get(index)
                .is_some_and(|i| i.attach_state.display_date)
        };
        if opacity <= 0.0 || (shows_date(first.index) && view_top <= first.top) {
            return;
        }
        // The next date pushes this one out.
        let next = rows.iter().skip(1).find(|row| shows_date(row.index));
        let pushed = next.map_or(0, |row| (row.top - view_top - badge).min(0));
        self.scroll_date.painted = opacity;
        let label = format_date_separator(msg.date_unix, now_unix);
        let painter = ui
            .painter()
            .with_clip_rect(list_rect.intersect(ui.clip_rect()));
        let mut painter = painter;
        painter.multiply_opacity(opacity);
        let font = FontId::proportional(12.5);
        let width = painter.layout_no_wrap(label.clone(), font, colors.service_fg);
        let width = width.size().x.ceil() as i32;
        let place =
            count_service_date_rect(width, pushed, self.layout_width, self.layout_wide, fonts);
        let rect = Rect::from_min_size(
            list_rect.min + Vec2::new(place.x as f32, place.y as f32),
            Vec2::new(place.width as f32, place.height as f32),
        );
        paint_date_separator(&painter, rect, &label, colors);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_fades_need_every_frame() {
        let mut date = ScrollDate {
            shown_at: Some(1000),
            moved_at: 1100,
            ..ScrollDate::default()
        };
        assert_eq!(date.still_for(1100), 16, "it appears");
        assert_eq!((date.opacity(1300), date.still_for(1300)), (1.0, 800));
        assert_eq!((date.opacity(2200), date.still_for(2200)), (0.5, 16));
        assert_eq!(date.opacity(2300), 0.0);
        assert_eq!(date.shown_at, None);
    }
}
