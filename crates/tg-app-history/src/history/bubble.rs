//! Message bubble, service message, date separator, unread bar, headers, reactions,
//! and bottom-info painting.
//!
//! Port origin: `Telegram/SourceFiles/ui/chat/message_bubble.cpp`,
//! `Telegram/SourceFiles/history/view/history_view_message.cpp`,
//! `Telegram/SourceFiles/history/view/history_view_service_message.cpp`,
//! `Telegram/SourceFiles/history/view/history_view_reply.cpp`, and
//! `Telegram/SourceFiles/history/view/history_view_bottom_info.cpp`.

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Painter, Pos2, Rect, Sense, Shape,
    Stroke, Ui, Vec2,
};
use tg_history::consts::{
    HISTORY_REPLY_PADDING, HISTORY_UNREAD_BAR_HEIGHT, LINE_WIDTH, MEDIA_IN_BUBBLE_SKIP,
    MSG_PADDING, MSG_SERVICE_PADDING,
};
use tg_history::{
    BubbleCornerRounding, BubbleRounding, MessageLayout, ServiceLayout, TextSelection,
};
use tg_ui::quote_bar::{Outlines, paint_quote_bar};
use tg_ui::text::{
    RichTextOptions, SyntaxHighlightPalette, render_prepared_rich_text_selected,
    render_prepared_text_with_entities,
};

use crate::bots::inline_keyboard::{
    InlineKeyboardActivation, InlineKeyboardParams, InlineKeyboardState, show_inline_keyboard,
};
use crate::history::backend::{
    HistoryMedia, HistoryMessage, MessageSummaryEntry, ReactionCounter, ServiceAction, to_bot_full,
};
use crate::history::inline_media::HistoryMediaRuntime;
use crate::history::media::{
    MediaAssetCache, MediaInteraction, VoicePlaybackState, bubble_rounding_to_egui,
    paint_history_media, paint_history_media_with_runtime,
};
use crate::history::message_text_state::MessageTextState;
use crate::history::paint_cache::{MessagePaintCache, PreparedBody};
use crate::history::reply_preview::{paint_reply_thumb, reply_preview_skip, reply_text_line};
use crate::history::sections_model::LinkPreviewData;
use crate::history::text_bridge::{
    char_range_rects, char_to_utf16, message_text_style, pointer_to_char_index, utf16_to_char,
};
use crate::history::theme::HistoryColors;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{FullMsgId, MsgId, PeerId};

/// Interactive events returned from painting one message element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessagePaintEvent {
    /// Clicked a reply header to jump to its target message.
    JumpToMessage(MsgId),
    /// Clicked a hyperlink / mention / hashtag inside rich text.
    OpenLink(String),
    /// Clicked a reply to a story or to a message of another chat.
    OpenReply(tg_app_core::history::backend::ReplyLink),
    /// Clicked a hidden hyperlink (`messageEntityTextUrl` / `EntityType::CustomUrl`) that
    /// requires scheme validation and confirmation before opening externally.
    OpenHiddenLink(String),
    /// Clicked a reaction pill to toggle it.
    ToggleReaction {
        /// Message id.
        msg_id: MsgId,
        /// Reaction emoji.
        emoji: String,
    },
    /// Another button on the star under this message: the box to send Stars.
    OpenPaidReactions(MsgId),
    /// Media interaction (open viewer, save file, voice play/seek, vote poll).
    Media(MediaInteraction),
    /// User started dragging text selection at `(msg_id, char_index)`.
    TextDragStart {
        /// Message id.
        msg_id: MsgId,
        /// Starting char offset.
        char_index: u16,
    },
    /// User continued dragging text selection at `(msg_id, char_index)`.
    TextDragUpdate {
        /// Message id.
        msg_id: MsgId,
        /// Current char offset.
        char_index: u16,
    },
    /// User clicked the comments footer on a channel post to open its replies thread.
    OpenComments(MsgId),
    /// User clicked "Show Original" on a translated message.
    ClearTranslation(MsgId),
    /// User clicked the `+` reaction button to open the full emoji reactions picker.
    OpenReactionsPicker {
        /// Message id.
        msg_id: MsgId,
        /// Screen position to anchor the picker.
        pos: Pos2,
    },
    /// User clicked an inline keyboard button rendered beneath this bubble.
    InlineKeyboard(InlineKeyboardActivation),
    /// User clicked an Invoice / Payment Receipt card inside a message bubble.
    OpenInvoice {
        /// Message id.
        msg_id: MsgId,
        /// Target invoice identifier (`tg://invoice?slug=...`, `msg:<peer>:<msg>`, or `receipt:<peer>:<msg>`).
        invoice_id: String,
    },
    /// User clicked a Paid Media unlock card inside a message bubble.
    UnlockPaidMedia {
        /// Message id.
        msg_id: MsgId,
        /// Stars required to unlock.
        stars_amount: i64,
        /// Display title of the paid media card.
        title: String,
    },
    /// User clicked an interactive single-emoji message bubble (`history_view_emoji_interactions`).
    TapInteractiveEmoji {
        /// Message id.
        msg_id: MsgId,
        /// Emoticon string.
        emoticon: String,
        /// Screen center anchor for burst overlay.
        anchor: Pos2,
        /// True if outgoing layout.
        outgoing: bool,
    },
    /// User clicked the AI summary pill or expanded summary header to toggle summary vs original.
    ToggleSummary(MsgId),
    /// User clicked the info icon on the expanded AI summary header.
    AboutAiSummary(MsgId),
    /// "Forwarded from …" was clicked.
    OpenForward,
    /// User clicked a hidden spoiler in the message text: reveal all of its spoilers.
    RevealSpoilers(MsgId),
    /// User clicked the expand / collapse toggle of a collapsible quote in the message text.
    ToggleQuote {
        /// Message id.
        msg_id: MsgId,
        /// Block index of the quote in the text.
        block: usize,
    },
}

/// Interactive action emitted by a centered service action card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceCardAction {
    /// Allow/Decline on a 1:1 `NoForwardsRequest` card.
    NoForwards(crate::history::no_forwards_request::NoForwardsRequestAction),
    /// CTA button on a `SuggestBirthday` or `SuggestProfilePhoto` card.
    Suggestion(crate::history::suggestion_cards::SuggestionCardAction),
    /// A name or a quoted message in the text.
    Open(crate::history::backend::ServiceLinkTarget),
}

/// Whether a click on an entity asks first (`HiddenUrlClickHandler`): the text shows another thing
/// than the address. A time in the text leads to a moment of a message, or to a web page.
fn asks_before_opening(kind: tg_text::EntityType, target: &str) -> bool {
    match kind {
        tg_text::EntityType::CustomUrl => true,
        tg_text::EntityType::MediaTimestamp => {
            tg_ui::entity_link::EntityLink::parse(target).is_none()
        }
        _ => false,
    }
}

/// `previewOfHiddenUrl` of `WebPage::countOptimalSize`: the text of `msg` does not name the address
/// of its page, or the address looks like another one.
fn preview_hides_address(msg: &HistoryMessage, page: &LinkPreviewData) -> bool {
    fn simplify(url: &str) -> String {
        let url = url.to_lowercase();
        let url = url.strip_suffix('/').unwrap_or(&url);
        let bare = url
            .strip_prefix("http://")
            .or_else(|| url.strip_prefix("https://"));
        bare.unwrap_or(url).to_owned()
    }
    if page.facts.opens_inside {
        return false;
    }
    if tg_text::url::is_suspicious(&page.url) {
        return true;
    }
    let address = simplify(&page.url);
    !msg.text.entities.iter().any(|entity| {
        entity.entity_type() == tg_text::EntityType::Url
            && msg
                .text
                .slice_entity(entity)
                .is_some_and(|link| simplify(link) == address)
    })
}

/// Returns `true` when `lp` represents an Invoice or Payment Receipt card. Only the address says
/// so, which the app writes itself: a web page chooses its name.
#[must_use]
pub fn is_invoice_link_preview(lp: &LinkPreviewData) -> bool {
    lp.url.starts_with("tg://invoice")
        || lp.url.starts_with("msg:")
        || lp.url.starts_with("receipt:")
}

/// Parses the Stars amount when `lp` represents a Paid Media unlock card.
#[must_use]
pub fn parse_paid_media_stars(lp: &LinkPreviewData) -> Option<i64> {
    if let Some(rest) = lp.url.strip_prefix("paid_media:") {
        let stars = rest
            .split(':')
            .nth(2)
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(1);
        return Some(stars.max(1));
    }
    None
}

/// Vertical layout of a web page preview block's text lines, in logical pixels from the block
/// top. A line the page does not have is `None` and takes no room, as in
/// `HistoryView::WebPage::resizeGetHeight` (`_siteNameLines` / `_titleLines` are 0 when empty).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkPreviewRows {
    /// Top of the site-name line.
    pub site_name: Option<i32>,
    /// Top of the title line.
    pub title: Option<i32>,
    /// Top of the description line.
    pub description: Option<i32>,
    /// Total block height.
    pub height: i32,
}

const LINK_PREVIEW_PAD_TOP: i32 = 5;
const LINK_PREVIEW_PAD_BOTTOM: i32 = 7;
/// `UnitedLineHeight()`: every line of a web page has the same height.
const LINK_PREVIEW_LINE_H: i32 = crate::history::link_preview::LINE as i32;
const CARD_SITE_NAME_H: i32 = 15;
const CARD_TITLE_H: i32 = 17;

/// Lays out the text lines of `lp`'s preview block (see [`LinkPreviewRows`]).
///
/// Invoice and Paid Media cards keep their fixed layout: they always carry a site name and a
/// button row.
#[must_use]
pub fn link_preview_card_rows(lp: &LinkPreviewData) -> LinkPreviewRows {
    if is_invoice_link_preview(lp) || parse_paid_media_stars(lp).is_some() {
        return LinkPreviewRows {
            site_name: Some(LINK_PREVIEW_PAD_TOP),
            title: Some(LINK_PREVIEW_PAD_TOP + CARD_SITE_NAME_H),
            description: Some(LINK_PREVIEW_PAD_TOP + CARD_SITE_NAME_H + CARD_TITLE_H),
            height: 84,
        };
    }
    let mut y = LINK_PREVIEW_PAD_TOP;
    let mut line = |present: bool| {
        present.then(|| {
            let top = y;
            y += LINK_PREVIEW_LINE_H;
            top
        })
    };
    let site_name = line(!lp.site_name.is_empty());
    let title = line(!lp.title.is_empty());
    let description = line(!lp.description.is_empty());
    LinkPreviewRows {
        site_name,
        title,
        description,
        height: y + LINK_PREVIEW_PAD_BOTTOM,
    }
}

/// Height of a bubble's `link_preview` card with one line of each text and without the picture:
/// an estimate until the bubble is measured ([`link_preview_size`]).
#[must_use]
pub fn link_preview_card_height(lp: &LinkPreviewData) -> i32 {
    link_preview_card_rows(lp).height
}

/// Whether the card is about a payment: it has a layout and a button of its own.
fn is_payment_card(lp: &LinkPreviewData) -> bool {
    is_invoice_link_preview(lp) || parse_paid_media_stars(lp).is_some()
}

/// Height of the card of `lp` in `width` pixels, and the width it would like to have.
pub(super) fn link_preview_size(
    painter: &egui::Painter,
    lp: &LinkPreviewData,
    width: i32,
) -> (i32, i32) {
    if is_payment_card(lp) {
        return (link_preview_card_rows(lp).height, 240);
    }
    let white = crate::history::link_preview::PreviewColors {
        accent: Color32::WHITE,
        name: Color32::WHITE,
        text: Color32::WHITE,
    };
    let layout = crate::history::link_preview::layout(painter, lp, width as f32, white);
    (layout.size.y as i32, layout.optimal_width as i32)
}

/// Optional bot inline-keyboard rendering context passed into [`paint_message_element_with_bots`].
pub struct InlineKeyboardRenderCtx<'a> {
    /// Shared per-chat inline keyboard loading/pressed state.
    pub state: &'a mut InlineKeyboardState,
    /// Owning bot user id, if known.
    pub bot_id: Option<tg_bots::stand_in::UserId>,
    /// Whether the bot is verified (affects URL confirmation behavior).
    pub bot_verified: bool,
    /// Active UI palette for semantic bot button colors.
    pub palette: &'a Palette,
}

/// Converts a `tg-history` integer [`tg_history::Rect`] offset by `(ox, oy)` into an `egui::Rect`.
#[inline]
#[must_use]
pub fn hist_rect_to_egui(r: tg_history::Rect, ox: f32, oy: f32) -> Rect {
    Rect::from_min_size(
        Pos2::new(ox + r.x as f32, oy + r.y as f32),
        Vec2::new(r.width.max(0) as f32, r.height.max(0) as f32),
    )
}

/// Paints a tdesktop message bubble shell with per-corner rounding, drop shadow, and speech tail
/// (`Ui::PaintBubble` in `ui/chat/message_bubble.cpp`).
pub fn paint_message_bubble_shell(
    painter: &Painter,
    rect: Rect,
    rounding: BubbleRounding,
    fill: Color32,
    shadow: Color32,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }

    let cr = bubble_rounding_to_egui(rounding);

    // Subtle 1.5px bottom drop shadow (`st::msgShadow = 2px`).
    let shadow_rect = rect.translate(Vec2::new(0.0, 1.5));
    painter.rect_filled(shadow_rect, cr, shadow);

    // Main rounded bubble body.
    painter.rect_filled(rect, cr, fill);

    // Curved speech-bubble tail on bottom-left (incoming) or bottom-right (outgoing).
    if rounding.bottom_left == BubbleCornerRounding::Tail {
        let bx = rect.left();
        let by = rect.bottom();
        let tail_pts = vec![
            Pos2::new(bx + 4.0, by),
            Pos2::new(bx - 7.0, by),
            Pos2::new(bx - 2.5, by - 3.5),
            Pos2::new(bx, by - 10.0),
            Pos2::new(bx + 4.0, by - 10.0),
        ];
        painter.add(Shape::convex_polygon(
            tail_pts.iter().map(|p| *p + Vec2::new(0.0, 1.5)).collect(),
            shadow,
            Stroke::NONE,
        ));
        painter.add(Shape::convex_polygon(tail_pts, fill, Stroke::NONE));
    }
    if rounding.bottom_right == BubbleCornerRounding::Tail {
        let bx = rect.right();
        let by = rect.bottom();
        let tail_pts = vec![
            Pos2::new(bx - 4.0, by),
            Pos2::new(bx + 7.0, by),
            Pos2::new(bx + 2.5, by - 3.5),
            Pos2::new(bx, by - 10.0),
            Pos2::new(bx - 4.0, by - 10.0),
        ];
        painter.add(Shape::convex_polygon(
            tail_pts.iter().map(|p| *p + Vec2::new(0.0, 1.5)).collect(),
            shadow,
            Stroke::NONE,
        ));
        painter.add(Shape::convex_polygon(tail_pts, fill, Stroke::NONE));
    }
}

/// `st::msgServiceFont` (13px semibold), used for service pills and date badges.
#[must_use]
pub fn service_font() -> FontId {
    FontId::new(13.0, tg_ui::fonts::family_semibold())
}

/// Service message text as tdesktop renders it (`HistoryService::setServiceText`):
/// `lng_action_created_channel` for broadcast channels, `lng_action_created_chat` with «»
/// quotes for groups.
#[must_use]
pub fn service_text(msg: &HistoryMessage, svc: &crate::history::backend::ServiceAction) -> String {
    use crate::history::backend::ServiceAction;
    match svc {
        ServiceAction::ChatCreated { title } => {
            let broadcast = matches!(
                msg.peer_id.kind(),
                tg_app_core::stand_in::types::PeerKind::Channel
            ) && (msg.is_post || msg.from_id == msg.peer_id);
            if broadcast {
                tg_lang::tr::lng_action_created_channel()
            } else {
                tg_lang::tr::lng_action_created_chat(&msg.sender_name, title)
            }
        }
        _ => svc.display_text(&msg.sender_name),
    }
}

/// Paints a centered date separator pill (`DateBadge`, `history_view_service_message.cpp`).
pub fn paint_date_separator(
    painter: &Painter,
    date_rect: Rect,
    label: &str,
    colors: &HistoryColors,
) {
    let radius = (date_rect.height() * 0.5).ceil() as u8;
    painter.rect_filled(date_rect, CornerRadius::same(radius), colors.service_bg);
    painter.text(
        Pos2::new(
            date_rect.left() + MSG_SERVICE_PADDING.left as f32,
            date_rect.top() + MSG_SERVICE_PADDING.top as f32,
        ),
        Align2::LEFT_TOP,
        label,
        service_font(),
        colors.service_fg,
    );
}

/// Paints the full-width "Unread messages" divider bar at the top `top_y` of its room
/// (`UnreadBar::paint`, `history_view_element.cpp`).
pub fn paint_unread_bar(
    painter: &Painter,
    row_left: f32,
    row_width: f32,
    top_y: f32,
    colors: &HistoryColors,
) {
    let line = LINE_WIDTH as f32;
    let top = top_y + tg_history::unread_bar_margin_top() as f32;
    let bottom = top_y + tg_history::unread_bar_height() as f32;
    let bar = Rect::from_min_max(
        Pos2::new(row_left, top),
        Pos2::new(row_left + row_width, bottom - line),
    );
    painter.rect_filled(bar, CornerRadius::ZERO, colors.unread_bar_bg);
    painter.rect_filled(
        Rect::from_min_max(bar.left_bottom(), Pos2::new(bar.right(), bottom)),
        CornerRadius::ZERO,
        crate::history::look::named(colors, "historyUnreadBarBorder"),
    );
    let galley = painter.layout_no_wrap(
        tg_lang::tr::lng_unread_bar_some(),
        tg_ui::fonts::font_id_from_style(tg_ui::tg_style::st::history_unread_bar_font),
        colors.unread_bar_fg,
    );
    let font_height = tg_history::consts::FontMetrics::default().unread_bar.height;
    let skip = HISTORY_UNREAD_BAR_HEIGHT - 2 * LINE_WIDTH - font_height;
    let left = row_left + ((row_width - galley.size().x.ceil()) / 2.0).trunc();
    painter.galley(
        Pos2::new(left, top + (skip / 2) as f32),
        galley,
        colors.unread_bar_fg,
    );
}

/// Paints a centered service message (`HistoryView::Service`), including interactive
/// `NoForwardsRequest`, `SuggestBirthday`, and `SuggestProfilePhoto` cards when applicable.
#[allow(clippy::too_many_arguments)]
pub fn paint_service_message_interactive(
    ui: &mut Ui,
    msg: &HistoryMessage,
    layout: &ServiceLayout,
    origin: Pos2,
    action_taken: bool,
    peer_name: &str,
    reduced_motion: bool,
    colors: &HistoryColors,
) -> Option<ServiceCardAction> {
    let svc = msg.service.as_ref()?;
    match svc {
        ServiceAction::NoForwardsRequest { expired, .. }
            if crate::history::no_forwards_request::should_render_no_forwards_request_card(
                *expired,
                action_taken,
            ) =>
        {
            let card_rect = if !layout.media_rect.is_empty() {
                hist_rect_to_egui(layout.media_rect, origin.x, origin.y)
            } else {
                let (w, h) = crate::history::no_forwards_request::measure_no_forwards_request_card(
                    *expired,
                    msg.outgoing,
                    action_taken,
                );
                let cx = origin.x + layout.current_size.width as f32 * 0.5;
                Rect::from_min_size(
                    Pos2::new(cx - w as f32 * 0.5, origin.y + layout.margin_top as f32),
                    Vec2::new(w as f32, h as f32),
                )
            };
            return crate::history::no_forwards_request::paint_no_forwards_request_card(
                ui,
                card_rect,
                msg,
                *expired,
                action_taken,
                colors,
            )
            .map(ServiceCardAction::NoForwards);
        }
        ServiceAction::SuggestBirthday { day, month, year } => {
            let card_rect = if !layout.media_rect.is_empty() {
                hist_rect_to_egui(layout.media_rect, origin.x, origin.y)
            } else {
                let (w, h) = crate::history::suggestion_cards::measure_birthday_suggestion_card(
                    msg.outgoing,
                );
                let cx = origin.x + layout.current_size.width as f32 * 0.5;
                Rect::from_min_size(
                    Pos2::new(cx - w as f32 * 0.5, origin.y + layout.margin_top as f32),
                    Vec2::new(w as f32, h as f32),
                )
            };
            return crate::history::suggestion_cards::paint_birthday_suggestion_card_with_tgs(
                ui,
                card_rect,
                msg,
                peer_name,
                *day,
                *month,
                *year,
                None,
                reduced_motion,
                colors,
            )
            .map(ServiceCardAction::Suggestion);
        }
        ServiceAction::SuggestProfilePhoto {
            photo_id,
            access_hash,
            file_reference,
            is_video,
            fallback_rgb,
            ..
        } => {
            let card_rect = if !layout.media_rect.is_empty() {
                hist_rect_to_egui(layout.media_rect, origin.x, origin.y)
            } else {
                let (w, h) = crate::history::suggestion_cards::measure_userpic_suggestion_card();
                let cx = origin.x + layout.current_size.width as f32 * 0.5;
                Rect::from_min_size(
                    Pos2::new(cx - w as f32 * 0.5, origin.y + layout.margin_top as f32),
                    Vec2::new(w as f32, h as f32),
                )
            };
            return crate::history::suggestion_cards::paint_userpic_suggestion_card(
                ui,
                card_rect,
                msg,
                peer_name,
                *photo_id,
                *access_hash,
                file_reference,
                *is_video,
                *fallback_rgb,
                colors,
            )
            .map(ServiceCardAction::Suggestion);
        }
        _ => {}
    }
    paint_service_message(ui.painter(), msg, layout, origin, colors);
    crate::history::service_links::follow(ui, msg, layout, origin, colors)
        .map(ServiceCardAction::Open)
}

/// The text of a service message as it is painted, and where.
pub(super) fn service_galley(
    painter: &Painter,
    text: String,
    layout: &ServiceLayout,
    origin: Pos2,
    colors: &HistoryColors,
) -> (std::sync::Arc<egui::Galley>, Pos2) {
    let bubble_rect = hist_rect_to_egui(layout.text_bubble_rect, origin.x, origin.y);
    let max_w = (bubble_rect.width() - MSG_SERVICE_PADDING.horizontal() as f32).max(20.0);
    let galley = painter.layout(text, service_font(), colors.service_fg, max_w);
    let at = Pos2::new(
        bubble_rect.center().x - galley.size().x * 0.5,
        bubble_rect.center().y - galley.size().y * 0.5,
    );
    (galley, at)
}

/// Paints a centered service message (`HistoryView::Service`).
pub fn paint_service_message(
    painter: &Painter,
    msg: &HistoryMessage,
    layout: &ServiceLayout,
    origin: Pos2,
    colors: &HistoryColors,
) {
    let Some(ref svc) = msg.service else {
        return;
    };
    let text = service_text(msg, svc);
    let bubble_rect = hist_rect_to_egui(layout.text_bubble_rect, origin.x, origin.y);
    if bubble_rect.is_positive() {
        let r = (bubble_rect.height() * 0.5).min(13.0).round() as u8;
        painter.rect_filled(bubble_rect, CornerRadius::same(r), colors.service_bg);
        let (galley, text_pos) = service_galley(painter, text, layout, origin, colors);
        painter.galley(text_pos, galley, colors.service_fg);
    }
}

/// Paints a complete regular chat message element using its [`MessageLayout`].
#[allow(clippy::too_many_arguments)]
pub fn paint_message_element(
    ui: &mut Ui,
    msg: &HistoryMessage,
    layout: &MessageLayout,
    origin: Pos2,
    selection: TextSelection,
    highlight_opacity: f64,
    show_sender_name: bool,
    colors: &HistoryColors,
    assets: &mut MediaAssetCache,
    voice_state: &mut VoicePlaybackState,
) -> Vec<MessagePaintEvent> {
    paint_message_element_internal(
        ui,
        msg.peer_id,
        msg,
        layout,
        origin,
        selection,
        highlight_opacity,
        show_sender_name,
        colors,
        assets,
        voice_state,
        None,
        None,
        None,
        false,
        None,
        &mut MessagePaintCache::default(),
        None,
        false,
    )
}

/// Paints a complete regular chat message element wired to [`HistoryMediaRuntime`].
#[allow(clippy::too_many_arguments)]
pub fn paint_message_element_with_runtime(
    ui: &mut Ui,
    peer_id: PeerId,
    msg: &HistoryMessage,
    layout: &MessageLayout,
    origin: Pos2,
    selection: TextSelection,
    highlight_opacity: f64,
    show_sender_name: bool,
    colors: &HistoryColors,
    assets: &mut MediaAssetCache,
    voice_state: &mut VoicePlaybackState,
    runtime: &mut HistoryMediaRuntime,
) -> Vec<MessagePaintEvent> {
    paint_message_element_internal(
        ui,
        peer_id,
        msg,
        layout,
        origin,
        selection,
        highlight_opacity,
        show_sender_name,
        colors,
        assets,
        voice_state,
        Some(runtime),
        None,
        None,
        false,
        None,
        &mut MessagePaintCache::default(),
        None,
        false,
    )
}

/// Paints a complete regular chat message element wired to [`HistoryMediaRuntime`] and inline bot keyboards.
#[allow(clippy::too_many_arguments)]
pub fn paint_message_element_with_bots(
    ui: &mut Ui,
    peer_id: PeerId,
    msg: &HistoryMessage,
    layout: &MessageLayout,
    origin: Pos2,
    selection: TextSelection,
    highlight_opacity: f64,
    show_sender_name: bool,
    colors: &HistoryColors,
    assets: &mut MediaAssetCache,
    voice_state: &mut VoicePlaybackState,
    runtime: &mut HistoryMediaRuntime,
    inline_kb: Option<InlineKeyboardRenderCtx<'_>>,
) -> Vec<MessagePaintEvent> {
    paint_message_element_internal(
        ui,
        peer_id,
        msg,
        layout,
        origin,
        selection,
        highlight_opacity,
        show_sender_name,
        colors,
        assets,
        voice_state,
        Some(runtime),
        inline_kb,
        None,
        false,
        None,
        &mut MessagePaintCache::default(),
        None,
        false,
    )
}

/// Paints a complete regular chat message element wired to [`HistoryMediaRuntime`], inline bot
/// keyboards, and optional AI message summary state (`messages.summarizeText`).
///
/// `paint_cache` is the message's [`MessagePaintCache`]: the body text prepared on an earlier
/// frame is painted again without being rebuilt. `text_state` is what the reader changed in the
/// text (revealed spoilers, expanded quotes); clicks that change it come back as
/// [`MessagePaintEvent::RevealSpoilers`] and [`MessagePaintEvent::ToggleQuote`].
#[allow(clippy::too_many_arguments)]
pub fn paint_message_element_full(
    ui: &mut Ui,
    peer_id: PeerId,
    msg: &HistoryMessage,
    layout: &MessageLayout,
    origin: Pos2,
    selection: TextSelection,
    highlight_opacity: f64,
    show_sender_name: bool,
    colors: &HistoryColors,
    assets: &mut MediaAssetCache,
    voice_state: &mut VoicePlaybackState,
    runtime: &mut HistoryMediaRuntime,
    inline_kb: Option<InlineKeyboardRenderCtx<'_>>,
    summary: Option<&MessageSummaryEntry>,
    paused_chat_effects: bool,
    reaction_userpics: Option<&ReactionUserpics>,
    paint_cache: &mut MessagePaintCache,
    text_state: Option<&MessageTextState>,
    last_and_self: bool,
) -> Vec<MessagePaintEvent> {
    paint_message_element_internal(
        ui,
        peer_id,
        msg,
        layout,
        origin,
        selection,
        highlight_opacity,
        show_sender_name,
        colors,
        assets,
        voice_state,
        Some(runtime),
        inline_kb,
        summary,
        paused_chat_effects,
        reaction_userpics,
        paint_cache,
        text_state,
        last_and_self,
    )
}

/// The text palette of a message: a selected one paints its spoiler particles in the selected
/// date colour (`inTextPaletteSelected` / `outTextPaletteSelected`, `spoilerFg:
/// msgInDateFgSelected`).
pub(crate) fn selected_text_palette(
    colors: &HistoryColors,
    outgoing: bool,
    selected: bool,
) -> tg_ui::stand_in::TextPalette {
    let mut palette = colors.text_palette(outgoing);
    if selected {
        palette.spoiler_fg = palette.select_spoiler_fg;
    }
    palette
}

#[allow(clippy::too_many_arguments)]
fn paint_message_element_internal(
    ui: &mut Ui,
    peer_id: PeerId,
    msg: &HistoryMessage,
    layout: &MessageLayout,
    origin: Pos2,
    selection: TextSelection,
    highlight_opacity: f64,
    show_sender_name: bool,
    colors: &HistoryColors,
    assets: &mut MediaAssetCache,
    voice_state: &mut VoicePlaybackState,
    mut runtime: Option<&mut HistoryMediaRuntime>,
    inline_kb: Option<InlineKeyboardRenderCtx<'_>>,
    summary: Option<&MessageSummaryEntry>,
    paused_chat_effects: bool,
    reaction_userpics: Option<&ReactionUserpics>,
    paint_cache: &mut MessagePaintCache,
    text_state: Option<&MessageTextState>,
    last_and_self: bool,
) -> Vec<MessagePaintEvent> {
    let mut events = Vec::new();
    let is_selected = selection.is_full();
    let ui_colors = colors.ui_colors();

    let bubble_rect = hist_rect_to_egui(
        layout.geometry_without_outside_reactions(),
        origin.x,
        origin.y,
    );

    let bubble_fill = match (layout.has_out_layout, is_selected) {
        (true, false) => colors.msg_out_bg,
        (true, true) => colors.msg_out_bg_selected,
        (false, false) => colors.msg_in_bg,
        (false, true) => colors.msg_in_bg_selected,
    };

    // 1. Bubble shell (unless unwrapped, e.g. Lottie sticker).
    if layout.has_bubble {
        let mut fill = bubble_fill;
        if highlight_opacity > 0.01 {
            let hl = colors.highlight_tint;
            fill = tg_ui::anim::color_lerp(
                fill,
                Color32::from_rgb(hl.r(), hl.g(), hl.b()),
                highlight_opacity * 0.35,
            );
        }
        let shadow = if layout.has_out_layout {
            colors.msg_out_shadow
        } else {
            colors.msg_in_shadow
        };
        paint_message_bubble_shell(
            ui.painter(),
            bubble_rect,
            layout.bubble_rounding,
            fill,
            shadow,
        );
    }

    // 2. Stacked bubble headers: sender name, forward header, reply header.
    let inner_left = bubble_rect.left() + MSG_PADDING.left as f32;
    let inner_w = (bubble_rect.width() - MSG_PADDING.horizontal() as f32).max(40.0);
    let mut header_y = bubble_rect.top() + MSG_PADDING.top as f32;

    if layout.has_bubble && layout.header_heights.from_name_or_via > 0 {
        let line = Rect::from_min_size(
            Pos2::new(inner_left, header_y),
            Vec2::new(inner_w, layout.header_heights.from_name_or_via as f32),
        );
        // `!displayForwardedFrom()`: a forwarded message names its inline bot in the forward
        // header.
        let via_fg = msg
            .forward
            .is_none()
            .then(|| crate::history::name_line::via_fg(colors, layout.has_out_layout));
        let via_rect = if show_sender_name {
            let name_fg =
                crate::history::name_line::sender_name_fg(msg, colors, &ui_colors, is_selected);
            crate::history::name_line::paint_from_name(
                ui.painter(),
                msg,
                line,
                name_fg,
                via_fg,
                colors,
                ui.ctx().input(|i| i.time),
            )
        } else {
            via_fg.and_then(|fg| {
                crate::history::name_line::paint_via_line(ui.painter(), msg, line, fg)
            })
        };
        let clicked =
            via_rect.and_then(|rect| crate::history::name_line::via_clicked(ui, msg, rect));
        events.extend(clicked.map(MessagePaintEvent::OpenLink));
        header_y += layout.header_heights.from_name_or_via as f32;
    }

    if layout.has_bubble
        && let Some(ref fwd) = msg.forward
        && layout.header_heights.forwarded > 0
    {
        let fwd_color = if layout.has_out_layout {
            colors.msg_out_reply_bar
        } else {
            colors.msg_in_reply_bar
        };
        let label = crate::history::name_line::forwarded_header_text(msg, fwd);
        let pos = Pos2::new(inner_left, header_y);
        let galley = ui
            .painter()
            .layout_no_wrap(label, FontId::proportional(12.5), fwd_color);
        let line = Rect::from_min_size(pos, galley.size()).intersect(bubble_rect);
        let id = Id::unique(("tg_forward_header", peer_id.0, msg.id.0));
        let header = ui.interact(line, id, Sense::click());
        let header = header.on_hover_cursor(CursorIcon::PointingHand);
        let clicked = crate::history::name_line::via_rect_in_header(msg, &galley, pos)
            .and_then(|rect| crate::history::name_line::via_clicked(ui, msg, rect));
        if header.clicked() && clicked.is_none() {
            events.push(MessagePaintEvent::OpenForward);
        }
        events.extend(clicked.map(MessagePaintEvent::OpenLink));
        ui.painter().galley(pos, galley, fwd_color);
        header_y += layout.header_heights.forwarded as f32;
    }

    if layout.has_bubble
        && let Some(ref reply) = msg.reply
        && layout.header_heights.reply > 0
    {
        let reply_h = (layout.header_heights.reply - 4).max(32) as f32;
        let reply_rect = Rect::from_min_size(
            Pos2::new(inner_left, header_y + 2.0),
            Vec2::new(inner_w, reply_h),
        );
        // `Reply::paint`: the colours of the author (`coloredReplyCache`), or of the bubble in an
        // own message and while nobody is known.
        let accent = reply
            .author_accent
            .unwrap_or_else(|| tg_ui::peer_color::PeerAccent::for_peer_id(reply.author_color_id));
        let known = !reply.author_name.is_empty();
        let (name_fg, bar, background) = if layout.has_out_layout {
            // `MessageStyle::msgServiceFg` for the name.
            let name = crate::history::look::named(colors, "msgOutServiceFg");
            let bar = colors.msg_out_reply_bar;
            (name, bar, bar.gamma_multiply(REPLY_BG_OPACITY))
        } else if reply.author_name.is_empty() {
            let bar = colors.msg_in_reply_bar;
            (bar, bar, colors.msg_in_reply_bg)
        } else {
            let accent = crate::history::name_line::reply_author_name_fg(
                reply,
                colors,
                &ui_colors,
                is_selected,
            );
            let bar = accent.gamma_multiply(REPLY_BAR_OPACITY);
            (accent, bar, accent.gamma_multiply(REPLY_BG_OPACITY))
        };
        let look = ReplyLook {
            bar,
            outlines: author_outlines(accent, known, layout.has_out_layout, bar, colors),
            background,
            name: name_fg,
            text: colors.text_fg,
            spoiler: selected_text_palette(colors, layout.has_out_layout, is_selected).spoiler_fg,
        };
        events.extend(paint_reply_block(
            ui, assets, peer_id, msg, reply, reply_rect, look,
        ));
    }

    // 3. Media attachment (photo, album, video, document, voice, Lottie sticker, poll).
    if let Some(ref media) = msg.media
        && !layout.media_rect.is_empty()
    {
        // An unwrapped sticker sits in its content rect, the time beside or below it
        // (`UnwrappedMedia::draw`).
        let media_rect = if matches!(media, HistoryMedia::Sticker(_))
            && !layout.unwrapped_content_rect.is_empty()
        {
            hist_rect_to_egui(layout.unwrapped_content_rect, origin.x, origin.y)
        } else {
            hist_rect_to_egui(layout.media_rect, origin.x, origin.y)
        };
        if matches!(media, HistoryMedia::RoundVideo(_)) && !layout.has_bubble {
            place_round_transcribe_button(ui, msg, layout, origin, colors);
        }
        let media_rounding = if layout.has_bubble {
            let mut r = layout.message_rounding;
            let caption_above = !msg.text.is_empty() && super::inner::caption_is_above(msg);
            if layout.header_heights.total() > 0 || caption_above {
                r.top_left = BubbleCornerRounding::None;
                r.top_right = BubbleCornerRounding::None;
            }
            if !msg.text.is_empty()
                && !layout
                    .media_layout
                    .as_ref()
                    .is_some_and(|m| m.is_bubble_bottom)
            {
                r.bottom_left = BubbleCornerRounding::None;
                r.bottom_right = BubbleCornerRounding::None;
            }
            r
        } else {
            layout.message_rounding
        };

        let view_once_kind = match media {
            HistoryMedia::Photo(_) => {
                Some(tg_app_info::boxes::self_destruct::ViewOnceMediaKind::Photo)
            }
            HistoryMedia::Video(_) => {
                Some(tg_app_info::boxes::self_destruct::ViewOnceMediaKind::Video)
            }
            HistoryMedia::Voice(_) => {
                Some(tg_app_info::boxes::self_destruct::ViewOnceMediaKind::Voice)
            }
            HistoryMedia::RoundVideo(_) => {
                Some(tg_app_info::boxes::self_destruct::ViewOnceMediaKind::RoundVideo)
            }
            _ => None,
        };

        let media_ev = if let (Some(ttl_seconds), Some(kind)) =
            (msg.extra.ttl_seconds.filter(|&t| t > 0), view_once_kind)
        {
            if tg_app_info::boxes::self_destruct::paint_view_once_media_plate(
                ui,
                msg.id,
                media_rect,
                kind,
                ttl_seconds,
                msg.extra.ttl_viewed,
            ) {
                Some(crate::history::media::MediaInteraction::OpenViewOnceMedia {
                    msg_id: msg.id,
                    kind,
                })
            } else {
                None
            }
        } else if let HistoryMedia::Poll(poll) = media {
            let extras = msg.extra.poll_extras.as_ref();
            let view = crate::history::poll_view::PollView::new(
                ui.painter(),
                poll,
                extras,
                media_rect.width(),
                layout.media_rect.y == layout.geometry.y,
                tg_history::skip_block_width(layout.bottom_info.optimal_size.width) as f32,
                colors,
            );
            let opened = view.media().and_then(|(media, place)| {
                let place = place.translate(media_rect.min.to_vec2());
                let place = crate::history::poll_view::media_frame(
                    ui,
                    media,
                    place,
                    layout.has_out_layout,
                    colors,
                );
                // `Poll::Header::topMediaRounding`.
                let rounding = BubbleRounding {
                    bottom_left: BubbleCornerRounding::Small,
                    bottom_right: BubbleCornerRounding::Small,
                    ..media_rounding
                };
                let overlay = is_selected.then_some(colors.msg_sticker_overlay);
                match runtime.as_deref_mut() {
                    Some(rt) => paint_history_media_with_runtime(
                        ui,
                        peer_id,
                        msg.id,
                        &msg.sender_name,
                        media,
                        None,
                        place,
                        rounding,
                        layout.has_out_layout,
                        colors,
                        assets,
                        voice_state,
                        rt,
                        overlay,
                    ),
                    None => paint_history_media(
                        ui,
                        msg.id,
                        media,
                        None,
                        place,
                        rounding,
                        layout.has_out_layout,
                        colors,
                        assets,
                        voice_state,
                    ),
                }
            });
            let pressed = view.show(
                ui,
                msg.id,
                media_rect.min,
                extras,
                layout.has_out_layout,
                bubble_fill,
                colors,
            );
            opened.or(pressed)
        } else if let Some(rt) = runtime.as_deref_mut() {
            paint_history_media_with_runtime(
                ui,
                peer_id,
                msg.id,
                &msg.sender_name,
                media,
                layout.media_layout.as_ref(),
                media_rect,
                media_rounding,
                layout.has_out_layout,
                colors,
                assets,
                voice_state,
                rt,
                is_selected.then_some(colors.msg_sticker_overlay),
            )
        } else {
            paint_history_media(
                ui,
                msg.id,
                media,
                layout.media_layout.as_ref(),
                media_rect,
                media_rounding,
                layout.has_out_layout,
                colors,
                assets,
                voice_state,
            )
        };
        if let Some(paid) = msg.extra.paid.filter(|paid| !paid.locked) {
            crate::history::cover_tag::paint_purchased_tag(ui.painter(), media_rect, paid.stars);
        }
        if let Some(ev) = media_ev {
            events.push(MessagePaintEvent::Media(ev));
        }
    }

    // 3a. What a message without a bubble answers, or where it is from.
    let beside = matches!(
        msg.media,
        Some(HistoryMedia::RoundVideo(_) | HistoryMedia::Sticker(_))
    ) || (msg.media.is_none() && layout.unwrapped);
    if !layout.has_bubble && beside && !layout.media_rect.is_empty() {
        events.extend(paint_side_plate(
            ui, assets, peer_id, msg, layout, origin, colors,
        ));
    }

    // 3b. A message of only 1-3 emoji (`LargeEmoji::draw`) or of only custom emoji
    // (`CustomEmoji::draw`): large emoji without a bubble.
    let large_emoji = (msg.media.is_none() && layout.unwrapped && !layout.media_rect.is_empty())
        .then(|| crate::history::large_emoji::large_emoji_text(&msg.text))
        .flatten();
    match &large_emoji {
        Some(crate::history::large_emoji::LargeEmoji::Isolated(emoji)) => {
            let row = tg_history::large_emoji_inner_rect(
                layout.media_rect,
                emoji.len(),
                layout.has_right_layout,
            );
            // A selected message colours its emoji (`LargeEmoji::draw`, `.colored`).
            crate::history::large_emoji::paint_large_emoji(
                ui.ctx(),
                ui.painter(),
                emoji,
                hist_rect_to_egui(row, origin.x, origin.y),
                is_selected.then_some(colors.msg_sticker_overlay),
                colors.text_fg,
            );
        }
        Some(crate::history::large_emoji::LargeEmoji::Animated(sticker)) => {
            if let Some(rt) = runtime.as_deref_mut() {
                rt.paint_emoji_sticker(
                    ui,
                    msg.id,
                    sticker,
                    hist_rect_to_egui(layout.unwrapped_content_rect, origin.x, origin.y),
                    is_selected.then_some(colors.msg_sticker_overlay),
                );
            }
        }
        Some(crate::history::large_emoji::LargeEmoji::OnlyCustom(lines)) => {
            crate::history::large_emoji::paint_only_custom(
                ui.ctx(),
                ui.painter(),
                lines,
                layout.media_rect,
                layout.has_right_layout,
                origin,
                colors.text_fg,
                is_selected.then_some(colors.msg_sticker_overlay),
            );
        }
        None => {}
    }

    // Room of the web page: over the text when the sender put it there (`invert_media`).
    let preview_h = msg
        .extra
        .link_preview
        .as_ref()
        .filter(|_| layout.has_bubble)
        .map_or(0.0, |lp| {
            link_preview_size(ui.painter(), lp, inner_w as i32).0 as f32
        });
    let preview_above = preview_h > 0.0
        && !msg.text.is_empty()
        && msg
            .extra
            .link_preview
            .as_ref()
            .is_some_and(|lp| lp.above_text && !is_payment_card(lp));

    // 4. Rich document message blocks + formulas OR standard formatted message body.
    if let Some(ref rich_payload) = msg.extra.rich_message
        && !layout.text_rect.is_empty()
    {
        let text_rect = hist_rect_to_egui(layout.text_rect, origin.x, origin.y);
        let view_style =
            tg_app_media::webview::rich_page_view::RichPageViewStyle::from_history_colors(
                colors,
                layout.has_out_layout,
            );
        let mut rich_events = Vec::new();
        ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
            rich_events = tg_app_media::webview::formula_widget::with_math_engine(|engine| {
                tg_app_media::webview::rich_page_view::paint_rich_page(
                    ui,
                    ("tg_rich_msg_bubble", msg.id.0),
                    engine,
                    &rich_payload.page,
                    text_rect.width().max(60.0),
                    &view_style,
                )
            });
        });
        for ev in rich_events {
            let tg_app_media::webview::rich_page_view::RichPageViewEvent::OpenLink(url) = ev;
            events.push(MessagePaintEvent::OpenLink(url));
        }
    } else if !msg.text.is_empty() && !layout.text_rect.is_empty() {
        let mut full_text_rect = hist_rect_to_egui(layout.text_rect, origin.x, origin.y);
        if preview_above {
            full_text_rect.min.y += preview_h + 2.0 * MEDIA_IN_BUBBLE_SKIP as f32;
        }
        let summary_h = crate::history::summary_header::summary_reserved_height(
            msg.extra.summary_from_language.as_deref(),
            summary,
        ) as f32;
        let summary_shown = summary.is_some_and(|e| e.shown);
        let text_rect = if layout.has_bubble && summary_h > 0.0 {
            let hdr_h = summary_h.min((full_text_rect.height() - 14.0).max(24.0));
            let summary_rect = Rect::from_min_size(
                full_text_rect.min,
                Vec2::new(full_text_rect.width().max(inner_w), hdr_h),
            );
            let act = if summary_shown {
                crate::history::summary_header::paint_summary_header(
                    ui,
                    msg.id,
                    summary_rect,
                    layout.has_out_layout,
                    summary.is_some_and(|e| e.loading),
                    paused_chat_effects,
                    colors,
                )
            } else {
                crate::history::summary_header::paint_summary_pill(
                    ui,
                    msg.id,
                    summary_rect,
                    layout.has_out_layout,
                    summary,
                    colors,
                )
            };
            if let Some(a) = act {
                match a {
                    crate::history::summary_header::SummaryHeaderAction::Toggle(mid) => {
                        events.push(MessagePaintEvent::ToggleSummary(mid));
                    }
                    crate::history::summary_header::SummaryHeaderAction::AboutAi(mid) => {
                        events.push(MessagePaintEvent::AboutAiSummary(mid));
                    }
                }
            }
            Rect::from_min_max(
                Pos2::new(full_text_rect.left(), full_text_rect.top() + hdr_h),
                full_text_rect.max,
            )
        } else {
            full_text_rect
        };

        let summary_loading_fallback = tg_text::TextWithEntities::simple("Summarizing...");
        let active_text: &tg_text::TextWithEntities = if summary_shown {
            if let Some(s) = summary {
                if !s.text.is_empty() {
                    &s.text
                } else if s.loading {
                    &summary_loading_fallback
                } else {
                    &msg.text
                }
            } else {
                &msg.text
            }
        } else {
            &msg.text
        };

        let style = message_text_style();
        let text_pal = selected_text_palette(colors, layout.has_out_layout, is_selected);
        // The body is prepared once per message text (`MessagePaintCache::body`) and painted
        // from that on later frames.
        let body_wrap =
            crate::history::text_bridge::painted_wrap(active_text, text_rect.width() as i32);
        let body_wrap = (body_wrap as f32).max(40.0);
        let spoiler_reveal = text_state.map(|s| s.spoiler_reveal(ui.input(|i| i.time)));
        let mut spoilers_clicked = false;
        let page_times = paint_cache.page_times();
        match paint_cache.body(active_text) {
            PreparedBody::Blocks(prepared) => {
                // The list keeps the selection (`HistoryInner::_selectedTextSelection`) in
                // chars, the widget hit-tests and highlights in UTF-16 of the same text.
                let source = active_text.text.as_str();
                let shown = if selection.is_empty() || selection.is_full() {
                    tg_text::TextSelection::default()
                } else {
                    let utf16 = |at: u16| {
                        let units = char_to_utf16(source, usize::from(at));
                        units.min(usize::from(u16::MAX)) as u16
                    };
                    tg_text::TextSelection::new(utf16(selection.from), utf16(selection.to))
                };
                let mut opts = RichTextOptions::new(colors.text_fg, body_wrap)
                    .selectable(true)
                    .external_selection(true)
                    .selection(shown);
                opts.syntax_palette = Some(if colors.is_night {
                    SyntaxHighlightPalette::night()
                } else {
                    SyntaxHighlightPalette::day()
                });
                // `Message::paintText`: a quote is in the colours of who wrote the message.
                let quote = if layout.has_out_layout {
                    colors.msg_out_reply_bar
                } else {
                    crate::history::name_line::sender_name_fg(msg, colors, &ui_colors, is_selected)
                };
                opts.quote_outline = Some(quote);
                opts.quote_bg = Some(quote.gamma_multiply(REPLY_BG_OPACITY));
                opts.pre_bg = Some(text_pal.mono_fg.gamma_multiply(REPLY_BG_OPACITY));
                opts.spoiler_reveal = spoiler_reveal;
                opts.rtl_from_right_edge = true;
                opts.expanded_blockquotes = text_state.map(|s| s.expanded_quotes.clone());
                let mut clicked_link: Option<(String, bool)> = None;
                let mut toggled_quote = None;
                let mut drag = None;
                ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
                    let resp = render_prepared_text_with_entities(
                        ui,
                        Id::unique(("tg_msg_entity_text", msg.id.0)),
                        prepared,
                        &style,
                        &text_pal,
                        &opts,
                        None,
                    );
                    if let Some(link) = resp.clicked_link {
                        let is_hidden = asks_before_opening(link.kind, &link.target);
                        clicked_link = Some((link.target, is_hidden));
                    }
                    spoilers_clicked = resp.spoiler_toggled;
                    toggled_quote = resp.blockquote_toggled;
                    drag = resp.drag;
                });
                // A drag in a code block or a quote selects through the list like plain text,
                // so the menu, Reply with Quote and a drag into other messages see it (TGB-3024).
                if let Some(drag) = drag {
                    let char_index = utf16_to_char(source, drag.utf16_offset);
                    events.push(if drag.started {
                        MessagePaintEvent::TextDragStart {
                            msg_id: msg.id,
                            char_index,
                        }
                    } else {
                        MessagePaintEvent::TextDragUpdate {
                            msg_id: msg.id,
                            char_index,
                        }
                    });
                }
                if let Some(block) = toggled_quote {
                    events.push(MessagePaintEvent::ToggleQuote {
                        msg_id: msg.id,
                        block,
                    });
                }
                if let Some((url, is_hidden)) = clicked_link {
                    if is_hidden {
                        events.push(MessagePaintEvent::OpenHiddenLink(url));
                    } else {
                        events.push(MessagePaintEvent::OpenLink(url));
                    }
                }
            }
            PreparedBody::Spans { text: prepared, .. } => {
                // Paint partial text-selection background rectangles before drawing the text
                // galley; the spoiler cover over them takes the selected colour.
                let selected_rects = if !selection.is_empty() && !selection.is_full() {
                    let sel_galley =
                        prepared.plain_galley(ui, &style, &text_pal, colors.text_fg, body_wrap);
                    char_range_rects(
                        &sel_galley,
                        text_rect.min,
                        usize::from(selection.from),
                        usize::from(selection.to),
                    )
                } else {
                    Vec::new()
                };
                for sr in &selected_rects {
                    ui.painter()
                        .rect_filled(*sr, CornerRadius::same(2), colors.text_select_bg);
                }

                // Drag-select sensing over the text rect. It is registered below the text: a
                // drag-only widget on top would take the press from the links under it (egui's
                // hit test gives the click to nobody), so no link in the text was clickable.
                let drag_resp = ui.interact(
                    text_rect,
                    Id::unique(("tg_msg_text_drag", msg.id.0)),
                    Sense::drag(),
                );

                // Render interactive rich text (links, bold, italic, mono, underline, strike, spoiler).
                let mut clicked_link = None;
                ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
                    let id = Id::unique(("tg_msg_text", msg.id.0));
                    let resp = render_prepared_rich_text_selected(
                        ui,
                        id,
                        prepared,
                        &style,
                        &text_pal,
                        colors.text_fg,
                        body_wrap,
                        spoiler_reveal,
                        &selected_rects,
                    );
                    clicked_link = resp.clicked_link;
                    spoilers_clicked = resp.spoiler_toggled;
                });
                if let Some(url) = clicked_link {
                    let is_hidden = active_text
                        .entities
                        .iter()
                        .any(|e| e.data() == url && asks_before_opening(e.entity_type(), &url))
                        || page_times
                            .as_ref()
                            .is_some_and(|times| times.leads_to_page(&url));
                    if is_hidden {
                        events.push(MessagePaintEvent::OpenHiddenLink(url));
                    } else {
                        events.push(MessagePaintEvent::OpenLink(url));
                    }
                }

                // The text sets the hand cursor over a link; elsewhere the I-beam.
                if drag_resp.hovered() && ui.ctx().output(|o| o.cursor_icon) == CursorIcon::Default
                {
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                }
                // Only the left button selects: a right press on the selection opens the
                // context menu over it (`HistoryInner::mousePressEvent`), TGB-3016.
                let started = drag_resp.drag_started_by(egui::PointerButton::Primary);
                if started || drag_resp.dragged_by(egui::PointerButton::Primary) {
                    let drag_galley =
                        prepared.plain_galley(ui, &style, &text_pal, colors.text_fg, body_wrap);
                    if let Some(ptr) = ui.ctx().pointer_interact_pos() {
                        let (char_index, _) =
                            pointer_to_char_index(&drag_galley, text_rect.min, ptr);
                        if started {
                            events.push(MessagePaintEvent::TextDragStart {
                                msg_id: msg.id,
                                char_index,
                            });
                        } else {
                            events.push(MessagePaintEvent::TextDragUpdate {
                                msg_id: msg.id,
                                char_index,
                            });
                        }
                    }
                }
            }
        }
        if spoilers_clicked {
            events.push(MessagePaintEvent::RevealSpoilers(msg.id));
        }
    }

    // 4b. Link preview / Invoice / Paid Media interactive card inside the bubble.
    if layout.has_bubble
        && let Some(ref lp) = msg.extra.link_preview
    {
        let card_h = preview_h;
        let skip = MEDIA_IN_BUBBLE_SKIP as f32;
        // The time below the block takes its skip block, unless the reactions carry it.
        let date_room = if msg.reactions.is_empty() {
            let fonts = tg_history::consts::FontMetrics::default();
            tg_history::skip_block_height(&fonts) as f32
        } else {
            0.0
        };
        let card_top = if preview_above {
            hist_rect_to_egui(layout.text_rect, origin.x, origin.y).top() + skip
        } else if !layout.text_rect.is_empty() {
            let text_rect = hist_rect_to_egui(layout.text_rect, origin.x, origin.y);
            (text_rect.bottom() - date_room - skip - card_h).max(text_rect.top())
        } else {
            (bubble_rect.bottom() - 24.0 - card_h).max(bubble_rect.top() + 8.0)
        };
        let card_rect =
            Rect::from_min_size(Pos2::new(inner_left, card_top), Vec2::new(inner_w, card_h));
        let sender_accent = (!layout.has_out_layout).then(|| {
            crate::history::name_line::sender_name_fg(msg, colors, &ui_colors, is_selected)
        });
        if let Some(ev) = paint_link_preview_card(
            ui,
            peer_id,
            msg,
            lp,
            card_rect,
            layout.has_out_layout,
            sender_accent,
            colors,
            assets,
            runtime,
        ) {
            events.push(ev);
        }
    }

    // 5. Reactions row (`Reactions::InlineList`: emoji + count, or reactor userpics in
    // private chats). The full picker opens from the context menu reaction strip.
    if !msg.reactions.is_empty() && !layout.reactions_rect.is_empty() {
        let chips: Vec<Rect> = if layout.reaction_buttons.len() == msg.reactions.len() {
            layout
                .reaction_buttons
                .iter()
                .map(|r| hist_rect_to_egui(*r, origin.x, origin.y))
                .collect()
        } else {
            let react_rect = hist_rect_to_egui(layout.reactions_rect, origin.x, origin.y);
            single_row_chip_rects(ui, msg, react_rect, reaction_userpics)
        };
        let clicked = paint_reactions_row(
            ui,
            msg,
            &chips,
            layout.has_out_layout,
            layout.reactions_in_bubble,
            colors,
            reaction_userpics,
            assets,
        );
        events.extend(clicked.map(|clicked| match clicked {
            ReactionRowAction::Toggle(emoji) => MessagePaintEvent::ToggleReaction {
                msg_id: msg.id,
                emoji,
            },
            ReactionRowAction::Stars => MessagePaintEvent::OpenPaidReactions(msg.id),
        }));
    }

    // 5b. Inline translation, via-bot/effect badges, and channel comments footer bar.
    if layout.has_bubble {
        if let Some((ref lang, ref translated)) = msg.extra.translated_text {
            let tr_rect = Rect::from_min_size(
                Pos2::new(inner_left, bubble_rect.bottom() - 40.0),
                Vec2::new(inner_w, 20.0),
            );
            let tr_galley = ui.painter().layout_no_wrap(
                format!("({}) {}", lang.to_uppercase(), translated),
                FontId::proportional(11.5),
                colors.active_text_fg,
            );
            let tr_painter = ui.painter().with_clip_rect(tr_rect);
            tg_app_core::ui_icons::paint_style_tinted(
                &tr_painter,
                Rect::from_center_size(
                    Pos2::new(
                        tr_rect.left() + 7.0,
                        tr_rect.top() + tr_galley.size().y * 0.5,
                    ),
                    Vec2::splat(13.0),
                ),
                tg_ui::tg_style::st::menu_icon_translate,
                colors.active_text_fg,
            );
            tr_painter.galley(
                Pos2::new(tr_rect.left() + 17.0, tr_rect.top()),
                tr_galley,
                colors.active_text_fg,
            );
            let orig_resp = ui.interact(
                tr_rect,
                Id::unique(("tg_msg_tr_clear", msg.id.0)),
                Sense::click(),
            );
            if orig_resp.on_hover_text("Click to show original").clicked() {
                events.push(MessagePaintEvent::ClearTranslation(msg.id));
            }
        }
        if let Some(count) = msg.extra.replies_count
            && msg.is_post
        {
            let comm_rect = if !layout.comments_rect.is_empty() {
                hist_rect_to_egui(layout.comments_rect, origin.x, origin.y)
            } else {
                Rect::from_min_size(
                    Pos2::new(bubble_rect.left() + 8.0, bubble_rect.bottom() - 26.0),
                    Vec2::new((bubble_rect.width() - 16.0).max(80.0), 22.0),
                )
            };
            let comm_resp = ui.interact(
                comm_rect,
                Id::unique(("tg_post_comments", msg.id.0)),
                Sense::click(),
            );
            let comm_text = if count == 0 {
                tg_lang::tr::lng_comments_open_none()
            } else if count == 1 {
                "1 comment".to_owned()
            } else {
                format!("{count} comments")
            };
            comm_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, comm_text.clone())
            });
            if comm_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter().rect_filled(
                    comm_rect,
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 10,
                        se: 10,
                    },
                    colors.bar_bg_over,
                );
            }
            ui.painter().line_segment(
                [
                    Pos2::new(comm_rect.left(), comm_rect.top()),
                    Pos2::new(comm_rect.right(), comm_rect.top()),
                ],
                Stroke::new(1.0, colors.divider),
            );
            tg_app_core::ui_icons::paint_style_tinted(
                ui.painter(),
                Rect::from_center_size(
                    Pos2::new(comm_rect.left() + 18.0, comm_rect.center().y),
                    Vec2::splat(14.0),
                ),
                tg_ui::tg_style::st::menu_icon_chat_bubble,
                colors.active_text_fg,
            );
            ui.painter().text(
                Pos2::new(comm_rect.left() + 30.0, comm_rect.center().y),
                Align2::LEFT_CENTER,
                &comm_text,
                FontId::proportional(12.5),
                colors.active_text_fg,
            );
            ui.painter().text(
                Pos2::new(comm_rect.right() - 12.0, comm_rect.center().y),
                Align2::RIGHT_CENTER,
                "›",
                FontId::proportional(16.0),
                colors.active_text_fg,
            );
            if comm_resp.clicked() {
                events.push(MessagePaintEvent::OpenComments(msg.id));
            }
        }
    }

    // 6. Bottom info bar (views, edited, time, outgoing sent/read ticks).
    // `UnwrappedMedia::needInfoDisplay`: the time of an incoming large emoji message shows on
    // hover, a right-aligned one always (`LargeEmoji::alwaysShowOutTimestamp`).
    let unwrapped_sticker = matches!(msg.media, Some(HistoryMedia::Sticker(_)))
        && !layout.unwrapped_content_rect.is_empty();
    let always_out = large_emoji
        .as_ref()
        .is_some_and(crate::history::large_emoji::LargeEmoji::always_show_out_timestamp);
    // `Photo::needInfoDisplay`, `Gif::needInfoDisplay`, `GroupedMedia::needInfoDisplay`: the time
    // over a picture. A video in a bubble does not keep it for being the last message.
    let over_media = layout.bottom_info_display == tg_history::InfoDisplayType::Image
        && matches!(
            msg.media,
            Some(HistoryMedia::Photo(_) | HistoryMedia::Video(_) | HistoryMedia::Album(_))
        );
    let stays_for_last =
        !(over_media && layout.has_bubble && matches!(msg.media, Some(HistoryMedia::Video(_))));
    let info_hidden = (large_emoji.is_some() || unwrapped_sticker || over_media)
        && !(layout.has_right_layout && always_out)
        && !(last_and_self && stays_for_last)
        && !msg.is_sending
        && !msg.extra.send_failed
        && !ui.ctx().pointer_hover_pos().is_some_and(|pos| {
            Rect::from_min_size(
                origin,
                Vec2::new(
                    layout.current_size.width as f32,
                    layout.current_size.height as f32,
                ),
            )
            .contains(pos)
        });
    if !layout.bottom_info_rect.is_empty() && !info_hidden {
        let info_rect = hist_rect_to_egui(layout.bottom_info_rect, origin.x, origin.y);
        crate::history::bubble_info::paint_bottom_info(
            ui.painter(),
            msg,
            info_rect,
            layout.bottom_info_display,
            layout.has_out_layout,
            is_selected,
            colors,
        );
    }

    // 7. Inline bot keyboard directly beneath the bubble (`layout.keyboard_rect`).
    if let Some(ref markup) = msg.extra.reply_markup
        && markup.is_inline()
        && !layout.keyboard_rect.is_empty()
        && let Some(kb_ctx) = inline_kb
    {
        let kb_rect = hist_rect_to_egui(layout.keyboard_rect, origin.x, origin.y);
        let params = InlineKeyboardParams::for_message(
            to_bot_full(FullMsgId {
                peer: peer_id,
                msg: msg.id,
            }),
            kb_ctx.bot_id,
            kb_ctx.bot_verified,
            kb_rect.width(),
            ui.ctx().input(|i| i.time),
        );
        let mut kb_act = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(kb_rect), |ui| {
            kb_act = show_inline_keyboard(ui, markup, params, kb_ctx.state, kb_ctx.palette);
        });
        if let Some(act) = kb_act {
            events.push(MessagePaintEvent::InlineKeyboard(act));
        }
    }

    events
}

/// The bar of a reply or a web page in the colours of `accent` (`computeColorIndexValues`): its
/// own two or three, or as many shades of `bar` in an own message (`SimpleColorIndexValues`).
fn author_outlines(
    accent: tg_ui::peer_color::PeerAccent,
    known: bool,
    outgoing: bool,
    bar: Color32,
    colors: &HistoryColors,
) -> Outlines {
    let own = tg_ui::peer_color::color_set(accent, colors.is_night)
        .filter(|set| known && set[1].is_some());
    match own {
        Some(set) if !outgoing => set,
        Some([_, _, None]) => [Some(bar), Some(bar.gamma_multiply(0.5)), None],
        Some(_) => [
            Some(bar),
            Some(bar.gamma_multiply(0.3)),
            Some(bar.gamma_multiply(0.6)),
        ],
        None => [Some(bar), None, None],
    }
}

/// Colours of a reply header.
#[derive(Clone, Copy)]
struct ReplyLook {
    bar: Color32,
    /// The bar in the colours of the author, one to three.
    outlines: Outlines,
    background: Color32,
    name: Color32,
    text: Color32,
    spoiler: Color32,
}

/// The reply header (`Reply::paint`) in `reply_rect`; a click goes to the message.
fn paint_reply_block(
    ui: &mut Ui,
    assets: &mut MediaAssetCache,
    peer_id: PeerId,
    holder: &HistoryMessage,
    reply: &tg_app_core::history::backend::ReplyHeader,
    reply_rect: Rect,
    look: ReplyLook,
) -> Option<MessagePaintEvent> {
    let holder_id = holder.id;
    paint_quote_box(ui.painter(), reply_rect, look.background, look.outlines);

    // `Reply::paint`: the 32x32 media preview, then name and text `previewSkip` further
    // right.
    let mut text_x = reply_rect.left() + HISTORY_REPLY_PADDING.left as f32;
    if paint_reply_thumb(ui, assets, peer_id, holder_id, reply, reply_rect).is_some() {
        text_x += reply_preview_skip() as f32;
    }

    // history_view_reply.cpp: name in `msgNameStyle` (semibold 13px), one elided line of
    // `defaultTextStyle` (13px) in the bubble's text colour below it.
    let text_max_w = (reply_rect.right() - text_x - HISTORY_REPLY_PADDING.right as f32).max(40.0);
    let name_top = reply_rect.top() + HISTORY_REPLY_PADDING.top as f32;
    let (name_icon, text_icon) =
        crate::history::reply_preview::reply_icons(reply, holder.extra.reply_link);
    // An icon at the start of a line takes its room from the words.
    let icon = |icon: Option<&tg_ui::tg_style::structs::IconEmoji>, top: f32| {
        icon.map_or(0.0, |icon| {
            let at = Pos2::new(text_x, top);
            crate::history::look::paint_icon_emoji(ui.painter(), at, icon, look.name);
            crate::history::look::icon_emoji_width(icon)
        })
    };
    if reply.author_name.is_empty() {
        // `Reply::paint` without `_displaying`: the "Loading..." / "Deleted message" state in
        // `msgDateFont` and the reply bar colour, half a line below the top padding.
        let state_font = FontId::proportional(13.0);
        let state = elided_line(ui, &reply.preview_text, state_font, look.bar, text_max_w);
        let state_top = name_top + state.size().y / 2.0;
        ui.painter()
            .galley(Pos2::new(text_x, state_top), state, look.bar);
    } else {
        let name_skip = icon(name_icon, name_top);
        let name = elided_line(
            ui,
            &reply.author_name,
            FontId::new(13.0, tg_ui::fonts::family_semibold()),
            look.name,
            text_max_w - name_skip,
        );
        let name_h = name.size().y.max(18.0);
        ui.painter()
            .galley(Pos2::new(text_x + name_skip, name_top), name, look.name);
        let text_skip = icon(text_icon, name_top + name_h);
        // The media part of the text ("Photo") takes the name colour
        // (`replyTextPalette.linkFg`), the rest the bubble's text colour.
        let (snippet_text, colored_len, spoilers) = if let Some(ref quote) = reply.quote_text {
            (format!("“{quote}”"), 0, &[][..])
        } else {
            (
                reply.preview_text.clone(),
                reply.preview_colored_len,
                reply.preview_spoilers.as_slice(),
            )
        };
        let snippet = reply_text_line(
            ui,
            &snippet_text,
            colored_len,
            spoilers,
            tg_ui::fonts::italic_if(FontId::proportional(13.0), reply.preview_italic),
            look.name,
            look.text,
            text_max_w - text_skip,
        );
        let snippet_pos = Pos2::new(text_x + text_skip, name_top + name_h);
        ui.painter().galley(snippet_pos, snippet.galley, look.text);
        if !snippet.spoilers.is_empty() {
            // `replyTextPalette.spoilerFg`: the message's date colour, as in its text.
            let rects: Vec<Rect> = snippet
                .spoilers
                .iter()
                .map(|r| r.translate(snippet_pos.to_vec2()))
                .collect();
            tg_ui::effects::paint_text_spoiler(
                ui.ctx(),
                ui.painter(),
                &rects,
                snippet_pos,
                look.spoiler,
                1.0,
            );
        }
    }

    // `Reply::update`: nothing known, or nothing left, is no link.
    let link = holder.extra.reply_link;
    if reply.author_name.is_empty() || (link.is_none() && reply.reply_to_msg_id.0 == 0) {
        return None;
    }
    let reply_resp = ui.interact(
        reply_rect,
        Id::unique(("tg_reply_hdr", holder_id.0)),
        Sense::click(),
    );
    if reply_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    reply_resp.clicked().then(|| {
        link.map_or(
            MessagePaintEvent::JumpToMessage(reply.reply_to_msg_id),
            MessagePaintEvent::OpenReply,
        )
    })
}

/// The box of a quote, a reply or a web page (`Ui::Text::FillQuotePaint` with
/// `st::messageQuoteStyle`): the bar takes the left part of one rounded shape.
fn paint_quote_box(painter: &Painter, rect: Rect, background: Color32, outlines: Outlines) {
    let style = &tg_ui::tg_style::st::message_quote_style;
    let radius = CornerRadius::same(style.radius.raw().clamp(0, 255) as u8);
    let bar_right = rect.left() + style.outline.raw() as f32;
    let clip = painter.clip_rect();
    painter
        .with_clip_rect(clip.intersect(rect.with_min_x(bar_right)))
        .rect_filled(rect, radius, background);
    let bar = rect.with_max_x(bar_right);
    match outlines {
        [Some(color), None, _] => {
            painter
                .with_clip_rect(clip.intersect(bar))
                .rect_filled(rect, radius, color);
        }
        _ => paint_quote_bar(painter, bar, CornerRadius::same(2), outlines),
    }
}

/// `kDefaultOutline1Opacity` and `kDefaultBgOpacity` of a reply in the colour of its author.
const REPLY_BAR_OPACITY: f32 = 0.9;
const REPLY_BG_OPACITY: f32 = 0.12;

/// Lines of the forward header beside a round video or a sticker (`kMaxGifForwardedBarLines`).
const PLATE_FORWARD_LINES: usize = 4;

/// Reply, forward and "via @bot" of a message without a bubble: a plate beside its round video or
/// sticker (`Gif::draw` with `unwrapped`, `UnwrappedMedia::drawSurrounding`).
fn paint_side_plate(
    ui: &mut Ui,
    assets: &mut MediaAssetCache,
    peer_id: PeerId,
    msg: &HistoryMessage,
    layout: &MessageLayout,
    origin: Pos2,
    colors: &HistoryColors,
) -> Option<MessagePaintEvent> {
    let has_via = msg.forward.is_none() && msg.extra.via_bot.is_some();
    if msg.reply.is_none() && msg.forward.is_none() && !has_via {
        return None;
    }
    let pad = tg_history::consts::MSG_REPLY_PADDING;
    let content = if layout.unwrapped_content_rect.is_empty() {
        let media = layout.media_rect;
        let side = media.width.min(media.height);
        tg_history::Rect::new(media.x, media.y, side, side)
    } else {
        layout.unwrapped_content_rect
    };
    let content = hist_rect_to_egui(content, origin.x, origin.y);
    let row_right = origin.x + layout.current_size.width as f32;
    let room = if layout.has_right_layout {
        content.left() - origin.x
    } else {
        row_right - content.right()
    };
    let max_w = room - 2.0 * pad.left as f32 - MSG_PADDING.left as f32;
    if max_w < 60.0 {
        return None;
    }
    let inner_max = max_w - pad.horizontal() as f32;
    let font = FontId::new(13.0, tg_ui::fonts::family_semibold());
    let head = match (&msg.forward, &msg.extra.via_bot) {
        (Some(forward), _) => Some(crate::history::name_line::forwarded_header_text(
            msg, forward,
        )),
        (None, Some(bot)) => Some(tg_lang::tr::lng_inline_bot_via(&format!("@{bot}"))),
        (None, None) => None,
    };
    let head = head.map(|text| {
        let mut job =
            egui::text::LayoutJob::simple(text, font.clone(), colors.service_fg, inner_max);
        job.wrap.max_rows = PLATE_FORWARD_LINES;
        ui.painter().layout_job(job)
    });
    // `Reply::countSize`: the reply is as wide as its longer line needs.
    let reply_w = msg.reply.as_ref().map_or(0.0, |reply| {
        let name =
            ui.painter()
                .layout_no_wrap(reply.author_name.clone(), font.clone(), colors.service_fg);
        let text = ui.painter().layout_no_wrap(
            reply
                .quote_text
                .as_ref()
                .unwrap_or(&reply.preview_text)
                .replace('\n', " "),
            FontId::proportional(13.0),
            colors.service_fg,
        );
        let thumb = if reply.preview_thumb_rgb.is_some() {
            reply_preview_skip() as f32
        } else {
            0.0
        };
        name.size().x.max(text.size().x) + thumb + HISTORY_REPLY_PADDING.horizontal() as f32
    });
    let head_size = head.as_ref().map_or(Vec2::ZERO, |galley| galley.size());
    let width = (head_size.x.max(reply_w) + pad.horizontal() as f32).clamp(60.0, max_w);
    let reply_h = if msg.reply.is_some() { 40.0 } else { 0.0 };
    let between = if head.is_some() && msg.reply.is_some() {
        pad.top as f32
    } else {
        0.0
    };
    let height = pad.vertical() as f32 + head_size.y + between + reply_h;
    let left = if layout.has_right_layout {
        content.left() - pad.left as f32 - width
    } else {
        content.right() + pad.left as f32
    };
    let plate = Rect::from_min_size(Pos2::new(left, content.top()), Vec2::new(width, height));
    ui.painter()
        .rect_filled(plate, CornerRadius::same(6), colors.service_bg);
    let mut at = plate.min + Vec2::new(pad.left as f32, pad.top as f32);
    if let Some(galley) = head {
        let clicked = crate::history::name_line::via_rect_in_header(msg, &galley, at)
            .and_then(|rect| crate::history::name_line::via_clicked(ui, msg, rect));
        ui.painter().galley(at, galley, colors.service_fg);
        if let Some(target) = clicked {
            return Some(MessagePaintEvent::OpenLink(target));
        }
        at.y += head_size.y + between;
    }
    let reply = msg.reply.as_ref()?;
    let rect = Rect::from_min_size(
        at,
        Vec2::new(plate.right() - pad.right as f32 - at.x, reply_h),
    );
    let look = ReplyLook {
        bar: colors.service_fg,
        outlines: [Some(colors.service_fg), None, None],
        background: Color32::TRANSPARENT,
        name: colors.service_fg,
        text: colors.service_fg,
        spoiler: colors.service_fg,
    };
    paint_reply_block(ui, assets, peer_id, msg, reply, rect, look)
}

#[allow(clippy::too_many_arguments)]
fn paint_link_preview_card(
    ui: &mut Ui,
    peer_id: PeerId,
    msg: &HistoryMessage,
    lp: &LinkPreviewData,
    rect: Rect,
    outgoing: bool,
    sender_accent: Option<Color32>,
    colors: &HistoryColors,
    assets: &mut MediaAssetCache,
    runtime: Option<&mut HistoryMediaRuntime>,
) -> Option<MessagePaintEvent> {
    if !is_payment_card(lp) {
        // `view->contentColorIndex()`: the colour of who wrote it, the bar's colour in own ones.
        let accent = sender_accent.unwrap_or(colors.msg_out_reply_bar);
        return paint_web_page(ui, msg, lp, rect, outgoing, accent, colors, assets, runtime);
    }
    let msg_id = msg.id;
    let is_invoice = is_invoice_link_preview(lp);
    let paid_stars = parse_paid_media_stars(lp);
    let accent = if paid_stars.is_some() {
        Color32::from_rgb(0xE8, 0xA8, 0x24)
    } else if outgoing {
        colors.msg_out_reply_bar
    } else {
        colors.msg_in_reply_bar
    };
    let card_bg = if outgoing {
        colors.reaction_out_bg
    } else {
        colors.reaction_in_bg
    };

    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), card_bg);
    let bar_rect = Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height()));
    ui.painter()
        .rect_filled(bar_rect, CornerRadius::same(2), accent);

    let text_x = rect.left() + 10.0;
    let clip_w = (rect.width() - 18.0).max(40.0);
    let rows = link_preview_card_rows(lp);
    if let Some(top) = rows.site_name {
        ui.painter().text(
            Pos2::new(text_x, rect.top() + top as f32),
            Align2::LEFT_TOP,
            &lp.site_name,
            FontId::proportional(11.5),
            accent,
        );
    }

    if let Some(top) = rows.title.filter(|_| !lp.title.is_empty()) {
        let title_galley = ui.painter().layout_no_wrap(
            lp.title.clone(),
            FontId::proportional(12.5),
            colors.bold_fg,
        );
        let pos = Pos2::new(text_x, rect.top() + top as f32);
        ui.painter()
            .with_clip_rect(Rect::from_min_size(pos, Vec2::new(clip_w, 18.0)))
            .galley(pos, title_galley, colors.bold_fg);
    }

    if let Some(top) = rows.description.filter(|_| !lp.description.is_empty()) {
        let desc_galley = ui.painter().layout_no_wrap(
            lp.description.clone(),
            FontId::proportional(11.5),
            colors.sub_text_fg,
        );
        let pos = Pos2::new(text_x, rect.top() + top as f32);
        ui.painter()
            .with_clip_rect(Rect::from_min_size(pos, Vec2::new(clip_w, 16.0)))
            .galley(pos, desc_galley, colors.sub_text_fg);
    }

    if is_invoice {
        let btn_label = if lp.site_name == "Payment Receipt" {
            "View Receipt"
        } else {
            &tg_lang::tr::lng_payments_password_submit()
        };
        let btn_rect = Rect::from_min_max(
            Pos2::new(text_x, rect.bottom() - 26.0),
            Pos2::new(rect.right() - 8.0, rect.bottom() - 5.0),
        );
        let btn_resp = ui.interact(
            btn_rect,
            Id::unique(("tg_invoice_btn", msg_id.0)),
            Sense::click(),
        );
        btn_resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!("{btn_label}: {}", lp.title),
            )
        });
        let card_resp = ui.interact(
            rect,
            Id::unique(("tg_invoice_card", msg_id.0)),
            Sense::click(),
        );
        if btn_resp.hovered() || card_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter()
            .rect_filled(btn_rect, CornerRadius::same(6), colors.accent);
        ui.painter().text(
            btn_rect.center(),
            Align2::CENTER_CENTER,
            btn_label,
            FontId::proportional(12.0),
            Color32::WHITE,
        );
        if btn_resp.clicked() || card_resp.clicked() {
            let invoice_id = if !lp.url.trim().is_empty() {
                lp.url.clone()
            } else {
                format!("msg:{}:{}", peer_id.0, msg_id.0)
            };
            return Some(MessagePaintEvent::OpenInvoice { msg_id, invoice_id });
        }
        return None;
    }

    if let Some(stars_amount) = paid_stars {
        let btn_label = if lp.title.is_empty() {
            format!("Unlock for {stars_amount} Stars")
        } else {
            lp.title
                .replace(" ⭐", " Stars")
                .replace("⭐", &tg_lang::tr::lng_manage_peer_bot_balance_credits())
        };
        let btn_rect = Rect::from_min_max(
            Pos2::new(text_x, rect.bottom() - 26.0),
            Pos2::new(rect.right() - 8.0, rect.bottom() - 5.0),
        );
        let btn_resp = ui.interact(
            btn_rect,
            Id::unique(("tg_paid_media_btn", msg_id.0)),
            Sense::click(),
        );
        btn_resp
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, btn_label.clone()));
        let card_resp = ui.interact(
            rect,
            Id::unique(("tg_paid_media_card", msg_id.0)),
            Sense::click(),
        );
        if btn_resp.hovered() || card_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter()
            .rect_filled(btn_rect, CornerRadius::same(6), accent);
        let btn_galley = ui.painter().layout_no_wrap(
            btn_label.clone(),
            FontId::proportional(12.0),
            Color32::WHITE,
        );
        let total_w = 12.0 + 4.0 + btn_galley.size().x;
        let left_x = btn_rect.center().x - total_w * 0.5;
        tg_app_core::ui_icons::paint_star(
            ui.painter(),
            Pos2::new(left_x + 6.0, btn_rect.center().y),
            5.0,
            Color32::WHITE,
        );
        ui.painter().galley(
            Pos2::new(
                left_x + 16.0,
                btn_rect.center().y - btn_galley.size().y * 0.5,
            ),
            btn_galley,
            Color32::WHITE,
        );
        if btn_resp.clicked() || card_resp.clicked() {
            return Some(MessagePaintEvent::UnlockPaidMedia {
                msg_id,
                stars_amount,
                title: btn_label,
            });
        }
        return None;
    }

    None
}

/// The block of a web page (`WebPage::draw`): a click anywhere opens the page, which is what its
/// button does too (`_openl`; the server says whether it has an Instant View).
#[allow(clippy::too_many_arguments)]
fn paint_web_page(
    ui: &mut Ui,
    msg: &HistoryMessage,
    lp: &LinkPreviewData,
    rect: Rect,
    outgoing: bool,
    accent: Color32,
    colors: &HistoryColors,
    assets: &mut MediaAssetCache,
    runtime: Option<&mut HistoryMediaRuntime>,
) -> Option<MessagePaintEvent> {
    let msg_id = msg.id;
    let painter = ui.painter().clone();
    let outlines = author_outlines(
        crate::history::name_line::sender_accent(msg),
        true,
        outgoing,
        accent,
        colors,
    );
    paint_quote_box(
        &painter,
        rect,
        accent.gamma_multiply(REPLY_BG_OPACITY),
        outlines,
    );

    let block_colors = crate::history::link_preview::PreviewColors {
        accent,
        name: if outgoing {
            crate::history::look::named(colors, "msgOutServiceFg")
        } else {
            accent
        },
        text: colors.text_fg,
    };
    let block = crate::history::link_preview::layout(&painter, lp, rect.width(), block_colors);
    let mut enlarge = None;
    if let (Some(place), Some(photo)) = (block.photo, &lp.photo) {
        let place = place.translate(rect.min.to_vec2());
        crate::history::media::paint_preview_photo(
            ui,
            msg_id,
            photo,
            place,
            block.small_photo,
            lp.thumb_rgb.unwrap_or([0x7F, 0x9A, 0xB4]),
            assets,
            runtime,
        );
        // `WebPageData::suggestEnlargePhoto`.
        let has_text =
            !lp.site_name.is_empty() || !lp.title.is_empty() || !lp.description.is_empty();
        if !block.small_photo && photo.video_secs.is_none() && has_text {
            enlarge = enlarge_rect(place);
        }
        if let Some(at) = enlarge {
            paint_enlarge_icon(&painter, at, colors);
        }
    }
    crate::history::link_preview::paint_texts(&painter, block, rect, accent);

    if lp.url.is_empty() {
        return None;
    }
    let resp = ui.interact(
        rect,
        Id::unique(("tg_link_preview_card", msg_id.0)),
        Sense::click(),
    );
    resp.widget_info(|| {
        let name = lp.button.as_ref().unwrap_or(&lp.title);
        egui::WidgetInfo::labeled(egui::Role::Button, true, name)
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let open = if preview_hides_address(msg, lp) {
        MessagePaintEvent::OpenHiddenLink
    } else {
        MessagePaintEvent::OpenLink
    };
    // The magnifier opens the picture, everything around it the page (`WebPage::textState`,
    // `CursorState::Enlarge`).
    if let Some(at) = enlarge {
        let id = Id::unique(("tg_link_preview_enlarge", msg_id.0));
        let enlarge = ui.interact(at, id, Sense::click());
        enlarge.widget_info(|| {
            let name = tg_lang::tr::lng_in_dlg_photo();
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        if enlarge.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if enlarge.clicked() {
            return Some(MessagePaintEvent::Media(MediaInteraction::OpenMedia {
                msg_id,
                album_index: None,
            }));
        }
    }
    resp.clicked().then(|| open(lp.url.clone()))
}

/// Where the magnifier is in the large picture of a web page (`Photo::Enlarge::rect`); a small one
/// has none.
fn enlarge_rect(photo: Rect) -> Option<Rect> {
    use tg_ui::tg_style::st;
    let side = st::history_page_enlarge_size.raw() as f32;
    let skip = st::history_page_enlarge_skip.raw() as f32;
    let has_room = photo.width() >= side + 2.0 * skip && photo.height() >= side + 2.0 * skip;
    has_room.then(|| {
        Rect::from_min_size(
            Pos2::new(photo.right() - skip - side, photo.top() + skip),
            Vec2::splat(side),
        )
    })
}

/// The magnifier in the corner of the large picture of a web page (`Photo::Enlarge::paint`).
fn paint_enlarge_icon(painter: &Painter, rect: Rect, colors: &HistoryColors) {
    use tg_ui::tg_style::st;
    let radius = st::history_page_enlarge_radius.raw().clamp(0, 255) as u8;
    painter.rect_filled(rect, CornerRadius::same(radius), colors.date_img_bg);
    crate::history::look::paint_icon_in_center(
        painter,
        rect,
        st::history_page_enlarge,
        None,
        colors,
    );
}

enum ReactionRowAction {
    Toggle(String),
    /// The box to send Stars.
    Stars,
}

/// Private-chat reactors shown as userpics inside reaction buttons
/// (`Reactions::InlineList`, "always show userpics" for users).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionUserpics {
    /// The other side of the private chat (`peer`, display name).
    pub peer: (PeerId, String),
    /// The current account (`peer`, display name).
    pub me: (PeerId, String),
}

/// `st::reactionInlinePadding`.
const REACTION_PAD_LEFT: f32 = 5.0;
const REACTION_PAD_RIGHT: f32 = 7.0;
const REACTION_PAD_V: f32 = 2.0;
/// `st::reactionInlineSize`.
const REACTION_SIZE: f32 = 18.0;
/// What an emoji fills of `reactionInlineImage`: its picture has room around it.
const REACTION_EMOJI_SIZE: f32 = 16.0;
/// `st::reactionInlineSkip`.
const REACTION_SKIP: f32 = 3.0;
/// `st::reactionInlineBetween`.
const REACTION_BETWEEN: f32 = 4.0;
/// `st::reactionInlineUserpicsPadding` (left + right).
const REACTION_USERPICS_PAD: f32 = 2.0;

/// One line of `text` elided with "…" to `max_w` (`Ui::Text::String` `elisionLines = 1`).
fn elided_line(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.replace('\n', " "),
        egui::TextFormat::simple(font, color),
    );
    job.wrap.max_width = max_w.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

/// How many userpics `r`'s button shows instead of its count, if any
/// (`reaction_buttons::reaction_peers`).
fn reaction_userpic_count(
    msg: &HistoryMessage,
    r: &ReactionCounter,
    private: Option<&ReactionUserpics>,
) -> Option<usize> {
    crate::history::reaction_buttons::reaction_peers(r, &msg.extra.recent_reactors, private)
        .map(|list| list.len())
}

/// The private-chat stand-in for layout code that has no [`ReactionUserpics`]: only the count
/// of the userpics matters there.
fn layout_private_userpics(msg: &HistoryMessage) -> Option<ReactionUserpics> {
    matches!(
        msg.peer_id.kind(),
        tg_app_core::stand_in::types::PeerKind::User
    )
    .then(|| ReactionUserpics {
        peer: (msg.peer_id, String::new()),
        me: (msg.peer_id, String::new()),
    })
}

fn reaction_count_text(r: &ReactionCounter) -> String {
    crate::history::bubble_info::reaction_count_text(r)
}

/// Chip rects in one row from `rect`'s top-left, for layouts computed without chip widths.
fn single_row_chip_rects(
    ui: &Ui,
    msg: &HistoryMessage,
    rect: Rect,
    private: Option<&ReactionUserpics>,
) -> Vec<Rect> {
    let pill_h = REACTION_PAD_V * 2.0 + REACTION_SIZE;
    let mut x = rect.left();
    msg.reactions
        .iter()
        .map(|r| {
            let count_w = ui
                .painter()
                .layout_no_wrap(
                    reaction_count_text(r),
                    FontId::new(12.0, tg_ui::fonts::family_semibold()),
                    Color32::WHITE,
                )
                .size()
                .x;
            let w = reaction_button_width(reaction_userpic_count(msg, r, private), count_w);
            let chip = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w, pill_h));
            x += w + REACTION_BETWEEN;
            chip
        })
        .collect()
}

/// Width of `r`'s button when it shows reactor userpics instead of its count
/// (`InlineList::countOptimalSize`, `widthBaseUserpics + userpicsWidth`): in a private chat, or
/// when the session listed its recent reactors. `None`: the button shows its count.
#[must_use]
pub fn reaction_userpics_chip_width(msg: &HistoryMessage, r: &ReactionCounter) -> Option<i32> {
    let private = layout_private_userpics(msg);
    reaction_userpic_count(msg, r, private.as_ref())
        .map(|n| reaction_button_width(Some(n), 0.0).ceil() as i32)
}

fn reaction_button_width(userpics: Option<usize>, count_w: f32) -> f32 {
    match userpics {
        Some(n) => {
            REACTION_PAD_LEFT
                + REACTION_SIZE
                + REACTION_USERPICS_PAD
                + crate::history::reaction_buttons::userpics_width(n)
        }
        None => REACTION_PAD_LEFT + REACTION_SIZE + REACTION_SKIP + REACTION_PAD_RIGHT + count_w,
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_reactions_row(
    ui: &mut Ui,
    msg: &HistoryMessage,
    chips: &[Rect],
    outgoing: bool,
    in_bubble: bool,
    colors: &HistoryColors,
    userpics: Option<&ReactionUserpics>,
    assets: &mut MediaAssetCache,
) -> Option<ReactionRowAction> {
    let mut toggled = None;
    let ui_colors = colors.ui_colors();

    for (idx, (r, chip)) in msg.reactions.iter().zip(chips).enumerate() {
        let (x, y) = (chip.left(), chip.top());
        let paid = matches!(
            crate::history::reaction_buttons::reaction_image(&r.emoji),
            crate::history::reaction_buttons::ReactionImage::Paid
        );
        let (bg, fg) = crate::history::reaction_buttons::reaction_button_colors(
            colors, r.chosen, outgoing, paid, in_bubble,
        );
        let pill_rect = *chip;
        let pill_h = pill_rect.height();

        let resp = ui.interact(
            pill_rect,
            Id::unique(("tg_reaction", msg.id.0, idx)),
            Sense::click(),
        );
        resp.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Button,
                true,
                r.chosen,
                format!("{} {}", r.emoji, r.count),
            )
        });
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter()
            .rect_filled(pill_rect, CornerRadius::same((pill_h * 0.5) as u8), bg);
        let emoji_rect = Rect::from_min_size(
            Pos2::new(x + REACTION_PAD_LEFT, y + REACTION_PAD_V),
            Vec2::splat(REACTION_SIZE),
        );
        if !crate::history::reaction_buttons::paint_special_reaction_image(
            ui,
            &r.emoji,
            emoji_rect.min,
            fg,
        ) {
            let ctx = ui.ctx().clone();
            let _ = assets.emoji().paint_emoji_str(
                ui.painter(),
                &ctx,
                &r.emoji,
                Rect::from_center_size(emoji_rect.center(), Vec2::splat(REACTION_EMOJI_SIZE)),
                Color32::WHITE,
            );
        }
        if let Some(list) = crate::history::reaction_buttons::reaction_peers(
            r,
            &msg.extra.recent_reactors,
            userpics,
        ) {
            // `InlineList::paint`: the row at `inner.x + size + userpicsPadding.left`,
            // `geometry.y + userpicsPadding.top`.
            crate::history::reaction_buttons::paint_reaction_userpics(
                ui.painter(),
                Pos2::new(
                    emoji_rect.right() + REACTION_USERPICS_PAD * 0.5,
                    y + REACTION_USERPICS_PAD * 0.5,
                ),
                &list,
                bg,
                &ui_colors,
            );
        } else {
            let count_galley = ui.painter().layout_no_wrap(
                reaction_count_text(r),
                FontId::new(12.0, tg_ui::fonts::family_semibold()),
                fg,
            );
            ui.painter().galley(
                Pos2::new(
                    emoji_rect.right() + REACTION_SKIP,
                    pill_rect.center().y - count_galley.size().y * 0.5,
                ),
                count_galley,
                fg,
            );
        }

        if resp.clicked() {
            toggled = Some(ReactionRowAction::Toggle(r.emoji.clone()));
        } else if paid && resp.secondary_clicked() {
            // A long press on a touch screen counts as the other button.
            toggled = Some(ReactionRowAction::Stars);
        }
    }
    toggled
}

// Places a bubble-less round video's transcribe button like `Gif::paintTranscribe`: right of
/// the circle and its info pill, stacked above the right action; left of the circle for
/// outgoing messages.
fn place_round_transcribe_button(
    ui: &Ui,
    msg: &HistoryMessage,
    layout: &MessageLayout,
    origin: Pos2,
    colors: &HistoryColors,
) {
    use crate::history::inner::{
        HISTORY_FAST_SHARE_BOTTOM_F, HISTORY_FAST_SHARE_LEFT_F, HISTORY_FAST_SHARE_SIZE_F,
    };
    let size = HISTORY_FAST_SHARE_SIZE_F;
    let delta = 4.0; // st::msgDateImgDelta
    let media = hist_rect_to_egui(layout.media_rect, origin.x, origin.y);
    let rect = if layout.has_right_layout {
        Rect::from_min_size(
            Pos2::new(media.left() - size, media.bottom() - size - delta),
            Vec2::splat(size),
        )
    } else {
        let anchor = crate::history::inner::unwrapped_right_action_anchor(layout, origin);
        let action_h = crate::history::inner::unwrapped_right_action_height(ui, msg, colors);
        let top = anchor.bottom() - HISTORY_FAST_SHARE_BOTTOM_F - action_h;
        Rect::from_min_size(
            Pos2::new(
                anchor.right() + HISTORY_FAST_SHARE_LEFT_F,
                top - size - delta,
            ),
            Vec2::splat(size),
        )
    };
    crate::history::media::set_round_transcribe_rect(ui.ctx(), msg.id, rect);
}

/// Formats view and reply counts like `Lang::FormatCountToShort` (`9999`, `14.5K`, `1.6M`).
#[must_use]
pub fn format_compact_views(views: u32) -> String {
    tg_history::format_count_to_short(i64::from(views))
}

/// Computes the exact size of a message's reactions row for `MessageInput::reactions_size`
/// (`InlineList::countOptimalSize`; buttons with known reactors show userpics instead of
/// counts).
#[must_use]
pub fn measure_reactions_size(msg: &HistoryMessage) -> tg_history::Size {
    let reactions = &msg.reactions;
    if reactions.is_empty() {
        return tg_history::Size::ZERO;
    }
    let private = layout_private_userpics(msg);
    let mut w = 0.0f32;
    for (i, r) in reactions.iter().enumerate() {
        let digits = reaction_count_text(r).len() as f32;
        w += reaction_button_width(
            reaction_userpic_count(msg, r, private.as_ref()),
            digits * 7.0,
        );
        if i + 1 < reactions.len() {
            w += REACTION_BETWEEN;
        }
    }
    tg_history::Size::new(
        w.ceil() as i32,
        (REACTION_PAD_V * 2.0 + REACTION_SIZE) as i32,
    )
}
