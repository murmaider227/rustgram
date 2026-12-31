//! Chat history view: top bar, pinned bar, contact status bar, virtualized message list,
//! scroll-to-bottom FAB, multi-select mode, context menu, and compose controls.
//!
//! Port origin: `Telegram/SourceFiles/history/history_widget.h`,
//! `Telegram/SourceFiles/history/history_widget.cpp`,
//! `Telegram/SourceFiles/history/history_inner_widget.cpp`,
//! `Telegram/SourceFiles/history/view/*`, and
//! `Telegram/SourceFiles/history/view/controls/history_view_compose_controls.cpp`.

pub use tg_app_core::history::backend;
mod album;
pub mod bars;
pub mod birthday_cake;
pub mod bubble;
pub mod bubble_info;
pub mod compose;
pub mod compose_boxes;
pub mod compose_extras;
pub mod compose_search;
pub mod compose_stash;
pub mod copy_restriction;
pub mod copy_selection;
pub mod cover_tag;
pub mod delete_box;
mod delete_collapse;
mod delete_dissolve;
pub mod draft_options;
mod draw_reply;
pub mod edit_caption;
pub mod emoji_interactions;
mod entity_clicks;
pub mod factcheck;
mod field_bar;
pub mod inline_media;
pub mod inner;
pub mod large_emoji;
mod link_preview;
pub mod look;
pub mod marking_read;
pub mod media;
pub mod message_text_state;
pub mod mock;
pub mod mock_ext;
pub mod monoforum;
pub mod name_line;
pub mod no_forwards_request;
pub mod paint_cache;
pub mod peer_menu;
pub mod photo_frame;
pub mod pull_to_next_channel;
mod pull_to_next_topic;
pub mod quick_action;
pub mod reaction_buttons;
mod read_gate;
pub mod read_receipts;
pub mod reply_preview;
pub mod rich_compose;
mod topic_menu;
pub use tg_app_core::history::sections_model;
mod paid_reactions;
pub mod place_list;
mod poll_view;
pub mod sections_ui;
pub mod send_flight;
mod service_links;
pub mod sponsored;
pub mod streamed_drafts;
pub mod suggestion_cards;
pub mod summary_header;
pub mod text_bridge;
mod timestamps;
pub use tg_app_core::history::theme;
mod bot_waits;
mod box_questions;
mod channel_bar;
mod chat_work;
mod corner_strip;
mod field_events;
mod field_focus;
mod place_field;
pub mod recording;
mod submitted;
pub mod todo;
mod topic_work;
pub mod unread_things;
mod unsent;
pub mod user_errors;
pub mod video_cover;
pub mod video_editor;
pub mod video_message_seek;
pub mod view_once;
use field_events::Outgoing;
pub mod voice_view;
pub use tg_app_info::boxes::welcome_messages;

mod article_drafts;
pub mod attach_desk;
pub mod attach_files;
mod attach_look;
mod draft_sync;
mod edit_drafts;
pub mod file_entry;
mod file_places;
#[cfg(test)]
mod inline_media_tests;
#[cfg(test)]
mod screenshot;
#[cfg(test)]
mod sections_screenshot;
#[cfg(test)]
mod sections_tests;
#[cfg(test)]
mod snap_w7_delete;
// Compiled everywhere, so that a changed call is seen on every system; its pictures are compared
// on Windows only (the Linux runner has no adapter).
#[cfg(test)]
mod snap_w9_chatui;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_album_tile_media;
#[cfg(test)]
mod tests_albums;
#[cfg(test)]
mod tests_alpha2_bubble_media;
#[cfg(test)]
mod tests_alpha2_slice_media;
#[cfg(test)]
mod tests_article_bar;
#[cfg(test)]
mod tests_attach_files;
#[cfg(test)]
mod tests_bidi;
#[cfg(test)]
mod tests_bubble_layout_snap;
#[cfg(test)]
mod tests_chat_search;
#[cfg(test)]
mod tests_chat_search_snap;
#[cfg(test)]
mod tests_corner_strip;
#[cfg(test)]
mod tests_cover_tag;
#[cfg(test)]
mod tests_dead_ends;
#[cfg(test)]
mod tests_draft_options;
#[cfg(test)]
mod tests_editors;
#[cfg(test)]
mod tests_emoji_status_snap;
#[cfg(test)]
mod tests_field_kept;
#[cfg(test)]
mod tests_file_entry;
#[cfg(test)]
mod tests_hostile_entities;
#[cfg(test)]
mod tests_join;
#[cfg(test)]
mod tests_joined_line;
#[cfg(test)]
mod tests_large_emoji_snap;
#[cfg(test)]
mod tests_link_preview;
#[cfg(test)]
mod tests_lists_review;
#[cfg(test)]
mod tests_lists_that_do_not_come;
#[cfg(test)]
mod tests_local_and_unread;
#[cfg(test)]
mod tests_message_links;
#[cfg(test)]
mod tests_old_part;
#[cfg(test)]
mod tests_open_at_bottom;
#[cfg(test)]
mod tests_open_at_unread;
#[cfg(test)]
mod tests_paid_stars;
#[cfg(test)]
mod tests_peer_menu;
#[cfg(test)]
mod tests_perf_frame;
#[cfg(test)]
mod tests_perf_prepared;
#[cfg(test)]
mod tests_photo_layout;
#[cfg(test)]
mod tests_photo_snap;
#[cfg(test)]
mod tests_places;
#[cfg(test)]
mod tests_places_snap;
#[cfg(test)]
mod tests_poll_look;
#[cfg(test)]
mod tests_reaction_flight;
#[cfg(test)]
mod tests_reactions_row_snap;
#[cfg(test)]
mod tests_reply_links;
#[cfg(test)]
mod tests_report_reaction;
#[cfg(test)]
mod tests_round_plate;
#[cfg(test)]
mod tests_round_video;
#[cfg(test)]
mod tests_round_video_snap;
#[cfg(test)]
mod tests_scroll_bottom;
#[cfg(test)]
mod tests_scroll_paging;
#[cfg(test)]
mod tests_sec3a;
#[cfg(test)]
mod tests_send_box;
#[cfg(test)]
mod tests_send_still;
#[cfg(test)]
mod tests_service_snap;
#[cfg(test)]
mod tests_shortcuts;
#[cfg(test)]
mod tests_silent_server;
#[cfg(test)]
mod tests_single_emoji;
#[cfg(test)]
mod tests_slow_boxes;
#[cfg(test)]
mod tests_slow_reports;
#[cfg(test)]
mod tests_slow_server;
#[cfg(test)]
mod tests_spoiler_snap;
#[cfg(test)]
mod tests_spoiler_state;
#[cfg(test)]
mod tests_tgb2971_pull;
#[cfg(test)]
mod tests_tgb3012_name_colors;
#[cfg(test)]
mod tests_tgb3161_corner_buttons;
#[cfg(test)]
mod tests_timestamps;
#[cfg(test)]
mod tests_topic_icons;
#[cfg(test)]
mod tests_transcribe_failure_snap;
#[cfg(test)]
mod tests_transfers;
#[cfg(test)]
mod tests_unsent;
#[cfg(test)]
mod tests_user_errors;
#[cfg(test)]
mod tests_video_editor_wire2;
#[cfg(test)]
mod tests_view_once;
#[cfg(test)]
mod tests_voice_bubble_tgb3181;
#[cfg(test)]
mod tests_voice_send;
#[cfg(test)]
mod tests_w4_text;
#[cfg(test)]
mod tests_w4_text_snap;
#[cfg(test)]
mod tests_w5_copy;
#[cfg(test)]
mod tests_w5_copy_snap;
#[cfg(test)]
mod tests_w5_delete;
#[cfg(test)]
mod tests_w8_block_selection;
#[cfg(test)]
mod tests_w8_copy_restriction;
#[cfg(test)]
mod tests_w8_custom_emoji_snap;
#[cfg(test)]
mod tests_w8_drag_select;
#[cfg(test)]
mod tests_w8_static_sticker;
#[cfg(test)]
mod tests_w8_sticker_time_snap;
#[cfg(test)]
mod tests_w8_wide_userpics;
#[cfg(test)]
mod tests_wave4_media;
#[cfg(test)]
mod tests_wp75_media_refresh;
#[cfg(test)]
mod tests_wp79_live_history;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{CornerRadius, FontId, Frame, Margin, Pos2, Rect, RichText, Stroke, Ui, Vec2};

use tg_bots::callback::{
    AcceptUrlAuthDecision, BotButtonAction, CallbackAnswerAction, CallbackAnswerCache,
    CallbackCacheKey, CallbackQueryRequest, SwitchInlineDecision, UrlAuthAcceptOutcome,
    UrlAuthDecision, UrlAuthSource, build_accept_url_auth, handle_callback_answer,
    handle_url_auth_accept_result, handle_url_auth_request_error, handle_url_auth_request_result,
};
use tg_bots::commands::PrivacyPolicyAction;
use tg_bots::inline::{SwitchPmButton, parse_inline_bot_query as parse_bot_inline_query};
use tg_bots::mini_app::AttachMenuToggleState;

use crate::bots::backend::BotChatSnapshot;
use crate::bots::boxes::{BotModalBox, BotModalOutcome, show_bot_modal_box};
use crate::bots::inline_keyboard::InlineKeyboardActivation;
use crate::bots::inline_results::{InlineResultsEvent, InlineResultsPanel};
use crate::bots::menus::{
    AttachMenuPopupEvent, BotCommandsPopupEvent, BotCommandsPopupParams, BotInfoHeaderEvent,
    BotMenuButtonAction, show_attach_menu_bots_popup, show_bot_commands_popup,
    show_bot_info_header,
};
use crate::bots::reply_keyboard::{ReplyKeyboardActivation, ReplyKeyboardWidget};
use crate::business::AppBusinessHost;
use crate::business::backend::BusinessBackend;
use crate::business::mock::MockBusinessBackend;
use crate::business::model::{
    BusinessOverviewSnapshot, PremiumLimitKind, PremiumLimitsData, QuickReplyAttachment,
    QuickReplyShortcut,
};
use crate::business::premium::{PremiumLimitsView, PremiumSettingsAction};
use crate::business::work::BusinessWork;
use crate::history::backend::{
    DocumentAttachment, HistoryBackend, HistoryMedia, HistoryMessage, HistoryPeerInfo,
    PhotoAttachment, PinnedMessageSummary, SendMessageExtended, SendMessageRequest, SendPlace,
    TranscribeToggleOutcome, VoiceAttachment, to_bot_full, to_bot_peer, to_bot_peer_kind,
};
use crate::history::bars::{
    BOT_START_BAR_HEIGHT, BUSINESS_BOT_BAR_HEIGHT, BusinessBotBarEvent, CONTACT_STATUS_HEIGHT,
    ContactStatusEvent, JOIN_REQUESTS_BAR_HEIGHT, PINNED_BAR_HEIGHT, PinnedBarEvent, TopBarEvent,
    UPLOAD_PROGRESS_ROW_HEIGHT, paint_bot_start_bar, paint_business_bot_bar,
    paint_contact_status_bar_with_confirm, paint_join_requests_bar, paint_pinned_bar,
    paint_scroll_to_bottom_button, paint_selection_top_bar, paint_top_bar_with_menu,
    paint_upload_progress_bar,
};
use crate::history::compose::{ComposeBotChrome, ComposeControls, ComposeEvent, SendShortcut};
use crate::history::compose_boxes::{
    AddPollOptionAction, AddPollOptionBoxState, AttachFilesBoxState, BlockFromRepliesAction,
    BlockFromRepliesBoxState, CreatePollBoxAction, CreatePollBoxState, DeleteConfirmAction,
    DeleteConfirmBoxState, LocationPickerAction, LocationPickerBoxState, ReportMessageAction,
    ReportMessageBoxState, ScheduleBoxAction, ScheduleBoxMode, ScheduleBoxState,
    ShareContactAction, ShareContactBoxState,
};
use crate::history::compose_extras::{
    InlineBotQueryHook, ReactionsPickerAction, ReactionsPickerState, TRANSLATE_BAR_HEIGHT,
    TranslateBarAction, TranslateBarState, detect_chat_language,
};
use crate::history::file_entry::FilePlace;
use crate::history::inner::{HistoryInnerWidget, InnerEvent};
use crate::history::mock::MockHistoryStore;
use crate::history::read_gate::{BackendReadGate, Gated};
use crate::history::rich_compose::{find_last_editable_outgoing, step_reply_target};
use crate::history::sections_model::ThreadKey;
use crate::history::sections_ui::{
    AdminLogSectionWidget, DEFAULT_SECTION_NOW_UNIX, ForumTopicHistoryWidget, ForumTopicsWidget,
    HistorySectionAction, HistorySectionKind, PinnedSectionWidget, RepliesSectionWidget,
    SavedSublistsWidget, ScheduledSectionWidget, SelfForwardsTaggerAction, SelfForwardsTaggerState,
    SubsectionTabsWidget, section_now_unix,
};
use crate::history::theme::HistoryColors;
use bot_waits::WaitsFor;
use tg_app_core::bots::backend::BotRequest;
use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::peer_menu::PeerMenuCaps;
use tg_app_core::history::pending_sends::EditStart;
use tg_app_core::history::sections_model::ForwardOptions;
use tg_app_core::stand_in::strings::Strings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{FullMsgId, MessageItem, MsgId, PeerId, PeerKind, PeerSummary};
use tg_app_core::webview::backend::{MiniAppOrigin, MiniAppSource};
use tg_app_info::boxes::about_cocoon::{AboutCocoonAction, AboutCocoonBoxState};
use tg_app_info::boxes::calendar::{CalendarBoxAction, CalendarBoxState};
use tg_app_info::boxes::compose_ai::{
    ComposeAiBoxAction, ComposeAiBoxState, TranslateBoxAction, TranslateBoxState,
};
use tg_app_info::boxes::join_requests::{JoinRequestsAction, JoinRequestsBoxState};
use tg_app_info::boxes::self_destruct::{
    MediaTtlPreset, SelfDestructionBoxAction, SelfDestructionBoxState, SelfDestructionBoxType,
};
use tg_app_info::boxes::sticker_creator::{
    StickerCreatorAction, StickerCreatorBoxState, StickerSetKind,
};
use tg_app_info::info::reactions_list::{
    PEER_LIST_PAGE_LIMIT, PollVotersAction, PollVotersWidget, ReactionsListAction,
    ReactionsListWidget,
};
use tg_app_media::media::player_bar::AudioPlayerBarEvent;
use tg_app_media::media::style::MEDIA_PLAYER_HEIGHT;

/// Simulated async latency for inline callback buttons so the loading spinner is observable.
const CALLBACK_SPINNER_DELAY_MS: u64 = 240;

#[derive(Debug, Clone)]
struct PendingHistoryCallback {
    msg_id: tg_bots::stand_in::FullMsgId,
    row: usize,
    col: usize,
    request: CallbackQueryRequest,
    bot_id: PeerId,
    bot_name: String,
    bot_verified: bool,
    bot_trusted_for_game: bool,
    deliver_at_ms: u64,
}

/// Forward draft to put on the compose bar once the chosen chat is open
/// (`MainWidget::setForwardDraft` after picking a chat in "Forward to...").
#[derive(Debug, Clone)]
struct PendingForwardDraft {
    target_peer: PeerId,
    from_peer: PeerId,
    msg_ids: Vec<MsgId>,
    options: ForwardOptions,
    summary: String,
}

#[derive(Debug, Clone)]
struct PendingInlinePrefill {
    target_peer: PeerId,
    bot_id: PeerId,
    bot_username: String,
    query: String,
}

/// Top bar height matching tdesktop's history top bar (`st::topBarHeight = 54px`).
pub const HISTORY_TOP_BAR_HEIGHT: f32 = 54.0;
/// Base compose bar height (`st::historySendSize.height`).
pub const COMPOSE_BAR_HEIGHT: f32 = 52.0;

/// Callback hook invoked when the user clicks the Emoji / Stickers / GIFs button
/// so `chat_helpers` can open or toggle its tabbed selector panel.
pub type EmojiPanelCallback = Box<dyn FnMut(PeerId) + Send>;

/// Events emitted by [`HistoryWidget`] to the parent shell (`MainWidget`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryAction {
    /// "Forward" for messages of a topic, comments or another place: choose the chat
    /// (`Window::ShowForwardMessagesBox`).
    ForwardMessages {
        /// Chat of the messages.
        from_peer: PeerId,
        /// The messages.
        msg_ids: Vec<MsgId>,
        /// What they say about their senders.
        options: ForwardOptions,
    },
    /// Open the comments of a post in the main window (from a separate chat window).
    OpenSection(HistorySectionKind),
    /// The comments that were to be shown are in a group that cannot be opened: tell why.
    CommentsUnavailable {
        /// The server's reason.
        reason: String,
        /// They were on the screen until now.
        was_open: bool,
    },
    /// "Save As..." of the message menu: ask for a place and save the file there.
    SaveFileAs {
        /// Chat of the message.
        peer_id: PeerId,
        /// The message.
        msg_id: MsgId,
        /// Suggested file name.
        file_name: String,
    },
    /// A click on a file: download it and open it with the program of the system.
    OpenFile {
        /// Chat of the message.
        peer_id: PeerId,
        /// The message.
        msg_id: MsgId,
        /// Name of the file.
        file_name: String,
    },
    /// User clicked the top-left Back button.
    Back,
    /// User clicked the third-column info button (`TopBarWidget::toggleInfoSection`).
    TogglePeerInfo(PeerId),
    /// User clicked the chat title (`TopBarWidget::infoClicked` -> `showPeerInfo`).
    ShowPeerInfo(PeerId),
    /// User submitted a message from the compose bar.
    SendMessage {
        /// Target peer id.
        peer_id: PeerId,
        /// Non-empty trimmed message body.
        text: String,
    },
    /// User clicked a sticker of a set: show the pack (`StickerSetBox`).
    OpenStickerSet(crate::history::backend::StickerSetId),
    /// User clicked a media attachment (photo, video, album tile, or voice note).
    OpenMedia {
        /// Peer owning the message.
        peer_id: PeerId,
        /// Message identifier.
        msg_id: MsgId,
        /// Optional index inside a grouped album.
        album_index: Option<usize>,
    },
    /// A click on a time in a text: show the video of this message from there.
    OpenVideoAt {
        /// Peer owning the message.
        peer_id: PeerId,
        /// Message identifier.
        msg_id: MsgId,
        /// Milliseconds from the start.
        position_ms: i64,
    },
    /// A click on `#tag@channel`: search the tag in that channel.
    SearchTag(String),
    /// User clicked a link or mention/bot command URL in a message.
    OpenLink(String),
    /// User clicked a hidden `messageEntityTextUrl` link or sandboxed widget external link
    /// requiring scheme validation and confirmation before opening externally.
    OpenHiddenLink {
        /// Target URL.
        url: String,
        /// When `true`, always show confirmation even on allowlisted domains (widget `ConfirmExternal`).
        force_confirm: bool,
    },
    /// User launched a Bot Mini App (or embedded HTML5 Game WebView) from the chat.
    ///
    /// Port of `InlineBots::AttachWebView::open` (`inline_bots/bot_attach_web_view.cpp`):
    /// requests a WebView launch URL with active theme params and opens the embedded Mini App panel.
    OpenMiniApp {
        /// Target bot peer id (`PeerId::from_user(...)`).
        bot_id: PeerId,
        /// Optional explicit button or game WebView URL (`None` for attach-menu / main-app launches).
        url: Option<String>,
        /// Optional deep-link `start_param` payload.
        start_param: Option<String>,
        /// Keyboard, bot menu and switch-inline buttons ask first (`WebViewInstance::confirmOpen`
        /// in `bot_attach_web_view.cpp`) unless the bot is verified or already trusted; attach
        /// menu, main app and game launches have their own flow.
        confirm_open: bool,
        /// What was clicked, and in which chat.
        origin: MiniAppOrigin,
    },
    /// User clicked a `switch_inline` button without `same_peer`: open a peer picker filtered
    /// by `peer_types`, then switch to the chosen chat with `@bot_username query` prefilled.
    SwitchInlineChooseChat {
        /// Target bot peer id (`PeerId::from_user(...)`).
        bot_id: PeerId,
        /// Bot username without leading `@`.
        bot_username: String,
        /// Pre-filled inline query string.
        query: String,
        /// Allowed destination chat types (`PeerTypes::empty()` allows any sendable chat).
        peer_types: tg_bots::markup::PeerTypes,
    },
    /// Switch directly to `target_peer` and prefill `@bot_username query` in its compose field.
    SwitchInlineToPeer {
        /// Destination chat peer id.
        target_peer: PeerId,
        /// Target bot peer id (`PeerId::from_user(...)`).
        bot_id: PeerId,
        /// Bot username without leading `@`.
        bot_username: String,
        /// Pre-filled inline query string.
        query: String,
    },
    /// User clicked an Invoice or Payment Receipt bubble (or checkout inline button).
    OpenInvoice {
        /// Peer owning the invoice message.
        peer_id: PeerId,
        /// Invoice message id.
        msg_id: MsgId,
        /// Invoice identifier (`tg://invoice?slug=...`, `msg:<peer>:<msg>`, or `receipt:<peer>:<msg>`).
        invoice_id: String,
    },
    /// Covered media for adults was clicked: ask before it is shown (`ShowSensitiveConfirm`).
    AskSensitive {
        /// Chat of the message.
        peer_id: PeerId,
        /// The message.
        msg_id: MsgId,
    },
    /// Something of the menu of a topic that is done by the window.
    TopicCommand {
        /// The group.
        peer_id: PeerId,
        /// The topic.
        topic_root_id: MsgId,
        /// What.
        command: sections_model::TopicCommand,
    },
    /// "Delete" in the menu of a topic: ask before it goes with its messages
    /// (`PeerMenuDeleteTopicWithConfirmation`).
    AskDeleteTopic {
        /// The group.
        peer_id: PeerId,
        /// The topic.
        topic_root_id: MsgId,
    },
    /// User clicked a Paid Media unlock bubble or locked preview.
    UnlockPaidMedia {
        /// Peer owning the paid media message.
        peer_id: PeerId,
        /// Paid media message id.
        msg_id: MsgId,
        /// Stars amount required to unlock.
        stars_amount: i64,
        /// Display title for the unlock box.
        title: String,
    },
    /// The balance has not enough Stars: show where they are bought.
    BuyStars,
    /// User clicked the compose Emoji / Stickers / GIFs toggle button.
    ToggleEmojiPanel(PeerId),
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
        /// Primary host channel peer ID, if known.
        channel_id: Option<PeerId>,
        /// Original launch message ID (for GiveawayResults).
        launch_msg_id: Option<MsgId>,
    },
    /// User clicked an interactive Live Video Stream card (`media_view_video_stream.cpp`).
    OpenVideoStream {
        /// Owning chat peer ID.
        peer_id: PeerId,
        /// Message ID.
        msg_id: MsgId,
        /// Group call ID.
        call_id: i64,
        /// Group call access hash.
        access_hash: u64,
        /// Whether backed by an RTMP/HLS stream.
        rtmp_stream: bool,
        /// Display title.
        title: String,
    },
    /// User opened `ModerateMessagesBox` from a group/channel message context menu.
    OpenModerateMessages {
        /// Owning group/supergroup/channel peer ID.
        peer_id: PeerId,
        /// Display title of the chat.
        peer_title: String,
        /// Selected message IDs to moderate.
        message_ids: Vec<i32>,
        /// Distinct non-outgoing authors of those messages.
        participants: Vec<tg_app_info::boxes::moderate_messages::ModerateParticipant>,
    },
    /// User opened `MusicAttachBox` from the compose attach menu (`boxes/music_attach_box.cpp`).
    OpenMusicAttach(PeerId),
    /// User pulled-to-next-channel (or clicked the footer) in a broadcast channel.
    OpenNextUnreadChannel(PeerId),
    /// User clicked a resolved channel post author (`channels.getMessageAuthor`) to view profile.
    OpenPeerProfile(PeerId),
    /// "Archive" / "Unarchive" of the menu of a joined channel.
    ToggleArchive(PeerId),
    /// "Remove from News" of the menu of a channel (`RemoveFromNews`).
    LeaveNews(PeerId),
    /// Informational toast message to display in the host shell.
    Toast(String),
    /// A chat menu row the window runs (`Filler::fillHistoryActions`): info, manage, boost,
    /// export, report, clear / delete / leave, mute options, discussion.
    PeerMenu {
        /// The chat.
        peer_id: PeerId,
        /// The chosen row.
        command: peer_menu::PeerMenuCommand,
    },
}

/// A reaction on its way from the menu to its button.
#[derive(Debug)]
struct ReactionFlight {
    msg_id: MsgId,
    key: String,
    from: Option<Pos2>,
    since: f64,
}

/// What `BotsBackend` says about the open chat.
#[derive(Debug)]
struct BotChatRead {
    snapshot: Option<BotChatSnapshot>,
    commands: Vec<tg_bots::commands::BotCommand>,
}

/// Complete stateful chat history view (`HistoryWidget`).
///
/// Retains `Default`, `Debug`, `request_scroll_to_bottom`, and `show(...)` compatibility with
/// `MainWidget`, while internally running the full `tg-history` + `tg-ui` + `tg-text` +
/// `tg-media` + `tg-lottie` pipeline and exposing [`Self::show_with_backend`] for direct
/// `HistoryBackend` injection.
pub struct HistoryWidget {
    inner: HistoryInnerWidget,
    compose: ComposeControls,
    embedded_store: MockHistoryStore,
    active_peer: PeerId,
    /// Version gate for the backend reads repeated on every frame (`read_gate`).
    read_gate: BackendReadGate,
    /// `backend.peer_info` of the open chat, kept while the gate allows.
    peer_info_read: Option<Gated<Option<Arc<HistoryPeerInfo>>>>,
    /// `backend.pinned_messages` of the open chat, kept while the gate allows.
    pinned_read: Option<Gated<Arc<[PinnedMessageSummary]>>>,
    /// What `BotsBackend` says about the open chat, kept while the gate allows.
    bot_chat_read: Option<Gated<Arc<BotChatRead>>>,
    pinned_bar_index: usize,
    search_open: bool,
    search_query: String,
    compose_search: compose_search::ComposeSearch,
    status_toast: tg_app_core::ui_toast::Notes,
    pending_user_errors: Vec<tg_app_core::user_error::UserFacingError>,
    on_emoji_panel_toggle: Option<EmojiPanelCallback>,
    emoji_panel_open: bool,
    /// See [`Self::set_other_unread`].
    other_unread: (u32, bool),
    last_compose_rect: Rect,
    // Extended sections & compose modals
    active_section: Option<HistorySectionKind>,
    /// The message list of a place other than the chat, while one is on screen (`place_list.rs`).
    open_place: Option<place_list::PlaceList>,
    /// The field of the chat while a place is open ([`place_field`]).
    chat_field: Option<Box<place_field::FieldState>>,
    /// This view is a separate window.
    separate_window: bool,
    /// See [`Self::take_player_click`].
    player_click: Option<tg_audio::FullMsgId>,
    /// The field was painted this frame.
    field_shown: bool,
    /// What the open box about the time is asked for.
    waiting_for_time: Option<field_events::Outgoing>,
    /// The question about a recording that would be thrown away ([`recording`]).
    discard_box: Option<recording::DiscardBox>,
    /// The question whether a changed edit can be cancelled.
    cancel_edit_box: bool,
    /// The place whose field opened the box with the music.
    music_for: Option<SendPlace>,
    last_sent_text: String,
    /// Unfinished polls and checklists of places that are not on screen.
    left_boxes: HashMap<
        SendPlace,
        (
            Option<CreatePollBoxState>,
            Option<todo::EditTodoListBoxState>,
        ),
    >,
    /// Texts sent from this separate window that are still on their way.
    sent_from_window: Vec<MsgId>,
    /// Edits answered since [`Self::take_heard_submits`].
    heard_submits: Vec<tg_app_core::history::backend::FinishedSubmit>,
    scheduled_section: ScheduledSectionWidget,
    pinned_section: PinnedSectionWidget,
    replies_section: RepliesSectionWidget,
    forum_topics: ForumTopicsWidget,
    forum_topic_history: ForumTopicHistoryWidget,
    saved_sublists: SavedSublistsWidget,
    admin_log: AdminLogSectionWidget,
    subsection_tabs: SubsectionTabsWidget,
    /// The menu of a topic, while it is open.
    topic_menu: Option<topic_menu::OpenTopicMenu>,
    self_forwards_tagger: SelfForwardsTaggerState,
    schedule_box: Option<ScheduleBoxState>,
    /// The options of what is above the field.
    draft_options: Option<Box<draft_options::DraftOptionsBox>>,
    poll_box: Option<CreatePollBoxState>,
    location_box: Option<LocationPickerBoxState>,
    contact_box: Option<ShareContactBoxState>,
    attach_box: Option<AttachFilesBoxState>,
    /// Dialog, drag and drop and clipboard, and what goes with the box they open.
    desk: attach_desk::FileDesk,
    files_frame: file_entry::EntryFrame,
    files_blocked: bool,
    field_focus: field_focus::FieldFocus,
    /// A menu outside of the chat is open.
    menu_elsewhere: bool,
    /// Edits and clipboard pictures of stashed files, by chat.
    stashed_work: HashMap<PeerId, compose_stash::StashedWork>,
    delete_box: Option<DeleteConfirmBoxState>,
    /// How its checkbox starts (`!rememberedDeleteMessageOnlyForYou`).
    delete_for_everyone: bool,
    /// The person said to remember another choice, for the settings.
    remembered_delete: Option<bool>,
    report_box: Option<ReportMessageBoxState>,
    block_from_replies_box: Option<BlockFromRepliesBoxState>,
    /// Stars under posts: clicks on their way, the box.
    paid_stars: paid_reactions::PaidStars,
    rich_editor: Option<tg_app_media::webview::rich_editor::RichEditorWindow>,
    /// Articles on their way to the server.
    submitted_articles: Vec<unsent::SubmittedArticle>,
    sent_or_not: unsent::SentOrNot,
    /// Forwards, polls and checklists on their way to the server.
    submitted_messages: Vec<submitted::SubmittedMessages>,
    /// The unfinished edit of the open chat, kept across chats and restarts.
    edits: edit_drafts::EditDrafts,
    /// Edits on their way to the server, from every field.
    saving_edits: edit_drafts::SavingEdits,
    /// The unsent Article as the draft of its chat.
    articles: article_drafts::ArticleDrafts,
    video_drafts_dir: Option<PathBuf>,
    rich_export_dir: Option<PathBuf>,
    rich_export_dialog: Option<Arc<dyn tg_app_media::webview::rich_editor::ExportFolderDialog>>,
    join_requests_box: Option<JoinRequestsBoxState>,
    reactions_picker: ReactionsPickerState,
    translate_bar: TranslateBarState,
    /// Settings > "Translate Entire Chats".
    translate_chats: bool,
    who_reacted_modal: Option<ReactionsListWidget>,
    seen_by_modal: Option<read_receipts::SeenByModalWidget>,
    unread_things: unread_things::HistoryUnreadThingsWidget,
    pull_next_channel: pull_to_next_channel::PullToNextChannelWidget,
    /// See [`Self::set_one_column`].
    one_column: bool,
    /// The topic the pull in a topic leads to, looked for when it began.
    pull_topic: Option<(
        (PeerId, MsgId),
        Option<tg_app_core::history::sections_model::ForumTopic>,
    )>,
    /// Icons of topics the pull leads to.
    pull_topic_icons: tg_emoji::EmojiTextureCache,
    next_unread_channel: Option<pull_to_next_channel::NextUnreadChannelHint>,
    poll_voters_modal: Option<PollVotersWidget>,
    /// Whether `HistoryWidget` paints its own top `AudioPlayerBar` (true standalone;
    /// false when `MainWidget` renders the single shared top `AudioPlayerBar`).
    render_internal_audio_bar: bool,
    /// Active Telegram Premium tier used for history limits (caption length, saved GIFs).
    is_premium: bool,
    /// Optional explicit override for business quick replies (used by tests; when `None`,
    /// live shortcuts are pulled from `AppBusinessHost`).
    business_quick_replies_override: Option<(bool, Vec<QuickReplyShortcut>)>,
    /// Current saved GIFs count for enforcing `PremiumLimitKind::SavedGifs`.
    saved_gifs_count: usize,
    /// Embedded `business::premium::PremiumLimitsView` modal opened when a history action
    /// exceeds caption length or saved GIFs limits.
    premium_limits_modal: Option<(PremiumLimitsView, BusinessOverviewSnapshot, BusinessWork)>,
    // Bot chat widgets & state (`crates/tg-app/src/bots/`)
    reply_keyboard: ReplyKeyboardWidget,
    inline_results: InlineResultsPanel,
    callback_cache: CallbackAnswerCache,
    pending_callbacks: Vec<PendingHistoryCallback>,
    /// Those of the chat while another place is on screen.
    chat_callbacks: Vec<PendingHistoryCallback>,
    /// Buttons of bots that wait for their answers, in whichever chat they are.
    bot_waits: Vec<bot_waits::BotWait>,
    /// What else the server was asked for from this view.
    chat_work: chat_work::ChatWork,
    /// Links to messages as the server gave them.
    message_links: std::collections::HashMap<(PeerId, MsgId), String>,
    /// Counts what was chosen in the translate bar: only the last choice is shown.
    chat_translations: u64,
    bot_commands_open: bool,
    bot_commands_opened_by_slash: bool,
    bot_commands_dismissed_for: Option<String>,
    bot_attach_open: bool,
    bot_modal: Option<BotModalBox>,
    last_inline_compose_text: String,
    pending_inline_prefill: Option<PendingInlinePrefill>,
    pending_forward_draft: Option<PendingForwardDraft>,
    /// Forward bars parked with the chat they were set in (`History::forwardDraft`): switching
    /// chats keeps each forward draft with its own chat instead of moving it to the next one.
    forward_drafts: HashMap<PeerId, crate::history::compose::ComposeMode>,
    /// When the forward bar kept over a restart is looked for next.
    forward_bar_check: f64,
    /// Captions the server has not answered yet, oldest first.
    submitted_captions: Vec<(PeerId, MsgId)>,
    draft_sync: draft_sync::DraftSync,
    /// `BotInfo::startToken` per bot chat, set by a `tg://resolve?domain=<bot>&start=<token>`
    /// link and sent with `messages.startBot` when the user presses START.
    bot_start_tokens: HashMap<PeerId, String>,
    /// Whether the last frame showed the bottom START bar instead of the composer.
    bot_start_shown: bool,
    pending_game_url_bot: Option<PeerId>,
    trusted_game_bots: HashSet<PeerId>,
    // Layer-233 history extras (`todo.rs`, `sponsored.rs`, `factcheck.rs`, `monoforum.rs`)
    todo_box: Option<todo::EditTodoListBoxState>,
    add_todo_tasks_box: Option<todo::AddTodoListTasksBoxState>,
    about_sponsored_box: Option<sponsored::AboutSponsoredBoxState>,
    report_sponsored_box: Option<sponsored::ReportSponsoredBoxState>,
    edit_factcheck_box: Option<factcheck::EditFactCheckBoxState>,
    /// Counts the clicks in boxes: an answer belongs to the box that waits for its click.
    box_clicks: u64,
    calendar_box: Option<CalendarBoxState>,
    edit_caption_box: Option<edit_caption::EditCaptionBoxState>,
    monoforum_section: monoforum::MonoforumSectionWidget,
    monoforum_active: Option<(PeerId, String, bool)>,
    /// The chat the direct messages were opened over.
    monoforum_over: Option<PeerId>,
    active_widget_host: Option<tg_app_media::webview::widget_host::LiveWidgetHost>,
    active_widget_title: String,
    active_widget_query_status: Option<String>,
    /// Counts the widgets that were opened.
    widget_number: u64,
    widget_helper_path: Option<std::path::PathBuf>,
    // Decorative UI effects (`tg-ui::effects::{thanos, fly}`) & Draw-to-Reply (`tg-editor`)
    thanos_effect: tg_ui::effects::ThanosEffect,
    /// Deleted messages waiting for the frame they dissolve from (TGB-3011).
    pending_dissolve: Option<delete_dissolve::PendingDissolve>,
    fly_effects: tg_ui::effects::FlyEffectsManager,
    /// What the chat says while its first page is not there, and when it is asked for again.
    first_page: place_list::FirstPage,
    ask_first_page_at: f64,
    /// A reaction whose button was not painted yet.
    reaction_flight: Option<ReactionFlight>,
    /// The text message flying from the field into the list (`MessageSendingTextFlight`).
    send_flight: Option<send_flight::SendFlight>,
    /// A search for a chat that is not shown yet ([`Self::search_on_open`]).
    search_when_open: Option<(PeerId, String)>,
    /// See [`Self::set_searches_in_column`].
    searches_in_column: bool,
    column_search: Option<entity_clicks::ColumnSearch>,
    effects_chat_enabled: bool,
    effects_reactions_enabled: bool,
    effects_emoji_enabled: bool,
    effects_animations_enabled: bool,
    last_list_rect: Rect,
    drawing: Option<draw_reply::Drawing>,
    /// Where the downloaded dictionaries of the spellchecker are.
    pub dictionaries_dir: std::path::PathBuf,
    // WP-28 modals: TranslateBox, Compose with AI, Sticker Creator, Self-Destruct, Add Poll Option, View-Once Viewer
    translate_box: Option<TranslateBoxState>,
    compose_ai_box: Option<ComposeAiBoxState>,
    about_cocoon_box: Option<AboutCocoonBoxState>,
    sticker_creator_box: Option<StickerCreatorBoxState>,
    self_destruct_box: Option<SelfDestructionBoxState>,
    add_poll_option_box: Option<AddPollOptionBoxState>,
    view_once: Option<view_once::ViewOnceLayer>,
    /// The layer was painted since [`Self::finish_view_once_out_of_sight`] was called.
    view_once_painted: bool,
    welcome_messages_section: welcome_messages::WelcomeMessagesSectionWidget,
    welcome_messages_active: bool,
    // WP-38: Compose stash hint/menu & interactive emoji coordinator
    stash_hint: compose_stash::StashHintManager,
    stash_menu_open: bool,
    /// "Stash message" pressed on keys of the user's own choice this frame.
    pub stash_requested: bool,
    last_compose_text_for_hint: String,
    emoji_coordinator: emoji_interactions::EmojiInteractionCoordinator,
    geo_provider: Option<std::sync::Arc<dyn tg_platform::geolocation::GeoLocationProvider>>,
    /// Device location fix for a bot `RequestLocation` button, in flight on a worker thread.
    bot_location_pending: Option<(
        PeerId,
        tg_app_core::core_types::platform_call::PlatformCall<compose_boxes::LocationFixResult>,
    )>,
    /// Highest message ID already observed per peer. Only messages above it (newly sent or
    /// newly arrived) trigger Lottie message-effect playback; history loaded on open or by
    /// scrolling up never replays effects.
    effect_watermark: HashMap<PeerId, MsgId>,
    /// Effects of messages of a chat whose animation is still on its way.
    effects_to_play: Vec<(PeerId, MsgId, u64)>,
    /// Peer currently showing inline Report Spam confirmation inside the contact status bar.
    contact_status_report_confirm_peer: Option<PeerId>,
}

/// Returns `(msg_id, effect_id)` for messages above `peer_id`'s watermark (newly sent or newly
/// arrived) and advances the watermark to the newest loaded message. The first call for a peer
/// only seeds the watermark, so history shown on open or loaded by scrolling up never replays
/// its message effects.
#[doc(hidden)]
pub fn take_new_effect_messages(
    watermarks: &mut HashMap<PeerId, MsgId>,
    peer_id: PeerId,
    messages: &[HistoryMessage],
) -> Vec<(MsgId, u64)> {
    let Some(newest) = messages.iter().map(|m| m.id).max() else {
        return Vec::new();
    };
    let Some(watermark) = watermarks.insert(peer_id, newest) else {
        return Vec::new();
    };
    if newest <= watermark {
        watermarks.insert(peer_id, watermark);
        return Vec::new();
    }
    messages
        .iter()
        .filter(|m| m.id > watermark)
        .filter_map(|m| m.extra.effect_id.map(|eff_id| (m.id, eff_id)))
        .collect()
}

impl fmt::Debug for HistoryWidget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryWidget")
            .field("active_peer", &self.active_peer)
            .field("pinned_bar_index", &self.pinned_bar_index)
            .field("search_open", &self.search_open)
            .field("emoji_panel_open", &self.emoji_panel_open)
            .finish()
    }
}

impl Default for HistoryWidget {
    fn default() -> Self {
        Self::new()
    }
}

const FORWARD_TIMED_MEDIA: &str = "Media with a self-destruct timer can't be forwarded.";

/// The line of the forward bar, as `set_pending_forward_draft` gets it.
fn forward_summary(backend: &dyn HistoryBackend, from_peer: PeerId, count: usize) -> String {
    let source = backend
        .peer_info(from_peer)
        .map_or_else(|| "Chat".to_owned(), |info| info.summary.title);
    if count == 1 {
        format!("1 message from {source}")
    } else {
        format!("{count} messages from {source}")
    }
}

impl HistoryWidget {
    /// Creates a new `HistoryWidget` with an embedded rich [`MockHistoryStore`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: HistoryInnerWidget::new(),
            compose: ComposeControls::new(),
            embedded_store: MockHistoryStore::new(),
            active_peer: PeerId::ZERO,
            read_gate: BackendReadGate::default(),
            peer_info_read: None,
            pinned_read: None,
            bot_chat_read: None,
            pinned_bar_index: 0,
            search_open: false,
            search_query: String::new(),
            compose_search: compose_search::ComposeSearch::default(),
            status_toast: tg_app_core::ui_toast::Notes::default(),
            pending_user_errors: Vec::new(),
            on_emoji_panel_toggle: None,
            emoji_panel_open: false,
            other_unread: (0, false),
            last_compose_rect: Rect::NOTHING,
            active_section: None,
            open_place: None,
            chat_field: None,
            separate_window: false,
            player_click: None,
            field_shown: false,
            waiting_for_time: None,
            discard_box: None,
            cancel_edit_box: false,
            music_for: None,
            last_sent_text: String::new(),
            left_boxes: HashMap::new(),
            sent_from_window: Vec::new(),
            heard_submits: Vec::new(),
            scheduled_section: ScheduledSectionWidget::default(),
            pinned_section: PinnedSectionWidget::default(),
            replies_section: RepliesSectionWidget,
            forum_topics: ForumTopicsWidget::new(),
            forum_topic_history: ForumTopicHistoryWidget::default(),
            saved_sublists: SavedSublistsWidget::default(),
            admin_log: AdminLogSectionWidget::default(),
            subsection_tabs: SubsectionTabsWidget::new(),
            topic_menu: None,
            self_forwards_tagger: SelfForwardsTaggerState::default(),
            schedule_box: None,
            draft_options: None,
            poll_box: None,
            location_box: None,
            contact_box: None,
            attach_box: None,
            desk: attach_desk::FileDesk::default(),
            files_frame: file_entry::EntryFrame::default(),
            files_blocked: false,
            field_focus: field_focus::FieldFocus::default(),
            menu_elsewhere: false,
            stashed_work: HashMap::new(),
            delete_box: None,
            delete_for_everyone: true,
            remembered_delete: None,
            report_box: None,
            block_from_replies_box: None,
            paid_stars: paid_reactions::PaidStars::default(),
            rich_editor: None,
            submitted_articles: Vec::new(),
            sent_or_not: unsent::SentOrNot::default(),
            submitted_messages: Vec::new(),
            edits: edit_drafts::EditDrafts::default(),
            saving_edits: edit_drafts::SavingEdits::default(),
            articles: article_drafts::ArticleDrafts::default(),
            video_drafts_dir: None,
            rich_export_dir: None,
            rich_export_dialog: None,
            join_requests_box: None,
            reactions_picker: ReactionsPickerState::new(),
            translate_bar: TranslateBarState::default(),
            translate_chats: true,
            who_reacted_modal: None,
            seen_by_modal: None,
            unread_things: unread_things::HistoryUnreadThingsWidget::new(),
            pull_next_channel: pull_to_next_channel::PullToNextChannelWidget::new(),
            one_column: false,
            pull_topic: None,
            pull_topic_icons: tg_emoji::EmojiTextureCache::new(),
            next_unread_channel: None,
            poll_voters_modal: None,
            render_internal_audio_bar: true,
            is_premium: false,
            business_quick_replies_override: None,
            saved_gifs_count: 0,
            premium_limits_modal: None,
            reply_keyboard: ReplyKeyboardWidget::new(),
            inline_results: InlineResultsPanel::default(),
            callback_cache: CallbackAnswerCache::new(),
            pending_callbacks: Vec::new(),
            chat_callbacks: Vec::new(),
            bot_waits: Vec::new(),
            chat_work: chat_work::ChatWork::default(),
            message_links: std::collections::HashMap::new(),
            chat_translations: 0,
            bot_commands_open: false,
            bot_commands_opened_by_slash: false,
            bot_commands_dismissed_for: None,
            bot_attach_open: false,
            bot_modal: None,
            last_inline_compose_text: String::new(),
            pending_inline_prefill: None,
            pending_forward_draft: None,
            forward_drafts: HashMap::new(),
            forward_bar_check: 0.0,
            submitted_captions: Vec::new(),
            draft_sync: draft_sync::DraftSync::default(),
            bot_start_tokens: HashMap::new(),
            bot_start_shown: false,
            pending_game_url_bot: None,
            trusted_game_bots: HashSet::new(),
            todo_box: None,
            add_todo_tasks_box: None,
            about_sponsored_box: None,
            report_sponsored_box: None,
            edit_factcheck_box: None,
            box_clicks: 0,
            calendar_box: None,
            edit_caption_box: None,
            monoforum_section: monoforum::MonoforumSectionWidget::default(),
            monoforum_active: None,
            monoforum_over: None,
            active_widget_host: None,
            active_widget_title: String::new(),
            active_widget_query_status: None,
            widget_number: 0,
            widget_helper_path: None,
            thanos_effect: tg_ui::effects::ThanosEffect::new(),
            pending_dissolve: None,
            fly_effects: tg_ui::effects::FlyEffectsManager::new(),
            first_page: place_list::FirstPage::default(),
            ask_first_page_at: 0.0,
            reaction_flight: None,
            send_flight: None,
            search_when_open: None,
            searches_in_column: false,
            column_search: None,
            effects_chat_enabled: true,
            effects_reactions_enabled: true,
            effects_emoji_enabled: true,
            effects_animations_enabled: true,
            last_list_rect: Rect::NOTHING,
            drawing: None,
            dictionaries_dir: std::path::PathBuf::new(),
            translate_box: None,
            compose_ai_box: None,
            about_cocoon_box: None,
            sticker_creator_box: None,
            self_destruct_box: None,
            add_poll_option_box: None,
            view_once: None,
            view_once_painted: false,
            welcome_messages_section: welcome_messages::WelcomeMessagesSectionWidget::default(),
            welcome_messages_active: false,
            stash_hint: compose_stash::StashHintManager::new(),
            stash_menu_open: false,
            stash_requested: false,
            last_compose_text_for_hint: String::new(),
            emoji_coordinator: emoji_interactions::EmojiInteractionCoordinator::new(),
            geo_provider: None,
            bot_location_pending: None,
            effect_watermark: HashMap::new(),
            effects_to_play: Vec::new(),
            contact_status_report_confirm_peer: None,
        }
    }

    /// Configures the resolved path to `rustgram-widget-helper.exe` passed to launched
    /// [`tg_app_media::webview::widget_host::LiveWidgetHost`] instances.
    pub fn set_widget_helper_path(&mut self, path: std::path::PathBuf) {
        if let Some(ref mut active) = self.active_widget_host {
            active.set_helper_executable(path.clone());
        }
        self.widget_helper_path = Some(path);
    }

    /// Returns the configured path to `rustgram-widget-helper.exe`, if any.
    #[must_use]
    pub fn widget_helper_path(&self) -> Option<&std::path::Path> {
        self.widget_helper_path.as_deref()
    }

    /// Opens the Replies-chat block confirmation modal for `(msg_id, sender_name)`.
    pub fn open_block_from_replies_modal(&mut self, msg_id: MsgId, sender_name: impl Into<String>) {
        self.block_from_replies_box = Some(BlockFromRepliesBoxState::new(msg_id, sender_name));
    }

    /// Returns `true` while the Replies-chat block confirmation modal is visible.
    #[must_use]
    pub const fn is_block_from_replies_open(&self) -> bool {
        self.block_from_replies_box.is_some()
    }

    /// Returns read-only access to the inline Saved Messages self-forwards tagger.
    #[must_use]
    pub const fn self_forwards_tagger(&self) -> &SelfForwardsTaggerState {
        &self.self_forwards_tagger
    }

    /// Returns mutable access to the inline Saved Messages self-forwards tagger.
    pub fn self_forwards_tagger_mut(&mut self) -> &mut SelfForwardsTaggerState {
        &mut self.self_forwards_tagger
    }

    /// Exchanges the current composer content with the per-chat compose stash (`Ctrl+S` /
    /// corner stash button), persisting via `backend.set_compose_stash` and syncing the cloud draft.
    ///
    /// Returns `true` if a stash or swap occurred.
    pub fn exchange_compose_stash(
        &mut self,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        if matches!(
            self.compose.mode,
            crate::history::compose::ComposeMode::Edit { .. }
        ) {
            // The field holds the edited message, not a draft.
            return false;
        }
        let key = compose_stash::ComposeStashKey::main(peer_id);
        let existing = backend.compose_stash(key);
        let current = self.take_current_compose_for_stash();
        if existing.is_none() && current.is_none() {
            return false;
        }
        self.stash_hint.mark_used();
        self.stash_menu_open = false;
        backend.set_compose_stash(key, current);
        if let Some(restored) = existing {
            self.apply_compose_stash(peer_id, restored);
            self.show_toast("Restored stashed draft", now_secs);
        } else {
            self.compose.text.clear();
            self.compose.rich_edit.clear();
            self.compose.cancel_mode();
            self.show_toast("Draft stashed (Ctrl+S to restore)", now_secs);
        }
        self.last_compose_text_for_hint = self.compose.text.clone();
        self.stash_hint
            .track_change(&self.compose.text, false, true, (now_secs * 1000.0) as u64);
        backend.save_rich_draft(ThreadKey::Main(peer_id), self.compose.current_rich_draft());
        self.draft_sync.saved(self.compose.current_rich_draft());
        true
    }

    /// Sends everything the stash holds: the files with the text as their caption, or the text,
    /// and then the forwarded messages (`StashManager::send`). Returns what could not be sent, to
    /// stay stashed.
    fn send_compose_stash(
        &mut self,
        peer_id: PeerId,
        peer_info: &crate::history::backend::HistoryPeerInfo,
        mut stash: compose_stash::ComposeStash,
        silent: bool,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<compose_stash::ComposeStash> {
        let kind = peer_info.summary.kind;
        let had_files = stash.has_files();
        let mut sent = false;
        let failure = loop {
            let media = stash.files.first().map(compose_stash::stashed_file_media);
            if media.is_none() && !stash.has_text() {
                break None;
            }
            let request = SendMessageExtended {
                text: stash.draft.text.clone(),
                reply_to: stash.draft.reply_to,
                reply_quote: stash.draft.reply_quote.clone(),
                no_webpage: stash.draft.no_webpage,
                silent,
                send_as: self.compose.send_as.selected,
                ttl_seconds: stash.files_ttl_seconds.filter(|_| media.is_some()),
                media,
                ..SendMessageExtended::default()
            };
            match backend.send_message_extended(peer_id, request) {
                Ok(message) => {
                    self.inner.append_message(message, kind);
                    sent = true;
                    // The text went with this message, the reply is for every file.
                    stash.draft.text = tg_text::TextWithEntities::default();
                    if had_files {
                        stash.files.remove(0);
                    }
                }
                Err(err) => break Some(err),
            }
        };
        if let Some(err) = failure {
            self.show_send_failure_to(&err, peer_id, &*backend, now_secs);
            return Some(stash);
        }
        let mut forwarded = Vec::new();
        if let Some(fwd) = stash.forward.as_ref().filter(|f| !f.msg_ids.is_empty()) {
            let to = tg_app_core::history::pending_sends::SendAction {
                silent,
                send_as: self.compose.send_as.selected,
                ..tg_app_core::history::pending_sends::SendAction::to(SendPlace::chat(peer_id))
            };
            match backend.forward_messages_to(fwd.from_peer, &fwd.msg_ids, fwd.options, &to) {
                Ok(messages) => {
                    let bar = crate::history::compose::ComposeMode::Forward {
                        from_peer: fwd.from_peer,
                        msg_ids: fwd.msg_ids.clone(),
                        summary: fwd.summary.clone(),
                        options: fwd.options,
                    };
                    let content = submitted::SubmittedContent::Forward(bar);
                    let sending =
                        self.remember_submitted(SendPlace::chat(peer_id), &messages, content);
                    for message in messages {
                        if !sending {
                            forwarded.push(message.id);
                        }
                        self.inner.append_message(message, kind);
                    }
                }
                Err(err) => {
                    self.show_send_failure_to(&err, peer_id, &*backend, now_secs);
                    if sent {
                        stash.draft = RichThreadDraft::default();
                    }
                    return Some(stash);
                }
            }
        } else if !sent {
            // Only a reply is stashed: there is nothing to send yet.
            return Some(stash);
        }
        if !forwarded.is_empty() && peer_info.summary.is_saved_messages {
            self.self_forwards_tagger
                .show_for_forwarded(peer_id, forwarded, now_secs);
            return None;
        }
        self.show_toast(
            match (had_files, sent, silent) {
                (true, _, true) => "Sent stashed files silently",
                (true, _, false) => "Sent stashed files",
                (false, true, true) => "Sent stashed message silently",
                (false, true, false) => "Sent stashed message",
                (false, false, _) => "Forwarded stashed messages",
            },
            now_secs,
        );
        None
    }

    fn take_current_compose_for_stash(&self) -> Option<compose_stash::ComposeStash> {
        let draft = self.compose.current_rich_draft().unwrap_or_default();
        let (reply_author, reply_preview, forward) = match &self.compose.mode {
            crate::history::compose::ComposeMode::Reply {
                author, preview, ..
            } => (Some(author.clone()), Some(preview.clone()), None),
            crate::history::compose::ComposeMode::Forward {
                from_peer,
                msg_ids,
                summary,
                options,
            } => (
                None,
                None,
                Some(compose_stash::StashedForward {
                    from_peer: *from_peer,
                    msg_ids: msg_ids.clone(),
                    options: *options,
                    summary: summary.clone(),
                }),
            ),
            _ => (None, None, None),
        };
        let stash = compose_stash::ComposeStash {
            draft,
            reply_author,
            reply_preview,
            forward,
            files: Vec::new(),
            files_ttl_seconds: None,
        };
        stash.has_content().then_some(stash)
    }

    fn apply_compose_stash(&mut self, peer_id: PeerId, stash: compose_stash::ComposeStash) {
        let has_files = stash.has_files();
        let stashed_files = stash.files;
        let caption_text = stash.draft.text.text.clone();
        if !has_files {
            self.compose.apply_rich_draft(
                if !stash.draft.text.text.is_empty() || stash.draft.reply_to.is_some() {
                    Some(stash.draft.clone())
                } else {
                    None
                },
            );
        } else {
            self.compose.apply_rich_draft(None);
            let mut attach = AttachFilesBoxState::from_stashed_files(
                &stashed_files,
                &caption_text,
                false,
                self.is_premium,
            );
            attach.ttl_preset = MediaTtlPreset::from_ttl_seconds(stash.files_ttl_seconds);
            attach.video_drafts_dir = self.video_drafts_dir.clone();
            if let Some(work) = self.stashed_work.remove(&peer_id) {
                work.give_back(&mut attach);
            }
            self.attach_box = Some(attach);
            self.desk.restored(FilePlace::chat(peer_id));
        }
        if let Some(reply_id) = stash.draft.reply_to {
            let author = stash
                .reply_author
                .unwrap_or_else(tg_lang::tr::lng_group_call_message);
            let preview = stash.reply_preview.unwrap_or_default();
            if let Some(quote) = stash.draft.reply_quote {
                self.compose
                    .start_reply_with_quote(reply_id, author, preview, quote);
            } else {
                self.compose.start_reply(reply_id, author, preview);
            }
        }
        if let Some(fwd) = stash.forward
            && !fwd.msg_ids.is_empty()
        {
            self.compose.mode = crate::history::compose::ComposeMode::Forward {
                from_peer: fwd.from_peer,
                msg_ids: fwd.msg_ids,
                summary: fwd.summary,
                options: fwd.options,
            };
        }
        self.compose.focus_requested = true;
    }

    /// Injects a [`tg_platform::geolocation::GeoLocationProvider`] (e.g. `FakeGeoLocationProvider`
    /// in tests) for `LocationPickerBoxState` and bot `RequestLocation` modals.
    pub fn set_geo_provider(
        &mut self,
        provider: std::sync::Arc<dyn tg_platform::geolocation::GeoLocationProvider>,
    ) {
        self.geo_provider = Some(provider);
    }

    /// Starts the device location fix for a bot `RequestLocation` button on a worker thread;
    /// [`Self::poll_bot_location_share`] sends the location to `peer_id` once it resolves.
    ///
    /// Returns `true` when a lookup was started.
    pub fn start_bot_location_share(
        &mut self,
        peer_id: PeerId,
        repaint: Option<egui::Context>,
        now_secs: f64,
    ) -> bool {
        use tg_platform::geolocation::GeolocationStatus;
        if self.bot_location_pending.is_some() {
            return false;
        }
        let provider = self.active_geo_provider();
        if matches!(
            provider.status(),
            GeolocationStatus::Disabled | GeolocationStatus::NotAvailable
        ) {
            self.show_toast(
                "Windows Location Services are disabled or unavailable.",
                now_secs,
            );
            return false;
        }
        let call = tg_app_core::core_types::platform_call::PlatformCall::spawn(
            "geolocation-bot",
            repaint,
            move || {
                let mut modal = crate::bots::boxes::BotModalBox::request_location(
                    tg_lang::tr::lng_sr_chat_bot(),
                );
                modal.resolve_location_with(provider.as_ref())
            },
        );
        self.bot_location_pending = Some((peer_id, call));
        self.show_toast("Getting your location\u{2026}", now_secs);
        true
    }

    /// Sends the bot location once the fix started by [`Self::start_bot_location_share`]
    /// arrives; `None` while it is still running or when nothing is pending.
    pub fn poll_bot_location_share(
        &mut self,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<bool> {
        use tg_app_core::core_types::platform_call::PlatformCallState;
        let outcome = match self.bot_location_pending.as_ref()?.1.poll() {
            PlatformCallState::Pending => return None,
            PlatformCallState::Done(outcome) => outcome,
            PlatformCallState::Lost => Err("the location service stopped responding".to_owned()),
        };
        let (peer_id, _) = self.bot_location_pending.take()?;
        Some(self.finish_bot_location_share(peer_id, outcome, backend, now_secs))
    }

    /// Blocks up to `timeout` for the bot location fix, then sends it (tests only).
    #[doc(hidden)]
    pub fn wait_bot_location_share(
        &mut self,
        timeout: std::time::Duration,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<bool> {
        use tg_app_core::core_types::platform_call::PlatformCallState;
        let outcome = match self.bot_location_pending.as_ref()?.1.wait(timeout) {
            PlatformCallState::Pending => return None,
            PlatformCallState::Done(outcome) => outcome,
            PlatformCallState::Lost => Err("the location service stopped responding".to_owned()),
        };
        let (peer_id, _) = self.bot_location_pending.take()?;
        Some(self.finish_bot_location_share(peer_id, outcome, backend, now_secs))
    }

    fn finish_bot_location_share(
        &mut self,
        peer_id: PeerId,
        outcome: compose_boxes::LocationFixResult,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        match outcome {
            Ok(Some(loc)) if loc.point.is_valid() => self.send_bot_location(
                peer_id,
                loc.point.latitude,
                loc.point.longitude,
                backend,
                now_secs,
            ),
            Ok(_) => {
                self.show_toast("Could not determine your current location.", now_secs);
                false
            }
            Err(err) => {
                if let Some(text) = tg_app_core::user_error::location_unavailable(&err).into_text()
                {
                    self.show_toast(text, now_secs);
                }
                false
            }
        }
    }

    /// Sends `(lat, lon)` as a location message to the bot chat `peer_id`.
    fn send_bot_location(
        &mut self,
        peer_id: PeerId,
        lat: f64,
        lon: f64,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        let req = SendMessageExtended {
            media: Some(HistoryMedia::Location(
                crate::history::sections_model::LocationAttachment {
                    lat,
                    lon,
                    venue_title: None,
                    venue_address: None,
                    live_period_secs: None,
                },
            )),
            silent: self.compose.silent_mode,
            ..SendMessageExtended::default()
        };
        match backend.send_message_extended(peer_id, req) {
            Ok(_) => {
                if peer_id == self.active_peer {
                    self.reload_active_peer(backend);
                }
                self.show_toast("Location shared with bot", now_secs);
                true
            }
            Err(err) => {
                self.show_send_failure(&err, PeerKind::User, &*backend, now_secs);
                false
            }
        }
    }

    fn active_geo_provider(
        &self,
    ) -> std::sync::Arc<dyn tg_platform::geolocation::GeoLocationProvider> {
        self.geo_provider
            .clone()
            .unwrap_or_else(tg_app_core::core_types::geo::default_geolocation_provider)
    }

    /// Returns a reference to the currently open [`LocationPickerBoxState`], if any.
    #[must_use]
    pub const fn location_box(&self) -> Option<&LocationPickerBoxState> {
        self.location_box.as_ref()
    }

    /// Returns a mutable reference to the currently open [`LocationPickerBoxState`], if any.
    pub fn location_box_mut(&mut self) -> Option<&mut LocationPickerBoxState> {
        self.location_box.as_mut()
    }

    /// Opens the Attach / Send Files modal (`SendFilesBox` / [`AttachFilesBoxState`]).
    pub fn open_attach_box(&mut self, slowmode: bool) {
        let mut attach = AttachFilesBoxState::new(slowmode, self.is_premium);
        attach.video_drafts_dir = self.video_drafts_dir.clone();
        self.attach_box = Some(attach);
    }

    /// Configures the profile directory backing [`video_editor::VideoEditorModalState::draft_path`].
    pub fn set_video_drafts_dir(&mut self, dir: Option<PathBuf>) {
        self.video_drafts_dir = dir.clone();
        if let Some(ref mut attach) = self.attach_box {
            attach.video_drafts_dir = dir;
        }
    }

    /// Returns the configured video editor drafts directory, if any.
    #[must_use]
    pub fn video_drafts_dir(&self) -> Option<&Path> {
        self.video_drafts_dir.as_deref()
    }

    /// Configures the default / initial HTML export directory for [`tg_app_media::webview::rich_editor::RichEditorWindow`].
    pub fn set_rich_export_dir(&mut self, dir: Option<PathBuf>) {
        self.rich_export_dir = dir.clone();
        if let Some(ref mut editor) = self.rich_editor {
            editor.set_export_dir(dir);
        }
    }

    /// Returns the configured default / initial rich-document HTML export directory, if any.
    #[must_use]
    pub fn rich_export_dir(&self) -> Option<&Path> {
        self.rich_export_dir.as_deref()
    }

    /// Configures the injectable folder dialog used by [`tg_app_media::webview::rich_editor::RichEditorWindow`]
    /// when the user clicks `"Save as HTML"`.
    pub fn set_rich_export_dialog(
        &mut self,
        dialog: Option<Arc<dyn tg_app_media::webview::rich_editor::ExportFolderDialog>>,
    ) {
        self.rich_export_dialog = dialog.clone();
        if let Some(ref mut editor) = self.rich_editor {
            editor.set_export_dialog(dialog);
        }
    }

    /// Opens the rich document editor in compose mode for `peer_id` with the configured
    /// profile export directory and folder chooser dialog applied.
    pub fn open_rich_editor_compose(&mut self, peer_id: PeerId) {
        let mut editor = tg_app_media::webview::rich_editor::RichEditorWindow::new_compose(peer_id);
        editor.set_export_dir(self.rich_export_dir.clone());
        editor.set_export_dialog(self.rich_export_dialog.clone());
        self.rich_editor = Some(editor);
    }

    /// Sends or saves the submitted Article and closes the editor; a refused Article comes back
    /// in it (`ApiWrap::sendRichMessage`, `recoverRichFailure`).
    fn finish_rich_editor(
        &mut self,
        action: tg_app_media::webview::rich_editor::RichEditorAction,
        open_peer: PeerId,
        backend: &mut dyn HistoryBackend,
        kind: PeerKind,
        now_secs: f64,
    ) {
        let tg_app_media::webview::rich_editor::RichEditorAction::Submit {
            peer_id: target_peer,
            edit_msg_id,
            input,
            page,
        } = action
        else {
            self.close_article(backend);
            return;
        };
        // The editor stays open while the user looks at other chats.
        let in_open_chat =
            target_peer == open_peer && (edit_msg_id.is_some() || self.open_place.is_none());
        let reply_to = if in_open_chat && edit_msg_id.is_none() {
            self.compose.reply_target().0
        } else {
            None
        };
        let result = if let Some(msg_id) = edit_msg_id {
            backend.edit_rich_message(target_peer, msg_id, input, page)
        } else if self.is_beside_draft() {
            let silent = self.compose.silent_mode;
            backend.send_rich_message_beside_draft(target_peer, input, page, reply_to, silent)
        } else {
            backend.send_rich_message(target_peer, input, page, reply_to, self.compose.silent_mode)
        };
        match result {
            Ok(message) => {
                if let Some(editor) = self.rich_editor.take()
                    && (edit_msg_id.is_some() || message.id.is_local())
                {
                    self.submitted_articles.push(unsent::SubmittedArticle {
                        peer_id: target_peer,
                        msg_id: message.id,
                        is_edit: edit_msg_id.is_some(),
                        reply_to,
                        editor,
                        refused: None,
                    });
                }
                if reply_to.is_some() {
                    self.compose.cancel_mode();
                }
                if edit_msg_id.is_some() {
                    if in_open_chat {
                        self.list_mut().update_message_in_place(message);
                    }
                    self.show_toast("Rich message updated", now_secs);
                } else {
                    let sent = !message.id.is_local();
                    if in_open_chat {
                        self.inner.append_message(message, kind);
                    }
                    if sent {
                        self.show_toast("Rich message sent", now_secs);
                    }
                }
            }
            Err(err) => self.show_article_failure(
                &err,
                target_peer,
                edit_msg_id.is_some(),
                &*backend,
                now_secs,
            ),
        }
    }

    /// Returns immutable access to the open [`tg_app_media::webview::rich_editor::RichEditorWindow`], if any.
    #[must_use]
    pub fn rich_editor(&self) -> Option<&tg_app_media::webview::rich_editor::RichEditorWindow> {
        self.rich_editor.as_ref()
    }

    /// Returns mutable access to the open [`tg_app_media::webview::rich_editor::RichEditorWindow`], if any.
    pub fn rich_editor_mut(
        &mut self,
    ) -> Option<&mut tg_app_media::webview::rich_editor::RichEditorWindow> {
        self.rich_editor.as_mut()
    }

    /// Returns `true` when the Send Files modal ([`AttachFilesBoxState`]) is currently open.
    #[must_use]
    pub const fn is_attach_box_open(&self) -> bool {
        self.attach_box.is_some()
    }

    /// Returns an immutable reference to the active Send Files modal ([`AttachFilesBoxState`]), if open.
    #[must_use]
    pub fn attach_box(&self) -> Option<&AttachFilesBoxState> {
        self.attach_box.as_ref()
    }

    /// Returns a mutable reference to the active Send Files modal ([`AttachFilesBoxState`]), if open.
    pub fn attach_box_mut(&mut self) -> Option<&mut AttachFilesBoxState> {
        self.attach_box.as_mut()
    }

    /// Closes the active Send Files modal ([`AttachFilesBoxState`]), if open.
    pub fn close_attach_box(&mut self) {
        self.attach_box = None;
    }

    /// The box that picks a place to send (`ChooseAndSendLocation`).
    fn open_location_box(&mut self, backend: &dyn HistoryBackend) {
        let country_iso2 = backend.default_location_country_iso2();
        self.location_box = Some(
            LocationPickerBoxState::new(backend.nearby_venues())
                .with_geo_provider(self.active_geo_provider())
                .with_initial_country(country_iso2.as_deref()),
        );
    }

    /// Opens the Create Checklist modal (`EditTodoListBox`).
    pub fn open_create_todo_box(&mut self) {
        self.todo_box = Some(todo::EditTodoListBoxState::new_create());
    }

    /// Opens `EditTodoListBox` in Edit mode for an existing checklist message.
    pub fn open_edit_todo_box(&mut self, msg_id: MsgId, existing: &todo::TodoListAttachment) {
        self.todo_box = Some(todo::EditTodoListBoxState::new_edit(msg_id, existing));
    }

    /// Opens `AddTodoListTasksBox` to append tasks to an existing checklist message.
    pub fn open_add_todo_tasks_box(&mut self, msg_id: MsgId, existing: &todo::TodoListAttachment) {
        self.add_todo_tasks_box = Some(todo::AddTodoListTasksBoxState::for_checklist(
            msg_id, existing,
        ));
    }

    /// Opens `AboutSponsoredBox` explaining Telegram Sponsored Messages.
    pub fn open_about_sponsored_box(&mut self) {
        self.about_sponsored_box = Some(sponsored::AboutSponsoredBoxState::new(self.is_premium));
    }

    /// Opens the Jump-to-Date Calendar modal (`CalendarBox`) for `peer_id`.
    pub fn open_calendar_box(
        &mut self,
        peer_id: PeerId,
        peer_title: impl Into<String>,
        now_unix: i32,
    ) {
        self.calendar_box = Some(CalendarBoxState::new(peer_id, peer_title, now_unix));
    }

    /// The chat whose calendar is open.
    #[must_use]
    pub fn calendar_chat(&self) -> Option<PeerId> {
        self.calendar_box.as_ref().map(|calendar| calendar.peer_id)
    }

    /// Opens the Edit-Caption modal (`EditCaptionBox`) for a media message.
    pub fn open_edit_caption_box(&mut self, peer_id: PeerId, msg: &HistoryMessage) {
        self.edit_caption_box = Some(edit_caption::EditCaptionBoxState::from_message(
            peer_id,
            msg,
            self.is_premium,
        ));
    }

    /// Opens `EditFactCheckBox` for `msg_id` of `peer_id`.
    pub fn open_edit_factcheck_box(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        current: Option<&factcheck::FactCheckData>,
    ) {
        self.edit_factcheck_box = Some(factcheck::EditFactCheckBoxState::new(
            peer_id,
            msg_id,
            current,
            factcheck::FACTCHECK_DEFAULT_LENGTH_LIMIT,
        ));
    }

    /// Opens the Channel Direct Messages (monoforum) section for `monoforum_peer_id`.
    pub fn open_monoforum_section(
        &mut self,
        monoforum_peer_id: PeerId,
        channel_title: impl Into<String>,
        is_admin: bool,
    ) {
        self.monoforum_section.active_sublist = None;
        self.monoforum_active = Some((monoforum_peer_id, channel_title.into(), is_admin));
        self.monoforum_over = None;
    }

    /// Opens the direct messages of one person to a channel of this account.
    pub fn open_direct_messages_of(
        &mut self,
        monoforum_peer_id: PeerId,
        channel_title: impl Into<String>,
        person: PeerId,
    ) {
        self.open_monoforum_section(monoforum_peer_id, channel_title, true);
        self.monoforum_section.active_sublist = Some(person);
    }

    /// The direct messages that are open at their end: the chat and the person.
    #[must_use]
    pub fn direct_read_now(&self) -> Option<(PeerId, PeerId)> {
        let (chat, ..) = self.monoforum_active.as_ref()?;
        let person = self.monoforum_section.active_sublist?;
        let list = &self.open_place.as_ref()?.list;
        list.reads_new_messages().then_some((*chat, person))
    }

    /// Closes the Channel Direct Messages (monoforum) section if open.
    pub fn close_monoforum_section(&mut self) {
        self.monoforum_active = None;
    }

    /// Opens the Group Welcome Messages section (`history_view_welcome_messages_section`).
    pub fn open_welcome_messages_section(&mut self, peer_id: PeerId, title: impl Into<String>) {
        self.welcome_messages_section.open_for(peer_id, title);
        self.welcome_messages_active = true;
    }

    /// Closes the Group Welcome Messages section if open.
    pub fn close_welcome_messages_section(&mut self) {
        self.welcome_messages_active = false;
    }

    /// Returns `true` when the Group Welcome Messages section is currently open.
    #[must_use]
    pub const fn is_welcome_messages_open(&self) -> bool {
        self.welcome_messages_active
    }

    /// Returns a mutable reference to the embedded [`welcome_messages::WelcomeMessagesSectionWidget`].
    pub fn welcome_messages_section_mut(
        &mut self,
    ) -> &mut welcome_messages::WelcomeMessagesSectionWidget {
        &mut self.welcome_messages_section
    }
    /// Returns `true` when the Channel Direct Messages (monoforum) section is currently open.
    #[must_use]
    pub const fn is_monoforum_open(&self) -> bool {
        self.monoforum_active.is_some()
    }

    /// Returns `true` when the checklist (`EditTodoListBox`) modal is currently open.
    #[must_use]
    pub const fn is_todo_box_open(&self) -> bool {
        self.todo_box.is_some()
    }

    /// Queues a `switch_inline` compose prefill (`@bot_username query`) to apply as soon as
    /// `target_peer` becomes active (survives peer-switch draft restoration).
    pub fn set_pending_inline_query(
        &mut self,
        target_peer: PeerId,
        bot_id: PeerId,
        bot_username: impl Into<String>,
        query: impl Into<String>,
    ) {
        self.pending_inline_prefill = Some(PendingInlinePrefill {
            target_peer,
            bot_id,
            bot_username: bot_username.into(),
            query: query.into(),
        });
    }

    /// Queues a forward draft for `target_peer`: once that chat is open, its compose bar shows
    /// the forward preview for `msg_ids` from `from_peer` (`MainWidget::setForwardDraft`).
    pub fn set_pending_forward_draft(
        &mut self,
        target_peer: PeerId,
        from_peer: PeerId,
        (msg_ids, options): (Vec<MsgId>, ForwardOptions),
        summary: impl Into<String>,
    ) {
        self.pending_forward_draft = Some(PendingForwardDraft {
            target_peer,
            from_peer,
            msg_ids,
            options,
            summary: summary.into(),
        });
    }

    /// Stores the `start` token of a `tg://resolve?domain=<bot>&start=<token>` link for
    /// `bot_peer`: the chat then shows the bottom START bar until the user presses it
    /// (`HistoryWidget::isBotStart`, `botInfo->startToken`).
    pub fn set_bot_start_token(&mut self, bot_peer: PeerId, token: impl Into<String>) {
        self.bot_start_tokens.insert(bot_peer, token.into());
    }

    /// Returns the pending `start` token for `bot_peer`, if any.
    #[must_use]
    pub fn bot_start_token(&self, bot_peer: PeerId) -> Option<&str> {
        self.bot_start_tokens.get(&bot_peer).map(String::as_str)
    }

    /// Returns `true` when the last frame showed the bottom START bar instead of the composer.
    #[must_use]
    pub const fn is_bot_start_shown(&self) -> bool {
        self.bot_start_shown
    }

    /// Returns a reference to the bot reply keyboard panel state.
    #[must_use]
    pub const fn reply_keyboard(&self) -> &ReplyKeyboardWidget {
        &self.reply_keyboard
    }

    /// Returns mutable access to the bot reply keyboard panel state.
    pub fn reply_keyboard_mut(&mut self) -> &mut ReplyKeyboardWidget {
        &mut self.reply_keyboard
    }

    /// Returns a reference to the `@botname query` inline results panel state.
    #[must_use]
    pub const fn inline_results(&self) -> &InlineResultsPanel {
        &self.inline_results
    }

    /// Returns mutable access to the `@botname query` inline results panel state.
    pub fn inline_results_mut(&mut self) -> &mut InlineResultsPanel {
        &mut self.inline_results
    }

    /// Returns `true` when the bot slash-commands popup is open above the compose bar.
    #[must_use]
    pub const fn is_bot_commands_popup_open(&self) -> bool {
        self.bot_commands_open
    }

    /// Returns `true` when the attach-menu bots popup is open above the compose bar.
    #[must_use]
    pub const fn is_bot_attach_popup_open(&self) -> bool {
        self.bot_attach_open
    }

    /// Returns the active bot modal box (CallbackAlert, UrlConfirm, UrlAuth, Request*, etc.), if any.
    #[must_use]
    pub const fn active_bot_modal(&self) -> Option<&BotModalBox> {
        self.bot_modal.as_ref()
    }

    /// The note over the chat that came last, on screen or still to come.
    #[must_use]
    pub fn active_toast(&self) -> Option<&str> {
        self.status_toast.last()
    }

    /// Returns the currently displayed peer id (`PeerId::ZERO` when none).
    #[must_use]
    pub const fn active_peer(&self) -> PeerId {
        self.active_peer
    }

    /// Returns the screen rectangle of the compose bar painted in the most recent frame.
    #[must_use]
    pub const fn last_compose_rect(&self) -> Rect {
        self.last_compose_rect
    }

    /// Opens the inline chat message search bar (`Ctrl+F`).
    pub fn open_chat_search(&mut self) {
        if !self.search_open {
            self.compose_search.open("");
        }
        self.search_open = true;
    }

    /// Returns the in-chat search state (`HistoryView::ComposeSearch`).
    #[must_use]
    pub const fn chat_search(&self) -> &compose_search::ComposeSearch {
        &self.compose_search
    }

    /// Closes the inline chat message search bar; returns `true` if it was open.
    pub fn close_chat_search(&mut self) -> bool {
        if self.search_open {
            self.search_open = false;
            self.search_query.clear();
            self.compose_search = compose_search::ComposeSearch::default();
            true
        } else {
            false
        }
    }

    /// Returns `true` when inline chat message search is open.
    #[must_use]
    pub const fn is_chat_search_open(&self) -> bool {
        self.search_open
    }

    /// Reloads the active peer's latest history slice from `backend` (e.g. after a sticker, GIF,
    /// or notification quick-reply was added outside the compose bar).
    /// The chat menu's "Disable sharing" / "Enable sharing" (`Filler::addToggleNoForwards`,
    /// `messages.toggleNoForwards`).
    fn toggle_peer_no_forwards(
        &mut self,
        backend: &mut dyn HistoryBackend,
        peer_id: PeerId,
        now_secs: f64,
    ) {
        let next_enabled = !backend.peer_no_forwards_enabled(peer_id);
        match backend.toggle_peer_no_forwards(peer_id, next_enabled, None) {
            Ok(()) => {
                self.show_toast(
                    if next_enabled {
                        "Sharing disabled in this chat"
                    } else {
                        "Requested to enable sharing in this chat"
                    },
                    now_secs,
                );
                self.reload_active_peer(backend);
            }
            Err(err) => self.show_toast(
                tg_app_core::user_error::toast_error("history", &err),
                now_secs,
            ),
        }
    }

    pub fn reload_active_peer(&mut self, backend: &dyn HistoryBackend) {
        if self.active_peer.is_zero() {
            return;
        }
        if let Some(info) = backend.peer_info(self.active_peer) {
            self.inner.load_peer(
                self.active_peer,
                MsgId::SHOW_AT_END,
                backend,
                info.summary.kind,
            );
        }
    }

    /// Drains incremental live updates from `backend` for the already-open `peer_id` and applies
    /// them to [`HistoryInnerWidget`] without re-opening the chat.
    fn sync_live_history_updates(
        &mut self,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        ctx: &egui::Context,
    ) {
        let updates = backend.drain_history_updates(peer_id);
        if updates.is_empty() {
            return;
        }
        let mut reply_markup_dirty = false;
        let mut failed = Vec::new();
        for upd in updates {
            match upd {
                tg_app_core::history::backend::HistoryLiveUpdate::ReloadRequired => {
                    // A view scrolled up reloads the page around its top message and keeps it in
                    // place (TGB-2952); the last loaded message could be far below the view.
                    let was_scrolled_up = self.inner.show_scroll_down_button();
                    let anchor = if was_scrolled_up {
                        self.inner
                            .top_visible_message()
                            .or_else(|| self.inner.messages().last().map(|m| m.id))
                            .unwrap_or(MsgId::SHOW_AT_END)
                    } else {
                        MsgId::SHOW_AT_END
                    };
                    self.inner
                        .load_peer(peer_id, anchor, backend, peer_info.summary.kind);
                    reply_markup_dirty = true;
                }
                tg_app_core::history::backend::HistoryLiveUpdate::OlderMessagesFound => {
                    self.inner.older_messages_found();
                }
                tg_app_core::history::backend::HistoryLiveUpdate::MessagesDeleted(ids) => {
                    self.remove_messages_with_effect(ctx, peer_id, &ids, peer_info.summary.kind);
                    // Cancel active edit/reply targeting a deleted message (`HistoryWidget::itemRemoved`).
                    let target_deleted = match &self.compose.mode {
                        crate::history::compose::ComposeMode::Edit { msg_id, .. }
                        | crate::history::compose::ComposeMode::Reply { msg_id, .. } => {
                            ids.contains(msg_id)
                        }
                        _ => false,
                    };
                    if target_deleted {
                        self.compose.mode = crate::history::compose::ComposeMode::Normal;
                    }
                    // `History::itemRemoved`: its keyboard goes with the message.
                    let owner = self.reply_keyboard.state.for_msg_id;
                    if owner.is_some_and(|owner| {
                        ids.iter()
                            .any(|&msg| to_bot_full(FullMsgId { peer: peer_id, msg }) == owner)
                    }) {
                        self.reply_keyboard.clear();
                    }
                    reply_markup_dirty = true;
                }
                tg_app_core::history::backend::HistoryLiveUpdate::MessageAdded(msg) => {
                    // Only a message that enters the list asks for its media (and starts its
                    // download): one of an older page stays out until the preload brings it.
                    let msg_id = msg.id;
                    let has_markup = msg.extra.reply_markup.is_some();
                    if self
                        .inner
                        .apply_live_added_message(*msg, peer_info.summary.kind)
                    {
                        self.inner
                            .request_media_descriptor(peer_id, msg_id, backend);
                        if has_markup {
                            reply_markup_dirty = true;
                        }
                    }
                }
                tg_app_core::history::backend::HistoryLiveUpdate::MessageEdited(msg) => {
                    self.inner
                        .request_media_descriptor(peer_id, msg.id, backend);
                    if msg.extra.reply_markup.is_some() {
                        reply_markup_dirty = true;
                    }
                    self.inner.update_message_in_place(*msg);
                }
                tg_app_core::history::backend::HistoryLiveUpdate::OutboxRead { max_id } => {
                    self.inner.mark_outbox_read_up_to(max_id);
                }
                tg_app_core::history::backend::HistoryLiveUpdate::UnreadChanged {
                    unread_count,
                    inbox_read_till,
                } => {
                    self.inner.apply_unread_state(unread_count, inbox_read_till);
                }
                tg_app_core::history::backend::HistoryLiveUpdate::LocalMessageSent {
                    local_id,
                    message,
                } => {
                    let sent_id = message.id;
                    if message.extra.effect_id.is_some() {
                        // The effect played when the local message appeared; the sent message
                        // must not play it again.
                        let mark = self.effect_watermark.entry(peer_id).or_default();
                        *mark = (*mark).max(sent_id);
                    }
                    for effect in &mut self.compose.effects.active_effects {
                        if effect.msg_id == local_id {
                            effect.msg_id = sent_id;
                        }
                    }
                    for (_, msg_id, _) in &mut self.effects_to_play {
                        if *msg_id == local_id {
                            *msg_id = sent_id;
                        }
                    }
                    if message.extra.reply_markup.is_some() {
                        reply_markup_dirty = true;
                    }
                    self.inner
                        .request_media_descriptor(peer_id, sent_id, backend);
                    if let Some(flight) = self.send_flight.as_mut() {
                        flight.follow_id(local_id, sent_id);
                    }
                    self.inner
                        .replace_local_message(local_id, *message, peer_info.summary.kind);
                }
                tg_app_core::history::backend::HistoryLiveUpdate::LocalMessageNotSent(local_id) => {
                    self.inner.mark_local_message_failed(local_id);
                }
                tg_app_core::history::backend::HistoryLiveUpdate::LocalMessageFailed {
                    local_id,
                    error,
                } => {
                    if self.inner.mark_local_message_failed(local_id) {
                        failed.push(local_id);
                    }
                    if let Some(error) = error {
                        let now_secs = ctx.input(|i| i.time);
                        self.show_send_failure(&error, peer_info.summary.kind, &*backend, now_secs);
                    }
                }
            }
        }
        if !failed.is_empty() {
            self.take_back_refused(peer_id, &failed, backend, peer_info.summary.kind);
        }
        if reply_markup_dirty {
            self.sync_reply_keyboard_from_loaded(peer_id, backend);
        }
        ctx.request_repaint();
    }

    /// Opens a specialized history section (scheduled, pinned list, comments thread, forum topics,
    /// saved sublists, or channel admin log).
    pub fn open_section(&mut self, section: HistorySectionKind) {
        self.active_section = Some(section);
    }

    /// Returns the currently active specialized section, if any.
    #[must_use]
    pub const fn active_section(&self) -> Option<HistorySectionKind> {
        self.active_section
    }

    /// No chat is on the screen any more.
    pub fn chat_closed(&mut self) {
        self.inner.count_posts_again();
    }

    /// Closes any active specialized section and returns to the main chat history.
    pub fn close_section(&mut self) {
        self.active_section = None;
    }

    /// Opens the Schedule Message modal box directly (also used by screenshots/tests).
    pub fn open_schedule_box(&mut self, state: ScheduleBoxState) {
        self.schedule_box = Some(state);
    }

    /// Opens the Poll / Quiz creation modal box directly (also used by screenshots/tests).
    pub fn open_create_poll_box(&mut self, state: CreatePollBoxState) {
        self.poll_box = Some(state);
    }

    /// Opens the `TranslateBox` modal directly for `state`.
    pub fn open_translate_box(&mut self, state: TranslateBoxState) {
        self.translate_box = Some(state);
    }

    /// Opens the `ComposeAiBox` modal directly for `state`.
    pub fn open_compose_ai_box(&mut self, state: ComposeAiBoxState) {
        self.compose_ai_box = Some(state);
    }

    /// Returns `true` when `ComposeAiBox` or its nested `AboutCocoonBox` is open.
    #[must_use]
    pub fn is_compose_ai_about_cocoon_open(&self) -> bool {
        self.compose_ai_box
            .as_ref()
            .is_some_and(ComposeAiBoxState::is_about_cocoon_open)
    }

    /// Opens the standalone "About Cocoon" modal directly.
    pub fn open_about_cocoon_box(&mut self) {
        self.about_cocoon_box = Some(AboutCocoonBoxState::new());
    }

    /// Returns `true` when the standalone "About Cocoon" modal is currently open.
    #[must_use]
    pub fn is_about_cocoon_open(&self) -> bool {
        self.about_cocoon_box.is_some()
    }

    /// Dismisses the topmost Cocoon / AI compose / translate-bar popup overlay on Escape.
    pub fn close_cocoon_or_ai_overlay(&mut self) -> bool {
        if self.about_cocoon_box.take().is_some() {
            return true;
        }
        if let Some(ref mut ai) = self.compose_ai_box {
            if ai.about_cocoon.take().is_some() {
                return true;
            }
            if ai.tone_editor.take().is_some() || ai.tone_preview.take().is_some() {
                return true;
            }
            self.compose_ai_box = None;
            return true;
        }
        if self.translate_bar.menu_open {
            self.translate_bar.menu_open = false;
            return true;
        }
        false
    }

    /// Opens the `StickerCreatorBox` modal directly.
    pub fn open_sticker_creator_box(&mut self, state: StickerCreatorBoxState) {
        self.sticker_creator_box = Some(state);
    }

    /// Opens the `SelfDestructionBox` modal directly.
    pub fn open_self_destruct_box(&mut self, state: SelfDestructionBoxState) {
        self.self_destruct_box = Some(state);
    }

    /// Installs an external inline bot query hook for `@bot query` compose results.
    pub fn set_inline_bot_hook(&mut self, hook: InlineBotQueryHook) {
        self.compose.set_inline_bot_hook(hook);
    }

    /// Returns mutable access to the full emoji + `tg-lottie` reactions picker.
    pub fn reactions_picker_mut(&mut self) -> &mut ReactionsPickerState {
        &mut self.reactions_picker
    }

    /// Whether the window shows one column (`Adaptive::isOneColumn`).
    pub const fn set_one_column(&mut self, one_column: bool) {
        self.one_column = one_column;
    }

    /// "Translate" is in the menu when the bar was taken away from a chat in another language
    /// (`Filler::addTranslate`).
    fn offers_translation(&self, backend: &dyn HistoryBackend, peer_id: PeerId) -> bool {
        self.translate_chats
            && self.is_premium
            && !self.translate_bar.translated
            && backend.peer_translations_disabled(peer_id)
            && detect_chat_language(self.inner.messages()).is_some_and(|lang| {
                let known = backend.do_not_translate_languages();
                !known.iter().any(|skip| skip.eq_ignore_ascii_case(lang))
            })
    }

    /// Whether a pull in the open channel began: the window looks once for the next one and gives
    /// it to [`Self::set_next_unread_channel`].
    pub fn wants_next_unread_channel(&mut self) -> bool {
        self.active_section.is_none() && self.pull_next_channel.wants_next()
    }

    /// Updates the candidate next unread broadcast channel for `PullToNextChannel`.
    pub fn set_next_unread_channel(
        &mut self,
        next: Option<pull_to_next_channel::NextUnreadChannelHint>,
    ) {
        self.next_unread_channel = next;
    }

    /// Returns mutable access to the unread `@`/heart/poll jump FAB controller.
    pub fn unread_things_mut(&mut self) -> &mut unread_things::HistoryUnreadThingsWidget {
        &mut self.unread_things
    }

    /// Returns mutable access to the broadcast channel pull-to-next-channel controller.
    pub fn pull_next_channel_mut(&mut self) -> &mut pull_to_next_channel::PullToNextChannelWidget {
        &mut self.pull_next_channel
    }

    /// Returns the currently open "Seen by" group read-receipts modal, if any.
    #[must_use]
    pub fn seen_by_modal(&self) -> Option<&read_receipts::SeenByModalWidget> {
        self.seen_by_modal.as_ref()
    }

    /// Closes any open WP-61 engagement overlay (Seen-By modal or unread-things context menu) on Escape.
    pub fn close_engagement_overlays(&mut self) -> bool {
        if self.seen_by_modal.take().is_some() {
            return true;
        }
        self.unread_things.close_menu()
    }

    /// Installs the `chat_helpers` callback invoked when the compose Emoji button is clicked.
    pub fn set_emoji_panel_callback(&mut self, callback: EmojiPanelCallback) {
        self.on_emoji_panel_toggle = Some(callback);
    }

    /// Configures whether `Enter` or `Ctrl+Enter` sends messages.
    pub fn set_send_shortcut(&mut self, shortcut: SendShortcut) {
        self.compose.send_shortcut = shortcut;
        self.chat_compose_mut().send_shortcut = shortcut;
    }

    /// Returns the active [`SendShortcut`] setting.
    #[must_use]
    pub const fn send_shortcut(&self) -> SendShortcut {
        self.compose.send_shortcut
    }

    /// Inserts an emoji or sticker text snippet from `chat_helpers` into the active compose field.
    pub fn insert_emoji_from_panel(&mut self, emoji: &str, now_ms: u64) {
        if let Some(attach) = &mut self.attach_box {
            attach.insert_into_caption(emoji);
            return;
        }
        self.compose.insert_text(emoji, now_ms);
    }

    /// The same for a custom emoji. A caption gets the usual emoji it stands for.
    pub fn insert_custom_emoji_from_panel(&mut self, emoji: &str, document_id: u64, now_ms: u64) {
        if let Some(attach) = &mut self.attach_box {
            attach.insert_into_caption(emoji);
            return;
        }
        self.compose.insert_custom_emoji(emoji, document_id, now_ms);
    }

    /// Returns a reference to the inner virtualized list widget.
    #[must_use]
    pub const fn inner(&self) -> &HistoryInnerWidget {
        &self.inner
    }

    /// Returns a mutable reference to the inner virtualized list widget.
    pub fn inner_mut(&mut self) -> &mut HistoryInnerWidget {
        &mut self.inner
    }

    /// Returns a reference to the inline media & audio playback runtime.
    #[must_use]
    pub fn media_runtime(&self) -> &crate::history::inline_media::HistoryMediaRuntime {
        self.list().media_runtime()
    }

    /// Returns a mutable reference to the inline media & audio playback runtime.
    pub fn media_runtime_mut(&mut self) -> &mut crate::history::inline_media::HistoryMediaRuntime {
        self.list_mut().media_runtime_mut()
    }

    /// Controls whether `HistoryWidget` paints its own docked top `AudioPlayerBar`.
    ///
    /// `MainWidget` disables this (`false`) so ONE shared `AudioPlayerBar` is rendered across
    /// the history view and all other main-column sections.
    pub fn set_render_internal_audio_bar(&mut self, enabled: bool) {
        self.render_internal_audio_bar = enabled;
    }

    /// Adds text typed in a notification to the draft of `peer_id` once that chat is shown.
    pub fn add_text_on_open(&mut self, peer_id: PeerId, text: String) {
        self.draft_sync.add_when_open(peer_id, text);
    }

    fn load_draft_into_field(&mut self, stored: Option<RichThreadDraft>) {
        self.compose.apply_rich_draft(stored.clone());
        self.draft_sync
            .loaded(stored, self.compose.current_rich_draft());
    }

    /// Takes over a draft written on another device and text typed in a notification.
    fn sync_draft(&mut self, place: SendPlace, backend: &mut dyn HistoryBackend, now_ms: u64) {
        let busy = matches!(
            self.compose.mode,
            crate::history::compose::ComposeMode::Edit { .. }
                | crate::history::compose::ComposeMode::Forward { .. }
        ) || self.compose.is_recording()
            // The box is about what is in the field now.
            || self.draft_options.is_some();
        if busy {
            return;
        }
        let compose = &self.compose;
        if let Some(draft) = self.draft_sync.incoming(
            now_ms,
            || compose.current_rich_draft(),
            || backend.load_place_draft(place),
        ) {
            self.load_draft_into_field(draft);
        }
        // A notification of a topic opens the topic.
        if (place.is_chat() || matches!(place.thread, ThreadKey::Topic { .. }))
            && let Some(typed) = self.draft_sync.take_typed_for(place.thread.peer_id())
        {
            self.compose.append_text(&typed);
        }
        let compose = &self.compose;
        if !compose.draft_scheduler.is_dirty()
            && self
                .draft_sync
                .has_unsaved_change(now_ms, || compose.current_rich_draft())
        {
            self.compose.draft_scheduler.mark_edited(now_ms);
        }
    }

    /// The application exits: everything written here and not sent is saved.
    pub fn save_unsent(&mut self, backend: &mut dyn HistoryBackend) {
        self.save_open_draft(backend);
        self.close_article(backend);
        self.save_refused_articles(backend);
        self.save_forward_bars(backend);
    }

    /// Saves the field of the open chat, and of the open place, now, before they go away.
    pub fn save_open_draft(&mut self, backend: &mut dyn HistoryBackend) {
        if let Some(open) = &self.open_place {
            self.save_field_of(open.place, backend);
        }
        let chat = SendPlace::chat(self.active_peer);
        self.with_chat_field(|this| this.save_field_of(chat, backend));
        self.save_open_article(backend);
    }

    /// Forwards messages into the open chat, and then the text typed under them.
    fn submit_forward(
        &mut self,
        peer_info: &crate::history::backend::HistoryPeerInfo,
        (from_peer, msg_ids, options): (PeerId, Vec<MsgId>, ForwardOptions),
        (comment, silent): (Option<Box<SendMessageExtended>>, bool),
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let peer_id = peer_info.summary.id;
        let kind = peer_info.summary.kind;
        let mut to = self.send_action();
        (to.reply_to, to.reply_quote, to.suggest) = (None, None, None);
        to.silent = silent;
        // Messages of a supergroup and of the basic group it was are two requests with two answers:
        // the server can take one and refuse the other.
        let (old, own): (Vec<MsgId>, Vec<MsgId>) =
            msg_ids.into_iter().partition(|id| id.is_old_part());
        let mut parts = [old, own].into_iter().filter(|ids| !ids.is_empty());
        let (mut ids, mut sending) = (Vec::new(), false);
        while let Some(msg_ids) = parts.next() {
            let forwarded = backend.forward_messages_to(from_peer, &msg_ids, options, &to);
            let forwarded = match forwarded {
                Ok(forwarded) => forwarded,
                Err(err) => {
                    let msg_ids: Vec<MsgId> = msg_ids.into_iter().chain(parts.flatten()).collect();
                    // These did not go out: the text and the bar over it are back.
                    self.compose
                        .restore_request(&comment.map(|c| *c).unwrap_or_default());
                    if matches!(
                        self.compose.mode,
                        crate::history::compose::ComposeMode::Normal
                    ) {
                        self.compose.mode = crate::history::compose::ComposeMode::Forward {
                            from_peer,
                            summary: forward_summary(&*backend, from_peer, msg_ids.len()),
                            msg_ids,
                            options,
                        };
                    }
                    self.show_send_failure_to(&err, peer_id, &*backend, now_secs);
                    return;
                }
            };
            ids.extend(forwarded.iter().map(|m| m.id));
            let bar = crate::history::compose::ComposeMode::Forward {
                from_peer,
                summary: forward_summary(&*backend, from_peer, msg_ids.len()),
                msg_ids,
                options,
            };
            let content = submitted::SubmittedContent::Forward(bar);
            sending |=
                !forwarded.is_empty() && self.remember_submitted(to.place, &forwarded, content);
            for message in forwarded {
                self.show_sent(message, kind);
            }
        }
        if let Some(comment) = comment {
            self.send_forward_comment(*comment, silent, backend, kind, now_secs);
        }
        // What is still being sent is reported when the server answers.
        if sending || ids.is_empty() {
            return;
        }
        if peer_info.summary.is_saved_messages {
            self.self_forwards_tagger
                .show_for_forwarded(peer_id, ids, now_secs);
        } else {
            self.show_toast("Messages forwarded", now_secs);
        }
    }

    /// Sends the text typed under a forward; a refused one goes back into the field.
    fn send_forward_comment(
        &mut self,
        comment: SendMessageExtended,
        silent: bool,
        backend: &mut dyn HistoryBackend,
        kind: PeerKind,
        now_secs: f64,
    ) {
        let place = self.field_place();
        let request = SendMessageExtended {
            text: comment.text.clone(),
            no_webpage: comment.no_webpage,
            link_preview: comment.link_preview.clone(),
            clear_draft: true,
            thread_key: place.thread_key(),
            silent,
            send_as: self.compose.send_as.selected,
            ..SendMessageExtended::default()
        };
        match backend.send_message_extended(place.thread.peer_id(), request) {
            Ok(sent) => {
                self.forget_sent_draft(backend);
                self.show_sent(sent, kind);
            }
            Err(err) => {
                self.compose.restore_request(&comment);
                self.show_send_failure(&err, kind, &*backend, now_secs);
            }
        }
    }

    /// Nothing is typed, chosen or recorded in the field.
    fn field_is_free(&self) -> bool {
        self.compose.is_free()
    }

    /// Puts the text of messages the server refused back into an empty field and removes the
    /// messages (`ApiWrap::sendMessage`, `fail`). With something else in the field, or a file
    /// among them, they stay in the chat as they are.
    fn take_back_refused(
        &mut self,
        peer_id: PeerId,
        failed: &[MsgId],
        backend: &mut dyn HistoryBackend,
        kind: PeerKind,
    ) {
        let messages: Vec<&HistoryMessage> = self
            .list()
            .messages()
            .iter()
            .filter(|m| failed.contains(&m.id))
            .collect();
        let only_text = messages
            .iter()
            .all(|m| m.media.is_none() && m.extra.rich_message.is_none());
        let Some(first) = messages
            .first()
            .filter(|_| only_text && self.field_is_free())
        else {
            return;
        };
        let mut text = tg_text::TextWithEntities::default();
        for message in &messages {
            text.append_ref(&message.text);
        }
        let reply_to = first.reply.as_ref().map(|r| r.reply_to_msg_id);
        let shown_quote = || {
            let quote = first.reply.as_ref()?.quote_text.clone()?;
            Some(tg_app_core::history::sections_model::ReplyQuote {
                text: quote,
                entities: Vec::new(),
                offset_utf16: 0,
            })
        };
        let quote = backend.quote_of_unsent(peer_id, first.id);
        let reply_quote = quote.or_else(shown_quote);
        let ids: Vec<MsgId> = messages.iter().map(|m| m.id).collect();
        let no_webpage = backend.unsent_without_preview(peer_id, first.id);
        self.compose.restore_request(&SendMessageExtended {
            text,
            reply_to,
            reply_quote,
            no_webpage,
            link_preview: first.extra.link_preview.clone(),
            ..SendMessageExtended::default()
        });
        let _ = backend.delete_messages(peer_id, &ids, false);
        self.list_mut().remove_messages(&ids, kind);
    }

    /// The text of the field went out as a message.
    fn forget_sent_draft(&mut self, backend: &mut dyn HistoryBackend) {
        backend.forget_place_draft(self.field_place());
        self.draft_sync.saved(self.compose.current_rich_draft());
    }

    /// The text of the field went out with something whose request does not clear the draft: a
    /// caption, a sticker or a command for what was typed, a result with a time. The server would
    /// give the text back after the next start, and it would be sent twice.
    fn drop_used_draft(&mut self, backend: &mut dyn HistoryBackend) {
        backend.save_place_draft(self.field_place(), None);
        self.draft_sync.saved(self.compose.current_rich_draft());
    }

    /// Puts the files of the box aside (`SendFilesBox::stash`).
    fn stash_box_files(
        &mut self,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let Some(mut box_state) = self.attach_box.take() else {
            return;
        };
        let stash_key = compose_stash::ComposeStashKey::main(peer_id);
        let work = compose_stash::StashedWork::of(&box_state);
        match compose_stash::take_stash_from_box(&mut box_state) {
            Ok(mut stashed) => {
                self.desk.close();
                // Match `StashManager::takeFromBox`: carry active composer
                // reply/forward into the stash, clear composer, store stash,
                // close the box, and restore any previously stashed draft.
                if let Some(current) = self.take_current_compose_for_stash() {
                    if stashed.draft.reply_to.is_none() {
                        stashed.draft.reply_to = current.draft.reply_to;
                        stashed.draft.reply_quote = current.draft.reply_quote;
                        stashed.reply_author = current.reply_author;
                        stashed.reply_preview = current.reply_preview;
                    }
                    if stashed.forward.is_none() {
                        stashed.forward = current.forward;
                    }
                }
                let previous = backend.compose_stash(stash_key);
                let before = self.stashed_work.insert(peer_id, work);
                self.stash_hint.mark_used();
                self.stash_menu_open = false;
                self.compose.text.clear();
                self.compose.rich_edit.clear();
                self.compose.cancel_mode();
                backend.save_rich_draft(ThreadKey::Main(peer_id), None);
                self.draft_sync.saved(self.compose.current_rich_draft());
                backend.set_compose_stash(stash_key, Some(stashed));
                if let Some(prev) = previous {
                    let now_stashed = before.map(|b| self.stashed_work.insert(peer_id, b));
                    self.apply_compose_stash(peer_id, prev);
                    if let Some(Some(work)) = now_stashed {
                        self.stashed_work.insert(peer_id, work);
                    }
                    backend.save_rich_draft(
                        ThreadKey::Main(peer_id),
                        self.compose.current_rich_draft(),
                    );
                    self.draft_sync.saved(self.compose.current_rich_draft());
                }
                self.last_compose_text_for_hint = self.compose.text.clone();
                self.show_toast("Files stashed (Ctrl+S to restore)", now_secs);
            }
            Err(err) => {
                self.attach_box = Some(box_state);
                self.show_toast(
                    tg_app_core::user_error::toast_error("history", &err),
                    now_secs,
                );
            }
        }
    }

    /// Returns a mutable reference to the compose controls (for tests / setup).
    pub fn compose_mut(&mut self) -> &mut ComposeControls {
        &mut self.compose
    }

    /// Applies [`tg_core::settings::CoreSettings`] autoplay, power-saving, sticker loop,
    /// audio speed/volume, and send-shortcut preferences.
    pub fn apply_core_settings(&mut self, settings: &tg_core::settings::CoreSettings) {
        self.inner.apply_core_settings(settings);
        self.translate_chats = settings.translate_chat_enabled;
        self.pull_next_channel
            .set_enabled(settings.pull_to_next_channel);
        self.compose
            .spellchecker
            .set_enabled(settings.spellchecker_enabled);
        self.compose
            .spellchecker
            .use_dictionaries(&self.dictionaries_dir, &settings.dictionaries_enabled);
        let ps = if settings.power_saving_force_all && !settings.ignore_battery_saving {
            tg_core::settings::PowerSavingFlags::ALL
        } else {
            settings.power_saving
        };
        self.effects_animations_enabled =
            !ps.contains(tg_core::settings::PowerSavingFlags::ANIMATIONS);
        self.effects_chat_enabled = !ps.contains(tg_core::settings::PowerSavingFlags::CHAT_EFFECTS);
        self.effects_reactions_enabled =
            !ps.contains(tg_core::settings::PowerSavingFlags::EMOJI_REACTIONS);
        self.effects_emoji_enabled = !ps.contains(tg_core::settings::PowerSavingFlags::EMOJI_CHAT);
        tg_ui::anim::set_disabled(!self.effects_animations_enabled);
        if !self.thanos_policy().allows_effect() {
            self.thanos_effect.finish_all();
        }
        if !self.fly_policy().allows_text_flight()
            && !self.fly_policy().allows_reaction_fly()
            && !self.fly_policy().allows_emoji_fly()
        {
            self.fly_effects.clear();
        }
        self.compose.send_shortcut = match settings.send_submit_way {
            tg_core::settings::InputSubmitSettings::CtrlEnter => SendShortcut::CtrlEnter,
            tg_core::settings::InputSubmitSettings::Enter
            | tg_core::settings::InputSubmitSettings::Both
            | tg_core::settings::InputSubmitSettings::None => SendShortcut::Enter,
        };
    }

    /// Opens the list of who reacted to `msg_id`.
    fn open_who_reacted(
        &mut self,
        msg_id: MsgId,
        peer_info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let peer_id = peer_info.summary.id;
        let mut summary = self
            .find_loaded_message(msg_id)
            .map(|m| m.reactions.clone())
            .unwrap_or_default();
        // The star nobody sent yet is no reaction of anybody.
        summary.retain(|r| r.count > 0);
        let can_moderate = peer_info.can_delete
            && !msg_id.is_old_part()
            && matches!(peer_info.summary.kind, PeerKind::Group | PeerKind::Channel);
        let has_paid = summary
            .iter()
            .any(|r| (r.emoji == "⭐" || r.emoji == "★") && r.count > 0);
        let paid_privacy = if has_paid {
            Some(
                backend
                    .as_paid_reactions()
                    .and_then(|paid| paid.paid_shown((peer_id, msg_id)))
                    .unwrap_or(tg_app_core::chat_helpers::backend::PaidReactionPrivacy::Default),
            )
        } else {
            None
        };
        let modal = ReactionsListWidget::loading(peer_id, msg_id, summary)
            .with_moderation(can_moderate)
            .with_paid_privacy(paid_privacy);
        self.who_reacted_modal = Some(modal);
        self.ask_reactors(None, None, backend, now_secs);
    }

    fn thanos_policy(&self) -> tg_ui::effects::ThanosPolicy {
        tg_ui::effects::ThanosPolicy {
            chat_effects_enabled: self.effects_chat_enabled,
            animations_enabled: self.effects_animations_enabled && !tg_ui::anim::disabled(),
        }
    }

    /// Starts the send animation of text message `msg_id` from the field text captured when it
    /// was sent (`MessageSendingAnimationController::appendSending`).
    fn start_send_flight(
        &mut self,
        ui: &egui::Ui,
        peer_id: PeerId,
        msg_id: MsgId,
        text: &str,
        now_secs: f64,
    ) {
        let field_text = self.compose.take_sent_field_text();
        if text.trim().is_empty() {
            return;
        }
        self.send_flight = field_text.and_then(|source| {
            send_flight::SendFlight::start(
                peer_id,
                msg_id,
                source,
                ui.layer_id(),
                now_secs,
                self.fly_policy(),
            )
        });
    }

    fn fly_policy(&self) -> tg_ui::effects::FlyEffectPolicy {
        tg_ui::effects::FlyEffectPolicy {
            reaction_fly_enabled: self.effects_reactions_enabled,
            emoji_fly_enabled: self.effects_emoji_enabled,
            text_flight_enabled: self.effects_chat_enabled,
            animations_enabled: self.effects_animations_enabled && !tg_ui::anim::disabled(),
        }
    }

    /// Overrides the Telegram Business quick-reply shortcuts used for `/` compose autocomplete
    /// in private chats (also sets [`Self::set_is_premium`] to `enabled`).
    pub fn set_business_quick_replies(
        &mut self,
        enabled: bool,
        shortcuts: Vec<QuickReplyShortcut>,
    ) {
        self.is_premium = enabled;
        self.compose
            .set_business_quick_replies(enabled, shortcuts.clone());
        self.business_quick_replies_override = Some((enabled, shortcuts));
    }

    /// The open "Schedule message" / "Set reminder" box.
    #[must_use]
    pub const fn schedule_box(&self) -> Option<&ScheduleBoxState> {
        self.schedule_box.as_ref()
    }

    /// Sets whether Telegram Premium limits are active (`2048` caption chars / `400` saved GIFs).
    pub fn set_is_premium(&mut self, is_premium: bool) {
        self.is_premium = is_premium;
    }

    /// Returns whether Telegram Premium limits are active.
    #[must_use]
    pub const fn is_premium(&self) -> bool {
        self.is_premium
    }

    /// Sets the tracked number of saved GIFs (used to enforce `PremiumLimitKind::SavedGifs`).
    pub fn set_saved_gifs_count(&mut self, count: usize) {
        self.saved_gifs_count = count;
    }

    /// Returns the tracked number of saved GIFs.
    #[must_use]
    pub const fn saved_gifs_count(&self) -> usize {
        self.saved_gifs_count
    }

    /// Opens the embedded [`PremiumLimitsView`] modal focused on `kind`.
    pub fn open_premium_limits(&mut self, kind: PremiumLimitKind) {
        let mut mock_be = MockBusinessBackend::new();
        let _ = mock_be.set_premium_enabled(self.is_premium);
        if let Ok(mut snap) = mock_be.load_overview() {
            snap.is_premium = self.is_premium;
            let asks = BusinessWork::new(Box::new(mock_be));
            self.premium_limits_modal = Some((PremiumLimitsView::new(kind), snap, asks));
        }
    }

    /// Returns the [`PremiumLimitKind`] of the currently open limits modal, if any.
    #[must_use]
    pub fn active_premium_limit_modal(&self) -> Option<PremiumLimitKind> {
        self.premium_limits_modal
            .as_ref()
            .map(|(view, _, _)| view.active_kind)
    }

    /// Closes the embedded [`PremiumLimitsView`] modal; returns `true` if one was open.
    pub fn close_premium_limits(&mut self) -> bool {
        self.premium_limits_modal.take().is_some()
    }

    /// Checks whether `caption` fits within the active free/Premium caption length limit.
    ///
    /// Opens [`PremiumLimitsView`] focused on [`PremiumLimitKind::CaptionLength`] and returns
    /// `false` if the limit is exceeded.
    pub fn check_caption_length_limit(&mut self, caption: &str) -> bool {
        let (free_limit, premium_limit) = PremiumLimitsData::default().caption_length;
        let limit = (if self.is_premium {
            premium_limit
        } else {
            free_limit
        }) as usize;
        if caption.trim().chars().count() > limit {
            self.open_premium_limits(PremiumLimitKind::CaptionLength);
            false
        } else {
            true
        }
    }

    /// Attempts to save a GIF message to the user's saved GIFs collection.
    ///
    /// Opens [`PremiumLimitsView`] focused on [`PremiumLimitKind::SavedGifs`] and returns `false`
    /// if the free (`200`) or Premium (`400`) limit has been reached.
    pub fn try_save_gif(&mut self, _msg_id: MsgId, now_secs: f64) -> bool {
        let (free_limit, premium_limit) = PremiumLimitsData::default().saved_gifs;
        let limit = (if self.is_premium {
            premium_limit
        } else {
            free_limit
        }) as usize;
        if self.saved_gifs_count >= limit {
            self.open_premium_limits(PremiumLimitKind::SavedGifs);
            false
        } else {
            self.saved_gifs_count += 1;
            self.show_toast(
                format!("GIF saved ({}/{limit})", self.saved_gifs_count),
                now_secs,
            );
            true
        }
    }

    /// Sends every message in a Telegram Business [`QuickReplyShortcut`] sequentially into
    /// `peer_id` via `backend`, returning the number of messages sent.
    pub fn send_quick_reply_shortcut(
        &mut self,
        peer_id: PeerId,
        peer_kind: PeerKind,
        shortcut: &QuickReplyShortcut,
        backend: &mut dyn HistoryBackend,
    ) -> usize {
        let mut sent_count = 0usize;
        for qr_msg in &shortcut.messages {
            let media = match qr_msg.attachment {
                QuickReplyAttachment::None => None,
                QuickReplyAttachment::Photo => Some(HistoryMedia::Photo(PhotoAttachment {
                    width: 800,
                    height: 600,
                    stripped_thumb: None,
                    fallback_rgb: ([0x4E, 0x90, 0xC8], [0x26, 0x4D, 0x73]),
                    file_name: format!("{}_photo.jpg", shortcut.name),
                    size_bytes: 240_000,
                })),
                QuickReplyAttachment::Document => {
                    Some(HistoryMedia::Document(DocumentAttachment {
                        file_name: format!("{}_attachment.pdf", shortcut.name),
                        size_bytes: 128 * 1024,
                        mime_type: "application/pdf".to_owned(),
                        thumb_rgb: None,
                    }))
                }
                QuickReplyAttachment::Voice => Some(HistoryMedia::Voice(VoiceAttachment {
                    duration_secs: 14,
                    waveform_5bit: vec![8, 16, 24, 18, 28, 22, 14, 10, 20, 26, 16, 12],
                    size_bytes: 56_000,
                    is_unread: false,
                    transcription: None,
                })),
            };
            let req = SendMessageExtended {
                text: crate::history::text_bridge::parse_compose_markdown(&qr_msg.text),
                media,
                silent: self.compose.silent_mode,
                ..SendMessageExtended::default()
            };
            if let Ok(sent) = backend.send_message_extended(peer_id, req) {
                self.inner.append_message(sent, peer_kind);
                sent_count += 1;
            }
        }
        sent_count
    }

    /// Marks `peer_id` so the message list scrolls to the bottom on next paint.
    pub fn request_scroll_to_bottom(&mut self, peer_id: PeerId) {
        if self.active_peer == peer_id || peer_id != PeerId::ZERO {
            self.inner.request_scroll_to_bottom();
        }
    }

    /// The button to the end of the chat (`HistoryWidget::historyDownClicked`): it takes back a jump
    /// whose page is still on its way.
    fn scroll_down_clicked(&mut self, backend: &dyn HistoryBackend, kind: PeerKind, now_ms: i64) {
        self.inner
            .jump_to_message(MsgId::SHOW_AT_END, backend, kind, now_ms);
    }

    /// Jumps to `msg_id` in the active chat and activates the jump-to-message highlight animation.
    pub fn jump_to_message(&mut self, msg_id: MsgId, backend: &dyn HistoryBackend, now_ms: i64) {
        let kind = backend
            .peer_info(self.active_peer)
            .map_or(tg_app_core::stand_in::types::PeerKind::User, |p| {
                p.summary.kind
            });
        self.inner.jump_to_message(msg_id, backend, kind, now_ms);
    }

    /// Renders either the empty placeholder or the active peer history + compose controls
    /// using the shell `MainWidget` signature (backed by the rich internal [`MockHistoryStore`]).
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        peer: Option<&PeerSummary>,
        messages: &[MessageItem],
        can_go_back: bool,
        info_open: bool,
        is_chat_wide: bool,
        palette: &Palette,
        strings: &dyn Strings,
    ) -> Option<HistoryAction> {
        let Some(peer) = peer else {
            return self.render_empty_placeholder(ui, palette, strings);
        };
        self.embedded_store.sync_shell_peer(peer, messages);

        // Temporarily swap out embedded store to satisfy borrow checker cleanly with zero cloning.
        let mut store = std::mem::take(&mut self.embedded_store);
        let action = self.show_with_backend(
            ui,
            peer.id,
            &mut store,
            can_go_back,
            info_open,
            is_chat_wide,
            palette,
            strings,
        );
        self.embedded_store = store;
        action
    }

    /// Renders the complete chat history view backed by any [`HistoryBackend`] implementation.
    #[allow(clippy::too_many_arguments)]
    pub fn show_with_backend(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
        can_go_back: bool,
        info_open: bool,
        is_chat_wide: bool,
        palette: &Palette,
        strings: &dyn Strings,
    ) -> Option<HistoryAction> {
        // `peer_info` and the pinned bar returned the same values frame after frame; they are
        // read again when the chat's version moves, once per second, and around input
        // (`BackendReadGate`). The version is read before the data it guards.
        let read_generation =
            self.read_gate
                .begin_frame(ui.ctx(), peer_id, backend.chat_version(peer_id));
        let Some(peer_info) = Gated::get_or_read(&mut self.peer_info_read, read_generation, || {
            backend.peer_info(peer_id).map(Arc::new)
        })
        .clone() else {
            return self.render_empty_placeholder(ui, palette, strings);
        };

        if self.view_once.as_ref().is_some_and(|layer| {
            // Comments are in the discussion group.
            let of_place = self.open_place.as_ref().map(|open| open.list.peer_id());
            layer.peer_id() != peer_id && Some(layer.peer_id()) != of_place
        }) {
            self.finish_view_once(backend);
        }

        let colors = crate::history::look::history_colors(palette);
        let now_secs = ui.ctx().input(|i| i.time);
        let now_ms = (now_secs * 1000.0).max(0.0) as i64;
        let now_ms_u64 = now_ms.max(0) as u64;
        let rect = ui.max_rect();
        self.settle_submits(backend, now_secs);
        self.settle_chat_work(backend, now_secs);
        self.ask_pages_again(ui.ctx(), backend, now_secs);
        self.tell_of_doubt(peer_id, &*backend, now_secs);
        self.autosave_article(backend, ui.ctx(), now_secs);

        // Another chat was opened, by a key or a notification: the direct messages are not over it.
        if self.monoforum_active.is_some() && *self.monoforum_over.get_or_insert(peer_id) != peer_id
        {
            self.monoforum_active = None;
        }
        // Dispatch Channel Direct Messages (monoforum) section if active.
        if let Some((mf_peer, ref mf_title, mf_admin)) = self.monoforum_active.clone()
            && backend.as_layer233_extras_mut().is_some()
        {
            let now_unix = backend
                .current_unix_time()
                .and_then(|now| i32::try_from(now).ok())
                .unwrap_or(DEFAULT_SECTION_NOW_UNIX + now_secs.floor() as i32);
            let place = self.direct_place(mf_peer);
            let shown = place.and_then(|place| place.thread).map(SendPlace::thread);
            self.change_place(shown, backend);
            self.begin_place(ui.ctx());
            self.begin_field(ui, backend, now_secs);
            self.begin_files(ui, rect, place, backend, now_secs);
            let field_height = self.field_height(rect.width());
            let look = place_list::PlaceLook {
                colors: &colors,
                palette,
                wide: is_chat_wide,
            };
            let event = self.monoforum_section.show(
                ui,
                rect,
                mf_peer,
                mf_title,
                mf_admin,
                now_unix,
                self.open_place.as_mut(),
                &look,
                (&mut self.compose.suggest, field_height),
                backend,
            );
            let field = self.show_place_field(ui, None, &look, backend, now_secs);
            let action = self
                .finish_place(ui, rect, &look, backend, now_secs)
                .or(field);
            self.end_files(ui, place, &colors, backend, now_secs);
            if let Some(ev) = event {
                match ev {
                    monoforum::MonoforumSectionAction::Back => self.monoforum_active = None,
                    monoforum::MonoforumSectionAction::Toast(msg) => {
                        self.show_toast(msg, now_secs);
                    }
                    monoforum::MonoforumSectionAction::Decide { msg_id, decision } => {
                        self.decide_on_post((mf_peer, msg_id), decision, backend, now_secs);
                    }
                }
            }
            self.paint_status_toast(ui, rect, now_secs);
            return action;
        }

        // Dispatch specialized history sections if one is active for the current peer.
        if let Some(section) = self.active_section
            && section.peer_id() != peer_id
        {
            self.active_section = None;
        }
        // Somebody deleted the topic that is open (`ChatWidget::setTopic`, `topic->destroyed()`).
        if let Some(HistorySectionKind::ForumTopicHistory {
            peer_id: group,
            topic_root_id,
        }) = self.active_section
            && backend.is_topic_deleted(group, topic_root_id)
        {
            self.leave_deleted_topic(group, topic_root_id);
        }
        if let Some(refused) = self.refuse_restricted_comments(&*backend) {
            ui.ctx().request_repaint();
            return Some(refused);
        }
        if let Some(section) = self.active_section {
            let place = Self::section_place(section);
            self.change_place(Self::place_of_section(section), backend);
            self.begin_place(ui.ctx());
            let look = place_list::PlaceLook {
                colors: &colors,
                palette,
                wide: is_chat_wide,
            };
            self.begin_field(ui, backend, now_secs);
            self.begin_files(ui, rect, place, backend, now_secs);
            let read_only = self.why_read_only(&*backend);
            let compose = &self.compose;
            let field_height = |width: f32| compose.desired_height(width, read_only.is_none());
            let sec_action = match section {
                HistorySectionKind::Main(_) => {
                    self.active_section = None;
                    None
                }
                HistorySectionKind::Scheduled {
                    peer_id: sp,
                    topic_root_id,
                } => self.open_place.as_mut().and_then(|list| {
                    self.scheduled_section.show(
                        ui,
                        rect,
                        (sp, topic_root_id),
                        list,
                        backend,
                        &look,
                        &field_height,
                    )
                }),
                HistorySectionKind::Pinned {
                    peer_id: sp,
                    topic_root_id,
                } => self
                    .pinned_section
                    .show(ui, rect, sp, topic_root_id, backend, &colors),
                HistorySectionKind::Replies { peer_id: sp, .. } => {
                    self.open_place.as_mut().and_then(|list| {
                        self.replies_section
                            .show(ui, rect, sp, list, backend, &look, &field_height)
                    })
                }
                HistorySectionKind::ForumTopics { peer_id: sp } => {
                    self.begin_topics(sp);
                    self.forum_topics.show(ui, rect, sp, backend, &colors)
                }
                HistorySectionKind::ForumTopicHistory {
                    peer_id: sp,
                    topic_root_id,
                } => self.open_place.as_mut().and_then(|list| {
                    self.forum_topic_history.show(
                        ui,
                        rect,
                        (sp, topic_root_id),
                        list,
                        backend,
                        &look,
                        &field_height,
                    )
                }),
                HistorySectionKind::SavedSublists { peer_id: sp } => self
                    .saved_sublists
                    .show_list(ui, rect, sp, backend, &colors),
                HistorySectionKind::SavedSublistHistory {
                    peer_id: sp,
                    sublist_peer_id,
                } => self.open_place.as_mut().and_then(|list| {
                    self.saved_sublists.show_sublist_history(
                        ui,
                        rect,
                        (sp, sublist_peer_id),
                        list,
                        backend,
                        &look,
                        &field_height,
                    )
                }),
                HistorySectionKind::AdminLog { peer_id: sp } => {
                    self.admin_log.show(ui, rect, sp, backend, &colors)
                }
            };
            let next_topic = match section {
                HistorySectionKind::ForumTopicHistory {
                    peer_id: sp,
                    topic_root_id,
                } => self.pull_to_next_topic(ui, (sp, topic_root_id), backend, &colors),
                _ => None,
            };
            let sec_action = sec_action.or(next_topic);
            let field = self.show_place_field(ui, read_only.as_ref(), &look, backend, now_secs);
            if matches!(section, HistorySectionKind::ForumTopicHistory { .. }) {
                self.paint_topic_pull_hint(ui, rect, &colors);
            }
            let mut action = self
                .finish_place(ui, rect, &look, backend, now_secs)
                .or(field);
            self.end_field();
            self.end_files(ui, place, &colors, backend, now_secs);
            let sec_action = sec_action.and_then(|sa| self.topic_action(sa, backend, now_secs));
            if let Some(sa) = sec_action {
                match sa {
                    HistorySectionAction::Back => self.active_section = None,
                    HistorySectionAction::OpenSection(next) => self.active_section = Some(next),
                    HistorySectionAction::JumpToMessage {
                        peer_id: jp,
                        msg_id,
                    } => {
                        self.active_section = None;
                        self.active_peer = jp;
                        let kind = backend
                            .peer_info(jp)
                            .map_or(PeerKind::Group, |p| p.summary.kind);
                        self.inner.jump_to_message(msg_id, backend, kind, now_ms);
                    }
                    HistorySectionAction::ViewAsMessages(peer_id) => {
                        self.active_section = None;
                        let command = peer_menu::PeerMenuCommand::ViewAsMessages;
                        action = Some(HistoryAction::PeerMenu { peer_id, command });
                    }
                    HistorySectionAction::Toast(msg) => self.show_toast(msg, now_secs),
                    HistorySectionAction::Refused { sent_to, error } => {
                        self.show_section_refusal(sent_to, &error, &*backend, now_secs);
                    }
                    HistorySectionAction::OpenTopicMenu {
                        peer_id,
                        topic_root_id,
                    } => self.open_topic_menu(ui.ctx(), peer_id, topic_root_id),
                    // Done above.
                    HistorySectionAction::CreateTopic { .. }
                    | HistorySectionAction::SaveTopic { .. }
                    | HistorySectionAction::ToggleTopicClosed { .. } => {}
                }
            }
            if let Some(menu) = self.show_topic_menu(ui.ctx(), backend, &colors, now_secs) {
                action = Some(menu);
            }
            self.paint_status_toast(ui, rect, now_secs);
            return action;
        }

        self.change_place(None, backend);

        // Handle peer switch: flush previous thread rich draft (with entities), load new peer's slice & draft.
        // Port of `HistoryWidget::showHistory` + `updateForwarding`: a forward bar belongs to the
        // chat it was set in (`_history->setForwardDraft`), so it stays with that chat and comes
        // back when the chat reopens; it never moves to the chat opened next.
        if self.active_peer != peer_id {
            if !self.active_peer.is_zero() {
                self.inner
                    .finalize_read_metrics_for_backend(backend, now_ms_u64);
                let _ = backend.flush_read_metrics(false);
            }
            let mut pending_forward = match &self.compose.mode {
                crate::history::compose::ComposeMode::Forward { .. } => {
                    Some(self.compose.mode.clone())
                }
                _ => None,
            };
            if !self.active_peer.is_zero()
                && let Some(fwd) = pending_forward.take()
            {
                self.forward_drafts.insert(self.active_peer, fwd);
            }
            if let Some(fwd) = self.forward_drafts.remove(&peer_id) {
                pending_forward = Some(fwd);
            }
            self.save_open_draft(backend);
            // Opening a chat hides the boxes of the one before (`hideLayer`): their Send button would
            // send to the new chat.
            if !self.active_peer.is_zero() {
                self.attach_box = None;
                self.location_box = None;
                self.contact_box = None;
                self.poll_box = None;
                self.todo_box = None;
                self.compose_ai_box = None;
                self.schedule_box = None;
                self.draft_options = None;
                self.waiting_for_time = None;
                self.discard_box = None;
                self.cancel_edit_box = false;
                // Its days are messages of the chat it was opened in, or of the one it was opened for
                // from the search in the list of chats.
                self.calendar_box = self.calendar_box.take().filter(|b| b.peer_id == peer_id);
                self.close_message_boxes();
            }
            // Only the chat on screen keeps its messages loaded (`History::unloadBlocks`).
            if !self.active_peer.is_zero() {
                backend.set_history_open(self.active_peer, false);
            }
            backend.set_history_open(peer_id, true);
            self.active_peer = peer_id;
            self.field_opened();
            self.first_page.is_here();
            self.stop_flights();
            self.pinned_bar_index = 0;
            self.search_open = false;
            self.search_query.clear();
            self.compose_search = compose_search::ComposeSearch::default();
            self.translate_bar.reset_for_peer(peer_id);
            self.who_reacted_modal = None;
            self.seen_by_modal = None;
            self.unread_things.close_menu();
            self.pull_next_channel.reset();
            self.poll_voters_modal = None;
            self.compose.send_as.selected = backend.default_send_as_peer(peer_id);
            self.compose.send_as.open = false;
            draft_sync::take_migrated_draft(peer_id, backend);
            self.load_draft_into_field(backend.load_rich_draft(ThreadKey::Main(peer_id)));
            if let Some(fwd) = pending_forward {
                self.compose.mode = fwd;
                self.compose.focus_requested = true;
            }
            // `ShowAtUnreadMsgId`: a chat with unread messages opens at the first of them.
            self.inner.load_peer(
                peer_id,
                MsgId::SHOW_AT_UNREAD,
                backend,
                peer_info.summary.kind,
            );
            self.edits.opened();
            self.forward_bar_check = 0.0;
            // Messages already in history on open never replay their effects; when the slice
            // arrives later, the first frame that sees it seeds the watermark instead.
            match self.inner.messages().iter().map(|m| m.id).max() {
                Some(loaded_max) => self.effect_watermark.insert(peer_id, loaded_max),
                None => self.effect_watermark.remove(&peer_id),
            };
            self.reset_bot_state_for_peer(peer_id, backend);
            self.stash_menu_open = false;
            self.last_compose_text_for_hint = self.compose.text.clone();
            self.stash_hint
                .track_change(&self.compose.text, false, true, now_ms_u64);
        } else if !self.inner.is_loading_peer() {
            // Pull live MTProto updates (incoming/outgoing messages, edits, deletions,
            // read receipts) into the already-open history view (`History::addNewMessage` /
            // `HistoryWidget::newItemAdded`, `itemEdited`, `itemRemoved`). While the first page
            // loads they wait: the page includes them.
            self.sync_live_history_updates(peer_id, &peer_info, backend, ui.ctx());
            // The first page did not come: the backend is asked again, and waits longer after
            // every failure.
            if self.inner.first_page_missing() && now_secs >= self.ask_first_page_at {
                self.ask_first_page_at = now_secs + 0.5;
                let kind = peer_info.summary.kind;
                self.inner
                    .load_peer(peer_id, MsgId::SHOW_AT_UNREAD, backend, kind);
            }
        }
        self.begin_files(ui, rect, Some(FilePlace::chat(peer_id)), backend, now_secs);
        self.give_back_to_field(SendPlace::scheduled(peer_id, None), backend, now_secs);
        self.sync_draft(SendPlace::chat(peer_id), backend, now_ms_u64);
        self.open_waiting_search();
        self.follow_send_as(peer_id, backend);
        self.restore_forward_bar(peer_id, backend, now_secs);
        self.sync_open_edit(SendPlace::chat(peer_id), backend, ui.ctx(), now_ms_u64);

        self.inner.set_quick_reaction(backend.default_reaction());
        let joined_line = backend.joined_line(peer_id);
        self.inner
            .place_joined_line(joined_line, peer_info.summary.kind);

        // WP-38: Sync active streamed bot drafts, poll interactive emoji sync, and flush due read metrics.
        let streamed_drafts = backend.streamed_draft_messages(peer_id, None);
        self.inner
            .sync_streamed_drafts(streamed_drafts, peer_info.summary.kind);
        for incoming in backend.drain_incoming_emoji_interactions(peer_id) {
            let server_variants = backend.emoji_interaction_variant_count(&incoming.emoticon);
            let plays = self.emoji_coordinator.start_incoming_with_variants(
                incoming.peer_id,
                incoming.msg_id,
                &incoming.emoticon,
                &incoming.bunch,
                server_variants,
                now_ms_u64,
            );
            for play in plays {
                let lottie =
                    backend.resolve_emoji_interaction_lottie(&play.emoticon, play.variant_index);
                self.inner.play_emoji_interaction_with_lottie(
                    play.msg_id,
                    play.emoticon.clone(),
                    None,
                    false,
                    play.variant_index,
                    lottie,
                    now_ms_u64,
                );
                if play.incoming
                    && self.emoji_coordinator.should_send_play_started(
                        play.peer_id,
                        &play.emoticon,
                        now_ms_u64,
                    )
                {
                    let _ = backend.send_emoji_interaction_seen(play.peer_id, &play.emoticon);
                }
            }
        }
        for scheduled in self.emoji_coordinator.check_animations(now_ms_u64) {
            let lottie = backend
                .resolve_emoji_interaction_lottie(&scheduled.emoticon, scheduled.variant_index);
            self.inner.play_emoji_interaction_with_lottie(
                scheduled.msg_id,
                scheduled.emoticon.clone(),
                None,
                !scheduled.incoming,
                scheduled.variant_index,
                lottie,
                now_ms_u64,
            );
            if scheduled.incoming
                && self.emoji_coordinator.should_send_play_started(
                    scheduled.peer_id,
                    &scheduled.emoticon,
                    now_ms_u64,
                )
            {
                let _ = backend.send_emoji_interaction_seen(scheduled.peer_id, &scheduled.emoticon);
            }
        }
        for batch in self.emoji_coordinator.poll_outgoing_batches(now_ms_u64) {
            let _ = backend.send_emoji_interaction(
                batch.peer_id,
                batch.msg_id,
                &batch.emoticon,
                &batch.bunch,
            );
        }
        for seen_emoticon in backend.drain_emoji_interaction_seen(peer_id) {
            if self
                .emoji_coordinator
                .accept_seen_outgoing(peer_id, &seen_emoticon, now_ms_u64)
            {
                self.show_toast(
                    format!(
                        "{} is watching your {} animation",
                        peer_info.summary.title, seen_emoticon
                    ),
                    now_secs,
                );
            }
        }
        let _ = backend.flush_read_metrics(false);

        // Apply any queued `switch_inline` compose prefill targeting `peer_id` after draft restore.
        if self
            .pending_inline_prefill
            .as_ref()
            .is_some_and(|p| p.target_peer == peer_id)
            && let Some(prefill) = self.pending_inline_prefill.take()
        {
            let composed = format!("@{} {}", prefill.bot_username, prefill.query);
            self.compose.text = composed.clone();
            self.compose
                .rich_edit
                .set_text_with_entities(tg_text::TextWithEntities::simple(composed.clone()));
            self.compose.focus_requested = true;
            self.last_inline_compose_text = composed;
            if let Some(bots_be) = backend.as_bots_backend_mut() {
                let _ = self.inline_results.fetch_immediately(
                    tg_bots::stand_in::UserId(prefill.bot_id.bare()),
                    prefill.bot_username,
                    to_bot_peer(peer_id),
                    prefill.query,
                    now_ms_u64,
                    bots_be,
                );
            }
        }

        if self
            .pending_forward_draft
            .as_ref()
            .is_some_and(|d| d.target_peer == peer_id)
            && let Some(draft) = self.pending_forward_draft.take()
        {
            self.compose
                .start_forward(draft.from_peer, draft.msg_ids, draft.summary);
            if let compose::ComposeMode::Forward { options, .. } = &mut self.compose.mode {
                *options = draft.options;
            }
        }

        let mut action = None;

        let field = self.compose.input_id(peer_id);
        self.take_chat_keys(ui, field);

        // Tick pending simulated async inline-button callbacks so spinners complete cleanly.
        if let Some(cb_act) = self.tick_pending_bot_callbacks(backend, now_secs, now_ms_u64) {
            action = Some(cb_act);
        }
        if !self.pending_callbacks.is_empty() {
            ui.ctx().request_repaint();
        }

        // Snapshot bot metadata for the active peer (`BotsBackend`).
        let bot_peer_id = to_bot_peer(peer_id);
        let bot_chat = Arc::clone(Gated::get_or_read(
            &mut self.bot_chat_read,
            read_generation,
            || {
                let bots = backend.as_bots_backend();
                Arc::new(BotChatRead {
                    snapshot: bots.and_then(|b| b.load_bot_chat_for_peer(bot_peer_id)),
                    commands: bots
                        .map(|b| b.commands_for_peer(bot_peer_id))
                        .unwrap_or_default(),
                })
            },
        ));
        let (bot_snapshot, bot_commands) = (&bot_chat.snapshot, &bot_chat.commands);
        let has_bots_backend = backend.as_bots_backend().is_some();
        let bot_peer_kind = to_bot_peer_kind(peer_info.summary.kind, bot_snapshot.is_some());

        // 1. Top bar (or multi-select top bar when messages are selected).
        let top_rect =
            Rect::from_min_size(rect.min, Vec2::new(rect.width(), HISTORY_TOP_BAR_HEIGHT));
        let top_event = if self.inner.selected_count() > 0 {
            paint_selection_top_bar(ui, top_rect, self.inner.selected_count(), None, &colors)
                .or_else(|| {
                    self.deletes_selected(ui.ctx())
                        .then_some(TopBarEvent::DeleteSelected)
                })
        } else if self.search_open {
            // `ComposeSearch`'s top bar replaces the chat's top bar while searching.
            if self
                .compose_search
                .show_top_bar(ui, top_rect, &colors, now_secs)
                == Some(compose_search::ComposeSearchEvent::Close)
            {
                self.close_chat_search();
            }
            None
        } else {
            let menu_backend: &dyn HistoryBackend = backend;
            // Asked only while the menu is open.
            let menu_rows = || {
                peer_menu::host_peer_menu_rows(
                    menu_backend,
                    &peer_info,
                    info_open,
                    self.one_column,
                    self.offers_translation(menu_backend, peer_id),
                )
            };
            paint_top_bar_with_menu(
                ui,
                top_rect,
                &peer_info,
                can_go_back,
                info_open,
                self.search_open,
                delete_box::is_bot_chat(bot_snapshot.as_ref()),
                &colors,
                &menu_rows,
            )
        };
        if self.one_column && can_go_back {
            bars::paint_back_unread(ui, top_rect, self.other_unread, &colors);
        }
        if let Some(ev) = top_event {
            match ev {
                TopBarEvent::Back => action = Some(HistoryAction::Back),
                TopBarEvent::ToggleInfo => action = Some(HistoryAction::TogglePeerInfo(peer_id)),
                TopBarEvent::ShowInfo => action = Some(HistoryAction::ShowPeerInfo(peer_id)),
                TopBarEvent::ToggleSearch => {
                    if self.search_open {
                        self.close_chat_search();
                    } else {
                        self.start_search("");
                    }
                }
                TopBarEvent::PeerMenu(id) => {
                    let caps = backend
                        .peer_menu_caps(peer_id)
                        .unwrap_or_else(|| PeerMenuCaps::from_peer_info(&peer_info));
                    match peer_menu::peer_menu_command(&id, &caps) {
                        // `notifySettings->update(.unmute)` / `MuteMenu` "Mute forever":
                        // the row exists only in the matching state.
                        Some(
                            peer_menu::PeerMenuCommand::Unmute
                            | peer_menu::PeerMenuCommand::MuteForever,
                        ) => {
                            backend.toggle_mute(peer_id);
                        }
                        Some(peer_menu::PeerMenuCommand::CreatePoll) => {
                            self.poll_box = Some(CreatePollBoxState::new());
                        }
                        Some(peer_menu::PeerMenuCommand::CreateTodoList) => {
                            self.open_create_todo_box();
                        }
                        Some(peer_menu::PeerMenuCommand::DirectMessages) => {
                            self.open_monoforum_section(
                                peer_id,
                                peer_info.summary.title.clone(),
                                peer_info.summary.can_send,
                            );
                        }
                        // `NewForumTopicBox`: the bar over the list of topics.
                        Some(peer_menu::PeerMenuCommand::CreateTopic) => {
                            self.open_section(HistorySectionKind::ForumTopics { peer_id });
                            self.forum_topics.use_bars_of(peer_id);
                            self.forum_topics.create_open = true;
                        }
                        // `saveViewAsMessages(forum, false)` is asked for by the window.
                        Some(command @ peer_menu::PeerMenuCommand::ViewAsTopics) => {
                            self.open_section(HistorySectionKind::ForumTopics { peer_id });
                            action = Some(HistoryAction::PeerMenu { peer_id, command });
                        }
                        // `Filler::addTranslate` -> `saveTranslationDisabled(false)`: the bar
                        // over the messages comes back.
                        Some(peer_menu::PeerMenuCommand::Translate) => {
                            if let Err(err) = backend.toggle_peer_translations(peer_id, false) {
                                self.show_toast(
                                    tg_app_core::user_error::toast_error("translations", &err),
                                    now_secs,
                                );
                            }
                        }
                        Some(peer_menu::PeerMenuCommand::ToggleNoForwards) => {
                            self.toggle_peer_no_forwards(backend, peer_id, now_secs);
                        }
                        Some(command) => {
                            action = Some(HistoryAction::PeerMenu { peer_id, command });
                        }
                        None => {}
                    }
                }
                TopBarEvent::ForwardSelected => {
                    let ids = self.inner.selected_msg_ids();
                    let count = ids.len();
                    if self.has_timed_media(&ids) {
                        self.show_toast(FORWARD_TIMED_MEDIA, now_secs);
                    } else if count > 0 {
                        let summary = if count == 1 {
                            format!("1 message from {}", peer_info.summary.title)
                        } else {
                            format!("{count} messages from {}", peer_info.summary.title)
                        };
                        self.compose.start_forward(peer_id, ids, summary);
                        self.inner.clear_selection();
                    }
                }
                TopBarEvent::DeleteSelected => {
                    let ids = self.inner.selected_msg_ids();
                    if self.deleting_moderates(&ids, &peer_info, backend) {
                        action = self.moderation_of(&ids, &peer_info, backend);
                    } else if !ids.is_empty() {
                        self.delete_box = Some(self.delete_box_for(
                            ids,
                            &peer_info,
                            delete_box::is_bot_chat(bot_snapshot.as_ref()),
                            backend.current_unix_time().unwrap_or_else(|| {
                                i64::from(DEFAULT_SECTION_NOW_UNIX) + now_secs.floor() as i64
                            }),
                            backend,
                        ));
                    }
                }
                // Only a list of scheduled messages has it.
                TopBarEvent::SendSelectedNow => {}
                TopBarEvent::CancelSelection => {
                    self.inner.clear_selection();
                }
            }
        }

        let mut list_top = top_rect.bottom();
        // `Ui::PlainShadow` below the top bar and below each bar under it, over what follows.
        let mut shadows = vec![list_top];

        // 1b. Docked top AudioPlayerBar (standalone mode only; MainWidget renders one shared bar).
        if self.render_internal_audio_bar
            && self.inner.media_runtime().audio_player_bar().is_visible()
        {
            let player_rect = Rect::from_min_size(
                Pos2::new(rect.left(), list_top),
                Vec2::new(rect.width(), MEDIA_PLAYER_HEIGHT),
            );
            let mut bar_ev = None;
            ui.scope_builder(egui::UiBuilder::new().max_rect(player_rect), |ui| {
                bar_ev = self
                    .inner
                    .media_runtime_mut()
                    .show_top_audio_bar(ui, palette, now_ms);
            });
            if let Some(AudioPlayerBarEvent::ShowItem(full_id)) = bar_ev {
                let target_msg = MsgId(full_id.msg.0 as i32);
                self.inner
                    .jump_to_message(target_msg, backend, peer_info.summary.kind, now_ms);
            }
            list_top = player_rect.bottom();
            shadows.push(list_top);
        }

        // 3. Pinned messages bar (`history_view_pinned_bar.cpp`).
        let pinned = Arc::clone(Gated::get_or_read(
            &mut self.pinned_read,
            read_generation,
            || backend.pinned_messages(peer_id).into(),
        ));
        if !pinned.is_empty() {
            let pin_rect = Rect::from_min_size(
                Pos2::new(rect.left(), list_top),
                Vec2::new(rect.width(), PINNED_BAR_HEIGHT),
            );
            // `PeerData::canPinMessages` of the group the message is in.
            let can_unpin = peer_info.can_pin
                && !pinned[self.pinned_bar_index % pinned.len()]
                    .msg_id
                    .is_old_part();
            if let Some(pev) = paint_pinned_bar(
                ui,
                pin_rect,
                &pinned,
                self.pinned_bar_index,
                can_unpin,
                &colors,
            ) {
                match pev {
                    PinnedBarEvent::JumpAndCycle(target_id) => {
                        self.inner.jump_to_message(
                            target_id,
                            backend,
                            peer_info.summary.kind,
                            now_ms,
                        );
                        self.pinned_bar_index = (self.pinned_bar_index + 1) % pinned.len();
                    }
                    PinnedBarEvent::ShowAll => {
                        self.open_section(HistorySectionKind::Pinned {
                            peer_id,
                            topic_root_id: None,
                        });
                    }
                    PinnedBarEvent::Unpin(target_id) => {
                        let _ = backend.pin_message(peer_id, target_id, true);
                        if let Some(updated) = self
                            .inner
                            .messages()
                            .iter()
                            .find(|m| m.id == target_id)
                            .cloned()
                        {
                            let mut copy = updated;
                            copy.is_pinned = false;
                            self.inner.update_message_in_place(copy);
                        }
                        self.pinned_bar_index = 0;
                        self.show_toast("Message unpinned", now_secs);
                    }
                }
            }
            list_top = pin_rect.bottom();
            shadows.push(list_top);
        }

        // 4. Optional Contact Status bar (`history_view_contact_status.cpp`, WP-66 / WP-70).
        if let Some(ref banner) = peer_info.contact_status {
            let cs_rect = Rect::from_min_size(
                Pos2::new(rect.left(), list_top),
                Vec2::new(rect.width(), CONTACT_STATUS_HEIGHT),
            );
            let confirming_spam = self.contact_status_report_confirm_peer == Some(peer_id);
            if let Some(cev) =
                paint_contact_status_bar_with_confirm(ui, cs_rect, banner, confirming_spam, &colors)
            {
                match cev {
                    ContactStatusEvent::AddContact => {
                        self.contact_status_report_confirm_peer = None;
                        action = Some(HistoryAction::PeerMenu {
                            peer_id,
                            command: peer_menu::PeerMenuCommand::AddContact,
                        });
                    }
                    ContactStatusEvent::SharePhone => {
                        self.contact_status_report_confirm_peer = None;
                        match backend.accept_contact(peer_id) {
                            Ok(()) => {
                                self.show_toast(
                                    tg_lang::tr::lng_new_contact_share_done(
                                        &peer_info.summary.title,
                                    ),
                                    now_secs,
                                );
                            }
                            Err(err) => self.show_user_error(
                                tg_app_core::user_error::chat_silent(
                                    "contacts.acceptContact",
                                    &err,
                                ),
                                now_secs,
                            ),
                        }
                    }
                    ContactStatusEvent::ToggleBlock => {
                        self.contact_status_report_confirm_peer = None;
                        let told = match backend.toggle_block_peer(peer_id) {
                            Ok(_) => "Updated block status".to_owned(),
                            Err(err) => {
                                tg_app_core::user_error::refused_text("contacts.block", &err)
                            }
                        };
                        self.show_toast(told, now_secs);
                    }
                    ContactStatusEvent::ReportSpam => {
                        self.contact_status_report_confirm_peer = Some(peer_id);
                    }
                    ContactStatusEvent::ConfirmReportSpam => {
                        self.contact_status_report_confirm_peer = None;
                        match backend.report_spam(peer_id) {
                            Ok(_) => {
                                backend.dismiss_contact_status(peer_id);
                                self.show_toast(tg_lang::tr::lng_report_spam_done(), now_secs);
                            }
                            Err(err) => self.show_user_error(
                                tg_app_core::user_error::chat_silent("messages.reportSpam", &err),
                                now_secs,
                            ),
                        }
                    }
                    ContactStatusEvent::CancelReportSpam => {
                        self.contact_status_report_confirm_peer = None;
                    }
                    ContactStatusEvent::Dismiss => {
                        self.contact_status_report_confirm_peer = None;
                        let _ = backend.hide_peer_settings_bar(peer_id);
                        backend.dismiss_contact_status(peer_id);
                    }
                }
            }
            list_top = cs_rect.bottom();
            shadows.push(list_top);
        } else if self.contact_status_report_confirm_peer == Some(peer_id) {
            self.contact_status_report_confirm_peer = None;
        }

        // 4b. Whole-chat Translate Bar (`history_view_translate_bar.cpp`).
        let detected_lang = detect_chat_language(self.inner.messages());
        let peer_tr_disabled = backend.peer_translations_disabled(peer_id);
        let do_not_translate = backend.do_not_translate_languages();
        let target_lang = backend.target_translation_language();
        if self.translate_chats
            && backend.peer_translations_known(peer_id)
            && self
                .translate_bar
                .should_show(detected_lang, peer_tr_disabled, &do_not_translate)
        {
            let tr_rect = Rect::from_min_size(
                Pos2::new(rect.left(), list_top),
                Vec2::new(rect.width(), TRANSLATE_BAR_HEIGHT),
            );
            if let Some(tr_act) = self.translate_bar.show(
                ui,
                tr_rect,
                detected_lang,
                &target_lang,
                &do_not_translate,
                &colors,
            ) {
                match tr_act {
                    TranslateBarAction::TranslateChat(lang) => {
                        self.translate_chat(peer_id, lang, backend, now_secs);
                    }
                    TranslateBarAction::ShowOriginal => {
                        self.chat_translations += 1;
                        let ids: Vec<MsgId> = self
                            .inner
                            .messages()
                            .iter()
                            .filter(|m| m.extra.translated_text.is_some())
                            .map(|m| m.id)
                            .collect();
                        for mid in ids {
                            backend.clear_message_translation(peer_id, mid);
                            if let Some(mut copy) = self.find_loaded_message(mid).cloned() {
                                copy.extra.translated_text = None;
                                self.inner.update_message_in_place(copy);
                            }
                        }
                    }
                    TranslateBarAction::HideForPeer => {
                        if let Err(err) = backend.toggle_peer_translations(peer_id, true) {
                            self.show_user_error(
                                tg_app_core::user_error::chat_silent(
                                    "messages.togglePeerTranslations",
                                    &err,
                                ),
                                now_secs,
                            );
                        } else {
                            self.show_toast("Translation hidden for this chat", now_secs);
                        }
                    }
                    TranslateBarAction::AddDoNotTranslate(code) => {
                        let mut updated = do_not_translate.clone();
                        if !updated.iter().any(|l| l.eq_ignore_ascii_case(&code)) {
                            updated.push(code.clone());
                        }
                        backend.set_do_not_translate_languages(updated);
                        self.show_toast(
                            format!(
                                "Added {} to Do not translate",
                                crate::history::compose_extras::translation_language_name(&code)
                            ),
                            now_secs,
                        );
                    }
                    TranslateBarAction::RemoveDoNotTranslate(code) => {
                        let updated: Vec<String> = do_not_translate
                            .iter()
                            .filter(|l| !l.eq_ignore_ascii_case(&code))
                            .cloned()
                            .collect();
                        backend.set_do_not_translate_languages(updated);
                    }
                    TranslateBarAction::AboutCocoon => {
                        self.about_cocoon_box = Some(AboutCocoonBoxState::new());
                    }
                    TranslateBarAction::ChangeTargetLanguage(lang) => {
                        backend.set_target_translation_language(lang.clone());
                        if self.translate_bar.translated {
                            self.translate_chat(peer_id, lang, backend, now_secs);
                        }
                    }
                }
            }
            list_top = tr_rect.bottom();
            shadows.push(list_top);
        }

        // 4b. Channel/bot Sponsored Message banner (`data/components/sponsored_messages.cpp`).
        if matches!(peer_info.summary.kind, PeerKind::Channel)
            && let Some(ex) = backend.as_layer233_extras_mut()
            && !ex.is_sponsored_hidden()
            && let Ok(ads) = ex.get_sponsored_messages(peer_id, None)
            && let Some(ad) = ads.first().cloned()
        {
            if !ad.viewed {
                let _ = ex.view_sponsored_message(&ad.random_id);
            }
            let ad_rect = Rect::from_min_size(
                Pos2::new(rect.left(), list_top),
                Vec2::new(rect.width(), sponsored::SPONSORED_BANNER_HEIGHT),
            );
            if let Some(sev) =
                sponsored::paint_sponsored_banner(ui, ad_rect, &ad, self.is_premium, &colors)
            {
                match sev {
                    sponsored::SponsoredBannerAction::Click {
                        random_id,
                        url,
                        is_media,
                        is_fullscreen,
                    } => {
                        let _ = ex.click_sponsored_message(&random_id, is_media, is_fullscreen);
                        action = Some(HistoryAction::OpenLink(url));
                    }
                    sponsored::SponsoredBannerAction::OpenAbout => {
                        self.about_sponsored_box =
                            Some(sponsored::AboutSponsoredBoxState::new(self.is_premium));
                    }
                    sponsored::SponsoredBannerAction::OpenReport(random_id) => {
                        self.report_sponsored_box = Some(
                            sponsored::ReportSponsoredBoxState::asking(random_id.clone()),
                        );
                        self.report_ad(random_id, Vec::new(), backend, now_secs);
                    }
                    // `FillSponsored`: only Premium hides them.
                    sponsored::SponsoredBannerAction::HideAds if !self.is_premium => {
                        self.show_user_error(sponsored::premium_without_ads(), now_secs);
                    }
                    sponsored::SponsoredBannerAction::HideAds => {
                        if ex.set_sponsored_hidden(true).is_ok() {
                            self.show_toast("Sponsored messages hidden", now_secs);
                        }
                    }
                    sponsored::SponsoredBannerAction::Dismiss(random_id) => {
                        let _ = ex.report_sponsored_message(&random_id, b"-1");
                    }
                }
            }
            list_top = ad_rect.bottom();
            shadows.push(list_top);
        }
        // 4b. Optional Join Requests bar (`ui/chat/requests_bar.cpp`).
        if let Some(ref jr_summary) = backend.join_requests_bar(peer_id)
            && jr_summary.count > 0
        {
            let jr_rect = Rect::from_min_size(
                Pos2::new(rect.left(), list_top),
                Vec2::new(rect.width(), JOIN_REQUESTS_BAR_HEIGHT),
            );
            if paint_join_requests_bar(ui, jr_rect, jr_summary, &colors) {
                self.join_requests_box = Some(JoinRequestsBoxState::new(
                    peer_id,
                    matches!(peer_info.summary.kind, PeerKind::Group),
                ));
            }
            list_top = jr_rect.bottom();
            shadows.push(list_top);
        }
        // 4c. Optional Telegram Business chatbot pause/resume bar (`BusinessBotStatus`).
        if let Some(ref biz_bot) = backend.business_bot_bar(peer_id) {
            let biz_rect = Rect::from_min_size(
                Pos2::new(rect.left(), list_top),
                Vec2::new(rect.width(), BUSINESS_BOT_BAR_HEIGHT),
            );
            if let Some(ev) = paint_business_bot_bar(ui, biz_rect, biz_bot, &colors) {
                match ev {
                    BusinessBotBarEvent::Pause => {
                        match backend.toggle_business_bot_paused(peer_id, true) {
                            Ok(()) => {
                                self.show_toast(format!("Paused {}", biz_bot.bot_name), now_secs);
                            }
                            Err(err) => self.show_user_error(
                                tg_app_core::user_error::chat_silent(
                                    "account.toggleConnectedBotPaused",
                                    &err,
                                ),
                                now_secs,
                            ),
                        }
                    }
                    BusinessBotBarEvent::Resume => {
                        match backend.toggle_business_bot_paused(peer_id, false) {
                            Ok(()) => {
                                self.show_toast(format!("Resumed {}", biz_bot.bot_name), now_secs);
                            }
                            Err(err) => self.show_user_error(
                                tg_app_core::user_error::chat_silent(
                                    "account.toggleConnectedBotPaused",
                                    &err,
                                ),
                                now_secs,
                            ),
                        }
                    }
                    BusinessBotBarEvent::Remove => match backend.disable_business_bot(peer_id) {
                        Ok(()) => {
                            self.show_toast(format!("Disconnected {}", biz_bot.bot_name), now_secs);
                        }
                        Err(err) => self.show_user_error(
                            tg_app_core::user_error::chat_silent(
                                "account.disablePeerConnectedBot",
                                &err,
                            ),
                            now_secs,
                        ),
                    },
                    BusinessBotBarEvent::Manage(url) => {
                        action = Some(HistoryAction::OpenLink(url));
                    }
                }
            }
            list_top = biz_rect.bottom();
            shadows.push(list_top);
        }

        // 4d. Subsection tabs slider (`history_view_subsection_tabs.cpp`) for forums & Saved Messages.
        let mut content_bounds = Rect::from_min_max(
            Pos2::new(rect.left(), list_top),
            Pos2::new(rect.right(), rect.bottom()),
        );
        // Saved Messages has no subsection tabs: `SubsectionTabs::UsedFor` is only true for
        // monoforum admins and forum channels / bots (`PeerData::displaySubsectionTabs`).
        if matches!(peer_info.summary.kind, PeerKind::Group) {
            let topics = backend.forum_topics(peer_id);
            if !topics.is_empty() {
                let (remaining, tab_act) = self.subsection_tabs.show_for_forum(
                    ui,
                    content_bounds,
                    peer_id,
                    None,
                    &topics,
                    backend,
                    &colors,
                );
                content_bounds = remaining;
                if let Some(sa) = tab_act {
                    match sa {
                        HistorySectionAction::OpenSection(next) => self.active_section = Some(next),
                        HistorySectionAction::ViewAsMessages(_) => {}
                        HistorySectionAction::Toast(msg) => self.show_toast(msg, now_secs),
                        HistorySectionAction::OpenTopicMenu {
                            peer_id,
                            topic_root_id,
                        } => self.open_topic_menu(ui.ctx(), peer_id, topic_root_id),
                        HistorySectionAction::Back
                        | HistorySectionAction::JumpToMessage { .. }
                        | HistorySectionAction::Refused { .. }
                        | HistorySectionAction::CreateTopic { .. }
                        | HistorySectionAction::SaveTopic { .. }
                        | HistorySectionAction::ToggleTopicClosed { .. } => {}
                    }
                }
            }
        }

        // 5a. Bot chats with a pending `start` token or no history show the START bar in place of
        //     the composer and its keyboard (`HistoryWidget::isBotStart`).
        // Live sessions return a snapshot for every peer; only real bots get the bar.
        let is_bot_chat = bot_snapshot
            .as_ref()
            .is_some_and(|s| s.peer_kind == tg_bots::stand_in::PeerKind::Bot);
        // While the first page loads the history is not known to be empty: no START bar yet
        // (`HistoryWidget::isBotStart` checks `_history->isEmpty() && !lastMessage()`).
        let bot_start = peer_info.summary.can_send
            && is_bot_chat
            && (self.bot_start_tokens.contains_key(&peer_id)
                || (self.inner.messages().is_empty() && !self.inner.first_page_missing()));
        self.bot_start_shown = bot_start;

        // 5. Compute bottom reply keyboard & compose controls heights & rects.
        let reply_kb_h = if peer_info.summary.can_send && !bot_start {
            self.reply_keyboard
                .desired_height(ui, content_bounds.width())
        } else {
            0.0
        };
        let reply_kb_rect = Rect::from_min_size(
            Pos2::new(content_bounds.left(), content_bounds.bottom() - reply_kb_h),
            Vec2::new(content_bounds.width(), reply_kb_h),
        );
        let compose_h = if self.search_open {
            compose_search::SEARCH_BOTTOM_BAR_HEIGHT
        } else if bot_start {
            BOT_START_BAR_HEIGHT
        } else {
            self.compose
                .desired_height(content_bounds.width(), peer_info.summary.can_send)
        };
        let compose_rect = Rect::from_min_size(
            Pos2::new(content_bounds.left(), reply_kb_rect.top() - compose_h),
            Vec2::new(content_bounds.width(), compose_h),
        );
        self.last_compose_rect = compose_rect;

        // 5b. Active outgoing media uploads progress bar docked directly above the compose controls.
        let pending_uploads: Vec<_> = backend
            .pending_media_uploads(peer_id)
            .into_iter()
            // A message shows the progress of its own file, with the cancel cross.
            .filter(|u| !u.cancelled && (u.failed || u.msg_id.is_none()))
            .collect();
        let shown_uploads_count = pending_uploads.len().min(3);
        let uploads_h = shown_uploads_count as f32 * UPLOAD_PROGRESS_ROW_HEIGHT;
        let uploads_rect = Rect::from_min_size(
            Pos2::new(content_bounds.left(), compose_rect.top() - uploads_h),
            Vec2::new(content_bounds.width(), uploads_h),
        );
        if shown_uploads_count > 0 {
            if let Some(cancel_id) = paint_upload_progress_bar(
                ui,
                uploads_rect,
                &pending_uploads[..shown_uploads_count],
                &colors,
            ) && backend.cancel_media_upload(cancel_id)
            {
                self.show_toast("Upload cancelled", now_secs);
            }
            if pending_uploads.iter().any(|u| !u.failed) {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(120));
            }
        }

        // 5c. Optional "Stop generating" bar above the uploads bar when a stoppable streamed bot draft is active.
        let has_stoppable_draft = backend.has_stoppable_streamed_draft(peer_id, None);
        let stop_draft_bar_h = if has_stoppable_draft {
            streamed_drafts::STOP_STREAMED_DRAFT_BAR_HEIGHT
        } else {
            0.0
        };
        let stop_draft_rect = Rect::from_min_size(
            Pos2::new(content_bounds.left(), uploads_rect.top() - stop_draft_bar_h),
            Vec2::new(content_bounds.width(), stop_draft_bar_h),
        );
        if has_stoppable_draft
            && streamed_drafts::paint_stop_streamed_draft_bar(ui, stop_draft_rect, &colors)
        {
            match backend.stop_streamed_draft(peer_id, None) {
                Ok(true) => {
                    self.show_toast("Stopped bot response", now_secs);
                }
                Ok(false) => {}
                Err(err) => self.show_toast(
                    tg_app_core::user_error::toast_error("history", &err),
                    now_secs,
                ),
            }
        }

        let is_broadcast_channel = peer_info.summary.kind == PeerKind::Channel;

        // 6. Scrollable virtualized message list between header bars and the stop/upload/compose controls.
        let list_rect = Rect::from_min_max(
            content_bounds.min,
            Pos2::new(
                content_bounds.right(),
                stop_draft_rect.top().max(content_bounds.top() + 40.0),
            ),
        );
        self.inner.set_send_flight_row(
            self.send_flight
                .as_ref()
                .and_then(|flight| flight.row(peer_id, now_secs)),
        );
        self.finish_pending_dissolve(ui.ctx(), peer_id, peer_info.summary.kind, list_rect);
        // The messages, not the bars, take the theme of the chat.
        let chat_palette =
            tg_app_settings::themes::chat_look::chat_palette(ui.ctx(), peer_id.0, colors.is_night);
        let chat_palette = chat_palette.as_ref().unwrap_or(palette);
        let inner_events = self.inner.show_with_bots(
            ui,
            list_rect,
            &peer_info,
            is_chat_wide,
            &self.search_query,
            &crate::history::look::history_colors(chat_palette),
            chat_palette,
            bot_snapshot.as_ref().map(|s| s.bot_id),
            bot_snapshot.as_ref().is_some_and(|s| s.bot_verified),
            backend,
        );
        for top in shadows {
            look::paint_shadow_line(ui.painter(), rect.left(), rect.right(), top, &colors);
        }
        if self.inner.first_page_missing() {
            let failed = !self.inner.is_loading_peer();
            self.first_page.show(ui, list_rect, failed, &colors);
        } else {
            self.first_page.is_here();
        }
        self.request_dissolve_snapshot(ui.ctx());
        let flight_row = self.inner.take_send_flight_row();
        if let Some(flight) = self.send_flight.as_mut()
            && !flight.after_list(
                ui.ctx(),
                ui.layer_id(),
                flight_row,
                colors.text_fg,
                now_secs,
            )
        {
            self.send_flight = None;
        }
        if let Some(inner_act) = self.handle_inner_events(
            ui.ctx(),
            inner_events,
            peer_id,
            &peer_info,
            bot_snapshot.as_ref(),
            backend,
            now_secs,
            now_ms_u64,
        ) {
            action = Some(inner_act);
        }

        // 6b. Empty bot chat info header ("What can this bot do?" + START button).
        if self.inner.messages().is_empty()
            && !self.inner.first_page_missing()
            && is_bot_chat
            && let Some(snap) = bot_snapshot
        {
            let info_ev = ui
                .scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
                    ui.add_space(((list_rect.height() - 360.0) * 0.5).max(16.0));
                    show_bot_info_header(
                        ui,
                        &snap.bot_name,
                        &snap.bot_username,
                        &snap.bot_info,
                        palette,
                    )
                })
                .inner;
            if let Some(ev) = info_ev {
                match ev {
                    BotInfoHeaderEvent::StartBot => {
                        let req = SendMessageRequest {
                            text: tg_text::TextWithEntities::simple("/start"),
                            reply_to: None,
                            silent: false,
                        };
                        if backend.send_message(peer_id, req).is_ok() {
                            self.reload_active_peer(backend);
                            self.sync_reply_keyboard_from_loaded(peer_id, backend);
                            self.show_toast(format!("Sent /start to {}", snap.bot_name), now_secs);
                            action = Some(HistoryAction::SendMessage {
                                peer_id,
                                text: "/start".to_owned(),
                            });
                        }
                    }
                    BotInfoHeaderEvent::OpenPrivacyPolicy(act) => match act {
                        PrivacyPolicyAction::OpenUrl(url) => {
                            self.show_toast(format!("Opening privacy policy: {url}"), now_secs);
                            action = Some(HistoryAction::OpenLink(url));
                        }
                        PrivacyPolicyAction::SendPrivacyCommand(cmd) => {
                            let req = SendMessageRequest {
                                text: tg_text::TextWithEntities::simple(cmd.clone()),
                                reply_to: None,
                                silent: false,
                            };
                            if let Ok(sent) = backend.send_message(peer_id, req) {
                                self.inner.append_message(sent, peer_info.summary.kind);
                            }
                            self.show_toast(format!("Sent {cmd}"), now_secs);
                        }
                        PrivacyPolicyAction::OpenDefaultTelegramPolicy => {
                            self.show_toast("Opening Telegram Bot Privacy Policy", now_secs);
                            action = Some(HistoryAction::OpenLink(
                                "https://telegram.org/privacy-tpa".to_owned(),
                            ));
                        }
                    },
                    BotInfoHeaderEvent::OpenMainApp => {
                        self.show_toast(
                            format!("Launching {} Mini App...", snap.bot_name),
                            now_secs,
                        );
                        action = Some(HistoryAction::OpenMiniApp {
                            bot_id: PeerId::from_user(snap.bot_id.0),
                            url: None,
                            start_param: None,
                            confirm_open: false,
                            origin: MiniAppOrigin::default(),
                        });
                    }
                }
            }
        }

        // 7. Floating scroll-to-bottom button with unread badge.
        let show_scroll_btn = self.inner.show_scroll_down_button();
        if show_scroll_btn
            && paint_scroll_to_bottom_button(ui, list_rect, self.inner.unread_count(), &colors)
        {
            // `CornerButtons::downClick`: back to the message whose reply was clicked, else to the end.
            let goes_to_end = ui.input(|i| i.modifiers.command);
            let back_to = self.inner.reply_return().filter(|_| !goes_to_end);
            if let Some(from) = back_to {
                self.inner
                    .jump_to_message(from, backend, peer_info.summary.kind, now_ms);
            } else {
                self.scroll_down_clicked(backend, peer_info.summary.kind, now_ms);
            }
            if back_to.is_none()
                && let Some(last) = self.inner.messages().last()
            {
                backend.mark_history_read(peer_id, last.id);
            }
        }

        // 7a. Floating unread `@` mention, heart reaction, and poll-vote jump FABs
        //     (`history_unread_things.{h,cpp}`, `history_widget.cpp`).
        let unread_scope =
            tg_app_core::core_types::dto::engagement::UnreadThingsScope::history(peer_id);
        let unread_counts = backend.unread_things_counts(unread_scope);
        if let Some(unread_ev) = self.unread_things.show(
            ui,
            list_rect,
            unread_scope,
            show_scroll_btn,
            backend,
            &colors,
            self.inner.reduced_motion(),
        ) {
            match unread_ev {
                unread_things::UnreadThingsEvent::JumpTo { msg_id, .. } => {
                    self.inner
                        .jump_to_message(msg_id, backend, peer_info.summary.kind, now_ms);
                }
                unread_things::UnreadThingsEvent::MarkAllRead { kind } => {
                    let msg = match kind {
                        tg_app_core::core_types::dto::engagement::UnreadThingsKind::Mentions => {
                            "All mentions marked as read"
                        }
                        tg_app_core::core_types::dto::engagement::UnreadThingsKind::Reactions => {
                            "All reactions marked as read"
                        }
                        tg_app_core::core_types::dto::engagement::UnreadThingsKind::PollVotes => {
                            "All poll votes marked as read"
                        }
                    };
                    self.show_toast(msg, now_secs);
                }
            }
        }

        // 7a2. Broadcast channel pull to the next unread channel: the gesture and its indicator
        //      (`history_view_pull_to_next_channel.cpp`). The hint is painted over the bottom
        //      bar, after the bar itself.
        if is_broadcast_channel {
            if let Some(next_peer_id) = self.pull_next_channel.show(
                ui,
                list_rect,
                self.inner.is_at_history_bottom(),
                self.next_unread_channel.as_ref(),
                &colors,
                self.inner.reduced_motion(),
            ) {
                action = Some(HistoryAction::OpenNextUnreadChannel(next_peer_id));
            }
        } else {
            self.pull_next_channel.reset();
        }
        // The stretch lifts the messages on the next frame, clearing room for the indicator.
        self.inner
            .set_bottom_stretch(self.pull_next_channel.content_shift(now_secs));

        // 7b. Floating compose-stash corner button & Ctrl+S shortcut (`history_view_compose_stash`).
        let stash_key = compose_stash::ComposeStashKey::main(peer_id);
        let ctrl_s_pressed = peer_info.summary.can_send
            && !self.search_open
            && self.attach_box.is_none()
            && ui.ctx().input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::S,
                ))
            });
        if std::mem::take(&mut self.stash_requested) || ctrl_s_pressed {
            let _ = self.exchange_compose_stash(peer_id, backend, now_secs);
        }
        let stash_bottom_offset = unread_things::HistoryUnreadThingsWidget::stack_top_offset(
            show_scroll_btn,
            unread_counts,
        );
        if peer_info.summary.can_send
            && let Some(stashed) = backend.compose_stash(stash_key)
            && let Some(stash_act) = compose_stash::paint_stash_corner_button_at_offset(
                ui,
                list_rect,
                stash_bottom_offset,
                &stashed,
                &mut self.stash_menu_open,
                &colors,
            )
        {
            match stash_act {
                compose_stash::StashMenuAction::Exchange => {
                    let _ = self.exchange_compose_stash(peer_id, backend, now_secs);
                }
                compose_stash::StashMenuAction::Delete => {
                    backend.set_compose_stash(stash_key, None);
                    self.stashed_work.remove(&peer_id);
                    self.show_toast("Stashed draft deleted", now_secs);
                }
                compose_stash::StashMenuAction::Send
                | compose_stash::StashMenuAction::SendSilent => {
                    if self
                        .stashed_work
                        .get(&peer_id)
                        .is_some_and(|work| stashed.has_files() && work.is_needed())
                    {
                        // Edited files go through the box, which knows the edits.
                        let _ = self.exchange_compose_stash(peer_id, backend, now_secs);
                        self.show_toast("Check the files and press Send.", now_secs);
                    } else {
                        let silent =
                            matches!(stash_act, compose_stash::StashMenuAction::SendSilent);
                        let left = self.send_compose_stash(
                            peer_id, &peer_info, stashed, silent, backend, now_secs,
                        );
                        backend.set_compose_stash(stash_key, left);
                    }
                }
                compose_stash::StashMenuAction::Schedule => {
                    let _ = self.exchange_compose_stash(peer_id, backend, now_secs);
                    let now_u = backend
                        .current_unix_time()
                        .unwrap_or(i64::from(DEFAULT_SECTION_NOW_UNIX))
                        as i32;
                    let can_online = matches!(peer_info.summary.kind, PeerKind::User)
                        && !peer_info.summary.is_saved_messages;
                    let mode = if peer_info.summary.is_saved_messages {
                        ScheduleBoxMode::SetReminder
                    } else {
                        ScheduleBoxMode::ScheduleMessage
                    };
                    self.schedule_box = Some(ScheduleBoxState::new(
                        mode,
                        now_u,
                        can_online,
                        peer_info.summary.title.clone(),
                    ));
                }
            }
        }

        // 8. Compose controls (`history_view_compose_controls.cpp`) with full extras.
        let send_as_peers = backend.send_as_peers(peer_id);
        let slow_mode = backend.slow_mode_state(peer_id);
        let now_unix_i64 = backend
            .current_unix_time()
            .unwrap_or_else(|| i64::from(DEFAULT_SECTION_NOW_UNIX) + now_secs.floor() as i64);
        let slow_remaining = slow_mode.remaining_secs(now_unix_i64);
        let can_send_when_online = matches!(peer_info.summary.kind, PeerKind::User)
            && !peer_info.summary.is_saved_messages;

        // Sync Business quick replies for private-chat `/` autocomplete.
        if let Some((enabled, ref shortcuts)) = self.business_quick_replies_override {
            self.compose
                .set_business_quick_replies(enabled, shortcuts.clone());
        } else if let Some(shortcuts) = backend.business_quick_replies() {
            self.compose
                .set_business_quick_replies(!shortcuts.is_empty(), shortcuts);
        } else {
            let (is_business, shortcuts) = AppBusinessHost::quick_replies_snapshot(ui.ctx());
            self.compose
                .set_business_quick_replies(is_business, shortcuts);
        }

        let compose_placeholder = self
            .reply_keyboard
            .placeholder()
            .unwrap_or_else(|| strings.write_message_placeholder())
            .to_owned();
        let bot_chrome = ComposeBotChrome {
            menu_button: bot_snapshot.as_ref().map(|s| &s.bot_info.menu_button),
            has_bot_commands: !bot_commands.is_empty(),
            commands_popup_open: self.bot_commands_open,
            has_reply_keyboard: self.reply_keyboard.has_markup(),
            reply_keyboard_visible: self.reply_keyboard.is_shown(),
            use_bot_attach_menu: has_bots_backend,
            bot_attach_open: self.bot_attach_open,
            use_rich_inline_results: has_bots_backend,
            palette,
        };
        self.field_shown = !self.search_open && !bot_start && peer_info.summary.can_send;
        if self.search_open {
            self.settle_search_focus(ui.ctx());
        } else {
            let usable = self.field_shown && !self.shows_article_draft(peer_id, backend, now_secs);
            self.settle_focus(ui, field, usable);
            if self.take_attach_key() && usable {
                let files_for = FilePlace::chat(peer_id);
                self.attach_pressed(files_for, None, &*backend, ui.ctx(), now_secs);
            }
        }
        let compose_events = if self.search_open {
            let members = || backend.chat_mention_candidates(peer_id);
            let can_choose_from =
                matches!(peer_info.summary.kind, PeerKind::Group | PeerKind::Channel);
            let search_ev = self.compose_search.show_bottom_bar(
                ui,
                compose_rect,
                &colors,
                can_choose_from,
                &members,
                backend,
                peer_id,
                now_secs,
            );
            let polled = self.compose_search.poll(now_secs, backend, peer_id);
            if self.search_open {
                // Matches are shown by jumping to and highlighting them (`ComposeSearch`
                // activations); the list gets no row tint for the query.
                self.search_query.clear();
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(150));
            }
            for ev in [search_ev, polled].into_iter().flatten() {
                match ev {
                    compose_search::ComposeSearchEvent::Jump(target) => {
                        self.inner
                            .jump_to_message(target, backend, peer_info.summary.kind, now_ms);
                    }
                    compose_search::ComposeSearchEvent::ShowCalendar => {
                        let now_unix = backend
                            .current_unix_time()
                            .unwrap_or(i64::from(DEFAULT_SECTION_NOW_UNIX))
                            as i32;
                        self.calendar_box = Some(CalendarBoxState::new(
                            peer_id,
                            peer_info.summary.title.clone(),
                            now_unix,
                        ));
                    }
                    compose_search::ComposeSearchEvent::Close => {
                        self.close_chat_search();
                    }
                }
            }
            Vec::new()
        } else if bot_start {
            if paint_bot_start_bar(ui, compose_rect, &colors)
                && let Some(text) = self.send_bot_start(peer_id, backend, now_secs)
            {
                action = Some(HistoryAction::SendMessage { peer_id, text });
            }
            Vec::new()
        } else if peer_info.summary.can_send && self.shows_article_draft(peer_id, backend, now_secs)
        {
            self.show_article_draft(
                ui,
                compose_rect,
                peer_id,
                peer_info.summary.kind,
                &colors,
                backend,
                now_secs,
            );
            Vec::new()
        } else {
            self.compose.show_extended_with_bots(
                ui,
                compose_rect,
                peer_id,
                peer_info.summary.can_send,
                peer_info.summary.muted,
                &compose_placeholder,
                &colors,
                backend,
                slow_remaining,
                &send_as_peers,
                can_send_when_online,
                Some(bot_chrome),
            )
        };
        // Pressed while something else covers the field: it must not wait for the next chat.
        self.compose.pending_shortcut = None;
        if (self.search_open || bot_start || !peer_info.summary.can_send)
            && self.compose.is_recording()
        {
            self.pause_recording();
        }
        if is_broadcast_channel {
            // `PullToNextChannel::HintOverlay` covers everything below the list.
            let below_list = Rect::from_min_max(
                Pos2::new(content_bounds.left(), list_rect.bottom()),
                content_bounds.right_bottom(),
            );
            self.pull_next_channel.paint_hint(ui, below_list, &colors);
        }
        if self.compose.text != self.last_compose_text_for_hint {
            self.last_compose_text_for_hint = self.compose.text.clone();
            // The field cleared by a send / edit / forward is not a user cut
            // (`trackChange(false)`): re-sending the same text must not show the hint.
            let user_driven = !(self.compose.text.is_empty() && !compose_events.is_empty());
            if let Some(tip) = self.stash_hint.track_change(
                &self.compose.text,
                user_driven,
                peer_info.summary.can_send,
                now_ms_u64,
            ) {
                self.show_toast(tip, now_secs);
            }
        }
        let handled = self.handle_compose_events(
            ui,
            compose_events,
            &peer_info,
            bot_snapshot.as_ref(),
            backend,
            now_secs,
        );
        action = handled.or(action);

        // 8a. Reply keyboard drawer below the compose bar (`chat_helpers/bot_keyboard.cpp`).
        if peer_info.summary.can_send && self.reply_keyboard.is_shown() && reply_kb_h > 0.0 {
            ui.painter()
                .rect_filled(reply_kb_rect, CornerRadius::ZERO, colors.bar_bg);
            let reply_act = ui
                .scope_builder(egui::UiBuilder::new().max_rect(reply_kb_rect), |ui| {
                    self.reply_keyboard.show(
                        ui,
                        bot_snapshot.as_ref().map(|s| s.bot_id),
                        None,
                        palette,
                    )
                })
                .inner;
            if let Some(act) = reply_act
                && let Some(r_act) = self.handle_reply_keyboard_activation(
                    act,
                    peer_id,
                    &peer_info,
                    bot_snapshot.as_ref(),
                    backend,
                    now_secs,
                )
            {
                action = Some(r_act);
            }
        }

        // 8a-ii. Floating bot popups above the compose bar: `@botname query` inline results,
        // `/` commands popup, and attach-menu bots popup.
        if peer_info.summary.can_send
            && let Some(pop_act) = self.show_bot_popups(
                ui,
                list_rect,
                compose_rect,
                peer_id,
                &peer_info,
                bot_peer_id,
                bot_peer_kind,
                bot_snapshot.as_ref(),
                bot_commands,
                backend,
                palette,
                now_secs,
                now_ms_u64,
            )
        {
            action = Some(pop_act);
        }

        // 8c. Inline Self-Forwards Tagger (`history_view_self_forwards_tagger.cpp`).
        if self.self_forwards_tagger.is_visible() {
            if !self.self_forwards_tagger.has_loaded_default_tags()
                && let Some(ch) = backend.as_chat_helpers_backend()
                && let Ok(res) = ch.default_tag_reactions(false)
            {
                self.self_forwards_tagger
                    .seed_default_tag_reactions(&res.reactions);
            }
            let saved_tags = backend.saved_reaction_tags(None);
            if let Some(tag_act) =
                self.self_forwards_tagger
                    .show(ui, list_rect, &saved_tags, now_secs, &colors)
            {
                match tag_act {
                    SelfForwardsTaggerAction::ApplyTag {
                        saved_peer_id,
                        msg_ids,
                        emoji,
                    } => {
                        for mid in msg_ids {
                            if let Ok(updated) = backend.toggle_reaction(saved_peer_id, mid, &emoji)
                                && saved_peer_id == peer_id
                                && let Some(mut copy) = self.find_loaded_message(mid).cloned()
                            {
                                copy.reactions = updated;
                                self.inner.update_message_in_place(copy);
                            }
                        }
                        self.self_forwards_tagger
                            .show_tagged(saved_peer_id, emoji, now_secs);
                    }
                    SelfForwardsTaggerAction::RenameTag { emoji, title } => {
                        match backend.update_saved_reaction_tag(&emoji, title.as_deref()) {
                            Ok(_) => {
                                self.show_toast(format!("Updated tag label for {emoji}"), now_secs);
                            }
                            Err(err) => self.show_user_error(
                                tg_app_core::user_error::chat_silent(
                                    "messages.updateSavedReactionTag",
                                    &err,
                                ),
                                now_secs,
                            ),
                        }
                    }
                    SelfForwardsTaggerAction::OpenSavedMessages(saved_peer_id) => {
                        self.active_section = Some(HistorySectionKind::SavedSublists {
                            peer_id: saved_peer_id,
                        });
                    }
                    SelfForwardsTaggerAction::OpenFoldersForPeer(_) => {
                        action = Some(HistoryAction::OpenLink("tg://settings/folders".to_owned()));
                    }
                }
            }
        }

        // 8b. Active `tg-lottie` reaction bursts, message effects, decorative Thanos / Fly effects & reactions picker.
        self.last_list_rect = list_rect;
        // Detect newly received messages with `effect_id` and trigger Lottie playback once per message.
        let new_effects =
            take_new_effect_messages(&mut self.effect_watermark, peer_id, self.inner.messages());
        self.play_effects(new_effects, &*backend, now_secs);
        self.show_effects_and_picker(ui, list_rect, peer_id, &colors, backend, now_secs);

        // 8c. Compose, message-action, and bot modal boxes.
        if let Some(modal_act) =
            self.show_active_modals(ui, peer_id, &peer_info, backend, now_secs, palette, &colors)
        {
            action = Some(modal_act);
        }
        if let Some(modal_act) = self.show_bot_boxes(ui, rect, peer_id, backend, palette, now_secs)
        {
            action = Some(modal_act);
        }

        // The menu of a tab, over all messages of the group.
        if let Some(menu) = self.show_topic_menu(ui.ctx(), backend, &colors, now_secs) {
            action = Some(menu);
        }

        // 9. Ephemeral floating status toast inside the chat column.
        self.paint_status_toast(ui, list_rect, now_secs);

        action
    }

    /// What bots ask and answer: their boxes, and a place that is on its way to one.
    fn show_bot_boxes(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
        palette: &Palette,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        if self.poll_bot_location_share(backend, now_secs).is_none()
            && self.bot_location_pending.is_some()
        {
            ui.ctx().request_repaint_after(
                tg_app_core::core_types::platform_call::PLATFORM_CALL_REPAINT_INTERVAL,
            );
        }
        self.show_bot_modal(ui, rect, peer_id, backend, palette, now_secs)
    }

    /// The reaction `key` was put on `msg_id`: it flies from `from` (the menu) to its button, once
    /// the list has painted it. Without `from` it only shines at the button
    /// (`Message::animateReaction`).
    fn fly_reaction(&mut self, msg_id: MsgId, key: String, from: Option<Pos2>, now_secs: f64) {
        self.list_mut()
            .look_for_reaction(Some((msg_id, key.clone())));
        self.reaction_flight = Some(ReactionFlight {
            msg_id,
            key,
            from,
            since: now_secs,
        });
    }

    /// Where the last reaction in the air started and where it lands (tests only).
    #[cfg(test)]
    pub(crate) fn reaction_flight_path(&self) -> Option<(Rect, Rect)> {
        self.fly_effects.last_reaction_path()
    }

    fn start_reaction_flight(&mut self, tint: egui::Color32, now_secs: f64) {
        let Some(flight) = &self.reaction_flight else {
            return;
        };
        let Some(button) = self.list().found_reaction() else {
            // The message went off screen, or another chat was opened.
            if now_secs - flight.since > 1.0 {
                self.reaction_flight = None;
                self.list_mut().look_for_reaction(None);
            }
            return;
        };
        let Some(flight) = self.reaction_flight.take() else {
            return;
        };
        self.list_mut().look_for_reaction(None);
        // The picture stands at the left of the button, the number behind it.
        let side = button.height().min(20.0);
        let picture = Pos2::new(button.left() + button.height() * 0.5, button.center().y);
        let target = Rect::from_center_size(picture, Vec2::splat(side));
        let mut lands_at = now_secs;
        if let Some(from) = flight.from {
            let from = Rect::from_center_size(from, Vec2::splat(26.0));
            let mut args = tg_ui::effects::ReactionFlyArgs::new(flight.key.clone(), from, target);
            args.tint = tint;
            let duration = f64::from(tg_ui::effects::fly::REACTION_FLY_DURATION_MS) / 1000.0;
            if self
                .fly_effects
                .push_reaction_fly(args, now_secs, self.fly_policy())
            {
                lands_at += duration;
            }
        }
        self.reactions_picker
            .trigger_burst(flight.msg_id, &flight.key, target, lands_at);
    }

    /// Reaction bursts, message effects, dust of deleted messages and the reactions picker, above
    /// the list in `list_rect`.
    fn show_effects_and_picker(
        &mut self,
        ui: &mut Ui,
        list_rect: Rect,
        peer_id: PeerId,
        colors: &HistoryColors,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let thanos_pol = self.thanos_policy();
        let fly_pol = self.fly_policy();
        self.start_reaction_flight(colors.accent, now_secs);
        self.thanos_effect.paint(ui, now_secs, thanos_pol);
        self.fly_effects.paint(ui, now_secs, fly_pol);
        self.reactions_picker
            .paint_active_bursts(ui, list_rect, now_secs);
        self.compose
            .effects
            .paint_active_effects(ui, list_rect, now_secs);
        let available_reacts = if self.reactions_picker.target_msg_id.is_some() {
            backend.available_reactions()
        } else {
            Vec::new()
        };
        let default_react = if self.reactions_picker.target_msg_id.is_some() {
            backend.default_reaction()
        } else {
            String::new()
        };
        if let Some(pick_act) = self.reactions_picker.show_with_catalog(
            ui,
            now_secs,
            &available_reacts,
            &default_react,
            colors,
        ) {
            match pick_act {
                ReactionsPickerAction::Pick(mid, emoji) => {
                    if let Ok(updated) = backend.toggle_reaction(peer_id, mid, &emoji)
                        && let Some(mut copy) = self.find_loaded_message(mid).cloned()
                    {
                        copy.reactions = updated;
                        let from = ui.ctx().pointer_latest_pos();
                        let from = from.unwrap_or(self.reactions_picker.anchor_pos);
                        let added = copy.reactions.iter().any(|r| r.chosen && r.emoji == emoji);
                        self.list_mut().update_message_in_place(copy);
                        if added {
                            self.fly_reaction(mid, emoji, Some(from), now_secs);
                        }
                    }
                }
                ReactionsPickerAction::SetDefault(emoji) => {
                    match backend.set_default_reaction(&emoji) {
                        Ok(()) => {
                            self.show_toast(format!("Default reaction set to {emoji}"), now_secs);
                        }
                        Err(err) => self.show_user_error(
                            tg_app_core::user_error::chat_silent(
                                "messages.setDefaultReaction",
                                &err,
                            ),
                            now_secs,
                        ),
                    }
                }
            }
        }
    }

    fn reset_bot_state_for_peer(&mut self, peer_id: PeerId, backend: &dyn HistoryBackend) {
        self.reply_keyboard.clear();
        self.inline_results.visible = false;
        self.bot_commands_open = false;
        self.bot_commands_opened_by_slash = false;
        self.bot_commands_dismissed_for = None;
        self.bot_attach_open = false;
        self.bot_modal = None;
        self.join_requests_box = None;
        self.pending_game_url_bot = None;
        // Buttons just pressed still go out: they know their chat.
        self.last_inline_compose_text.clear();
        self.compose.bot_popup_active = false;
        self.sync_reply_keyboard_from_loaded(peer_id, backend);
    }

    /// START bar click (`HistoryWidget::sendBotStartCommand`): a pending `start` token goes out
    /// with `messages.startBot`, otherwise a plain `/start` message is sent.
    fn send_bot_start(
        &mut self,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<String> {
        let sent = match self.bot_start_tokens.remove(&peer_id) {
            Some(token) if !token.is_empty() => match backend.as_bots_backend_mut() {
                Some(bots) => {
                    let params = tg_bots::protocol::StartBotParams::for_private_chat(
                        tg_bots::stand_in::UserId(peer_id.bare()),
                        token,
                        0,
                    );
                    bots.start_bot(&params).map(|_| ())
                }
                None => Err("Bots are not available in this session".to_owned()),
            },
            _ => backend
                .send_message(
                    peer_id,
                    SendMessageRequest {
                        text: tg_text::TextWithEntities::simple("/start"),
                        reply_to: None,
                        silent: false,
                    },
                )
                .map(|_| ()),
        };
        match sent {
            Ok(()) => {
                self.reload_active_peer(backend);
                self.sync_reply_keyboard_from_loaded(peer_id, backend);
                Some("/start".to_owned())
            }
            Err(err) => {
                self.show_toast(
                    tg_app_core::user_error::toast_error("history", &err),
                    now_secs,
                );
                None
            }
        }
    }

    fn sync_reply_keyboard_from_loaded(&mut self, peer_id: PeerId, backend: &dyn HistoryBackend) {
        // The buttons of the old group are gone with it (`History::lastKeyboardId`).
        let shown = self.inner.messages().iter().rev();
        let shown = shown.filter(|m| !self.is_dissolving(peer_id, m.id));
        let from_msgs = shown.take_while(|m| !m.id.is_old_part()).find_map(|m| {
            m.extra
                .reply_markup
                .as_ref()
                .filter(|rm| rm.defines_reply_keyboard() || rm.is_remove_keyboard())
                .map(|rm| {
                    (
                        to_bot_full(FullMsgId {
                            peer: peer_id,
                            msg: m.id,
                        }),
                        rm.clone(),
                    )
                })
        });
        if let Some((mid, markup)) = from_msgs {
            self.reply_keyboard
                .update_markup(Some(mid), Some(&markup), true);
            return;
        }
        if let Some(bots_be) = backend.as_bots_backend()
            && let Some((mid, markup)) =
                bots_be.active_reply_keyboard_for_peer(to_bot_peer(peer_id))
        {
            self.reply_keyboard
                .update_markup(Some(mid), Some(&markup), true);
        }
    }

    fn tick_pending_bot_callbacks(
        &mut self,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
        now_ms_u64: u64,
    ) -> Option<HistoryAction> {
        let answered = self.take_bot_answers(backend, now_secs);
        if answered.is_some() || self.pending_callbacks.is_empty() {
            return answered;
        }
        let mut remaining = Vec::new();
        let mut ready = Vec::new();
        for item in self.pending_callbacks.drain(..) {
            if now_ms_u64 >= item.deliver_at_ms {
                ready.push(item);
            } else {
                remaining.push(item);
            }
        }
        self.pending_callbacks = remaining;

        let mut out_action = None;
        for item in ready {
            let request = BotRequest::Callback(item.request.clone());
            let act = self.ask_bot(request, WaitsFor::Callback(item), backend, now_secs);
            out_action = act.or(out_action);
        }
        out_action
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_bot_callback_answer(
        &mut self,
        request: &CallbackQueryRequest,
        answer: &tg_bots::callback::CallbackAnswerInput,
        bot_id: PeerId,
        bot_name: &str,
        bot_verified: bool,
        bot_trusted_for_game: bool,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let trusted_for_game = bot_trusted_for_game || self.trusted_game_bots.contains(&bot_id);
        match handle_callback_answer(
            request.is_game,
            request.requires_password,
            bot_verified,
            trusted_for_game,
            answer,
        ) {
            CallbackAnswerAction::ShowAlert { message } => {
                self.bot_modal = Some(BotModalBox::CallbackAlert {
                    bot_name: bot_name.to_owned(),
                    message,
                });
                None
            }
            CallbackAnswerAction::ShowToast { message, .. } => {
                self.show_toast(message, now_secs);
                None
            }
            CallbackAnswerAction::OpenUrl { url } => {
                self.show_toast(format!("Opening {url}"), now_secs);
                Some(HistoryAction::OpenLink(url))
            }
            CallbackAnswerAction::OpenGameUrl {
                url,
                is_local_link,
                require_confirmation,
                ..
            } => {
                if is_local_link {
                    self.show_toast(format!("Opening {url}"), now_secs);
                    Some(HistoryAction::OpenLink(url))
                } else if require_confirmation {
                    self.pending_game_url_bot = Some(bot_id);
                    self.bot_modal = Some(BotModalBox::UrlConfirm {
                        url,
                        bot_name: bot_name.to_owned(),
                    });
                    None
                } else {
                    self.show_toast(format!("Launching game: {url}"), now_secs);
                    Some(HistoryAction::OpenMiniApp {
                        bot_id,
                        url: Some(url),
                        start_param: None,
                        confirm_open: false,
                        origin: MiniAppOrigin::in_chat(
                            MiniAppSource::Game,
                            PeerId(request.peer_id.0),
                        ),
                    })
                }
            }
            CallbackAnswerAction::HidePasswordLayer | CallbackAnswerAction::None => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_inline_keyboard_activation(
        &mut self,
        ctx: &egui::Context,
        act: InlineKeyboardActivation,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        bot_snapshot: Option<&BotChatSnapshot>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
        now_ms_u64: u64,
    ) -> Option<HistoryAction> {
        let bot_id = bot_snapshot
            .map(|s| PeerId::from_user(s.bot_id.0))
            .or_else(|| {
                self.find_loaded_message(MsgId(act.msg_id.msg.0))
                    .map(|m| m.from_id)
            })
            .unwrap_or(peer_id);
        let bot_name = bot_snapshot
            .map(|s| s.bot_name.clone())
            .unwrap_or_else(|| peer_info.summary.title.clone());
        let bot_username = bot_snapshot
            .map(|s| s.bot_username.clone())
            .or_else(|| peer_info.summary.username.clone())
            .unwrap_or_else(|| "bot".to_owned());
        let bot_verified = bot_snapshot.is_some_and(|s| s.bot_verified);
        let bot_trusted_for_game = bot_snapshot.is_some_and(|s| s.bot_trusted_for_game);

        match act.action {
            BotButtonAction::SendCallback(req) => {
                // "Share Score" button on a game message opens the ShareGameScore modal box.
                if req.data.as_deref() == Some(b"share_game_score")
                    && let Some(msg) = self.find_loaded_message(MsgId(act.msg_id.msg.0))
                    && let Some(HistoryMedia::Game(ref game_att)) = msg.media
                {
                    let share_bot_username = if game_att.bot_username.is_empty() {
                        bot_username.clone()
                    } else {
                        game_att.bot_username.clone()
                    };
                    let game_data = game_att.game.clone();
                    let high_scores = game_att.high_scores.clone();
                    let bots_be = backend.as_bots_backend();
                    self.bot_modal = Some(BotModalBox::share_game_score(
                        act.msg_id,
                        share_bot_username,
                        game_data,
                        &high_scores,
                        |uid| {
                            bots_be.map_or_else(
                                || format!("User #{}", uid.0),
                                |b| b.resolve_user_name(uid),
                            )
                        },
                    ));
                    return None;
                }
                // `SendBotCallbackData`: the button waits for its answer already.
                if self
                    .list_mut()
                    .inline_kb_state_mut()
                    .is_loading(act.msg_id, act.row, act.col)
                {
                    return None;
                }
                if req.requires_password {
                    self.list_mut()
                        .inline_kb_state_mut()
                        .set_loading(act.msg_id, act.row, act.col, now_secs);
                    let item = PendingHistoryCallback {
                        msg_id: act.msg_id,
                        row: act.row,
                        col: act.col,
                        request: req.clone(),
                        bot_id,
                        bot_name,
                        bot_verified,
                        bot_trusted_for_game,
                        deliver_at_ms: now_ms_u64,
                    };
                    let request = BotRequest::CallbackWithoutPassword(req);
                    return self.ask_bot(request, WaitsFor::NeedsPassword(item), backend, now_secs);
                }
                let cache_key = CallbackCacheKey {
                    item_id: act.msg_id,
                    is_game: req.is_game,
                    data: req.data.clone().unwrap_or_default(),
                };
                if let Some(cached) = self
                    .callback_cache
                    .get(&cache_key, now_ms_u64 / 1_000)
                    .cloned()
                {
                    return self.apply_bot_callback_answer(
                        &req,
                        &cached,
                        bot_id,
                        &bot_name,
                        bot_verified,
                        bot_trusted_for_game,
                        now_secs,
                    );
                }
                self.list_mut()
                    .inline_kb_state_mut()
                    .set_loading(act.msg_id, act.row, act.col, now_secs);
                self.pending_callbacks.push(PendingHistoryCallback {
                    msg_id: act.msg_id,
                    row: act.row,
                    col: act.col,
                    request: req,
                    bot_id,
                    bot_name,
                    bot_verified,
                    bot_trusted_for_game,
                    deliver_at_ms: now_ms_u64.saturating_add(CALLBACK_SPINNER_DELAY_MS),
                });
                None
            }
            BotButtonAction::OpenUrl {
                url,
                require_confirmation,
            } => {
                if require_confirmation {
                    self.pending_game_url_bot = None;
                    self.bot_modal = Some(BotModalBox::UrlConfirm { url, bot_name });
                    None
                } else {
                    self.show_toast(format!("Opening {url}"), now_secs);
                    Some(HistoryAction::OpenLink(url))
                }
            }
            BotButtonAction::RequestUrlAuth(source) => {
                self.begin_bot_url_auth(source, &bot_name, bot_snapshot, backend, now_secs)
            }
            BotButtonAction::SwitchInline(decision) => match decision {
                SwitchInlineDecision::SwitchSamePeer { bot_id, query, .. } => {
                    let composed = format!("@{bot_username} {query}");
                    self.compose.text = composed.clone();
                    self.compose.rich_edit.set_text_with_entities(
                        tg_text::TextWithEntities::simple(composed.clone()),
                    );
                    self.compose.focus_requested = true;
                    self.last_inline_compose_text = composed;
                    if let Some(bots_be) = backend.as_bots_backend_mut() {
                        let resolved_bot_id = bot_snapshot
                            .map(|s| s.bot_id)
                            .or_else(|| bots_be.resolve_inline_bot(&bot_username).map(|(id, _)| id))
                            .unwrap_or(bot_id);
                        let _ = self.inline_results.fetch_immediately(
                            resolved_bot_id,
                            bot_username,
                            to_bot_peer(peer_id),
                            query,
                            now_ms_u64,
                            bots_be,
                        );
                    }
                    None
                }
                SwitchInlineDecision::ReturnToSavedPeer {
                    bot_id,
                    query,
                    return_peer,
                } => Some(HistoryAction::SwitchInlineToPeer {
                    target_peer: PeerId(return_peer.0),
                    bot_id: PeerId::from_user(bot_id.0),
                    bot_username,
                    query,
                }),
                SwitchInlineDecision::ChooseRecipient {
                    bot_id,
                    query,
                    peer_types,
                } => Some(HistoryAction::SwitchInlineChooseChat {
                    bot_id: PeerId::from_user(bot_id.0),
                    bot_username,
                    query,
                    peer_types,
                }),
            },
            BotButtonAction::OpenWebView {
                bot_id,
                text,
                url,
                simple,
            } => {
                let source = if simple {
                    MiniAppSource::ReplyButton
                } else {
                    MiniAppSource::InlineButton
                };
                self.show_toast(format!("Opening {text}..."), now_secs);
                Some(HistoryAction::OpenMiniApp {
                    bot_id: PeerId::from_user(bot_id.0),
                    url: Some(url),
                    start_param: None,
                    confirm_open: true,
                    origin: MiniAppOrigin::in_chat(source, peer_id).with_text(text),
                })
            }
            BotButtonAction::CopyText { text } => {
                ctx.copy_text(text.clone());
                self.show_toast(format!("Copied: {text}"), now_secs);
                None
            }
            BotButtonAction::OpenUserProfile { user_id } => {
                Some(HistoryAction::OpenPeerProfile(PeerId::from_user(user_id.0)))
            }
            BotButtonAction::OpenCheckout { item_id } => {
                let msg_id = MsgId(item_id.msg.0);
                let invoice_id = self
                    .find_loaded_message(msg_id)
                    .and_then(|m| m.extra.link_preview.as_ref())
                    .map(|lp| lp.url.trim())
                    .filter(|u| !u.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("msg:{}:{}", peer_id.0, msg_id.0));
                Some(HistoryAction::OpenInvoice {
                    peer_id,
                    msg_id,
                    invoice_id,
                })
            }
            _ => None,
        }
    }

    fn begin_bot_url_auth(
        &mut self,
        source: UrlAuthSource,
        bot_name: &str,
        bot_snapshot: Option<&BotChatSnapshot>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        if self.waits_for_login(&source) {
            return None;
        }
        let account_name = bot_snapshot
            .map(|s| s.current_user_name.clone())
            .unwrap_or_else(|| backend.self_peer().1);
        let wait = WaitsFor::Login {
            source: source.clone(),
            bot_name: bot_name.to_owned(),
            account_name,
        };
        self.ask_bot(BotRequest::UrlAuth(source), wait, backend, now_secs)
    }

    fn handle_reply_keyboard_activation(
        &mut self,
        act: ReplyKeyboardActivation,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        bot_snapshot: Option<&BotChatSnapshot>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let bot_name = bot_snapshot
            .map(|s| s.bot_name.clone())
            .unwrap_or_else(|| peer_info.summary.title.clone());
        let phone = bot_snapshot
            .map(|s| s.current_user_phone.clone())
            .unwrap_or_else(|| "+999 661 0000".to_owned());

        match act.action {
            BotButtonAction::SendCommand {
                command, reply_to, ..
            } => {
                let req = SendMessageExtended {
                    text: tg_text::TextWithEntities::simple(command.clone()),
                    reply_to: reply_to.map(|f| MsgId(f.msg.0)),
                    silent: self.compose.silent_mode,
                    send_as: self.compose.send_as.selected,
                    ..SendMessageExtended::default()
                };
                match backend.send_message_extended(peer_id, req) {
                    Ok(sent) => {
                        self.inner.append_message(sent, peer_info.summary.kind);
                        Some(HistoryAction::SendMessage {
                            peer_id,
                            text: command,
                        })
                    }
                    Err(err) => {
                        self.show_send_failure_to(&err, peer_id, &*backend, now_secs);
                        None
                    }
                }
            }
            BotButtonAction::ConfirmSharePhone { item_id, .. } => {
                self.bot_modal = Some(BotModalBox::RequestPhone {
                    item_id,
                    bot_name,
                    phone_number: phone,
                });
                None
            }
            BotButtonAction::ShowLocationUnavailable { .. } => {
                self.bot_modal = Some(BotModalBox::request_location(bot_name));
                None
            }
            BotButtonAction::CreatePoll { restriction, .. } => {
                self.bot_modal = Some(BotModalBox::request_poll(restriction));
                None
            }
            BotButtonAction::ChoosePeer {
                item_id,
                button_id,
                query,
                ..
            } => {
                self.bot_modal = Some(BotModalBox::RequestPeer {
                    item_id,
                    button_id,
                    query,
                    selected: Vec::new(),
                    search: String::new(),
                });
                None
            }
            BotButtonAction::OpenWebView {
                bot_id,
                text,
                url,
                simple,
            } => {
                let source = if simple {
                    MiniAppSource::ReplyButton
                } else {
                    MiniAppSource::InlineButton
                };
                self.show_toast(format!("Opening {text}..."), now_secs);
                Some(HistoryAction::OpenMiniApp {
                    bot_id: PeerId::from_user(bot_id.0),
                    url: Some(url),
                    start_param: None,
                    confirm_open: true,
                    origin: MiniAppOrigin::in_chat(source, peer_id).with_text(text),
                })
            }
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_bot_popups(
        &mut self,
        ui: &mut Ui,
        list_rect: Rect,
        compose_rect: Rect,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        bot_peer_id: tg_bots::stand_in::PeerId,
        bot_peer_kind: tg_bots::stand_in::PeerKind,
        bot_snapshot: Option<&BotChatSnapshot>,
        bot_commands: &[tg_bots::commands::BotCommand],
        backend: &mut dyn HistoryBackend,
        palette: &Palette,
        now_secs: f64,
        now_ms_u64: u64,
    ) -> Option<HistoryAction> {
        let mut out_action = None;

        // 1. Sync `/` slash-commands popup in chats that expose bot commands.
        if !bot_commands.is_empty() && self.compose.text.starts_with('/') {
            if self.bot_commands_dismissed_for.as_deref() != Some(self.compose.text.as_str()) {
                self.bot_commands_open = true;
                self.bot_commands_opened_by_slash = true;
                self.bot_attach_open = false;
            }
        } else {
            self.bot_commands_dismissed_for = None;
            if self.bot_commands_opened_by_slash {
                self.bot_commands_open = false;
                self.bot_commands_opened_by_slash = false;
            }
        }

        // 2. Sync `@botname query` inline bot results panel (400 ms debounce + pagination + mosaic/list).
        // Only feed `sync_from_compose_text` when the text actually changed so the 400ms debounce
        // deadline is not reset on every frame; always poll the debounce timer each frame.
        let compose_text = self.compose.text.clone();
        if let Some(bots_be) = backend.as_bots_backend_mut() {
            if compose_text != self.last_inline_compose_text {
                let parsed = parse_bot_inline_query(&compose_text, None);
                let (bot, waits) = parsed.map_or((None, false), |parsed| {
                    tg_app_core::info::later::read_or_wait(
                        || bots_be.resolve_inline_bot(&parsed.username),
                        Option::is_none,
                        || bots_be.is_inline_bot_loading(&parsed.username),
                    )
                });
                // Nobody knows yet who is meant: the same text is looked at again.
                if !waits {
                    self.last_inline_compose_text.clone_from(&compose_text);
                }
                if let Some((bot_id, canonical_username)) = bot {
                    let matched = self.inline_results.sync_from_compose_text(
                        &compose_text,
                        bot_id,
                        &canonical_username,
                        bot_peer_id,
                        now_ms_u64,
                    );
                    if matched {
                        self.bot_commands_open = false;
                        self.bot_commands_opened_by_slash = false;
                        self.bot_attach_open = false;
                    }
                } else {
                    self.inline_results.visible = false;
                }
            }
            if self.inline_results.visible {
                let _ = self.inline_results.poll_debounce(now_ms_u64, bots_be);
                if self
                    .inline_results
                    .controller
                    .debounce_deadline_ms()
                    .is_some()
                {
                    ui.ctx().request_repaint();
                }
            }
        }

        self.ask_inline_bot(backend, now_secs);

        self.compose.bot_popup_active =
            self.inline_results.should_render() || self.bot_commands_open || self.bot_attach_open;

        let escape_pressed = self.compose.bot_popup_active && tg_ui::over::back_here(ui.ctx());

        // 3. Render active popup inside a foreground Area anchored cleanly above `compose_rect`.
        if self.inline_results.should_render() {
            if escape_pressed {
                self.inline_results.visible = false;
                return None;
            }
            let panel_w = (list_rect.width() - 24.0).clamp(320.0, 560.0);
            let max_h = (list_rect.height() - 16.0).clamp(180.0, 390.0);
            let panel_pos = Pos2::new(
                list_rect.left() + 12.0,
                (compose_rect.top() - max_h - 6.0).max(list_rect.top() + 8.0),
            );
            let panel_size =
                Vec2::new(panel_w, (compose_rect.top() - 6.0 - panel_pos.y).max(160.0));
            let mut inline_ev = None;
            if let Some(bots_be) = backend.as_bots_backend_mut() {
                egui::Area::new(egui::Id::unique(("tg_hist_inline_results", peer_id.0)))
                    .order(egui::Order::Foreground)
                    .fixed_pos(panel_pos)
                    .show(ui.ctx(), |ui| {
                        ui.set_min_size(panel_size);
                        ui.set_max_size(panel_size);
                        inline_ev =
                            self.inline_results
                                .show(ui, panel_w, panel_size.y, palette, bots_be);
                    });
            }
            // The next page, when the list was scrolled to its end.
            self.ask_inline_bot(backend, now_secs);
            if let Some(ev) = inline_ev {
                match ev {
                    InlineResultsEvent::SendResult { bot_id, result } => {
                        let title = if result.title.is_empty() {
                            result.id.clone()
                        } else {
                            result.title.clone()
                        };
                        let out = Outgoing::Inline(bot_id, result);
                        if self.send_out(out, peer_info, backend, now_secs) {
                            self.show_toast(format!("Sent inline result: {title}"), now_secs);
                            out_action = self.told_as_sent(self.field_place(), title);
                        }
                        if self.compose.text.is_empty() || self.waiting_for_time.is_some() {
                            self.inline_results.visible = false;
                        }
                    }
                    InlineResultsEvent::SwitchPm { bot_id, button } => {
                        self.inline_results.visible = false;
                        match button {
                            // `SwitchPmHandler`: the bot's chat with its START button.
                            SwitchPmButton::StartPm { start_param, .. } => {
                                let bot = PeerId::from_user(bot_id.0);
                                self.set_bot_start_token(bot, start_param);
                                out_action = Some(HistoryAction::OpenNextUnreadChannel(bot));
                            }
                            SwitchPmButton::WebView { text, url } => {
                                self.show_toast(format!("Opening {text}..."), now_secs);
                                out_action = Some(HistoryAction::OpenMiniApp {
                                    bot_id: PeerId::from_user(bot_id.0),
                                    url: Some(url),
                                    start_param: None,
                                    confirm_open: true,
                                    origin: MiniAppOrigin::in_chat(MiniAppSource::Switch, peer_id)
                                        .with_text(text),
                                });
                            }
                        }
                    }
                    InlineResultsEvent::Dismissed => {
                        self.inline_results.visible = false;
                    }
                }
            }
        } else if self.bot_commands_open && !bot_commands.is_empty() {
            if escape_pressed {
                self.bot_commands_open = false;
                self.bot_commands_opened_by_slash = false;
                self.bot_commands_dismissed_for = Some(self.compose.text.clone());
                return None;
            }
            let pop_w = (list_rect.width() - 24.0).clamp(280.0, 400.0);
            let filtered_count =
                crate::bots::menus::filter_bot_commands(bot_commands, &self.compose.text)
                    .len()
                    .max(1);
            let pop_h = (34.0 + (filtered_count as f32 * 44.0).min(240.0) + 6.0)
                .min((list_rect.height() - 16.0).max(100.0));
            let pop_pos = Pos2::new(
                list_rect.left() + 12.0,
                (compose_rect.top() - pop_h - 6.0).max(list_rect.top() + 8.0),
            );
            let bot_username = bot_snapshot
                .map(|s| s.bot_username.as_str())
                .or(peer_info.summary.username.as_deref())
                .unwrap_or("bot");
            let peer_bot_status =
                bot_snapshot.map_or(tg_bots::commands::BotStatus::HasBots, |s| s.peer_bot_status);
            let mut cmd_ev = None;
            egui::Area::new(egui::Id::unique(("tg_hist_bot_commands", peer_id.0)))
                .order(egui::Order::Foreground)
                .fixed_pos(pop_pos)
                .show(ui.ctx(), |ui| {
                    cmd_ev = show_bot_commands_popup(
                        ui,
                        BotCommandsPopupParams {
                            commands: bot_commands,
                            filter_prefix: &self.compose.text,
                            peer_kind: bot_peer_kind,
                            peer_bot_status,
                            bot_username,
                            max_width: pop_w,
                        },
                        palette,
                    );
                });
            if let Some(ev) = cmd_ev {
                match ev {
                    BotCommandsPopupEvent::ExecuteCommand(cmd) => {
                        self.bot_commands_open = false;
                        self.bot_commands_opened_by_slash = false;
                        self.bot_commands_dismissed_for = None;
                        if self.put_command_into_edit(&cmd) {
                            return None;
                        }
                        let out = Outgoing::Typed(Box::new(Outgoing::Command(cmd.clone())));
                        if self.send_out(out, peer_info, backend, now_secs) {
                            self.show_toast(format!("Executed {cmd}"), now_secs);
                            out_action = self.told_as_sent(self.field_place(), cmd);
                        }
                    }
                    BotCommandsPopupEvent::Dismissed => {
                        self.bot_commands_open = false;
                        self.bot_commands_opened_by_slash = false;
                        self.bot_commands_dismissed_for = Some(self.compose.text.clone());
                    }
                }
            }
        } else if self.bot_attach_open {
            let over = tg_ui::over::Over::menu(ui.ctx(), ("tg_hist_bot_attach", peer_id.0));
            if escape_pressed || over.back() {
                self.bot_attach_open = false;
                return None;
            }
            if let Some(store) = backend.as_bots_backend().map(|b| b.load_attach_menu()) {
                let pop_h = 412.0_f32.min((list_rect.height() - 16.0).max(160.0));
                let pop_pos = Pos2::new(
                    list_rect.left() + 12.0,
                    (compose_rect.top() - pop_h - 6.0).max(list_rect.top() + 8.0),
                );
                let mut attach_ev = None;
                let menu = egui::Area::new(egui::Id::unique(("tg_hist_bot_attach", peer_id.0)))
                    .order(egui::Order::Foreground)
                    .fixed_pos(pop_pos)
                    .show(ui.ctx(), |ui| {
                        attach_ev = show_attach_menu_bots_popup(
                            ui,
                            &store,
                            bot_peer_id,
                            bot_peer_kind,
                            palette,
                        );
                    });
                if self.compose.left_attach_menu(ui, menu.response.rect) {
                    self.bot_attach_open = false;
                }
                if let Some(ev) = attach_ev {
                    match ev {
                        AttachMenuPopupEvent::StandardAttach(kind) => {
                            self.bot_attach_open = false;
                            match kind {
                                "Poll" => {
                                    self.poll_box = Some(CreatePollBoxState::new());
                                }
                                "Checklist" => {
                                    self.open_create_todo_box();
                                }
                                "Article" if self.open_place.is_some() => {
                                    self.show_toast(field_events::ARTICLE_ONLY_IN_CHAT, now_secs);
                                }
                                "Article" => {
                                    self.close_article(backend);
                                    self.open_article(peer_id, &*backend);
                                }
                                "Location" => self.open_location_box(&*backend),
                                "Contact" => {
                                    self.contact_box =
                                        Some(ShareContactBoxState::new(backend.contacts()));
                                }
                                "Music" => {
                                    self.music_for = Some(self.field_place());
                                    out_action = Some(HistoryAction::OpenMusicAttach(peer_id));
                                }
                                _ => {
                                    self.attach_pressed(
                                        FilePlace::of(self.field_place()),
                                        Some(kind == "Photo or Video"),
                                        &*backend,
                                        ui.ctx(),
                                        now_secs,
                                    );
                                }
                            }
                        }
                        AttachMenuPopupEvent::LaunchBot(bot) => {
                            self.bot_attach_open = false;
                            if bot.disclaimer_required && !store.is_disclaimer_accepted(bot.bot_id)
                            {
                                let allow_write = bot.request_write_access;
                                self.bot_modal =
                                    Some(BotModalBox::AttachBotDisclaimer { bot, allow_write });
                            } else {
                                self.show_toast(
                                    format!("Launched Mini App: {}", bot.short_name),
                                    now_secs,
                                );
                                out_action = Some(HistoryAction::OpenMiniApp {
                                    bot_id: PeerId::from_user(bot.bot_id.0),
                                    url: None,
                                    start_param: None,
                                    confirm_open: false,
                                    origin: self.attach_app_origin(peer_id),
                                });
                            }
                        }
                        AttachMenuPopupEvent::AddBot(bot_id) => {
                            if let Some(bots_be) = backend.as_bots_backend_mut()
                                && bots_be
                                    .toggle_attach_menu_bot(bot_id, AttachMenuToggleState::Added)
                                    .is_ok()
                            {
                                self.show_toast("Added bot to Attach Menu", now_secs);
                            }
                        }
                        AttachMenuPopupEvent::RemoveBot(bot_id) => {
                            if let Some(bots_be) = backend.as_bots_backend_mut()
                                && bots_be
                                    .toggle_attach_menu_bot(bot_id, AttachMenuToggleState::Removed)
                                    .is_ok()
                            {
                                self.show_toast("Removed bot from Attach Menu", now_secs);
                            }
                        }
                        AttachMenuPopupEvent::Dismissed => {
                            self.bot_attach_open = false;
                        }
                    }
                }
            }
        }

        self.compose.bot_popup_active =
            self.inline_results.should_render() || self.bot_commands_open || self.bot_attach_open;

        out_action
    }

    fn show_bot_modal(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
        palette: &Palette,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let mut modal = self.bot_modal.take()?;
        let over = tg_ui::over::Over::page(ui.ctx(), ("tg_hist_bot_modal", peer_id.0));
        if over.back() {
            return None;
        }
        let candidates = backend
            .as_bots_backend()
            .map(|b| b.candidate_peers())
            .unwrap_or_default();
        let mut outcome = None;
        egui::Area::new(egui::Id::unique(("tg_hist_bot_modal", peer_id.0)))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                outcome = show_bot_modal_box(ui, rect, &mut modal, &candidates, palette);
            });

        let Some(outcome) = outcome else {
            self.bot_modal = Some(modal);
            return None;
        };

        match outcome {
            BotModalOutcome::Closed => {
                self.pending_game_url_bot = None;
                None
            }
            BotModalOutcome::OpenUrlConfirmed(url) => {
                if let Some(game_bot_id) = self.pending_game_url_bot.take() {
                    self.trusted_game_bots.insert(game_bot_id);
                    self.show_toast(format!("Launching game: {url}"), now_secs);
                    Some(HistoryAction::OpenMiniApp {
                        bot_id: game_bot_id,
                        url: Some(url),
                        start_param: None,
                        confirm_open: false,
                        origin: MiniAppOrigin::in_chat(MiniAppSource::Game, peer_id),
                    })
                } else {
                    self.show_toast(format!("Opening external link: {url}"), now_secs);
                    Some(HistoryAction::OpenLink(url))
                }
            }
            BotModalOutcome::UrlAuthAnswered { data, choice } => {
                match build_accept_url_auth(data.source.clone(), choice) {
                    AcceptUrlAuthDecision::Decline {
                        url,
                        open_fallback_url,
                    } => {
                        if let Some(bots_be) = backend.as_bots_backend_mut() {
                            let _ = bots_be.decline_url_auth(&url);
                        }
                        if open_fallback_url {
                            self.show_toast(format!("Opening {url}"), now_secs);
                            Some(HistoryAction::OpenLink(url))
                        } else {
                            None
                        }
                    }
                    AcceptUrlAuthDecision::Accept(params) => {
                        let source = params.source.clone();
                        let write_note = if params.write_allowed {
                            " (bot write access granted)"
                        } else {
                            ""
                        };
                        let wait = WaitsFor::LoginAccepted {
                            source,
                            display_name: data.display_name,
                            write_note,
                        };
                        self.ask_bot(BotRequest::AcceptUrlAuth(params), wait, backend, now_secs)
                    }
                }
            }
            BotModalOutcome::CallbackPasswordSubmitted { request, password } => {
                let title = backend.peer_info(peer_id).map(|info| info.summary.title);
                let wait = WaitsFor::Password {
                    request: request.clone(),
                    peer_id,
                    title: title.unwrap_or_default(),
                };
                let request = BotRequest::CallbackWithPassword(request, password);
                self.ask_bot(request, wait, backend, now_secs)
            }
            BotModalOutcome::SharePhoneConfirmed(item_id) => {
                let request = BotRequest::SharePhone(item_id.peer, Some(item_id.msg));
                self.ask_bot(request, WaitsFor::PhoneShared(peer_id), backend, now_secs)
            }
            BotModalOutcome::ShareLocationRequested => {
                self.start_bot_location_share(peer_id, Some(ui.ctx().clone()), now_secs);
                None
            }
            BotModalOutcome::ShareLocationConfirmed { lat_e7, lon_e7 } => {
                self.send_bot_location(
                    peer_id,
                    (lat_e7 as f64) / 1e7,
                    (lon_e7 as f64) / 1e7,
                    backend,
                    now_secs,
                );
                None
            }
            BotModalOutcome::PollSubmitted(poll) => {
                let poll = tg_app_core::history::sections_model::CreatePollRequest {
                    question: poll.question,
                    options: poll.options,
                    is_anonymous: true,
                    multiple_choice: false,
                    is_quiz: poll.is_quiz,
                    correct_option: poll.correct_option,
                    explanation: None,
                    silent: false,
                    schedule_date: None,
                };
                let out = Outgoing::Poll(Box::new((poll, None)), None);
                if let Some(info) = backend.peer_info(peer_id) {
                    self.send_out(out, &info, backend, now_secs);
                }
                None
            }
            BotModalOutcome::PeersSelected {
                item_id,
                button_id,
                peers,
            } => {
                let count = peers.len();
                let ok = backend
                    .as_bots_backend_mut()
                    .is_some_and(|b| b.send_requested_peers(item_id, button_id, &peers).is_ok());
                if ok {
                    self.reload_active_peer(backend);
                    self.show_toast(format!("Shared {count} peer(s) with bot"), now_secs);
                }
                None
            }
            BotModalOutcome::GameShared {
                message_id,
                target_peer,
            } => {
                let request = BotRequest::ShareScore(message_id, target_peer);
                self.ask_bot(request, WaitsFor::ScoreShared, backend, now_secs)
            }
            BotModalOutcome::CopyGameLink(link) => {
                ui.ctx().copy_text(link.clone());
                self.show_toast(format!("Copied game link: {link}"), now_secs);
                None
            }
            BotModalOutcome::AttachDisclaimerAccepted { bot, allow_write } => {
                if let Some(bots_be) = backend.as_bots_backend_mut() {
                    bots_be.accept_attach_disclaimer(bot.bot_id);
                    let state = if allow_write {
                        AttachMenuToggleState::AllowedToWrite
                    } else {
                        AttachMenuToggleState::Added
                    };
                    let _ = bots_be.toggle_attach_menu_bot(bot.bot_id, state);
                }
                self.show_toast(format!("Launched Mini App: {}", bot.short_name), now_secs);
                Some(HistoryAction::OpenMiniApp {
                    bot_id: PeerId::from_user(bot.bot_id.0),
                    url: None,
                    start_param: None,
                    confirm_open: false,
                    origin: self.attach_app_origin(peer_id),
                })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_inner_events(
        &mut self,
        ctx: &egui::Context,
        events: Vec<InnerEvent>,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        bot_snapshot: Option<&BotChatSnapshot>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
        now_ms_u64: u64,
    ) -> Option<HistoryAction> {
        let mut out_action = None;
        for ev in events {
            match ev {
                InnerEvent::Reply(msg_id) => {
                    if let Some(target) = self.find_loaded_message(msg_id) {
                        self.compose.start_reply(
                            target.id,
                            target.sender_name.clone(),
                            target.preview_snippet(),
                        );
                    }
                }
                InnerEvent::DrawToReply(msg_id) => {
                    // The editor would show what is covered in the chat.
                    if self.media_runtime_mut().cover_tag(msg_id)
                        == Some(inline_media::CoverTag::Sensitive)
                    {
                        out_action = Some(HistoryAction::AskSensitive { peer_id, msg_id });
                    } else {
                        self.start_drawing(peer_id, msg_id, backend, now_secs);
                    }
                }
                InnerEvent::Edit(msg_id) => {
                    if let Some(target) = self.find_loaded_message(msg_id).cloned() {
                        let target = place_list::as_written(target, &*backend);
                        if let Some(ref rich) = target.extra.rich_message {
                            let page = rich.to_editable_page();
                            let mut editor =
                                tg_app_media::webview::rich_editor::RichEditorWindow::new_edit(
                                    peer_id, target.id, page,
                                );
                            editor.set_export_dir(self.rich_export_dir.clone());
                            editor.set_export_dialog(self.rich_export_dialog.clone());
                            self.rich_editor = Some(editor);
                        } else if target
                            .media
                            .as_ref()
                            .is_some_and(edit_caption::media_supports_edit_caption)
                        {
                            self.edit_caption_box =
                                Some(edit_caption::EditCaptionBoxState::from_message(
                                    peer_id,
                                    &target,
                                    self.is_premium,
                                ));
                        } else {
                            self.compose.start_edit_rich(
                                target.id,
                                target.text.clone(),
                                target.preview_snippet(),
                            );
                        }
                    }
                }
                InnerEvent::Forward(msg_ids) if self.has_timed_media(&msg_ids) => {
                    self.show_toast(FORWARD_TIMED_MEDIA, now_secs);
                }
                InnerEvent::Forward(msg_ids) => {
                    let summary = if msg_ids.len() == 1 {
                        format!("1 message from {}", peer_info.summary.title)
                    } else {
                        format!(
                            "{} messages from {}",
                            msg_ids.len(),
                            peer_info.summary.title
                        )
                    };
                    self.compose.start_forward(peer_id, msg_ids, summary);
                }
                InnerEvent::TogglePin { msg_id, unpin } => {
                    if backend.pin_message(peer_id, msg_id, unpin).is_ok()
                        && let Some(mut copy) = self.find_loaded_message(msg_id).cloned()
                    {
                        copy.is_pinned = !unpin;
                        self.list_mut().update_message_in_place(copy);
                        self.pinned_bar_index = 0;
                        self.show_toast(
                            if unpin {
                                "Message unpinned"
                            } else {
                                "Message pinned"
                            },
                            now_secs,
                        );
                    }
                }
                InnerEvent::Delete(msg_ids)
                    if self.deleting_moderates(&msg_ids, peer_info, backend) =>
                {
                    out_action = self.moderation_of(&msg_ids, peer_info, backend);
                }
                InnerEvent::Moderate(msg_ids)
                    if self.moderation_of(&msg_ids, peer_info, backend).is_some() =>
                {
                    out_action = self.moderation_of(&msg_ids, peer_info, backend);
                }
                // Nobody is there to report or ban: "Moderate" only deletes.
                InnerEvent::Delete(msg_ids) | InnerEvent::Moderate(msg_ids) => {
                    self.delete_box = Some(self.delete_box_for(
                        msg_ids,
                        peer_info,
                        delete_box::is_bot_chat(bot_snapshot),
                        backend.current_unix_time().unwrap_or_else(|| {
                            i64::from(DEFAULT_SECTION_NOW_UNIX) + now_secs.floor() as i64
                        }),
                        backend,
                    ));
                }
                InnerEvent::StopUpload(upload_id) => {
                    self.delete_box = Some(DeleteConfirmBoxState::for_upload(upload_id));
                }
                InnerEvent::ToggleReaction { msg_id, emoji }
                    if emoji == reaction_buttons::PAID_REACTION_KEY =>
                {
                    let post = (peer_id, msg_id);
                    out_action = self
                        .send_stars(ctx, post, 1, None, backend, now_secs)
                        .or(out_action);
                }
                InnerEvent::ToggleReaction { msg_id, emoji } => {
                    if let Ok(updated_reactions) = backend.toggle_reaction(peer_id, msg_id, &emoji)
                        && let Some(mut copy) = self.find_loaded_message(msg_id).cloned()
                    {
                        copy.reactions = updated_reactions;
                        let added = copy.reactions.iter().any(|r| r.chosen && r.emoji == emoji);
                        self.list_mut().update_message_in_place(copy);
                        let from = self.list_mut().take_reaction_picked_at();
                        if added {
                            self.fly_reaction(msg_id, emoji, from, now_secs);
                        }
                    }
                }
                InnerEvent::VotePoll {
                    msg_id,
                    option_index,
                } => {
                    if backend.vote_poll(peer_id, msg_id, &[option_index]).is_ok() {
                        self.reread(peer_id, msg_id, &*backend);
                    }
                }
                InnerEvent::Copied(msg) => self.show_toast(msg, now_secs),
                InnerEvent::OpenLink(url) => {
                    out_action = Some(HistoryAction::OpenLink(url));
                }
                InnerEvent::EntityLink { msg_id, link } => {
                    if let Some(action) =
                        self.handle_entity_link(msg_id, link, peer_id, peer_info, backend, now_secs)
                    {
                        out_action = Some(action);
                    }
                }
                InnerEvent::OpenHiddenLink(url) => {
                    out_action = Some(HistoryAction::OpenHiddenLink {
                        url,
                        force_confirm: false,
                    });
                }
                InnerEvent::CopyRestricted(toast) => {
                    self.show_toast(toast, now_secs);
                }
                InnerEvent::CopiedRich { summary, rich } => {
                    self.compose.copied_rich_buffer = Some(rich);
                    if !summary.is_empty() {
                        self.show_toast(summary, now_secs);
                    }
                }
                InnerEvent::OpenStickerSet(set) => {
                    out_action = Some(HistoryAction::OpenStickerSet(set));
                }
                InnerEvent::OpenMedia {
                    msg_id,
                    album_index,
                } => {
                    out_action = Some(HistoryAction::OpenMedia {
                        peer_id,
                        msg_id,
                        album_index,
                    });
                }
                InnerEvent::OpenPeer(peer) => {
                    out_action = Some(HistoryAction::OpenPeerProfile(peer));
                }
                InnerEvent::SaveAs { msg_id, file_name } => {
                    out_action = Some(HistoryAction::SaveFileAs {
                        peer_id,
                        msg_id,
                        file_name,
                    });
                }
                InnerEvent::OpenFile { msg_id, file_name } => {
                    out_action = Some(HistoryAction::OpenFile {
                        peer_id,
                        msg_id,
                        file_name,
                    });
                }
                InnerEvent::SaveGif(msg_id) => {
                    if self.try_save_gif(msg_id, now_secs)
                        && let Err(err) =
                            backend.toggle_saved_gif_from_message(peer_id, msg_id, true)
                    {
                        self.show_toast(
                            tg_app_core::user_error::toast_error("history", &err),
                            now_secs,
                        );
                    }
                }
                InnerEvent::FaveSticker(msg_id) => {
                    match backend.toggle_faved_sticker_from_message(peer_id, msg_id, true) {
                        Ok(_) => self.show_toast("Sticker added to favorites", now_secs),
                        Err(err) => self.show_toast(
                            tg_app_core::user_error::toast_error("history", &err),
                            now_secs,
                        ),
                    }
                }
                InnerEvent::SaveRingtone(msg_id) => {
                    match backend.toggle_saved_ringtone_from_message(peer_id, msg_id, true) {
                        Ok(_) => self.show_toast("Saved for notifications", now_secs),
                        Err(err) => self.show_toast(
                            tg_app_core::user_error::toast_error("history", &err),
                            now_secs,
                        ),
                    }
                }
                InnerEvent::TapInteractiveEmoji {
                    msg_id,
                    emoticon,
                    anchor,
                    outgoing,
                } => {
                    let server_variants = backend.emoji_interaction_variant_count(&emoticon);
                    let plays = self.emoji_coordinator.start_outgoing_with_variants(
                        peer_id,
                        msg_id,
                        &emoticon,
                        server_variants,
                        now_ms_u64,
                    );
                    for play in plays {
                        let lottie = backend
                            .resolve_emoji_interaction_lottie(&play.emoticon, play.variant_index);
                        self.list_mut().play_emoji_interaction_with_lottie(
                            play.msg_id,
                            play.emoticon,
                            Some(anchor),
                            outgoing,
                            play.variant_index,
                            lottie,
                            now_ms_u64,
                        );
                    }
                }
                InnerEvent::RespondNoForwardsRequest { msg_id, accept } => {
                    match backend.toggle_peer_no_forwards(peer_id, !accept, Some(msg_id)) {
                        Ok(()) => {
                            self.show_toast(
                                if accept {
                                    "Sharing enabled in this chat"
                                } else {
                                    "Sharing request declined"
                                },
                                now_secs,
                            );
                            self.reload_active_peer(backend);
                        }
                        Err(err) => self.show_toast(
                            tg_app_core::user_error::toast_error("history", &err),
                            now_secs,
                        ),
                    }
                }
                InnerEvent::ToggleSummary(msg_id) => {
                    match backend.toggle_message_summary(peer_id, msg_id, None) {
                        Ok(entry) => {
                            self.list_mut().invalidate_message_layout(msg_id);
                            if entry.shown {
                                self.list_mut().highlight_message(msg_id);
                            }
                        }
                        Err(err) => {
                            self.list_mut().invalidate_message_layout(msg_id);
                            self.show_toast(
                                tg_app_core::user_error::toast_error("history", &err),
                                now_secs,
                            );
                        }
                    }
                }
                InnerEvent::AboutAiSummary(_msg_id) => {
                    self.about_cocoon_box = Some(AboutCocoonBoxState::new());
                }
                InnerEvent::ApplySuggestedBirthday {
                    day, month, year, ..
                } => match backend.apply_suggested_birthday(day, month, year) {
                    Ok(()) => {
                        self.show_toast("Birthday updated on your profile", now_secs);
                    }
                    Err(err) => self.show_user_error(
                        tg_app_core::user_error::suggested_birthday(&err),
                        now_secs,
                    ),
                },
                InnerEvent::ApplySuggestedUserpic {
                    msg_id,
                    photo_id,
                    access_hash,
                    file_reference,
                    is_video,
                } => {
                    match backend.apply_suggested_profile_photo(
                        peer_id,
                        msg_id,
                        photo_id,
                        access_hash,
                        &file_reference,
                        is_video,
                    ) {
                        Ok(()) => {
                            self.show_toast(
                                tg_lang::tr::lng_profile_changed_photo_title(),
                                now_secs,
                            );
                        }
                        Err(err) => self.show_toast(
                            tg_app_core::user_error::toast_error("history", &err),
                            now_secs,
                        ),
                    }
                }
                // Only direct messages and the scheduled list have these (`place_list.rs`).
                InnerEvent::Offer(_)
                | InnerEvent::SendScheduledNow(_)
                | InnerEvent::Reschedule(_)
                | InnerEvent::ShowInChat(_) => {}
                InnerEvent::ViewSuggestedUserpic(msg_id) => {
                    out_action = Some(HistoryAction::OpenMedia {
                        peer_id,
                        msg_id,
                        album_index: None,
                    });
                }
                InnerEvent::ReplyWithQuote { msg_id, quote } => {
                    if let Some(target) = self.find_loaded_message(msg_id) {
                        self.compose.start_reply_with_quote(
                            target.id,
                            target.sender_name.clone(),
                            target.preview_snippet(),
                            quote,
                        );
                    }
                }
                InnerEvent::Translate { msg_id, clear } => {
                    if clear {
                        backend.clear_message_translation(peer_id, msg_id);
                        if let Some(mut copy) = self.find_loaded_message(msg_id).cloned() {
                            copy.extra.translated_text = None;
                            self.list_mut().update_message_in_place(copy);
                        }
                    } else {
                        self.translate_message((peer_id, msg_id), backend, now_secs);
                    }
                }
                InnerEvent::OpenTranslateModal(msg_id) => {
                    if let Some(msg) = self.find_loaded_message(msg_id).cloned() {
                        let lang = backend.target_translation_language();
                        self.translate_box = Some(TranslateBoxState::new(
                            Some(peer_id),
                            Some(msg_id),
                            msg.text,
                            lang,
                        ));
                    }
                }
                InnerEvent::AskSensitive(msg_id) => {
                    out_action = Some(HistoryAction::AskSensitive { peer_id, msg_id });
                }
                InnerEvent::OpenAddPollOption(msg_id) => {
                    if let Some(msg) = self.find_loaded_message(msg_id)
                        && let Some(HistoryMedia::Poll(ref poll)) = msg.media
                    {
                        self.add_poll_option_box =
                            Some(AddPollOptionBoxState::new(msg_id, poll.question.clone()));
                    }
                }
                InnerEvent::OpenViewOnceMedia { msg_id, kind } => {
                    if kind.opens_in_viewer() {
                        out_action = Some(HistoryAction::OpenMedia {
                            peer_id,
                            msg_id,
                            album_index: None,
                        });
                    } else {
                        self.finish_view_once(backend);
                        if let Some(message) = self.find_loaded_message(msg_id).cloned() {
                            self.open_view_once(&message, &peer_info.summary.title);
                        }
                    }
                }
                InnerEvent::Report(msg_ids) => {
                    self.report_box = Some(ReportMessageBoxState::new(peer_id, msg_ids));
                }
                InnerEvent::BlockFromReplies {
                    msg_id,
                    sender_name,
                } => {
                    self.block_from_replies_box =
                        Some(BlockFromRepliesBoxState::new(msg_id, sender_name));
                }
                InnerEvent::OpenReactionsPicker { msg_id, pos } => {
                    self.reactions_picker.open(msg_id, pos);
                }
                // `Data::Reactions::setFavorite`: the button shows the new one, nothing is told.
                InnerEvent::SetQuickReaction(key) => {
                    if let Err(err) = backend.set_default_reaction(&key) {
                        self.show_user_error(
                            tg_app_core::user_error::chat_silent(
                                "messages.setDefaultReaction",
                                &err,
                            ),
                            now_secs,
                        );
                    }
                }
                InnerEvent::OpenWhoReacted(msg_id) => {
                    self.open_who_reacted(msg_id, peer_info, backend, now_secs);
                }
                InnerEvent::OpenPaidReactions(msg_id) => {
                    self.open_star_box((peer_id, msg_id), backend);
                }
                InnerEvent::ReportMessageReaction(msg_id) => {
                    // The report names one person (`Api::ReportReaction`).
                    let act = Self::report_reaction_of;
                    self.with_only_reactor((peer_id, msg_id), backend, now_secs, act);
                }
                InnerEvent::RemoveParticipantReactions { msg_id } => {
                    let act = Self::delete_reactions_of;
                    self.with_only_reactor((peer_id, msg_id), backend, now_secs, act);
                }
                InnerEvent::OpenSeenBy { msg_id, readers } => {
                    let ref_now_unix = self
                        .find_loaded_message(msg_id)
                        .map_or(now_secs.round() as i64, |m| {
                            (now_secs.round() as i64).max(i64::from(m.date_unix) + 60)
                        });
                    self.seen_by_modal = Some(read_receipts::SeenByModalWidget::new(
                        peer_id,
                        msg_id,
                        readers,
                        ref_now_unix,
                    ));
                }
                InnerEvent::OpenReadDateStatus(status) => {
                    let msg = match status {
                        tg_app_core::core_types::dto::engagement::OutboxReadDateStatus::Read {
                            date_unix,
                        } => {
                            read_receipts::format_read_timestamp(
                                date_unix,
                                (now_secs.round() as i64).max(i64::from(date_unix) + 60),
                            )
                        }
                        tg_app_core::core_types::dto::engagement::OutboxReadDateStatus::MyPrivacyHidden => {
                            "Enable Last Seen & Read Time in Privacy Settings to see exact read times."
                                .to_owned()
                        }
                        tg_app_core::core_types::dto::engagement::OutboxReadDateStatus::PeerPrivacyHidden => {
                            "Read time is hidden by this user's privacy settings.".to_owned()
                        }
                        tg_app_core::core_types::dto::engagement::OutboxReadDateStatus::TooOld
                        | tg_app_core::core_types::dto::engagement::OutboxReadDateStatus::Unavailable => {
                            "Read time is no longer available for this message.".to_owned()
                        }
                    };
                    self.show_toast(msg, now_secs);
                }
                InnerEvent::CopyMessageLink(msg_id) => {
                    self.copy_message_link(ctx, peer_info, msg_id, backend, now_secs);
                }
                InnerEvent::OpenMessageAuthor(author) => {
                    if author.is_deleted {
                        self.show_toast("Author account was deleted", now_secs);
                    } else {
                        out_action = Some(HistoryAction::OpenPeerProfile(author.user_id));
                    }
                }
                InnerEvent::OpenPollVoters(msg_id) => {
                    if let Some(msg) = self.find_loaded_message(msg_id)
                        && let Some(HistoryMedia::Poll(ref poll)) = msg.media
                    {
                        let modal = PollVotersWidget::loading(peer_id, msg_id, poll.clone());
                        self.poll_voters_modal = Some(modal);
                        self.ask_voters(None, None, backend, now_secs);
                    }
                }
                InnerEvent::RetractPollVote(msg_id) => {
                    match backend.retract_poll_vote(peer_id, msg_id) {
                        Ok(()) => {
                            self.reread(peer_id, msg_id, &*backend);
                            self.show_toast("Vote retracted", now_secs);
                        }
                        Err(err) => {
                            self.show_user_error(tg_app_core::user_error::poll_vote(&err), now_secs)
                        }
                    }
                }
                InnerEvent::StopPoll(msg_id) => match backend.stop_poll(peer_id, msg_id) {
                    Ok(()) => {
                        self.reread(peer_id, msg_id, &*backend);
                        self.show_toast("Poll stopped", now_secs);
                    }
                    Err(err) => self.show_toast(
                        tg_app_core::user_error::toast_error("history", &err),
                        now_secs,
                    ),
                },
                InnerEvent::OpenComments(root_msg_id) => {
                    self.active_section = Some(HistorySectionKind::Replies {
                        peer_id,
                        root_msg_id,
                    });
                }
                InnerEvent::InlineKeyboard(act) => {
                    if let Some(kb_act) = self.handle_inline_keyboard_activation(
                        ctx,
                        act,
                        peer_id,
                        peer_info,
                        bot_snapshot,
                        backend,
                        now_secs,
                        now_ms_u64,
                    ) {
                        out_action = Some(kb_act);
                    }
                }
                InnerEvent::PlayGame(msg_id) => {
                    let bot_full = to_bot_full(FullMsgId {
                        peer: peer_id,
                        msg: msg_id,
                    });
                    // It waits for its answer already.
                    let buttons = self.list_mut().inline_kb_state_mut();
                    if buttons.is_loading(bot_full, 0, 0) {
                        continue;
                    }
                    let req = CallbackQueryRequest {
                        peer_id: bot_full.peer,
                        msg_id: bot_full.msg,
                        is_game: true,
                        data: None,
                        requires_password: false,
                        ephemeral_id: None,
                    };
                    let bot_id = bot_snapshot
                        .map(|s| PeerId::from_user(s.bot_id.0))
                        .or_else(|| self.find_loaded_message(msg_id).map(|m| m.from_id))
                        .unwrap_or(peer_id);
                    let bot_name = bot_snapshot
                        .map(|s| s.bot_name.clone())
                        .unwrap_or_else(|| peer_info.summary.title.clone());
                    let bot_verified = bot_snapshot.is_some_and(|s| s.bot_verified);
                    let bot_trusted_for_game = bot_snapshot.is_some_and(|s| s.bot_trusted_for_game);
                    self.list_mut()
                        .inline_kb_state_mut()
                        .set_loading(bot_full, 0, 0, now_secs);
                    self.pending_callbacks.push(PendingHistoryCallback {
                        msg_id: bot_full,
                        row: 0,
                        col: 0,
                        request: req,
                        bot_id,
                        bot_name,
                        bot_verified,
                        bot_trusted_for_game,
                        deliver_at_ms: now_ms_u64.saturating_add(CALLBACK_SPINNER_DELAY_MS),
                    });
                }
                InnerEvent::ToggleTodoItem { msg_id, item_id } => {
                    let currently_done = self
                        .find_loaded_message(msg_id)
                        .and_then(|m| match &m.media {
                            Some(HistoryMedia::TodoList(todo)) => todo
                                .items
                                .iter()
                                .find(|i| i.id == item_id)
                                .map(todo::TodoTaskItem::is_completed),
                            _ => None,
                        })
                        .unwrap_or(false);
                    if let Some(ex) = backend.as_layer233_extras_mut() {
                        let (comp, incomp) = if currently_done {
                            (Vec::new(), vec![item_id])
                        } else {
                            (vec![item_id], Vec::new())
                        };
                        match ex.toggle_todo_completed(peer_id, msg_id, &comp, &incomp) {
                            Ok(Some(updated)) => self.list_mut().update_message_in_place(updated),
                            Ok(None) => {}
                            Err(err) => self.show_user_error(
                                tg_app_core::user_error::chat_silent(
                                    "messages.toggleTodoCompleted",
                                    &err,
                                ),
                                now_secs,
                            ),
                        }
                    }
                }
                InnerEvent::AddTodoTasks(msg_id) => {
                    if let Some(HistoryMedia::TodoList(todo)) = self
                        .find_loaded_message(msg_id)
                        .and_then(|m| m.media.as_ref())
                        .cloned()
                    {
                        self.add_todo_tasks_box =
                            Some(todo::AddTodoListTasksBoxState::for_checklist(msg_id, &todo));
                    }
                }
                InnerEvent::EditTodoList(msg_id) => {
                    if let Some(HistoryMedia::TodoList(todo)) = self
                        .find_loaded_message(msg_id)
                        .and_then(|m| m.media.as_ref())
                        .cloned()
                    {
                        self.todo_box = Some(todo::EditTodoListBoxState::new_edit(msg_id, &todo));
                    }
                }
                InnerEvent::EditFactCheck(msg_id) => {
                    let current = backend
                        .as_layer233_extras()
                        .and_then(|ex| ex.cached_factcheck(peer_id, msg_id));
                    self.open_edit_factcheck_box(peer_id, msg_id, current.as_ref());
                }
                InnerEvent::ToggleTranscribe {
                    msg_id,
                    duration_secs,
                    is_round_video,
                } => {
                    let voice = (duration_secs, is_round_video);
                    self.toggle_transcribe((peer_id, msg_id), voice, backend, now_secs);
                }
                InnerEvent::RateTranscribe { msg_id, good } => {
                    self.rate_transcription((peer_id, msg_id), good, backend, now_secs);
                }
                InnerEvent::OpenWidget(msg_id) => {
                    if let Some(msg) = self.find_loaded_message(msg_id).cloned()
                        && let Some(HistoryMedia::Widget(ref w)) = msg.media
                    {
                        let html_bytes = w.html.as_deref().map(str::as_bytes).unwrap_or(&w.payload);
                        let mut host = tg_app_media::webview::widget_host::LiveWidgetHost::new(
                            peer_id, msg_id, html_bytes, false,
                        );
                        if let Some(ref helper_path) = self.widget_helper_path {
                            host.set_helper_executable(helper_path.clone());
                        }
                        if let Some(ref html) = w.html {
                            if let Err(err) = host.launch_webview(html) {
                                self.show_toast(
                                    tg_app_core::user_error::in_plain_words(&format!(
                                        "The widget could not be opened: {err}"
                                    )),
                                    now_secs,
                                );
                            } else {
                                self.show_toast(format!("{} is open.", w.title), now_secs);
                            }
                        } else {
                            host.state_machine.fail("The widget could not be opened.");
                            self.show_toast("The widget could not be opened.", now_secs);
                        }
                        self.active_widget_title = w.title.clone();
                        self.active_widget_query_status = None;
                        self.active_widget_host = Some(host);
                        self.widget_number += 1;
                    }
                }
                InnerEvent::OpenInvoice { msg_id, invoice_id } => {
                    out_action = Some(HistoryAction::OpenInvoice {
                        peer_id,
                        msg_id,
                        invoice_id,
                    });
                }
                InnerEvent::UnlockPaidMedia {
                    msg_id,
                    stars_amount,
                    title,
                } => {
                    out_action = Some(HistoryAction::UnlockPaidMedia {
                        peer_id,
                        msg_id,
                        stars_amount,
                        title,
                    });
                }
                InnerEvent::OpenStory { peer_id, story_id } => {
                    out_action = Some(HistoryAction::OpenStory { peer_id, story_id });
                }
                InnerEvent::OpenGiveawayInfo {
                    peer_id,
                    msg_id,
                    channel_id,
                    launch_msg_id,
                } => {
                    out_action = Some(HistoryAction::OpenGiveawayInfo {
                        peer_id,
                        msg_id,
                        channel_id,
                        launch_msg_id,
                    });
                }
                InnerEvent::OpenVideoStream {
                    msg_id,
                    call_id,
                    access_hash,
                    rtmp_stream,
                    title,
                } => {
                    out_action = Some(HistoryAction::OpenVideoStream {
                        peer_id,
                        msg_id,
                        call_id,
                        access_hash,
                        rtmp_stream,
                        title,
                    });
                }
            }
        }
        out_action
    }

    #[allow(clippy::too_many_arguments)]
    fn show_active_modals(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
        palette: &Palette,
        colors: &HistoryColors,
    ) -> Option<HistoryAction> {
        let mut out_action: Option<HistoryAction> = None;
        // The place whose field is on screen has all boxes that were opened from it.
        let in_chat = self.open_place.is_none();
        out_action = self
            .show_draft_options(ui, colors, &*backend, now_secs)
            .or(out_action);
        if let Some(ref mut box_state) = self.schedule_box
            && let Some(ev) = box_state.show(ui, colors, false)
        {
            self.schedule_box = None;
            let at = match ev {
                ScheduleBoxAction::Confirmed { target, .. } => Some(target.to_time_id()),
                ScheduleBoxAction::Cancelled => None,
            };
            self.time_chosen(at, peer_info, backend, now_secs);
        }

        if let Some(ref mut widget_host) = self.active_widget_host {
            let mut asks = Vec::new();
            let mut close_widget = false;
            let mut run_query = false;
            let mut poll_public = false;
            let mut toast_to_show: Option<String> = None;
            let w_peer = widget_host.peer_id;
            let w_msg = widget_host.msg_id;

            // Drain any inbound bridge messages emitted by the sandboxed WebView2 page.
            let inbound = widget_host.drain_messages();
            for msg in inbound {
                match msg {
                    tg_tgw::RendererToHostMsg::Size { height } => {
                        widget_host.on_resize(height.round() as i32);
                    }
                    tg_tgw::RendererToHostMsg::CopyText { text } => {
                        match tg_tgw::evaluate_copy_text(&text, true) {
                            tg_tgw::CopyTextDecision::Copy { text, note, .. } => {
                                if !text.is_empty() {
                                    ui.ctx().copy_text(text);
                                    toast_to_show = Some(note);
                                }
                            }
                            tg_tgw::CopyTextDecision::Refused(reason) => {
                                toast_to_show = Some(reason);
                            }
                        }
                    }
                    tg_tgw::RendererToHostMsg::OpenLink { url, telegram } => {
                        match route_widget_open_link(&url, telegram) {
                            Ok(action) => out_action = Some(action),
                            Err(reason) => toast_to_show = Some(reason),
                        }
                    }
                    tg_tgw::RendererToHostMsg::BotQuery {
                        request_id,
                        data,
                        wallet,
                    } => {
                        asks.push(box_questions::WidgetAsk::Query {
                            request_id,
                            data: data.into_bytes(),
                            with_wallet: wallet,
                        });
                    }
                    tg_tgw::RendererToHostMsg::Stopped { reason } => {
                        widget_host.state_machine.fail(reason);
                    }
                    _ => {}
                }
            }

            let _w_state = widget_host.state();
            let over = tg_ui::over::Over::page(ui.ctx(), "tg_sandboxed_widget");
            close_widget |= over.back();
            let w_title = self.active_widget_title.clone();
            let w_status = self.active_widget_query_status.clone();
            egui::Window::new(w_title.clone())
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ui.ctx(), |ui| {
                    ui.label("The widget has no access to the network and to your files.");
                    if let Some(reason) = widget_host.state_machine.stop_reason() {
                        ui.label(tg_app_core::user_error::in_plain_words(reason));
                    }
                    if let Some(ref status) = w_status {
                        ui.label(tg_app_core::user_error::in_plain_words(status));
                    }
                    ui.horizontal(|ui| {
                        if ui.button(tg_lang::tr::lng_send_button()).clicked() {
                            run_query = true;
                        }
                        if ui.button(tg_lang::tr::lng_menu_update()).clicked() {
                            poll_public = true;
                        }
                        if ui.button(tg_lang::tr::lng_close()).clicked() {
                            close_widget = true;
                        }
                    });
                });
            if run_query {
                asks.push(box_questions::WidgetAsk::Query {
                    request_id: 0,
                    data: b"ping".to_vec(),
                    with_wallet: false,
                });
            }
            if poll_public {
                asks.push(box_questions::WidgetAsk::PublicData);
            }
            if close_widget {
                widget_host.close();
                self.active_widget_host = None;
                self.widget_number += 1;
            }
            for ask in asks {
                self.ask_for_widget((w_peer, w_msg), ask, backend, now_secs);
            }
            if let Some(toast) = toast_to_show {
                self.show_toast(toast, now_secs);
            }
        }

        if let Some(ref mut box_state) = self.poll_box
            && let Some(ev) = box_state.show(ui, colors, false)
        {
            let poll = self.poll_box.take().map(Box::new);
            let made = match ev {
                CreatePollBoxAction::Submit(req) => Some((req, None)),
                CreatePollBoxAction::SubmitWithExtras(req, extras) => Some((req, Some(extras))),
                CreatePollBoxAction::Cancelled => None,
            };
            if let Some(made) = made {
                let out = Outgoing::Poll(Box::new(made), poll);
                self.send_out(out, peer_info, backend, now_secs);
            }
        }

        if let Some(ref mut box_state) = self.add_poll_option_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            if let AddPollOptionAction::Submit { msg_id, request } = ev {
                match backend.add_poll_option(peer_id, msg_id, request) {
                    Ok(updated) => {
                        self.list_mut().update_message_in_place(updated);
                        self.show_toast("Poll option added", now_secs);
                    }
                    Err(err) => self
                        .show_user_error(tg_app_core::user_error::add_poll_option(&err), now_secs),
                }
            }
            self.add_poll_option_box = None;
        }

        if let Some(ref mut editor) = self.rich_editor
            && (in_chat || editor.edit_msg_id().is_some())
            && let Some(ev) = editor.show_window(ui.ctx(), colors.is_night)
        {
            self.finish_rich_editor(ev, peer_id, backend, peer_info.summary.kind, now_secs);
        }

        if let Some(ref mut box_state) = self.location_box {
            if box_state.waits_for_country()
                && let Some(iso2) = backend.default_location_country_iso2()
            {
                box_state.put_country(&iso2);
            }
            let _ = box_state.poll_static_map_tile();
            if box_state.needs_tile_fetch() {
                let call = backend.load_static_map_tile_async(
                    box_state.lat,
                    box_state.lon,
                    compose_boxes::LOCATION_MAP_TILE_WIDTH,
                    compose_boxes::LOCATION_MAP_TILE_HEIGHT,
                    box_state.zoom,
                    1,
                    Some(ui.ctx().clone()),
                );
                box_state.start_static_map_tile_fetch(call);
                let _ = box_state.poll_static_map_tile();
            }
            // They come in the background.
            box_state.venues = match box_state.place_of_venues() {
                Some((lat, lon, query)) => backend.nearby_venues_for_coords(*lat, *lon, query),
                None => backend.nearby_venues(),
            };
            if let Some(ev) = box_state.show(ui, colors) {
                if let LocationPickerAction::Send(loc) = ev {
                    let req = SendMessageExtended {
                        media: Some(HistoryMedia::Location(loc)),
                        ..SendMessageExtended::default()
                    };
                    self.send_out(Outgoing::Messages(vec![req]), peer_info, backend, now_secs);
                }
                self.location_box = None;
            }
        }

        if let Some(ref mut box_state) = self.contact_box {
            box_state.set_contacts(backend.contacts());
        }
        if let Some(ref mut box_state) = self.contact_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            if let ShareContactAction::Share(contact) = ev {
                let req = SendMessageExtended {
                    media: Some(HistoryMedia::Contact(contact)),
                    ..SendMessageExtended::default()
                };
                self.send_out(Outgoing::Messages(vec![req]), peer_info, backend, now_secs);
            }
            self.contact_box = None;
        }

        if in_chat {
            self.end_files(
                ui,
                Some(FilePlace::chat(peer_id)),
                colors,
                backend,
                now_secs,
            );
        }

        let scheduled = self
            .open_place
            .as_ref()
            .filter(|open| open.place.scheduled)
            .map(|open| open.place.thread.peer_id());
        if let Some(ref mut box_state) = self.delete_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            if let DeleteConfirmAction::StopUpload(upload_id) = ev {
                backend.cancel_media_upload(upload_id);
            }
            if let DeleteConfirmAction::Confirm {
                msg_ids,
                revoke_for_everyone,
                remember,
            } = ev
            {
                if let Some(for_everyone) = remember {
                    self.delete_for_everyone = for_everyone;
                    self.remembered_delete = Some(for_everyone);
                }
                let done = match scheduled {
                    Some(chat) => backend.delete_scheduled_messages(chat, &msg_ids),
                    None => backend.delete_messages(peer_id, &msg_ids, revoke_for_everyone),
                };
                match done {
                    // The messages turn to dust where they are painted (TGB-3011); like
                    // `DeleteMessagesBox::deleteAndClear`, an ordinary delete shows no toast.
                    Ok(()) => {
                        self.list_mut().clear_selection();
                        self.remove_messages_with_effect(
                            ui.ctx(),
                            peer_id,
                            &msg_ids,
                            peer_info.summary.kind,
                        );
                    }
                    Err(error) => self.show_user_error(
                        tg_app_core::user_error::delete_messages(
                            &error,
                            msg_ids.len(),
                            scheduled.is_some(),
                        ),
                        now_secs,
                    ),
                }
            }
            self.delete_box = None;
        }

        self.show_drawing(ui, peer_id, now_secs, colors);

        if let Some(ref mut box_state) = self.report_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            match ev {
                ReportMessageAction::Submit {
                    msg_ids,
                    reason,
                    comment,
                } => {
                    let peer_id = box_state.peer_id;
                    self.report_shown((peer_id, msg_ids), reason, comment, backend, now_secs);
                }
                ReportMessageAction::Cancelled => {
                    self.report_box = None;
                }
            }
        }

        if let Some(ref mut box_state) = self.block_from_replies_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            let sender_name = box_state.sender_name.clone();
            if let BlockFromRepliesAction::Submit(req) = ev {
                match backend.block_from_replies(req) {
                    Ok(()) => {
                        if req.delete_message || req.delete_history {
                            let target_from =
                                self.find_loaded_message(req.msg_id).map(|m| m.from_id);
                            let to_remove: Vec<MsgId> = if req.delete_history
                                && let Some(from_id) = target_from
                            {
                                self.list()
                                    .messages()
                                    .iter()
                                    .filter(|m| m.from_id == from_id || m.id == req.msg_id)
                                    .map(|m| m.id)
                                    .collect()
                            } else {
                                vec![req.msg_id]
                            };
                            self.remove_messages_with_effect(
                                ui.ctx(),
                                peer_id,
                                &to_remove,
                                peer_info.summary.kind,
                            );
                        }
                        let name = tg_lang::bidi::isolate(&sender_name);
                        self.show_toast(format!("Blocked {name} from Replies"), now_secs);
                    }
                    Err(err) => self.show_user_error(
                        tg_app_core::user_error::chat_silent("contacts.blockFromReplies", &err),
                        now_secs,
                    ),
                }
            }
            self.block_from_replies_box = None;
        }

        // Layer-233 modals: EditTodoListBox, AddTodoListTasksBox, AboutSponsoredBox,
        // ReportSponsoredBox, and EditFactCheckBox.
        if let Some(ref mut box_state) = self.todo_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            let list = self.todo_box.take();
            match ev {
                todo::EditTodoListBoxAction::Create(req) => {
                    let out = Outgoing::Checklist(req, list.map(Box::new));
                    self.send_out(out, peer_info, backend, now_secs);
                }
                todo::EditTodoListBoxAction::SaveEdit { msg_id, request } => {
                    if let Some(ex) = backend.as_layer233_extras_mut() {
                        match ex.edit_todo_list(peer_id, msg_id, request) {
                            Ok(updated) => {
                                self.list_mut().update_message_in_place(updated);
                                self.show_toast("Checklist updated", now_secs);
                            }
                            Err(err) => self.show_user_error(
                                tg_app_core::user_error::edit_message(&err),
                                now_secs,
                            ),
                        }
                    }
                }
                todo::EditTodoListBoxAction::Cancelled => {}
            }
        }

        if let Some(ref mut box_state) = self.add_todo_tasks_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            if let todo::AddTodoListTasksBoxAction::Append { msg_id, items } = ev
                && let Some(ex) = backend.as_layer233_extras_mut()
            {
                match ex.append_todo_list(peer_id, msg_id, items) {
                    Ok(Some(updated)) => {
                        self.list_mut().update_message_in_place(updated);
                        self.show_toast("Tasks added to checklist", now_secs);
                    }
                    Ok(None) => {}
                    Err(err) => self.show_toast(
                        tg_app_core::user_error::toast_error("history", &err),
                        now_secs,
                    ),
                }
            }
            self.add_todo_tasks_box = None;
        }

        if let Some(ref mut box_state) = self.about_sponsored_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            if let sponsored::AboutSponsoredBoxAction::OpenAdsPlatform(url) = ev {
                out_action = Some(HistoryAction::OpenLink(url));
            }
            self.about_sponsored_box = None;
        }

        if let Some(ref mut box_state) = self.report_sponsored_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            match ev {
                sponsored::ReportSponsoredBoxAction::ChooseOption { random_id, option } => {
                    self.report_ad(random_id, option, backend, now_secs);
                }
                sponsored::ReportSponsoredBoxAction::Close => {
                    self.report_sponsored_box = None;
                }
            }
        }

        if in_chat
            && let Some(ref mut box_state) = self.calendar_box
            && let Some(ev) = box_state.show_in_history(ui, colors, |pid, y, m| {
                tg_app_core::info::later::read_list(
                    || backend.search_results_calendar(pid, y, m),
                    Result::is_err,
                    || backend.calendar_state(pid, y, m),
                )
            })
        {
            if let CalendarBoxAction::JumpToDate { msg_id, .. } = ev {
                let jump_id = if msg_id.is_regular() {
                    msg_id
                } else {
                    MsgId::SHOW_AT_END
                };
                self.list_mut().jump_to_message(
                    jump_id,
                    backend,
                    peer_info.summary.kind,
                    (now_secs.max(0.0) * 1000.0) as i64,
                );
            }
            self.calendar_box = None;
        }

        if let Some(ref mut box_state) = self.edit_caption_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            let mut close = true;
            if let edit_caption::EditCaptionAction::Submit {
                peer_id: target_peer,
                msg_id,
                request,
            } = ev
            {
                match backend.edit_message_media(target_peer, msg_id, request) {
                    Ok(EditStart::Saving) => {
                        box_state.saving = true;
                        close = false;
                        self.submitted_captions.push((target_peer, msg_id));
                    }
                    Ok(EditStart::Saved(updated)) => {
                        self.list_mut().update_message_in_place(*updated);
                        self.show_toast("Caption updated", now_secs);
                    }
                    Err(err) => {
                        self.show_user_error(tg_app_core::user_error::edit_message(&err), now_secs)
                    }
                }
            }
            if close {
                self.edit_caption_box = None;
            }
        }

        if let Some(ref mut box_state) = self.edit_factcheck_box
            && let Some(ev) = box_state.show(ui, colors)
        {
            let new_text = match ev {
                factcheck::EditFactCheckBoxAction::Save { msg_id, text } => Some((msg_id, text)),
                factcheck::EditFactCheckBoxAction::Remove { msg_id } => {
                    Some((msg_id, tg_text::TextWithEntities::simple("")))
                }
                factcheck::EditFactCheckBoxAction::Cancelled => None,
            };
            if let Some((msg_id, text)) = new_text {
                let peer_id = box_state.peer_id;
                self.write_fact_check((peer_id, msg_id), text, backend, now_secs);
            } else {
                self.edit_factcheck_box = None;
            }
        }
        if let Some(mut jr_box) = self.join_requests_box.take() {
            let mut keep_open = true;
            let over = tg_ui::over::Over::page(ui.ctx(), "tg_hist_join_requests_modal");
            let ui_colors = colors.ui_colors();
            let modal_w = 400.0_f32.min((ui.ctx().content_rect().width() - 32.0).max(260.0));
            egui::Area::new(egui::Id::unique("tg_hist_join_requests_modal"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ui.ctx(), |ui| {
                    egui::Frame::NONE
                        .fill(colors.bar_bg)
                        .stroke(Stroke::new(1.0, colors.divider))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_min_width(modal_w);
                            ui.set_max_width(modal_w);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(tg_lang::tr::lng_manage_peer_requests())
                                        .font(FontId::proportional(16.0))
                                        .color(colors.bold_fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button(tg_lang::tr::lng_close()).clicked() {
                                            keep_open = false;
                                        }
                                    },
                                );
                            });
                            ui.add_space(8.0);
                            egui::ScrollArea::vertical()
                                .max_height(360.0)
                                .show(ui, |ui| {
                                    if let Some(act) =
                                        jr_box.show_body_history(ui, backend, &ui_colors)
                                    {
                                        match act {
                                            JoinRequestsAction::SingleResolved {
                                                approved, ..
                                            } => {
                                                self.show_toast(
                                                    if approved {
                                                        "Join request approved"
                                                    } else {
                                                        "Join request dismissed"
                                                    },
                                                    now_secs,
                                                );
                                            }
                                            JoinRequestsAction::AllResolved { count, approved } => {
                                                self.show_toast(
                                                    if approved {
                                                        format!("Approved {count} join request(s)")
                                                    } else {
                                                        format!("Dismissed {count} join request(s)")
                                                    },
                                                    now_secs,
                                                );
                                            }
                                        }
                                    }
                                });
                        });
                });
            if over.back() {
                keep_open = false;
            }
            if keep_open {
                self.join_requests_box = Some(jr_box);
            }
        }

        // Embedded Telegram Premium Limits modal (`business::premium::PremiumLimitsView`).
        if let Some((ref mut limits_view, ref mut snap, ref mut asks)) = self.premium_limits_modal {
            let screen = ui.ctx().content_rect();
            let modal_w = (screen.width() - 48.0).clamp(360.0, 520.0);
            let modal_h = (screen.height() - 64.0).clamp(380.0, 560.0);
            let modal_pos = Pos2::new(
                screen.center().x - modal_w * 0.5,
                screen.center().y - modal_h * 0.5,
            );
            let over = tg_ui::over::Over::page(ui.ctx(), "tg_hist_premium_limits_modal");
            let mut close_modal = over.back();
            let mut toast_msg = None;

            egui::Area::new(egui::Id::unique("tg_hist_premium_limits_backdrop"))
                .order(egui::Order::Foreground)
                .fixed_pos(screen.min)
                .show(ui.ctx(), |ui| {
                    let (_, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                    tg_ui::dim::dim(ui.painter(), screen, 1.0);
                    if over.beside(resp.clicked()) {
                        close_modal = true;
                    }
                });

            egui::Area::new(egui::Id::unique("tg_hist_premium_limits_modal"))
                .order(egui::Order::Tooltip)
                .fixed_pos(modal_pos)
                .show(ui.ctx(), |ui| {
                    Frame::NONE
                        .fill(palette.window_bg)
                        .stroke(Stroke::new(1.0, palette.divider))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(modal_w - 28.0, modal_h - 28.0));
                            ui.set_max_size(Vec2::new(modal_w - 28.0, modal_h - 28.0));
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Telegram Premium Limits")
                                        .size(15.0)
                                        .strong()
                                        .color(palette.window_bold_fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button(tg_lang::tr::lng_close()).clicked() {
                                            close_modal = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical()
                                .id_salt("tg_hist_premium_limits_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if let Some(PremiumSettingsAction::Toast(msg)) =
                                        limits_view.show(ui, snap, asks, palette)
                                    {
                                        toast_msg = Some(msg);
                                    }
                                });
                        });
                });

            if let Some(msg) = toast_msg {
                self.show_toast(msg, now_secs);
            }
            if close_modal {
                self.premium_limits_modal = None;
            }
        }

        // Seen-By group read receipts modal (`messages.getMessageReadParticipants`).
        if let Some(mut modal) = self.seen_by_modal.take()
            && !modal.show(ui, ui.max_rect(), colors)
        {
            self.seen_by_modal = Some(modal);
        }

        // Who-Reacted peer list modal (`info::reactions_list::ReactionsListWidget`).
        if let Some(mut modal) = self.who_reacted_modal.take() {
            let act = modal.show_modal(ui, colors);
            match act {
                Some(ReactionsListAction::Close) => {}
                Some(ReactionsListAction::SelectFilter(filter)) => {
                    modal.select(filter.clone());
                    self.who_reacted_modal = Some(modal);
                    self.ask_reactors(filter, None, backend, now_secs);
                }
                Some(ReactionsListAction::LoadMore(cursor)) => {
                    let filter = modal.active_filter.clone();
                    self.who_reacted_modal = Some(modal);
                    self.ask_reactors(filter, Some(cursor), backend, now_secs);
                }
                Some(ReactionsListAction::OpenPeer(target_peer)) => {
                    out_action = Some(HistoryAction::OpenPeerProfile(target_peer));
                }
                Some(ReactionsListAction::TogglePaidPrivacy(privacy)) => {
                    if let Some(ch) = backend.as_chat_helpers_backend_mut() {
                        match ch.toggle_paid_reaction_privacy(modal.peer_id, modal.msg_id, privacy)
                        {
                            Ok(_) => {
                                modal.paid_privacy = Some(privacy);
                                let label = if matches!(
                                    privacy,
                                    tg_app_core::chat_helpers::backend::PaidReactionPrivacy::Anonymous
                                ) {
                                    "Paid reaction set to Anonymous"
                                } else {
                                    "Shown in Paid Top Senders"
                                };
                                self.show_toast(label, now_secs);
                            }
                            Err(err) => {
                                modal.error =
                                    tg_app_core::user_error::paid_reaction_privacy(&err).into_text()
                            }
                        }
                    }
                    self.who_reacted_modal = Some(modal);
                }
                Some(ReactionsListAction::ReportReaction(reaction_peer_id)) => {
                    if let Some(ch) = backend.as_chat_helpers_backend() {
                        match ch.report_reaction(modal.peer_id, modal.msg_id, reaction_peer_id) {
                            Ok(_) => {
                                self.show_toast(tg_lang::tr::lng_report_spam_done(), now_secs);
                            }
                            Err(err) => {
                                modal.error =
                                    tg_app_core::user_error::report_reaction(&err).into_text()
                            }
                        }
                    }
                    self.who_reacted_modal = Some(modal);
                }
                Some(ReactionsListAction::DeleteParticipantReaction(participant_id)) => {
                    if let Some(ch) = backend.as_chat_helpers_backend_mut() {
                        match ch.delete_participant_reaction(
                            modal.peer_id,
                            modal.msg_id,
                            participant_id,
                        ) {
                            Ok(()) => {
                                modal.remove_participant_entries(participant_id);
                                self.show_toast("Reaction removed", now_secs);
                            }
                            Err(err) => {
                                modal.error =
                                    tg_app_core::user_error::delete_participant_reactions(&err)
                                        .into_text()
                            }
                        }
                    }
                    self.who_reacted_modal = Some(modal);
                }
                Some(ReactionsListAction::DeleteParticipantReactions(participant_id)) => {
                    if let Some(ch) = backend.as_chat_helpers_backend_mut() {
                        match ch.delete_participant_reactions(modal.peer_id, participant_id) {
                            Ok(_) => {
                                modal.remove_participant_entries(participant_id);
                                self.show_toast("Removed participant reactions", now_secs);
                            }
                            Err(err) => {
                                modal.error =
                                    tg_app_core::user_error::delete_participant_reactions(&err)
                                        .into_text()
                            }
                        }
                    }
                    self.who_reacted_modal = Some(modal);
                }
                None => {
                    self.who_reacted_modal = Some(modal);
                }
            }
        }

        // WP-28 modals: TranslateBox, Compose with AI, Sticker Creator, Self-Destruct TTL, View-Once Viewer.
        let modal_palette = colors.ui_colors();

        if let Some(mut modal) = self.translate_box.take() {
            match modal.show(ui, &modal_palette) {
                Some(TranslateBoxAction::Copy(text)) => {
                    ui.ctx().copy_text(text);
                    self.show_toast("Translation copied", now_secs);
                }
                Some(TranslateBoxAction::Close) => {}
                None => self.translate_box = Some(modal),
            }
        }

        if let Some(mut modal) = self.compose_ai_box.take() {
            match modal.show(ui, &modal_palette) {
                Some(ComposeAiBoxAction::Apply(applied)) => {
                    self.compose.text = applied.text.clone();
                    self.compose.rich_edit.set_text_with_entities(applied);
                    self.compose.focus_requested = true;
                    self.show_toast("Applied AI compose result", now_secs);
                }
                Some(ComposeAiBoxAction::Close) => {}
                None => self.compose_ai_box = Some(modal),
            }
        }

        if let Some(mut modal) = self.about_cocoon_box.take() {
            let paused = !self.effects_animations_enabled || !self.effects_chat_enabled;
            match modal.show(ui, &modal_palette, paused) {
                Some(AboutCocoonAction::OpenLink(url)) => {
                    out_action = Some(HistoryAction::OpenLink(url.clone()));
                    self.show_toast(format!("Opening {url}"), now_secs);
                    self.about_cocoon_box = Some(modal);
                }
                Some(AboutCocoonAction::Close) => {}
                None => self.about_cocoon_box = Some(modal),
            }
        }

        if let Some(mut modal) = self.sticker_creator_box.take() {
            match modal.show(ui, &modal_palette) {
                Some(StickerCreatorAction::Cancelled) => {}
                None => self.sticker_creator_box = Some(modal),
            }
        }
        self.ask_for_boxes(backend, now_secs);

        if let Some(mut modal) = self.self_destruct_box.take() {
            let outcome = if let Some(sd_be) = backend.as_self_destruct_backend() {
                modal.show(ui, sd_be, &modal_palette)
            } else {
                let mut fallback = tg_app_info::boxes::self_destruct::MockSelfDestructStore::new();
                modal.show(ui, &mut fallback, &modal_palette)
            };
            match outcome {
                Some(SelfDestructionBoxAction::Saved { .. }) => {
                    self.show_toast("Self-destruct TTL updated", now_secs);
                }
                Some(SelfDestructionBoxAction::Cancelled) => {}
                None => self.self_destruct_box = Some(modal),
            }
        }

        self.show_view_once(ui, backend, colors, now_secs);

        // Poll Voters list modal (`info::reactions_list::PollVotersWidget`).
        if let Some(mut modal) = self.poll_voters_modal.take() {
            let act = modal.show_modal(ui, colors);
            match act {
                Some(PollVotersAction::Close) => {}
                Some(PollVotersAction::SelectOption(opt_idx)) => {
                    modal.select(opt_idx);
                    self.poll_voters_modal = Some(modal);
                    self.ask_voters(opt_idx, None, backend, now_secs);
                }
                Some(PollVotersAction::LoadMore(cursor)) => {
                    let option = modal.active_option;
                    self.poll_voters_modal = Some(modal);
                    self.ask_voters(option, Some(cursor), backend, now_secs);
                }
                Some(PollVotersAction::OpenPeer(target_peer)) => {
                    out_action = Some(HistoryAction::OpenPeerProfile(target_peer));
                }
                Some(PollVotersAction::ReloadResults) => {
                    let of_poll = (modal.peer_id, modal.msg_id);
                    self.poll_voters_modal = Some(modal);
                    self.reload_poll(of_poll, backend, now_secs);
                }
                Some(PollVotersAction::LoadStats { dark }) => {
                    let of_poll = (modal.peer_id, modal.msg_id);
                    self.poll_voters_modal = Some(modal);
                    self.ask_poll_stats(of_poll, dark, backend, now_secs);
                }
                None => {
                    self.poll_voters_modal = Some(modal);
                }
            }
        }
        self.show_paid_stars(ui, backend, colors, now_secs)
            .or(out_action)
    }

    /// Whether one of `msg_ids` has media with a self-destruct timer, which is never forwarded.
    fn has_timed_media(&self, msg_ids: &[MsgId]) -> bool {
        msg_ids
            .iter()
            .filter_map(|&id| self.find_loaded_message(id))
            .any(|msg| msg.extra.has_timer())
    }

    fn find_loaded_message(&self, msg_id: MsgId) -> Option<&HistoryMessage> {
        self.list().messages().iter().find(|m| m.id == msg_id)
    }

    /// Whether a view-once voice or round video message is open: the window is protected from
    /// screen capture meanwhile, like the media viewer.
    #[must_use]
    pub const fn is_view_once_open(&self) -> bool {
        self.view_once.is_some()
    }

    /// Opens a view-once voice or round video message.
    pub fn open_view_once(&mut self, message: &HistoryMessage, chat_title: &str) {
        self.view_once = view_once::ViewOnceLayer::for_message(message, chat_title);
    }

    /// Escape closes the view-once layer. Returns whether it was open.
    pub fn close_view_once(&mut self) -> bool {
        self.view_once
            .as_mut()
            .map(view_once::ViewOnceLayer::request_close)
            .is_some()
    }

    /// Closes the view-once layer at once (another chat, the passcode lock): a received message
    /// that was played is used up.
    pub fn finish_view_once<B: HistoryBackend + ?Sized>(&mut self, backend: &mut B) {
        if let Some(mut layer) = self.view_once.take() {
            let outcome = layer.close(self.list_mut().media_runtime_mut());
            self.apply_view_once_outcome(&layer, outcome, backend);
        }
    }

    /// Call after every frame of the window: the view-once layer ends when nothing painted it, for
    /// example because its chat was closed or something else took its place.
    pub fn finish_view_once_out_of_sight<B: HistoryBackend + ?Sized>(&mut self, backend: &mut B) {
        if !std::mem::take(&mut self.view_once_painted) {
            self.finish_view_once(backend);
        }
    }

    fn show_view_once(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn HistoryBackend,
        colors: &HistoryColors,
        now_secs: f64,
    ) {
        let Some(mut layer) = self.view_once.take() else {
            return;
        };
        self.view_once_painted = true;
        let outcome = layer.show(
            ui,
            self.list_mut().media_runtime_mut(),
            &*backend,
            colors,
            now_secs,
        );
        self.apply_view_once_outcome(&layer, outcome, backend);
        match outcome {
            view_once::ViewOnceOutcome::Open | view_once::ViewOnceOutcome::Viewed => {
                self.view_once = Some(layer);
            }
            view_once::ViewOnceOutcome::Closed { .. } => {}
            view_once::ViewOnceOutcome::Failed => self.show_user_error(
                tg_app_core::user_error::open_media("view-once message did not load"),
                now_secs,
            ),
        }
    }

    fn apply_view_once_outcome<B: HistoryBackend + ?Sized>(
        &mut self,
        layer: &view_once::ViewOnceLayer,
        outcome: view_once::ViewOnceOutcome,
        backend: &mut B,
    ) {
        let (peer_id, msg_id) = (layer.peer_id(), layer.msg_id());
        let done = match outcome {
            view_once::ViewOnceOutcome::Viewed => backend.mark_ttl_media_viewed(peer_id, msg_id),
            view_once::ViewOnceOutcome::Closed { burn: true } => {
                if let Some(mut copy) = self.find_loaded_message(msg_id).cloned() {
                    copy.extra.ttl_viewed = true;
                    self.list_mut().update_message_in_place(copy);
                }
                backend.expire_ttl_media(peer_id, msg_id)
            }
            _ => Ok(()),
        };
        if let Err(err) = done {
            tracing::warn!(msg = msg_id.0, "view-once message not reported: {err}");
        }
    }

    /// `CreateModerateMessagesBox` for `msg_ids`; `None` when one of them is by nobody who can be
    /// reported or banned.
    fn moderation_of(
        &self,
        msg_ids: &[MsgId],
        peer_info: &HistoryPeerInfo,
        backend: &dyn HistoryBackend,
    ) -> Option<HistoryAction> {
        let mut raw_ids = Vec::with_capacity(msg_ids.len());
        let mut participants: Vec<tg_app_info::boxes::moderate_messages::ModerateParticipant> =
            Vec::new();
        for &mid in msg_ids {
            raw_ids.push(mid.0);
            if let Some(msg) = self.find_loaded_message(mid) {
                let author_id = msg.from_id;
                let can_ban = backend.moderated_author(peer_info.summary.id, author_id)?;
                let author_name = if msg.sender_name.trim().is_empty() {
                    format!("User {}", author_id.bare())
                } else {
                    msg.sender_name.clone()
                };
                if let Some(existing) = participants.iter_mut().find(|p| p.peer_id == author_id) {
                    existing.selected_msg_ids.push(mid.0);
                } else {
                    participants.push(tg_app_info::boxes::moderate_messages::ModerateParticipant {
                        peer_id: author_id,
                        name: author_name,
                        username: None,
                        selected_msg_ids: vec![mid.0],
                        total_messages_count: None,
                        can_ban,
                        can_delete_all: true,
                    });
                }
            }
        }
        (!raw_ids.is_empty()).then(|| HistoryAction::OpenModerateMessages {
            peer_id: peer_info.summary.id,
            peer_title: peer_info.summary.title.clone(),
            message_ids: raw_ids,
            participants,
        })
    }

    /// Whether deleting `msg_ids` asks about their authors, too: report, delete all, ban
    /// (`CanCreateModerateMessagesBox`).
    fn deleting_moderates(
        &self,
        msg_ids: &[MsgId],
        peer_info: &HistoryPeerInfo,
        backend: &dyn HistoryBackend,
    ) -> bool {
        let group = peer_info.summary.id;
        let moderated = |&id: &MsgId| {
            self.find_loaded_message(id).is_some_and(|msg| {
                inner::can_moderate_message(msg, peer_info)
                    && backend.moderated_author(group, msg.from_id).is_some()
            })
        };
        // Nobody is banned from a basic group (`HistoryItem::suggestBanReport`).
        let supergroup = peer_info.summary.id.kind() == PeerKind::Channel;
        supergroup && !msg_ids.is_empty() && msg_ids.iter().all(moderated)
    }

    /// Tells how the checkbox of the box about deleting starts (the setting of the program).
    pub const fn set_delete_for_everyone(&mut self, by_default: bool) {
        self.delete_for_everyone = by_default;
    }

    /// The choice the person asked to remember since the last call.
    pub const fn take_remembered_delete(&mut self) -> Option<bool> {
        self.remembered_delete.take()
    }

    /// `DeleteMessagesBox` for `msg_ids` of the open chat (TGB-3052).
    fn delete_box_for(
        &self,
        msg_ids: Vec<MsgId>,
        peer_info: &HistoryPeerInfo,
        is_bot: bool,
        now_unix: i64,
        backend: &dyn HistoryBackend,
    ) -> DeleteConfirmBoxState {
        let summary = &peer_info.summary;
        let chat = delete_box::DeleteChat::from_peer(
            summary.id,
            summary.kind,
            &summary.title,
            // Nobody else has a message that is only scheduled.
            summary.is_saved_messages || self.list().is_scheduled(),
            is_bot,
            peer_info.can_delete,
            backend.delete_partner(summary.id),
        );
        let chat = chat.of_messages(&msg_ids, || {
            let old_group = backend.migrated_from(summary.id)?;
            Some(backend.peer_info(old_group)?.can_delete)
        });
        let limits = backend.revoke_limits();
        let known: Option<Vec<_>> = msg_ids
            .iter()
            .map(|&id| backend.delete_item_of(summary.id, id))
            .collect();
        let state = match known {
            Some(items) => {
                DeleteConfirmBoxState::new(msg_ids, &chat, Some(&items), now_unix, limits)
            }
            None => {
                let messages = self.list().messages();
                DeleteConfirmBoxState::for_messages(msg_ids, &chat, messages, now_unix, limits)
            }
        };
        state.starting_for_everyone(self.delete_for_everyone)
    }

    fn show_toast(&mut self, message: impl Into<String>, now_secs: f64) {
        let Some(message) = tg_app_core::user_error::visible_toast_text(message.into()) else {
            return;
        };
        let seconds = tg_app_core::ui_toast::seconds(&message);
        self.status_toast.show(message, seconds, now_secs);
    }

    /// [`Self::show_toast`] for a note about a payment: other notes do not push it out.
    fn show_payment_toast(&mut self, message: impl Into<String>, now_secs: f64) {
        if let Some(message) = tg_app_core::user_error::visible_toast_text(message.into()) {
            let seconds = tg_app_core::ui_toast::seconds(&message);
            self.status_toast.show_payment(message, seconds, now_secs);
        }
    }

    fn paint_status_toast(&mut self, ui: &mut Ui, list_rect: Rect, now_secs: f64) {
        let Some(text) = self.status_toast.at(now_secs) else {
            return;
        };
        // Over an open box too: its notes are about the box.
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("tg_chat_note"));
        let painter = ui.ctx().layer_painter(layer).with_clip_rect(list_rect);
        tg_app_core::ui_toast::paint(&painter, list_rect, text);
        ui.ctx().request_repaint();
    }

    fn render_empty_placeholder(
        &self,
        ui: &mut Ui,
        palette: &Palette,
        strings: &dyn Strings,
    ) -> Option<HistoryAction> {
        let rect = ui.max_rect();
        let colors = crate::history::look::history_colors(palette);
        ui.painter().rect_filled(rect, 0.0, colors.canvas_bg);
        ui.centered_and_justified(|ui| {
            Frame::NONE
                .fill(colors.service_bg)
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::symmetric(16, 8))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(strings.select_chat_prompt())
                            .size(13.5)
                            .color(colors.service_fg),
                    );
                });
        });
        None
    }
}

/// Maps a sandboxed widget `OpenLink` bridge message through `tg_tgw::evaluate_link_open` into a
/// [`HistoryAction`], ensuring `LinkPolicyDecision::ConfirmExternal` routes through the hidden-link
/// confirmation flow (`force_confirm: true`) instead of opening immediately.
pub(crate) fn route_widget_open_link(url: &str, telegram: bool) -> Result<HistoryAction, String> {
    match tg_tgw::evaluate_link_open(url, telegram, true, false) {
        tg_tgw::LinkPolicyDecision::OpenTelegram { url: u, .. } => Ok(HistoryAction::OpenLink(u)),
        tg_tgw::LinkPolicyDecision::ConfirmExternal { url: u, .. } => {
            Ok(HistoryAction::OpenHiddenLink {
                url: u,
                force_confirm: true,
            })
        }
        tg_tgw::LinkPolicyDecision::Refused(reason)
        | tg_tgw::LinkPolicyDecision::Dropped(reason) => Err(reason),
    }
}

#[cfg(test)]
mod seca_widget_link_tests {
    use super::*;

    #[test]
    fn seca_a1_widget_confirm_external_routes_to_forced_hidden_link_confirm() {
        assert_eq!(
            route_widget_open_link("https://example.org/docs", false),
            Ok(HistoryAction::OpenHiddenLink {
                url: "https://example.org/docs".to_owned(),
                force_confirm: true,
            })
        );
        assert_eq!(
            route_widget_open_link("https://t.me/telegram", true),
            Ok(HistoryAction::OpenLink("https://t.me/telegram".to_owned()))
        );
        assert!(route_widget_open_link("file:///C:/Windows/calc.exe", false).is_err());
        assert!(route_widget_open_link("javascript:alert(1)", false).is_err());
    }
}
