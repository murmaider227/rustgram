//! Virtualized scrollable message list: visible-range layout, sticky userpics,
//! scroll anchoring, preload triggers, jump-to-message highlight, multi-select,
//! drag-select text, and right-click context menu.
//!
//! Port origin: `Telegram/SourceFiles/history/history_inner_widget.cpp` and
//! `Telegram/SourceFiles/history/view/history_view_list_widget.cpp`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use crate::history::delete_collapse::{CollapseScroll, Removal};
use crate::history::read_receipts::ContextMenuEngagementInfo;
use egui::{Color32, CornerRadius, FontId, Id, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, Vec2};
use tg_history::consts::{
    FontMetrics, HISTORY_PHOTO_LEFT, MSG_MARGIN, MSG_MAX_WIDTH, MSG_PADDING, MSG_PHOTO_SIZE,
    MSG_PHOTO_SKIP,
};
use tg_history::{
    AttachMetadata, BottomInfoInput, DocumentInput, DocumentKind, ElementChatMode,
    ElementHighlighter, FlatSelectionEndpoint, GifInput, GifKind, GroupedMediaInput, GroupedMode,
    HighlightTarget, HistoryList, HistoryListItem, ListSelectionEndpoint, LocalDateTime,
    MediaInput, MessageInput, MessageLayout, MessagePosition, PhotoInput, PollAnswerInput,
    PollInput, ReplyInput, ServiceInput, ServiceLayout, Size, StickerInput, StickerKind,
    WebPageInput, count_service_date_rect, date_badge_height, layout_message,
    layout_service_message, unread_bar_height, unread_bar_margin_top,
};
use tg_ui::stand_in::PopupMenuStyle;
use tg_ui::tg_style::st;
use tg_ui::userpic::EmptyUserpic;
use tg_ui::widgets::buttons::IconKind;
use tg_ui::widgets::menu::{MenuItem, PopupMenuState};

use crate::bots::inline_keyboard::{InlineKeyboardActivation, InlineKeyboardState};
use crate::history::album::{self, AlbumView, Albums};
use crate::history::backend::{
    HistoryBackend, HistoryMedia, HistoryMessage, HistoryPeerInfo, HistorySlice, Loadable,
    MessageSummaryEntry, ReplyLink, ServiceAction, ServiceLinkTarget, TranscribeLimitsView,
    to_hist_full, to_hist_peer,
};
use crate::history::bubble::{
    InlineKeyboardRenderCtx, MessagePaintEvent, ReactionUserpics, ServiceCardAction,
    format_compact_views, hist_rect_to_egui, link_preview_card_height, measure_reactions_size,
    paint_date_separator, paint_message_element_full, paint_service_message_interactive,
    paint_unread_bar, parse_paid_media_stars,
};
use crate::history::copy_restriction;
use crate::history::copy_selection::{self, SelectionCopy, UponSelected};
use crate::history::corner_strip;
use crate::history::inline_media::CoverTag;
use crate::history::inline_media::HistoryMediaRuntime;
use crate::history::media::{
    MediaAssetCache, MediaInteraction, VoicePlaybackState, format_duration, format_file_size,
};
use crate::history::message_text_state::{
    MessageTextState, measure_message_text, time_needs_own_line,
};
use crate::history::paint_cache::MessagePaintCache;
use crate::history::reaction_buttons::PAID_REACTION_KEY;
use crate::history::read_gate::{BackendReadGate, Gated};
use crate::history::sections_model::{CopiedRichText, ReplyQuote, slice_text_with_entities};
use crate::history::text_bridge::{
    entities_to_rich_text, estimate_text_metrics, message_text_style,
};
use crate::history::theme::HistoryColors;
use crate::history::timestamps::TimestampLinks;
use tg_app_core::core_types::dto::inline_media::VoiceLoadState;
use tg_app_core::history::places::PageAt;
use tg_app_core::info::later::{Later, Progress};
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_app_core::stand_in::types::{FullMsgId, MsgId, PeerId, PeerKind};

/// Cached computed layout for a single history item at a specific viewport width.
#[derive(Debug, Clone)]
pub enum CachedItemLayout {
    /// Regular chat message layout (`tg-history::MessageLayout`).
    Message(Box<MessageLayout>),
    /// Service message layout (`tg-history::ServiceLayout`).
    Service(Box<ServiceLayout>),
}

/// One entry of the per-message layout cache: the geometry and what painting keeps with it
/// (the prepared text). Dropping the entry (an edit, a new width) drops both.
#[derive(Debug)]
struct CachedItem {
    layout: CachedItemLayout,
    /// Room under the bubble for the card of an offer (`inner_place.rs`).
    footer: i32,
    paint: MessagePaintCache,
}

impl CachedItem {
    fn new(layout: CachedItemLayout, footer: i32) -> Self {
        Self {
            layout,
            footer,
            paint: MessagePaintCache::default(),
        }
    }
}

/// Loaded messages whose registered media is still arriving, as found by the last scan of the
/// list. The list is scanned again when it or a media descriptor may have changed and at least
/// once per poll interval, instead of twice on every frame.
#[derive(Debug, Default)]
struct MediaWatch {
    /// Photos whose descriptor says `Loading` or `Pending`.
    loading: Vec<MsgId>,
    /// One of `loading` is still being read from the disk cache (`Pending`): polled on every
    /// frame until the read lands.
    cache_reads: bool,
    /// Round videos registered before their video arrived.
    pending_rounds: Vec<MsgId>,
    /// A descriptor or a message changed since the scan.
    dirty: bool,
    /// `(len, first id, last id)` of the list at the scan, `None` before the first scan.
    scanned_list: Option<(usize, Option<MsgId>, Option<MsgId>)>,
    scanned_ms: i64,
}

/// How long one frame may spend asking for the media of messages away from the viewport
/// (`HistoryInnerWidget::request_backlog_media`); at least one message is asked per frame.
const MEDIA_BACKLOG_BUDGET: Duration = Duration::from_millis(2);
/// Most messages away from the viewport asked for on one frame.
const MEDIA_BACKLOG_MAX_PER_FRAME: usize = 16;

/// How many messages keep their prepared text (`MessagePaintCache`) after they were painted.
/// A galley holds every glyph of the text, so keeping one for each message ever scrolled
/// through would grow without bound; a message that left this window is prepared again when
/// it is painted next, which costs what one frame cost before.
const PAINT_CACHES_KEPT: usize = 128;

/// [`HistoryInnerWidget::index_of`] for a list that is borrowed apart from the widget.
fn index_among(messages: &[HistoryMessage], id: MsgId) -> Option<usize> {
    if id.is_regular() {
        let guess = messages.partition_point(|m| m.id.is_regular() && m.id < id);
        if messages.get(guess).is_some_and(|m| m.id == id) {
            return Some(guess);
        }
    }
    messages.iter().position(|m| m.id == id)
}

/// Whether the audio playlists read this message's media when a slice is applied
/// (`HistoryMediaRuntime::sync_peer_audio_tracks`): its descriptor has to be there by then.
fn media_feeds_audio_playlist(msg: &HistoryMessage) -> bool {
    matches!(
        file_media(msg),
        Some(HistoryMedia::Voice(_) | HistoryMedia::RoundVideo(_) | HistoryMedia::Document(_))
    )
}

/// The media of `msg`, or what stands above the question of its poll.
pub(super) fn file_media(msg: &HistoryMessage) -> Option<&HistoryMedia> {
    match msg.media.as_ref()? {
        HistoryMedia::Poll(poll) if poll.media.is_some() => poll.media.as_deref(),
        media => Some(media),
    }
}

/// Events bubbled up from [`HistoryInnerWidget`] to [`crate::history::HistoryWidget`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InnerEvent {
    /// «Set as Quick» in the menu of a reaction.
    SetQuickReaction(String),
    /// Start replying to `msg_id`.
    Reply(MsgId),
    /// Open Draw-to-Reply photo editor on `msg_id` (`history_view_draw_to_reply.cpp`).
    DrawToReply(MsgId),
    /// Start editing `msg_id`.
    Edit(MsgId),
    /// Forward one or more messages.
    Forward(Vec<MsgId>),
    /// Pin or unpin `msg_id`.
    TogglePin {
        /// Target message id.
        msg_id: MsgId,
        /// `true` to unpin, `false` to pin.
        unpin: bool,
    },
    /// Delete one or more messages.
    Delete(Vec<MsgId>),
    /// The cross of the upload of this number was clicked: ask, then stop it.
    StopUpload(u64),
    /// Open `ModerateMessagesBox` for one or more incoming group/channel messages.
    Moderate(Vec<MsgId>),
    /// Toggle emoji reaction on `msg_id`.
    ToggleReaction {
        /// Target message id.
        msg_id: MsgId,
        /// Emoji string.
        emoji: String,
    },
    /// Submit poll vote.
    VotePoll {
        /// Poll message id.
        msg_id: MsgId,
        /// Selected option index.
        option_index: usize,
    },
    /// User copied text or link (for toast feedback).
    Copied(String),
    /// User clicked a link / mention.
    OpenLink(String),
    /// User clicked a hashtag, cashtag, bot command or name mention in a message's text
    /// (the element click handlers of `core/click_handler_types.cpp`).
    EntityLink {
        /// Message whose text holds the entity (`ClickHandlerContext::itemId`).
        msg_id: MsgId,
        /// The clicked entity.
        link: tg_ui::entity_link::EntityLink,
    },
    /// User clicked a hidden `messageEntityTextUrl` link requiring scheme check and confirmation.
    OpenHiddenLink(String),
    /// User clicked a sticker that belongs to a set: show the pack (`StickerSetBox`).
    OpenStickerSet(crate::history::backend::StickerSetId),
    /// User clicked a photo/video/sticker media item.
    OpenMedia {
        /// Target message id.
        msg_id: MsgId,
        /// Optional album tile index.
        album_index: Option<usize>,
    },
    /// Show the profile of this person.
    OpenPeer(PeerId),
    /// Click on a file: download and open it (`DocumentOpenClickHandler`).
    OpenFile {
        /// Target message id.
        msg_id: MsgId,
        /// Name of the file.
        file_name: String,
    },
    /// User triggered Save As on a document or media item.
    SaveAs {
        /// Target message id.
        msg_id: MsgId,
        /// File name suggestion.
        file_name: String,
    },
    /// User chose "Save GIF" on an inline GIF animation message (subject to Saved GIFs limit).
    SaveGif(MsgId),
    /// Reply to `msg_id` quoting a drag-selected text passage with entities.
    ReplyWithQuote {
        /// Target message id.
        msg_id: MsgId,
        /// Selected quote excerpt.
        quote: ReplyQuote,
    },
    /// Translate or restore original text for `msg_id`.
    Translate {
        /// Target message id.
        msg_id: MsgId,
        /// True to clear translation and show original text.
        clear: bool,
    },
    /// Open `TranslateBox` modal for `msg_id` (`boxes/translate_box.cpp`).
    OpenTranslateModal(MsgId),
    /// Open `AddPollOptionBox` for an open-answers poll (`messages.addPollAnswer`).
    OpenAddPollOption(MsgId),
    /// Covered media for adults was clicked.
    AskSensitive(MsgId),
    /// Open `ViewOnceMediaModal` for a self-destructing / view-once media bubble.
    OpenViewOnceMedia {
        /// Target message id.
        msg_id: MsgId,
        /// Media kind.
        kind: tg_app_info::boxes::self_destruct::ViewOnceMediaKind,
    },
    /// Report one or more messages.
    Report(Vec<MsgId>),
    /// Block a sender from the official `@Replies` chat (`contacts.blockFromReplies`).
    BlockFromReplies {
        /// Reply message id in the Replies chat.
        msg_id: MsgId,
        /// Display name of the offending sender shown in the confirmation modal.
        sender_name: String,
    },
    /// Open the full emoji + `tg-lottie` reactions picker for `msg_id`.
    OpenReactionsPicker {
        /// Target message id.
        msg_id: MsgId,
        /// Anchor screen position.
        pos: Pos2,
    },
    /// Open the Who-Reacted peer list for `msg_id` (`messages.getMessageReactionsList`).
    OpenWhoReacted(MsgId),
    /// The box to send Stars to `msg_id`.
    OpenPaidReactions(MsgId),
    /// Report a reaction on `msg_id` (`messages.reportReaction`).
    ReportMessageReaction(MsgId),
    /// Remove all reactions of the person who reacted to `msg_id` from this chat
    /// (`messages.deleteParticipantReactions`).
    RemoveParticipantReactions {
        /// Context message ID.
        msg_id: MsgId,
    },
    /// Open the "Seen by" group read-receipts modal (`messages.getMessageReadParticipants`).
    OpenSeenBy {
        /// Target message id.
        msg_id: MsgId,
        /// Loaded group read-receipt participants.
        readers: Vec<tg_app_core::core_types::dto::engagement::MessageReadParticipant>,
    },
    /// Clicked the 1:1 DM `"Read at HH:MM"` / `"read · show when"` context-menu row.
    OpenReadDateStatus(tg_app_core::core_types::dto::engagement::OutboxReadDateStatus),
    /// Export and copy a message/post link via `channels.exportMessageLink` (with local fallback).
    CopyMessageLink(MsgId),
    /// Clicked `"Sent by {user}"` (`channels.getMessageAuthor`) on a channel post.
    OpenMessageAuthor(tg_app_core::core_types::dto::engagement::MessageAuthorInfo),
    /// Open the Poll Voters list for a non-anonymous poll (`messages.getPollVotes`).
    OpenPollVoters(MsgId),
    /// Retract the current user's vote on a poll (`messages.sendVote` with empty options).
    RetractPollVote(MsgId),
    /// Stop/close an open poll (`messages.editMessage` with `Poll::closed = true`).
    StopPoll(MsgId),
    /// Open the discussion/comments thread for channel post `msg_id`.
    OpenComments(MsgId),
    /// A copy was refused: the chat or a selected message restricts saving content
    /// (`HistoryInner::showCopyRestriction`). The toast text.
    CopyRestricted(String),
    /// Copied text with preserved `tg-text` entities.
    CopiedRich {
        /// Toast summary; empty for no toast (tdesktop shows none for text copies).
        summary: String,
        /// Preserved rich text payload.
        rich: CopiedRichText,
    },
    /// User clicked an inline keyboard button beneath a message bubble.
    InlineKeyboard(InlineKeyboardActivation),
    /// User clicked an HTML5 game card to launch the game (`history_view_game.cpp`).
    PlayGame(MsgId),
    /// User toggled a checklist task (`history_view_todo_list.cpp`).
    ToggleTodoItem {
        /// Checklist message id.
        msg_id: MsgId,
        /// Task id inside the checklist.
        item_id: i32,
    },
    /// User clicked "+ Add task" on a checklist bubble.
    AddTodoTasks(MsgId),
    /// User clicked "Edit" on an outgoing checklist bubble.
    EditTodoList(MsgId),
    /// User clicked "Edit" on a fact-check bubble footer (`ui/boxes/edit_factcheck_box.cpp`).
    EditFactCheck(MsgId),
    /// User clicked the `"→A"` voice/round-video transcribe button.
    ToggleTranscribe {
        /// Target message id.
        msg_id: MsgId,
        /// Duration in seconds.
        duration_secs: u32,
        /// True if round video note.
        is_round_video: bool,
    },
    /// User rated a completed transcription (`messages.rateTranscribedAudio`).
    RateTranscribe {
        /// Target message id.
        msg_id: MsgId,
        /// True for thumbs-up, false for thumbs-down.
        good: bool,
    },
    /// User clicked a sandboxed HTML widget card (`history_view_html_widget.cpp`).
    OpenWidget(MsgId),
    /// User clicked an Invoice / Payment Receipt card inside a message bubble.
    OpenInvoice {
        /// Target message id.
        msg_id: MsgId,
        /// Invoice identifier (`tg://invoice?slug=...`, `msg:<peer>:<msg>`, or `receipt:<peer>:<msg>`).
        invoice_id: String,
    },
    /// User clicked a Paid Media unlock card or locked preview inside a message bubble.
    UnlockPaidMedia {
        /// Target message id.
        msg_id: MsgId,
        /// Stars amount required to unlock.
        stars_amount: i64,
        /// Display title for the confirmation box.
        title: String,
    },
    /// User clicked an interactive Story share / mention card (`history_view_story_mention.cpp`).
    OpenStory {
        /// Story owner peer ID.
        peer_id: PeerId,
        /// Story identifier.
        story_id: i32,
    },
    /// User clicked an interactive Giveaway / GiveawayResults card (`history_view_giveaway.cpp`).
    OpenGiveawayInfo {
        /// Chat peer ID.
        peer_id: PeerId,
        /// Giveaway message ID.
        msg_id: MsgId,
        /// Optional host channel ID.
        channel_id: Option<PeerId>,
        /// Optional original giveaway launch message ID.
        launch_msg_id: Option<MsgId>,
    },
    /// User clicked an interactive Live Video Stream card (`media_view_video_stream.cpp`).
    OpenVideoStream {
        /// Message ID.
        msg_id: MsgId,
        /// Group call ID.
        call_id: i64,
        /// Group call access hash.
        access_hash: u64,
        /// Whether RTMP/HLS broadcast.
        rtmp_stream: bool,
        /// Display title.
        title: String,
    },
    /// User tapped an interactive single-emoji message (`history_view_emoji_interactions.cpp`).
    TapInteractiveEmoji {
        /// Target message id.
        msg_id: MsgId,
        /// Emoticon string.
        emoticon: String,
        /// Bubble center anchor in screen coordinates.
        anchor: Pos2,
        /// True if outgoing layout.
        outgoing: bool,
    },
    /// User clicked Allow or Decline on a 1:1 no-forwards sharing request card.
    RespondNoForwardsRequest {
        /// Service message id of the request.
        msg_id: MsgId,
        /// `true` to accept enabling sharing (`enabled = false`), `false` to decline (`enabled = true`).
        accept: bool,
    },
    /// Context menu "Add Sticker to Favorites" (`messages.faveSticker` with file-ref refresh).
    FaveSticker(MsgId),
    /// Context menu "Save for Notifications" (`account.saveRingtone` with file-ref refresh).
    SaveRingtone(MsgId),
    /// User toggled AI message summary (`messages.summarizeText`).
    ToggleSummary(MsgId),
    /// User clicked the AI info icon on an expanded summary header.
    AboutAiSummary(MsgId),
    /// Recipient clicked the CTA on a Birthday Suggestion service card (`account.updateBirthday`).
    ApplySuggestedBirthday {
        /// Service message id.
        msg_id: MsgId,
        /// Suggested day of month (`1..=31`).
        day: u8,
        /// Suggested month (`1..=12`).
        month: u8,
        /// Optional suggested birth year.
        year: Option<u16>,
    },
    /// Recipient clicked `"Set Photo"` on a Userpic Suggestion service card (`photos.updateProfilePhoto`).
    ApplySuggestedUserpic {
        /// Service message id.
        msg_id: MsgId,
        /// Suggested photo id.
        photo_id: i64,
        /// Suggested photo access hash.
        access_hash: i64,
        /// Suggested photo file reference.
        file_reference: Vec<u8>,
        /// True if animated video avatar.
        is_video: bool,
    },
    /// "Send Now" of a scheduled message.
    SendScheduledNow(Vec<MsgId>),
    /// "Reschedule" of a scheduled message.
    Reschedule(Vec<MsgId>),
    /// The header of a scheduled answer: the message it answers is in the chat itself.
    ShowInChat(MsgId),
    /// A button of the offer under a suggested post (`history_view_suggest_decision.cpp`).
    Offer(crate::history::monoforum::SuggestCardAction),
    /// Sender clicked `"View Photo"` on an outgoing Userpic Suggestion service card.
    ViewSuggestedUserpic(MsgId),
}

/// The page [`HistoryInnerWidget::load_peer`] waits for.
#[derive(Debug, Clone, Copy)]
struct PendingOpen {
    around_id: MsgId,
    peer_kind: PeerKind,
    /// The chat was switched to (scroll to the anchor, not keep the position).
    switching: bool,
}

/// Virtualized chat history list widget (`HistoryInner` / `HistoryView::ListWidget`).
#[derive(Debug)]
pub struct HistoryInnerWidget {
    /// Currently loaded peer id.
    peer_id: PeerId,
    /// The place this list belongs to; `None` in the main chat view (`inner_place.rs`).
    owner: Option<place::Owner>,
    /// Offers of suggested posts, shown under their messages.
    offers: HashMap<MsgId, tg_app_core::core_types::dto::monoforum::SuggestedPostData>,
    /// The person runs the channel the offers are for.
    offers_to_us: bool,
    /// Ordered loaded messages synchronized 1:1 with `list.items()`.
    messages: Vec<HistoryMessage>,
    /// The albums among `messages`.
    albums: Albums,
    /// Pure-logic history list model (`tg-history::HistoryList`).
    list: HistoryList,
    /// Jump-to-message highlight animator (`tg-history::ElementHighlighter`).
    highlighter: ElementHighlighter,
    /// Per-message layout cache keyed by `MsgId` for the current `layout_width`.
    layout_cache: HashMap<MsgId, CachedItem>,
    /// Viewport width (integer logical pixels) for which `layout_cache` is valid.
    layout_width: i32,
    /// The time format for which `layout_cache` is valid.
    layout_time_format: u64,
    /// Chat layout mode (`Default` vs `Wide`) for which `layout_cache` is valid.
    layout_wide: bool,
    /// Current vertical scroll offset in logical pixels.
    scroll_offset_y: f32,
    /// How far the rows are lifted by a pull past the bottom ([`Self::set_bottom_stretch`]).
    bottom_stretch: f32,
    /// The upload whose cross was clicked.
    upload_to_stop: Option<u64>,
    /// Messages on screen whose files were looked at when they came there.
    files_looked_at: HashSet<MsgId>,
    /// New messages at the bottom that push the others up (`_itemRevealAnimations`).
    revealed: item_reveal::RevealedItems,
    /// Pending explicit scroll target (`Some(y)` overrides `ScrollArea` on next frame).
    pending_scroll_y: Option<f32>,
    /// A left-button text drag began in a message and the button is still held
    /// (`MouseAction::Selecting`): see `inner_drag_select.rs`.
    text_drag_active: bool,
    /// The message whose text is pressed while others are selected: the release selects it.
    selection_press: Option<MsgId>,
    /// When the drag auto-scroll last ticked (`Ui::DraggingScrollManager`'s timer), while the
    /// pointer is held past the list's top or bottom.
    drag_scroll_clock: Option<f64>,
    /// True if next paint should jump to the very bottom.
    pending_scroll_to_bottom: bool,
    /// The first page of the chat is still loading (`HistoryWidget::_firstLoadRequest`): the
    /// list stays empty and the anchor waits for the page.
    pending_open: Option<PendingOpen>,
    /// The page being loaded is for a jump to this message.
    jump_when_loaded: Option<MsgId>,
    /// A jump to a message that is not loaded: what is shown stays where it is until its page is
    /// here (`HistoryWidget::_delayedShowAtMsgId`).
    pending_jump: Option<(MsgId, PeerKind)>,
    /// The messages whose reply was clicked, the last one at the end: the button at the bottom goes
    /// back to it first (`CornerButtons::_replyReturns`).
    reply_returns: Vec<MsgId>,
    /// The message of the last jump is not there any more; the chat says so.
    jump_missed: bool,
    /// Pending message id to center and highlight once laid out.
    pending_jump_msg: Option<MsgId>,
    /// `ShowAtUnreadMsgId`: the next paint scrolls the "Unread messages" bar to the top of the
    /// view (`HistoryWidget::unreadBarTop`) instead of pinning to the bottom.
    pending_scroll_to_unread_bar: bool,
    /// The view was up in a long history: the oldest pages go once it is back at the bottom.
    unload_due: bool,
    /// Width of the list in the last frame.
    last_viewport_w: i32,
    /// Last measured viewport height.
    last_viewport_h: f32,
    scroll_date: scroll_date::ScrollDate,
    /// Nobody else has the keyboard: Ctrl+C and Escape are for what is selected here.
    pub(crate) has_keys: bool,
    /// Whether the user is scrolled away from the bottom (controls FAB visibility).
    scrolled_up: bool,
    /// What the scroll bar of the last frame was drawn from.
    last_scroll_metrics: ScrollMetrics,
    /// Unread counter reported by backend slice.
    unread_count: u32,
    /// Cached textures & Lottie compositions.
    assets: MediaAssetCache,
    /// Inline media playback runtime (`tg-video`, `tg-lottie` per-size cache, `tg-audio` + player bar, spoilers, blur-up).
    media_runtime: HistoryMediaRuntime,
    /// Voice playback progress state.
    voice_state: VoicePlaybackState,
    /// Active right-click context menu state.
    context_menu: PopupMenuState,
    /// Message id that the context menu was opened for.
    context_menu_msg: Option<MsgId>,
    /// The picture or file of an album the menu was opened on (`PointState::GroupPart`).
    context_menu_part: Option<MsgId>,
    /// Screen position where the context menu was opened.
    context_menu_pos: Pos2,
    /// Cached WP-53/WP-61 read-receipt and channel-author metadata for the open context menu.
    context_menu_engagement: Option<ContextMenuEngagementInfo>,
    /// The answer about who read the message of the menu.
    context_menu_waits: Option<Later<ContextMenuEngagementInfo>>,
    /// Frame on which the context menu opened (its own right-click must not close it).
    context_menu_opened_frame: u64,
    /// Anchor message id for Shift+click range selection.
    selection_anchor: Option<MsgId>,
    /// Count of items laid out during the most recent frame (exposed for performance tests).
    last_frame_laid_out_count: usize,
    /// Count of items painted during the most recent frame (exposed for performance tests).
    last_frame_painted_count: usize,
    /// Shared per-chat inline keyboard loading/pressed state.
    inline_kb_state: InlineKeyboardState,
    /// Message ids whose fact-check footer note is currently expanded.
    expanded_factchecks: HashSet<MsgId>,
    /// Screen-space bubble rects recorded during the most recent paint pass (for layout tests).
    last_painted_bubble_rects: HashMap<MsgId, Rect>,
    /// The userpics of the last frame, each with a message it stands beside.
    painted_userpics: Vec<(MsgId, Rect)>,
    /// Where the reaction strip above the menu was clicked, until the flight starts there.
    reaction_picked_at: Option<Pos2>,
    /// The button a reaction flies to: its message and key, and where it was painted.
    reaction_target: Option<(MsgId, String, Option<Rect>)>,
    /// The message flying from the field this frame (`send_flight`).
    send_flight_row: Option<crate::history::send_flight::SendFlightRow>,
    /// Per-chat viewport read-metrics visibility tracker (`HistoryView::ReadMetricsTracker`).
    read_metrics: Option<tg_app_core::core_types::read_metrics::ReadMetricsTracker>,
    /// Messages painted this frame (filled while painting the visible window).
    painted_msg_ids: Vec<MsgId>,
    /// The painted set last sent to `mark_visible_reactions_read`, so the backend is only asked
    /// again when the visible messages change.
    reactions_read_for: Vec<MsgId>,
    /// The shown posts with a counter of views (`HistoryItem::hasViews`).
    posts_shown: Vec<MsgId>,
    /// Those that were counted last, and in which chat.
    posts_counted: (Option<PeerId>, Vec<MsgId>),
    /// Highest server message id already confirmed/sent as inbox-read for the active peer.
    last_inbox_read_sent: MsgId,
    /// Highest unread incoming message id shown this frame (`readTill`), the only id that may
    /// advance the inbox read watermark.
    read_till_shown: Option<MsgId>,
    /// Set by the window: the user can see the chat (`MainWindow::markingAsRead`).
    marking_as_read: bool,
    /// Set by the live host: one of its overlays (stories, Business, Payments, wallet) covers
    /// the chat.
    host_overlay_open: bool,
    /// View-layer interactive emoji burst animation overlays (`HistoryView::EmojiInteractions`).
    emoji_interactions: crate::history::emoji_interactions::HistoryViewEmojiInteractions,
    /// Last painted bubble center & outgoing flag per visible message (for incoming emoji bursts).
    last_bubble_anchors: HashMap<MsgId, (Pos2, bool)>,
    /// Last frame timestamp in ms (used by programmatic highlight triggers).
    last_now_ms: i64,
    /// Last time downloading inline photos were re-polled (`refresh_loading_media`).
    last_media_poll_ms: i64,
    /// Last observed AI summary fingerprint `(shown, loading, text_len)` per message for cache invalidation.
    summary_fingerprints: HashMap<MsgId, (bool, bool, usize)>,
    /// Configured double-click quick action (`CoreSettings::chat_quick_action`).
    chat_quick_action: tg_core::settings::DoubleClickQuickAction,
    /// Messages of only 1-3 emoji drawn large without a bubble (`CoreSettings::large_emoji`).
    large_emoji: bool,
    /// The animations of single emoji the layouts know (`animated_emoji_version`).
    animated_emoji: u64,
    /// Whether hover corner Quick Reply pill is enabled (`CoreSettings::corner_reply`).
    corner_reply: bool,
    /// Whether hover corner Quick React pill is enabled (`CoreSettings::corner_reaction`).
    corner_reaction: bool,
    /// Settings > "Show Translate button".
    translate_button: bool,
    /// Quick reaction emoji used by double-click React and corner React pill.
    quick_reaction_emoji: String,
    /// Reduced-motion flag (`PowerSavingFlags::ANIMATIONS`).
    reduced_motion: bool,
    /// Hover fade animation tracker for bubble corner quick actions.
    bubble_hover_quick_actions: crate::history::quick_action::BubbleHoverQuickActions,
    /// The corner buttons on the screen: their message, their places and the frame that drew them.
    corner_buttons: Option<(MsgId, Vec<Rect>, u64)>,
    /// The quick reaction of the bubble under the pointer.
    corner_strip: corner_strip::CornerStrip,
    /// Messages of the opened slice whose inline media has not been asked for yet: `load_peer`
    /// asks for the ones near the viewport on the first frame, the rest follow frame by frame.
    media_backlog: HashSet<MsgId>,
    /// Messages whose media is still arriving (polled by `refresh_loading_media`).
    media_watch: MediaWatch,
    /// Version gate for the backend reads repeated on every frame.
    read_gate: BackendReadGate,
    /// Reactors of a private chat (the peer and the own name), kept while the gate allows.
    reaction_userpics: Option<Gated<ReactionUserpics>>,
    /// Messages holding prepared text, oldest first (`trim_paint_caches`).
    paint_cache_order: VecDeque<MsgId>,
    /// The painted messages `paint_cache_order` was last updated for.
    paint_cache_painted: Vec<MsgId>,
    /// Revealed spoilers and expanded quotes of the open chat's messages (TGB-3009).
    text_states: HashMap<MsgId, MessageTextState>,
    /// Holes of deleted messages closing (TGB-3011, `ThanosEffectController` collapse).
    delete_collapse: crate::history::delete_collapse::CollapseAnimator,
}

/// The text state of a message nobody clicked.
static UNTOUCHED_TEXT: MessageTextState = MessageTextState {
    spoilers_revealed_at: None,
    expanded_quotes: Vec::new(),
};

impl Default for HistoryInnerWidget {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryInnerWidget {
    /// Creates an empty virtualized history list.
    #[must_use]
    pub fn new() -> Self {
        Self {
            peer_id: PeerId::ZERO,
            owner: None,
            offers: HashMap::new(),
            offers_to_us: false,
            messages: Vec::new(),
            albums: Albums::default(),
            list: HistoryList::new(),
            highlighter: ElementHighlighter::new(),
            layout_cache: HashMap::new(),
            layout_time_format: tg_history::time_format::generation(),
            layout_width: 0,
            layout_wide: false,
            scroll_offset_y: 0.0,
            bottom_stretch: 0.0,
            upload_to_stop: None,
            files_looked_at: HashSet::new(),
            revealed: item_reveal::RevealedItems::default(),
            pending_scroll_y: None,
            text_drag_active: false,
            selection_press: None,
            drag_scroll_clock: None,
            pending_scroll_to_bottom: true,
            pending_open: None,
            jump_when_loaded: None,
            pending_jump: None,
            reply_returns: Vec::new(),
            jump_missed: false,
            pending_jump_msg: None,
            pending_scroll_to_unread_bar: false,
            unload_due: false,
            last_viewport_w: 0,
            last_viewport_h: 600.0,
            scroll_date: scroll_date::ScrollDate::default(),
            has_keys: true,
            painted_msg_ids: Vec::new(),
            reactions_read_for: Vec::new(),
            posts_shown: Vec::new(),
            posts_counted: (None, Vec::new()),
            last_inbox_read_sent: MsgId(0),
            read_till_shown: None,
            marking_as_read: true,
            host_overlay_open: false,
            scrolled_up: false,
            last_scroll_metrics: ScrollMetrics::default(),
            unread_count: 0,
            assets: MediaAssetCache::new(),
            media_runtime: HistoryMediaRuntime::new(false),
            voice_state: VoicePlaybackState::default(),
            context_menu: PopupMenuState::new(),
            context_menu_msg: None,
            context_menu_part: None,
            context_menu_pos: Pos2::ZERO,
            context_menu_engagement: None,
            context_menu_waits: None,
            context_menu_opened_frame: 0,
            selection_anchor: None,
            last_frame_laid_out_count: 0,
            last_frame_painted_count: 0,
            inline_kb_state: InlineKeyboardState::new(),
            expanded_factchecks: HashSet::new(),
            last_painted_bubble_rects: HashMap::new(),
            painted_userpics: Vec::new(),
            reaction_picked_at: None,
            reaction_target: None,
            send_flight_row: None,
            read_metrics: None,
            emoji_interactions:
                crate::history::emoji_interactions::HistoryViewEmojiInteractions::new(),
            last_bubble_anchors: HashMap::new(),
            last_now_ms: 0,
            last_media_poll_ms: 0,
            summary_fingerprints: HashMap::new(),
            chat_quick_action: tg_core::settings::DoubleClickQuickAction::Reply,
            large_emoji: true,
            animated_emoji: tg_ui::animated_emoji::animated_emoji_version(),
            corner_reply: true,
            corner_reaction: true,
            translate_button: false,
            quick_reaction_emoji: crate::history::quick_action::DEFAULT_QUICK_REACTION_EMOJI
                .to_owned(),
            reduced_motion: false,
            corner_buttons: None,
            corner_strip: corner_strip::CornerStrip::default(),
            bubble_hover_quick_actions:
                crate::history::quick_action::BubbleHoverQuickActions::default(),
            media_backlog: HashSet::new(),
            media_watch: MediaWatch::default(),
            read_gate: BackendReadGate::default(),
            reaction_userpics: None,
            paint_cache_order: VecDeque::new(),
            paint_cache_painted: Vec::new(),
            text_states: HashMap::new(),
            delete_collapse: Default::default(),
        }
    }

    /// Drops the prepared text of messages painted long ago, keeping it for the
    /// [`PAINT_CACHES_KEPT`] most recently shown ones and for everything painted this frame.
    /// The layouts stay; only the galleys and strings kept for painting go.
    fn trim_paint_caches(&mut self) {
        if self.painted_msg_ids == self.paint_cache_painted {
            // The same messages as on the last frame: nothing new holds prepared text.
            return;
        }
        self.paint_cache_painted.clone_from(&self.painted_msg_ids);
        for id in &self.painted_msg_ids {
            if !self.paint_cache_order.contains(id) {
                self.paint_cache_order.push_back(*id);
            }
        }
        let mut checks = self.paint_cache_order.len();
        while self.paint_cache_order.len() > PAINT_CACHES_KEPT && checks > 0 {
            checks -= 1;
            let Some(id) = self.paint_cache_order.pop_front() else {
                break;
            };
            if self.painted_msg_ids.contains(&id) {
                self.paint_cache_order.push_back(id);
            } else if let Some(cached) = self.layout_cache.get_mut(&id) {
                cached.paint = MessagePaintCache::default();
                self.albums.drop_paint(id);
            }
        }
    }

    /// The messages painted on the last frame (tests).
    #[cfg(test)]
    pub(crate) fn painted_message_ids(&self) -> &[MsgId] {
        &self.painted_msg_ids
    }

    /// Voice playback state, to put a message into a playing state (the snapshot test).
    #[cfg(test)]
    pub(crate) fn voice_state_mut(&mut self) -> &mut VoicePlaybackState {
        &mut self.voice_state
    }

    /// How many messages hold prepared text (tests).
    #[cfg(test)]
    pub(crate) fn prepared_message_count(&self) -> usize {
        self.layout_cache
            .values()
            .filter(|cached| cached.paint.holds_text())
            .count()
    }

    /// Index of `id` among the loaded messages.
    ///
    /// Server ids are loaded in ascending order with local ids (drafts, messages being sent)
    /// after them, so a binary search finds a loaded server message in `O(log n)`. Whatever it
    /// does not find is looked up by a scan, so the result never depends on that order.
    pub(super) fn index_of(&self, id: MsgId) -> Option<usize> {
        index_among(&self.messages, id)
    }

    /// Invalidates cached layout for `msg_id` so the next frame re-measures it.
    pub fn invalidate_message_layout(&mut self, msg_id: MsgId) {
        self.layout_cache.remove(&msg_id);
    }

    /// Triggers a brief `ElementHighlighter` pulse on `msg_id`.
    pub fn highlight_message(&mut self, msg_id: MsgId) {
        let target = self.highlight_target(msg_id);
        self.highlighter.highlight(target, self.last_now_ms);
    }

    /// What lights up for `msg_id`: a part of an album lights up alone
    /// (`ElementHighlighter::computeHighlight`).
    fn highlight_target(&self, msg_id: MsgId) -> HighlightTarget {
        let leader = self.albums.leader(msg_id);
        let mut target = HighlightTarget::whole_message(to_hist_full(FullMsgId {
            peer: self.peer_id,
            msg: leader,
        }));
        if leader != msg_id
            && let Some(index) = self
                .albums
                .of(msg_id)
                .and_then(|view| view.ids().iter().position(|&id| id == msg_id))
        {
            target.range = tg_history::add_group_item_selection(target.range, index);
        }
        target
    }

    /// Returns a reference to the view-layer interactive emoji overlay manager.
    #[must_use]
    pub fn emoji_interactions(
        &self,
    ) -> &crate::history::emoji_interactions::HistoryViewEmojiInteractions {
        &self.emoji_interactions
    }

    /// Plays an interactive emoji burst overlay anchored to `msg_id` (or explicit `anchor`).
    pub fn play_emoji_interaction(
        &mut self,
        msg_id: MsgId,
        emoticon: String,
        anchor: Option<Pos2>,
        outgoing: bool,
        variant_index: usize,
        now_ms: u64,
    ) {
        self.play_emoji_interaction_with_lottie(
            msg_id,
            emoticon,
            anchor,
            outgoing,
            variant_index,
            None,
            now_ms,
        );
    }

    /// Plays an interactive emoji overlay anchored to `msg_id` (or explicit `anchor`),
    /// using the server Lottie fixture `(doc_id, lottie_json)` from `EmojiStickersPack` when
    /// available and falling back to the procedural burst otherwise.
    #[allow(clippy::too_many_arguments)]
    pub fn play_emoji_interaction_with_lottie(
        &mut self,
        msg_id: MsgId,
        emoticon: String,
        anchor: Option<Pos2>,
        outgoing: bool,
        variant_index: usize,
        lottie: Option<(u64, String)>,
        now_ms: u64,
    ) {
        let (pos, is_out) = match anchor {
            Some(p) => (p, outgoing),
            None => self
                .last_bubble_anchors
                .get(&msg_id)
                .copied()
                .unwrap_or((Pos2::new(240.0, 240.0), outgoing)),
        };
        self.emoji_interactions.play_with_lottie(
            msg_id,
            emoticon,
            pos,
            is_out,
            variant_index,
            lottie,
            now_ms,
        );
    }

    /// Finalizes all active viewport read metrics and submits them to `backend` (e.g. on peer switch).
    pub fn finalize_read_metrics_for_backend(
        &mut self,
        backend: &mut dyn HistoryBackend,
        now_ms: u64,
    ) {
        if let Some(ref mut tracker) = self.read_metrics {
            let pid = tracker.peer_id();
            let finalized = tracker.finalize_all(now_ms);
            if !finalized.is_empty() {
                backend.report_read_metrics(pid, finalized);
            }
        }
    }

    /// Synchronizes active Layer-233 streamed bot draft messages (negative local `MsgId`) at the
    /// bottom of the loaded history list without disrupting server messages.
    pub fn sync_streamed_drafts(&mut self, drafts: Vec<HistoryMessage>, peer_kind: PeerKind) {
        if !self.list.loaded_at_bottom {
            return;
        }
        // Called on every frame: compare in place, without collecting the drafts.
        let mut existing = self.messages.iter().filter(|m| m.id.is_streamed_draft());
        let unchanged = drafts.iter().all(|b| {
            existing.next().is_some_and(|a| {
                a.id == b.id && a.text == b.text && a.extra.rich_message == b.extra.rich_message
            })
        }) && existing.next().is_none();
        if unchanged {
            return;
        }
        self.media_watch.dirty = true;
        self.messages.retain(|m| !m.id.is_streamed_draft());
        for d in drafts {
            self.layout_cache.remove(&d.id);
            self.messages.push(d);
        }
        let is_group = matches!(peer_kind, PeerKind::Group);
        let items: Vec<HistoryListItem> = self
            .messages
            .iter()
            .map(|m| build_list_item(m, is_group, self.large_emoji, self.layout_wide))
            .collect();
        self.list.set_items(items);
        self.update_date_and_unread_heights();
    }

    /// Finds the albums again after `messages` changed (`Data::Groups`): the first part of an
    /// album draws all of it, the others are hidden.
    fn refresh_albums(&mut self) {
        let changed = self.albums.refresh(&self.messages);
        for id in &changed {
            self.layout_cache.remove(id);
        }
        let mut moved = false;
        for (item, msg) in self.list.items_mut().iter_mut().zip(&self.messages) {
            let hidden = self.albums.is_hidden(msg.id);
            if item.attach_meta.is_hidden != hidden {
                item.attach_meta.is_hidden = hidden;
                moved = true;
                if !hidden {
                    item.height = estimate_initial_height(msg);
                }
            }
        }
        if moved {
            // The bar goes to the message that draws the album.
            self.list.set_unread_bar(self.list.unread_bar_index);
            self.list.relayout_positions();
            self.media_watch.dirty = true;
        }
    }

    /// The message row `index` shows: the whole album for its first part.
    fn shown(&self, index: usize) -> Option<&HistoryMessage> {
        let msg = self.messages.get(index)?;
        Some(match self.albums.of(msg.id) {
            Some(view) if view.message.id == msg.id => &view.message,
            _ => msg,
        })
    }

    /// The messages that go with `id` when all of its album is meant (`Session::itemOrItsGroup`).
    #[must_use]
    pub fn with_album(&self, id: MsgId) -> Vec<MsgId> {
        self.albums.ids_with(id)
    }

    /// Whether every one of `ids` is selected.
    fn all_selected(&self, ids: &[MsgId]) -> bool {
        ids.iter().all(|&id| self.is_selected(id))
    }

    fn is_selected(&self, id: MsgId) -> bool {
        let full = to_hist_full(FullMsgId {
            peer: self.peer_id,
            msg: id,
        });
        self.list.selection.selected_items.contains(&full)
    }

    /// Selects the whole album of `id`, or takes it out of the selection when all of it is there
    /// (`HistoryInner::changeSelectionAsGroup`).
    fn toggle_select_with_album(&mut self, id: MsgId) {
        let ids = self.albums.ids_with(id);
        let selected = self.all_selected(&ids);
        for part in ids {
            if self.is_selected(part) == selected {
                self.toggle_select_message(part);
            }
        }
        self.selection_anchor = Some(id);
    }

    /// Returns a reference to the inline keyboard loading/pressed state.
    #[must_use]
    pub const fn inline_kb_state(&self) -> &InlineKeyboardState {
        &self.inline_kb_state
    }

    /// Returns mutable access to the inline keyboard loading/pressed state.
    pub fn inline_kb_state_mut(&mut self) -> &mut InlineKeyboardState {
        &mut self.inline_kb_state
    }

    /// Returns the currently loaded peer id.
    #[must_use]
    pub const fn peer_id(&self) -> PeerId {
        self.peer_id
    }

    /// Returns loaded messages in oldest-to-newest order.
    #[must_use]
    pub fn messages(&self) -> &[HistoryMessage] {
        &self.messages
    }

    /// Returns a reference to the underlying `tg-history` [`HistoryList`].
    #[must_use]
    pub const fn list(&self) -> &HistoryList {
        &self.list
    }

    /// Returns a reference to the [`ElementHighlighter`].
    #[must_use]
    pub const fn highlighter(&self) -> &ElementHighlighter {
        &self.highlighter
    }

    /// Returns a reference to the inline media playback runtime.
    #[must_use]
    pub const fn media_runtime(&self) -> &HistoryMediaRuntime {
        &self.media_runtime
    }

    /// Returns mutable access to the inline media playback runtime.
    pub fn media_runtime_mut(&mut self) -> &mut HistoryMediaRuntime {
        // The caller may register or change a descriptor: look at the list again.
        self.media_watch.dirty = true;
        &mut self.media_runtime
    }

    /// The round video message that plays with sound, see [`HistoryMediaRuntime::floating_round`].
    pub fn floating_round(
        &mut self,
        ctx: &egui::Context,
        side_px: u32,
        now_ms: i64,
    ) -> Option<crate::history::inline_media::FloatingRound> {
        self.media_runtime.floating_round(ctx, side_px, now_ms)
    }

    /// See [`HistoryMediaRuntime::pause_floating_round`].
    pub fn pause_floating_round(&mut self) {
        self.media_runtime.pause_floating_round();
    }

    /// See [`HistoryMediaRuntime::close_floating_round`].
    pub fn close_floating_round(&mut self) {
        self.media_runtime.close_floating_round();
    }

    /// The reaction of a double click and of the button at a bubble, as the account chose it.
    pub fn set_quick_reaction(&mut self, key: String) {
        if !key.trim().is_empty() {
            self.quick_reaction_emoji = key;
        }
    }

    /// Applies [`tg_core::settings::CoreSettings`] autoplay, audio, and quick-action preferences.
    pub fn apply_core_settings(&mut self, settings: &tg_core::settings::CoreSettings) {
        self.media_runtime.apply_core_settings(settings);
        self.chat_quick_action = settings.chat_quick_action;
        self.set_large_emoji(settings.large_emoji);
        self.corner_reply = settings.corner_reply;
        self.corner_reaction = settings.corner_reaction;
        self.translate_button = settings.translate_button_enabled;
        self.reduced_motion =
            settings.is_power_saving_on(tg_core::settings::PowerSavingFlags::ANIMATIONS);
    }

    /// Turns "Large emoji" on or off (`Element::refreshMedia` for every emoji-only message):
    /// their layouts and bubble attachment change.
    pub fn set_large_emoji(&mut self, enabled: bool) {
        if self.large_emoji == enabled {
            return;
        }
        self.large_emoji = enabled;
        let mut changed = false;
        for (msg, item) in self.messages.iter().zip(self.list.items_mut()) {
            if crate::history::large_emoji::large_emoji_of(msg, true).is_some() {
                item.attach_meta.unwrapped = enabled;
                self.layout_cache.remove(&msg.id);
                changed = true;
            }
        }
        if changed {
            self.list.recount_attachments();
            self.list.relayout_positions();
        }
    }

    /// Lays messages of one emoji out again after animations came
    /// (`EmojiPack::refreshAll`, `refreshItems`).
    fn take_animated_emoji(&mut self) {
        let version = tg_ui::animated_emoji::animated_emoji_version();
        if std::mem::replace(&mut self.animated_emoji, version) == version || !self.large_emoji {
            return;
        }
        for msg in &self.messages {
            if msg.media.is_none() && tg_ui::animated_emoji::single_emoji(&msg.text.text).is_some()
            {
                self.layout_cache.remove(&msg.id);
            }
        }
        self.list.relayout_positions();
    }

    /// Returns the configured double-click quick action (`HistoryView::CurrentQuickAction`).
    #[must_use]
    pub const fn chat_quick_action(&self) -> tg_core::settings::DoubleClickQuickAction {
        self.chat_quick_action
    }

    /// Overrides the configured double-click quick action (for tests / settings previews).
    pub fn set_chat_quick_action(&mut self, action: tg_core::settings::DoubleClickQuickAction) {
        self.chat_quick_action = action;
    }

    /// Returns the number of currently multi-selected messages.
    #[must_use]
    pub fn selected_count(&self) -> usize {
        self.list.selection.selected_items.len()
    }

    /// Returns the currently multi-selected message ids.
    #[must_use]
    pub fn selected_msg_ids(&self) -> Vec<MsgId> {
        self.list
            .selection
            .selected_items
            .iter()
            .map(|id| MsgId(id.msg.0 as i32))
            .collect()
    }

    /// Clears both multi-item and text drag selections.
    pub fn clear_selection(&mut self) {
        self.list.selection.clear();
        self.selection_anchor = None;
    }

    /// Toggles whole-item multi-selection for `msg_id` and records it as the Shift+click anchor.
    pub fn toggle_select_message(&mut self, msg_id: MsgId) {
        let full = to_hist_full(FullMsgId {
            peer: self.peer_id,
            msg: msg_id,
        });
        self.list.selection.toggle_item(full);
        self.selection_anchor = Some(msg_id);
    }

    /// Selects the entire contiguous range of non-service messages between the current anchor
    /// (or first selected item) and `target_msg_id` (`Shift+click` range selection).
    pub fn select_range_to(&mut self, target_msg_id: MsgId) {
        let Some(target_idx) = self.messages.iter().position(|m| m.id == target_msg_id) else {
            return;
        };
        let anchor_idx = self
            .selection_anchor
            .and_then(|aid| self.messages.iter().position(|m| m.id == aid))
            .unwrap_or(target_idx);
        let lo = anchor_idx.min(target_idx);
        let hi = anchor_idx.max(target_idx);
        let mut ids: Vec<MsgId> = self.messages[lo..=hi]
            .iter()
            .filter(|msg| !msg.is_service())
            .map(|msg| msg.id)
            .collect();
        // An album at an end of the range is selected with all its parts.
        for end in [lo, hi] {
            ids.extend(self.albums.ids_with(self.messages[end].id));
        }
        for id in ids {
            if self
                .index_of(id)
                .is_none_or(|i| self.messages[i].is_service())
            {
                continue;
            }
            let full = to_hist_full(FullMsgId {
                peer: self.peer_id,
                msg: id,
            });
            if !self.list.selection.selected_items.contains(&full) {
                self.list.selection.toggle_item(full);
            }
        }
        if self.selection_anchor.is_none() {
            self.selection_anchor = Some(target_msg_id);
        }
    }

    /// Selected text with its `tg-text` UTF-16 entities (for a formatted paste).
    #[must_use]
    pub fn extract_selected_rich_text(&self) -> CopiedRichText {
        self.selection_copy()
            .map(|copy| copy.rich)
            .unwrap_or_default()
    }

    /// The messages a copy of the current selection takes text from: the selected items, the
    /// messages a drag crossed, or the one message a text selection is in.
    fn selection_messages(&self) -> Vec<&HistoryMessage> {
        let selection = &self.list.selection;
        if selection.has_selected_items() {
            return self
                .messages
                .iter()
                .filter(|m| {
                    selection.selected_items.contains(&to_hist_full(FullMsgId {
                        peer: self.peer_id,
                        msg: m.id,
                    }))
                })
                .collect();
        }
        let (Some(from), Some(to)) = (selection.from, selection.to) else {
            return Vec::new();
        };
        let (lo, hi) = self.dragged_range(from.item_index, to.item_index);
        self.messages
            .get(lo..=hi)
            .unwrap_or_default()
            .iter()
            .collect()
    }

    /// The toast shown instead of copying the selection when the chat or a selected message
    /// restricts saving content (`HistoryInner::showCopyRestrictionForSelected`).
    #[must_use]
    pub fn selection_copy_restriction(
        &self,
        chat_allows_forwarding: bool,
        kind: PeerKind,
    ) -> Option<String> {
        let selected = self.selection_messages();
        (!selected.is_empty() && copy_restriction::restricts_any(chat_allows_forwarding, selected))
            .then(|| copy_restriction::toast_text(kind))
    }

    /// What copying the current selection puts on the clipboard (`HistoryInner::
    /// getSelectedTextParts`): the selected piece of one message's text, or whole messages
    /// (selected items, or a drag that crossed into other messages) wrapped with their time
    /// and author when there are several.
    #[must_use]
    pub fn selection_copy(&self) -> Option<SelectionCopy> {
        let selection = &self.list.selection;
        if selection.has_selected_items() {
            let items: Vec<&HistoryMessage> = self
                .messages
                .iter()
                .filter(|m| {
                    selection.selected_items.contains(&to_hist_full(FullMsgId {
                        peer: self.peer_id,
                        msg: m.id,
                    }))
                })
                .collect();
            return self.copy_of(&items);
        }
        let (Some(from), Some(to)) = (selection.from, selection.to) else {
            return None;
        };
        if from.item_index != to.item_index {
            let (lo, hi) = self.dragged_range(from.item_index, to.item_index);
            let items: Vec<&HistoryMessage> = self
                .messages
                .get(lo..=hi)
                .unwrap_or_default()
                .iter()
                .collect();
            return self.copy_of(&items);
        }
        let msg = self.text_message(from.item_index)?;
        let full = to_hist_full(FullMsgId {
            peer: self.peer_id,
            msg: msg.id,
        });
        let sel = selection.selection_for_item(from.item_index, full);
        if sel.is_empty() {
            return None;
        }
        let piece = if sel.is_full() {
            msg.text.clone()
        } else {
            slice_text_with_entities(&msg.text, usize::from(sel.from), usize::from(sel.to))
        };
        copy_selection::text_selection_copy(piece)
    }

    /// The messages between two ends of a drag, with all parts of the album it ended on.
    fn dragged_range(&self, from: usize, to: usize) -> (usize, usize) {
        let lo = self.list.displayed_index(from.min(to));
        let mut hi = from.max(to);
        while from != to
            && self
                .list
                .items()
                .get(hi + 1)
                .is_some_and(|item| item.attach_meta.is_hidden)
        {
            hi += 1;
        }
        (lo, hi.min(self.messages.len().saturating_sub(1)))
    }

    /// The message whose text a selection in row `index` is in. In an album of pictures that is
    /// the caption under it; every file of a column has its own.
    fn text_message(&self, index: usize) -> Option<&HistoryMessage> {
        let msg = self.messages.get(index)?;
        match self.albums.of(msg.id) {
            Some(view) if view.mode == GroupedMode::Grid => Some(&view.message),
            _ => Some(msg),
        }
    }

    /// A copy of whole messages; an album that is there with all its parts is one entry
    /// (`HistoryInner::getSelectedTextParts`).
    fn copy_of(&self, items: &[&HistoryMessage]) -> Option<SelectionCopy> {
        let mut entries: Vec<std::borrow::Cow<'_, HistoryMessage>> = Vec::new();
        for item in items {
            let whole = self.albums.of(item.id).filter(|view| {
                view.parts
                    .iter()
                    .all(|part| items.iter().any(|m| m.id == part.message.id))
            });
            match whole {
                Some(view) if view.message.id == item.id => {
                    entries.push(std::borrow::Cow::Owned(view.message_for_copy()));
                }
                Some(_) => {}
                None => entries.push(std::borrow::Cow::Borrowed(item)),
            }
        }
        let entries: Vec<&HistoryMessage> = entries.iter().map(AsRef::as_ref).collect();
        copy_selection::items_copy(&entries)
    }

    /// Where the context menu for `msg_id` opened relative to the selection (`isUponSelected`);
    /// `part` is the picture or file of an album under the pointer.
    fn upon_selected(&self, msg_id: MsgId, part: Option<MsgId>) -> UponSelected {
        let Some(index) = self.index_of(msg_id) else {
            return UponSelected::No;
        };
        if self.list.selection.has_selected_items() {
            let over = part.map_or_else(|| self.albums.ids_with(msg_id), |part| vec![part]);
            return if over.iter().any(|&id| self.is_selected(id)) {
                UponSelected::Items
            } else {
                UponSelected::Beside
            };
        }
        let selection = &self.list.selection;
        let full = to_hist_full(FullMsgId {
            peer: self.peer_id,
            msg: msg_id,
        });
        let sel = selection.selection_for_item(index, full);
        if sel.is_empty() {
            UponSelected::No
        } else if selection
            .from
            .zip(selection.to)
            .is_some_and(|(a, b)| a.item_index != b.item_index)
        {
            UponSelected::Items
        } else {
            UponSelected::Text
        }
    }

    /// Returns a [`ReplyQuote`] if `msg_id` currently has a partial drag-selected text range.
    #[must_use]
    pub fn selected_quote_for_msg(&self, msg_id: MsgId) -> Option<ReplyQuote> {
        // The caption of an album of pictures is selected in the row that draws it, whichever part
        // it belongs to.
        let row = match self.albums.of(msg_id) {
            Some(view) if view.mode == GroupedMode::Grid => view.message.id,
            _ => msg_id,
        };
        let idx = self.index_of(row)?;
        let msg = self.text_message(idx)?;
        if msg.extra.restricted {
            // `Message::selectedQuote`: the server's reason is not the message's text.
            return None;
        }
        let full = to_hist_full(FullMsgId {
            peer: self.peer_id,
            msg: row,
        });
        let sel = self.list.selection.selection_for_item(idx, full);
        if sel.is_empty() || sel.is_full() {
            return None;
        }
        let sliced =
            slice_text_with_entities(&msg.text, usize::from(sel.from), usize::from(sel.to));
        if sliced.text.trim().is_empty() {
            return None;
        }
        let offset_utf16: usize = msg
            .text
            .text
            .chars()
            .take(usize::from(sel.from))
            .map(char::len_utf16)
            .sum();
        Some(ReplyQuote {
            text: sliced.text,
            entities: sliced.entities,
            offset_utf16: offset_utf16 as i32,
        })
    }

    /// Returns `true` if scrolled up far enough to show the scroll-to-bottom button.
    #[must_use]
    pub fn show_scroll_down_button(&self) -> bool {
        // Nothing is below, or above, while the first page is not there.
        !self.first_page_missing()
            && (self.scrolled_up || !self.list.loaded_at_bottom || self.reply_return().is_some())
    }

    /// The message to go back to after a click on its reply (`CornerButtons::replyReturn`).
    #[must_use]
    pub fn reply_return(&self) -> Option<MsgId> {
        self.reply_returns.last().copied()
    }

    /// `HistoryWidget::checkReplyReturns`: a place that is in the upper half of the view or above
    /// it is not one to go back to any more.
    fn check_reply_returns(&mut self, view_top: i32, view_bottom: i32) {
        let is_moving = self.pending_jump.is_some()
            || self.jump_when_loaded.is_some()
            || self.pending_jump_msg.is_some()
            || self.pending_open.is_some()
            || self.pending_scroll_to_bottom
            || self.pending_scroll_y.is_some();
        if is_moving {
            return;
        }
        let at_end = view_bottom >= self.list.total_height();
        let middle = i32::midpoint(view_top, view_bottom);
        while let Some(id) = self.reply_return() {
            let is_passed = match self.index_of(id) {
                Some(index) => at_end || self.list.visual_item_top(index) < middle,
                None => self.messages.last().is_some_and(|last| id < last.id),
            };
            if !is_passed {
                break;
            }
            self.reply_returns.pop();
        }
    }

    /// Returns `true` when reduced-motion / power-saving animation suppression is active.
    #[must_use]
    pub const fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Returns current unread count for the scroll-to-bottom FAB badge.
    #[must_use]
    pub const fn unread_count(&self) -> u32 {
        self.unread_count
    }

    /// Returns count of items laid out during the last visible-range pass (for virtualization tests).
    #[must_use]
    pub const fn last_frame_laid_out_count(&self) -> usize {
        self.last_frame_laid_out_count
    }

    /// Returns count of items painted during the last visible-range pass.
    #[must_use]
    pub const fn last_frame_painted_count(&self) -> usize {
        self.last_frame_painted_count
    }

    /// Returns the screen-space bubble rectangle painted for `msg_id` during the most recent frame.
    #[doc(hidden)]
    #[must_use]
    pub fn last_painted_bubble_rect(&self, msg_id: MsgId) -> Option<Rect> {
        self.last_painted_bubble_rects.get(&msg_id).copied()
    }

    /// Where the strip of reactions above the menu was clicked, once.
    pub(crate) fn take_reaction_picked_at(&mut self) -> Option<Pos2> {
        self.reaction_picked_at.take()
    }

    /// The next paint notes where the button of the reaction `key` under `msg_id` is.
    pub(crate) fn look_for_reaction(&mut self, target: Option<(MsgId, String)>) {
        self.reaction_target = target.map(|(msg_id, key)| (msg_id, key, None));
    }

    /// Where the button asked for with [`Self::look_for_reaction`] is.
    pub(crate) fn found_reaction(&self) -> Option<Rect> {
        self.reaction_target.as_ref().and_then(|target| target.2)
    }

    /// Sets the message the next paint draws into the send flight's layer.
    pub(crate) fn set_send_flight_row(
        &mut self,
        row: Option<crate::history::send_flight::SendFlightRow>,
    ) {
        self.send_flight_row = row;
    }

    /// Takes the send flight row back after the paint, with where its text was drawn.
    pub(crate) fn take_send_flight_row(
        &mut self,
    ) -> Option<crate::history::send_flight::SendFlightRow> {
        self.send_flight_row.take()
    }

    /// Returns the cached message layout of `msg_id` (tests).
    #[cfg(test)]
    pub(crate) fn cached_message_layout(&self, msg_id: MsgId) -> Option<&MessageLayout> {
        match &self.layout_cache.get(&msg_id)?.layout {
            CachedItemLayout::Message(layout) => Some(layout),
            CachedItemLayout::Service(_) => None,
        }
    }

    /// What the scroll bar of the last frame was drawn from: its thumb sits at
    /// `offset / (content_height - viewport_height)` of the track.
    #[must_use]
    pub const fn last_scroll_metrics(&self) -> ScrollMetrics {
        self.last_scroll_metrics
    }

    /// Current vertical scroll offset in logical pixels (tests).
    #[cfg(test)]
    pub(crate) const fn scroll_offset_y(&self) -> f32 {
        self.scroll_offset_y
    }

    /// Requests scrolling to the newest message at the bottom.
    pub fn request_scroll_to_bottom(&mut self) {
        self.reply_returns.clear();
        self.pending_jump = None;
        self.jump_when_loaded = None;
        self.list.scroll_top_state = tg_history::ScrollTopState::default();
        // Back at the bottom the chat holds what a fresh open holds; the pages read while
        // scrolled up are paged in again if the user scrolls back (TGB-2952).
        if self.list.loaded_at_bottom {
            self.unload_oldest_messages(OPEN_PAGE_BEFORE + 1);
        }
        self.pending_scroll_to_bottom = true;
        self.pending_scroll_to_unread_bar = false;
        self.pending_jump_msg = None;
    }

    /// Sets an explicit vertical scroll offset in logical pixels (used by tests and restoration).
    pub fn set_scroll_offset(&mut self, y: f32) {
        self.list.scroll_top_state = tg_history::ScrollTopState::default();
        self.pending_scroll_y = Some(y.max(0.0));
        self.pending_scroll_to_bottom = false;
    }

    /// Requests jumping to `msg_id`, loading a slice around it if not currently loaded,
    /// centering it in the viewport, and triggering `ElementHighlighter`.
    pub fn jump_to_message(
        &mut self,
        msg_id: MsgId,
        backend: &dyn HistoryBackend,
        peer_kind: PeerKind,
        now_ms: i64,
    ) {
        if msg_id == MsgId::SHOW_AT_END {
            // `ShowAtTheEndMsgId` is the end of the chat and not a message: the view stays there
            // while older pages come in above.
            self.pending_jump = None;
            self.jump_when_loaded = None;
            if self.list.loaded_at_bottom && !self.messages.is_empty() {
                self.request_scroll_to_bottom();
            } else {
                self.load_peer(self.peer_id, msg_id, backend, peer_kind);
            }
            return;
        }
        // `CornerButtons::skipReplyReturn`: that place is reached.
        while self.reply_return() == Some(msg_id) {
            self.reply_returns.pop();
        }
        self.pending_jump = None;
        let loaded = self.index_of(msg_id).is_some();
        // Another page is on its way, the first one or the end of the chat: the one with the
        // message takes its place, or the list would leave the message again.
        let opens = self.pending_open.is_some_and(|open| open.switching);
        if loaded && let Some(open) = &mut self.pending_open {
            open.around_id = msg_id;
        }
        if !loaded && (self.pending_open.is_some() || self.owner.is_some()) {
            // The highlight waits for the page.
            self.jump_when_loaded = Some(msg_id);
            self.pending_open = Some(PendingOpen {
                around_id: msg_id,
                peer_kind,
                switching: opens,
            });
            self.poll_pending_open(backend);
            return;
        }
        if !loaded {
            let slice = match backend.try_load_slice_around(self.peer_id, msg_id, 40, 40) {
                Loadable::Ready(slice) => slice,
                Loadable::Failed => HistorySlice::default(),
                Loadable::Loading => {
                    self.pending_jump = Some((msg_id, peer_kind));
                    return;
                }
            };
            if slice.messages.is_empty() && !self.messages.is_empty() {
                // It did not come. Without a message the chat would never load another one.
                self.jump_missed = true;
                return;
            }
            self.register_media_descriptors(self.peer_id, &slice.messages, backend);
            self.apply_slice(self.peer_id, slice, peer_kind, false);
        }
        self.pending_scroll_to_bottom = false;
        if self.index_of(msg_id).is_none() {
            self.jump_missed = true;
            return;
        }
        self.pending_jump_msg = Some(self.albums.leader(msg_id));
        self.pending_scroll_to_unread_bar = false;
        let target = self.highlight_target(msg_id);
        self.highlighter.highlight(target, now_ms);
    }

    /// Finds the loaded messages whose registered media is still arriving.
    fn scan_media_watch(&mut self, now_ms: i64) {
        use tg_app_core::core_types::dto::inline_media::PhotoLoadState;
        // A photo still being read from the disk cache is re-polled on the next frame (the
        // cache repaints when the read lands), not after the download poll interval.
        let mut cache_reads = false;
        let loading: Vec<MsgId> = self
            .messages
            .iter()
            .flat_map(|m| {
                let tiles = match &m.media {
                    Some(HistoryMedia::Album(items)) => items.as_slice(),
                    _ => &[],
                };
                let own = m.id;
                std::iter::once(own).chain(
                    tiles
                        .iter()
                        .map(|item| item.msg_id)
                        .filter(move |&id| id != own),
                )
            })
            .filter(|id| {
                match self
                    .media_runtime
                    .descriptor(*id)
                    .and_then(|d| d.photo_load.as_ref())
                {
                    Some(PhotoLoadState::Loading { .. }) => true,
                    Some(PhotoLoadState::Pending) => {
                        cache_reads = true;
                        true
                    }
                    _ => false,
                }
            })
            .collect();
        // Round videos registered while their bytes were still downloading (the descriptor is
        // otherwise read once per chat load, so the circle never got its video).
        let pending_rounds: Vec<MsgId> = self
            .messages
            .iter()
            .filter(|m| matches!(m.media, Some(HistoryMedia::RoundVideo(_))))
            .map(|m| m.id)
            .filter(|id| {
                self.media_runtime
                    .descriptor(*id)
                    .is_some_and(|d| d.video_data.is_none())
            })
            .collect();
        self.media_watch = MediaWatch {
            loading,
            pending_rounds,
            cache_reads,
            dirty: false,
            scanned_list: Some(self.media_watch_list_key()),
            scanned_ms: now_ms,
        };
    }

    fn media_watch_list_key(&self) -> (usize, Option<MsgId>, Option<MsgId>) {
        (
            self.messages.len(),
            self.messages.first().map(|m| m.id),
            self.messages.last().map(|m| m.id),
        )
    }

    /// Gives the player the files of a chat that is not shown here: it goes on through the
    /// playlist of the chat it plays (`Instance::moveInPlaylist`), whatever is open.
    fn serve_tracks_elsewhere(&mut self, backend: &dyn HistoryBackend) {
        self.media_runtime.guard_unloaded_voice();
        for id in self.media_runtime.take_away_streams() {
            let peer = PeerId(id.context_id.peer.0);
            let loader = i32::try_from(id.context_id.msg.0)
                .ok()
                .and_then(|msg| backend.open_media_stream(peer, MsgId(msg)));
            self.media_runtime.provide_away_stream(id, loader);
        }
    }

    /// The same for the frames that do not paint this list: no chat is open, or a page covers it.
    pub fn keep_playing(&mut self, backend: &dyn HistoryBackend) {
        self.serve_tracks_elsewhere(backend);
        for id in self.media_runtime.take_stream_actions() {
            if !self.is_scheduled() {
                let loader = backend.open_media_stream(self.peer_id, id);
                self.media_runtime.provide_voice_stream(id, loader);
            }
        }
    }

    /// The messages show again what plays of them after the player came from another list.
    pub(super) fn show_what_plays(&mut self) {
        self.media_runtime
            .sync_peer_audio_tracks(self.peer_id, &self.messages);
    }

    /// Hands the download clicks of the last frame to `backend` (cancel / download on a photo,
    /// the first play of a voice message) and reads the new state back at once, and asks for
    /// the voice message that waits for its file until it is there.
    fn apply_media_downloads(&mut self, ctx: &egui::Context, backend: &dyn HistoryBackend) {
        use crate::history::inline_media::MediaDownloadAction;
        self.serve_tracks_elsewhere(backend);
        let asked = self.media_runtime.take_download_actions();
        if self.is_scheduled() {
            // The number names another message of the chat.
            return;
        }
        for (id, action) in asked {
            match action {
                MediaDownloadAction::Start => backend.start_media_download(self.peer_id, id),
                MediaDownloadAction::Cancel => backend.cancel_media_download(self.peer_id, id),
                MediaDownloadAction::Stream => {
                    let loader = backend.open_media_stream(self.peer_id, id);
                    self.media_runtime.provide_voice_stream(id, loader);
                }
            }
            if let Some(desc) = self.media_of(self.peer_id, id, backend) {
                match desc.photo_load {
                    Some(state) => self.media_runtime.set_photo_load_state(id, state),
                    None => self.media_runtime.register_descriptor(id, desc),
                }
            }
            self.media_watch.dirty = true;
        }
        // TGB-3115: a streamed message whose file the backend kept after a full play.
        let (rechecks, more) = self.media_runtime.take_stream_rechecks();
        for id in rechecks {
            if let Some(desc) = self.media_of(self.peer_id, id, backend)
                && (desc.audio_bytes.is_some() || desc.voice_load == Some(VoiceLoadState::Cached))
            {
                self.media_runtime.register_descriptor(id, desc);
                self.media_watch.dirty = true;
            }
        }
        if more {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if let Some(id) = self.media_runtime.pending_voice_msg() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            if let Some(desc) = self.media_of(self.peer_id, id, backend)
                && desc.audio_bytes.is_some()
            {
                self.media_runtime.register_descriptor(id, desc);
            }
        }
    }

    /// Reads which files of the messages on screen are downloaded or sent.
    fn sync_transfers(&mut self, backend: &dyn HistoryBackend) {
        use crate::history::inline_media::{FileTransfer, MediaDownloadAction};
        for (id, action) in self.media_runtime.take_download_actions() {
            let upload = self.media_runtime.transfer(id).and_then(|t| t.upload);
            match upload.filter(|_| action == MediaDownloadAction::Cancel) {
                // The chat asks first: the message goes with its file.
                Some(number) => self.upload_to_stop = Some(number),
                None => self.media_runtime.queue_download(id, action),
            }
        }
        let mut now: Vec<(MsgId, FileTransfer)> = backend
            .pending_media_uploads(self.peer_id)
            .into_iter()
            .filter(|upload| !upload.failed && !upload.cancelled)
            .filter_map(|upload| {
                let transfer = FileTransfer {
                    done: upload.uploaded_bytes,
                    total: upload.total_bytes,
                    upload: Some(upload.upload_id),
                };
                Some((upload.msg_id?, transfer))
            })
            .collect();
        if !self.is_scheduled() {
            // The numbers of scheduled messages name others in the chat. What is on its way is
            // followed after it left the screen, too: its end is told once.
            let mut asked = self.painted_msg_ids.clone();
            asked.extend(self.media_runtime.transferring());
            asked.sort_unstable();
            asked.dedup();
            let downloads = backend.message_downloads(self.peer_id, &asked);
            now.extend(downloads.into_iter().map(|download| {
                let transfer = FileTransfer {
                    done: download.done,
                    total: download.total,
                    upload: None,
                };
                (download.msg_id, transfer)
            }));
        }
        for id in self.media_runtime.set_transfers(now) {
            // The file came, or its download was cancelled.
            self.request_media_descriptor(self.peer_id, id, backend);
        }
        // A file that came by itself while its message was not on screen.
        let shown: HashSet<MsgId> = self.painted_msg_ids.iter().copied().collect();
        let before = std::mem::replace(&mut self.files_looked_at, shown.clone());
        for &id in shown.difference(&before) {
            if self.media_runtime.file_not_here(id) {
                self.request_media_descriptor(self.peer_id, id, backend);
            }
        }
    }

    /// Re-polls photos that are still downloading so they replace their blurred thumbnail as
    /// soon as the bytes arrive (tdesktop repaints on `Data::PhotoMedia` load progress); the
    /// descriptor was otherwise only read when the chat was (re)loaded.
    fn refresh_loading_media(
        &mut self,
        ctx: &egui::Context,
        backend: &dyn HistoryBackend,
        now_ms: i64,
    ) {
        const POLL_MS: i64 = 250;
        self.apply_media_downloads(ctx, backend);
        // The watched messages only change when the list or a descriptor changes; a scan at
        // least once per poll interval covers a change this widget was not told about.
        let watch = &self.media_watch;
        if watch.dirty
            || watch.scanned_list != Some(self.media_watch_list_key())
            || now_ms - watch.scanned_ms >= POLL_MS
            || now_ms < watch.scanned_ms
        {
            self.scan_media_watch(now_ms);
        }
        if self.media_watch.loading.is_empty() && self.media_watch.pending_rounds.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(POLL_MS as u64));
        if !self.media_watch.cache_reads
            && now_ms - self.last_media_poll_ms < POLL_MS
            && now_ms >= self.last_media_poll_ms
        {
            return;
        }
        self.last_media_poll_ms = now_ms;
        // The poll changes descriptors, so the next frame scans again.
        self.media_watch.dirty = true;
        let pending_rounds = std::mem::take(&mut self.media_watch.pending_rounds);
        let loading = std::mem::take(&mut self.media_watch.loading);
        for id in pending_rounds {
            let thumb_ready =
                |d: &tg_app_core::core_types::dto::inline_media::InlineMediaDescriptor| {
                    matches!(
                        d.photo_load,
                        Some(
                            tg_app_core::core_types::dto::inline_media::PhotoLoadState::Ready { .. }
                        )
                    )
                };
            let had_thumb = self.media_runtime.descriptor(id).is_some_and(thumb_ready);
            if let Some(desc) = self.media_of(self.peer_id, id, backend)
                && (desc.video_data.is_some() || (!had_thumb && thumb_ready(&desc)))
            {
                self.media_runtime.register_descriptor(id, desc);
            }
        }
        for id in loading {
            if let Some(state) = self
                .media_of(self.peer_id, id, backend)
                .and_then(|d| d.photo_load)
            {
                self.media_runtime.set_photo_load_state(id, state);
            }
        }
    }

    /// Loads or reloads a peer's initial slice from `backend`.
    ///
    /// The slice can hold a hundred messages, and asking for a message's inline media reads its
    /// cached file, so only what the audio playlists need is asked for here. The media of the
    /// other messages is asked for from the first frame on, the ones near the viewport first
    /// ([`Self::request_backlog_media`]): every message of the slice still requests (and so
    /// starts) its media, the chat just does not wait for all of them before it paints.
    ///
    /// `around_id` may be [`MsgId::SHOW_AT_END`] (the bottom), [`MsgId::SHOW_AT_UNREAD`] (the
    /// "Unread messages" bar at the top when the chat has unread messages, else the bottom) or
    /// a message. The page is requested without waiting (TGB-2926): until it arrives a new chat
    /// shows an empty list, like tdesktop before its first `messages.getHistory` answers, and
    /// the anchor is applied when the page is there.
    pub fn load_peer(
        &mut self,
        peer_id: PeerId,
        around_id: MsgId,
        backend: &dyn HistoryBackend,
        peer_kind: PeerKind,
    ) {
        if self.peer_id != peer_id {
            self.reply_returns.clear();
            self.pending_jump = None;
            self.jump_when_loaded = None;
        }
        // A chat or a place whose first page failed still has to be opened.
        let switching = self.peer_id != peer_id || self.first_page_missing();
        match self.page(
            peer_id,
            PageAt::Around(around_id),
            OPEN_PAGE_BEFORE,
            OPEN_PAGE_AFTER,
            backend,
        ) {
            Loadable::Ready(slice) => {
                self.pending_open = None;
                self.finish_load_peer(peer_id, around_id, slice, backend, peer_kind, switching);
            }
            // A failed first load keeps what is shown, like a page that never arrives.
            Loadable::Failed => {
                if switching {
                    self.apply_slice(peer_id, HistorySlice::default(), peer_kind, false);
                }
                self.pending_open = None;
            }
            Loadable::Loading => {
                if switching {
                    self.apply_slice(peer_id, HistorySlice::default(), peer_kind, false);
                }
                // A reload of the open chat keeps showing what it has until the page is there.
                let switching = switching || self.pending_open.is_some_and(|p| p.switching);
                self.pending_open = Some(PendingOpen {
                    around_id,
                    peer_kind,
                    switching,
                });
            }
        }
    }

    /// `true` while the first page of the open chat is loading (`HistoryWidget::_firstLoadRequest`).
    #[must_use]
    pub const fn is_loading_peer(&self) -> bool {
        self.pending_open.is_some()
    }

    /// Asks again for the page [`Self::load_peer`] is waiting for and applies it once it is
    /// there. Called every frame; the backend answers from its request state without waiting.
    pub fn poll_pending_open(&mut self, backend: &dyn HistoryBackend) {
        let Some(pending) = self.pending_open else {
            return;
        };
        if self.peer_id.is_zero() {
            self.pending_open = None;
            return;
        }
        match self.page(
            self.peer_id,
            PageAt::Around(pending.around_id),
            OPEN_PAGE_BEFORE,
            OPEN_PAGE_AFTER,
            backend,
        ) {
            Loadable::Ready(slice) => {
                self.pending_open = None;
                self.finish_load_peer(
                    self.peer_id,
                    pending.around_id,
                    slice,
                    backend,
                    pending.peer_kind,
                    pending.switching,
                );
            }
            Loadable::Failed => {
                self.pending_open = None;
                self.jump_when_loaded = None;
            }
            Loadable::Loading => {}
        }
    }

    /// Goes on with the jump that waits for its page. Called every frame, like
    /// [`Self::poll_pending_open`].
    pub fn poll_pending_jump(&mut self, backend: &dyn HistoryBackend) {
        if let Some((msg_id, peer_kind)) = self.pending_jump {
            self.jump_to_message(msg_id, backend, peer_kind, self.last_now_ms);
        }
    }

    fn finish_load_peer(
        &mut self,
        peer_id: PeerId,
        around_id: MsgId,
        slice: HistorySlice,
        backend: &dyn HistoryBackend,
        peer_kind: PeerKind,
        switching: bool,
    ) {
        self.media_runtime.enter_peer(peer_id);
        let mut later = HashSet::with_capacity(slice.messages.len());
        for msg in &slice.messages {
            if media_feeds_audio_playlist(msg) {
                self.request_media_descriptor(peer_id, msg.id, backend);
            } else {
                later.insert(msg.id);
            }
        }
        // The first page of a chat opened while it loaded counts as the switch to that chat
        // (its scroll goes to the unread bar or the bottom, `countInitialScrollTop`).
        self.apply_slice_opening(
            peer_id,
            slice,
            peer_kind,
            around_id == MsgId::SHOW_AT_END,
            switching,
        );
        self.media_backlog = later;
        if let Some(msg_id) = self.jump_when_loaded.take() {
            if self.index_of(msg_id).is_some() {
                self.jump_to_message(msg_id, backend, peer_kind, self.last_now_ms);
            } else {
                self.jump_missed = true;
            }
        }
    }

    /// Asks `backend` for the inline media of `msg_id` (which also starts its automatic
    /// download, `PhotoMedia::automaticLoad`) and registers what it returns.
    pub fn request_media_descriptor(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        backend: &dyn HistoryBackend,
    ) {
        if let Some(desc) = self.media_of(peer_id, msg_id, backend) {
            self.media_runtime.register_descriptor(msg_id, desc);
            self.media_watch.dirty = true;
        }
        // Each tile of an album is painted under its own id (`GroupedMedia` parts), so each
        // asks for its own picture.
        let tile_ids: Vec<MsgId> = match self
            .index_of(msg_id)
            .and_then(|i| self.messages[i].media.as_ref())
        {
            Some(HistoryMedia::Album(items)) => items
                .iter()
                .map(|item| item.msg_id)
                .filter(|&id| id != msg_id)
                .collect(),
            _ => return,
        };
        for id in tile_ids {
            if let Some(desc) = self.media_of(peer_id, id, backend) {
                self.media_runtime.register_descriptor(id, desc);
                self.media_watch.dirty = true;
            }
        }
    }

    /// Asks `backend` for the inline media of `messages`, for the slices that enter the list
    /// after the chat opened: older / newer preloads and jumps (`HistoryView::Photo` creates its
    /// media view when the element is created, whichever slice brought it).
    fn register_media_descriptors(
        &mut self,
        peer_id: PeerId,
        messages: &[HistoryMessage],
        backend: &dyn HistoryBackend,
    ) {
        for msg in messages {
            self.request_media_descriptor(peer_id, msg.id, backend);
        }
    }

    /// Asks for the inline media `load_peer` left for later: every backlog message within one
    /// viewport of the visible range now (before it is painted), then a few more per frame,
    /// walking outward from the viewport, until the whole slice has been asked for.
    fn request_backlog_media(
        &mut self,
        ctx: &egui::Context,
        vis_top: i32,
        vis_bottom: i32,
        backend: &dyn HistoryBackend,
    ) {
        if self.media_backlog.is_empty() {
            return;
        }
        let reach = (vis_bottom - vis_top).max(400);
        let near = self
            .list
            .visible_items_top_to_bottom((vis_top - reach).max(0), vis_bottom + reach);
        let (Some(first), Some(last)) =
            (near.first().map(|v| v.index), near.last().map(|v| v.index))
        else {
            // Nothing is loaded: the backlog is about messages that left the list.
            self.media_backlog.clear();
            return;
        };
        for index in first..=last {
            let Some(id) = self.messages.get(index).map(|m| m.id) else {
                break;
            };
            if self.media_backlog.remove(&id) {
                self.request_media_descriptor(self.peer_id, id, backend);
            }
        }

        let started = Instant::now();
        let mut asked = 0usize;
        let (mut above, mut below) = (first, last + 1);
        let mut take_above = true;
        while !self.media_backlog.is_empty()
            && asked < MEDIA_BACKLOG_MAX_PER_FRAME
            && (asked == 0 || started.elapsed() < MEDIA_BACKLOG_BUDGET)
        {
            let len = self.messages.len();
            let index = if above > 0 && (take_above || below >= len) {
                above -= 1;
                above
            } else if below < len {
                below += 1;
                below - 1
            } else {
                // Walked the whole list: what is left is no longer loaded.
                self.media_backlog.clear();
                break;
            };
            take_above = !take_above;
            let id = self.messages[index].id;
            if self.media_backlog.remove(&id) {
                self.request_media_descriptor(self.peer_id, id, backend);
                asked += 1;
            }
        }
        if !self.media_backlog.is_empty() {
            ctx.request_repaint();
        }
    }

    /// Replaces loaded messages with `slice` and rebuilds `HistoryList` metadata + estimated heights.
    pub fn apply_slice(
        &mut self,
        peer_id: PeerId,
        slice: HistorySlice,
        peer_kind: PeerKind,
        scroll_to_bottom: bool,
    ) {
        let switching = self.peer_id != peer_id;
        self.apply_slice_opening(peer_id, slice, peer_kind, scroll_to_bottom, switching);
    }

    /// The chat was left: its posts count again when it is opened anew
    /// (`MainWidget::showHistory`, `ViewsManager::removeIncremented`).
    pub(crate) fn count_posts_again(&mut self) {
        self.posts_counted = (None, Vec::new());
    }

    /// [`Self::apply_slice`] that may treat the slice as the switch to `peer_id` even when the
    /// view already shows that (still empty) chat while its first page loaded.
    fn apply_slice_opening(
        &mut self,
        peer_id: PeerId,
        slice: HistorySlice,
        peer_kind: PeerKind,
        scroll_to_bottom: bool,
        switching_peer: bool,
    ) {
        // A new page of the open chat (a reload) keeps the message at the top of the view where
        // it is, like `HistoryWidget` keeps `scrollTopItem` (TGB-2952).
        let reload_anchor = if switching_peer || scroll_to_bottom || self.pending_scroll_to_bottom {
            tg_history::ScrollTopState::default()
        } else {
            self.current_scroll_state()
        };
        self.peer_id = peer_id;
        self.messages = slice.messages;
        self.unread_count = slice.unread_count;
        self.delete_collapse.clear();
        self.layout_cache.clear();
        self.albums.clear();
        // A backlog belongs to the slice `load_peer` applied; it sets its own after this call.
        self.media_backlog.clear();
        self.media_watch.dirty = true;
        if switching_peer {
            self.count_posts_again();
            // `Data::Session::hideShownSpoilers`: another chat hides revealed spoilers again.
            self.text_states.clear();
            self.list.selection.clear();
            self.highlighter.clear();
            self.context_menu.close();
            self.context_menu_msg = None;
            self.context_menu_engagement = None;
            self.scroll_offset_y = 0.0;
            self.emoji_interactions.clear();
            self.last_bubble_anchors.clear();
            self.files_looked_at.clear();
            self.last_inbox_read_sent = MsgId(0);
            self.read_metrics =
                Some(tg_app_core::core_types::read_metrics::ReadMetricsTracker::new(peer_id));
        }

        if slice.unread_count == 0 {
            if let Some(max_loaded) = self
                .messages
                .iter()
                .map(|m| m.id)
                .filter(|id| id.0 > 0)
                .max()
            {
                self.last_inbox_read_sent = self.last_inbox_read_sent.max(max_loaded);
            }
        } else if let Some(first_unread) = slice.first_unread_id {
            self.expect_unread_from(first_unread);
        }

        let is_group = matches!(peer_kind, PeerKind::Group);
        let items: Vec<HistoryListItem> = self
            .messages
            .iter()
            .map(|m| build_list_item(m, is_group, self.large_emoji, self.layout_wide))
            .collect();

        self.list.loaded_at_top = slice.loaded_at_top;
        self.list.loaded_at_bottom = slice.loaded_at_bottom;
        self.list.set_items(items);
        self.refresh_albums();

        let unread_idx = slice.first_unread_id.and_then(|uid| self.index_of(uid));
        self.list.set_unread_bar(unread_idx);
        self.update_date_and_unread_heights();
        self.media_runtime
            .sync_peer_audio_tracks(peer_id, &self.messages);

        // `HistoryWidget::countInitialScrollTop`: a chat opened at its unread messages starts at
        // the "Unread messages" bar; every other open starts at the bottom.
        self.pending_scroll_to_unread_bar =
            switching_peer && !scroll_to_bottom && unread_idx.is_some();
        if scroll_to_bottom || (switching_peer && !self.pending_scroll_to_unread_bar) {
            self.pending_scroll_to_bottom = true;
        } else if self.pending_scroll_to_unread_bar {
            self.pending_scroll_to_bottom = false;
        } else {
            self.restore_scroll_state(reload_anchor);
        }
    }

    /// Everything below `first_unread` is read.
    pub(super) fn expect_unread_from(&mut self, first_unread: MsgId) {
        let read = MsgId(first_unread.0 - 1);
        if first_unread.is_old_part() && self.last_inbox_read_sent == MsgId(0) {
            // The unread messages begin in the older part: nothing of this chat is read yet.
            self.last_inbox_read_sent = read;
        } else if first_unread.0 > 1 {
            self.last_inbox_read_sent = self.last_inbox_read_sent.max(read);
        }
    }

    /// The message at the top of the view, for a reload that should keep it in place.
    #[must_use]
    pub fn top_visible_message(&self) -> Option<MsgId> {
        let state = self.current_scroll_state();
        tg_history::is_message_position_valid(state.item)
            .then_some(MsgId(state.item.full_id.msg.0 as i32))
    }

    /// Removes the `"Unread messages"` divider bar and invalidates the cached layout of the item
    /// that carried it, matching tdesktop's `History::destroyUnreadBar`.
    fn clear_unread_bar(&mut self) {
        if let Some(bar_idx) = self.list.unread_bar_index {
            if let Some(msg) = self.messages.get(bar_idx) {
                self.layout_cache.remove(&msg.id);
            }
            self.list.set_unread_bar(None);
            self.update_date_and_unread_heights();
        }
    }

    /// The row above `index` gets another neighbour: its tail and corners change. That is the
    /// album when its hidden parts are above (`Element::previousDisplayedInBlocks`).
    fn forget_layout_above(&mut self, index: usize) {
        if let Some(last) = index.checked_sub(1)
            && let Some(msg) = self.messages.get(self.list.displayed_index(last))
        {
            self.layout_cache.remove(&msg.id);
        }
    }

    /// Appends a newly sent/received message to the bottom if loaded at bottom.
    pub fn append_message(&mut self, msg: HistoryMessage, peer_kind: PeerKind) {
        if !self.list.loaded_at_bottom && !self.messages.is_empty() {
            return;
        }
        if self.index_of(msg.id).is_some() {
            self.update_message_in_place(msg);
            return;
        }
        if msg.outgoing {
            // Matches tdesktop `History::addNewMessage` (`history.cpp:1708`).
            self.clear_unread_bar();
        }
        self.list.loaded_at_bottom = true;
        self.forget_layout_above(self.messages.len());
        let is_group = matches!(peer_kind, PeerKind::Group);
        let item = build_list_item(&msg, is_group, self.large_emoji, self.layout_wide);
        if !self.scrolled_up {
            self.revealed.add(msg.id);
        }
        self.messages.push(msg);
        self.list.push_back(item);
        self.update_date_and_unread_heights();
        self.media_runtime
            .sync_peer_audio_tracks(self.peer_id, &self.messages);
        self.pending_scroll_to_bottom = true;
    }

    /// Applies a live-arrived message (`updateNewMessage` / `updateNewChannelMessage` /
    /// `updateShortMessage` / `updateShortChatMessage`) into the already-open history list,
    /// matching tdesktop's `History::addNewMessage` + `HistoryWidget::newItemAdded`.
    ///
    /// Deduplicates existing IDs in place, keeps the user's scroll position when scrolled up,
    /// and auto-scrolls to bottom only when already at bottom (or for outgoing messages).
    /// Returns `true` when the message is in the list afterwards.
    pub fn apply_live_added_message(&mut self, msg: HistoryMessage, peer_kind: PeerKind) -> bool {
        if self.index_of(msg.id).is_some() {
            self.update_message_in_place(msg);
            return true;
        }
        let is_outgoing = msg.outgoing;
        let is_unread_incoming = (!msg.outgoing || msg.is_post) && !msg.is_read;

        // If viewing an older jumped-to slice not loaded at bottom, do not splice a gap into
        // the middle of the list; only update the unread badge counter on the bottom FAB.
        if !self.list.loaded_at_bottom && !self.messages.is_empty() {
            if is_unread_incoming {
                self.unread_count = self.unread_count.saturating_add(1);
            }
            return false;
        }

        // The first page did not come yet: it brings the message, and one alone would look like all
        // there is (`History::addNewToLastBlock` needs `loadedAtBottom`).
        if self.first_page_missing() && msg.id.is_regular() {
            return false;
        }

        self.list.loaded_at_bottom = true;
        let was_at_bottom = !self.scrolled_up;
        let is_group = matches!(peer_kind, PeerKind::Group);
        // A local message (being sent) always goes to the bottom, like any message newer than
        // the last one; tdesktop keeps local messages after the server ones they follow.
        let goes_last = msg.id.is_local()
            || self
                .messages
                .iter()
                .rev()
                .find(|m| m.id.is_regular())
                .is_none_or(|last_server| msg.id > last_server.id);
        // The session stores a history page through `Session::insert_message`, which announces
        // each of its messages as a new one. A message older than the loaded range belongs to
        // such a page: the preload hands the page out and prepends it with the scroll anchor
        // kept (`HistoryWidget::addMessagesToFront`). Splicing it in here would push the view
        // down by the page's height and leave a gap in the loaded range (TGB-2952).
        if !goes_last
            && !self.list.loaded_at_top
            && self
                .messages
                .iter()
                .find(|m| m.id.is_regular())
                .is_some_and(|first_server| msg.id < first_server.id)
        {
            return false;
        }
        // A message that lands above the view keeps what is on screen in place
        // (`ListWidget::rememberScrollAnchor` / `HistoryWidget::updateHistoryGeometry`).
        let keep_anchor = !goes_last && !was_at_bottom && !is_outgoing;
        let anchor = if keep_anchor {
            self.current_scroll_state()
        } else {
            tg_history::ScrollTopState::default()
        };
        let inserted_idx = if goes_last {
            self.forget_layout_above(self.messages.len());
            let item = build_list_item(&msg, is_group, self.large_emoji, self.layout_wide);
            let idx = self.messages.len();
            self.messages.push(msg);
            self.list.push_back(item);
            idx
        } else {
            // Before the first newer server message; local messages and drafts at the bottom
            // are not in id order, so this is a scan rather than a binary search.
            let idx = self
                .messages
                .iter()
                .position(|m| m.id.is_regular() && m.id > msg.id)
                .unwrap_or(self.messages.len());
            self.forget_layout_above(idx);
            if let Some(next_msg) = self.messages.get(idx) {
                self.layout_cache.remove(&next_msg.id);
            }
            self.insert_at(idx, msg, is_group);
            idx
        };
        if was_at_bottom && inserted_idx + 1 == self.messages.len() {
            self.revealed.add(self.messages[inserted_idx].id);
        }

        if is_outgoing || (was_at_bottom && is_unread_incoming) {
            // Matches tdesktop `History::addNewMessage` (`history.cpp:1708`) and
            // `HistoryWidget::newItemAdded` (`history_widget.cpp:4726`).
            self.clear_unread_bar();
        } else if !was_at_bottom && is_unread_incoming && self.list.unread_bar_index.is_none() {
            self.list.set_unread_bar(Some(inserted_idx));
        }
        // Each unread arrival counts (`History::addNewMessage`, `history.cpp:1717-1723`); the
        // session's own count replaces this one with the `UnreadChanged` that follows.
        if is_unread_incoming {
            self.unread_count = self.unread_count.saturating_add(1);
        }
        if (was_at_bottom || is_outgoing) && self.messages.len() > MAX_LOADED_AT_BOTTOM {
            self.unload_oldest_messages(KEEP_LOADED_AFTER_UNLOAD);
        }

        self.update_date_and_unread_heights();
        self.media_runtime
            .sync_peer_audio_tracks(self.peer_id, &self.messages);

        if was_at_bottom || is_outgoing {
            self.pending_scroll_to_bottom = true;
        } else if keep_anchor {
            self.restore_scroll_state(anchor);
        }
        true
    }

    /// Puts `msg` before the message `idx`. The other items keep their measured heights; only the
    /// new one is estimated.
    fn insert_at(&mut self, idx: usize, msg: HistoryMessage, is_group: bool) {
        let prev_unread_bar = self
            .list
            .unread_bar_index
            .map(|u| if u >= idx { u + 1 } else { u });
        let mut items = self.list.items().to_vec();
        items.insert(
            idx,
            build_list_item(&msg, is_group, self.large_emoji, self.layout_wide),
        );
        self.messages.insert(idx, msg);
        self.list.set_items(items);
        self.list.set_unread_bar(prev_unread_bar);
    }

    /// Whether text or messages are selected.
    pub(crate) fn has_selection(&self) -> bool {
        !self.list.selection.is_empty()
    }

    /// How far a page key moves the messages.
    pub(crate) const fn page_height(&self) -> f32 {
        self.last_viewport_h
    }

    /// Moves the messages by `delta` points, down when it is positive.
    pub(crate) fn scroll_by(&mut self, delta: f32) {
        let end = (self.list.total_height() as f32 - self.last_viewport_h).max(0.0);
        self.pending_scroll_y = Some((self.effective_scroll_top() + delta).clamp(0.0, end));
    }

    /// Where the next frame starts drawing: a scroll target already asked for, else the
    /// offset the last frame ended with.
    fn effective_scroll_top(&self) -> f32 {
        self.pending_scroll_y.unwrap_or(self.scroll_offset_y)
    }

    /// The message at the top of the view and how far into it the view starts
    /// (`ListWidget::countScrollState`); empty at the bottom of a chat loaded to its end.
    fn current_scroll_state(&self) -> tg_history::ScrollTopState {
        let top = self.effective_scroll_top();
        let vis_top = top.round() as i32;
        let vis_bot = (top + self.last_viewport_h).round() as i32;
        self.list.count_scroll_state(vis_top, vis_bot)
    }

    /// The anchor for rows measured this frame: the first row that starts at or below the top
    /// of the view. The row cut by the top edge may itself have just been measured (an
    /// estimate replaced by its real height); anchoring on it would keep its top still and
    /// push everything on screen down by its growth. Uses the positions from before the
    /// measured heights are laid out.
    fn anchor_below_top(&self, vis_top: i32, vis_bottom: i32) -> tg_history::ScrollTopState {
        let items = self.list.items();
        let items_top = self.list.items_top();
        let index = items.partition_point(|item| items_top + item.y < vis_top);
        match items.get(index) {
            Some(item) if items_top + item.y < vis_bottom && !item.attach_meta.is_sponsored => {
                tg_history::ScrollTopState {
                    item: item.position,
                    shift: vis_top - (items_top + item.y),
                }
            }
            _ => self.list.count_scroll_state(vis_top, vis_bottom),
        }
    }

    /// Scrolls so the message of `state` is where it was (`ListWidget::restoreScrollState`).
    /// Returns `false` when `state` names no message or the message is gone.
    fn restore_scroll_state(&mut self, state: tg_history::ScrollTopState) -> bool {
        if !tg_history::is_message_position_valid(state.item) {
            return false;
        }
        self.list.scroll_top_state = state;
        let Some(restored) = self.list.restore_scroll_top() else {
            return false;
        };
        self.scroll_offset_y = restored as f32;
        self.pending_scroll_y = Some(restored as f32);
        true
    }

    /// Drops the oldest loaded messages down to the newest `keep` while the chat sits at the
    /// bottom, so a busy chat left open, or one scrolled far up and brought back down, holds
    /// about what it held when it was opened and the scroll bar is sized from that (owner,
    /// TGB-2952; tdesktop drops a history's blocks with `History::clear(ClearType::Unload)`).
    /// Scrolling up pages them in again from the backend. The kept messages keep their
    /// measured heights.
    fn unload_oldest_messages(&mut self, keep: usize) {
        let Some(drop_count) = self.messages.len().checked_sub(keep) else {
            return;
        };
        if drop_count == 0 {
            return;
        }
        let dropped_height = self.list.items().get(drop_count).map_or(0, |item| item.y);
        self.delete_collapse.shift(-dropped_height);
        let dropped: HashSet<MsgId> = self.messages.drain(..drop_count).map(|m| m.id).collect();
        for id in &dropped {
            self.layout_cache.remove(id);
            self.last_painted_bubble_rects.remove(id);
            self.media_backlog.remove(id);
        }
        // The new first message may now show its date above it.
        if let Some(first) = self.messages.first() {
            self.layout_cache.remove(&first.id);
        }
        let unread_bar = self
            .list
            .unread_bar_index
            .and_then(|u| u.checked_sub(drop_count));
        let items = self.list.items()[drop_count..].to_vec();
        self.list.set_items(items);
        self.list.set_unread_bar(unread_bar);
        self.list
            .selection
            .selected_items
            .retain(|id| !dropped.contains(&MsgId(id.msg.0 as i32)));
        self.list.loaded_at_top = false;
        self.list.scroll_top_state = tg_history::ScrollTopState::default();
        self.update_date_and_unread_heights();
        self.media_runtime
            .sync_peer_audio_tracks(self.peer_id, &self.messages);
    }

    /// Marks loaded outgoing messages up to `max_id` as read (`updateReadHistoryOutbox` /
    /// `updateReadChannelOutbox`), refreshing their checkmark glyphs without re-opening.
    pub fn mark_outbox_read_up_to(&mut self, max_id: MsgId) {
        for msg in &mut self.messages {
            if msg.outgoing && msg.id.0 > 0 && msg.id <= max_id && !msg.is_read {
                msg.is_read = true;
                self.layout_cache.remove(&msg.id);
            }
        }
        self.refresh_albums();
    }

    /// Sets whether the user can see the chat (`MainWindow::markingAsRead`, computed by the window
    /// with [`crate::history::marking_read::window_marking_as_read`]). While `false`, shown
    /// messages and reactions are not marked read.
    pub fn set_marking_as_read(&mut self, marking: bool) {
        self.marking_as_read = marking;
    }

    /// Whether a live-host overlay covers the chat.
    #[must_use]
    pub const fn is_host_overlay_open(&self) -> bool {
        self.host_overlay_open
    }

    /// Tells the widget that a live-host overlay covers the chat, so nothing is marked read.
    pub fn set_host_overlay_open(&mut self, open: bool) {
        self.host_overlay_open = open;
    }

    /// Returns `true` when shown messages may be marked read this frame (focus excluded).
    #[must_use]
    pub const fn is_marking_as_read(&self) -> bool {
        self.marking_as_read && !self.host_overlay_open
    }

    /// Whether a message that arrives now is seen at once: the list is at its end and somebody
    /// looks at it (`HistoryWidget::newItemAdded`, `markingMessagesRead`).
    #[must_use]
    pub fn reads_new_messages(&self) -> bool {
        self.is_marking_as_read() && (self.pending_scroll_to_bottom || self.is_at_history_bottom())
    }

    /// Synchronizes unread counter and inbox read watermark from a live `HistoryUpdated` event.
    ///
    /// Matches tdesktop's `History::inboxRead` (`history.cpp:2286-2304`): updating the unread
    /// counter does not destroy an existing `"Unread messages"` divider bar in an open chat.
    pub fn apply_unread_state(&mut self, unread_count: u32, inbox_read_till: MsgId) {
        self.unread_count = unread_count;
        if inbox_read_till.0 > 0 {
            self.last_inbox_read_sent = self.last_inbox_read_sent.max(inbox_read_till);
        }
    }

    /// Puts the sent version of local message `local_id` in its place (the position, height and
    /// unread bar stay), like tdesktop's `HistoryItem::setRealId`. When the sent message is
    /// already listed (a reload brought it), the local one is removed instead. Returns `true`
    /// when the local message was listed.
    pub fn replace_local_message(
        &mut self,
        local_id: MsgId,
        sent: HistoryMessage,
        peer_kind: PeerKind,
    ) -> bool {
        let Some(index) = self.index_of(local_id) else {
            self.update_message_in_place(sent);
            return false;
        };
        if sent.id != local_id && self.index_of(sent.id).is_some() {
            self.remove_messages(&[local_id], peer_kind);
            self.update_message_in_place(sent);
            return true;
        }
        self.layout_cache.remove(&local_id);
        self.media_backlog.remove(&local_id);
        self.media_watch.dirty = true;
        let is_group = matches!(peer_kind, PeerKind::Group);
        let fresh = build_list_item(&sent, is_group, self.large_emoji, self.layout_wide);
        if let Some(slot) = self.list.items_mut().get_mut(index) {
            *slot = HistoryListItem {
                y: slot.y,
                height: slot.height,
                has_unread_bar: slot.has_unread_bar,
                displayed_date_height: slot.displayed_date_height,
                ..fresh
            };
        }
        self.revealed.replace(local_id, sent.id);
        if let Some(anchor) = self.last_bubble_anchors.remove(&local_id) {
            self.last_bubble_anchors.insert(sent.id, anchor);
        }
        let local_full = to_hist_full(FullMsgId {
            peer: self.peer_id,
            msg: local_id,
        });
        let sent_full = to_hist_full(FullMsgId {
            peer: self.peer_id,
            msg: sent.id,
        });
        for selected in &mut self.list.selection.selected_items {
            if *selected == local_full {
                *selected = sent_full;
            }
        }
        self.messages[index] = sent;
        self.refresh_albums();
        self.list.recount_attachments();
        self.list.relayout_positions();
        true
    }

    /// Shows local message `local_id` as failed (`HistoryItem::sendFailed`): it keeps the clock
    /// (`BottomInfo`, `Flag::Sending`) and stays in the list.
    pub fn mark_local_message_failed(&mut self, local_id: MsgId) -> bool {
        let Some(index) = self.index_of(local_id) else {
            return false;
        };
        let msg = &mut self.messages[index];
        msg.is_sending = true;
        msg.extra.send_failed = true;
        self.layout_cache.remove(&local_id);
        self.refresh_albums();
        true
    }

    /// Updates an edited or reaction-changed message in place and invalidates its cached layout.
    pub fn update_message_in_place(&mut self, updated: HistoryMessage) {
        if let Some(index) = self.index_of(updated.id) {
            self.layout_cache.remove(&updated.id);
            self.media_watch.dirty = true;
            self.messages[index] = updated;
            self.refresh_albums();
        }
    }

    /// Removes deleted messages and recomputes attachment/positions.
    pub fn remove_messages(&mut self, msg_ids: &[MsgId], peer_kind: PeerKind) {
        self.reply_returns.retain(|id| !msg_ids.contains(id));
        let before_len = self.messages.len();
        self.messages.retain(|m| !msg_ids.contains(&m.id));
        if self.messages.len() == before_len {
            return;
        }
        for id in msg_ids {
            self.layout_cache.remove(id);
            self.media_backlog.remove(id);
        }
        self.media_runtime
            .stop_deleted(msg_ids, self.is_scheduled());
        let is_group = matches!(peer_kind, PeerKind::Group);
        let items: Vec<HistoryListItem> = self
            .messages
            .iter()
            .map(|m| build_list_item(m, is_group, self.large_emoji, self.layout_wide))
            .collect();
        self.list.set_items(items);
        self.list
            .selection
            .selected_items
            .retain(|id| !msg_ids.contains(&MsgId(id.msg.0 as i32)));
        self.update_date_and_unread_heights();
    }

    /// Removes deleted messages leaving holes that close smoothly (TGB-3011,
    /// `ThanosEffectController::captureOnRemoval` and `flushRemovals`). Regular messages not
    /// below the view leave a hole; local, service and lower ones go at once.
    pub fn remove_messages_collapsing(
        &mut self,
        msg_ids: &[MsgId],
        peer_kind: PeerKind,
        now_ms: f64,
    ) {
        let view_top = self.effective_scroll_top();
        let view_bottom = view_top + self.last_viewport_h;
        let removals: Vec<Removal> = self
            .messages
            .iter()
            .enumerate()
            .filter(|(_, m)| msg_ids.contains(&m.id))
            .filter_map(|(index, m)| {
                let item = self.list.items().get(index)?;
                let below = self.list.visual_item_top(index) as f32 >= view_bottom;
                // An album that loses a part stays: its bubble only gets another shape.
                let goes = self
                    .albums
                    .ids_with(m.id)
                    .iter()
                    .all(|id| msg_ids.contains(id));
                Some(Removal {
                    top: item.y,
                    height: if goes { item.height } else { 0 },
                    animated: goes && m.id.is_regular() && !m.is_service() && !below,
                })
            })
            .collect();
        if removals.is_empty() {
            self.reply_returns.retain(|id| !msg_ids.contains(id));
            return;
        }
        if removals.iter().any(|r| r.animated) {
            self.delete_collapse
                .note_scroll_baseline(view_top, self.is_at_history_bottom());
        }
        // An album that lost a part above the view gets another height without an animation.
        let anchor = (!self.is_at_history_bottom() && !removals.iter().any(|r| r.animated))
            .then(|| self.surviving_anchor(|id| !msg_ids.contains(&id)));
        let before = self.list.items_height();
        self.remove_messages(msg_ids, peer_kind);
        if let Some(anchor) = anchor {
            self.restore_scroll_state(anchor);
        }
        let left = before - self.list.items_height();
        self.delete_collapse.flush(&removals, left, now_ms);
        self.list
            .set_collapse_gaps(self.delete_collapse.render_gaps());
    }

    /// The userpics on screen whose messages are all in `ids`: they go together with them. One
    /// that stays beside another message of the same person does not.
    #[must_use]
    pub fn userpics_leaving_with(&self, ids: &[MsgId]) -> Vec<Rect> {
        let leaves = |&&(of, _): &&(MsgId, Rect)| {
            let Some(at) = self.messages.iter().position(|m| m.id == of) else {
                return false;
            };
            // The messages it stands beside: the row of those joined to the one it belongs to.
            let items = self.list.items();
            let joined = |index: usize| {
                let item = items.get(index);
                item.is_some_and(|item| item.attach_state.attached_to_previous)
            };
            let first = (0..=at).rev().find(|&i| !joined(i)).unwrap_or(0);
            let more = (at + 1..self.messages.len()).take_while(|&i| joined(i));
            let last = more.last().unwrap_or(at);
            self.messages[first..=last]
                .iter()
                .all(|m| ids.contains(&m.id))
        };
        self.painted_userpics
            .iter()
            .filter(leaves)
            .map(|&(_, rect)| rect)
            .collect()
    }

    /// Corner radii of message `msg_id`'s bubble as laid out (square for media without one).
    #[must_use]
    pub fn bubble_corners(&self, msg_id: MsgId) -> CornerRadius {
        // A video message is a circle: the wallpaper around it stays.
        let round = |m: &&HistoryMessage| matches!(m.media, Some(HistoryMedia::RoundVideo(_)));
        let of = self.messages.iter().find(|m| m.id == msg_id);
        if let Some(rect) = of
            .filter(round)
            .and_then(|_| self.last_painted_bubble_rect(msg_id))
        {
            return CornerRadius::same((rect.width() / 2.0).min(255.0) as u8);
        }
        match self.layout_cache.get(&msg_id).map(|cached| &cached.layout) {
            Some(CachedItemLayout::Message(layout)) if layout.has_bubble => {
                crate::history::media::bubble_rounding_to_egui(layout.bubble_rounding)
            }
            _ => CornerRadius::ZERO,
        }
    }

    /// Loads the slice before the first loaded message (`HistoryList::check_preload` top) and
    /// prepends it, starting the media of its messages.
    pub fn load_older_slice(&mut self, backend: &dyn HistoryBackend, peer_kind: PeerKind) {
        let is_line = |m: &&HistoryMessage| m.id == MsgId::JOINED_LINE;
        let Some(first) = self.messages.iter().find(|m| !is_line(m)) else {
            return;
        };
        // While the page is requested the list stays as it is; the preload check asks again on
        // a later frame (the backend wakes the UI when the page lands).
        let Some(older) = self
            .page(self.peer_id, PageAt::Before(first.id), 40, 0, backend)
            .ready()
        else {
            return;
        };
        self.register_media_descriptors(self.peer_id, &older.messages, backend);
        self.prepend_older_slice(older, peer_kind);
    }

    /// The chat goes on above the first loaded message after all
    /// (`HistoryInner::notifyMigrateUpdated`): the preload asks for it.
    pub fn older_messages_found(&mut self) {
        if !self.messages.first().is_some_and(|m| m.id.is_old_part()) {
            self.list.loaded_at_top = false;
        }
    }

    /// Loads the slice after the last loaded message (`HistoryList::check_preload` bottom) and
    /// appends it, starting the media of its messages.
    pub fn load_newer_slice(&mut self, backend: &dyn HistoryBackend, peer_kind: PeerKind) {
        let Some(last) = self.messages.last() else {
            return;
        };
        let Some(newer) = self
            .page(self.peer_id, PageAt::After(last.id), 0, 40, backend)
            .ready()
        else {
            return;
        };
        self.register_media_descriptors(self.peer_id, &newer.messages, backend);
        self.append_newer_slice(newer, peer_kind);
    }

    /// Prepends older messages while keeping the user's viewport anchored to the exact same message!
    pub fn prepend_older_slice(&mut self, older: HistorySlice, peer_kind: PeerKind) {
        // An empty page reaches the top only when the backend says so: a page that failed to
        // load is empty too, and taking it for the top would hide the rest of the history
        // (TGB-3176). The backend waits before it asks the server again.
        if older.messages.is_empty() {
            self.list.loaded_at_top = older.loaded_at_top;
            return;
        }
        let vis_bot = (self.effective_scroll_top() + self.last_viewport_h).round() as i32;
        let was_at_bottom = self.is_at_loaded_bottom(vis_bot);
        let anchor = self.anchor_below_split_album(&older.messages);

        let is_group = matches!(peer_kind, PeerKind::Group);
        let older_items: Vec<HistoryListItem> = older
            .messages
            .iter()
            .map(|m| build_list_item(m, is_group, self.large_emoji, self.layout_wide))
            .collect();

        if let Some(prev_first) = self.messages.first() {
            self.layout_cache.remove(&prev_first.id);
        }
        let mut merged = older.messages;
        merged.append(&mut self.messages);
        self.messages = merged;
        self.list.loaded_at_top = older.loaded_at_top;
        let added = older_items.len();
        self.list.prepend_older(older_items);
        self.update_date_and_unread_heights();
        self.delete_collapse
            .shift(self.list.items().get(added).map_or(0, |item| item.y));

        // A view at the newest message stays there while older messages fill in above
        // (`HistoryWidget::updateHistoryGeometry` keeps `wasAtBottom` at the new bottom); a chat
        // opened with only its top message loaded otherwise drifts up as each page arrives.
        if was_at_bottom {
            self.pending_scroll_to_bottom = true;
        } else {
            self.restore_scroll_state(anchor);
        }
    }

    /// [`Self::current_scroll_state`] for a page above the first message. A page can end inside an
    /// album: its rest, on screen now, is drawn by a message of the page then, so what is below
    /// the album keeps its place.
    fn anchor_below_split_album(&self, older: &[HistoryMessage]) -> tg_history::ScrollTopState {
        let state = self.current_scroll_state();
        let album = self.messages.first().and_then(|m| m.extra.grouped_id);
        if album.is_none() || older.last().and_then(|m| m.extra.grouped_id) != album {
            return state;
        }
        let rest = self
            .messages
            .iter()
            .take_while(|m| m.extra.grouped_id == album)
            .count();
        let in_album = self
            .list
            .find_nearest_item(state.item)
            .is_some_and(|index| index < rest);
        match self.list.items().get(rest).filter(|_| in_album) {
            Some(below) => tg_history::ScrollTopState {
                item: below.position,
                shift: self.effective_scroll_top().round() as i32
                    - (self.list.items_top() + below.y),
            },
            None => state,
        }
    }

    /// Lifts the painted rows by `px` above their place: the list stretched past its bottom
    /// (`Ui::ElasticScroll` real overscroll plus `setContentBottomInset`). `0.0` at rest.
    pub fn set_bottom_stretch(&mut self, px: f32) {
        self.bottom_stretch = px.max(0.0);
    }

    /// `true` when the last frame showed the very end of a history loaded to its newest message
    /// (`scrollTop() >= scrollTopMax()` with `History::loadedAtBottom`).
    #[must_use]
    pub fn is_at_history_bottom(&self) -> bool {
        let m = self.last_scroll_metrics;
        self.list.loaded_at_bottom
            && m.viewport_height > 0.0
            && m.offset + m.viewport_height + 2.0 >= m.content_height
    }

    /// `true` when `vis_bottom` reaches the end of a list that ends at the newest message.
    fn is_at_loaded_bottom(&self, vis_bottom: i32) -> bool {
        self.list.loaded_at_bottom && vis_bottom + 2 >= self.list.total_height()
    }

    /// Appends newer messages when scrolling downward in a jumped-to historical slice.
    pub fn append_newer_slice(&mut self, newer: HistorySlice, peer_kind: PeerKind) {
        // Like [`Self::prepend_older_slice`]: only the backend knows the bottom is reached.
        if newer.messages.is_empty() {
            self.list.loaded_at_bottom = newer.loaded_at_bottom;
            return;
        }
        self.forget_layout_above(self.messages.len());
        let is_group = matches!(peer_kind, PeerKind::Group);
        for msg in newer.messages {
            let item = build_list_item(&msg, is_group, self.large_emoji, self.layout_wide);
            self.messages.push(msg);
            self.list.push_back(item);
        }
        self.list.loaded_at_bottom = newer.loaded_at_bottom;
        self.update_date_and_unread_heights();
    }

    /// The plain clipboard text a copy of the current selection produces (empty when nothing is
    /// selected): see [`Self::selection_copy`].
    #[must_use]
    pub fn extract_selected_text(&self) -> String {
        self.selection_copy()
            .map(|copy| copy.clipboard)
            .unwrap_or_default()
    }

    /// Headless visible-range layout helper (also used by unit tests to verify 5,000+ message
    /// virtualization without requiring an active GPU/egui context).
    pub fn layout_visible_range_headless(
        &mut self,
        viewport_width: i32,
        visible_top: i32,
        visible_bottom: i32,
        is_chat_wide: bool,
        peer_kind: PeerKind,
    ) -> usize {
        if self.layout_width != viewport_width || self.layout_wide != is_chat_wide {
            self.layout_cache.clear();
            self.layout_width = viewport_width;
            if self.layout_wide != is_chat_wide {
                self.layout_wide = is_chat_wide;
                self.refresh_from_photos(matches!(peer_kind, PeerKind::Group));
            }
        }
        let fonts = FontMetrics::default();
        let overscan = ((visible_bottom - visible_top) / 2).max(200);
        let vis = self.list.visible_items_top_to_bottom(
            (visible_top - overscan).max(0),
            visible_bottom + overscan,
        );
        let mut laid_out = 0usize;
        let mut heights_changed = false;
        let show_sender_in_chat = matches!(peer_kind, PeerKind::Group);

        for v in &vis {
            let msg = &self.messages[v.index];
            if self.layout_cache.contains_key(&msg.id) {
                continue;
            }
            let item = &self.list.items()[v.index];
            let cached = compute_item_layout_headless(
                msg,
                item,
                viewport_width,
                is_chat_wide,
                show_sender_in_chat,
                &fonts,
                self.large_emoji,
            );
            let new_h = cached_layout_height(&cached);
            if self.list.items()[v.index].height != new_h {
                self.list.items_mut()[v.index].height = new_h;
                heights_changed = true;
            }
            self.layout_cache.insert(msg.id, CachedItem::new(cached, 0));
            laid_out += 1;
        }
        if heights_changed {
            self.list.relayout_positions();
        }
        self.last_frame_laid_out_count = laid_out;
        laid_out
    }

    /// Renders the scrollable virtualized message list inside `list_rect`.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        list_rect: Rect,
        peer: &HistoryPeerInfo,
        is_chat_wide: bool,
        search_filter: &str,
        colors: &HistoryColors,
        backend: &mut dyn HistoryBackend,
    ) -> Vec<InnerEvent> {
        let fallback_pal = Palette::for_mode(if colors.is_night {
            ThemeMode::Night
        } else {
            ThemeMode::Day
        });
        self.show_with_bots(
            ui,
            list_rect,
            peer,
            is_chat_wide,
            search_filter,
            colors,
            &fallback_pal,
            None,
            false,
            backend,
        )
    }

    /// Renders the scrollable virtualized message list with bot inline-keyboard context.
    #[allow(clippy::too_many_arguments)]
    pub fn show_with_bots(
        &mut self,
        ui: &mut Ui,
        list_rect: Rect,
        peer: &HistoryPeerInfo,
        is_chat_wide: bool,
        search_filter: &str,
        colors: &HistoryColors,
        palette: &Palette,
        bot_id: Option<tg_bots::stand_in::UserId>,
        bot_verified: bool,
        backend: &mut dyn HistoryBackend,
    ) -> Vec<InnerEvent> {
        let mut wallpaper_colors = colors_for_default_wallpaper(colors);
        adjust_service_bg(ui.ctx(), peer.summary.id, &mut wallpaper_colors);
        let colors = &wallpaper_colors;
        let mut events = Vec::new();
        let fonts = FontMetrics::default();
        let viewport_w = list_rect.width().round().max(240.0) as i32;
        let viewport_h = list_rect.height().max(80.0);
        self.last_viewport_h = viewport_h;

        let now_ms = (ui.ctx().input(|i| i.time) * 1000.0).max(0.0) as i64;
        self.last_now_ms = now_ms;
        // What today is, for the dates between the messages; they are painted again at midnight.
        let now_unix = backend
            .current_unix_time()
            .unwrap_or_else(|| i64::from(crate::history::DEFAULT_SECTION_NOW_UNIX) + now_ms / 1000);
        let midnight = tg_app_core::dates::secs_to_midnight(now_unix).cast_unsigned();
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(midnight));
        self.poll_pending_open(&*backend);
        self.poll_pending_jump(&*backend);
        self.take_animated_emoji();
        self.sync_transfers(&*backend);
        self.refresh_loading_media(ui.ctx(), &*backend, now_ms);
        self.assets.reply_previews.poll(ui.ctx(), &*backend, now_ms);
        self.highlighter.tick(now_ms);
        if self.highlighter.is_animating(now_ms) || self.inline_kb_state.loading_count() > 0 {
            ui.ctx().request_repaint();
        }

        // `pausedSpoiler`: the spoiler particles stand still while the window is inactive or
        // something covers the chat (TGB-3029).
        if !self.is_marking_as_read() {
            tg_ui::effects::pause_text_spoilers_this_pass(ui.ctx());
        }

        // Copy shortcut for the text/multi selection (the backend sends `Event::Copy`, not a
        // `C` key, TGB-3016), Escape to clear selection.
        if self.has_keys && !self.list.selection.is_empty() {
            if tg_ui::over::back_here(ui.ctx()) {
                self.list.selection.clear();
            } else if ui.ctx().input(tg_ui::clipboard::copy_requested)
                && let Some(toast) = self.selection_copy_restriction(
                    backend.peer_allows_forwarding(self.peer_id),
                    peer.summary.kind,
                )
            {
                events.push(InnerEvent::CopyRestricted(toast));
            } else if ui.ctx().input(tg_ui::clipboard::copy_requested)
                && let Some(copy) = self.selection_copy()
            {
                ui.ctx().copy_text(copy.clipboard);
                events.push(InnerEvent::CopiedRich {
                    summary: String::new(),
                    rich: copy.rich,
                });
            }
        }

        // Invalidate layout cache if column width, wide-mode or the time format changed.
        let format = tg_history::time_format::generation();
        let formatted = std::mem::replace(&mut self.layout_time_format, format) == format;
        if self.layout_width != viewport_w || self.layout_wide != is_chat_wide || !formatted {
            if self.layout_width > 0
                && !self.pending_scroll_to_bottom
                && self.pending_scroll_y.is_none()
            {
                let vis_top = self.scroll_offset_y.round() as i32;
                let vis_bot = (self.scroll_offset_y + viewport_h).round() as i32;
                self.list.scroll_top_state = tg_history::ScrollTopState::default();
                self.list.save_scroll_state(vis_top, vis_bot);
            }
            self.layout_cache.clear();
            self.layout_width = viewport_w;
            if self.layout_wide != is_chat_wide {
                self.layout_wide = is_chat_wide;
                self.refresh_from_photos(matches!(peer.summary.kind, PeerKind::Group));
            }
        }

        // Active chat background (Classic wallpaper by default, flat Night background).
        self.paint_chat_wallpaper(ui, list_rect, colors);

        // Holes of deleted messages closing (TGB-3011). They count in the list's height, so a
        // short chat stays bottom-aligned while they close.
        if let Some(scroll) = self.delete_collapse.tick(now_ms as f64) {
            match scroll {
                CollapseScroll::Bottom => self.pending_scroll_to_bottom = true,
                CollapseScroll::Top(y) => self.pending_scroll_y = Some(y),
            }
            ui.ctx().request_repaint();
        }
        self.list
            .set_collapse_gaps(self.delete_collapse.render_gaps());
        let content_pad_bottom =
            tg_history::consts::HISTORY_PADDING_BOTTOM + self.list.collapse_gap_total();
        let mut laid_out_this_frame = 0usize;

        // When pinning to the bottom (initial load, peer switch, or newly appended messages),
        // eagerly lay out the bottom visible window before entering `ScrollArea` so `items_top`,
        // `total_height()`, and `max_scroll` already reflect exact item heights on the very first
        // frame instead of overshooting `ScrollArea`'s previous-frame `max_offset`.
        if self.pending_scroll_to_bottom && !self.messages.is_empty() {
            self.sync_transcribe_limits(&*backend);
            let overscan = 160;
            for _ in 0..4 {
                let total_items_h = self.list.items_height();
                let items_top = ((viewport_h as i32) - total_items_h - content_pad_bottom).max(0);
                self.list.set_items_top(items_top);
                let vis_bottom = self.list.total_height();
                let vis_top = (vis_bottom - viewport_h.ceil() as i32).max(0);
                let visible = self.list.visible_items_top_to_bottom(
                    (vis_top - overscan).max(0),
                    vis_bottom + overscan,
                );
                let mut changed_any = false;
                for v in &visible {
                    let msg_id = self.messages[v.index].id;
                    self.sync_voice_transcription_for(v.index, backend);
                    self.sync_summary_state_for(v.index, backend);
                    if !self.layout_cache.contains_key(&msg_id) {
                        let fc_extra_h = self.factcheck_extra_height(msg_id, backend);
                        let summary_entry = self.summary_of(msg_id, &*backend);
                        if self.ensure_item_laid_out(
                            ui,
                            v.index,
                            viewport_w,
                            is_chat_wide,
                            peer,
                            colors,
                            &fonts,
                            fc_extra_h,
                            summary_entry.as_ref(),
                        ) {
                            changed_any = true;
                        }
                        laid_out_this_frame += 1;
                    }
                }
                if changed_any {
                    self.list.relayout_positions();
                } else {
                    break;
                }
            }
        }

        // Compute bottom alignment offset when content is shorter than the viewport.
        let total_items_h = self.list.items_height();
        let items_top = ((viewport_h as i32) - total_items_h - content_pad_bottom).max(0);
        self.list.set_items_top(items_top);

        // Resolve pending jump-to-message scroll target.
        if let Some(target_id) = self.pending_jump_msg.take()
            && let Some(idx) = self.index_of(target_id)
        {
            // Ensure target item is laid out so centering is exact.
            let fc_extra_h = self.factcheck_extra_height(target_id, backend);
            let summary_entry = self.summary_of(target_id, &*backend);
            if self.ensure_item_laid_out(
                ui,
                idx,
                viewport_w,
                is_chat_wide,
                peer,
                colors,
                &fonts,
                fc_extra_h,
                summary_entry.as_ref(),
            ) {
                self.list.relayout_positions();
                let items_top =
                    ((viewport_h as i32) - self.list.items_height() - content_pad_bottom).max(0);
                self.list.set_items_top(items_top);
            }
            if let Some(y) = self
                .list
                .scroll_top_for_index(idx, 0, viewport_h.round() as i32)
            {
                self.pending_scroll_y = Some(y as f32);
            }
        }

        // `unreadBarTop`: lay out the bar's item and one screen below it, then put the bar at the
        // top of the view (`ScrollArea` clamps it when the rest is shorter than the viewport).
        if self.pending_scroll_to_unread_bar {
            self.pending_scroll_to_unread_bar = false;
            if let Some(idx) = self
                .list
                .unread_bar_index
                .filter(|&i| i < self.messages.len())
            {
                let mut changed = false;
                let mut filled = 0;
                let mut i = idx;
                while i < self.messages.len() && filled < viewport_h.ceil() as i32 {
                    let id = self.messages[i].id;
                    let fc_extra_h = self.factcheck_extra_height(id, backend);
                    let summary_entry = self.summary_of(id, &*backend);
                    changed |= self.ensure_item_laid_out(
                        ui,
                        i,
                        viewport_w,
                        is_chat_wide,
                        peer,
                        colors,
                        &fonts,
                        fc_extra_h,
                        summary_entry.as_ref(),
                    );
                    filled += self.list.items()[i].height;
                    i += 1;
                }
                if changed {
                    self.list.relayout_positions();
                    let items_top =
                        ((viewport_h as i32) - self.list.items_height() - content_pad_bottom)
                            .max(0);
                    self.list.set_items_top(items_top);
                }
                self.pending_scroll_y = Some(unread_bar_scroll_top(&self.list, idx) as f32);
            }
        }

        // `HistoryWidget::updateHistoryGeometry`: a list that was at its end stays there when the
        // room for it changes.
        let resized = self.last_viewport_w != 0 && self.last_viewport_w != viewport_w;
        self.last_viewport_w = viewport_w;
        if resized
            && !self.scrolled_up
            && self.list.loaded_at_bottom
            && self.pending_scroll_y.is_none()
        {
            self.pending_scroll_to_bottom = true;
        }

        // Resolve pending scroll-to-bottom target.
        let mut pinning_to_bottom = false;
        if self.pending_scroll_to_bottom {
            let max_scroll = (self.list.total_height() as f32 - viewport_h).max(0.0);
            self.pending_scroll_y = Some(max_scroll);
            self.pending_scroll_to_bottom = false;
            pinning_to_bottom = true;
        }

        let scroll_salt = ("tg_history_inner_scroll", self.id_salt());
        let mut scroll_area = ScrollArea::vertical()
            .id_salt(scroll_salt)
            .auto_shrink([false, false]);
        let explicit_scroll_y = self.pending_scroll_y.take().map(|y| y.max(0.0));
        if let Some(target_y) = explicit_scroll_y {
            scroll_area = scroll_area.vertical_scroll_offset(target_y);
        }

        let mut painted_this_frame = 0usize;
        let mut open_context_menu_for: Option<(MsgId, Option<MsgId>, Pos2)> = None;
        let mut jump_to_msg: Option<(MsgId, MsgId)> = None;
        let search_q = search_filter.trim().to_lowercase();
        let show_selection_checks = self.list.selection.has_selected_items();
        let scheduled = self.is_scheduled();
        let show_sender_in_chat = matches!(peer.summary.kind, PeerKind::Group);
        // The own name comes from the backend: it is read again when the chat's version (or the
        // peer shown) changes, not on every frame. The kept value is moved out of `self` for
        // the frame so the paint loop can borrow it, and put back after the list is painted.
        let mut reaction_userpics_slot = self.reaction_userpics.take();
        let reaction_userpics: Option<&ReactionUserpics> =
            if matches!(peer.summary.kind, PeerKind::User) && !peer.summary.is_saved_messages {
                let generation = self.read_gate.begin_frame(
                    ui.ctx(),
                    self.peer_id,
                    backend.chat_version(self.peer_id),
                );
                if !reaction_userpics_slot.as_ref().is_some_and(|kept| {
                    let (id, title) = &kept.value().peer;
                    *id == peer.summary.id && *title == peer.summary.title
                }) {
                    reaction_userpics_slot = None;
                }
                Some(Gated::get_or_read(
                    &mut reaction_userpics_slot,
                    generation,
                    || {
                        let (self_id, self_name) = backend.self_peer();
                        ReactionUserpics {
                            peer: (peer.summary.id, peer.summary.title.clone()),
                            me: (self_id, self_name),
                        }
                    },
                ))
            } else {
                None
            };

        self.last_painted_bubble_rects.clear();

        // How far this frame moved the view to keep its top message in place.
        let mut anchor_shift = 0i32;
        let scroll_out = ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
            // Clear stale ScrollArea physics state (`max_offset`, `vel`, `offset_target`) before
            // an explicit programmatic scroll jump. Otherwise egui's `ScrollArea::begin` compares
            // the new `target_y` against the *previous* frame's smaller `max_offset` before this
            // frame's content is allocated, treats the increase as rubber-band overscroll, and
            // injects a negative spring velocity that coasts the list upward on later frames.
            // Note: `ScrollArea::id_salt` wraps `scroll_salt` in `egui::IdSalt::new`, and
            // `ScrollArea::begin` calls `ui.make_persistent_id(id_salt)` on that `IdSalt`.
            let expected_scroll_id = ui.make_persistent_id(egui::IdSalt::new(scroll_salt));
            if explicit_scroll_y.is_some() {
                egui::scroll_area::State::default().store(ui.ctx(), expected_scroll_id);
            }
            let own_style = crate::history::look::set_scroll_bar_style(ui, colors);
            let out = scroll_area.show_viewport(ui, |ui, viewport| {
                ui.set_style(own_style);
                let mut vis_top = viewport.min.y.floor() as i32;
                let mut vis_bottom = viewport.max.y.ceil() as i32;
                let was_at_bottom = self.is_at_loaded_bottom(vis_bottom);
                let overscan = 160;
                let visible = self.list.visible_items_top_to_bottom(
                    (vis_top - overscan).max(0),
                    vis_bottom + overscan,
                );

                // Media `load_peer` left for the first frames: what is near the viewport is
                // asked for before it is painted.
                self.request_backlog_media(ui.ctx(), vis_top, vis_bottom, &*backend);

                // Sync live voice/round-video transcription state and limits for visible items.
                self.sync_transcribe_limits(&*backend);
                for v in &visible {
                    self.sync_voice_transcription_for(v.index, backend);
                    self.sync_summary_state_for(v.index, backend);
                }

                // Phase 1: Lazily compute exact layouts ONLY for visible items (+ small overscan).
                // A measured height above the view moves what is on screen; the view follows its
                // top message in this same frame (`HistoryWidget::updateHistoryGeometry` keeps
                // `scrollTopItem` in place synchronously), so the frame never shows the content
                // shifted and the next frame does not snap back (TGB-2952).
                let pinned = pinning_to_bottom || was_at_bottom;
                if pinned {
                    // A view held at the bottom has no anchor; one left from a resize would be
                    // applied later, at a place the user has scrolled away from.
                    self.list.scroll_top_state = tg_history::ScrollTopState::default();
                }
                let mut to_measure = visible;
                for _ in 0..3 {
                    let mut heights_changed = false;
                    for v in &to_measure {
                        let msg_id = self.messages[v.index].id;
                        if !self.layout_cache.contains_key(&msg_id) {
                            let fc_extra_h = self.factcheck_extra_height(msg_id, backend);
                            let summary_entry = self.summary_of(msg_id, &*backend);
                            let changed = self.ensure_item_laid_out(
                                ui,
                                v.index,
                                viewport_w,
                                is_chat_wide,
                                peer,
                                colors,
                                &fonts,
                                fc_extra_h,
                                summary_entry.as_ref(),
                            );
                            if changed {
                                heights_changed = true;
                            }
                            laid_out_this_frame += 1;
                        }
                    }
                    if !heights_changed {
                        break;
                    }
                    if pinned {
                        // The bottom moved: the rows of this very frame are placed by it, or it
                        // would show them where they were and jump in the next one.
                        self.list.relayout_positions();
                        let items_top = ((viewport_h as i32)
                            - self.list.items_height()
                            - content_pad_bottom)
                            .max(0);
                        self.list.set_items_top(items_top);
                        let max_top = (self.list.total_height() - viewport_h as i32).max(0);
                        let shift = max_top - vis_top;
                        vis_top += shift;
                        vis_bottom += shift;
                        anchor_shift += shift;
                        self.pending_scroll_to_bottom = true;
                        ui.ctx().request_repaint();
                        to_measure = self.list.visible_items_top_to_bottom(
                            (vis_top - overscan).max(0),
                            vis_bottom + overscan,
                        );
                        continue;
                    }
                    // An anchor saved before a resize dropped the layouts wins over this one.
                    if !tg_history::is_message_position_valid(self.list.scroll_top_state.item) {
                        self.list.scroll_top_state = self.anchor_below_top(vis_top, vis_bottom);
                    }
                    self.list.relayout_positions();
                    let items_top =
                        ((viewport_h as i32) - self.list.items_height() - content_pad_bottom)
                            .max(0);
                    self.list.set_items_top(items_top);
                    if let Some(restored) = self.list.restore_scroll_top() {
                        let max_top = (self.list.total_height() - viewport_h as i32).max(0);
                        let shift = restored.min(max_top) - vis_top;
                        vis_top += shift;
                        vis_bottom += shift;
                        anchor_shift += shift;
                    }
                    to_measure = self.list.visible_items_top_to_bottom(
                        (vis_top - overscan).max(0),
                        vis_bottom + overscan,
                    );
                }
                // A resize anchor no height change used is applied now; left in place it would
                // stop the preloads and be applied later, far from where the view is.
                if let Some(restored) = self.list.restore_scroll_top() {
                    let max_top = (self.list.total_height() - viewport_h as i32).max(0);
                    let shift = restored.min(max_top) - vis_top;
                    vis_top += shift;
                    vis_bottom += shift;
                    anchor_shift += shift;
                }

                // Allocate the full content area AFTER Phase 1 so `ScrollArea::end` records the
                // up-to-date `total_height()` on this frame rather than the pre-layout estimate.
                let total_h = (self.list.total_height() as f32).max(viewport_h);
                let (content_rect, bg_resp) =
                    ui.allocate_exact_size(Vec2::new(list_rect.width(), total_h), Sense::click());
                // Rows are placed as if the scroll area already stood at the corrected offset.
                // A pull past the bottom lifts the rows; the wallpaper and the scroll stay.
                // New messages stand in their place from the first frame; what was there moves
                // up from where it was.
                let mut reveal = item_reveal::Reveal::default();
                let mut first_new = usize::MAX;
                if pinned {
                    let animated = !self.media_runtime.policy.power_saving_active;
                    let mut heights = Vec::new();
                    for id in self.revealed.ids() {
                        if let Some(index) = self.index_of(id) {
                            heights.push((id, self.list.items()[index].height));
                            first_new = first_new.min(index);
                        }
                    }
                    reveal = self.revealed.step(animated, now_ms, &heights);
                } else {
                    // `revealItemsCallback`: only while the end of the chat is shown.
                    self.revealed.clear();
                }
                if reveal.hidden > 0 {
                    ui.ctx().request_repaint();
                }
                let row_shift = |index: usize| {
                    if index < first_new {
                        reveal.hidden as f32
                    } else {
                        0.0
                    }
                };
                let paint_top = content_rect.min.y - anchor_shift as f32 - self.bottom_stretch;
                // Rows are painted in a child that adds nothing to the scrolled content: the
                // scroll bar is sized from the list height alone (`HistoryInner::height` in
                // tdesktop), whatever a row's widgets allocate (TGB-2952).
                let mut rows_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(content_rect)
                        .layout(*ui.layout()),
                );
                let ui = &mut rows_ui;

                if bg_resp.clicked() && !self.list.selection.has_selected_items() {
                    self.list.selection.clear();
                }

                // Re-query exact visible items after any height updates.
                let visible_paint = self
                    .list
                    .visible_items_top_to_bottom((vis_top - reveal.hidden).max(0), vis_bottom);
                self.painted_msg_ids.clear();
                for v in &visible_paint {
                    let id = self.messages[v.index].id;
                    match self.albums.of(id) {
                        Some(view) => self
                            .painted_msg_ids
                            .extend(view.parts.iter().map(|part| part.message.id)),
                        None => self.painted_msg_ids.push(id),
                    }
                }
                let broadcast = matches!(peer.summary.kind, PeerKind::Channel);
                self.read_till_shown = visible_paint
                    .iter()
                    .filter_map(|v| {
                        let msg = self.messages.get(v.index)?;
                        // An album that is shown is read to its last part.
                        let msg = self
                            .albums
                            .of(msg.id)
                            .and_then(|view| view.parts.last())
                            .map_or(msg, |part| &part.message);
                        let unread = !msg.outgoing
                            && msg.id.is_regular()
                            && msg.id > self.last_inbox_read_sent;
                        (unread
                            && crate::history::marking_read::unread_item_shown(
                                broadcast, v.top, v.bottom, vis_top, vis_bottom,
                            ))
                        .then_some(msg.id)
                    })
                    .max();
                // `processPainted`, `markShown`: an unread post counts where it counts as read, any
                // other one when its middle is seen.
                self.posts_shown.clear();
                for v in &visible_paint {
                    let is_shown = |msg: &HistoryMessage, top: i32| {
                        if msg.views.is_none() || !msg.id.is_regular() {
                            return false;
                        }
                        let middle = top + (v.bottom - top) / 2;
                        if !msg.outgoing && msg.id > self.last_inbox_read_sent {
                            crate::history::marking_read::unread_item_shown(
                                broadcast, top, v.bottom, vis_top, vis_bottom,
                            )
                        } else {
                            vis_top <= middle && middle <= vis_bottom
                        }
                    };
                    let msg = &self.messages[v.index];
                    if is_shown(msg, v.top) {
                        self.posts_shown.push(msg.id);
                    }
                    // The other parts of an album are views without a height below the one that
                    // draws them (`Element::HiddenByGroup`).
                    let parts = self.albums.of(msg.id).map(|view| &view.parts);
                    for part in parts.into_iter().flatten().map(|part| &part.message) {
                        if part.id != msg.id && is_shown(part, v.bottom) {
                            self.posts_shown.push(part.id);
                        }
                    }
                }
                self.media_runtime.begin_frame(now_ms);
                self.last_bubble_anchors.clear();

                let now_ms_u64 = now_ms.max(0) as u64;
                let (app_focused, user_active) = ui.ctx().input(|i| {
                    let moved = i.pointer.delta().length_sq() > 0.0
                        || i.pointer.any_pressed()
                        || i.smooth_scroll_delta.length_sq() > 0.0
                        || !i.keys_down.is_empty();
                    (i.focused, moved)
                });
                let rm = self.read_metrics.get_or_insert_with(|| {
                    tg_app_core::core_types::read_metrics::ReadMetricsTracker::new(self.peer_id)
                });
                rm.set_app_active(app_focused, now_ms_u64);
                if user_active {
                    rm.register_activity(now_ms_u64);
                }
                rm.start_batch(vis_top, vis_bottom, now_ms_u64);

                // Layouts invalidated by an action taken while painting: dropped after the
                // loop, so the paint can borrow the cache instead of cloning each layout.
                let mut invalidated: Vec<MsgId> = Vec::new();
                let mut corner_reaction_at = None;

                // Phase 2: Paint visible items only!
                let last_shown = self
                    .list
                    .displayed_index(self.messages.len().saturating_sub(1));
                let base_opacity = ui.opacity();
                for v in &visible_paint {
                    // The parts are painted one by one while the message around them is read:
                    // the album is out of the list of albums until the row is done.
                    let mut album = self.albums.take(self.messages[v.index].id);
                    let (album_message, mut album_parts, album_mode) = match &mut album {
                        Some(view) => (Some(&view.message), Some(&mut view.parts), Some(view.mode)),
                        None => (None, None, None),
                    };
                    let part_ids: Vec<MsgId> = album_parts.as_ref().map_or_else(Vec::new, |parts| {
                        parts.iter().map(|part| part.message.id).collect()
                    });
                    let msg = album_message.unwrap_or(&self.messages[v.index]);
                    let mut clicked_part = None;
                    let mut clicked_row = None;
                    let item = &self.list.items()[v.index];
                    // The message flying from the field is drawn in the flight's layer, which is
                    // moved after the paint (tdesktop skips it here and draws the view itself).
                    let mut flight_ui = None;
                    if reveal.hidden > 0 {
                        ui.set_opacity(if v.index < first_new {
                            base_opacity
                        } else {
                            base_opacity * reveal.shown
                        });
                    }
                    if let Some(row) = self
                        .send_flight_row
                        .as_mut()
                        .filter(|row| row.msg_id == msg.id)
                    {
                        let text_bubble = matches!(
                            self.layout_cache.get(&msg.id).map(|cached| &cached.layout),
                            Some(CachedItemLayout::Message(layout))
                                if layout.has_bubble
                                    && !layout.unwrapped
                                    && layout.media_rect.is_empty()
                                    && !layout.text_rect.is_empty()
                        );
                        if text_bubble {
                            let mut child = ui.new_child(
                                egui::UiBuilder::new()
                                    .layer_id(row.layer)
                                    .max_rect(ui.max_rect()),
                            );
                            child.set_opacity(row.opacity);
                            flight_ui = Some(child);
                        } else {
                            row.refused = true;
                        }
                    }
                    let ui: &mut Ui = match flight_ui.as_mut() {
                        Some(child) => child,
                        None => &mut *ui,
                    };
                    if let Some(ref mut tracker) = self.read_metrics {
                        tracker.push(
                            msg.id,
                            !msg.is_service(),
                            msg.views.is_some(),
                            v.top,
                            item.height,
                        );
                    }
                    let row_origin =
                        Pos2::new(content_rect.min.x, paint_top + v.top as f32 + row_shift(v.index));
                    let row_rect = Rect::from_min_size(
                        row_origin,
                        Vec2::new(content_rect.width(), item.height as f32),
                    );

                    // Optional search filter highlight tint.
                    let search_hit = !search_q.is_empty()
                        && match self.layout_cache.get_mut(&msg.id) {
                            // The lowercase text is kept with the message, not rebuilt per frame.
                            Some(cached) => cached
                                .paint
                                .contains_lowercase(&msg.text.text, &search_q),
                            None => msg.text.text.to_lowercase().contains(&search_q),
                        };
                    if search_hit {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::ZERO,
                            Color32::from_rgba_unmultiplied(255, 220, 80, 56),
                        );
                    }

                    // Selection row tint & left checkbox in multi-select mode.
                    let full_id = to_hist_full(FullMsgId {
                        peer: self.peer_id,
                        msg: msg.id,
                    });
                    let sel = self.list.selection.selection_for_item(v.index, full_id);
                    // The parts of an album are selected one by one, or by a drag over all of it.
                    let dragged = self.list.selection.dragged_items().is_some();
                    let sel = if part_ids.is_empty() || (sel.is_full() && dragged) {
                        sel
                    } else {
                        let parts = album::selection_of(&part_ids, |id| self.is_selected(id));
                        if parts.is_empty() { sel } else { parts }
                    };

                    // Jump-to-message full-row highlight overlay (`ElementHighlighter`).
                    let mut hl = self.highlighter.state_for(full_id, now_ms);
                    // One part of an album lights up alone, over its picture or behind its file.
                    let part_highlight = tg_history::is_sub_group_selection(hl.range)
                        .then(|| (hl.range, std::mem::take(&mut hl.opacity)));
                    if hl.opacity > 0.01 {
                        let alpha = (hl.opacity * 72.0).round().clamp(0.0, 255.0) as u8;
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::ZERO,
                            Color32::from_rgba_unmultiplied(
                                colors.accent.r(),
                                colors.accent.g(),
                                colors.accent.b(),
                                alpha,
                            ),
                        );
                    }

                    // Date separator badge above item if `attach_state.display_date`.
                    let mut top_decor_y = row_origin.y;
                    if item.attach_state.display_date {
                        let date_label = if scheduled {
                            place::scheduled_date_label(msg, now_unix)
                        } else {
                            format_date_separator(msg.date_unix, now_unix)
                        };
                        let date_w = ui
                            .painter()
                            .layout_no_wrap(
                                date_label.clone(),
                                crate::history::bubble::service_font(),
                                colors.service_fg,
                            )
                            .size()
                            .x
                            .ceil() as i32;
                        let dr =
                            count_service_date_rect(date_w, 0, viewport_w, is_chat_wide, &fonts);
                        let egui_dr = Rect::from_min_size(
                            Pos2::new(row_origin.x + dr.x as f32, top_decor_y + dr.y as f32),
                            Vec2::new(dr.width as f32, dr.height as f32),
                        );
                        let mut painter = ui.painter().clone();
                        painter.multiply_opacity(self.date_in_place(row_origin.y, list_rect.top()));
                        paint_date_separator(&painter, egui_dr, &date_label, colors);
                        top_decor_y += date_badge_height(&fonts) as f32;
                    }

                    // Full-width "Unread messages" bar above first unread item.
                    if item.has_unread_bar {
                        paint_unread_bar(
                            ui.painter(),
                            row_origin.x,
                            content_rect.width(),
                            top_decor_y,
                            colors,
                        );
                    }

                    // Register row-level background hit area BEFORE inner bubble controls so inner
                    // buttons (comments bar, reaction pills, links, media, polls) receive primary clicks.
                    // The other button on the star opens its box, not the menu.
                    let mut star_clicked = false;
                    let row_resp = ui.interact(
                        row_rect,
                        Id::unique(("tg_hist_row", msg.id.0)),
                        Sense::click(),
                    );
                    if !msg.is_service() && !msg.text.text.is_empty() {
                        row_resp.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::accesskit::Role::Button,
                                true,
                                &msg.text.text,
                            )
                        });
                    }

                    // Own messages make room for the circle of the selection
                    // (`Element::AdditionalSpaceForSelectionCheckbox`).
                    let row_origin = row_origin
                        + Vec2::new(
                            match self.layout_cache.get(&msg.id).map(|cached| &cached.layout) {
                                Some(CachedItemLayout::Message(layout))
                                    if show_selection_checks && layout.has_right_layout =>
                                {
                                    let taken = layout.geometry.x + layout.geometry.width;
                                    let room = row_rect.width() as i32
                                        - taken
                                        - st::msg_padding.right.raw()
                                        - st::msg_selection_offset.raw();
                                    room.clamp(-st::msg_selection_offset.raw(), 0) as f32
                                }
                                _ => 0.0,
                            },
                            0.0,
                        );

                    // Paint cached message or service layout, borrowed from the cache. A
                    // layout invalidated earlier on this frame is treated as already gone.
                    let cached = if invalidated.contains(&msg.id) {
                        None
                    } else {
                        self.layout_cache.get_mut(&msg.id)
                    };
                    if let Some(CachedItem {
                        layout: cached_layout,
                        paint: paint_cache,
                        ..
                    }) = cached
                    {
                        match cached_layout {
                            CachedItemLayout::Service(svc_layout) => {
                                // Only the no-forwards request card has an "acted" state.
                                let action_taken = matches!(
                                    msg.service,
                                    Some(ServiceAction::NoForwardsRequest { .. })
                                ) && backend
                                    .is_no_forwards_request_acted(self.peer_id, msg.id);
                                if let Some(svc_act) = paint_service_message_interactive(
                                    ui,
                                    msg,
                                    svc_layout,
                                    row_origin,
                                    action_taken,
                                    &peer.summary.title,
                                    self.reduced_motion,
                                    colors,
                                ) {
                                    match svc_act {
                                        ServiceCardAction::Open(ServiceLinkTarget::Peer(peer)) => {
                                            events.push(InnerEvent::OpenPeer(peer));
                                        }
                                        ServiceCardAction::Open(ServiceLinkTarget::Message(id)) => {
                                            jump_to_msg = Some((msg.id, id));
                                        }
                                        ServiceCardAction::NoForwards(nfr_act) => match nfr_act {
                                            crate::history::no_forwards_request::NoForwardsRequestAction::Accept(mid) => {
                                                invalidated.push(mid);
                                                events.push(InnerEvent::RespondNoForwardsRequest {
                                                    msg_id: mid,
                                                    accept: true,
                                                });
                                            }
                                            crate::history::no_forwards_request::NoForwardsRequestAction::Decline(mid) => {
                                                invalidated.push(mid);
                                                events.push(InnerEvent::RespondNoForwardsRequest {
                                                    msg_id: mid,
                                                    accept: false,
                                                });
                                            }
                                        },
                                        ServiceCardAction::Suggestion(sact) => match sact {
                                            crate::history::suggestion_cards::SuggestionCardAction::ApplyBirthday {
                                                msg_id,
                                                day,
                                                month,
                                                year,
                                            } => {
                                                events.push(InnerEvent::ApplySuggestedBirthday {
                                                    msg_id,
                                                    day,
                                                    month,
                                                    year,
                                                });
                                            }
                                            crate::history::suggestion_cards::SuggestionCardAction::ApplyUserpic {
                                                msg_id,
                                                photo_id,
                                                access_hash,
                                                file_reference,
                                                is_video,
                                            } => {
                                                events.push(InnerEvent::ApplySuggestedUserpic {
                                                    msg_id,
                                                    photo_id,
                                                    access_hash,
                                                    file_reference,
                                                    is_video,
                                                });
                                            }
                                            crate::history::suggestion_cards::SuggestionCardAction::ViewUserpic {
                                                msg_id,
                                            } => {
                                                events.push(InnerEvent::ViewSuggestedUserpic(msg_id));
                                            }
                                        },
                                    }
                                }
                            }
                            CachedItemLayout::Message(msg_layout) => {
                                if let Some((id, key, at)) = &mut self.reaction_target
                                    && *id == msg.id
                                {
                                    let button = msg.reactions.iter().position(|r| r.emoji == *key);
                                    let button = button
                                        .and_then(|index| msg_layout.reaction_buttons.get(index));
                                    *at = button.map(|button| {
                                        hist_rect_to_egui(*button, row_origin.x, row_origin.y)
                                    });
                                }
                                self.last_painted_bubble_rects.insert(
                                    msg.id,
                                    crate::history::bubble::hist_rect_to_egui(
                                        msg_layout.geometry,
                                        row_origin.x,
                                        row_origin.y,
                                    ),
                                );
                                if let Some(row) = self
                                    .send_flight_row
                                    .as_mut()
                                    .filter(|row| row.msg_id == msg.id && !row.refused)
                                {
                                    row.text_origin = Some(
                                        hist_rect_to_egui(
                                            msg_layout.text_rect,
                                            row_origin.x,
                                            row_origin.y,
                                        )
                                        .min,
                                    );
                                }
                                let bubble_rect = hist_rect_to_egui(
                                    msg_layout.geometry,
                                    row_origin.x,
                                    row_origin.y,
                                );
                                self.last_bubble_anchors
                                    .insert(msg.id, (bubble_rect.center(), msg.outgoing));
                                let interactive_emoji =
                                    crate::history::emoji_interactions::can_play_emoji_interaction_message(
                                        msg,
                                        peer.summary.kind,
                                    )
                                    .map(str::to_owned)
                                    .or_else(|| {
                                        if matches!(peer.summary.kind, PeerKind::User)
                                            && !msg.is_service()
                                            && msg.id.is_regular()
                                            && msg.media.is_none()
                                            && msg.extra.rich_message.is_none()
                                            && backend
                                                .emoji_interaction_variant_count(&msg.text.text)
                                                .is_some()
                                        {
                                            Some(msg.text.text.trim().to_owned())
                                        } else {
                                            None
                                        }
                                    });
                                if let Some(interactive_emoji) = interactive_emoji {
                                    let tap_resp = ui.interact(
                                        bubble_rect,
                                        Id::unique(("tg_interactive_emoji_tap", msg.id.0)),
                                        Sense::click(),
                                    );
                                    if tap_resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if tap_resp
                                        .on_hover_text("Tap for interactive emoji animation")
                                        .clicked()
                                    {
                                        events.push(InnerEvent::TapInteractiveEmoji {
                                            msg_id: msg.id,
                                            emoticon: interactive_emoji,
                                            anchor: bubble_rect.center(),
                                            outgoing: msg.outgoing,
                                        });
                                    }
                                }
                                let show_name = shows_from_name(
                                    msg,
                                    show_sender_in_chat,
                                    item.attach_state.attached_to_previous,
                                );
                                let summary_entry = if scheduled {
                                    None
                                } else {
                                    backend.message_summary(self.peer_id, msg.id)
                                };
                                let paused_chat_effects =
                                    !self.media_runtime.policy.allows_chat_effects();
                                let find = |id| {
                                    // What a scheduled message answers is not in this list.
                                    let at = index_among(&self.messages, id);
                                    at.filter(|_| !scheduled).map(|i| &self.messages[i])
                                };
                                let captioned = album_parts.as_ref().and_then(|parts| {
                                    let mut parts = parts.iter().map(|part| &part.message);
                                    parts.find(|part| !part.text.text.is_empty())
                                });
                                paint_cache.set_timestamps(TimestampLinks::of_message(
                                    msg,
                                    captioned,
                                    &self.media_runtime,
                                    find,
                                ));
                                let mut paint_events = paint_message_element_full(
                                    ui,
                                    self.peer_id,
                                    msg,
                                    msg_layout,
                                    row_origin,
                                    sel,
                                    hl.opacity,
                                    show_name,
                                    colors,
                                    &mut self.assets,
                                    &mut self.voice_state,
                                    &mut self.media_runtime,
                                    Some(InlineKeyboardRenderCtx {
                                        state: &mut self.inline_kb_state,
                                        bot_id: bot_id.or_else(|| {
                                            (!msg.outgoing).then_some(tg_bots::stand_in::UserId(
                                                msg.from_id.bare(),
                                            ))
                                        }),
                                        bot_verified,
                                        palette,
                                    }),
                                    summary_entry.as_ref(),
                                    paused_chat_effects,
                                    reaction_userpics,
                                    paint_cache,
                                    Some(
                                        self.text_states
                                            .get(&msg.id)
                                            .unwrap_or(&UNTOUCHED_TEXT),
                                    ),
                                    // `Element::isLastAndSelfMessage`: an outgoing message that
                                    // is the chat's last, outside Saved Messages.
                                    msg.outgoing
                                        && !msg.is_post
                                        && !peer.summary.is_saved_messages
                                        && self.list.loaded_at_bottom
                                        && v.index == last_shown,
                                );
                                if let Some(parts) = &mut album_parts {
                                    let bands_fill = if msg_layout.has_out_layout {
                                        colors.msg_out_bg_selected
                                    } else {
                                        colors.msg_in_bg_selected
                                    };
                                    let is_column = album_mode == Some(GroupedMode::Column);
                                    if is_column {
                                        for band in album::selection_bands(msg_layout, row_origin, sel) {
                                            ui.painter().rect_filled(
                                                band.shrink2(Vec2::new(1.0, 0.0)),
                                                CornerRadius::ZERO,
                                                bands_fill,
                                            );
                                        }
                                    }
                                    let rects = album::part_rects(msg_layout);
                                    for (index, (part, rect)) in parts.iter_mut().zip(rects).enumerate() {
                                        let rect = hist_rect_to_egui(rect, row_origin.x, row_origin.y);
                                        let mut tint = None;
                                        if !is_column && !sel.is_full() && album::is_part_selected(sel, index) {
                                            tint = Some(colors.msg_sticker_overlay);
                                        }
                                        if let Some((range, opacity)) = part_highlight
                                            && tg_history::is_group_item_selection(range, index)
                                        {
                                            let accent = colors.accent;
                                            let alpha = (opacity * 72.0).round().clamp(0.0, 255.0) as u8;
                                            tint = Some(Color32::from_rgba_unmultiplied(
                                                accent.r(), accent.g(), accent.b(), alpha,
                                            ));
                                        }
                                        if let Some(tint) = tint {
                                            ui.painter().rect_filled(rect, CornerRadius::ZERO, tint);
                                        }
                                        let Some(layout) = part.layout.as_deref().filter(|_| is_column) else {
                                            continue;
                                        };
                                        let part_msg = &part.message;
                                        let part_full = to_hist_full(FullMsgId {
                                            peer: self.peer_id,
                                            msg: part_msg.id,
                                        });
                                        part.paint.set_timestamps(TimestampLinks::of_message(
                                            part_msg,
                                            None,
                                            &self.media_runtime,
                                            find,
                                        ));
                                        let part_sel = if album::is_part_selected(sel, index) {
                                            tg_history::FULL_SELECTION
                                        } else {
                                            self.list
                                                .selection
                                                .selection_for_item(
                                                    index_among(&self.messages, part_msg.id).unwrap_or(v.index),
                                                    part_full,
                                                )
                                        };
                                        paint_events.extend(paint_message_element_full(
                                            ui,
                                            self.peer_id,
                                            part_msg,
                                            layout,
                                            row_origin,
                                            part_sel,
                                            0.0,
                                            false,
                                            colors,
                                            &mut self.assets,
                                            &mut self.voice_state,
                                            &mut self.media_runtime,
                                            None,
                                            None,
                                            paused_chat_effects,
                                            None,
                                            &mut part.paint,
                                            Some(
                                                self.text_states
                                                    .get(&part_msg.id)
                                                    .unwrap_or(&UNTOUCHED_TEXT),
                                            ),
                                            false,
                                        ));
                                    }
                                }
                                if msg.is_post
                                    && matches!(peer.summary.kind, PeerKind::Channel)
                                    && msg_layout.has_bubble
                                    && paint_fast_share_button(ui, msg.id, bubble_rect, colors)
                                {
                                    events.push(InnerEvent::Forward(vec![msg.id]));
                                }
                                if msg.is_post
                                    && matches!(peer.summary.kind, PeerKind::Channel)
                                    && !msg_layout.has_bubble
                                    && !msg_layout.media_rect.is_empty()
                                {
                                    let anchor = unwrapped_right_action_anchor(
                                        msg_layout,
                                        row_origin,
                                    );
                                    match msg.extra.replies_count {
                                        Some(count) => {
                                            if paint_side_comments_button(
                                                ui, msg.id, count, anchor, colors,
                                            ) {
                                                events.push(InnerEvent::OpenComments(msg.id));
                                            }
                                        }
                                        None => {
                                            if paint_fast_share_button(ui, msg.id, anchor, colors)
                                            {
                                                events.push(InnerEvent::Forward(vec![msg.id]));
                                            }
                                        }
                                    }
                                }
                                for ev in paint_events {
                                    match ev {
                                        MessagePaintEvent::JumpToMessage(tid) => {
                                            jump_to_msg = Some((msg.id, tid));
                                        }
                                        // `HistoryMessageForwarded::create`: the post, else who
                                        // wrote it; who hides that is not opened.
                                        MessagePaintEvent::OpenForward => {
                                            let from = msg.forward.as_ref().and_then(|f| f.from_peer);
                                            events.push(match (from, msg.extra.forward_post) {
                                                (Some(peer), Some(post)) => {
                                                    InnerEvent::OpenLink(format!(
                                                        "tg://privatepost?channel={}&post={}",
                                                        peer.bare(),
                                                        post.0
                                                    ))
                                                }
                                                (Some(peer), None) => InnerEvent::OpenPeer(peer),
                                                (None, _) => InnerEvent::Copied(
                                                    tg_lang::tr::lng_forwarded_hidden(),
                                                ),
                                            });
                                        }
                                        MessagePaintEvent::OpenReply(link) => {
                                            events.push(match link {
                                                ReplyLink::Story { peer_id, story_id } => {
                                                    InnerEvent::OpenStory { peer_id, story_id }
                                                }
                                                ReplyLink::OtherChat { channel, msg_id } => {
                                                    InnerEvent::OpenLink(format!(
                                                        "tg://privatepost?channel={channel}&post={msg_id}"
                                                    ))
                                                }
                                                ReplyLink::PrivateChat => InnerEvent::Copied(
                                                    tg_lang::tr::lng_reply_from_private_chat(),
                                                ),
                                            });
                                        }
                                        MessagePaintEvent::OpenLink(url) => {
                                            events.push(
                                                match tg_ui::entity_link::EntityLink::parse(&url) {
                                                    Some(link) => InnerEvent::EntityLink {
                                                        msg_id: msg.id,
                                                        link,
                                                    },
                                                    None => InnerEvent::OpenLink(url),
                                                },
                                            );
                                        }
                                        MessagePaintEvent::OpenHiddenLink(url) => {
                                            events.push(InnerEvent::OpenHiddenLink(url));
                                        }
                                        MessagePaintEvent::ToggleReaction { msg_id, emoji } => {
                                            events
                                                .push(InnerEvent::ToggleReaction { msg_id, emoji });
                                        }
                                        MessagePaintEvent::OpenPaidReactions(msg_id) => {
                                            star_clicked = true;
                                            events.push(InnerEvent::OpenPaidReactions(msg_id));
                                        }
                                        MessagePaintEvent::Media(mev) => match mev {
                                            MediaInteraction::OpenStickerSet(set) => {
                                                events.push(InnerEvent::OpenStickerSet(set));
                                            }
                                            MediaInteraction::OpenMedia {
                                                msg_id,
                                                album_index,
                                            } => {
                                                // A tile of an album is a message of its own.
                                                let part = album_index
                                                    .and_then(|i| part_ids.get(i).copied());
                                                if let Some(part) = part
                                                    && show_selection_checks
                                                {
                                                    clicked_part = Some(part);
                                                } else if show_selection_checks {
                                                    // `toggleSelectionByHandlerClick`.
                                                    clicked_row = Some(msg_id);
                                                } else if let Some(part) = part {
                                                    events.push(InnerEvent::OpenMedia {
                                                        msg_id: part,
                                                        album_index: None,
                                                    });
                                                } else if let Some(paid) =
                                                    msg.extra.paid.filter(|paid| paid.locked)
                                                {
                                                    events.push(InnerEvent::UnlockPaidMedia {
                                                        msg_id,
                                                        stars_amount: paid.stars,
                                                        title: super::cover_tag::cover_tag_text(
                                                            CoverTag::Price(paid.stars),
                                                        ),
                                                    });
                                                } else if let Some(ref lp) = msg.extra.link_preview
                                                    && let Some(stars_amount) =
                                                        parse_paid_media_stars(lp)
                                                {
                                                    events.push(InnerEvent::UnlockPaidMedia {
                                                        msg_id,
                                                        stars_amount,
                                                        title: lp.title.clone(),
                                                    });
                                                } else {
                                                    events.push(InnerEvent::OpenMedia {
                                                        msg_id,
                                                        album_index,
                                                    });
                                                }
                                            }
                                            MediaInteraction::OpenPeer(peer) => {
                                                events.push(InnerEvent::OpenPeer(peer));
                                            }
                                            MediaInteraction::OpenLink(url) => {
                                                events.push(InnerEvent::OpenLink(url));
                                            }
                                            MediaInteraction::SaveAs { msg_id, .. }
                                                if show_selection_checks
                                                    && part_ids.contains(&msg_id) =>
                                            {
                                                clicked_part = Some(msg_id);
                                            }
                                            MediaInteraction::SaveAs { .. } if show_selection_checks => {
                                                clicked_row = Some(msg.id);
                                            }
                                            MediaInteraction::SaveAs { msg_id, file_name } => {
                                                events.push(InnerEvent::OpenFile {
                                                    msg_id,
                                                    file_name,
                                                });
                                            }
                                            MediaInteraction::VotePoll {
                                                msg_id,
                                                option_index,
                                            } => events.push(InnerEvent::VotePoll {
                                                msg_id,
                                                option_index,
                                            }),
                                            MediaInteraction::OpenPollVoters(msg_id) => {
                                                events.push(InnerEvent::OpenPollVoters(msg_id));
                                            }
                                            MediaInteraction::PlayGame(msg_id) => {
                                                events.push(InnerEvent::PlayGame(msg_id));
                                            }
                                            MediaInteraction::ToggleTodoItem {
                                                msg_id,
                                                item_id,
                                            } => {
                                                events.push(InnerEvent::ToggleTodoItem {
                                                    msg_id,
                                                    item_id,
                                                });
                                            }
                                            MediaInteraction::AddTodoTasks(msg_id) => {
                                                events.push(InnerEvent::AddTodoTasks(msg_id));
                                            }
                                            MediaInteraction::EditTodoList(msg_id) => {
                                                events.push(InnerEvent::EditTodoList(msg_id));
                                            }
                                            MediaInteraction::ToggleTranscribe {
                                                msg_id,
                                                duration_secs,
                                                is_round_video,
                                            } => {
                                                invalidated.push(msg_id);
                                                events.push(InnerEvent::ToggleTranscribe {
                                                    msg_id,
                                                    duration_secs,
                                                    is_round_video,
                                                });
                                            }
                                            MediaInteraction::RateTranscribe { msg_id, good } => {
                                                events.push(InnerEvent::RateTranscribe {
                                                    msg_id,
                                                    good,
                                                });
                                            }
                                            MediaInteraction::OpenWidget(msg_id) => {
                                                events.push(InnerEvent::OpenWidget(msg_id));
                                            }
                                            MediaInteraction::AskSensitive(msg_id) => {
                                                events.push(InnerEvent::AskSensitive(msg_id));
                                            }
                                            MediaInteraction::OpenAddPollOption(msg_id) => {
                                                events.push(InnerEvent::OpenAddPollOption(msg_id));
                                            }
                                            MediaInteraction::OpenViewOnceMedia {
                                                msg_id,
                                                kind,
                                            } => {
                                                events.push(InnerEvent::OpenViewOnceMedia {
                                                    msg_id,
                                                    kind,
                                                });
                                            }
                                            MediaInteraction::OpenStory { peer_id, story_id } => {
                                                events.push(InnerEvent::OpenStory {
                                                    peer_id,
                                                    story_id,
                                                });
                                            }
                                            MediaInteraction::OpenGiveawayInfo {
                                                peer_id,
                                                msg_id,
                                                channel_id,
                                                launch_msg_id,
                                            } => {
                                                events.push(InnerEvent::OpenGiveawayInfo {
                                                    peer_id,
                                                    msg_id,
                                                    channel_id,
                                                    launch_msg_id,
                                                });
                                            }
                                            MediaInteraction::OpenVideoStream {
                                                msg_id,
                                                call_id,
                                                access_hash,
                                                rtmp_stream,
                                                title,
                                            } => {
                                                events.push(InnerEvent::OpenVideoStream {
                                                    msg_id,
                                                    call_id,
                                                    access_hash,
                                                    rtmp_stream,
                                                    title,
                                                });
                                            }
                                            MediaInteraction::ToggleVoicePlay { .. } => {}
                                        },
                                        // While messages are selected, a press on text is one on the
                                        // message (`HistoryInner::mouseActionStart`).
                                        MessagePaintEvent::TextDragStart { .. }
                                            if show_selection_checks =>
                                        {
                                            self.selection_press = Some(msg.id);
                                        }
                                        MessagePaintEvent::TextDragUpdate { .. }
                                            if show_selection_checks => {}
                                        MessagePaintEvent::TextDragStart { msg_id, char_index } => {
                                            // The caption of a file in an album is the text of
                                            // that part.
                                            let item_index =
                                                index_among(&self.messages, msg_id).unwrap_or(v.index);
                                            let full_id = to_hist_full(FullMsgId {
                                                peer: self.peer_id,
                                                msg: msg_id,
                                            });
                                            self.list.selection.selected_items.clear();
                                            self.text_drag_active = true;
                                            self.list.selection.start_drag(ListSelectionEndpoint {
                                                item_id: full_id,
                                                item_index,
                                                text: FlatSelectionEndpoint::new(char_index, false),
                                            });
                                        }
                                        MessagePaintEvent::TextDragUpdate { msg_id, char_index } => {
                                            let item_index =
                                                index_among(&self.messages, msg_id).unwrap_or(v.index);
                                            let full_id = to_hist_full(FullMsgId {
                                                peer: self.peer_id,
                                                msg: msg_id,
                                            });
                                            // egui keeps the drag on the message it began in;
                                            // the message under the pointer says whether it
                                            // crossed into others (whole messages then).
                                            let endpoint = ui
                                                .ctx()
                                                .pointer_interact_pos()
                                                .and_then(|p| {
                                                    self.list.find_item_index_by_y(
                                                        (p.y - paint_top).floor() as i32,
                                                    )
                                                })
                                                .filter(|&i| i != v.index)
                                                .and_then(|i| {
                                                    let m = self.messages.get(i)?;
                                                    Some(ListSelectionEndpoint {
                                                        item_id: to_hist_full(FullMsgId {
                                                            peer: self.peer_id,
                                                            msg: m.id,
                                                        }),
                                                        item_index: i,
                                                        text: FlatSelectionEndpoint::new(0, false),
                                                    })
                                                })
                                                .unwrap_or(ListSelectionEndpoint {
                                                    item_id: full_id,
                                                    item_index,
                                                    text: FlatSelectionEndpoint::new(
                                                        char_index, false,
                                                    ),
                                                });
                                            self.list.selection.update_drag(endpoint);
                                        }
                                        MessagePaintEvent::OpenComments(mid) => {
                                            events.push(InnerEvent::OpenComments(mid));
                                        }
                                        MessagePaintEvent::ClearTranslation(mid) => {
                                            events.push(InnerEvent::Translate {
                                                msg_id: mid,
                                                clear: true,
                                            });
                                        }
                                        MessagePaintEvent::OpenReactionsPicker { msg_id, pos } => {
                                            events.push(InnerEvent::OpenReactionsPicker {
                                                msg_id,
                                                pos,
                                            });
                                        }
                                        MessagePaintEvent::InlineKeyboard(act) => {
                                            events.push(InnerEvent::InlineKeyboard(act));
                                        }
                                        MessagePaintEvent::OpenInvoice { msg_id, invoice_id } => {
                                            events.push(InnerEvent::OpenInvoice {
                                                msg_id,
                                                invoice_id,
                                            });
                                        }
                                        MessagePaintEvent::UnlockPaidMedia {
                                            msg_id,
                                            stars_amount,
                                            title,
                                        } => {
                                            events.push(InnerEvent::UnlockPaidMedia {
                                                msg_id,
                                                stars_amount,
                                                title,
                                            });
                                        }
                                        MessagePaintEvent::TapInteractiveEmoji {
                                            msg_id,
                                            emoticon,
                                            anchor,
                                            outgoing,
                                        } => {
                                            events.push(InnerEvent::TapInteractiveEmoji {
                                                msg_id,
                                                emoticon,
                                                anchor,
                                                outgoing,
                                            });
                                        }
                                        MessagePaintEvent::ToggleSummary(mid) => {
                                            invalidated.push(mid);
                                            events.push(InnerEvent::ToggleSummary(mid));
                                        }
                                        MessagePaintEvent::AboutAiSummary(mid) => {
                                            events.push(InnerEvent::AboutAiSummary(mid));
                                        }
                                        MessagePaintEvent::RevealSpoilers(mid) => {
                                            let now = ui.input(|i| i.time);
                                            self.text_states
                                                .entry(mid)
                                                .or_default()
                                                .spoilers_revealed_at
                                                .get_or_insert(now);
                                        }
                                        MessagePaintEvent::ToggleQuote { msg_id, block } => {
                                            self.text_states
                                                .entry(msg_id)
                                                .or_default()
                                                .toggle_quote(block);
                                            // The bubble is measured with the quote's lines.
                                            invalidated.push(msg_id);
                                        }
                                    }
                                }

                                // Fact-check bubble footer (`data/components/factchecks.cpp`)
                                let extras = backend.as_layer233_extras().filter(|_| !scheduled);
                                if let Some(ex) = extras {
                                    ex.want_factcheck(self.peer_id, msg.id);
                                }
                                if let Some(ex) = extras
                                    && let Some(fc) = ex.cached_factcheck(self.peer_id, msg.id)
                                {
                                    let expanded = self.expanded_factchecks.contains(&msg.id);
                                    // The card ends the text block, above the time line; the
                                    // reactions and the bottom info come below it (TGB-3022).
                                    // A message without text keeps the card at its bubble's
                                    // bottom, inside the bubble's padding.
                                    let text_rect = if msg_layout.text_rect.is_empty() {
                                        crate::history::bubble::hist_rect_to_egui(
                                            msg_layout.geometry,
                                            row_origin.x,
                                            row_origin.y,
                                        )
                                        .shrink2(Vec2::new(10.0, 8.0))
                                    } else {
                                        crate::history::bubble::hist_rect_to_egui(
                                            msg_layout.text_rect,
                                            row_origin.x,
                                            row_origin.y,
                                        )
                                    };
                                    // With reactions in the bubble the time sits by them, so
                                    // no time line is reserved under the text block.
                                    let date_line = if msg.reactions.is_empty() {
                                        msg_layout.bottom_info.current_size.height as f32
                                    } else {
                                        0.0
                                    };
                                    let fc_rect = crate::history::factcheck::factcheck_rect(
                                        text_rect,
                                        crate::history::factcheck::factcheck_reserved_height(
                                            &fc, expanded,
                                        ),
                                        date_line,
                                    );
                                    let can_edit = crate::history::factcheck::can_edit_factcheck(
                                        ex.can_edit_factcheck_config(),
                                        matches!(peer.summary.kind, PeerKind::Channel),
                                        !msg.is_service(),
                                        msg.media.as_ref(),
                                    );
                                    if let Some(fc_ev) =
                                        crate::history::factcheck::paint_factcheck_footer(
                                            ui,
                                            msg.id,
                                            &fc,
                                            expanded,
                                            can_edit,
                                            fc_rect,
                                            msg_layout.has_out_layout,
                                            colors,
                                        )
                                    {
                                        match fc_ev {
                                            crate::history::factcheck::FactCheckFooterAction::ToggleExpand(mid) => {
                                                if !self.expanded_factchecks.remove(&mid) {
                                                    self.expanded_factchecks.insert(mid);
                                                }
                                                invalidated.push(mid);
                                            }
                                            crate::history::factcheck::FactCheckFooterAction::Edit(mid) => {
                                                events.push(InnerEvent::EditFactCheck(mid));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if let Some(offer) = self.offers.get(&msg.id)
                        && let Some(action) = place::paint_offer(
                            ui,
                            msg,
                            offer,
                            self.offers_to_us,
                            row_rect,
                            self.last_painted_bubble_rects.get(&msg.id).copied(),
                            colors,
                        )
                    {
                        events.push(InnerEvent::Offer(action));
                    }

                    // The circle at the right end of each message (`Message::draw`).
                    if show_selection_checks && !msg.is_service() {
                        let size = st::msg_selection_check.size.raw() as f32;
                        let bubble = self.last_painted_bubble_rects.get(&msg.id);
                        let bottom = bubble.map_or(row_rect.bottom(), |rect| rect.bottom());
                        let right = row_rect.right()
                            - (st::msg_selection_offset.raw() as f32 - size) / 2.0
                            - (st::msg_padding.right.raw() / 2) as f32
                            - st::history_scroll.deltax.raw() as f32;
                        let bottom = bottom - st::msg_selection_bottom_skip.raw() as f32;
                        let place = Rect::from_min_max(
                            Pos2::new(right - size, bottom - size),
                            Pos2::new(right, bottom),
                        );
                        paint_selection_checkbox(ui.painter(), place, sel.is_full(), colors);
                    }

                    // Bubble hover corner quick actions (Reply / React / Forward).
                    if !show_selection_checks
                        && !msg.is_service()
                        && let Some(&bubble_rect) = self.last_painted_bubble_rects.get(&msg.id)
                    {
                        // Over the bubble, or over the buttons, which stand out of its corners.
                        let over = bubble_rect.expand2(Vec2::new(25.0, 12.0));
                        let shown = self.bubble_hover_quick_actions.shown_for(msg.id);
                        let area = if shown { over } else { bubble_rect };
                        // The buttons reach into the rows above and below, and keep the pointer there.
                        let with_menu = self.corner_strip.has_menu().then(|| self.corner_strip.message());
                        let on_buttons_of = self
                            .corner_buttons
                            .as_ref()
                            .filter(|(_, places, frame)| {
                                frame + 1 >= ui.ctx().cumulative_frame_nr()
                                    && places.iter().any(|place| ui.rect_contains_pointer(*place))
                            })
                            .map(|(of, _, _)| *of)
                            .or(with_menu);
                        let row_hovered = match on_buttons_of {
                            Some(of) => of == msg.id,
                            None => {
                                (row_resp.hovered() || ui.rect_contains_pointer(row_rect))
                                    && ui.rect_contains_pointer(area)
                            }
                        };
                        let qa_opacity = self.bubble_hover_quick_actions.opacity_for(
                            msg.id,
                            row_hovered,
                            (now_ms as f64) * 0.001,
                            self.reduced_motion,
                        );
                        // Only the hovered row's fade needs frames: a row covered by the
                        // context menu stops being hovered before its fade finishes.
                        if row_hovered && self.bubble_hover_quick_actions.is_animating() {
                            ui.ctx().request_repaint();
                        }
                        if row_hovered
                            && let Some(wait) = self
                                .bubble_hover_quick_actions
                                .shows_in((now_ms as f64) * 0.001)
                        {
                            ui.ctx().request_repaint_after_secs(wait as f32 + 0.01);
                        }
                        let has_right_layout = !invalidated.contains(&msg.id)
                            && matches!(
                                self.layout_cache.get(&msg.id).map(|cached| &cached.layout),
                                Some(CachedItemLayout::Message(l)) if l.has_right_layout
                            );
                        let mut corner_buttons = Vec::new();
                        let mut corner_reaction = None;
                        if qa_opacity > 0.02
                            && let Some(qa_out) =
                                crate::history::quick_action::show_bubble_hover_quick_actions(
                                    ui,
msg,
                                    crate::history::quick_action::CornerButtons {
                                        reply: self.corner_reply
                                            && !has_right_layout
                                            && !msg.outgoing
                                            && matches!(peer.summary.kind, PeerKind::Group)
                                            && peer.summary.can_send,
                                        reaction: self.corner_reaction,
                                        has_share_button: msg.is_post,
                                        has_right_layout,
                                        place: (bubble_rect, row_rect),
                                    },
                                    qa_opacity,
                                    colors,
                                    &mut corner_buttons,
                                    &mut corner_reaction,
                                )
                        {
                            match qa_out {
                                crate::history::quick_action::HistoryQuickActionOutcome::Reply(
                                    mid,
                                ) => {
                                    events.push(InnerEvent::Reply(mid));
                                }
                                crate::history::quick_action::HistoryQuickActionOutcome::React {
                                    msg_id,
                                    emoji,
                                } => {
                                    events.push(InnerEvent::ToggleReaction { msg_id, emoji });
                                }
                                crate::history::quick_action::HistoryQuickActionOutcome::Forward(
                                    mid,
                                ) => {
                                    events.push(InnerEvent::Forward(vec![mid]));
                                }
                            }
                        }
                        if let Some(button) = corner_reaction {
                            corner_reaction_at = Some((msg.id, button, qa_opacity));
                        }
                        if !corner_buttons.is_empty() || corner_reaction.is_some() {
                            let frame = ui.ctx().cumulative_frame_nr();
                            self.corner_buttons = Some((msg.id, corner_buttons, frame));
                        }
                    }

                    let mut range_to = None;
                    // Row-level right-click context menu, double-click quick action & multi-select click.
                    let row_secondary_clicked = row_resp.secondary_clicked()
                        || (ui.rect_contains_pointer(row_rect)
                            && ui.ctx().input(|i| i.pointer.secondary_clicked()));
                    if row_secondary_clicked
                        && !star_clicked
                        && !msg.is_service()
                        && let Some(pos) = ui.ctx().pointer_interact_pos()
                    {
                        let part = match self.layout_cache.get(&msg.id).map(|c| &c.layout) {
                            Some(CachedItemLayout::Message(layout)) if !part_ids.is_empty() => {
                                album::part_at(layout, row_origin, pos)
                            }
                            _ => None,
                        };
                        let part = part.and_then(|index| part_ids.get(index).copied());
                        open_context_menu_for = Some((msg.id, part, pos));
                    } else if row_resp.double_clicked()
                        && !show_selection_checks
                        && !msg.is_service()
                        && let Some(qa_out) =
                            crate::history::quick_action::resolve_double_click_action(
                                self.chat_quick_action,
                                msg,
                                &self.quick_reaction_emoji,
                            )
                    {
                        match qa_out {
                            crate::history::quick_action::HistoryQuickActionOutcome::Reply(mid) => {
                                events.push(InnerEvent::Reply(mid));
                            }
                            crate::history::quick_action::HistoryQuickActionOutcome::React {
                                msg_id,
                                emoji,
                            } => {
                                events.push(InnerEvent::ToggleReaction { msg_id, emoji });
                            }
                            crate::history::quick_action::HistoryQuickActionOutcome::Forward(
                                mid,
                            ) => {
                                events.push(InnerEvent::Forward(vec![mid]));
                            }
                        }
                    } else if row_resp.clicked() && !msg.is_service() {
                        let shift_held = ui.ctx().input(|i| i.modifiers.shift);
                        if shift_held && (show_selection_checks || self.selection_anchor.is_some())
                        {
                            range_to = Some(msg.id);
                        } else if show_selection_checks || shift_held {
                            clicked_row = Some(msg.id);
                        }
                    }
                    if let Some(view) = album {
                        self.albums.put(view.message.id, view);
                    }
                    if let Some(id) = clicked_part {
                        self.toggle_select_message(id);
                    }
                    if let Some(id) = range_to {
                        self.select_range_to(id);
                    }
                    if let Some(id) = clicked_row {
                        self.toggle_select_with_album(id);
                    }

                    painted_this_frame += 1;
                }

                // Over every message (`Reactions::Manager::paint` after the list).
                if let Some((msg_id, button, opacity)) = corner_reaction_at {
                    let place = corner_strip::StripPlace {
                        button,
                        visible: ui.clip_rect(),
                        opacity,
                        now: (now_ms as f64) * 0.001,
                        reduced_motion: self.reduced_motion,
                    };
                    let list = || backend.reaction_strip_emojis(Some(self.peer_id));
                    self.corner_strip
                        .follow(msg_id, &self.quick_reaction_emoji, list);
                    let mut keeps = Vec::new();
                    let emoji = self.assets.emoji();
                    let picked = self
                        .corner_strip
                        .show(ui, &place, emoji, colors, &mut keeps);
                    if let Some((_, places, _)) = &mut self.corner_buttons {
                        places.append(&mut keeps);
                    }
                    if picked.is_some() {
                        self.bubble_hover_quick_actions.hide();
                        self.corner_strip = corner_strip::CornerStrip::default();
                    }
                    events.extend(picked.map(|picked| match picked {
                        corner_strip::StripAction::React(key) if key == PAID_REACTION_KEY => {
                            InnerEvent::OpenPaidReactions(msg_id)
                        }
                        corner_strip::StripAction::React(emoji) => {
                            InnerEvent::ToggleReaction { msg_id, emoji }
                        }
                        corner_strip::StripAction::SetQuick(key) => {
                            InnerEvent::SetQuickReaction(key)
                        }
                    }));
                } else {
                    self.corner_strip = corner_strip::CornerStrip::default();
                }

                for id in invalidated {
                    self.layout_cache.remove(&id);
                }
                self.trim_paint_caches();

                // Pause any inline GIFs / round videos / stickers that scrolled offscreen.
                self.media_runtime.finish_frame(now_ms);
                if let Some(ref mut tracker) = self.read_metrics {
                    let finalized = tracker.end_batch();
                    if !finalized.is_empty() && !self.is_scheduled() {
                        backend.report_read_metrics(self.peer_id, finalized);
                    }
                }

                ui.set_opacity(base_opacity);
                // Phase 3: Sticky userpics (`HistoryList::enumerate_userpics`): groups, and every
                // chat in the wide layout (`hasFromPhoto`).
                if show_sender_in_chat || self.layout_wide {
                    let ui_colors = colors.ui_colors();
                    let userpics = self.list.enumerate_userpics(vis_top, vis_bottom);
                    self.painted_userpics.clear();
                    for up in userpics {
                        if let Some(msg) = self.messages.get(up.item_index) {
                            let avatar_rect = Rect::from_min_size(
                                Pos2::new(
                                    content_rect.min.x + HISTORY_PHOTO_LEFT as f32,
                                    paint_top + up.top as f32 + row_shift(up.item_index),
                                ),
                                Vec2::splat(MSG_PHOTO_SIZE as f32),
                            );
                            self.painted_userpics.push((msg.id, avatar_rect));
                            if !tg_ui::userpic_images::paint_userpic_image_in_shape(
                                ui.painter(),
                                avatar_rect,
                                msg.from_id.0,
                            ) {
                                // `EmptyUserpic::UserpicColor(peer->colorIndex())`.
                                EmptyUserpic::for_color_index(
                                    crate::history::name_line::sender_accent(msg).index,
                                    &msg.sender_name,
                                    &ui_colors,
                                )
                                .paint_for_peer(ui.painter(), avatar_rect, msg.from_id.0);
                            }
                        }
                    }
                }
                let spilled = ui.min_rect();
                if spilled.min.y < content_rect.min.y - 1.0
                    || spilled.max.y > content_rect.max.y + 1.0
                {
                    tracing::debug!(
                        ?spilled,
                        ?content_rect,
                        painted = ?self.painted_msg_ids,
                        "history rows placed widgets outside the list"
                    );
                }
            });
            debug_assert_eq!(out.id, expected_scroll_id);
            out
        });

        self.reaction_userpics = reaction_userpics_slot;
        self.last_frame_laid_out_count = laid_out_this_frame;
        self.last_frame_painted_count = painted_this_frame;

        // Track scroll state & bottom-edge detection before read-marking checks so `scrolled_up`
        // reflects this frame's actual scroll position.
        self.scroll_offset_y = scroll_out.inner.state.clamped_offset().y;
        self.drive_text_drag(ui.ctx(), list_rect);
        if let Some(id) = self.selection_press
            && !ui.input(|i| i.pointer.primary_down())
        {
            self.selection_press = None;
            // `mouseActionFinish`: only when the pointer did not leave.
            if ui.input(|i| i.pointer.primary_clicked()) {
                self.toggle_select_with_album(id);
            }
        }
        if anchor_shift != 0 {
            // The scroll area takes the correction on the next frame, on top of whatever the
            // wheel added this frame.
            self.scroll_offset_y = (self.scroll_offset_y + anchor_shift as f32).max(0.0);
            self.pending_scroll_y = Some(self.scroll_offset_y);
        }
        let vis_top = self.scroll_offset_y.round() as i32;
        let vis_bot = (self.scroll_offset_y + viewport_h).round() as i32;
        // Coming back down to the bottom of a chat with many pages loaded drops the oldest of
        // them, so the scroll bar is sized from what is around the bottom again (TGB-2952).
        // The frame that gets there may still wait for a correction of the scroll: it stays due.
        self.unload_due =
            self.messages.len() > MAX_LOADED_AT_BOTTOM && (self.unload_due || self.scrolled_up);
        if self.unload_due
            && self.is_at_loaded_bottom(vis_bot)
            && !self.pending_scroll_to_bottom
            && self.pending_scroll_y.is_none()
        {
            self.unload_due = false;
            self.unload_oldest_messages(KEEP_LOADED_AFTER_UNLOAD);
            self.pending_scroll_to_bottom = true;
            ui.ctx().request_repaint();
        }
        self.paint_scroll_date(ui, list_rect, now_ms, now_unix, colors, &fonts);
        let total_h = self.list.total_height();
        self.last_scroll_metrics = ScrollMetrics {
            offset: self.scroll_offset_y,
            content_height: scroll_out.inner.content_size.y,
            viewport_height: scroll_out.inner.inner_rect.height(),
            list_height: total_h,
            loaded_messages: self.messages.len(),
        };
        self.scrolled_up = (total_h - vis_bot) > 120;
        self.check_reply_returns(vis_top, vis_bot);

        // `markingContentsRead`: the window is focused and the user can see the chat (no box,
        // layer or overlay, not minimized, not idle; set by the window each frame).
        let window_focused = ui.ctx().input(|i| i.focused) && self.is_marking_as_read();

        // `HistoryInner::paintEvent` -> `Reactions::poll(item, now)`: the shown messages'
        // reactions are refreshed every `kPollEach` (the backend skips those not due).
        if !self.painted_msg_ids.is_empty() && !self.is_scheduled() {
            backend.poll_painted_reactions(self.peer_id, &self.painted_msg_ids);
        }

        // `HistoryInner::paintEvent` marks shown messages with unread reactions as read
        // (`readContents`), which clears the floating "♥ N" button and the chat-row badge.
        // Only while the window is active (`markingAsViewed`), and only when the set changed.
        if self.painted_msg_ids != self.reactions_read_for && window_focused && !self.is_scheduled()
        {
            self.reactions_read_for.clone_from(&self.painted_msg_ids);
            if !self.painted_msg_ids.is_empty()
                && let Err(err) =
                    backend.mark_visible_reactions_read(self.peer_id, &self.painted_msg_ids)
            {
                tracing::debug!("mark_visible_reactions_read failed: {err}");
            }
        }

        // `Api::ViewsManager::scheduleIncrement`: once for each post, and again when the chat is
        // opened anew (`removeIncremented`).
        if window_focused && !self.is_scheduled() && !self.posts_shown.is_empty() {
            let (peer_id, counted) = &mut self.posts_counted;
            let is_opened = *peer_id != Some(self.peer_id);
            // Comments and topics are a part of the chat they were opened from.
            if is_opened
                && self
                    .owner
                    .as_ref()
                    .is_none_or(|owner| owner.place.is_chat())
            {
                backend.remove_incremented_views(self.peer_id);
            }
            if is_opened || *counted != self.posts_shown {
                *peer_id = Some(self.peer_id);
                counted.clone_from(&self.posts_shown);
                backend.schedule_message_views_increment(self.peer_id, &self.posts_shown);
            }
        }

        // Mark visible unread messages as read when the window is focused
        // (`HistoryWidget::newItemAdded` / `HistoryInner::paintEvent` -> `readInboxTill`).
        // Like tdesktop (`history_inner_widget.cpp:1513-1515`), reading visible messages clears
        // the unread counter without destroying the `"Unread messages"` divider bar while the
        // chat remains open (it is cleared on close, send, or new arrival at bottom).
        // Only a shown unread incoming item advances the watermark (`readTill`,
        // `history_inner_widget.cpp:1489-1557`): a visible outgoing message must not mark an
        // off-screen incoming one read.
        if window_focused
            && (self.unread_count > 0 || peer.unread_count > 0 || self.owner.is_some())
            && let Some(max_id) = self.read_till_shown
            && max_id > self.last_inbox_read_sent
        {
            self.last_inbox_read_sent = max_id;
            match self.owner {
                Some(owner) => backend.mark_place_read(owner.place, max_id),
                None => backend.mark_history_read(self.peer_id, max_id),
            }
            if self.list.loaded_at_bottom && !self.scrolled_up {
                self.unread_count = 0;
            }
        }

        // Paint interactive emoji tap burst overlays above the message list.
        self.emoji_interactions
            .paint_overlays(ui, list_rect, now_ms.max(0) as u64, colors);

        // Automatic preload triggers (`HistoryList::check_preload`).
        let preload = self.list.check_preload(vis_top, vis_bot);
        if preload.preload_top {
            self.load_older_slice(backend, peer.summary.kind);
        } else if preload.preload_bottom {
            self.load_newer_slice(backend, peer.summary.kind);
        }

        // Handle reply-header jump clicks.
        if let Some((_, tid)) = jump_to_msg.filter(|_| scheduled) {
            // A number of this list is another message.
            events.push(InnerEvent::ShowInChat(tid));
        } else if let Some((from, tid)) = jump_to_msg {
            // `HistoryWidget::pushReplyReturn`.
            self.reply_returns.push(from);
            self.jump_to_message(tid, backend, peer.summary.kind, now_ms);
        }
        events.extend(self.upload_to_stop.take().map(InnerEvent::StopUpload));
        if std::mem::take(&mut self.jump_missed) {
            events.push(InnerEvent::Copied(tg_lang::tr::lng_message_not_found()));
        }

        // The buttons beside an album forward all of it (`forwardAsGroup`).
        for event in &mut events {
            if let InnerEvent::Forward(ids) = event
                && let &[id] = ids.as_slice()
            {
                *ids = self.albums.ids_with(id);
            }
        }

        // Right-click context menu (`PopupMenuState` from `tg-ui`).
        let ui_colors = colors.ui_colors();
        let menu_style = PopupMenuStyle::default_popup(&ui_colors);
        let now_unix_secs = (now_ms / 1000).max(0);
        if let Some((mid, part, pos)) = open_context_menu_for {
            self.context_menu_msg = Some(mid);
            self.context_menu_part = part;
            self.context_menu_pos = pos;
            let menu_msg = self
                .index_of(mid)
                .and_then(|index| self.messages.get(index));
            // An answer about the menu that was open before has no place in this one.
            self.context_menu_waits = None;
            self.context_menu_engagement = menu_msg.filter(|_| !scheduled).map(|m| {
                let rules = backend.readers_rules(peer.summary.id);
                let (info, ask) = ContextMenuEngagementInfo::begin(peer, rules, m, now_unix_secs);
                self.context_menu_waits = ask.map(|ask| Later::read_in_chat(&*backend, ask));
                info
            });
            self.context_menu.open_at(ui.ctx(), pos, &menu_style);
            self.context_menu_opened_frame = ui.ctx().cumulative_frame_nr();
        }

        match self
            .context_menu_waits
            .as_ref()
            .map(|w| w.poll_in_chat(&*backend))
        {
            Some(Progress::Done(info)) => {
                self.context_menu_waits = None;
                self.context_menu_engagement = Some(info);
            }
            Some(Progress::Lost) => {
                self.context_menu_waits = None;
                self.context_menu_engagement = None;
            }
            Some(Progress::Waiting) | None => {}
        }
        if let Some(target_id) = self.context_menu_msg
            && let Some(target_msg) = self.menu_message(target_id)
        {
            // What is done with one picture or file, and whose text the menu is about.
            let part_id = self
                .context_menu_part
                .filter(|&id| self.albums.leader(id) == target_id)
                .unwrap_or(target_id);
            let text_id = match self.albums.of(target_id) {
                Some(view) if view.mode == GroupedMode::Grid || part_id == target_id => {
                    view.text_owner()
                }
                _ => part_id,
            };
            let group_ids = self.albums.ids_with(target_id);
            let has_quote_sel = self.selected_quote_for_msg(text_id).is_some();
            let ref_now_unix = now_unix_secs.max(i64::from(target_msg.date_unix) + 60);
            let mut items = if scheduled {
                place::scheduled_menu_items(&target_msg, peer)
            } else {
                build_context_menu_items(&target_msg, peer, has_quote_sel)
            };
            if group_ids.len() > 1 && self.context_menu_part.is_none() {
                // The menu of a whole album has nothing about one file.
                items
                    .retain(|item| !matches!(item, MenuItem::Action { id, .. } if id == "save_as"));
            }
            if self.translate_button && !scheduled {
                add_translate_item(&mut items, &target_msg);
            }
            let upon = self.upon_selected(target_id, self.context_menu_part);
            let selected: Vec<MsgId> = self.selected_msg_ids();
            copy_selection::apply_upon_selected(&mut items, upon);
            if matches!(upon, UponSelected::Items | UponSelected::Beside)
                && self.list.selection.has_selected_items()
            {
                let every = |action: &str| {
                    selected
                        .iter()
                        .filter_map(|&id| self.index_of(id))
                        .all(|i| {
                            let of_one = if scheduled {
                                place::scheduled_menu_items(&self.messages[i], peer)
                            } else {
                                build_context_menu_items(&self.messages[i], peer, false)
                            };
                            copy_selection::has_action(&of_one, action)
                        })
                };
                copy_selection::menu_of_selected(
                    &mut items,
                    upon,
                    every("forward"),
                    every("delete"),
                );
                if scheduled && upon == UponSelected::Items {
                    let can_move =
                        selected.len() <= copy_selection::RESCHEDULE_LIMIT && every("reschedule");
                    copy_selection::add_scheduled_selected(
                        &mut items,
                        every("send_now"),
                        can_move.then_some(selected.len()),
                    );
                }
            }
            let allows_forwarding = backend.peer_allows_forwarding(self.peer_id);
            copy_restriction::drop_restricted_copy_items(
                &mut items,
                copy_restriction::restricts(allows_forwarding, &target_msg),
                copy_restriction::restricts_any(allows_forwarding, self.selection_messages()),
            );
            if let Some(ref eng) = self.context_menu_engagement
                && eng.peer_id == self.peer_id
                && eng.msg_id == target_id
            {
                eng.append_menu_items(&mut items, ref_now_unix);
            }
            crate::history::read_receipts::append_when_edited(
                &mut items,
                &target_msg,
                ref_now_unix,
            );
            // `Data::LookupPossibleReactions`: favourite first, then `messages.getTopReactions`,
            // then the rest of the available reactions allowed in this chat.
            let strip: Vec<String> = backend
                .reaction_strip_emojis(Some(self.peer_id))
                .into_iter()
                .take(if scheduled {
                    0
                } else {
                    CONTEXT_STRIP_MAX_REACTIONS
                })
                .collect();
            if let Some(triggered) = self.show_message_menu(ui.ctx(), &items, &strip, &menu_style) {
                let picked = triggered.strip_prefix(CONTEXT_STRIP_REACTION_PREFIX);
                if picked == Some(PAID_REACTION_KEY) {
                    // `HistoryInner::reactionChosen`: Stars are chosen in the box.
                    events.push(InnerEvent::OpenPaidReactions(target_id));
                } else if let Some(emoji) = picked {
                    self.reaction_picked_at = ui.ctx().pointer_latest_pos();
                    events.push(InnerEvent::ToggleReaction {
                        msg_id: target_id,
                        emoji: emoji.to_owned(),
                    });
                }
                match triggered.as_str() {
                    crate::history::read_receipts::MENU_ID_SEEN_BY => {
                        let readers = self
                            .context_menu_engagement
                            .as_ref()
                            .and_then(|e| e.group_readers.clone())
                            .unwrap_or_default();
                        events.push(InnerEvent::OpenSeenBy {
                            msg_id: target_id,
                            readers,
                        });
                    }
                    crate::history::read_receipts::MENU_ID_READ_AT => {
                        if let Some(status) = self
                            .context_menu_engagement
                            .as_ref()
                            .and_then(|e| e.dm_read_date)
                        {
                            events.push(InnerEvent::OpenReadDateStatus(status));
                        }
                    }
                    crate::history::read_receipts::MENU_ID_MESSAGE_AUTHOR => {
                        if let Some(author) = self
                            .context_menu_engagement
                            .as_ref()
                            .and_then(|e| e.message_author.clone())
                        {
                            events.push(InnerEvent::OpenMessageAuthor(author));
                        }
                    }
                    "react_more" => events.push(InnerEvent::OpenReactionsPicker {
                        msg_id: target_id,
                        pos: self.context_menu_pos,
                    }),
                    "who_reacted" => events.push(InnerEvent::OpenWhoReacted(target_id)),
                    "star_reaction" => {
                        events.push(InnerEvent::OpenPaidReactions(target_id));
                    }
                    "report_msg_reaction" => {
                        events.push(InnerEvent::ReportMessageReaction(target_id));
                    }
                    "remove_participant_reactions" => {
                        events.push(InnerEvent::RemoveParticipantReactions { msg_id: target_id });
                    }
                    "poll_voters" => events.push(InnerEvent::OpenPollVoters(target_id)),
                    "retract_vote" => events.push(InnerEvent::RetractPollVote(target_id)),
                    "stop_poll" => events.push(InnerEvent::StopPoll(target_id)),
                    "send_now" => {
                        let part = self.context_menu_part.map(|part| vec![part]);
                        let ids = part.unwrap_or_else(|| group_ids.clone());
                        events.push(InnerEvent::SendScheduledNow(ids));
                    }
                    "reschedule" => events.push(InnerEvent::Reschedule(vec![target_id])),
                    copy_selection::MENU_ID_SEND_NOW_SELECTED => {
                        events.push(InnerEvent::SendScheduledNow(selected.clone()));
                    }
                    copy_selection::MENU_ID_RESCHEDULE_SELECTED => {
                        events.push(InnerEvent::Reschedule(selected.clone()));
                    }
                    "reply" => events.push(InnerEvent::Reply(part_id)),
                    "draw_to_reply" => events.push(InnerEvent::DrawToReply(part_id)),
                    "reply_quote" => {
                        if let Some(quote) = self.selected_quote_for_msg(text_id) {
                            events.push(InnerEvent::ReplyWithQuote {
                                msg_id: text_id,
                                quote,
                            });
                        } else {
                            events.push(InnerEvent::Reply(target_id));
                        }
                    }
                    "open_comments" => events.push(InnerEvent::OpenComments(target_id)),
                    "edit" => events.push(InnerEvent::Edit(text_id)),
                    // `copyContextText`: the whole message; `copySelectedText`: the selection,
                    // and a copy of selected messages ends the selection.
                    "copy_text" | copy_selection::MENU_ID_COPY_SELECTED => {
                        let selected = triggered == copy_selection::MENU_ID_COPY_SELECTED;
                        let copy = if selected {
                            self.selection_copy()
                        } else {
                            copy_selection::items_copy(&[&target_msg])
                        };
                        if let Some(copy) = copy {
                            ui.ctx().copy_text(copy.clipboard);
                            events.push(InnerEvent::CopiedRich {
                                summary: String::new(),
                                rich: copy.rich,
                            });
                        }
                        if selected && self.list.selection.has_selected_items() {
                            self.clear_selection();
                        }
                    }
                    "copy_link" => {
                        events.push(InnerEvent::CopyMessageLink(target_id));
                    }
                    "translate" => {
                        if target_msg.extra.translated_text.is_some() {
                            events.push(InnerEvent::Translate {
                                msg_id: text_id,
                                clear: true,
                            });
                        } else {
                            events.push(InnerEvent::OpenTranslateModal(text_id));
                        }
                    }
                    // `forwardAsGroup`, `reportAsGroup`, `deleteAsGroup`: all of an album.
                    "forward" => events.push(InnerEvent::Forward(group_ids.clone())),
                    copy_selection::MENU_ID_FORWARD_SELECTED => {
                        events.push(InnerEvent::Forward(selected.clone()));
                        self.clear_selection();
                    }
                    copy_selection::MENU_ID_DELETE_SELECTED => {
                        events.push(InnerEvent::Delete(selected.clone()));
                    }
                    copy_selection::MENU_ID_CLEAR_SELECTION => self.clear_selection(),
                    "pin" => events.push(InnerEvent::TogglePin {
                        msg_id: target_id,
                        unpin: target_msg.is_pinned,
                    }),
                    "select" if part_id != target_id || self.context_menu_part.is_some() => {
                        self.toggle_select_message(part_id);
                    }
                    "select" => self.toggle_select_with_album(target_id),
                    "save_as" => {
                        let fname = suggested_save_name(&target_msg);
                        events.push(InnerEvent::SaveAs {
                            msg_id: part_id,
                            file_name: fname,
                        });
                    }
                    "save_gif" => events.push(InnerEvent::SaveGif(part_id)),
                    "fave_sticker" => events.push(InnerEvent::FaveSticker(target_id)),
                    "save_ringtone" => events.push(InnerEvent::SaveRingtone(part_id)),
                    "report" => events.push(InnerEvent::Report(group_ids.clone())),
                    "moderate" => {
                        let ids = if upon == UponSelected::Items {
                            let mut selected: Vec<MsgId> = self
                                .messages
                                .iter()
                                .filter(|m| {
                                    can_moderate_message(m, peer)
                                        && self.list.selection.selected_items.contains(
                                            &to_hist_full(FullMsgId {
                                                peer: self.peer_id,
                                                msg: m.id,
                                            }),
                                        )
                                })
                                .map(|m| m.id)
                                .collect();
                            if selected.is_empty() {
                                selected.push(target_id);
                            }
                            selected
                        } else {
                            group_ids.clone()
                        };
                        events.push(InnerEvent::Moderate(ids));
                    }
                    "block_from_replies" => {
                        let sender_name = if target_msg.sender_name.trim().is_empty() {
                            "User".to_owned()
                        } else {
                            target_msg.sender_name.clone()
                        };
                        events.push(InnerEvent::BlockFromReplies {
                            msg_id: target_id,
                            sender_name,
                        });
                    }
                    "delete" => events.push(InnerEvent::Delete(group_ids.clone())),
                    _ => {}
                }
            }
        }

        events
    }

    /// What the menu of row `id` is about: the message, or the album with the part the menu was
    /// opened on (`HistoryInner::showContextMenu`, `partItemOrLeader`).
    fn menu_message(&self, id: MsgId) -> Option<HistoryMessage> {
        let msg = self.index_of(id).and_then(|index| self.shown(index))?;
        let Some(view) = self.albums.of(id) else {
            return Some(msg.clone());
        };
        let mut msg = view.message_for_copy();
        if let Some(part) = self
            .context_menu_part
            .and_then(|part| view.parts.iter().find(|p| p.message.id == part))
        {
            msg.media = part.message.media.clone();
            if view.mode == GroupedMode::Column {
                msg.text = part.message.text.clone();
            }
        }
        Some(msg)
    }

    fn update_date_and_unread_heights(&mut self) {
        self.refresh_albums();
        let fonts = FontMetrics::default();
        let date_h = date_badge_height(&fonts);
        for (item, msg) in self.list.items_mut().iter_mut().zip(self.messages.iter()) {
            item.displayed_date_height = if item.attach_state.display_date {
                date_h
            } else {
                0
            };
            if let Some(cached) = self.layout_cache.get(&msg.id) {
                item.height = cached_layout_height(&cached.layout) + cached.footer;
                continue;
            }
            // Re-estimate height so date badges and unread bars are accounted for before first paint.
            let mut est = match self.albums.of(msg.id) {
                Some(view) => estimate_album_height(view),
                None => estimate_initial_height(msg),
            };
            if item.attach_state.display_date {
                est += date_h;
            }
            if item.has_unread_bar {
                est += unread_bar_height();
            }
            item.height = est;
        }
        self.list.relayout_positions();
    }

    /// Whether the next paint puts the "Unread messages" bar at the top of the view.
    #[must_use]
    pub const fn opens_at_unread_bar(&self) -> bool {
        self.pending_scroll_to_unread_bar
    }

    #[allow(clippy::too_many_arguments)]
    fn ensure_item_laid_out(
        &mut self,
        ui: &Ui,
        index: usize,
        viewport_w: i32,
        is_chat_wide: bool,
        peer: &HistoryPeerInfo,
        colors: &HistoryColors,
        fonts: &FontMetrics,
        factcheck_extra_h: i32,
        summary_entry: Option<&MessageSummaryEntry>,
    ) -> bool {
        let own = &self.messages[index];
        let item = &self.list.items()[index];
        if item.attach_meta.is_hidden {
            return false;
        }
        let is_scheduled = self.is_scheduled();
        let album = self.albums.view_mut(own.id);
        // The whole album is laid out as the message that draws it.
        let whole;
        let msg = match &album {
            Some(view) => {
                whole = view.message.clone();
                &whole
            }
            None => own,
        };
        let show_sender_in_chat = matches!(peer.summary.kind, PeerKind::Group);
        let has_transcribe = (self.voice_state).sync_transcribe_button(msg, is_scheduled);
        let transcribe_h =
            has_transcribe.then(|| expanded_transcribe_height(msg, &self.voice_state));
        let expanded_quotes = self
            .text_states
            .get(&msg.id)
            .map_or(&[][..], |state| &state.expanded_quotes);
        let cached = compute_item_layout_egui_with_quotes(
            ui,
            msg,
            item,
            viewport_w,
            is_chat_wide,
            show_sender_in_chat,
            colors,
            fonts,
            factcheck_extra_h,
            transcribe_h,
            summary_entry,
            expanded_quotes,
            self.large_emoji,
            album
                .filter(|view| view.mode == GroupedMode::Column)
                .map(|view| (view, &self.text_states)),
        );
        let msg = &self.messages[index];
        let footer = self.footer_height(msg.id);
        let new_h = cached_layout_height(&cached) + footer;
        let changed = self.list.items()[index].height != new_h;
        if changed {
            self.list.items_mut()[index].height = new_h;
        }
        self.layout_cache
            .insert(msg.id, CachedItem::new(cached, footer));
        changed
    }

    fn sync_summary_state_for(&mut self, index: usize, backend: &dyn HistoryBackend) {
        let msg = &self.messages[index];
        if msg.extra.summary_from_language.is_none()
            && !self.summary_fingerprints.contains_key(&msg.id)
        {
            return;
        }
        let fp = self
            .summary_of(msg.id, backend)
            .map(|e| (e.shown, e.loading, e.text.text.len()));
        if self.summary_fingerprints.get(&msg.id).copied() != fp {
            match fp {
                Some(v) => {
                    self.summary_fingerprints.insert(msg.id, v);
                }
                None => {
                    self.summary_fingerprints.remove(&msg.id);
                }
            }
            self.layout_cache.remove(&msg.id);
        }
    }

    /// What the account may transcribe. Voice messages are narrower without the button.
    fn sync_transcribe_limits(&mut self, backend: &dyn HistoryBackend) {
        let limits = backend.transcribe_limits(Some(self.peer_id));
        let was = std::mem::replace(&mut self.voice_state.transcribe_limits, limits);
        let offers = |limits: TranscribeLimitsView| {
            let max = limits.trials_max_secs;
            (
                limits.offers_voice(0),
                limits.offers_voice(u32::MAX),
                limits.offers_round(),
                max,
            )
        };
        if offers(was) == offers(limits) {
            return;
        }
        for msg in &self.messages {
            if let Some(HistoryMedia::Voice(_) | HistoryMedia::RoundVideo(_)) = msg.media {
                self.layout_cache.remove(&msg.id);
            }
        }
    }

    fn sync_voice_transcription_for(&mut self, index: usize, backend: &dyn HistoryBackend) {
        if self.is_scheduled() {
            return;
        }
        let msg = &self.messages[index];
        if matches!(
            msg.media,
            Some(HistoryMedia::Voice(_) | HistoryMedia::RoundVideo(_))
        ) {
            let fetched = backend.transcribe_audio_state(self.peer_id, msg.id);
            let prev = self.voice_state.transcriptions.get(&msg.id);
            if prev != fetched.as_ref() {
                match fetched {
                    Some(entry) => {
                        self.voice_state.transcriptions.insert(msg.id, entry);
                    }
                    None => {
                        self.voice_state.transcriptions.remove(&msg.id);
                    }
                }
                self.layout_cache.remove(&msg.id);
            }
        }
    }

    /// The list items, in message order (tests).
    #[cfg(test)]
    pub(crate) fn list_items(&self) -> &[HistoryListItem] {
        self.list.items()
    }

    /// Recomputes which messages show a userpic (`hasFromPhoto` depends on the chat being wide)
    /// and the attachments that decide where it is drawn.
    fn refresh_from_photos(&mut self, is_group: bool) {
        let wide = self.layout_wide;
        for (item, msg) in self.list.items_mut().iter_mut().zip(&self.messages) {
            item.has_from_photo = has_from_photo(msg, is_group, wide);
        }
        self.list.recount_attachments();
    }

    fn factcheck_extra_height(&self, msg_id: MsgId, backend: &dyn HistoryBackend) -> i32 {
        backend
            .as_layer233_extras()
            .filter(|_| !self.is_scheduled())
            .and_then(|ex| ex.cached_factcheck(self.peer_id, msg_id))
            .map_or(0, |fc| {
                crate::history::factcheck::factcheck_reserved_height(
                    &fc,
                    self.expanded_factchecks.contains(&msg_id),
                )
            })
    }
}

fn cached_layout_height(cached: &CachedItemLayout) -> i32 {
    match cached {
        CachedItemLayout::Message(m) => m.current_size.height.max(24),
        CachedItemLayout::Service(s) => s.current_size.height.max(24),
    }
}

fn build_list_item(
    msg: &HistoryMessage,
    is_group: bool,
    large_emoji: bool,
    chat_wide: bool,
) -> HistoryListItem {
    let full_id = to_hist_full(FullMsgId {
        peer: msg.peer_id,
        msg: msg.id,
    });
    let pos = MessagePosition {
        full_id,
        date: msg.date_unix,
    };
    let unwrapped = (matches!(
        msg.media,
        Some(HistoryMedia::Sticker(_) | HistoryMedia::RoundVideo(_))
    ) && msg.text.is_empty())
        || crate::history::large_emoji::large_emoji_of(msg, large_emoji).is_some();
    let meta = AttachMetadata {
        date: msg.date_unix,
        date_time: LocalDateTime::from_unix_local(i64::from(msg.date_unix)),
        from: to_hist_peer(msg.from_id),
        display_from: Some(to_hist_peer(msg.from_id)),
        has_out_layout: msg.outgoing && !msg.is_post,
        is_service: msg.is_service(),
        is_forwarded: msg.forward.is_some(),
        has_visible_inline_markup: msg
            .extra
            .reply_markup
            .as_ref()
            .is_some_and(|m| m.is_inline()),
        unwrapped,
        ..AttachMetadata::default()
    };
    let mut item = HistoryListItem::new(full_id, pos, meta, estimate_initial_height(msg));
    item.has_from_photo = has_from_photo(msg, is_group, chat_wide);
    item
}

/// `Message::hasFromPhoto` in the history: no userpic for service messages or channel posts; in
/// a wide chat (`ElementChatMode::Wide`, every message on the left) every message has one,
/// outgoing too; otherwise incoming messages of groups.
fn has_from_photo(msg: &HistoryMessage, is_group: bool, chat_wide: bool) -> bool {
    if msg.is_service() || msg.is_post {
        return false;
    }
    chat_wide || (is_group && !msg.outgoing)
}

fn estimate_album_height(view: &AlbumView) -> i32 {
    let files = match view.mode {
        GroupedMode::Grid => 0,
        GroupedMode::Column => view
            .parts
            .iter()
            .map(|part| estimate_initial_height(&part.message) - 36)
            .sum(),
    };
    estimate_initial_height(&view.message) + files
}

fn estimate_initial_height(msg: &HistoryMessage) -> i32 {
    if let Some(ref svc) = msg.service {
        return match svc {
            ServiceAction::SuggestBirthday { .. } => {
                crate::history::suggestion_cards::measure_birthday_suggestion_card(msg.outgoing).1
                    + 16
            }
            ServiceAction::SuggestProfilePhoto { .. } => {
                crate::history::suggestion_cards::measure_userpic_suggestion_card().1 + 16
            }
            _ => 36,
        };
    }
    let (_, text_h) = estimate_text_metrics(&msg.text.text, 340);
    let media_h = match &msg.media {
        Some(HistoryMedia::Photo(_)) => 260,
        Some(HistoryMedia::Album(_)) => 320,
        Some(HistoryMedia::Video(_)) => 240,
        Some(HistoryMedia::Document(d)) => {
            if d.thumb_rgb.is_some() {
                86
            } else {
                64
            }
        }
        Some(HistoryMedia::Voice(_)) => 66,
        Some(HistoryMedia::Sticker(_)) => 180,
        Some(HistoryMedia::Poll(p)) => {
            let above = if p.media.is_some() { 200 } else { 0 };
            110 + above + (p.options.len() as i32) * 38
        }
        Some(HistoryMedia::Location(_)) => 176,
        Some(HistoryMedia::Contact(_)) => 68,
        Some(HistoryMedia::RoundVideo(rv)) => rv.diameter_px.clamp(180, 240),
        Some(HistoryMedia::Game(_)) => 265,
        Some(HistoryMedia::TodoList(todo)) => {
            crate::history::todo::measure_todo_list_size(todo, 340).1
        }
        Some(HistoryMedia::Widget(w)) => {
            if w.height > 0 {
                w.height
                    .clamp(tg_tgw::TGW_MIN_HEIGHT as i32, tg_tgw::TGW_MAX_HEIGHT as i32)
            } else {
                tg_tgw::TGW_PLACEHOLDER_HEIGHT
            }
        }
        Some(HistoryMedia::Story(_)) => 106,
        Some(HistoryMedia::Giveaway(_)) => 210,
        Some(HistoryMedia::GiveawayResults(_)) => 185,
        Some(HistoryMedia::VideoStream(_)) => 184,
        None => 0,
    };
    let header_h =
        (if msg.reply.is_some() { 42 } else { 0 }) + (if msg.forward.is_some() { 20 } else { 0 });
    let react_h = if msg.reactions.is_empty() { 0 } else { 30 };
    let comm_h = if msg.is_post && msg.extra.replies_count.is_some() {
        40
    } else {
        0
    };
    let kb_h = msg
        .extra
        .reply_markup
        .as_ref()
        .filter(|m| m.is_inline())
        .map_or(0, |m| (m.rows.len() as i32) * 42 + 4);
    let lp_h = msg
        .extra
        .link_preview
        .as_ref()
        .map_or(0, |lp| link_preview_card_height(lp) + LINK_PREVIEW_SKIPS);
    (text_h + media_h + header_h + react_h + comm_h + kb_h + lp_h + 36).max(48)
}

fn expanded_transcribe_height(msg: &HistoryMessage, voice_state: &VoicePlaybackState) -> i32 {
    if let Some(entry) = voice_state.transcriptions.get(&msg.id) {
        if !entry.shown {
            return 0;
        }
        let failure;
        let text = if entry.failed || entry.too_long {
            failure = tg_app_core::user_error::transcribe_bubble_text(entry.too_long);
            failure.as_str()
        } else if entry.pending && entry.text.is_empty() {
            "Transcribing..."
        } else {
            entry.text.as_str()
        };
        let (_, h) = estimate_text_metrics(text, 240);
        let rate_h = if entry.can_rate { 24 } else { 0 };
        return h.max(20) + rate_h + 12;
    }
    if let Some(HistoryMedia::Voice(v)) = &msg.media
        && voice_state
            .transcription_expanded
            .get(&msg.id)
            .copied()
            .unwrap_or(false)
        && let Some(ref txt) = v.transcription
    {
        let (_, h) = estimate_text_metrics(txt, 240);
        return h.max(20) + 10;
    }
    0
}

/// `Element::textualMaxWidth` (`history_view_element.cpp:2935`): the caption's single-line width
/// with the bubble paddings, `0` without a caption. A caption under displayed media carries no
/// date skip block (`Message::validateTextSkipBlock`), so the time is not counted here.
fn media_textual_max_width(has_text: bool, text_max_width: i32) -> i32 {
    if has_text {
        MSG_PADDING.left + text_max_width.max(0) + MSG_PADDING.right
    } else {
        0
    }
}

/// `UnwrappedMedia` around `LargeEmoji` for an emoji-only message; `info_width` is the bottom
/// info's optimal width (`Element::infoWidth`).
fn large_emoji_media_input(
    emoji: &crate::history::large_emoji::LargeEmoji,
    info_width: i32,
) -> MediaInput {
    emoji.media_input(unwrapped_bottom_info_width(info_width))
}

/// `UnwrappedMedia::bottomInfoWidth` for the bottom info's optimal width.
fn unwrapped_bottom_info_width(info_width: i32) -> i32 {
    tg_history::consts::MSG_REPLY_PADDING.left
        + info_width
        + 2 * tg_history::consts::MSG_DATE_IMG_PADDING.x
}

/// Whether the text of `msg` is drawn above its photo, video or file.
pub(super) fn caption_is_above(msg: &HistoryMessage) -> bool {
    msg.extra.caption_above
        && matches!(
            msg.media,
            Some(
                HistoryMedia::Photo(_)
                    | HistoryMedia::Album(_)
                    | HistoryMedia::Video(_)
                    | HistoryMedia::Document(_)
                    | HistoryMedia::Voice(_)
            )
        )
}

fn build_media_input(
    msg: &HistoryMessage,
    has_header: bool,
    has_text: bool,
    text_max_width: i32,
    bottom_info_w: i32,
    info_width: i32,
    transcribe_text_height: Option<i32>,
) -> Option<MediaInput> {
    let media = msg.media.as_ref()?;
    let caption_w = media_textual_max_width(has_text, text_max_width);
    let above = has_text && caption_is_above(msg);
    let (has_header, text_below) = (has_header || above, has_text && !above);
    Some(match media {
        HistoryMedia::Photo(p) => MediaInput::Photo(PhotoInput {
            dimensions: Size::new(p.width, p.height),
            service_width: 0,
            has_bubble: has_header || has_text,
            min_width_for_media: bottom_info_w + 24,
            textual_max_width: caption_w,
            is_extended_video: false,
            hosted_instant_view: false,
        }),
        HistoryMedia::Album(items) => MediaInput::Grouped(GroupedMediaInput {
            mode: GroupedMode::Grid,
            part_sizes: items
                .iter()
                .map(|it| Size::new(it.width, it.height))
                .collect(),
            is_bubble_top: !has_header,
            is_bubble_bottom: !text_below,
            last_item_has_text: text_below,
            column_extra_bottom_info: false,
            hosted_instant_view: false,
        }),
        HistoryMedia::Video(v) => MediaInput::Gif(GifInput {
            kind: if v.is_gif {
                GifKind::Gif
            } else {
                GifKind::VideoFile
            },
            dimensions: Size::new(v.width, v.height),
            has_bubble: has_header || has_text,
            min_width_for_media: bottom_info_w + 24,
            info_width: bottom_info_w,
            hides_bottom_info: false,
            textual_max_width: caption_w,
            max_status_width: 110,
            is_streaming: false,
            unwrapped_additional_width: 0,
            reactions_optimal_width: 0,
            hosted_instant_view: false,
        }),
        HistoryMedia::Document(d) => {
            let status_w = (format_file_size(d.size_bytes).len() as i32) * 7;
            MediaInput::Document(DocumentInput {
                kind: if d.thumb_rgb.is_some() {
                    DocumentKind::Thumbed
                } else {
                    DocumentKind::File
                },
                is_bubble_top: !has_header,
                is_bubble_bottom: !text_below,
                name_width: (d.file_name.chars().count() as i32) * 8,
                max_status_width: status_w.max(60),
                status_width: status_w.max(60),
                thumbed_link_width: if d.thumb_rgb.is_some() { 64 } else { 0 },
                is_unread_media: false,
                has_transcribe_button: false,
                transcribe_text_height: 0,
                skip_block_width: bottom_info_w + 12,
                bottom_info_first_line_width: bottom_info_w,
            })
        }
        HistoryMedia::Voice(v) => {
            let status_w = (format_duration(v.duration_secs).len() as i32) * 7 + 8;
            MediaInput::Document(DocumentInput {
                kind: DocumentKind::Voice,
                is_bubble_top: !has_header,
                is_bubble_bottom: !text_below,
                name_width: 0,
                max_status_width: status_w,
                status_width: status_w,
                thumbed_link_width: 0,
                is_unread_media: v.is_unread,
                has_transcribe_button: transcribe_text_height.is_some(),
                transcribe_text_height: transcribe_text_height.unwrap_or(0),
                skip_block_width: bottom_info_w + 12,
                bottom_info_first_line_width: bottom_info_w,
            })
        }
        HistoryMedia::Sticker(s) => MediaInput::Sticker(StickerInput {
            kind: StickerKind::Regular,
            dimensions: Size::new(s.width, s.height),
            custom_size: 168,
            option_sticker_size: None,
            bottom_info_width: Some(unwrapped_bottom_info_width(info_width)),
        }),
        HistoryMedia::Poll(p) => {
            let (qw, qh) = estimate_text_metrics(&p.question, 300);
            let answers = p
                .options
                .iter()
                .map(|o| {
                    let (ow, oh) = estimate_text_metrics(&o.text, 260);
                    PollAnswerInput {
                        text_width: ow,
                        text_height: oh.max(20),
                    }
                })
                .collect();
            MediaInput::Poll(PollInput {
                question_width: qw,
                question_height: qh.max(20),
                description_width: 0,
                description_height: 0,
                answers,
                any_answer_has_media: false,
                answer_media_width: 0,
                has_bottom_button: false,
                measured: None,
            })
        }
        HistoryMedia::Location(_) => MediaInput::Photo(PhotoInput {
            dimensions: Size::new(280, 170),
            service_width: 0,
            has_bubble: true,
            min_width_for_media: 240,
            textual_max_width: 280,
            is_extended_video: false,
            hosted_instant_view: false,
        }),
        HistoryMedia::Contact(c) => MediaInput::Document(DocumentInput {
            kind: DocumentKind::File,
            is_bubble_top: !has_header,
            is_bubble_bottom: !has_text,
            name_width: (c.full_name().chars().count() as i32) * 8 + 40,
            max_status_width: (c.phone_number.len() as i32) * 7 + 40,
            status_width: (c.phone_number.len() as i32) * 7 + 40,
            thumbed_link_width: 0,
            is_unread_media: false,
            has_transcribe_button: false,
            transcribe_text_height: 0,
            skip_block_width: bottom_info_w + 12,
            bottom_info_first_line_width: bottom_info_w,
        }),
        HistoryMedia::RoundVideo(rv)
            if let Some(transcribe_text_height @ 1..) = transcribe_text_height =>
        {
            let side = rv
                .diameter_px
                .min(tg_history::consts::MAX_VIDEO_MESSAGE_SIZE);
            MediaInput::Sticker(StickerInput {
                kind: StickerKind::Regular,
                dimensions: Size::new(side, side + transcribe_text_height),
                custom_size: side + transcribe_text_height,
                option_sticker_size: None,
                bottom_info_width: None,
            })
        }
        // `HistoryView::Gif` for a video message: a bare circle of `st::maxVideoMessageSize`.
        HistoryMedia::RoundVideo(rv) => MediaInput::Gif(GifInput {
            kind: GifKind::VideoMessage,
            dimensions: Size::new(rv.diameter_px.max(1), rv.diameter_px.max(1)),
            has_bubble: has_text,
            min_width_for_media: 0,
            info_width: bottom_info_w,
            hides_bottom_info: false,
            textual_max_width: 0,
            max_status_width: 0,
            is_streaming: true,
            unwrapped_additional_width: 0,
            reactions_optimal_width: measure_reactions_size(msg).width,
            hosted_instant_view: false,
        }),
        HistoryMedia::Game(g) => {
            let (tw, th) = estimate_text_metrics(&g.game.title, 280);
            let title_lines = if g.game.title.is_empty() {
                0
            } else if th > 22 {
                2
            } else {
                1
            };
            let (dw, dh) = estimate_text_metrics(&g.game.description, 280);
            let aspect_w = g.media_width.max(1);
            let aspect_h = g.media_height.max(1);
            let attach_w = 280;
            let attach_h = ((attach_w * aspect_h) / aspect_w).clamp(110, 175);
            MediaInput::WebPage(WebPageInput {
                pending_or_failed: false,
                as_article: false,
                site_name_width: 0,
                title_width: tw.max(120),
                title_lines,
                description_width: dw,
                description_height: dh,
                article_photo_size: Size::ZERO,
                attach_size: Size::new(attach_w, attach_h),
                open_button_width: 0,
                skip_block_width: bottom_info_w + 12,
                is_bubble_bottom: !has_text,
            })
        }
        HistoryMedia::TodoList(todo) => {
            let (tw, th) = estimate_text_metrics(&todo.title.text, 300);
            let answers = todo
                .items
                .iter()
                .map(|it| {
                    let (iw, ih) = estimate_text_metrics(&it.text.text, 260);
                    PollAnswerInput {
                        text_width: iw.max(120),
                        text_height: ih.max(22),
                    }
                })
                .collect();
            MediaInput::Poll(PollInput {
                question_width: tw.max(180),
                question_height: th.max(22),
                description_width: 0,
                description_height: 0,
                answers,
                any_answer_has_media: false,
                answer_media_width: 0,
                has_bottom_button: true,
                measured: None,
            })
        }
        HistoryMedia::Widget(w) => {
            let card_w = if w.width > 0 {
                w.width.clamp(tg_tgw::TGW_MIN_WIDTH as i32, 340)
            } else {
                320
            };
            let card_h = if w.height > 0 {
                w.height
                    .clamp(tg_tgw::TGW_MIN_HEIGHT as i32, tg_tgw::TGW_MAX_HEIGHT as i32)
            } else {
                tg_tgw::TGW_PLACEHOLDER_HEIGHT
            };
            MediaInput::Photo(PhotoInput {
                dimensions: Size::new(card_w, card_h),
                service_width: 0,
                has_bubble: true,
                min_width_for_media: card_w.max(bottom_info_w + 24),
                textual_max_width: if has_text { 320 } else { 0 },
                is_extended_video: false,
                hosted_instant_view: false,
            })
        }
        HistoryMedia::Story(_) => MediaInput::Photo(PhotoInput {
            dimensions: Size::new(280, 106),
            service_width: 0,
            has_bubble: true,
            min_width_for_media: 260_i32.max(bottom_info_w + 24),
            textual_max_width: if has_text { 280 } else { 0 },
            is_extended_video: false,
            hosted_instant_view: false,
        }),
        HistoryMedia::Giveaway(_) => MediaInput::Photo(PhotoInput {
            dimensions: Size::new(310, 210),
            service_width: 0,
            has_bubble: true,
            min_width_for_media: 280_i32.max(bottom_info_w + 24),
            textual_max_width: if has_text { 310 } else { 0 },
            is_extended_video: false,
            hosted_instant_view: false,
        }),
        HistoryMedia::GiveawayResults(_) => MediaInput::Photo(PhotoInput {
            dimensions: Size::new(310, 185),
            service_width: 0,
            has_bubble: true,
            min_width_for_media: 280_i32.max(bottom_info_w + 24),
            textual_max_width: if has_text { 310 } else { 0 },
            is_extended_video: false,
            hosted_instant_view: false,
        }),
        HistoryMedia::VideoStream(_) => MediaInput::Photo(PhotoInput {
            dimensions: Size::new(300, 184),
            service_width: 0,
            has_bubble: true,
            min_width_for_media: 260_i32.max(bottom_info_w + 24),
            textual_max_width: if has_text { 300 } else { 0 },
            is_extended_video: false,
            hosted_instant_view: false,
        }),
    })
}

fn build_bottom_info_input(msg: &HistoryMessage) -> BottomInfoInput {
    let mut time_chars = message_time_text(msg).chars().count() as i32;
    if msg.edited {
        time_chars += 8;
    }
    let views_w = msg
        .views
        .map_or(0, |v| (format_compact_views(v).len() as i32) * 7);
    BottomInfoInput {
        author_edited_date_width: time_chars * 7 + 6,
        author_width: 0,
        after_author_width: 0,
        views_text_width: views_w,
        replies_text_width: 0,
        out_layout: msg.outgoing && !msg.is_post,
        sending: msg.is_sending,
        pinned: msg.is_pinned,
        silent: false,
        ephemeral: false,
        has_effect: false,
        sponsored: false,
        shortcut: false,
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn compute_item_layout_egui(
    ui: &Ui,
    msg: &HistoryMessage,
    item: &HistoryListItem,
    viewport_w: i32,
    is_chat_wide: bool,
    show_sender_in_chat: bool,
    colors: &HistoryColors,
    fonts: &FontMetrics,
    factcheck_extra_h: i32,
    transcribe_text_height: i32,
    summary_entry: Option<&MessageSummaryEntry>,
) -> CachedItemLayout {
    compute_item_layout_egui_with_quotes(
        ui,
        msg,
        item,
        viewport_w,
        is_chat_wide,
        show_sender_in_chat,
        colors,
        fonts,
        factcheck_extra_h,
        Some(transcribe_text_height),
        summary_entry,
        &[],
        true,
        None,
    )
}

/// The layout of a message that is shown alone, outside a list; `None` for a service message.
pub(super) fn single_message_layout(
    ui: &Ui,
    msg: &HistoryMessage,
    width: f32,
    colors: &HistoryColors,
) -> Option<MessageLayout> {
    let item = build_list_item(msg, false, true, false);
    let fonts = FontMetrics::default();
    let layout = compute_item_layout_egui_with_quotes(
        ui,
        msg,
        &item,
        width as i32,
        false,
        false,
        colors,
        &fonts,
        0,
        Some(0),
        None,
        &[],
        true,
        None,
    );
    match layout {
        CachedItemLayout::Message(layout) => Some(*layout),
        CachedItemLayout::Service(_) => None,
    }
}

/// The layout of one item; `expanded_quotes` are the message's expanded collapsible quotes.
#[allow(clippy::too_many_arguments)]
fn compute_item_layout_egui_with_quotes(
    ui: &Ui,
    msg: &HistoryMessage,
    item: &HistoryListItem,
    viewport_w: i32,
    is_chat_wide: bool,
    show_sender_in_chat: bool,
    colors: &HistoryColors,
    fonts: &FontMetrics,
    factcheck_extra_h: i32,
    transcribe_text_height: Option<i32>,
    summary_entry: Option<&MessageSummaryEntry>,
    expanded_quotes: &[usize],
    large_emoji: bool,
    mut files: Option<(&mut AlbumView, &HashMap<MsgId, MessageTextState>)>,
) -> CachedItemLayout {
    let chat_mode = if is_chat_wide {
        ElementChatMode::Wide
    } else {
        ElementChatMode::Default
    };

    if let Some(ref svc) = msg.service {
        let card_dims = match svc {
            ServiceAction::NoForwardsRequest { expired, .. }
                if crate::history::no_forwards_request::should_render_no_forwards_request_card(
                    *expired, false,
                ) =>
            {
                Some(
                    crate::history::no_forwards_request::measure_no_forwards_request_card(
                        *expired,
                        msg.outgoing,
                        false,
                    ),
                )
            }
            ServiceAction::SuggestBirthday { .. } => Some(
                crate::history::suggestion_cards::measure_birthday_suggestion_card(msg.outgoing),
            ),
            ServiceAction::SuggestProfilePhoto { .. } => {
                Some(crate::history::suggestion_cards::measure_userpic_suggestion_card())
            }
            _ => None,
        };
        if let Some((card_w, card_h)) = card_dims {
            let input = ServiceInput {
                chat_mode,
                display_date: item.attach_state.display_date,
                has_unread_bar: item.has_unread_bar,
                media: Some(MediaInput::Photo(PhotoInput {
                    dimensions: Size::new(card_w, card_h),
                    service_width: card_w,
                    has_bubble: false,
                    min_width_for_media: card_w,
                    textual_max_width: 0,
                    is_extended_video: false,
                    hosted_instant_view: false,
                })),
                media_hides_service_text: true,
                ..ServiceInput::default()
            };
            return CachedItemLayout::Service(Box::new(layout_service_message(
                &input, viewport_w, fonts,
            )));
        }
        let text = crate::history::bubble::service_text(msg, svc);
        let max_w = (viewport_w - 60).max(120) as f32;
        let single_w = ui
            .painter()
            .layout_no_wrap(
                text.clone(),
                crate::history::bubble::service_font(),
                colors.service_fg,
            )
            .size()
            .x
            .ceil() as i32;
        let wrap_h = ui
            .painter()
            .layout(
                text,
                crate::history::bubble::service_font(),
                colors.service_fg,
                max_w,
            )
            .size()
            .y
            .ceil() as i32;
        let input = ServiceInput {
            chat_mode,
            display_date: item.attach_state.display_date,
            has_unread_bar: item.has_unread_bar,
            text_max_width: single_w,
            text_min_height: fonts.semibold.height,
            text_wrapped_height: wrap_h,
            ..ServiceInput::default()
        };
        return CachedItemLayout::Service(Box::new(layout_service_message(
            &input, viewport_w, fonts,
        )));
    }

    let text_pal = colors.text_palette(msg.outgoing && !msg.is_post);
    let max_text_wrap = (bubble_content_max_width(viewport_w, item.has_from_photo)
        - MSG_PADDING.horizontal())
    .max(120);
    let summary_h = crate::history::summary_header::summary_reserved_height(
        msg.extra.summary_from_language.as_deref(),
        summary_entry,
    );
    let summary_loading_fallback = tg_text::TextWithEntities::simple("Summarizing...");
    let active_text: &tg_text::TextWithEntities = if let Some(s) = summary_entry
        && s.shown
    {
        if !s.text.is_empty() {
            &s.text
        } else if s.loading {
            &summary_loading_fallback
        } else {
            &msg.text
        }
    } else {
        &msg.text
    };
    let has_rich_body = msg.extra.rich_message.is_some();
    let summary_shown = summary_entry.is_some_and(|s| s.shown);
    let large = (!summary_shown)
        .then(|| crate::history::large_emoji::large_emoji_of(msg, large_emoji))
        .flatten();
    let (mut text_max_w, text_wrapped_h, mut text_real_w) =
        if let Some(ref rich_payload) = msg.extra.rich_message {
            let view_style =
                tg_app_media::webview::rich_page_view::RichPageViewStyle::from_history_colors(
                    colors,
                    msg.outgoing && !msg.is_post,
                );
            let sz = tg_app_media::webview::formula_widget::with_math_engine(|engine| {
                tg_app_media::webview::rich_page_view::measure_rich_page(
                    ui.painter(),
                    engine,
                    &rich_payload.page,
                    max_text_wrap as f32,
                    &view_style,
                )
            });
            let w = (sz.x.ceil() as i32).clamp(80, max_text_wrap);
            let h = (sz.y.ceil() as i32).max(fonts.normal.height);
            (w, h, w)
        } else if active_text.is_empty() || large.is_some() {
            (0, 0, 0)
        } else {
            measure_message_text(
                ui,
                active_text,
                &text_pal,
                colors.text_fg,
                max_text_wrap as f32,
                expanded_quotes,
            )
        };
    if summary_h > 0 {
        let min_summary_w = 216.min(max_text_wrap);
        text_max_w = text_max_w.max(min_summary_w);
        text_real_w = text_real_w.max(min_summary_w);
    }

    let show_name = shows_from_name(
        msg,
        show_sender_in_chat,
        item.attach_state.attached_to_previous,
    );
    // `performCountOptimalSize`: the name with the status room, and the rank badge.
    let (name_line_w, right_badge_width) = if show_name {
        crate::history::name_line::name_line_widths(ui.painter(), msg)
    } else {
        (0, 0)
    };
    let from_name_width = show_name.then_some(name_line_w);
    let via_bot_width = crate::history::name_line::via_bot_width(ui.painter(), msg, show_name);
    let forwarded_width = msg.forward.as_ref().map(|f| {
        ui.painter()
            .layout_no_wrap(
                crate::history::name_line::forwarded_header_text(msg, f),
                FontId::proportional(12.5),
                colors.text_fg,
            )
            .size()
            .x
            .ceil() as i32
    });
    let reply = msg.reply.as_ref().map(|r| {
        let link = msg.extra.reply_link;
        crate::history::reply_preview::reply_input(ui.painter(), r, link, fonts)
    });

    let has_header = from_name_width.is_some() || forwarded_width.is_some() || reply.is_some();
    let bottom_info = crate::history::bubble_info::bottom_info_input(ui.painter(), msg);
    let bottom_info_w =
        build_bottom_info_input(msg).author_edited_date_width + bottom_info.views_text_width + 24;
    let info_optimal_w = tg_history::BottomInfoLayout::compute(&bottom_info, i32::MAX, fonts)
        .optimal_size
        .width;
    let info_skip_w = tg_history::skip_block_width(info_optimal_w);
    // The web page needs its height at the width the bubble gets, like the text.
    let preview_at = |width: i32| {
        msg.extra.link_preview.as_ref().map_or((0, 0), |lp| {
            let (height, wanted) =
                crate::history::bubble::link_preview_size(ui.painter(), lp, width);
            (height + LINK_PREVIEW_SKIPS, wanted.min(max_text_wrap))
        })
    };
    let (lp_extra_h, lp_width) = preview_at(max_text_wrap);
    let has_lp = lp_extra_h > 0;
    let has_body_text = has_rich_body || (!msg.text.is_empty() && large.is_none()) || has_lp;
    let text_max_w = if has_lp {
        text_max_w.max(lp_width)
    } else {
        text_max_w
    };
    let text_real_w = if has_lp {
        text_real_w.max(lp_width)
    } else {
        text_real_w
    };
    // The files of an album under each other, measured with their captions at `width`.
    let column = |files: &(&mut AlbumView, &HashMap<MsgId, MessageTextState>),
                  width: Option<i32>| {
        files.0.column_input(has_header, |part, last| {
            file_part_size(
                ui,
                part,
                last,
                width,
                max_text_wrap,
                bottom_info_w,
                info_skip_w,
                &text_pal,
                colors,
                files
                    .1
                    .get(&part.id)
                    .map_or(&[][..], |state| &state.expanded_quotes),
                fonts,
            )
        })
    };
    let media = files
        .as_ref()
        .map(|files| column(files, None))
        .or_else(|| {
            build_media_input(
                msg,
                has_header,
                has_body_text,
                text_max_w,
                bottom_info_w,
                info_optimal_w,
                transcribe_text_height,
            )
        })
        .map(|media| match (media, &msg.media) {
            (MediaInput::Poll(input), Some(HistoryMedia::Poll(poll))) => {
                let extras = msg.extra.poll_extras.as_ref();
                let wanted = crate::history::poll_view::optimal_width(ui.painter(), poll, extras);
                let width = wanted.min(max_text_wrap + MSG_PADDING.horizontal());
                let height = crate::history::poll_view::PollView::new(
                    ui.painter(),
                    poll,
                    extras,
                    width as f32,
                    !has_header,
                    info_skip_w as f32,
                    colors,
                )
                .height();
                MediaInput::Poll(PollInput {
                    measured: Some(Size::new(wanted, height as i32)),
                    ..input
                })
            }
            (media, _) => media,
        })
        .or_else(|| {
            large
                .as_ref()
                .map(|emoji| large_emoji_media_input(emoji, info_optimal_w))
        });

    // Extra vertical space so bottom-right timestamp never overlaps the final text line or preview card.
    // tdesktop appends a skip block for the date to the last text line (`Ui::Text::String`
    // `updateSkipBlock`): the time drops to its own line only when that line is full.
    let needs_date_line_room = has_body_text && msg.reactions.is_empty() && !caption_is_above(msg);
    let text_last_w = if !needs_date_line_room || active_text.is_empty() {
        0
    } else if text_wrapped_h <= message_text_style().line_height.round() as i32 + 1 {
        text_max_w
    } else {
        last_line_width(ui, active_text, &text_pal, colors.text_fg, max_text_wrap)
    };
    let time_fits_last_line =
        || !time_needs_own_line(active_text) && text_last_w + info_skip_w <= max_text_wrap;
    let text_block_h = |wrapped_h: i32, time_fits: bool, lp_extra_h: i32| {
        // A fact-check card ends the text block: the time gets a line of its own below it.
        let date_line = if needs_date_line_room
            && (has_rich_body || has_lp || summary_h > 0 || factcheck_extra_h > 0 || !time_fits)
        {
            tg_history::skip_block_height(fonts)
        } else {
            0
        };
        wrapped_h + summary_h + lp_extra_h + date_line + factcheck_extra_h
    };
    let adjusted_text_h = text_block_h(
        text_wrapped_h,
        !needs_date_line_room || time_fits_last_line(),
        lp_extra_h,
    );

    let inline_keyboard = msg
        .extra
        .reply_markup
        .as_ref()
        .filter(|m| m.is_inline() && !m.rows.is_empty())
        .map(|markup| {
            let kb_font = FontId::proportional(13.0);
            let mut kb_layout = tg_bots::keyboard_layout::ButtonsLayout::from_markup(
                markup,
                tg_bots::keyboard_layout::BotKeyboardMetrics::INLINE,
                |text| {
                    ui.painter()
                        .layout_no_wrap(text.to_owned(), kb_font.clone(), Color32::WHITE)
                        .size()
                        .x
                        .ceil() as i32
                },
            );
            let kb_max_w = bubble_content_max_width(viewport_w, item.has_from_photo).max(200);
            let kb_w = kb_layout.natural_width().clamp(200, kb_max_w);
            let kb_h = kb_layout.natural_height();
            kb_layout.resize(kb_w, kb_h);
            Size::new(kb_w, kb_layout.height().max(kb_h))
        });

    let input = MessageInput {
        is_out: msg.outgoing,
        is_post: msg.is_post,
        has_from_photo: item.has_from_photo,
        chat_mode,
        attach: item.attach_state,
        has_unread_bar: item.has_unread_bar,
        from_name_width,
        right_badge_width,
        via_bot_width,
        forwarded_width,
        reply,
        text_max_width: text_max_w,
        text_min_height: if !has_body_text {
            0
        } else {
            fonts.normal.height
        },
        text_wrapped_height: adjusted_text_h,
        text_real_width: text_real_w,
        text_last_line_width: if time_needs_own_line(active_text) {
            0
        } else {
            text_last_w
        },
        text_over_web_page: has_lp,
        media,
        caption_above: caption_is_above(msg),
        invert_media: matches!(
            msg.media,
            Some(
                HistoryMedia::Photo(_)
                    | HistoryMedia::Album(_)
                    | HistoryMedia::Video(_)
                    | HistoryMedia::Document(_)
            )
        ),
        bottom_info,
        reaction_button_widths: crate::history::bubble_info::reaction_chip_widths(
            ui.painter(),
            &msg.reactions,
            &|r| crate::history::bubble::reaction_userpics_chip_width(msg, r),
        ),
        reactions_in_bubble: true,
        has_comments_button: msg.is_post && msg.extra.replies_count.is_some(),
        comments_text_width: msg.extra.replies_count.map_or(0, |c| {
            let label_len = if c == 1 {
                "1 comment".len()
            } else {
                format!("{c} comments").len()
            };
            (label_len as i32) * 7 + 16
        }),
        inline_keyboard,
        ..MessageInput::default()
    };

    let mut layout = layout_message(&input, viewport_w, fonts);
    // tdesktop measures the text height at the width the bubble really got
    // (`Message::resizeGetHeight` -> `Ui::Text::String::countHeight(textWidth)`). The first pass
    // above wrapped at the widest possible bubble, but media (a photo caption) or a reply can
    // make the bubble narrower, so the painted caption wraps into more lines than were measured
    // and spills below the bubble. Re-measure at the painted width and lay out again; the
    // width does not depend on the text height, so the second pass keeps the same geometry.
    let painted_wrap = layout.text_rect.width;
    let text_wrap = crate::history::text_bridge::painted_wrap(active_text, painted_wrap);
    if !has_rich_body
        && (!active_text.is_empty() || has_lp)
        && painted_wrap > 0
        && (painted_wrap < max_text_wrap || text_wrap != max_text_wrap)
    {
        let wrapped_h = if active_text.is_empty() {
            0
        } else {
            measure_message_text(
                ui,
                active_text,
                &text_pal,
                colors.text_fg,
                text_wrap as f32,
                expanded_quotes,
            )
            .1
        };
        let time_fits = !needs_date_line_room
            || !time_needs_own_line(active_text)
                && last_line_fits_time(
                    ui,
                    active_text,
                    &text_pal,
                    colors.text_fg,
                    (painted_wrap, text_wrap),
                    wrapped_h,
                    text_max_w,
                    info_skip_w,
                );
        let painted_h = text_block_h(wrapped_h, time_fits, preview_at(painted_wrap).0);
        if painted_h != input.text_wrapped_height {
            let input = MessageInput {
                text_wrapped_height: painted_h,
                ..input
            };
            layout = layout_message(&input, viewport_w, fonts);
        }
        return CachedItemLayout::Message(Box::new(layout));
    }
    if let Some(files) = &mut files {
        // The captions wrap at the width the bubble really got.
        let input = MessageInput {
            media: Some(column(files, Some(layout.media_rect.width))),
            ..input
        };
        layout = layout_message(&input, viewport_w, fonts);
        files.0.place_parts(&layout, file_head_height);
    }
    CachedItemLayout::Message(Box::new(layout))
}

/// Height of a file of an album without its caption (`Document::sizeForGrouping`).
fn file_head_height(msg: &HistoryMessage) -> i32 {
    let thumbed = matches!(&msg.media, Some(HistoryMedia::Document(d)) if d.thumb_rgb.is_some());
    let style = if thumbed {
        tg_history::consts::MSG_FILE_THUMB_LAYOUT_GROUPED
    } else {
        tg_history::consts::MSG_FILE_LAYOUT_GROUPED
    };
    style.padding.top + style.thumb_size + style.padding.bottom
}

/// Size of one file of an album with its caption (`Document::sizeForGrouping`,
/// `Document::widenGroupingMaxWidth`); `width` is the one the album got, `None` before that.
#[allow(clippy::too_many_arguments)]
fn file_part_size(
    ui: &Ui,
    msg: &HistoryMessage,
    last: bool,
    width: Option<i32>,
    max_text_wrap: i32,
    bottom_info_w: i32,
    info_skip_w: i32,
    palette: &tg_ui::stand_in::TextPalette,
    colors: &HistoryColors,
    expanded_quotes: &[usize],
    fonts: &FontMetrics,
) -> Size {
    let own =
        build_media_input(msg, true, false, 0, bottom_info_w, 0, Some(0)).map_or(0, |media| {
            media
                .layout(MSG_MAX_WIDTH, true, false, fonts)
                .optimal_size
                .width
        });
    let head = file_head_height(msg);
    if msg.text.is_empty() {
        return Size::new(width.unwrap_or(own), head);
    }
    let wrap = width.map_or(max_text_wrap, |w| {
        (w - MSG_PADDING.horizontal()).clamp(40, max_text_wrap)
    });
    let (single_w, wrapped_h, _) = measure_message_text(
        ui,
        &msg.text,
        palette,
        colors.text_fg,
        wrap as f32,
        expanded_quotes,
    );
    let time_fits = !last
        || !time_needs_own_line(&msg.text)
            && last_line_fits_time(
                ui,
                &msg.text,
                palette,
                colors.text_fg,
                (wrap, wrap),
                wrapped_h,
                single_w,
                info_skip_w,
            );
    let date_line = if time_fits { 0 } else { fonts.normal.height };
    let wide = own.max((single_w + MSG_PADDING.horizontal()).min(MSG_MAX_WIDTH));
    Size::new(width.unwrap_or(wide), head + wrapped_h + date_line)
}

/// Whether the bottom info (time, ticks) fits after the last line of `text` wrapped at `wrap`
/// px, like tdesktop's skip block (`Ui::Text::String::updateSkipBlock`): otherwise the time gets
/// a line of its own.
#[allow(clippy::too_many_arguments)]
fn last_line_fits_time(
    ui: &Ui,
    text: &tg_text::TextWithEntities,
    palette: &tg_ui::stand_in::TextPalette,
    base_color: Color32,
    (room, wrap): (i32, i32),
    wrapped_h: i32,
    single_line_w: i32,
    info_skip_w: i32,
) -> bool {
    let line_h = message_text_style().line_height.round() as i32;
    let last_w = if wrapped_h <= line_h + 1 {
        single_line_w
    } else {
        last_line_width(ui, text, palette, base_color, wrap)
    };
    last_w + info_skip_w <= room
}

fn compute_item_layout_headless(
    msg: &HistoryMessage,
    item: &HistoryListItem,
    viewport_w: i32,
    is_chat_wide: bool,
    show_sender_in_chat: bool,
    fonts: &FontMetrics,
    large_emoji: bool,
) -> CachedItemLayout {
    let chat_mode = if is_chat_wide {
        ElementChatMode::Wide
    } else {
        ElementChatMode::Default
    };
    if let Some(ref svc) = msg.service {
        let card_dims = match svc {
            ServiceAction::NoForwardsRequest { expired, .. }
                if crate::history::no_forwards_request::should_render_no_forwards_request_card(
                    *expired, false,
                ) =>
            {
                Some(
                    crate::history::no_forwards_request::measure_no_forwards_request_card(
                        *expired,
                        msg.outgoing,
                        false,
                    ),
                )
            }
            ServiceAction::SuggestBirthday { .. } => Some(
                crate::history::suggestion_cards::measure_birthday_suggestion_card(msg.outgoing),
            ),
            ServiceAction::SuggestProfilePhoto { .. } => {
                Some(crate::history::suggestion_cards::measure_userpic_suggestion_card())
            }
            _ => None,
        };
        if let Some((card_w, card_h)) = card_dims {
            let input = ServiceInput {
                chat_mode,
                display_date: item.attach_state.display_date,
                has_unread_bar: item.has_unread_bar,
                media: Some(MediaInput::Photo(PhotoInput {
                    dimensions: Size::new(card_w, card_h),
                    service_width: card_w,
                    has_bubble: false,
                    min_width_for_media: card_w,
                    textual_max_width: 0,
                    is_extended_video: false,
                    hosted_instant_view: false,
                })),
                media_hides_service_text: true,
                ..ServiceInput::default()
            };
            return CachedItemLayout::Service(Box::new(layout_service_message(
                &input, viewport_w, fonts,
            )));
        }
        let text = crate::history::bubble::service_text(msg, svc);
        let (w, h) = estimate_text_metrics(&text, (viewport_w - 60).max(120));
        let input = ServiceInput {
            chat_mode,
            display_date: item.attach_state.display_date,
            has_unread_bar: item.has_unread_bar,
            text_max_width: w,
            text_min_height: fonts.semibold.height,
            text_wrapped_height: h,
            ..ServiceInput::default()
        };
        return CachedItemLayout::Service(Box::new(layout_service_message(
            &input, viewport_w, fonts,
        )));
    }
    let max_text_wrap = (bubble_content_max_width(viewport_w, item.has_from_photo)
        - MSG_PADDING.horizontal())
    .max(120);
    let has_rich_body = msg.extra.rich_message.is_some();
    let large = crate::history::large_emoji::large_emoji_of(msg, large_emoji);
    let (tw, th) = if let Some(ref rich_payload) = msg.extra.rich_message {
        let sz = tg_app_media::webview::rich_page_view::estimate_rich_page_size(
            &rich_payload.page,
            max_text_wrap as f32,
            &tg_app_media::webview::rich_page_view::RichPageViewStyle::day(),
        );
        (
            (sz.x.ceil() as i32).clamp(80, max_text_wrap),
            (sz.y.ceil() as i32).max(fonts.normal.height) + 18,
        )
    } else if large.is_some() {
        (0, 0)
    } else {
        estimate_text_metrics(&msg.text.text, max_text_wrap)
    };
    let show_name = shows_from_name(
        msg,
        show_sender_in_chat,
        item.attach_state.attached_to_previous,
    );
    let from_name_width = show_name.then(|| (msg.sender_name.chars().count() as i32) * 8);
    let via_bot_width =
        crate::history::name_line::via_text(msg).map(|t| (t.chars().count() as i32) * 8);
    let forwarded_width = msg.forward.as_ref().map(|f| {
        (crate::history::name_line::forwarded_header_text(msg, f)
            .chars()
            .count() as i32)
            * 7
    });
    let reply = msg.reply.as_ref().map(|r| ReplyInput {
        name_width: (r.author_name.chars().count() as i32) * 7,
        text_width: (r.preview_text.chars().count() as i32) * 7,
        text_wrapped_height: fonts.normal.height,
        has_preview: r.preview_thumb_rgb.is_some(),
        ..ReplyInput::default()
    });
    let has_header = from_name_width.is_some() || forwarded_width.is_some() || reply.is_some();
    let bottom_info = build_bottom_info_input(msg);
    let bottom_info_w = bottom_info.author_edited_date_width + bottom_info.views_text_width + 24;
    let lp_extra_h = msg
        .extra
        .link_preview
        .as_ref()
        .map_or(0, |lp| link_preview_card_height(lp) + LINK_PREVIEW_SKIPS);
    let has_lp = lp_extra_h > 0;
    let has_body_text = has_rich_body || (!msg.text.is_empty() && large.is_none()) || has_lp;
    let tw = if has_lp {
        tw.max(240.min(max_text_wrap))
    } else {
        tw
    };
    let th = th
        + lp_extra_h
        + if has_lp {
            tg_history::skip_block_height(fonts)
        } else {
            0
        };
    let info_w = tg_history::BottomInfoLayout::compute(&bottom_info, i32::MAX, fonts)
        .optimal_size
        .width;
    let media = build_media_input(
        msg,
        has_header,
        has_body_text,
        tw,
        bottom_info_w,
        info_w,
        Some(0),
    )
    .or_else(|| {
        large
            .as_ref()
            .map(|emoji| large_emoji_media_input(emoji, info_w))
    });

    let inline_keyboard = msg
        .extra
        .reply_markup
        .as_ref()
        .filter(|m| m.is_inline() && !m.rows.is_empty())
        .map(|markup| {
            let mut kb_layout = tg_bots::keyboard_layout::ButtonsLayout::from_markup(
                markup,
                tg_bots::keyboard_layout::BotKeyboardMetrics::INLINE,
                |text| (text.chars().count() as i32) * 8,
            );
            let kb_max_w = bubble_content_max_width(viewport_w, item.has_from_photo).max(200);
            let kb_w = kb_layout.natural_width().clamp(200, kb_max_w);
            let kb_h = kb_layout.natural_height();
            kb_layout.resize(kb_w, kb_h);
            Size::new(kb_w, kb_layout.height().max(kb_h))
        });

    let input = MessageInput {
        is_out: msg.outgoing,
        is_post: msg.is_post,
        has_from_photo: item.has_from_photo,
        chat_mode,
        attach: item.attach_state,
        has_unread_bar: item.has_unread_bar,
        from_name_width,
        via_bot_width,
        forwarded_width,
        reply,
        text_max_width: tw,
        text_min_height: if !has_body_text {
            0
        } else {
            fonts.normal.height
        },
        text_wrapped_height: th,
        text_real_width: tw.min(max_text_wrap),
        media,
        caption_above: caption_is_above(msg),
        invert_media: matches!(
            msg.media,
            Some(
                HistoryMedia::Photo(_)
                    | HistoryMedia::Album(_)
                    | HistoryMedia::Video(_)
                    | HistoryMedia::Document(_)
            )
        ),
        bottom_info,
        reactions_size: measure_reactions_size(msg),
        reactions_in_bubble: true,
        has_comments_button: msg.is_post && msg.extra.replies_count.is_some(),
        comments_text_width: msg.extra.replies_count.map_or(0, |c| {
            let label_len = if c == 1 {
                "1 comment".len()
            } else {
                format!("{c} comments").len()
            };
            (label_len as i32) * 7 + 16
        }),
        inline_keyboard,
        ..MessageInput::default()
    };
    CachedItemLayout::Message(Box::new(layout_message(&input, viewport_w, fonts)))
}

/// Mirrors `CalculateModerateOptions` (`boxes/moderate_messages_box.cpp`): only incoming,
/// non-service group messages whose author is a participant (not the chat itself) can be moderated.
#[doc(hidden)]
pub fn can_moderate_message(msg: &HistoryMessage, peer: &HistoryPeerInfo) -> bool {
    peer.can_delete
        && !msg.outgoing
        && !msg.is_service()
        && !msg.id.is_old_part()
        && peer.summary.kind == PeerKind::Group
        && msg.from_id != peer.summary.id
}

/// Official production `@Replies` bot user id (`PeerData::isRepliesChat`, `tg-data/src/peer.rs`).
pub const REPLIES_PEER_ID_PROD: u64 = 1_271_266_957;

/// Official test-DC `@Replies` bot user id (`PeerData::isRepliesChat`, `tg-data/src/peer.rs`).
pub const REPLIES_PEER_ID_TEST: u64 = 708_513;

/// Returns `true` when `peer` is the official `@Replies` chat where incoming comment replies
/// can be blocked via `contacts.blockFromReplies` (`window/window_peer_menu.cpp:2770-2855`).
#[must_use]
pub fn is_replies_chat_peer(peer: &HistoryPeerInfo) -> bool {
    (peer.summary.kind == PeerKind::User
        && matches!(
            peer.summary.id.bare(),
            REPLIES_PEER_ID_PROD | REPLIES_PEER_ID_TEST
        ))
        || peer.summary.title == "Replies"
}

/// `st::reactStripHeight`, `st::reactStripSize`, `st::reactStripImage`, `st::reactStripSkip`.
/// The scroll state one frame of the message list ended with (`Ui::ScrollArea` thumb inputs).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScrollMetrics {
    /// Scroll offset from the top of the content, logical pixels.
    pub offset: f32,
    /// Height of the scrolled content the thumb is sized against.
    pub content_height: f32,
    /// Height of the visible part of the list.
    pub viewport_height: f32,
    /// Height of the laid-out message list (`HistoryList::total_height`).
    pub list_height: i32,
    /// Messages held by the list.
    pub loaded_messages: usize,
}

impl ScrollMetrics {
    /// Where the thumb sits on the track: `0.0` at the top, `1.0` at the bottom.
    #[must_use]
    pub fn thumb_position(&self) -> f32 {
        let range = self.content_height - self.viewport_height;
        if range <= 0.0 {
            1.0
        } else {
            (self.offset / range).clamp(0.0, 1.0)
        }
    }

    /// Thumb length as a share of the track (`viewport / content`).
    #[must_use]
    pub fn thumb_share(&self) -> f32 {
        if self.content_height <= 0.0 {
            1.0
        } else {
            (self.viewport_height / self.content_height).min(1.0)
        }
    }
}

/// Messages before the anchor in the page a chat opens with (`load_peer`).
pub const OPEN_PAGE_BEFORE: usize = 60;
/// Messages after the anchor in the page a chat opens with (`load_peer`).
pub const OPEN_PAGE_AFTER: usize = 40;

/// More loaded messages than this while the open chat sits at the bottom unloads the oldest page.
pub const MAX_LOADED_AT_BOTTOM: usize = 500;
/// Messages kept after unloading the oldest page (one 100-message page below the cap).
pub const KEEP_LOADED_AFTER_UNLOAD: usize = 400;

const CONTEXT_STRIP_HEIGHT: f32 = 40.0;
const CONTEXT_STRIP_SIZE: f32 = 32.0;
const CONTEXT_STRIP_IMAGE: f32 = 26.0;
const CONTEXT_STRIP_SKIP: f32 = 7.0;
/// Reactions shown in the strip before the expand button (Telegram Desktop 7.4.6 shows six).
const CONTEXT_STRIP_MAX_REACTIONS: usize = 6;
/// Strip offset relative to the menu (measured from Telegram Desktop 7.4.6).
const CONTEXT_STRIP_LEFT_SHIFT: f32 = 37.0;
const CONTEXT_STRIP_GAP: f32 = 13.0;
/// Triggered id prefix for a reaction chosen in the strip.
const CONTEXT_STRIP_REACTION_PREFIX: &str = "react:";
/// `st::menuWithIcons`: icon position and text left padding.
const CONTEXT_MENU_ICON_LEFT: f32 = 15.0;
const CONTEXT_MENU_TEXT_LEFT: f32 = 54.0;
const CONTEXT_MENU_PADDING_RIGHT: f32 = 17.0;
const CONTEXT_MENU_PADDING_V: f32 = 8.0;

/// tdesktop menu icon for a message context menu action (`st::menuIcon*`).
fn context_menu_icon(id: &str, fallback: Option<IconKind>) -> Option<tg_ui::tg_style::Icon> {
    Some(match id {
        "reply" | "reply_quote" => st::menu_icon_reply,
        "edit" => st::menu_icon_edit,
        "pin" => st::menu_icon_pin,
        "copy_text" | copy_selection::MENU_ID_COPY_SELECTED => st::menu_icon_copy,
        crate::history::read_receipts::MENU_ID_EDITED => st::when_edited,
        crate::history::read_receipts::MENU_ID_ORIGINAL => st::when_original,
        "copy_link" => st::menu_icon_link,
        "translate" => st::menu_icon_translate,
        "forward" => st::menu_icon_forward,
        "delete" | "moderate" | "remove_participant_reactions" | "stop_poll" => {
            st::menu_icon_delete
        }
        "select" => st::menu_icon_select,
        "reschedule" => st::menu_icon_reschedule,
        "report" | "report_msg_reaction" => st::menu_icon_report,
        "save_as" => st::menu_icon_download,
        "draw_to_reply" => st::menu_icon_draw,
        "save_gif" => st::menu_icon_gif,
        "fave_sticker" => st::menu_icon_stickers,
        "block_from_replies" => st::menu_icon_block,
        "who_reacted" => st::menu_icon_reactions,
        "open_comments" => st::menu_icon_show_in_chat,
        _ => return fallback.and_then(tg_ui::icons::style_icon_for_kind),
    })
}

/// Geometry of the open message context menu and its reaction strip.
struct ContextMenuGeometry {
    menu: Rect,
    strip: Rect,
    row_h: f32,
    sep_h: f32,
}

fn context_menu_geometry(
    ctx: &egui::Context,
    anchor: Pos2,
    items: &[MenuItem],
    reaction_count: usize,
    style: &PopupMenuStyle,
) -> ContextMenuGeometry {
    let menu_st = &style.menu;
    let font = menu_st.item_style.font.font_id();
    let row_h = CONTEXT_MENU_PADDING_V * 2.0 + menu_st.item_style.font.line_height();
    let sep_h = menu_st.separator.padding.vertical() + menu_st.separator.width;
    let mut width = menu_st.width_min;
    let mut height = style.scroll_padding.vertical();
    for item in items {
        match item {
            MenuItem::Separator => height += sep_h,
            MenuItem::Action { label, .. } | MenuItem::Toggle { label, .. } => {
                height += row_h;
                let w = ctx.fonts_mut(|f| {
                    f.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE)
                        .size()
                        .x
                });
                width = width.max(CONTEXT_MENU_TEXT_LEFT + w + CONTEXT_MENU_PADDING_RIGHT);
            }
        }
    }
    width = width.clamp(menu_st.width_min, menu_st.width_max);
    let (strip_w, strip_room) = if reaction_count == 0 {
        (0.0, 0.0)
    } else {
        (
            CONTEXT_STRIP_SKIP * 2.0 + (reaction_count as f32 + 1.0) * CONTEXT_STRIP_SIZE,
            CONTEXT_STRIP_HEIGHT + CONTEXT_STRIP_GAP,
        )
    };
    let screen = ctx.viewport_rect();
    let x = anchor
        .x
        .min(screen.max.x - width - 8.0)
        .max(screen.min.x + 8.0);
    let y = anchor
        .y
        .min(screen.max.y - height - 8.0)
        .max(screen.min.y + 8.0 + strip_room);
    let menu = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, height));
    let strip = Rect::from_min_size(
        Pos2::new(
            (x - CONTEXT_STRIP_LEFT_SHIFT)
                .min(screen.max.x - strip_w - 8.0)
                .max(screen.min.x + 8.0),
            y - CONTEXT_STRIP_GAP - CONTEXT_STRIP_HEIGHT,
        ),
        Vec2::new(strip_w, CONTEXT_STRIP_HEIGHT),
    );
    ContextMenuGeometry {
        menu,
        strip,
        row_h,
        sep_h,
    }
}

/// Paints the reaction strip (`HistoryView::Reactions::Selector`); returns the clicked id.
fn paint_reaction_strip(
    ui: &mut Ui,
    base_id: Id,
    strip_rect: Rect,
    reactions: &[String],
    style: &PopupMenuStyle,
    assets: &mut MediaAssetCache,
) -> Option<String> {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    let menu_st = &style.menu;
    let mut triggered = None;
    tg_ui::painter::BoxShadow::new(style.shadow).paint_with_opacity(
        &ctx,
        &painter,
        strip_rect,
        CONTEXT_STRIP_HEIGHT * 0.5,
        style.shadow.opacity,
    );
    painter.rect_filled(
        strip_rect,
        CornerRadius::same((CONTEXT_STRIP_HEIGHT * 0.5) as u8),
        menu_st.item_bg,
    );
    let cell_y = strip_rect.center().y - CONTEXT_STRIP_SIZE * 0.5;
    let cell_at = |i: usize| {
        Rect::from_min_size(
            Pos2::new(
                strip_rect.left() + CONTEXT_STRIP_SKIP + i as f32 * CONTEXT_STRIP_SIZE,
                cell_y,
            ),
            Vec2::splat(CONTEXT_STRIP_SIZE),
        )
    };
    for (i, emoji) in reactions.iter().enumerate() {
        let cell = cell_at(i);
        let resp = ui.interact(cell, base_id.with(("react", i)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, emoji.as_str()));
        if resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            painter.circle_filled(
                cell.center(),
                CONTEXT_STRIP_SIZE * 0.5,
                menu_st.item_bg_over,
            );
        }
        let image = Rect::from_center_size(cell.center(), Vec2::splat(CONTEXT_STRIP_IMAGE));
        crate::history::reaction_buttons::paint_reaction_choice(
            &painter,
            assets.emoji(),
            emoji,
            image,
            menu_st.item_fg,
        );
        if resp.clicked() {
            triggered = Some(format!("{CONTEXT_STRIP_REACTION_PREFIX}{emoji}"));
        }
    }
    let expand = cell_at(reactions.len());
    let resp = ui.interact(expand, base_id.with("react_more"), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "More reactions"));
    if resp.hovered() {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    painter.circle_filled(expand.center(), 11.0, menu_st.item_bg_over);
    let c = expand.center();
    painter.add(egui::Shape::line(
        vec![
            Pos2::new(c.x - 4.0, c.y - 1.5),
            Pos2::new(c.x, c.y + 2.5),
            Pos2::new(c.x + 4.0, c.y - 1.5),
        ],
        Stroke::new(1.5, menu_st.item_icon_fg),
    ));
    if resp.clicked() {
        triggered = Some("react_more".to_owned());
    }
    triggered
}

/// Paints the menu card (`Ui::PopupMenu` with `st::menuWithIcons`); returns the clicked id.
fn paint_context_menu_card(
    ui: &mut Ui,
    base_id: Id,
    geo: &ContextMenuGeometry,
    items: &[MenuItem],
    style: &PopupMenuStyle,
) -> Option<String> {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    let menu_st = &style.menu;
    let font = menu_st.item_style.font.font_id();
    let menu_rect = geo.menu;
    let mut triggered = None;
    tg_ui::painter::BoxShadow::new(style.shadow).paint_with_opacity(
        &ctx,
        &painter,
        menu_rect,
        style.radius,
        style.shadow.opacity,
    );
    painter.rect_filled(
        menu_rect,
        CornerRadius::same(style.radius as u8),
        menu_st.item_bg,
    );
    let clipped = painter.with_clip_rect(menu_rect);
    let mut cursor_y = menu_rect.top() + style.scroll_padding.top;
    for (idx, item) in items.iter().enumerate() {
        let (id, label, icon, attention) = match item {
            MenuItem::Separator => {
                let sep_y = cursor_y + menu_st.separator.padding.top;
                clipped.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(menu_rect.left(), sep_y),
                        Vec2::new(menu_rect.width(), menu_st.separator.width),
                    ),
                    CornerRadius::ZERO,
                    menu_st.separator.fg,
                );
                cursor_y += geo.sep_h;
                continue;
            }
            MenuItem::Action {
                id,
                label,
                icon,
                attention,
                ..
            } => (id, label, *icon, *attention),
            MenuItem::Toggle {
                id, label, icon, ..
            } => (id, label, *icon, false),
        };
        let row = Rect::from_min_size(
            Pos2::new(menu_rect.left(), cursor_y),
            Vec2::new(menu_rect.width(), geo.row_h),
        );
        cursor_y += geo.row_h;
        let resp = ui.interact(row, base_id.with(("item", idx)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.as_str()));
        let hovered = resp.hovered();
        if hovered {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            clipped.rect_filled(row, CornerRadius::ZERO, menu_st.item_bg_over);
        }
        let (fg, icon_fg) = if attention {
            (menu_st.item_fg_attention, menu_st.item_fg_attention)
        } else if hovered {
            (menu_st.item_fg_over, menu_st.item_icon_fg_over)
        } else {
            (menu_st.item_fg, menu_st.item_icon_fg)
        };
        if let Some(style_icon) = context_menu_icon(id, icon) {
            let icon_rect = Rect::from_min_size(
                Pos2::new(row.left() + CONTEXT_MENU_ICON_LEFT, row.top() + 5.0),
                Vec2::splat(24.0),
            );
            tg_app_core::ui_icons::paint_style_tinted(&clipped, icon_rect, style_icon, icon_fg);
        }
        clipped.text(
            Pos2::new(row.left() + CONTEXT_MENU_TEXT_LEFT, row.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            font.clone(),
            fg,
        );
        if resp.clicked() {
            triggered = Some(id.clone());
        }
    }
    triggered
}

impl HistoryInnerWidget {
    /// Paints the open message context menu and the reaction strip above it. Returns the
    /// triggered item id; a strip reaction comes back as `"react:<emoji>"`, the expand button as
    /// `"react_more"`.
    fn show_message_menu(
        &mut self,
        ctx: &egui::Context,
        items: &[MenuItem],
        reactions: &[String],
        style: &PopupMenuStyle,
    ) -> Option<String> {
        if !self.context_menu.is_open() {
            return None;
        }
        let over = tg_ui::over::Over::menu(ctx, ("tg_hist_msg_menu", self.id_salt()));
        let geo = context_menu_geometry(ctx, self.context_menu_pos, items, reactions.len(), style);
        let bounds = if reactions.is_empty() {
            geo.menu
        } else {
            geo.menu.union(geo.strip)
        };
        let base_id = Id::unique(("tg_hist_msg_menu", self.id_salt()));
        let assets = &mut self.assets;
        let area = egui::Area::new(base_id.with("area"))
            .order(egui::Order::Foreground)
            .fixed_pos(bounds.min)
            .show(ctx, |ui| {
                ui.allocate_exact_size(bounds.size(), Sense::hover());
                let from_strip = if reactions.is_empty() {
                    None
                } else {
                    paint_reaction_strip(ui, base_id, geo.strip, reactions, style, assets)
                };
                let from_menu = paint_context_menu_card(ui, base_id, &geo, items, style);
                from_strip.or(from_menu)
            });
        let triggered = area.inner;
        let outside_click = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !area.response.rect.contains(p))
        });
        let escape = over.back();
        if triggered.is_some()
            || escape
            || (outside_click && ctx.cumulative_frame_nr() > self.context_menu_opened_frame)
        {
            self.context_menu.close();
        }
        triggered
    }
}

/// Whether a message bubble shows the sender name header: group messages from others that
/// start a new block, and broadcast channel posts (Telegram Desktop 7.4.6 titles each post).
fn shows_from_name(msg: &HistoryMessage, show_sender_in_chat: bool, attached: bool) -> bool {
    if msg.is_service() {
        return false;
    }
    let channel_post = msg.is_post && matches!(msg.peer_id.kind(), PeerKind::Channel);
    channel_post || (show_sender_in_chat && !msg.outgoing && !attached)
}

/// Paints the round fast-share button right of a channel post (`HistoryView::Message`
/// `drawRightAction`, `st::historyFastShareSize` / `Left` / `Bottom`). Returns `true` on click.
fn paint_fast_share_button(
    ui: &mut Ui,
    msg_id: MsgId,
    bubble_rect: Rect,
    colors: &HistoryColors,
) -> bool {
    let size = 31.0;
    let rect = Rect::from_min_size(
        Pos2::new(
            bubble_rect.right() + 13.0,
            bubble_rect.bottom() - 5.0 - size,
        ),
        Vec2::splat(size),
    );
    let resp = ui.interact(
        rect,
        Id::unique(("tg_fast_share", msg_id.0)),
        Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            tg_lang::tr::lng_context_forward_msg(),
        )
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter()
        .circle_filled(rect.center(), size * 0.5, colors.service_bg);
    tg_app_core::ui_icons::paint_style_tinted(
        ui.painter(),
        rect,
        st::history_fast_share_icon,
        colors.service_fg,
    );
    resp.clicked()
}

/// Bottom-right anchor of a bubble-less message's right action (`Gif::draw` / `UnwrappedMedia`
/// `fullRight` / `fullBottom`): past the round video's info pill, or the media's right edge.
pub(crate) fn unwrapped_right_action_anchor(layout: &MessageLayout, origin: Pos2) -> Rect {
    let media = hist_rect_to_egui(layout.media_rect, origin.x, origin.y);
    let right = if layout.bottom_info_rect.is_empty() {
        media.right()
    } else {
        hist_rect_to_egui(layout.bottom_info_rect, origin.x, origin.y)
            .right()
            .max(media.left() + media.width().min(media.height()))
    };
    Rect::from_min_max(media.min, Pos2::new(right, media.bottom()))
}

/// `st::historyFastShareSize`.
pub(crate) const HISTORY_FAST_SHARE_SIZE_F: f32 = 31.0;
/// `st::historyFastShareLeft`.
pub(crate) const HISTORY_FAST_SHARE_LEFT_F: f32 = 13.0;
/// `st::historyFastShareBottom`.
pub(crate) const HISTORY_FAST_SHARE_BOTTOM_F: f32 = 5.0;

/// Short replies count under the side comments icon (`HistoryMessageViews::repliesSmall`).
fn side_comments_count_galley(
    ui: &Ui,
    count: u32,
    colors: &HistoryColors,
) -> Option<std::sync::Arc<egui::Galley>> {
    (count > 0).then(|| {
        ui.painter().layout_no_wrap(
            crate::history::bubble::format_compact_views(count),
            FontId::new(13.0, tg_ui::fonts::family_semibold()),
            colors.service_fg,
        )
    })
}

/// `Message::rightActionSize` for the comments action (with or without the count line).
fn side_action_size(count_galley: Option<&std::sync::Arc<egui::Galley>>) -> Vec2 {
    count_galley.map_or(Vec2::splat(HISTORY_FAST_SHARE_SIZE_F), |g| {
        Vec2::new(
            HISTORY_FAST_SHARE_SIZE_F.max(2.0 * HISTORY_FAST_SHARE_BOTTOM_F + g.size().x.ceil()),
            HISTORY_FAST_SHARE_SIZE_F + HISTORY_FAST_SHARE_BOTTOM_F + g.size().y.ceil(),
        )
    })
}

/// Height of a bubble-less message's right action (comments or fast share), `0` without one.
pub(crate) fn unwrapped_right_action_height(
    ui: &Ui,
    msg: &HistoryMessage,
    colors: &HistoryColors,
) -> f32 {
    if !(msg.is_post && matches!(msg.peer_id.kind(), PeerKind::Channel)) {
        return 0.0;
    }
    let count = msg.extra.replies_count.unwrap_or(0);
    side_action_size(side_comments_count_galley(ui, count, colors).as_ref()).y
}

/// Paints the comments right action of a bubble-less channel post (`Message::drawRightAction`
/// with `displayRightActionComments`: `historyFastCommentsIcon` plus the short replies count).
/// Returns `true` on click.
fn paint_side_comments_button(
    ui: &mut Ui,
    msg_id: MsgId,
    count: u32,
    anchor: Rect,
    colors: &HistoryColors,
) -> bool {
    const SIZE: f32 = HISTORY_FAST_SHARE_SIZE_F;
    let count_galley = side_comments_count_galley(ui, count, colors);
    let size = side_action_size(count_galley.as_ref());
    let rect = Rect::from_min_size(
        Pos2::new(
            anchor.right() + HISTORY_FAST_SHARE_LEFT_F,
            anchor.bottom() - HISTORY_FAST_SHARE_BOTTOM_F - size.y,
        ),
        size,
    );
    let resp = ui.interact(
        rect,
        Id::unique(("tg_side_comments", msg_id.0)),
        Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{count} comments"))
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let radius = (SIZE / 2.0).round() as u8;
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius), colors.service_bg);
    tg_app_core::ui_icons::paint_style_tinted(
        ui.painter(),
        Rect::from_min_size(rect.min, Vec2::new(rect.width(), SIZE)),
        st::history_fast_comments_icon,
        colors.service_fg,
    );
    if let Some(galley) = count_galley {
        let x = rect.center().x - galley.size().x / 2.0;
        ui.painter()
            .galley(Pos2::new(x, rect.top() + SIZE), galley, colors.service_fg);
    }
    resp.clicked()
}

/// "Translate" after "Copy Text" (`HistoryView::AddTranslateAction`), with Settings > "Show Translate
/// button".
fn add_translate_item(items: &mut Vec<MenuItem>, msg: &HistoryMessage) {
    if msg.text.is_empty() || msg.extra.translated_text.is_some() {
        return;
    }
    let is_copy =
        |item: &MenuItem| matches!(item, MenuItem::Action { id, .. } if id == "copy_text");
    if let Some(copy) = items.iter().position(is_copy) {
        let item = MenuItem::action("translate", tg_lang::tr::lng_context_translate());
        items.insert(copy + 1, item);
    }
}

/// The only other person who reacted to `msg_id`; `None` when there are more, or when nobody
/// knows.
pub(super) fn only_other_reactor(
    backend: &dyn HistoryBackend,
    peer_id: PeerId,
    msg_id: MsgId,
) -> Option<PeerId> {
    let page = backend.message_reactions_list(peer_id, msg_id, None, None, 10);
    let page = page.ok().filter(|page| page.next_offset.is_none())?;
    let mut others = page.entries.iter().filter(|e| !e.is_my).map(|e| e.peer_id);
    let first = others.next()?;
    others.all(|other| other == first).then_some(first)
}

/// Whether somebody else has put a reaction on `msg`: only that one can be reported
/// (`Api::GetReactionReportCapabilities`). Stars are paid and are no reaction of this kind.
fn has_reactions_of_others(msg: &HistoryMessage) -> bool {
    msg.reactions
        .iter()
        .filter(|r| r.emoji != PAID_REACTION_KEY)
        .any(|r| r.count > u32::from(r.chosen))
}

/// Builds the message context menu in Telegram Desktop 7.4.6 order
/// (`HistoryInner::showContextMenu`): Reply, Edit, Pin, Copy Text, Copy Link, media actions,
/// Forward, Delete, Report, Select. Reactions are chosen from the strip above the menu.
pub(super) fn build_context_menu_items(
    msg: &HistoryMessage,
    peer: &HistoryPeerInfo,
    has_quote_selection: bool,
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if msg.id.is_local() {
        // `HistoryInner::showContextMenu`: a message being sent (or whose send failed) is not
        // regular, so it can only be copied and deleted.
        if !msg.text.is_empty() || msg.extra.rich_message.is_some() {
            items.push(MenuItem::action(
                "copy_text",
                tg_lang::tr::lng_context_copy_text(),
            ));
        }
        items.push(MenuItem::action(
            "delete",
            tg_lang::tr::lng_context_delete_msg(),
        ));
        return items;
    }
    let is_group_like = matches!(peer.summary.kind, PeerKind::Group | PeerKind::Channel);

    if !msg.reactions.is_empty() && is_group_like {
        let total_reacts: u32 = msg.reactions.iter().map(|r| r.count).sum();
        items.push(
            MenuItem::action("who_reacted", format!("Who Reacted ({total_reacts})..."))
                .with_icon(IconKind::Info),
        );
        if msg
            .reactions
            .iter()
            .any(|r| r.emoji == "⭐" || r.emoji == "★")
        {
            items.push(
                MenuItem::action("star_reaction", tg_lang::tr::lng_paid_react_title())
                    .with_icon(IconKind::Star),
            );
        }
        let by_others = has_reactions_of_others(msg);
        // `GetReactionReportCapabilities`: `asMegagroup()` and `isPublic()`.
        let public_group = peer.summary.kind == PeerKind::Group && peer.summary.username.is_some();
        if by_others && public_group {
            items.push(
                MenuItem::action("report_msg_reaction", tg_lang::tr::lng_report_reaction())
                    .with_icon(IconKind::Info),
            );
        }
        if by_others && peer.can_delete && !msg.outgoing && msg.from_id != peer.summary.id {
            items.push(
                MenuItem::action(
                    "remove_participant_reactions",
                    "Remove Participant Reactions",
                )
                .with_icon(IconKind::Trash)
                .attention(),
            );
        }
        items.push(MenuItem::Separator);
    }

    items.push(MenuItem::action(
        "reply",
        tg_lang::tr::lng_context_reply_msg(),
    ));
    if has_quote_selection && !msg.extra.restricted {
        items.push(MenuItem::action("reply_quote", "Reply with Quote"));
    }

    if let Some(HistoryMedia::Poll(ref poll)) = msg.media {
        if !poll.is_anonymous && poll.total_voters > 0 {
            items.push(
                MenuItem::action("poll_voters", "View Poll Voters...").with_icon(IconKind::Info),
            );
        }
        if !poll.closed && !poll.is_quiz && poll.options.iter().any(|o| o.chosen) {
            items.push(MenuItem::action("retract_vote", "Retract Vote").with_icon(IconKind::Back));
        }
        if !poll.closed && msg.outgoing {
            items.push(
                MenuItem::action("stop_poll", "Stop Poll")
                    .with_icon(IconKind::Trash)
                    .attention(),
            );
        }
    }

    if msg.extra.replies_count.is_some() && msg.is_post {
        items.push(MenuItem::action("open_comments", "Open Comments").with_icon(IconKind::Info));
    }

    if msg.outgoing
        && (!msg.text.is_empty() || msg.extra.rich_message.is_some())
        && peer.summary.can_send
    {
        items.push(MenuItem::action(
            "edit",
            tg_lang::tr::lng_context_edit_msg(),
        ));
    }

    if peer.can_pin {
        items.push(MenuItem::action(
            "pin",
            if msg.is_pinned {
                tg_lang::tr::lng_context_unpin_msg()
            } else {
                tg_lang::tr::lng_context_pin_msg()
            },
        ));
    }

    if !msg.text.is_empty() || msg.extra.rich_message.is_some() {
        items.push(MenuItem::action(
            "copy_text",
            tg_lang::tr::lng_context_copy_text(),
        ));
    }
    if msg.extra.translated_text.is_some() {
        items.push(MenuItem::action(
            "translate",
            tg_lang::tr::lng_translate_show_original(),
        ));
    }
    if is_group_like {
        let copy_link_label = if msg.is_post {
            tg_lang::tr::lng_context_copy_post_link()
        } else {
            tg_lang::tr::lng_context_copy_message_link()
        };
        items.push(MenuItem::action("copy_link", copy_link_label));
    }

    if msg.media.is_some() {
        items.push(MenuItem::action(
            "save_as",
            tg_lang::tr::lng_context_save_file(),
        ));
    }
    if matches!(msg.media, Some(HistoryMedia::Photo(_))) && peer.summary.can_send {
        items.push(MenuItem::action("draw_to_reply", "Draw to Reply"));
    }
    if matches!(msg.media, Some(HistoryMedia::Video(ref v)) if v.is_gif) {
        items.push(MenuItem::action("save_gif", "Save GIF"));
    }
    if matches!(msg.media, Some(HistoryMedia::Sticker(_))) {
        items.push(MenuItem::action("fave_sticker", "Add Sticker to Favorites"));
    }
    if matches!(msg.media, Some(HistoryMedia::Voice(_)))
        || matches!(msg.media, Some(HistoryMedia::Document(ref d)) if d.mime_type.starts_with("audio/"))
    {
        items.push(MenuItem::action(
            "save_ringtone",
            tg_lang::tr::lng_context_save_custom_sound(),
        ));
    }

    items.push(MenuItem::action(
        "forward",
        tg_lang::tr::lng_context_forward_msg(),
    ));

    if peer.can_delete {
        if can_moderate_message(msg, peer) {
            items.push(
                MenuItem::action("moderate", "Moderate...")
                    .with_icon(IconKind::Trash)
                    .attention(),
            );
        }
        items.push(MenuItem::action(
            "delete",
            tg_lang::tr::lng_context_delete_msg(),
        ));
    }

    if !msg.outgoing && is_group_like {
        items.push(MenuItem::action(
            "report",
            tg_lang::tr::lng_context_report_msg(),
        ));
    }
    if !msg.outgoing && !msg.is_service() && is_replies_chat_peer(peer) {
        items.push(
            MenuItem::action("block_from_replies", "Block User...")
                .with_icon(IconKind::Trash)
                .attention(),
        );
    }

    items.push(MenuItem::action(
        "select",
        tg_lang::tr::lng_context_select_msg(),
    ));
    drop_items_of_timed_media(&mut items, msg);
    drop_items_of_old_part(&mut items, msg);
    items
}

/// What the old group does not allow any more. It is deactivated, so nothing is pinned there
/// (`PeerData::canPinMessages`); its messages are answered in the supergroup. A message of a basic group has no link
/// (`HistoryItem::hasDirectLink`), and nobody is moderated in one. Editing one's own message,
/// reactions, forwarding and deleting stay.
fn drop_items_of_old_part(items: &mut Vec<MenuItem>, msg: &HistoryMessage) {
    if !msg.id.is_old_part() {
        return;
    }
    items.retain(|item| {
        !matches!(item, MenuItem::Action { id, .. } if matches!(
            id.as_str(),
            "draw_to_reply"
                | "pin"
                | "copy_link"
                | "moderate"
                | "remove_participant_reactions"
        ))
    });
    let is =
        |item: &MenuItem, name: &str| matches!(item, MenuItem::Action { id, .. } if id == name);
    if !items.iter().any(|item| is(item, "delete")) {
        // `HistoryItem::canDelete`: in a basic group everyone deletes any message, for themselves.
        let after = items.iter().position(|item| is(item, "forward"));
        items.insert(
            after.map_or(items.len(), |i| i + 1),
            MenuItem::action("delete", tg_lang::tr::lng_context_delete_msg()),
        );
    }
}

/// Drops what would keep or pass on media with a self-destruct timer
/// (`MediaPhoto::allowsForward`, `HistoryItem::forbidsSaving`).
fn drop_items_of_timed_media(items: &mut Vec<MenuItem>, msg: &HistoryMessage) {
    if !msg.extra.has_timer() {
        return;
    }
    items.retain(|item| {
        !matches!(item, MenuItem::Action { id, .. } if matches!(
            id.as_str(),
            "forward" | "save_as" | "save_gif" | "save_ringtone" | "draw_to_reply" | "copy_text"
        ))
    });
}

fn suggested_save_name(msg: &HistoryMessage) -> String {
    match file_media(msg) {
        Some(HistoryMedia::Photo(p)) => p.file_name.clone(),
        Some(HistoryMedia::Video(v)) => v.file_name.clone(),
        Some(HistoryMedia::Document(d)) => d.file_name.clone(),
        Some(HistoryMedia::Album(items)) => items
            .first()
            .map_or_else(|| "album.jpg".to_owned(), |it| it.label.clone()),
        Some(HistoryMedia::Voice(_)) => format!("voice_{}.ogg", msg.id.0),
        Some(HistoryMedia::Sticker(s)) => format!("sticker_{}.tgs", s.sticker_id),
        _ => format!("message_{}.txt", msg.id.0),
    }
}

/// Width of the last wrapped line of a message body at `max_wrap` (where the date skip block
/// goes in `Ui::Text::String`).
fn last_line_width(
    ui: &Ui,
    text: &tg_text::TextWithEntities,
    palette: &tg_ui::stand_in::TextPalette,
    base_color: Color32,
    max_wrap: i32,
) -> i32 {
    let rich = entities_to_rich_text(text);
    let job = tg_ui::text::build_layout_job(
        &rich,
        &message_text_style(),
        palette,
        base_color,
        (max_wrap as f32).max(40.0),
        None,
        true,
    );
    let galley = ui.painter().layout_job(job);
    galley.rows.last().map_or(0, |row| {
        // A line that wraps keeps its space, which takes no room.
        row.rect_without_leading_space().width().ceil() as i32
    })
}

fn paint_selection_checkbox(
    painter: &egui::Painter,
    place: Rect,
    selected: bool,
    colors: &HistoryColors,
) {
    let style = &st::msg_selection_check;
    let line = style.width.raw() as f32;
    let radius = place.width() / 2.0;
    let fill = if selected {
        crate::history::look::named(colors, "boxTextFgGood")
    } else {
        colors.service_bg
    };
    painter.circle_filled(place.center(), radius, fill);
    // Qt draws the line over the edge, egui outside of the radius.
    let border = Stroke::new(line, crate::history::look::named(colors, "windowBg"));
    painter.circle_stroke(place.center(), radius - line / 2.0, border);
    if selected {
        crate::history::look::paint_icon(painter, place.min, style.check, None, colors);
    }
}

/// The room above and below a web page in a bubble (`st::mediaInBubbleSkip` twice).
const LINK_PREVIEW_SKIPS: i32 = 2 * tg_history::consts::MEDIA_IN_BUBBLE_SKIP;

/// Returns `colors` with the service bubbles of the palette (`msgServiceBg`): on the background a
/// theme brings along they are not adjusted.
#[must_use]
pub fn colors_for_default_wallpaper(colors: &HistoryColors) -> HistoryColors {
    let mut out = *colors;
    out.service_bg = crate::history::look::named(colors, "msgServiceBg");
    out.service_fg = crate::history::look::named(colors, "msgServiceFg");
    out
}

/// Gives the service bubbles the tone of a wallpaper that was chosen
/// (`ChatBackground::adjustPaletteUsingColor`).
fn adjust_service_bg(ctx: &egui::Context, peer_id: PeerId, colors: &mut HistoryColors) {
    let background = tg_app_settings::themes::active_chat_background(ctx);
    let tone = background
        .lock()
        .ok()
        .and_then(|mut background| background.service_tone(Some(peer_id.0)));
    if let Some(tone) = tone {
        let base = tg_ui::theme::egui_color_to_theme(colors.service_bg);
        let adjusted = tg_theme::theme_adjusted_color(base, tone);
        colors.service_bg = tg_ui::theme::theme_color_to_egui(adjusted);
    }
}

impl HistoryInnerWidget {
    /// Paints the active chat background (`tg_app_settings::themes::active_chat_background`):
    /// the Classic pattern wallpaper by default in Day, flat `#0E1621` in Night.
    fn paint_chat_wallpaper(&mut self, ui: &mut Ui, rect: Rect, colors: &HistoryColors) {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, colors.canvas_bg);
        let background = tg_app_settings::themes::active_chat_background(ui.ctx());
        if let Ok(mut bg) = background.lock() {
            bg.set_dark_mode(colors.is_night);
            bg.paint(ui, rect, Some(self.peer_id.0));
        };
    }
}

/// The date between messages (`ItemDateText`, `langDayOfMonthFull`): `"November 21"`, and
/// `"November 21, 2025"` when it is of another year than `now_unix`.
#[must_use]
pub fn format_date_separator(unix_secs: i32, now_unix: i64) -> String {
    tg_app_core::dates::day_of_month_full_at(unix_secs, now_unix)
}

/// Message bottom-info time in the local time zone (`HistoryView::BottomInfo`, `"H:mm"`).
#[must_use]
pub fn message_time_text(msg: &HistoryMessage) -> String {
    tg_history::datetime::format_time_short(LocalDateTime::from_unix_local(i64::from(
        msg.date_unix,
    )))
}

/// Widest bubble content for a `viewport_w` chat (`Message::resizeGetHeight`): the width minus
/// `st::msgMargin` left/right, minus `st::msgPhotoSkip` when the sender userpic is shown, capped
/// at `st::msgMaxWidth`.
fn bubble_content_max_width(viewport_w: i32, has_from_photo: bool) -> i32 {
    let photo_skip = if has_from_photo { MSG_PHOTO_SKIP } else { 0 };
    (viewport_w - MSG_MARGIN.left - MSG_MARGIN.right - photo_skip).min(MSG_MAX_WIDTH)
}

#[path = "inner_drag_select.rs"]
mod drag_select;

#[path = "item_reveal.rs"]
mod item_reveal;
#[path = "inner_scroll_date.rs"]
mod scroll_date;

#[path = "joined_line.rs"]
mod joined_line;
#[path = "inner_place.rs"]
mod place;

#[cfg(test)]
#[path = "inner_factcheck_tests.rs"]
mod factcheck_tests;

#[cfg(test)]
#[path = "inner_caption_tests.rs"]
mod caption_tests;

#[cfg(test)]
#[path = "inner_bubble_layout_tests.rs"]
mod bubble_layout_tests;

#[cfg(test)]
#[path = "inner_font_evidence.rs"]
mod font_evidence;

/// `HistoryWidget::unreadBarTop`: the scroll top that puts the "Unread messages" bar of item
/// `idx` at the top of the view (below the item's date badge, at the offset the bar is painted).
fn unread_bar_scroll_top(list: &tg_history::HistoryList, idx: usize) -> i32 {
    // `countInitialScrollTop`: the whole history is unread and loaded from its start.
    if idx == 0 && list.loaded_at_top {
        return 0;
    }
    let Some(item) = list.items().get(idx) else {
        return 0;
    };
    (list.item_top(idx) + item.displayed_date_height + unread_bar_margin_top()).max(0)
}
