//! Context-menu read-receipt rows ("Seen by N" / "today at HH:MM"), channel message author lookup
//! (`channels.getMessageAuthor`), and the "Seen by" participants modal sheet.
//!
//! Port origin:
//! - `Telegram/SourceFiles/history/view/history_view_context_menu.cpp`
//!   (`AddWhoReactedAction`, `LookupMessageAuthor`, `MakeMessageAuthorAction`)
//! - `Telegram/SourceFiles/api/api_who_reacted.h` & `.cpp`
//! - `Telegram/SourceFiles/ui/controls/who_reacted_context_action.cpp`

use egui::accesskit::Role;
use egui::{
    Align2, Area, CornerRadius, CursorIcon, FontId, Id, Order, Pos2, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use tg_app_core::core_types::dto::engagement::{
    DEFAULT_CHAT_READ_MARK_SIZE_THRESHOLD, DEFAULT_READ_DATE_EXPIRE_PERIOD_SECS, MessageAuthorInfo,
    MessageReadParticipant, OutboxReadDateStatus, ReadersRules, who_read_exists_for_dm,
    who_read_exists_for_group,
};
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind};
use tg_lang::tr;
use tg_ui::fonts::{family_regular, family_semibold};
use tg_ui::painter::BoxShadow;
use tg_ui::stand_in::{BoxShadowStyle, Point};
use tg_ui::userpic::EmptyUserpic;
use tg_ui::widgets::buttons::{IconKind, paint_icon};
use tg_ui::widgets::menu::MenuItem;

use crate::history::backend::{HistoryBackend, HistoryMessage, HistoryPeerInfo};
use crate::history::theme::HistoryColors;

/// Menu item action IDs emitted by read-receipt and channel-author context-menu rows.
pub const MENU_ID_SEEN_BY: &str = "wp61_seen_by";
/// The row while the server is asked; it does nothing.
pub const MENU_ID_LOADING: &str = "wp61_loading";
/// When the message was edited.
pub const MENU_ID_EDITED: &str = "when_edited";
/// When an edited message was sent.
pub const MENU_ID_SENT: &str = "when_sent";
/// When a forwarded message was written first.
pub const MENU_ID_ORIGINAL: &str = "when_original";
/// Menu item action ID for 1:1 DM `"Read at HH:MM"` / `"read · show when"`.
pub const MENU_ID_READ_AT: &str = "wp61_read_at";
/// Menu item action ID for channel `"Sent by {user}"` (`channels.getMessageAuthor`).
pub const MENU_ID_MESSAGE_AUTHOR: &str = "wp61_message_author";

/// Snapshot of read-receipt and author data resolved for the currently open message context menu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextMenuEngagementInfo {
    /// Owning peer id.
    pub peer_id: PeerId,
    /// Target message id.
    pub msg_id: MsgId,
    /// Group read-receipt participants (`messages.getMessageReadParticipants`), if eligible.
    pub group_readers: Option<Vec<MessageReadParticipant>>,
    /// 1:1 DM outgoing read timestamp (`messages.getOutboxReadDate`), if eligible.
    pub dm_read_date: Option<OutboxReadDateStatus>,
    /// Channel post author resolved via `channels.getMessageAuthor`, if available.
    pub message_author: Option<MessageAuthorInfo>,
    /// Who read the message, or when, is still on its way.
    pub is_loading: bool,
}

/// What the server knows about a message and its menu shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadQuestion {
    /// When the other person read it.
    Date,
    /// Who of a group read it.
    Readers,
    /// Who wrote a post of a channel.
    Author,
}

/// What can be asked about `msg` ([`who_read_exists_for_dm`], [`who_read_exists_for_group`]).
fn question_about(
    peer: &HistoryPeerInfo,
    rules: ReadersRules,
    msg: &HistoryMessage,
    now_unix: i64,
) -> Option<ReadQuestion> {
    if msg.is_service() {
        return None;
    }
    // Effective "now": clamp to at least `msg.date_unix + 60` when running against synthetic
    // fixture timestamps so expiry checks stay deterministic regardless of wall clock.
    let effective_now = now_unix.max(i64::from(msg.date_unix) + 60);
    let unseen = !msg.is_read || msg.is_sending;
    let (question, exists) = match peer.summary.kind {
        PeerKind::User => {
            let exists = who_read_exists_for_dm(
                msg.outgoing,
                unseen,
                peer.summary.is_saved_messages,
                rules.is_bot,
                rules.is_service_user,
                rules.read_dates_private,
                i64::from(msg.date_unix),
                effective_now,
                DEFAULT_READ_DATE_EXPIRE_PERIOD_SECS,
            );
            (ReadQuestion::Date, exists)
        }
        PeerKind::Group => {
            let exists = who_read_exists_for_group(
                msg.outgoing,
                unseen,
                rules.participants_hidden,
                rules.is_monoforum,
                rules.members,
                DEFAULT_CHAT_READ_MARK_SIZE_THRESHOLD,
                i64::from(msg.date_unix),
                effective_now,
                DEFAULT_READ_DATE_EXPIRE_PERIOD_SECS,
            );
            (ReadQuestion::Readers, exists)
        }
        PeerKind::Channel => (ReadQuestion::Author, msg.is_post),
    };
    exists.then_some(question)
}

impl ContextMenuEngagementInfo {
    /// The rows while the server is asked, and what to ask it on a thread that may wait; `None`
    /// when there is nothing to ask.
    #[must_use]
    pub fn begin(
        peer: &HistoryPeerInfo,
        rules: ReadersRules,
        msg: &HistoryMessage,
        now_unix: i64,
    ) -> (
        Self,
        Option<impl FnOnce(&dyn HistoryBackend) -> Self + Send + 'static>,
    ) {
        let question = question_about(peer, rules, msg, now_unix);
        let info = Self {
            peer_id: peer.summary.id,
            msg_id: msg.id,
            is_loading: matches!(question, Some(ReadQuestion::Date | ReadQuestion::Readers)),
            ..Self::default()
        };
        let (peer_id, msg_id) = (info.peer_id, info.msg_id);
        let ask = question
            .map(|question| move |b: &dyn HistoryBackend| Self::ask(question, peer_id, msg_id, b));
        (info, ask)
    }

    /// Asks the server `question`; what it does not tell has no row.
    fn ask(
        question: ReadQuestion,
        peer_id: PeerId,
        msg_id: MsgId,
        backend: &dyn HistoryBackend,
    ) -> Self {
        let mut info = Self {
            peer_id,
            msg_id,
            ..Self::default()
        };
        match question {
            ReadQuestion::Date => {
                info.dm_read_date =
                    backend
                        .get_outbox_read_date(peer_id, msg_id)
                        .ok()
                        .filter(|status| {
                            !matches!(
                                status,
                                OutboxReadDateStatus::TooOld | OutboxReadDateStatus::Unavailable
                            )
                        });
            }
            ReadQuestion::Readers => {
                info.group_readers = backend.get_message_read_participants(peer_id, msg_id).ok();
            }
            ReadQuestion::Author => {
                info.message_author = backend.get_message_author(peer_id, msg_id).ok();
            }
        }
        info
    }

    /// Appends the localized `"Seen by N"` / `"Read at HH:MM"` and/or `"Sent by {user}"` rows
    /// to a message context menu (`history_view_context_menu.cpp:1618-1645, 2587-2610`).
    pub fn append_menu_items(&self, items: &mut Vec<MenuItem>, reference_now_unix: i64) {
        let mut added_section = false;

        if self.is_loading {
            if !items.is_empty() {
                items.push(MenuItem::Separator);
            }
            let label = tr::lng_context_seen_loading();
            items.push(MenuItem::action(MENU_ID_LOADING, label).disabled());
            return;
        }
        if let Some(ref readers) = self.group_readers {
            if !items.is_empty() {
                items.push(MenuItem::Separator);
            }
            added_section = true;
            let label = if readers.is_empty() {
                tr::lng_context_seen_text_none()
            } else {
                tr::lng_context_seen_text(readers.len() as i64)
            };
            items.push(MenuItem::action(MENU_ID_SEEN_BY, label).with_icon(IconKind::Check));
        } else if let Some(status) = self.dm_read_date {
            if !items.is_empty() {
                items.push(MenuItem::Separator);
            }
            added_section = true;
            let label = format_dm_read_date_label(status, reference_now_unix);
            items.push(MenuItem::action(MENU_ID_READ_AT, label).with_icon(IconKind::Check));
        }

        if let Some(ref author) = self.message_author {
            if !added_section && !items.is_empty() {
                items.push(MenuItem::Separator);
            }
            let label = tr::lng_context_sent_by(&author.name);
            items.push(MenuItem::action(MENU_ID_MESSAGE_AUTHOR, label).with_icon(IconKind::Info));
        }
    }
}

/// The row that says when a message was edited, or when a forwarded one was written first
/// (`AddWhenEditedForwardedAuthorActionHelper`). It does nothing.
pub(super) fn append_when_edited(items: &mut Vec<MenuItem>, msg: &HistoryMessage, now_unix: i64) {
    let row = if msg.forward.is_some() {
        let date = msg.extra.forward_date.filter(|date| *date > 0);
        date.map(|date| (MENU_ID_ORIGINAL, format_read_timestamp(date, now_unix)))
    } else if !msg.edited {
        None
    } else if msg.extra.edited_date.is_some() {
        // The time of the edit is under the message; the menu says when it was sent.
        let at = tg_history::datetime::LocalDateTime::from_unix_local(i64::from(msg.date_unix));
        let time = tg_history::datetime::format_time_short(at);
        let day = tg_app_core::dates::day_of_month_short_at(msg.date_unix, now_unix);
        Some((MENU_ID_SENT, tr::lng_sent_on(&day, &time)))
    } else {
        let date = msg.extra.menu_edit_date.filter(|date| *date > 0);
        date.map(|date| (MENU_ID_EDITED, format_read_timestamp(date, now_unix)))
    };
    let Some((id, label)) = row else {
        return;
    };
    // A chat with a person has it over the time of reading, others under who has seen it.
    let id_of = |item: &MenuItem| match item {
        MenuItem::Action { id, .. } => id.clone(),
        _ => String::new(),
    };
    let read = items.iter().position(|item| id_of(item) == MENU_ID_READ_AT);
    let row = MenuItem::action(id, label);
    match read {
        Some(at) => items.insert(at, row),
        None => {
            if !items.is_empty() {
                items.push(MenuItem::Separator);
            }
            items.push(row);
        }
    }
}

/// Formats a 1:1 DM [`OutboxReadDateStatus`] row label for the message context menu.
#[must_use]
pub fn format_dm_read_date_label(status: OutboxReadDateStatus, reference_now_unix: i64) -> String {
    match status {
        OutboxReadDateStatus::Read { date_unix } => {
            // `WhenAction::refreshText`: the row shows the `FormatReadDate` text alone.
            format_read_timestamp(date_unix, reference_now_unix)
        }
        OutboxReadDateStatus::MyPrivacyHidden => {
            format!(
                "{} · {}",
                tr::lng_context_read_hidden(),
                tr::lng_context_read_show()
            )
        }
        OutboxReadDateStatus::PeerPrivacyHidden
        | OutboxReadDateStatus::TooOld
        | OutboxReadDateStatus::Unavailable => tr::lng_context_read_hidden(),
    }
}

/// Formats a read-receipt Unix timestamp in local time like `Api::FormatReadDate`
/// (`api_who_reacted.cpp`): "today at 11:02", "yesterday at 11:02", or "Nov 21 at 11:02".
#[must_use]
pub fn format_read_timestamp(date_unix: i32, reference_now_unix: i64) -> String {
    let read = i64::from(date_unix).max(0);
    tg_app_core::dates::read_date_at(read, reference_now_unix.max(read))
}

/// Modal list of group readers (`messages.getMessageReadParticipants`) opened when clicking
/// `"Seen by N"` in a group message context menu.
#[derive(Debug, Clone)]
pub struct SeenByModalWidget {
    /// Owning group peer id.
    pub peer_id: PeerId,
    /// Target message id.
    pub msg_id: MsgId,
    /// Readers list returned by `HistoryBackend::get_message_read_participants`.
    pub readers: Vec<MessageReadParticipant>,
    /// Reference timestamp (seconds) for formatting `"HH:MM"` vs `"MMM DD, HH:MM"`.
    pub reference_now_unix: i64,
}

impl SeenByModalWidget {
    /// Creates a new Seen-By modal sheet for `(peer_id, msg_id)`.
    #[must_use]
    pub fn new(
        peer_id: PeerId,
        msg_id: MsgId,
        readers: Vec<MessageReadParticipant>,
        reference_now_unix: i64,
    ) -> Self {
        Self {
            peer_id,
            msg_id,
            readers,
            reference_now_unix,
        }
    }

    /// Renders the modal over `full_rect`. Returns `true` when closed by Escape, backdrop click,
    /// or the Close button.
    pub fn show(&mut self, ui: &mut Ui, full_rect: Rect, colors: &HistoryColors) -> bool {
        let mut closed = false;
        let screen = ui.ctx().content_rect();
        let bounds = if screen.is_positive() {
            screen
        } else {
            full_rect
        };
        Area::new(Id::unique((
            "tg_seen_by_modal_area",
            self.peer_id.0,
            self.msg_id.0,
        )))
        .order(Order::Foreground)
        .fixed_pos(bounds.min)
        .show(ui.ctx(), |ui| {
            closed = self.show_inner(ui, bounds, colors);
        });
        closed
    }

    fn show_inner(&mut self, ui: &mut Ui, full_rect: Rect, colors: &HistoryColors) -> bool {
        let mut closed = false;
        let over = tg_ui::over::Over::page(
            ui.ctx(),
            ("tg_seen_by_modal", self.peer_id.0, self.msg_id.0),
        );

        // Scrim backdrop
        let backdrop_resp = ui.interact(
            full_rect,
            Id::unique(("tg_seen_by_backdrop", self.peer_id.0, self.msg_id.0)),
            Sense::click(),
        );
        tg_ui::dim::dim(ui.painter(), full_rect, 1.0);
        if over.beside(backdrop_resp.clicked()) || over.back() {
            closed = true;
        }

        let card_w = (full_rect.width() - 32.0).clamp(280.0, 360.0);
        let row_h = 52.0;
        let list_h = if self.readers.is_empty() {
            72.0
        } else {
            (self.readers.len() as f32 * row_h).clamp(64.0, 320.0)
        };
        let card_h = (52.0 + list_h + 12.0).min(full_rect.height() - 40.0);
        let card_rect = Rect::from_center_size(full_rect.center(), Vec2::new(card_w, card_h));

        let shadow = BoxShadow::new(BoxShadowStyle {
            blur_radius: 18.0,
            offset: Point::new(0.0, 6.0),
            opacity: 0.28,
        });
        shadow.paint(ui.ctx(), ui.painter(), card_rect, 12.0);
        ui.painter()
            .rect_filled(card_rect, CornerRadius::same(12), colors.bar_bg);
        ui.painter().rect_stroke(
            card_rect,
            CornerRadius::same(12),
            Stroke::new(1.0, colors.divider),
            StrokeKind::Inside,
        );

        // Header bar
        let header_rect = Rect::from_min_size(card_rect.min, Vec2::new(card_rect.width(), 48.0));
        let heading = if self.readers.is_empty() {
            tr::lng_context_seen_text_none()
        } else {
            tr::lng_context_seen_text(self.readers.len() as i64)
        };
        ui.painter().text(
            Pos2::new(header_rect.left() + 18.0, header_rect.center().y),
            Align2::LEFT_CENTER,
            &heading,
            FontId::new(15.0, family_semibold()),
            colors.bold_fg,
        );

        let close_rect = Rect::from_center_size(
            Pos2::new(header_rect.right() - 24.0, header_rect.center().y),
            Vec2::splat(30.0),
        );
        let close_resp = ui.interact(
            close_rect,
            Id::unique(("tg_seen_by_close", self.msg_id.0)),
            Sense::click(),
        );
        close_resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Close seen by list"));
        if close_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            ui.painter()
                .circle_filled(close_rect.center(), 14.0, colors.bar_bg_over);
        }
        if close_resp.has_focus() {
            ui.painter()
                .circle_stroke(close_rect.center(), 14.0, Stroke::new(1.5, colors.accent));
        }
        paint_icon(
            ui.painter(),
            close_rect.shrink(7.0),
            IconKind::Close,
            colors.sub_text_fg,
        );
        if close_resp.clicked() {
            closed = true;
        }

        ui.painter().line_segment(
            [
                Pos2::new(card_rect.left(), header_rect.bottom()),
                Pos2::new(card_rect.right(), header_rect.bottom()),
            ],
            Stroke::new(1.0, colors.divider),
        );

        let body_rect = Rect::from_min_max(
            Pos2::new(card_rect.left(), header_rect.bottom() + 4.0),
            Pos2::new(card_rect.right(), card_rect.bottom() - 8.0),
        );

        if self.readers.is_empty() {
            ui.painter().text(
                body_rect.center(),
                Align2::CENTER_CENTER,
                tr::lng_context_seen_text_none(),
                FontId::new(13.0, family_regular()),
                colors.sub_text_fg,
            );
            return closed;
        }

        let ui_colors = colors.ui_colors();
        ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
            ScrollArea::vertical()
                .id_salt(("tg_seen_by_scroll", self.peer_id.0, self.msg_id.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for reader in &self.readers {
                        let (row_rect, row_resp) = ui.allocate_exact_size(
                            Vec2::new(body_rect.width(), row_h),
                            Sense::hover(),
                        );
                        if row_resp.hovered() {
                            ui.painter().rect_filled(
                                row_rect,
                                CornerRadius::ZERO,
                                colors.bar_bg_over,
                            );
                        }
                        let av_rect = Rect::from_center_size(
                            Pos2::new(row_rect.left() + 32.0, row_rect.center().y),
                            Vec2::splat(36.0),
                        );
                        EmptyUserpic::for_color_index(reader.color_index, &reader.name, &ui_colors)
                            .paint_circle_or_photo(ui.painter(), av_rect, reader.user_id.0);

                        let read_time =
                            format_read_timestamp(reader.read_date_unix, self.reference_now_unix);
                        let time_galley = ui.painter().layout_no_wrap(
                            read_time,
                            FontId::new(11.5, family_regular()),
                            colors.sub_text_fg,
                        );
                        let time_w = time_galley.size().x + 14.0;
                        let text_left = av_rect.right() + 12.0;
                        let text_max_w = (row_rect.right() - text_left - time_w - 22.0).max(60.0);

                        let name_galley = ui.painter().layout(
                            reader.name.clone(),
                            FontId::new(13.5, family_semibold()),
                            colors.text_fg,
                            text_max_w,
                        );
                        let name_y = if reader.username.is_some() {
                            row_rect.center().y - name_galley.size().y + 1.0
                        } else {
                            row_rect.center().y - name_galley.size().y * 0.5
                        };
                        ui.painter().galley(
                            Pos2::new(text_left, name_y),
                            name_galley,
                            colors.text_fg,
                        );

                        if let Some(ref uname) = reader.username {
                            ui.painter().text(
                                Pos2::new(text_left, row_rect.center().y + 3.0),
                                Align2::LEFT_TOP,
                                format!("@{uname}"),
                                FontId::new(11.5, family_regular()),
                                colors.sub_text_fg,
                            );
                        }

                        let time_x = row_rect.right() - 16.0 - time_galley.size().x;
                        let check_rect = Rect::from_center_size(
                            Pos2::new(time_x - 8.0, row_rect.center().y),
                            Vec2::splat(11.0),
                        );
                        paint_icon(ui.painter(), check_rect, IconKind::Check, colors.accent);
                        ui.painter().galley(
                            Pos2::new(time_x, row_rect.center().y - time_galley.size().y * 0.5),
                            time_galley,
                            colors.sub_text_fg,
                        );
                    }
                });
        });

        closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_read_timestamp_same_day_and_other_day() {
        use tg_history::datetime::{LocalDateTime, format_time_short};
        let base: i32 = 1_795_341_600; // 2026-11-22 10:00:00 UTC
        let local = |ts: i32| format_time_short(LocalDateTime::from_unix_local(i64::from(ts)));
        let now = i64::from(base) + 3800;
        assert_eq!(
            format_read_timestamp(base + 3720, now),
            tr::lng_mediaview_today(&local(base + 3720)),
            "local time, not UTC (`Api::FormatReadDate`)"
        );
        assert_eq!(
            format_read_timestamp(base + 3720 - 86_400, now),
            tr::lng_mediaview_yesterday(&local(base + 3720))
        );
        let old = LocalDateTime::from_unix_local(i64::from(base) + 3720 - 3 * 86_400);
        assert_eq!(
            format_read_timestamp(base + 3720 - 3 * 86_400, now),
            tr::lng_mediaview_date_time(
                &tr::lng_month_day(&tr::lng_month11_small(), &old.date.day.to_string()),
                &local(base + 3720)
            )
        );
    }

    #[test]
    fn format_dm_read_date_labels_handle_all_statuses() {
        let now = 1_795_348_800_i64;
        assert_eq!(
            format_dm_read_date_label(
                OutboxReadDateStatus::Read {
                    date_unix: 1_795_345_320
                },
                now
            ),
            format_read_timestamp(1_795_345_320, now)
        );
        let hidden = format_dm_read_date_label(OutboxReadDateStatus::MyPrivacyHidden, now);
        assert!(hidden.contains(&tr::lng_context_read_hidden()));
        assert!(hidden.contains(&tr::lng_context_read_show()));
    }

    /// Bots and big groups were known by the English words of their status line.
    #[test]
    fn who_read_is_asked_by_what_the_chat_is_and_not_by_its_words() {
        use crate::history::tests_w4_text_snap::{group_info, group_peer, message};
        let mut own = message(group_peer(), 7, 1, "Me", "hello");
        own.outgoing = true;
        own.is_read = true;
        let now = i64::from(own.date_unix) + 60;
        let asks = |kind, status: &str, rules| {
            let mut peer = group_info(group_peer());
            peer.summary.kind = kind;
            peer.summary.status = status.to_owned();
            question_about(&peer, rules, &own, now).is_some()
        };
        let person = ReadersRules::default();
        let bot = ReadersRules {
            is_bot: true,
            ..person
        };
        for status in ["bot", "\u{431}\u{43e}\u{442}", "Bot de Telegram"] {
            assert!(!asks(PeerKind::User, status, bot), "{status}");
            assert!(asks(PeerKind::User, status, person), "{status}");
        }
        let group = |members| ReadersRules { members, ..person };
        for status in [
            "12 members",
            "\u{433}\u{440}\u{443}\u{43f}\u{43f}\u{430}, 12 000",
        ] {
            assert!(asks(PeerKind::Group, status, group(12)), "{status}");
            assert!(!asks(PeerKind::Group, status, group(12_000)), "{status}");
        }
        let hidden = ReadersRules {
            participants_hidden: true,
            ..group(12)
        };
        assert!(!asks(PeerKind::Group, "", hidden));
    }

    /// Under who has read it in a group, over the time of reading in a chat with a person.
    #[test]
    fn the_menu_says_when_a_message_was_edited_or_written_first() {
        const NOW: i64 = 1_795_340_000;
        let when = |date: i32| format_read_timestamp(date, NOW);
        let labels = |mut items: Vec<MenuItem>, msg: &HistoryMessage| -> Vec<String> {
            append_when_edited(&mut items, msg, NOW);
            let label = |item: &MenuItem| match item {
                MenuItem::Action { label, .. } => label.clone(),
                _ => "-".to_owned(),
            };
            items.iter().map(label).collect()
        };
        let read = || {
            vec![
                MenuItem::action("reply", "Reply"),
                MenuItem::Separator,
                MenuItem::action(MENU_ID_READ_AT, "read"),
            ]
        };
        let mut msg = HistoryMessage {
            date_unix: 1_795_300_000,
            edited: true,
            ..HistoryMessage::default()
        };
        msg.extra.menu_edit_date = Some(1_795_330_000);
        let edited = when(1_795_330_000);
        assert_eq!(labels(read(), &msg), ["Reply", "-", &edited, "read"]);
        let reply = || vec![MenuItem::action("reply", "Reply")];
        assert_eq!(labels(reply(), &msg), ["Reply", "-", &edited]);
        // The time of the edit is under the message: the menu says when it was sent.
        msg.extra.edited_date = msg.extra.menu_edit_date;
        let sent = labels(reply(), &msg);
        assert_eq!(sent.len(), 3);
        assert_ne!(sent[2], edited);
        // A forwarded one was written at another time.
        msg.forward = Some(crate::history::backend::ForwardHeader {
            from_name: "Anna".to_owned(),
            from_peer: None,
            original_date: String::new(),
        });
        msg.extra.forward_date = Some(1_795_000_000);
        let first = when(1_795_000_000);
        assert_eq!(labels(reply(), &msg), ["Reply", "-", &first]);
        let plain = HistoryMessage::default();
        assert_eq!(labels(reply(), &plain), ["Reply"]);
    }
}
