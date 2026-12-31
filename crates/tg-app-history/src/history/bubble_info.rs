//! Bottom info (views, edited mark, time, ticks) and reaction chips of a message bubble
//! (`history/view/history_view_bottom_info.cpp`, `reactions/history_view_reactions.cpp`).
//!
//! The widths given to the `tg-history` layout are measured with the same fonts and strings
//! this module paints, so the time fits after the last text line or reaction chip exactly when
//! the layout says it does.

use egui::{Color32, CornerRadius, FontId, Painter, Pos2, Rect, Vec2};
use tg_history::consts::{
    FontMetrics, HISTORY_PIN_WIDTH, HISTORY_SEND_STATE_POSITION, HISTORY_SEND_STATE_SPACE,
    HISTORY_SILENT_WIDTH, HISTORY_VIEWS_SPACE, HISTORY_VIEWS_WIDTH, MSG_DATE_IMG_PADDING,
    REACTION_INFO_SIZE,
};
use tg_history::reactions::{format_count_to_short, reaction_count_button_width};
use tg_history::{BottomInfoInput, InfoDisplayType};
use tg_ui::fonts::font_id_from_style;
use tg_ui::tg_style::{Icon, st};

use crate::history::backend::{HistoryMessage, ReactionCounter};
use crate::history::look;
use crate::history::theme::HistoryColors;

/// `st::msgDateFont`.
#[must_use]
pub fn date_font() -> FontId {
    font_id_from_style(st::msg_date_font)
}

/// `st::semiboldFont` for reaction counts.
fn reaction_count_font() -> FontId {
    font_id_from_style(st::semibold_font)
}

/// `BottomInfo::_authorEditedDate`: `edited 13:47`. The inline bot ("via @bot") is on the name
/// line (`crate::history::name_line`), as in tdesktop.
#[must_use]
pub fn author_edited_date_text(msg: &HistoryMessage) -> String {
    if let Some(edited) = msg.extra.edited_date.filter(|_| msg.edited) {
        return edited_date_text(msg.date_unix, edited, tg_app_core::dates::now_unix());
    }
    let mut out = String::new();
    if msg.edited {
        out.push_str(&tg_lang::tr::lng_edited());
        out.push(' ');
    }
    out.push_str(&crate::history::inner::message_time_text(msg));
    out
}

/// `FormatEditedDate`: `edited at 13:47`, with the day unless it was sent and edited today.
fn edited_date_text(sent: i32, edited: i32, now: i64) -> String {
    use tg_app_core::dates::{day_of_month_short_at, local_date};
    let at = tg_history::datetime::LocalDateTime::from_unix_local(i64::from(edited));
    let time = tg_history::datetime::format_time_short(at);
    let today = local_date(now);
    if local_date(sent) == today && local_date(edited) == today {
        tg_lang::tr::lng_edited_at(&time)
    } else {
        tg_lang::tr::lng_edited_on(&day_of_month_short_at(edited, now), &time)
    }
}

/// `BottomInfo::_views`: `Lang::FormatCountToShort(max(views, 1))`.
#[must_use]
pub fn views_text(msg: &HistoryMessage) -> Option<String> {
    msg.views
        .map(|v| format_count_to_short(i64::from(v.max(1))))
}

/// `BottomInfo::_replies`: how many answers a message of a group has. Under a post they are the
/// button of the comments.
#[must_use]
pub fn replies_text(msg: &HistoryMessage) -> Option<String> {
    let count = msg.extra.replies_count.filter(|count| *count > 0)?;
    (!msg.is_post && !msg.is_sending).then(|| format_count_to_short(i64::from(count)))
}

/// `Flag::Silent` is shown only for scheduled silent messages.
fn shows_silent(msg: &HistoryMessage) -> bool {
    msg.extra.silent && msg.extra.scheduled_date.is_some()
}

fn text_width(painter: &Painter, text: String, font: FontId) -> i32 {
    painter
        .layout_no_wrap(text, font, Color32::WHITE)
        .size()
        .x
        .ceil() as i32
}

/// `BottomInfoDataFromMessage` with measured text widths.
#[must_use]
pub fn bottom_info_input(painter: &Painter, msg: &HistoryMessage) -> BottomInfoInput {
    BottomInfoInput {
        author_edited_date_width: text_width(painter, author_edited_date_text(msg), date_font()),
        author_width: 0,
        after_author_width: 0,
        views_text_width: views_text(msg).map_or(0, |t| text_width(painter, t, date_font())),
        replies_text_width: replies_text(msg).map_or(0, |t| text_width(painter, t, date_font())),
        out_layout: msg.outgoing && !msg.is_post,
        sending: msg.is_sending,
        pinned: msg.is_pinned,
        silent: shows_silent(msg),
        ephemeral: false,
        has_effect: msg.extra.effect_id.is_some(),
        sponsored: false,
        shortcut: false,
    }
}

/// Which variant of the bottom info icons a message shows.
struct InfoIcons {
    inverted: bool,
    outgoing: bool,
    selected: bool,
}

impl InfoIcons {
    fn pick(&self, incoming: Icon, outgoing: Icon, selected: [Icon; 2], inverted: Icon) -> Icon {
        match (self.inverted, self.outgoing, self.selected) {
            (true, ..) => inverted,
            (false, false, false) => incoming,
            (false, true, false) => outgoing,
            (false, false, true) => selected[0],
            (false, true, true) => selected[1],
        }
    }

    fn state(&self, msg: &HistoryMessage) -> Icon {
        if msg.is_sending {
            if self.inverted {
                st::history_sending_inverted_icon
            } else {
                st::history_sending_icon
            }
        } else if msg.is_read {
            match (self.inverted, self.selected) {
                (true, _) => st::history_received_inverted_icon,
                (false, true) => st::history_received_selected_icon,
                (false, false) => st::history_received_icon,
            }
        } else {
            match (self.inverted, self.selected) {
                (true, _) => st::history_sent_inverted_icon,
                (false, true) => st::history_sent_selected_icon,
                (false, false) => st::history_sent_icon,
            }
        }
    }
}

/// Paints the bottom info right to left like `BottomInfo::paint`: ticks, date, silent, pin,
/// views count and the eye, then the effect.
pub fn paint_bottom_info(
    painter: &Painter,
    msg: &HistoryMessage,
    rect: Rect,
    display: InfoDisplayType,
    outgoing: bool,
    selected: bool,
    colors: &HistoryColors,
) {
    let pill = matches!(
        display,
        InfoDisplayType::Image | InfoDisplayType::ImageLeftToRight | InfoDisplayType::Background
    );
    // `Message::drawInfo`: `InfoDisplayType::Background` (bubble-less media) uses the service
    // plate colours, `Image` the darker over-image plate.
    let background = matches!(display, InfoDisplayType::Background);
    let fg = match (background, pill, outgoing, selected) {
        (true, ..) => colors.service_fg,
        (false, true, ..) => colors.date_img_fg,
        (false, false, true, false) => colors.msg_out_date_fg,
        (false, false, true, true) => colors.msg_out_date_fg_selected,
        (false, false, false, false) => colors.msg_in_date_fg,
        (false, false, false, true) => colors.msg_in_date_fg_selected,
    };
    if pill {
        let bg = match (background, selected) {
            (true, false) => colors.service_bg,
            (true, true) => look::named(colors, "msgServiceBgSelected"),
            (false, false) => colors.date_img_bg,
            (false, true) => look::named(colors, "msgDateImgBgSelected"),
        };
        let r = (rect.height() * 0.5).ceil() as u8;
        painter.rect_filled(rect, CornerRadius::same(r), bg);
    }
    let icons = InfoIcons {
        inverted: pill,
        outgoing,
        selected,
    };
    let inner = if pill {
        rect.shrink2(Vec2::new(
            MSG_DATE_IMG_PADDING.x as f32,
            MSG_DATE_IMG_PADDING.y as f32,
        ))
    } else {
        rect
    };
    let line = FontMetrics::default().date.height as f32;
    let first_line_bottom = inner.top() + line;
    let icon = |left: f32, top: i32, icon: Icon| {
        let pos = Pos2::new(left, first_line_bottom + top as f32);
        look::paint_icon(painter, pos, icon, None, colors);
    };
    let text = |right: f32, text: String| {
        let galley = painter.layout_no_wrap(text, date_font(), fg);
        let left = right - galley.size().x.ceil();
        let top = inner.top() + ((line - galley.size().y) * 0.5).round();
        painter.galley(Pos2::new(left, top), galley, fg);
        left
    };

    let mut right = inner.right();
    if outgoing {
        icon(
            right + HISTORY_SEND_STATE_POSITION.x as f32,
            HISTORY_SEND_STATE_POSITION.y,
            icons.state(msg),
        );
        right -= HISTORY_SEND_STATE_SPACE as f32;
    }

    right = text(right, author_edited_date_text(msg));

    if shows_silent(msg) {
        right -= HISTORY_SILENT_WIDTH as f32;
        icon(
            right,
            st::history_silent_top.raw(),
            icons.pick(
                st::history_silent_in_icon,
                st::history_silent_out_icon,
                [
                    st::history_silent_in_selected_icon,
                    st::history_silent_out_selected_icon,
                ],
                st::history_silent_inverted_icon,
            ),
        );
    }
    if msg.is_pinned {
        right -= HISTORY_PIN_WIDTH as f32;
        icon(
            right,
            st::history_pin_top.raw(),
            icons.pick(
                st::history_pin_in_icon,
                st::history_pin_out_icon,
                [
                    st::history_pin_in_selected_icon,
                    st::history_pin_out_selected_icon,
                ],
                st::history_pin_inverted_icon,
            ),
        );
    }
    if let Some(views) = views_text(msg) {
        right = text(right - HISTORY_VIEWS_SPACE as f32, views);
        right -= HISTORY_VIEWS_WIDTH as f32;
        icon(
            right,
            st::history_views_top.raw(),
            icons.pick(
                st::history_views_in_icon,
                st::history_views_out_icon,
                [
                    st::history_views_in_selected_icon,
                    st::history_views_out_selected_icon,
                ],
                st::history_views_inverted_icon,
            ),
        );
    }
    if let Some(replies) = replies_text(msg) {
        right = text(right - HISTORY_VIEWS_SPACE as f32, replies);
        right -= HISTORY_VIEWS_WIDTH as f32;
        icon(
            right,
            st::history_views_top.raw(),
            icons.pick(
                st::history_replies_in_icon,
                st::history_replies_out_icon,
                [
                    st::history_replies_in_selected_icon,
                    st::history_replies_out_selected_icon,
                ],
                st::history_replies_inverted_icon,
            ),
        );
    }
    if msg.is_sending && !outgoing {
        right -= HISTORY_SEND_STATE_SPACE as f32;
        icon(
            right,
            st::history_views_top.raw(),
            if pill {
                st::history_views_sending_inverted_icon
            } else {
                st::history_views_sending_icon
            },
        );
    }
    if msg.extra.effect_id.is_some() {
        let center = Pos2::new(
            inner.left() + REACTION_INFO_SIZE as f32 * 0.5,
            inner.top() + line * 0.5,
        );
        tg_app_core::ui_icons::paint_sparkle(painter, center, 10.0, fg);
    }
}

/// Reaction count text (`InlineList::setButtonCount`: `Lang::FormatCountToShort`).
#[must_use]
pub fn reaction_count_text(r: &ReactionCounter) -> String {
    if r.count == 0 {
        String::new()
    } else {
        format_count_to_short(i64::from(r.count))
    }
}

/// Chip widths for `MessageInput::reaction_button_widths` (`InlineList::countOptimalSize`).
/// A button that shows reactor userpics gets its width from `userpics_width` (`None`: the
/// button shows its count).
#[must_use]
pub fn reaction_chip_widths(
    painter: &Painter,
    reactions: &[ReactionCounter],
    userpics_width: &dyn Fn(&ReactionCounter) -> Option<i32>,
) -> Vec<i32> {
    reactions
        .iter()
        .map(|r| match userpics_width(r) {
            Some(w) => w,
            None => {
                let text = reaction_count_text(r);
                let w = if text.is_empty() {
                    0
                } else {
                    text_width(painter, text, reaction_count_font())
                };
                reaction_count_button_width(w)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_app_core::stand_in::types::{MsgId, PeerId};

    fn msg() -> HistoryMessage {
        HistoryMessage {
            id: MsgId(1),
            peer_id: PeerId::from_channel(1),
            from_id: PeerId::from_channel(1),
            sender_name: String::new(),
            date_unix: 0,
            outgoing: false,
            is_post: true,
            text: tg_text::TextWithEntities::simple("x"),
            media: None,
            service: None,
            reply: None,
            forward: None,
            reactions: Vec::new(),
            views: Some(14_512),
            edited: true,
            is_read: true,
            is_sending: false,
            is_pinned: false,
            extra: Default::default(),
        }
    }

    #[test]
    fn the_time_of_an_edit_of_today_goes_without_the_day() {
        // Noon by the clock here, so that an hour more is the same day.
        let now = 1_790_000_000 + tg_app_core::dates::secs_to_midnight(1_790_000_000) - 43_200;
        let sent = i32::try_from(now).expect("a date") - 3600;
        let time = |at: i32| {
            let at = tg_history::datetime::LocalDateTime::from_unix_local(i64::from(at));
            tg_history::datetime::format_time_short(at)
        };
        let edited = sent + 60;
        let today = tg_lang::tr::lng_edited_at(&time(edited));
        assert_eq!(edited_date_text(sent, edited, now), today);
        // One of yesterday has the day, also when it was edited today.
        let day = tg_app_core::dates::day_of_month_short_at(edited, now);
        let dated = tg_lang::tr::lng_edited_on(&day, &time(edited));
        assert_eq!(edited_date_text(sent - 86_400, edited, now), dated);
    }

    #[test]
    fn views_use_format_count_to_short_and_edited_prefixes_the_time() {
        let m = msg();
        assert_eq!(views_text(&m).as_deref(), Some("14.5K"));
        assert!(author_edited_date_text(&m).starts_with("edited "));
        // TGB-2965: the inline bot is not part of the bottom info.
        let mut via = msg();
        via.extra.via_bot = Some("gif".to_owned());
        assert_eq!(author_edited_date_text(&via), author_edited_date_text(&m));
        let mut dated = msg();
        dated.extra.edited_date = Some(60);
        let shown = author_edited_date_text(&dated);
        assert!(shown.starts_with("edited on "), "{shown}");
        dated.edited = false;
        assert!(!author_edited_date_text(&dated).contains("edited"));
        let mut zero = m;
        zero.views = Some(0);
        assert_eq!(views_text(&zero).as_deref(), Some("1"));
    }
}
