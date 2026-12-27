//! View-once and timed photos and videos in the media viewer.
//!
//! Port of the self-destruct part of `OverlayWidget` (`media/view/media_view_overlay_widget.cpp`):
//! `markTimedMediaRead`, `checkSingleViewMediaBurn`, `refreshTtlBadge`, `_ttlDeferredClose`.
//!
//! Internal design differs from tdesktop in one point: tdesktop marks the media viewed as soon
//! as the viewer gets the message, before the file is there. Here it counts as viewed only once
//! its first frame is painted, so media that fails to load stays unopened.

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Stroke, Ui, Vec2};
use tg_ui::fonts::font_id_from_style;
use tg_ui::tg_style::st;

use crate::media::backend::{DisappearingMedia, MediaItem, MediaItemKind};
use crate::media::style::{
    MEDIAVIEW_CONTROL_FG, MEDIAVIEW_SAVE_MSG_BG, MEDIAVIEW_SAVE_MSG_FG, MediaColors,
    paint_centered_style_icon,
};

/// What the owner of the viewer has to do about self-destructing media it showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisappearingEvent {
    /// The first frame of received media is on screen: it is viewed from now on.
    Shown {
        /// Chat peer ID.
        peer_id: i64,
        /// Message ID.
        msg_id: i32,
    },
    /// Received view-once media that was shown is closed: it expires.
    Burned {
        /// Chat peer ID.
        peer_id: i64,
        /// Message ID.
        msg_id: i32,
    },
}

/// The self-destructing item the viewer shows now.
#[derive(Debug, Clone, Copy)]
pub(super) struct ShownDisappearing {
    media: DisappearingMedia,
    peer_id: i64,
    msg_id: i32,
    shown: bool,
    /// When the countdown of timed media ends, on the viewer's clock.
    destroy_at_ms: Option<i64>,
}

impl ShownDisappearing {
    pub(super) fn new(media: DisappearingMedia, item: &MediaItem, now_ms: i64) -> Self {
        Self {
            media,
            peer_id: item.peer_id,
            msg_id: item.msg_id,
            shown: false,
            destroy_at_ms: media
                .destroy_in_ms
                .map(|left| now_ms.saturating_add(left.max(0))),
        }
    }

    /// The current frame shows the picture. Returns the event to report, once.
    pub(super) fn first_frame(&mut self, now_ms: i64) -> Option<DisappearingEvent> {
        if self.shown {
            return None;
        }
        self.shown = true;
        if !self.media.incoming {
            return None;
        }
        if !self.media.is_single_view() && self.destroy_at_ms.is_none() {
            let ttl_ms = i64::from(self.media.ttl_seconds).saturating_mul(1000);
            self.destroy_at_ms = Some(now_ms.saturating_add(ttl_ms));
        }
        Some(DisappearingEvent::Shown {
            peer_id: self.peer_id,
            msg_id: self.msg_id,
        })
    }

    /// The viewer closes: view-once media that was shown is used up
    /// (`OverlayWidget::checkSingleViewMediaBurn`).
    pub(super) fn closed(self) -> Option<DisappearingEvent> {
        (self.shown && self.media.incoming && self.media.is_single_view()).then_some(
            DisappearingEvent::Burned {
                peer_id: self.peer_id,
                msg_id: self.msg_id,
            },
        )
    }

    /// Milliseconds until timed media is destroyed, `None` while no countdown runs.
    pub(super) fn left_ms(&self, now_ms: i64) -> Option<i64> {
        self.destroy_at_ms.map(|at| (at - now_ms).max(0))
    }

    /// The date line of the footer with the countdown (`OverlayWidget::updateControls`).
    pub(super) fn date_text(&self, date_text: &str, now_ms: i64) -> Option<String> {
        let left_secs = self.left_ms(now_ms)?.saturating_add(999) / 1000;
        let time = tg_lang::tr::lng_seconds_tiny(left_secs);
        Some(format!(
            "{date_text} \u{00B7} {}",
            tg_lang::tr::lng_mediaview_ttl_in(&time)
        ))
    }

    /// `lng_mediaview_disappearing_photo` / `_video` (`OverlayWidget::updateHeader`).
    pub(super) fn header_text(kind: MediaItemKind) -> String {
        if kind == MediaItemKind::Photo {
            tg_lang::tr::lng_mediaview_disappearing_photo()
        } else {
            tg_lang::tr::lng_mediaview_disappearing_video()
        }
    }

    /// The "once" badge in the top right corner and its hint (`OverlayWidget::refreshTtlBadge`,
    /// `updateTtlBadgePosition`). Timed media has its countdown in the footer instead.
    pub(super) fn paint_badge(
        &self,
        ui: &Ui,
        viewport_rect: Rect,
        kind: MediaItemKind,
        colors: &MediaColors<'_>,
    ) {
        if !self.media.is_single_view() {
            return;
        }
        let painter = ui.painter();
        let size = st::ttl_media_badge_size.0 as f32;
        let skip = st::mediaview_ttl_skip.0 as f32;
        let title_height = st::mediaview_title_button.height.0 as f32;
        let badge = Rect::from_min_size(
            Pos2::new(
                viewport_rect.max.x - skip - size,
                viewport_rect.min.y + title_height + skip,
            ),
            Vec2::splat(size),
        );
        painter.circle_filled(badge.center(), size / 2.0, Color32::from_black_alpha(102));
        painter.circle_stroke(
            badge.center(),
            size / 2.0,
            Stroke::new(
                st::ttl_media_badge_line.0 as f32,
                colors.color_or("mediaviewControlFg", MEDIAVIEW_CONTROL_FG),
            ),
        );
        paint_centered_style_icon(ui.ctx(), painter, &st::ttl_media_once_icon, badge, colors);

        if !self.media.incoming {
            return;
        }
        let text = if kind == MediaItemKind::Photo {
            tg_lang::tr::lng_ttl_photo_tooltip_in()
        } else {
            tg_lang::tr::lng_ttl_video_tooltip_in()
        };
        let galley = painter.layout_no_wrap(
            text,
            font_id_from_style(st::mediaview_font),
            colors.color_or("mediaviewSaveMsgFg", MEDIAVIEW_SAVE_MSG_FG),
        );
        let padding = Vec2::new(12.0, 8.0);
        let tooltip_size = galley.size() + 2.0 * padding;
        let tooltip = Align2::RIGHT_TOP.anchor_size(
            Pos2::new(
                badge.max.x,
                badge.max.y + st::mediaview_ttl_tooltip_skip.0 as f32,
            ),
            tooltip_size,
        );
        painter.rect_filled(
            tooltip,
            CornerRadius::same(8),
            colors.color_or("mediaviewSaveMsgBg", MEDIAVIEW_SAVE_MSG_BG),
        );
        painter.galley(tooltip.min + padding, galley, Color32::WHITE);
    }
}
