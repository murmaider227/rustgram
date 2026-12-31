//! Main authenticated shell widget: vertical folders sidebar, dialogs | main | third column,
//! resizable splitters, floating connection indicator, and unified screen composition.
//!
//! Port origin: `Telegram/SourceFiles/mainwidget.h` and `Telegram/SourceFiles/mainwidget.cpp`.

use egui::{
    Area, Color32, CornerRadius, CursorIcon, Frame, Id, Order, Pos2, Rect, Sense, Stroke, Ui,
    UiBuilder, Vec2,
};
use tg_audio::{AudioMsgId, FullMsgId};
use tg_core::settings::{AutoplaySettings, CoreSettings, PowerSavingFlags};
use tg_emoji::EmojiTextureCache;
use tg_theme::{Color as ThemeColor, EmbeddedType};
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::tg_style::{DefaultPaletteResolver, st};
use tg_ui::theme::Colors;

use crate::window::adaptive::{
    COLUMN_MIN_WIDTH_LEFT, COLUMN_MIN_WIDTH_MAIN, COLUMN_MIN_WIDTH_THIRD, HISTORY_RESIZE_WIDTH,
    WindowLayout, dialogs_drag_to_ratio, minimal_three_column_width,
};
use crate::window::connecting_widget::{ConnectionIndicator, ConnectionWidgetAction};
use crate::window::section::{InfoTab, SectionMemento, SectionShow, SettingsPage};
use crate::window::session_controller::{SessionController, ShownState};
use crate::window::undo_toast::{Places, UndoToast};
use tg_app_core::history::peer_menu::ChannelMove;
use tg_app_core::history::sections_model::ForwardOptions;
use tg_app_core::session_api::AppSession;
use tg_app_core::stand_in::backend::Backend;
use tg_app_core::stand_in::strings::Strings;
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error::UserFacingError;
use tg_app_core::webview::backend::MiniAppOrigin;
use tg_app_history::history::backend::HistoryBackend;
use tg_app_history::history::compose::ComposeMode;
use tg_app_history::history::inline_media::default_hardware_audio_enabled;
use tg_app_history::history::recording::ViewPlace;
use tg_app_history::history::sections_ui::HistorySectionKind;
use tg_app_history::history::{HistoryAction, HistoryWidget};
use tg_app_info::dialogs::layout::DialogColors;
use tg_app_info::dialogs::{DialogsPanel, DialogsPanelAction, DialogsShortcut};
use tg_app_info::info::{InfoWrapEvent, InfoWrapWidget};
use tg_app_info::statistics::{StatisticsScreen, StatisticsScreenHost};
use tg_app_media::media::style::MEDIA_PLAYER_HEIGHT;
use tg_app_media::media::{AudioPlayerBar, AudioPlayerBarEvent, MediaBackend};
use tg_app_media::stories::{AppStoriesHost, StoriesSearchSlot, StripPage};
use tg_app_settings::chat_helpers::{ChatHelpersEvent, FieldAutocompleteView, TabbedPanel};
use tg_app_settings::settings::advanced::AdvancedSubPanel;
use tg_app_settings::settings::backend::SettingsBackend;
use tg_app_settings::settings::main_page::{set_settings_search_open, settings_search_open};
use tg_app_settings::settings::widgets::{LayerBarClick, layer_top_bar};
use tg_app_settings::settings::{SettingsAction, SettingsController, SettingsSection};

/// High-level actions forwarded from [`MainWidget`] to [`crate::window::controller::WindowController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainWidgetAction {
    /// "Create new folder" of the chat list: the box of a new folder with these chats.
    CreateFolder(Vec<PeerId>),
    /// "Set Wallpaper" of a chat's menu: its theme and wallpaper (`toggleChooseChatTheme`).
    ChooseChatTheme(PeerId),
    /// The gear of the emoji and sticker panel: the settings of the sets.
    OpenStickerSetsSettings,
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
    /// Open the hamburger main menu drawer.
    OpenMainMenu,
    /// Open a chat in a separate window (`SessionController::showInNewWindow`).
    OpenInNewWindow(PeerId),
    /// Open proxy/connection modal box.
    OpenProxySettings,
    /// Retry connection immediately.
    RetryConnection,
    /// Toggle Day/Night theme mode.
    ToggleTheme,
    /// Apply a specific embedded theme and optional accent color selected inside Settings.
    ApplyTheme {
        /// Selected embedded theme kind.
        kind: EmbeddedType,
        /// Optional accent override.
        accent: Option<ThemeColor>,
    },
    /// Apply a new UI language code chosen in Settings.
    ApplyLanguage(String),
    /// Toggle vertical folders sidebar.
    ToggleFoldersSidebar,
    /// Open passcode setup modal.
    OpenPasscodeSetup,
    /// Immediately lock the app with passcode.
    LockNow,
    /// Open "Privacy and Security", where the local passcode is.
    OpenPrivacySettings,
    /// Open Log Out confirmation modal.
    RequestLogout,
    /// Ask "Restart now?" for a new interface scale (Settings > Default interface scale).
    ConfirmScaleRestart(i32),
    /// Save the font of the interface and restart the app.
    RestartWithFont(String),
    /// Show the pack of a clicked sticker (`StickerSetBox`).
    OpenStickerSet(tg_app_core::history::backend::StickerSetId),
    /// Show the video of a message from a moment of it.
    OpenVideoAt {
        /// Peer owning the message.
        peer_id: PeerId,
        /// Message identifier.
        msg_id: MsgId,
        /// Milliseconds from the start.
        position_ms: i64,
    },
    /// Open media viewer (or audio player bar) for a history message attachment.
    OpenHistoryMedia {
        /// Owning peer id.
        peer_id: PeerId,
        /// Clicked message id.
        msg_id: MsgId,
        /// Optional album item index.
        album_index: Option<usize>,
    },
    /// Something of the menu of a topic: its window, how long it is muted, its tone.
    TopicCommand {
        /// The group.
        peer_id: PeerId,
        /// The topic.
        topic_root_id: MsgId,
        /// What.
        command: tg_app_core::history::sections_model::TopicCommand,
    },
    /// Ask before a topic is deleted with its messages.
    AskDeleteTopic {
        /// The group.
        peer_id: PeerId,
        /// The topic.
        topic_root_id: MsgId,
    },
    /// Covered media for adults was clicked in a chat: ask before it is shown.
    AskSensitive {
        /// Chat of the message.
        peer_id: PeerId,
        /// The message.
        msg_id: MsgId,
    },
    /// The server does not let this chat be shown: tell the user why.
    PeerUnavailable {
        /// The server's reason.
        reason: String,
        /// The chat was open when it became restricted, so it was closed.
        was_open: bool,
    },
    /// Route a clicked link (internal `tg://`/`t.me/`, Instant View, or system browser).
    OpenLink(String),
    /// Search a tag, in the channel it names or in every chat.
    SearchTag(String),
    /// Route a clicked hidden link (`messageEntityTextUrl`) or widget `ConfirmExternal` link
    /// through scheme validation and confirmation before opening externally.
    OpenHiddenLink {
        /// Target URL.
        url: String,
        /// If `true`, always require confirmation even on whitelisted domains (e.g. widget bridge).
        force_confirm: bool,
    },
    /// Open a Bot Mini App (or embedded HTML5 Game WebView).
    OpenMiniApp {
        /// Target bot peer id.
        bot_id: PeerId,
        /// Optional explicit button or game WebView URL.
        url: Option<String>,
        /// Optional deep-link `start_param` payload.
        start_param: Option<String>,
        /// Show the `confirmOpen` box first unless the bot is verified or trusted.
        confirm_open: bool,
        /// What was clicked, and in which chat.
        origin: MiniAppOrigin,
    },
    /// Open the peer picker filtered by `peer_types` for a `switch_inline` button (`api_bot.cpp`).
    SwitchInlineChooseChat {
        /// Target bot peer id.
        bot_id: PeerId,
        /// Target bot username without leading `@`.
        bot_username: String,
        /// Pre-filled inline query text.
        query: String,
        /// Allowed destination chat types (`PeerTypes::empty()` allows all sendable chats).
        peer_types: tg_bots::markup::PeerTypes,
    },
    /// Switch directly to `target_peer` and prefill `@bot_username query` in its compose field.
    SwitchInlineToPeer {
        /// Destination chat peer id.
        target_peer: PeerId,
        /// Target bot peer id.
        bot_id: PeerId,
        /// Target bot username without leading `@`.
        bot_username: String,
        /// Pre-filled inline query text.
        query: String,
    },
    /// Open `ModerateMessagesBox` from a group/channel message context menu.
    OpenModerateMessages {
        /// Group / supergroup / channel peer id.
        peer_id: PeerId,
        /// Chat display title.
        peer_title: String,
        /// Selected message IDs.
        message_ids: Vec<i32>,
        /// Distinct participants authoring the selected messages.
        participants: Vec<tg_app_info::boxes::moderate_messages::ModerateParticipant>,
    },
    /// Open `MusicAttachBox` from the compose attach menu (`boxes/music_attach_box.cpp`).
    OpenMusicAttach(PeerId),
    /// Forward an Info/Profile action (modal boxes, shared media, statistics, boosts, mini app).
    InfoEvent(InfoWrapEvent),
    /// Open the Payments / Stars / Gifts / Premium / Affiliate / Checkout overlay.
    OpenPayments {
        /// Target payments screen.
        screen: tg_app_info::payments::PaymentsScreen,
        /// Optional invoice slug, message invoice reference, passport URI, unique gift slug, or paid media payload.
        slug: Option<String>,
    },
    /// Open the Telegram Business overlay.
    OpenBusiness,
    /// Open `EditPeerColorBox` for the currently signed-in user.
    OpenEditSelfColor,
    /// Open the story composer, or the box with story drafts.
    OpenStoryBox {
        /// The drafts, not the composer.
        drafts: bool,
    },
    /// Open a specific peer's story viewer from an interactive Story bubble.
    OpenStory {
        /// Story owner peer ID.
        peer_id: PeerId,
        /// Story identifier.
        story_id: i32,
    },
    /// Open the Giveaway Info / Boosts screen from an interactive Giveaway bubble.
    OpenGiveawayInfo {
        /// Owning chat peer ID.
        peer_id: PeerId,
        /// Giveaway message ID.
        msg_id: MsgId,
        /// Host channel peer ID, if known.
        channel_id: Option<PeerId>,
        /// Launch message ID, if known.
        launch_msg_id: Option<MsgId>,
    },
    /// Open the RTMP/HLS live video stream viewer from an interactive VideoStream bubble.
    OpenVideoStream {
        /// Owning chat peer ID.
        peer_id: PeerId,
        /// Message ID.
        msg_id: MsgId,
        /// Group call ID.
        call_id: i64,
        /// Group call access hash.
        access_hash: u64,
        /// True if RTMP/HLS broadcast.
        rtmp_stream: bool,
        /// Stream title.
        title: String,
    },
    /// Open the "Forward to..." `ShareBox` layer for messages chosen in the message menu or the
    /// selection bar (`Window::ShowForwardMessagesBox`).
    OpenForwardBox {
        /// Chat the messages are forwarded from.
        from_peer: PeerId,
        /// Messages to forward.
        msg_ids: Vec<MsgId>,
        /// What they say about their senders.
        options: ForwardOptions,
    },
    /// Show an informational toast.
    Toast(String),
    /// Show a failed request as tdesktop does there (a box or the Premium screen).
    UserError(tg_app_core::user_error::UserFacingError),
    /// Column widths changed and should be persisted.
    PersistSettings,
}

/// Smallest window width that shows Settings as a layer (`Info::LayerWidget::MinimalSupportedWidth`
/// = `st::infoMinimalWidth` 324 + 2 * `st::infoMinimalLayerMargin` 48).
pub const SETTINGS_LAYER_MIN_WIDTH: f32 = 324.0 + 2.0 * 48.0;
/// Settings layer width (`st::infoDesiredWidth`).
pub const SETTINGS_LAYER_WIDTH: f32 = 392.0;
/// Settings layer header height (`st::infoLayerTopBarHeight`).
pub const SETTINGS_LAYER_HEADER_HEIGHT: f32 = 56.0;
/// Width of the docked Emoji / Stickers / GIFs column (`st::columnMinimalWidthThird`).
pub const TABBED_DOCK_WIDTH: f32 = COLUMN_MIN_WIDTH_THIRD as f32;

/// Whether the chat header shows its Back arrow (`TopBarWidget::updateControlsVisibility`:
/// one-column mode or a non-empty section stack). Settings drawn as a layer over the chat is not
/// part of the chat's navigation: tdesktop shows it as a layer without touching the stack, so the
/// entry `show_settings` pushed for the covered chat and the Settings main section are ignored.
#[must_use]
pub fn history_can_go_back(session: &SessionController, settings_as_layer: bool) -> bool {
    if !settings_as_layer {
        return session.can_go_back();
    }
    session.stack_len() > 1
        || (session.adaptive().is_one_column() && !session.active_peer().is_zero())
}

/// Geometry of the centered Settings layer (`Info::LayerWidget::countGeometry`) inside the
/// window body `body`: `st::infoDesiredWidth` wide (at least 48 px side margins), starting
/// `windowHeight / 24` (clamped to 20..40 px) from the top; long content such as Settings runs
/// to the bottom edge of the window, as in 7.4.6.
#[must_use]
pub fn settings_layer_rect(body: Rect) -> Rect {
    let width = (body.width() - 2.0 * 48.0).clamp(0.0, SETTINGS_LAYER_WIDTH);
    let top = (body.height() / 24.0).floor().clamp(20.0, 40.0);
    let height = (body.height() - top).max(0.0);
    Rect::from_min_size(
        Pos2::new((body.center().x - width * 0.5).round(), body.top() + top),
        Vec2::new(width, height),
    )
}

/// `LayerWidget::countGeometry`: `full` is the layer down to the edge of the window. It is as
/// high as its page (`desired`, with the top bar) and the rounding below it, keeps the space it
/// has above also below, and takes that space while there is more to scroll to.
#[must_use]
pub fn fit_layer_height(body: Rect, full: Rect, desired: f32, scrolled: f32) -> Rect {
    let radius = st::box_radius.scaled() as f32;
    let space = full.top() - body.top();
    if desired <= SETTINGS_LAYER_HEADER_HEIGHT {
        return full;
    }
    let height = (desired + radius).min(full.height() - space);
    let left_to_scroll = (desired - scrolled - (height - radius)).clamp(0.0, space);
    full.with_max_y(full.top() + (height + left_to_scroll).round())
}

/// Main multi-column desktop shell (`MainWidget`) hosting Dialogs, History, Info, Settings,
/// Statistics, AudioPlayerBar, and ChatHelpers over one shared [`AppSession`].
pub struct MainWidget {
    dialogs: DialogsPanel,
    /// What the chat list asks over the window.
    pub(super) dialogs_question: Option<tg_app_info::dialogs::widget::DialogsQuestion>,
    history: HistoryWidget,
    /// The chat last passed to `AppSession::prepare_open_chat`.
    prepared_chat: PeerId,
    main_info: InfoWrapWidget,
    third_info: InfoWrapWidget,
    settings: Option<SettingsController>,
    last_settings_page: Option<SettingsPage>,
    statistics: Option<StatisticsScreenHost>,
    last_stats_key: Option<(PeerId, StatisticsScreen)>,
    /// Whether the single shared `AudioPlayerBar` enables real `cpal` hardware audio output
    /// (`true` in running desktop app, `false` in `#[cfg(test)]` headless mode).
    hardware_audio_enabled: bool,
    /// Tracks whether the session's `MediaBackend` has been attached to the shared `AudioPlayerBar`.
    shared_audio_attached: bool,
    /// Snapshot of the last `CoreSettings` applied to `HistoryWidget::apply_core_settings`.
    last_applied_core_settings: Option<CoreSettings>,
    tabbed_panel: TabbedPanel,
    autocomplete: FieldAutocompleteView,
    emoji_cache: EmojiTextureCache,
    last_jumped_msg: Option<(PeerId, MsgId)>,
    /// See [`Self::player_click`].
    player_click: Option<(i32, FullMsgId)>,
    /// The chat the pane showed last, [`PeerId::ZERO`] for none.
    chat_on_screen: PeerId,
    pending_compose_prefill: Option<(PeerId, String)>,
    shortcuts_tdata_dir: Option<std::path::PathBuf>,
    last_theme: (EmbeddedType, Option<ThemeColor>),
    dragging_first_splitter: bool,
    dragging_third_splitter: bool,
    /// Wallpaper painter for the empty chat pane (`HistoryWidget::paintEvent` without a peer).
    /// The system dark-mode value the window read this frame, handed to Chat settings.
    pub(super) system_dark_mode: Option<bool>,
    /// The accent color of the desktop, for the row in Chat settings.
    pub(super) system_accent: Option<ThemeColor>,
    /// The palette of the window when it is not a built-in theme (the controller sets it).
    pub(super) custom_palette: Option<Box<tg_theme::Palette>>,
    /// Whether this frame renders Settings as a centered layer instead of a main section.
    settings_as_layer: bool,
    /// Chats that can come back.
    pub(super) undo_toast: UndoToast,
    /// Whether the Settings layer's top-bar menu (`Settings::Main::fillTopBarMenu`) is open.
    settings_layer_menu_open: bool,
    /// Whether this frame renders the profile main section as `Info::LayerWidget` over the chat.
    info_as_layer: bool,
    /// Whether this frame docks the tabbed selector as a third column (`TabbedSection`).
    tabbed_docked: bool,
    /// The emoji panel was opened from the send files box.
    panel_for_files: bool,
    /// Where something is being recorded: what was on screen then.
    recorded_at: Option<(ShownState, ViewPlace)>,
    /// Where the person wants to go once the recording may be thrown away.
    leaving: Option<(ShownState, ViewPlace)>,
    /// The person said that a recording stays.
    kept_recording: bool,
    /// The switcher of chats has the keys.
    pub(crate) switcher_open: bool,
    /// The place the panel was last open for.
    panel_place: Option<tg_app_core::history::backend::SendPlace>,
    /// Screen rect of the docked tabbed selector column in the last frame.
    docked_tabbed_rect: Option<Rect>,
    /// What the lists of separate chat windows asked for since the last frame.
    window_actions: Vec<HistoryAction>,
    /// Forward requested from the message menu, turned into [`MainWidgetAction::OpenForwardBox`].
    pending_forward: Option<(PeerId, Vec<MsgId>, ForwardOptions)>,
}

impl Default for MainWidget {
    fn default() -> Self {
        Self::new()
    }
}

impl MainWidget {
    /// Creates a new `MainWidget` with real `cpal` audio output in the running app and
    /// headless software mixing in tests (`default_hardware_audio_enabled()`).
    #[must_use]
    pub fn new() -> Self {
        Self::with_hardware_audio(default_hardware_audio_enabled())
    }

    /// Creates a new `MainWidget` with an explicit hardware audio (`cpal`) toggle.
    #[must_use]
    pub fn with_hardware_audio(enable_hardware_audio: bool) -> Self {
        let mut history = HistoryWidget::new();
        // MainWidget renders the single unified AudioPlayerBar above the entire main column
        // (shared across History and Media/Info/Settings sections).
        history.set_render_internal_audio_bar(false);
        Self {
            dialogs: DialogsPanel::new(),
            dialogs_question: None,
            history,
            prepared_chat: PeerId::ZERO,
            main_info: InfoWrapWidget::for_peer(PeerId::ZERO),
            third_info: InfoWrapWidget::for_peer(PeerId::ZERO),
            settings: None,
            last_settings_page: None,
            statistics: None,
            last_stats_key: None,
            hardware_audio_enabled: enable_hardware_audio,
            shared_audio_attached: false,
            last_applied_core_settings: None,
            tabbed_panel: TabbedPanel::new(),
            autocomplete: FieldAutocompleteView::new(),
            emoji_cache: EmojiTextureCache::new(),
            last_jumped_msg: None,
            player_click: None,
            chat_on_screen: PeerId::ZERO,
            pending_compose_prefill: None,
            shortcuts_tdata_dir: None,
            last_theme: (EmbeddedType::DayBlue, None),
            dragging_first_splitter: false,
            dragging_third_splitter: false,
            system_dark_mode: None,
            system_accent: None,
            custom_palette: None,
            settings_as_layer: false,
            undo_toast: UndoToast::default(),
            settings_layer_menu_open: false,
            info_as_layer: false,
            tabbed_docked: false,
            panel_for_files: false,
            recorded_at: None,
            leaving: None,
            kept_recording: false,
            switcher_open: false,
            panel_place: None,
            docked_tabbed_rect: None,
            pending_forward: None,
            window_actions: Vec::new(),
        }
    }

    /// Takes over what the list of a separate chat window asked for; the next frame does it.
    pub fn queue_window_actions(&mut self, asked: Vec<HistoryAction>) {
        self.window_actions.extend(asked);
    }

    /// Requests the "Forward to..." box for `msg_ids` of `from_peer`; the next frame emits
    /// [`MainWidgetAction::OpenForwardBox`].
    pub fn request_forward_box(&mut self, from_peer: PeerId, msg_ids: Vec<MsgId>) {
        if !msg_ids.is_empty() {
            self.pending_forward = Some((from_peer, msg_ids, ForwardOptions::default()));
        }
    }

    /// Returns whether the last frame showed Settings as a centered layer.
    #[must_use]
    pub const fn settings_shown_as_layer(&self) -> bool {
        self.settings_as_layer
    }

    /// Returns whether the last frame showed the profile as `Info::LayerWidget` over the chat.
    #[must_use]
    pub const fn info_shown_as_layer(&self) -> bool {
        self.info_as_layer
    }

    /// Returns whether the last frame docked the Emoji / Stickers / GIFs panel as a column.
    #[must_use]
    pub const fn tabbed_panel_docked(&self) -> bool {
        self.tabbed_docked
    }

    /// Returns the docked Emoji / Stickers / GIFs column rect from the last frame, if docked.
    #[must_use]
    pub const fn docked_tabbed_rect(&self) -> Option<Rect> {
        self.docked_tabbed_rect
    }

    /// Returns whether real `cpal` hardware audio output is enabled on the shared player bar.
    #[must_use]
    pub const fn hardware_audio_enabled(&self) -> bool {
        self.hardware_audio_enabled
    }

    /// Returns a reference to the single unified [`AudioPlayerBar`] shared across the history
    /// view and media sections.
    #[must_use]
    pub fn audio_player_bar(&self) -> &AudioPlayerBar {
        self.history.media_runtime().audio_player_bar()
    }

    /// Returns a mutable reference to the single unified [`AudioPlayerBar`].
    pub fn audio_player_bar_mut(&mut self) -> &mut AudioPlayerBar {
        self.history.media_runtime_mut().audio_player_bar_mut()
    }

    /// The clicked message of the player that is of another account, with that account.
    #[must_use]
    pub const fn player_click(&self) -> Option<(i32, FullMsgId)> {
        self.player_click
    }

    /// Takes [`Self::player_click`]: its account is open now, or will not be.
    pub fn take_player_click(&mut self) -> Option<(i32, FullMsgId)> {
        self.player_click.take()
    }

    pub(super) fn set_player_click(&mut self, account: i32, message: FullMsgId) {
        self.player_click = Some((account, message));
    }

    /// Returns `true` if any panel transition animation owned by [`MainWidget`] is active.
    #[must_use]
    pub const fn is_animating(&self) -> bool {
        self.tabbed_panel.is_animating()
    }

    /// Returns a shared reference to the main-column [`InfoWrapWidget`] (Profile / Downloads).
    #[must_use]
    pub const fn main_info(&self) -> &InfoWrapWidget {
        &self.main_info
    }

    /// Returns mutable access to the main-column [`InfoWrapWidget`].
    pub fn main_info_mut(&mut self) -> &mut InfoWrapWidget {
        &mut self.main_info
    }

    /// What the server answered to clicks in the profiles, open or closed.
    pub fn settle_profiles(
        &mut self,
        backend: &dyn tg_app_info::info::backend::InfoBackend,
    ) -> Vec<InfoWrapEvent> {
        let mut events = self.main_info.settle(backend);
        events.extend(self.third_info.settle(backend));
        events
    }

    /// What the server answered to the pages of the settings while they are closed. An open page
    /// tells it itself.
    pub fn settle_settings(&mut self) -> Vec<String> {
        self.settings
            .as_mut()
            .map(SettingsController::settle)
            .unwrap_or_default()
    }

    /// Opens the messages that were saved from `chat` (`SessionNavigation::showSublist`).
    pub fn open_saved_chat(&mut self, session: &mut SessionController, own: PeerId, chat: PeerId) {
        session.show_peer_history(own, SectionShow::forward(), MsgId::SHOW_AT_UNREAD);
        self.history
            .open_section(HistorySectionKind::SavedSublistHistory {
                peer_id: own,
                sublist_peer_id: chat,
            });
    }

    /// Does a search the chat asked the list of chats for (`MainWidget::searchMessages`).
    pub(crate) fn follow_column_search(&mut self) {
        if let Some(asked) = self.history.take_column_search() {
            self.dialogs
                .search_in(asked.peer_id, asked.place, &asked.query);
        }
    }

    /// Looks for the saved messages with `tag` in the list of chats (`dialogs_search_tags.cpp`).
    pub fn search_saved_tag(&mut self, session: &mut SessionController, own: PeerId, tag: String) {
        session.show_peer_history(own, SectionShow::forward(), MsgId::SHOW_AT_UNREAD);
        self.history.close_section();
        self.dialogs.cancel_search();
        self.dialogs.search_in(own, None, "");
        self.dialogs.search_state.selected_tag = Some(tag);
    }

    /// Returns a shared reference to the right-side third-column [`InfoWrapWidget`].
    #[must_use]
    pub const fn third_info(&self) -> &InfoWrapWidget {
        &self.third_info
    }

    /// Returns mutable access to the right-side third-column [`InfoWrapWidget`].
    pub fn third_info_mut(&mut self) -> &mut InfoWrapWidget {
        &mut self.third_info
    }

    /// Returns a shared reference to the embedded [`HistoryWidget`].
    #[must_use]
    pub const fn history(&self) -> &HistoryWidget {
        &self.history
    }

    /// Connects profile data directories and the HTML export folder dialog into [`HistoryWidget`]
    /// so `VideoEditorModalState::draft_path` and `RichEditorWindow::set_export_dir` inherit the
    /// resolved profile directory at startup.
    pub fn set_profile_media_dirs(
        &mut self,
        video_drafts_dir: Option<std::path::PathBuf>,
        rich_export_dir: Option<std::path::PathBuf>,
        rich_export_dialog: Option<
            std::sync::Arc<dyn tg_app_media::webview::rich_editor::ExportFolderDialog>,
        >,
    ) {
        self.history.set_video_drafts_dir(video_drafts_dir);
        self.history.set_rich_export_dir(rich_export_dir);
        self.history.set_rich_export_dialog(rich_export_dialog);
    }

    /// Applies `settings` directly to [`HistoryWidget::apply_core_settings`] and
    /// [`DialogsPanel::apply_core_settings`] and remembers the applied snapshot.
    pub fn apply_core_settings(&mut self, settings: &CoreSettings) {
        self.history.apply_core_settings(settings);
        self.autocomplete.apply_core_settings(settings);
        let pause_effects = settings
            .power_saving
            .contains(PowerSavingFlags::CHAT_EFFECTS)
            || settings.power_saving.contains(PowerSavingFlags::ANIMATIONS);
        self.main_info.chat_effects_paused = pause_effects;
        self.third_info.chat_effects_paused = pause_effects;
        self.dialogs.apply_core_settings(settings);
        self.last_applied_core_settings = Some(settings.clone());
    }

    /// Stores the volume and the speeds that were chosen in the bar of the player
    /// (`Core::Settings::setSongVolume`, `setVoicePlaybackSpeed`, `setAudioPlaybackSpeed`).
    pub(super) fn keep_sound(&mut self, sound: tg_app_media::media::player_bar::SoundChoice) {
        let (Some(ctrl), Some(applied)) =
            (&mut self.settings, &mut self.last_applied_core_settings)
        else {
            return;
        };
        let stored = &mut ctrl.core_settings;
        let of = |s: &CoreSettings| {
            let speeds = (s.voice_playback_speed, s.audio_playback_speed);
            (s.song_volume, speeds)
        };
        // What the settings say is not in the bar yet.
        if of(stored) != of(applied) {
            return;
        }
        for settings in [stored, applied] {
            settings.song_volume = sound.volume;
            for (kept, chosen) in [
                (&mut settings.voice_playback_speed, sound.voice_speed),
                (&mut settings.audio_playback_speed, sound.audio_speed),
            ] {
                kept.enabled = chosen != 1.0;
                if kept.enabled {
                    kept.value = chosen;
                }
            }
        }
    }

    /// Synchronizes live `CoreSettings` (including Advanced Power Saving flags and Chat Settings
    /// autoplay toggles) from [`SettingsController`] into [`HistoryWidget::apply_core_settings`]
    /// whenever any field changes.
    pub fn sync_live_core_settings(&mut self) {
        let Some(ctrl) = self.settings.as_mut() else {
            return;
        };
        let ps = ctrl.advanced.power_saving;
        let mut flags = PowerSavingFlags::NONE;
        flags.set(PowerSavingFlags::ANIMATIONS, ps.animations);
        flags.set(PowerSavingFlags::STICKERS_PANEL, ps.stickers_panel);
        flags.set(PowerSavingFlags::STICKERS_CHAT, ps.stickers_chat);
        flags.set(PowerSavingFlags::EMOJI_PANEL, ps.emoji_panel);
        flags.set(PowerSavingFlags::EMOJI_REACTIONS, ps.emoji_reactions);
        flags.set(PowerSavingFlags::EMOJI_CHAT, ps.emoji_chat);
        flags.set(PowerSavingFlags::EMOJI_STATUS, ps.emoji_status);
        flags.set(PowerSavingFlags::CHAT_BACKGROUND, ps.chat_background);
        flags.set(PowerSavingFlags::CHAT_SPOILER, ps.chat_spoiler);
        flags.set(PowerSavingFlags::CHAT_EFFECTS, ps.chat_effects);
        flags.set(PowerSavingFlags::CALLS, ps.calls);
        ctrl.core_settings.power_saving = flags;

        let auto_dl = ctrl.backend.auto_download();
        ctrl.core_settings.autoplay = AutoplaySettings {
            gifs: auto_dl.autoplay_gifs,
            videos: auto_dl.autoplay_videos,
            round_videos: auto_dl.autoplay_round_videos,
            video_stickers: ctrl.core_settings.autoplay.video_stickers,
        };

        let effective = ctrl.core_settings.clone();
        let working_dir = &ctrl.global_config.working_dir;
        if !working_dir.as_os_str().is_empty() {
            let dictionaries =
                tg_app_settings::settings::dictionaries::dictionaries_root(working_dir);
            if self.history.dictionaries_dir != dictionaries {
                self.history.dictionaries_dir = dictionaries;
                self.last_applied_core_settings = None;
            }
        }
        if self.last_applied_core_settings.as_ref() != Some(&effective) {
            self.history.apply_core_settings(&effective);
            self.autocomplete.apply_core_settings(&effective);
            let pause_effects = effective
                .power_saving
                .contains(PowerSavingFlags::CHAT_EFFECTS)
                || effective
                    .power_saving
                    .contains(PowerSavingFlags::ANIMATIONS);
            self.main_info.chat_effects_paused = pause_effects;
            self.third_info.chat_effects_paused = pause_effects;
            self.dialogs.apply_core_settings(&effective);
            self.last_applied_core_settings = Some(effective);
        }
    }

    fn ensure_shared_audio_attached(&mut self, backend: &dyn MediaBackend) {
        if !self.shared_audio_attached {
            self.history
                .media_runtime_mut()
                .attach_shared_media_backend(backend, self.hardware_audio_enabled);
            self.shared_audio_attached = true;
        }
    }

    /// Returns a mutable reference to the stateful [`DialogsPanel`].
    pub fn dialogs_mut(&mut self) -> &mut DialogsPanel {
        &mut self.dialogs
    }

    /// Returns a mutable reference to the [`HistoryWidget`].
    pub fn history_mut(&mut self) -> &mut HistoryWidget {
        &mut self.history
    }

    /// Forwards the startup-resolved `rustgram-widget-helper.exe` path into [`HistoryWidget`].
    pub fn set_widget_helper_path(&mut self, path: std::path::PathBuf) {
        self.history.set_widget_helper_path(path);
    }

    /// Returns the startup-resolved `rustgram-widget-helper.exe` path configured on [`HistoryWidget`].
    #[must_use]
    pub fn widget_helper_path(&self) -> Option<&std::path::Path> {
        self.history.widget_helper_path()
    }

    /// Returns a mutable reference to the floating [`TabbedPanel`] (Emoji / Stickers / GIFs).
    pub fn tabbed_panel_mut(&mut self) -> &mut TabbedPanel {
        &mut self.tabbed_panel
    }

    /// Returns a mutable reference to the compose [`FieldAutocompleteView`].
    pub fn autocomplete_mut(&mut self) -> &mut FieldAutocompleteView {
        &mut self.autocomplete
    }

    /// Returns a shared reference to the active [`SettingsController`], if initialized.
    #[must_use]
    pub fn settings(&self) -> Option<&SettingsController> {
        self.settings.as_ref()
    }

    /// Returns a mutable reference to the active [`SettingsController`], if initialized.
    pub fn settings_mut(&mut self) -> Option<&mut SettingsController> {
        self.settings.as_mut()
    }

    /// Attaches a `tdata` directory to `SettingsController.shortcuts.manager` (now or when lazily
    /// constructed), immediately loading any saved `shortcuts-custom.json`.
    pub fn attach_shortcuts_tdata_dir(&mut self, tdata_dir: &std::path::Path) {
        self.shortcuts_tdata_dir = Some(tdata_dir.to_path_buf());
        if let Some(ctrl) = self.settings.as_mut() {
            let _ = ctrl.shortcuts.manager.load_from_tdata_dir(tdata_dir);
        }
    }

    /// Polls [`AudioPlayerBar::poll_listen_reports`] and forwards completed song listen reports
    /// to [`MediaBackend::report_music_listen`].
    pub fn poll_music_listen_reports(&mut self, backend: &dyn MediaBackend, now_ms: i64) {
        let reports = self
            .history
            .media_runtime_mut()
            .audio_player_bar_mut()
            .poll_listen_reports(now_ms);
        for report in reports {
            let _ = backend.report_music_listen(report.track_id, report.duration_secs);
        }
    }

    /// Ensures the [`SettingsController`] is initialized with `settings_backend` and returns
    /// mutable access to it (used on live startup to pre-seed `CoreSettings` from `tdata`).
    pub fn ensure_settings(
        &mut self,
        settings_backend: Box<dyn SettingsBackend>,
    ) -> &mut SettingsController {
        let tdata_dir = self.shortcuts_tdata_dir.clone();
        self.settings.get_or_insert_with(|| {
            let mut ctrl = SettingsController::new(settings_backend);
            if let Some(dir) = tdata_dir.as_deref() {
                let _ = ctrl.shortcuts.manager.load_from_tdata_dir(dir);
            }
            ctrl
        })
    }

    /// Returns a mutable reference to the active [`StatisticsScreenHost`], if initialized.
    pub fn statistics_mut(&mut self) -> Option<&mut StatisticsScreenHost> {
        self.statistics.as_mut()
    }

    /// Opens a specific [`SettingsSection`] directly (e.g. clicking "Edit" in the folders sidebar).
    pub fn open_settings_section(
        &mut self,
        section: SettingsSection,
        settings_backend: Box<dyn SettingsBackend>,
        embedded: EmbeddedType,
        accent: Option<ThemeColor>,
    ) {
        self.open_settings_page_and_section(
            SettingsPage::Main,
            section,
            settings_backend,
            embedded,
            accent,
        );
    }

    /// Opens a specific `(page, section)` pair in [`SettingsController`] while keeping
    /// `last_settings_page` synchronized so the next frame does not reset `section_stack`.
    pub fn open_settings_page_and_section(
        &mut self,
        page: SettingsPage,
        section: SettingsSection,
        settings_backend: Box<dyn SettingsBackend>,
        embedded: EmbeddedType,
        accent: Option<ThemeColor>,
    ) {
        let ctrl = self.ensure_settings(settings_backend);
        ctrl.live_theme.update(embedded, accent);
        ctrl.push_section(section);
        if page == SettingsPage::Connection {
            ctrl.advanced.panel = AdvancedSubPanel::ProxyEditor;
        }
        self.last_settings_page = Some(page);
    }

    /// Opens the Language settings section, which asks what a `tg://setlanguage` /
    /// `t.me/setlanguage/...` link is about ([`SettingsController::open_set_language_link`]).
    pub fn open_set_language_link(
        &mut self,
        url: &str,
        settings_backend: Box<dyn SettingsBackend>,
        embedded: EmbeddedType,
        accent: Option<ThemeColor>,
    ) {
        let ctrl = self.ensure_settings(settings_backend);
        ctrl.live_theme.update(embedded, accent);
        ctrl.open_set_language_link(url);
        self.last_settings_page = Some(SettingsPage::Main);
    }

    /// Prefills the chat compose box for `peer_id` (e.g. from `?text=...` or `?start=...`
    /// deep links), preserving the prefill across `HistoryWidget`'s next-frame draft restore
    /// when `HistoryWidget` has not switched to `peer_id` yet.
    pub fn prefill_compose(&mut self, peer_id: PeerId, text: String) {
        let shown = self.history.active_peer();
        self.pending_compose_prefill = (shown != peer_id).then(|| (peer_id, text.clone()));
        if shown != peer_id && !shown.is_zero() {
            // The field on screen is still that of the chat before.
            return;
        }
        let compose = self.history.chat_compose_mut();
        compose.text = text.clone();
        compose
            .rich_edit
            .set_text_with_entities(tg_text::TextWithEntities::simple(text));
    }

    /// Starts playing an audio/voice track in the single shared top [`AudioPlayerBar`].
    pub fn play_audio_track(
        &mut self,
        backend: &dyn MediaBackend,
        audio_id: AudioMsgId,
        enable_hardware_output: bool,
    ) -> anyhow::Result<()> {
        let effective_hw = self.hardware_audio_enabled || enable_hardware_output;
        self.shared_audio_attached = true;
        self.history
            .media_runtime_mut()
            .play_external_audio_track(backend, audio_id, effective_hw)
    }

    /// Saves the text in the open chat's field before the window goes away.
    pub fn save_open_draft(&mut self, backend: &mut dyn HistoryBackend) {
        self.history.save_unsent(backend);
    }

    /// Reloads the active chat view when an external event (e.g. notification quick-reply)
    /// added a message to `peer_id`.
    pub fn notify_external_message(&mut self, peer_id: PeerId, backend: &dyn HistoryBackend) {
        if self.history.active_peer() == peer_id {
            self.history.reload_active_peer(backend);
        }
    }

    /// Applies a [`DialogsShortcut`] routed from [`crate::window::controller::WindowController`].
    pub fn apply_dialogs_shortcut(
        &mut self,
        shortcut: DialogsShortcut,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        now_ms: i64,
    ) -> Vec<MainWidgetAction> {
        let mut actions = Vec::new();
        self.dialogs.active_filter = session.active_filter();
        if let Some(act) =
            self.dialogs
                .apply_shortcut(shortcut, session_backend, session.active_peer())
        {
            self.handle_dialogs_action(act, session, session_backend, now_ms, &mut actions);
        }
        actions
    }

    /// A restricted chat is never shown (`MainWidget::showHistory`, `HistoryWidget` on
    /// `PeerUpdateFlag::UnavailableReason`): goes back to the chat that was open, or to none
    /// when that is the one that became restricted.
    fn leave_unavailable_peer(
        &mut self,
        session: &mut SessionController,
        peer_id: PeerId,
        reason: String,
    ) -> MainWidgetAction {
        let was_open = self.chat_on_screen == peer_id;
        if was_open {
            self.chat_on_screen = PeerId::ZERO;
        }
        self.history.close_section();
        // Nothing can be sent there any more.
        self.history.compose_mut().stop_recording();
        self.last_jumped_msg = None;
        session.show_peer_history(
            self.chat_on_screen,
            SectionShow::clear_stack(),
            MsgId::SHOW_AT_UNREAD,
        );
        MainWidgetAction::PeerUnavailable { reason, was_open }
    }

    /// The first steps of Escape: it is for the search in the list of chats while one types there,
    /// then for what is selected in the chat, then for an edit or a forward
    /// (`HistoryWidget::escape`). The rest is in [`Self::close_overlays_by_escape`].
    pub(crate) fn escape_in_chat(
        &mut self,
        ctx: &egui::Context,
        session: &SessionController,
    ) -> bool {
        if self.dialogs.search_had_focus(ctx) && self.dialogs.escape_search() {
            return true;
        }
        // The list has the keyboard while chats are chosen in it (`Dialogs::Widget::escape`).
        if !self.dialogs.inner.is_context_menu_open() && self.dialogs.inner.clear_selection() {
            return true;
        }
        if !self.is_chat_shown(session) || self.history.is_view_once_open() {
            return false;
        }
        self.history.escape_selection(ctx)
            || (!self.tabbed_panel.is_open() && self.history.escape_edit_or_forward(ctx))
    }

    /// Dismisses transient in-workspace overlays or pops internal section stacks on `Escape`.
    ///
    /// Returns `true` if Escape was consumed internally (before popping `SessionController`).
    pub fn close_overlays_by_escape(&mut self, session: &SessionController, now_secs: f64) -> bool {
        if self.history.close_view_once() {
            return true;
        }
        if self.tabbed_panel.escape(now_secs) {
            return true;
        }
        // The send files box takes Escape itself; the chat behind it stays.
        if self.history.is_attach_box_open() {
            return true;
        }
        if self.autocomplete.is_visible() {
            self.autocomplete.dismiss();
            return true;
        }
        if self.history.close_engagement_overlays() {
            return true;
        }
        if self.history.close_cocoon_or_ai_overlay() {
            return true;
        }
        if self.history.close_premium_limits() {
            return true;
        }
        if self.history.close_chat_search() {
            return true;
        }
        if self.history.escape_in_place() {
            return true;
        }
        if let Some(sec) = self.history.active_section() {
            match sec {
                HistorySectionKind::ForumTopicHistory { peer_id, .. } => {
                    self.history
                        .open_section(HistorySectionKind::ForumTopics { peer_id });
                }
                _ => self.history.close_section(),
            }
            return true;
        }
        if self.dialogs.inner.is_context_menu_open() {
            self.dialogs.inner.close_context_menu();
            return true;
        }
        if self.dialogs.escape_search() {
            return true;
        }
        if self.dialogs.opened_archive {
            self.dialogs.opened_archive = false;
            return true;
        }
        match session.main_section() {
            Some(SectionMemento::Settings { .. }) => {
                if let Some(ctrl) = self.settings.as_mut()
                    && ctrl.pop_section()
                {
                    return true;
                }
            }
            Some(SectionMemento::Statistics { .. }) => {
                if let Some(stats) = self.statistics.as_mut()
                    && stats.go_back()
                {
                    return true;
                }
            }
            Some(SectionMemento::PeerInfo { .. }) => {
                if self.main_info.go_back() {
                    return true;
                }
                self.main_info.forget_root();
            }
            _ => {}
        }
        false
    }

    /// Navigates back inside the currently active sub-section if it has internal depth.
    pub fn go_back_in_active_section(&mut self, session: &SessionController) -> bool {
        match session.main_section() {
            Some(SectionMemento::Settings { .. }) => self
                .settings
                .as_mut()
                .is_some_and(SettingsController::pop_section),
            Some(SectionMemento::Statistics { .. }) => self
                .statistics
                .as_mut()
                .is_some_and(StatisticsScreenHost::go_back),
            Some(SectionMemento::PeerInfo { .. }) => self.main_info.go_back(),
            _ => false,
        }
    }

    /// Renders the complete unified multi-column workspace inside `ui`.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        connection_indicator: &mut ConnectionIndicator,
        theme_mode: ThemeMode,
        embedded_theme: EmbeddedType,
        accent_color: Option<ThemeColor>,
        theme_colors: &dyn Colors,
        palette: &Palette,
        strings: &dyn Strings,
        now_ms: i64,
    ) -> Vec<MainWidgetAction> {
        self.show_with_stories(
            ui,
            session,
            session_backend,
            connection_indicator,
            theme_mode,
            embedded_theme,
            accent_color,
            theme_colors,
            palette,
            strings,
            now_ms,
            None,
        )
    }

    /// Renders the complete unified multi-column workspace inside `ui`, optionally embedding
    /// an [`AppStoriesHost`]'s collapsible stories strip at the top of the dialogs column.
    #[allow(clippy::too_many_arguments)]
    pub fn show_with_stories(
        &mut self,
        ui: &mut Ui,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        connection_indicator: &mut ConnectionIndicator,
        theme_mode: ThemeMode,
        embedded_theme: EmbeddedType,
        accent_color: Option<ThemeColor>,
        theme_colors: &dyn Colors,
        palette: &Palette,
        strings: &dyn Strings,
        now_ms: i64,
        stories: Option<&mut AppStoriesHost>,
    ) -> Vec<MainWidgetAction> {
        let mut actions = Vec::new();
        let (mut list_place, mut chat_place) = (None, None);
        self.last_theme = (embedded_theme, accent_color);
        let player = self.audio_player_bar().player();
        let song = player.current(tg_audio::AudioType::Song).document_id.0 as i64;
        let plays = player
            .get_state(tg_audio::AudioType::Song)
            .state
            .show_pause_icon();
        let song = Some(song).filter(|id| *id != 0 && plays);
        self.main_info.playing_music_doc_id = song;
        self.third_info.playing_music_doc_id = song;
        let full_rect = ui.max_rect();
        let window_w = full_rect.width().round() as i32;

        // Sync dialogs search query into SessionController so narrow columns widen while searching.
        let search_text = if self.dialogs.search_active && self.dialogs.search_query.is_empty() {
            " "
        } else {
            self.dialogs.search_query.as_str()
        };
        if session.search_query() != search_text {
            *session.search_query_mut() = search_text.to_owned();
        }
        let layout = session.update_layout(window_w);
        self.settings_as_layer = matches!(
            session.main_section(),
            Some(SectionMemento::Settings { .. })
        ) && full_rect.width() >= SETTINGS_LAYER_MIN_WIDTH;
        if !self.settings_as_layer {
            self.settings_layer_menu_open = false;
        }
        self.info_as_layer =
            crate::window::info_layer::info_shown_as_layer(session, full_rect.width());
        self.guard_recording(session);

        let show_vertical_sidebar = layout.filters_width > 0;
        let body_left = full_rect.left() + layout.filters_width as f32;

        if let Some(settings) = self.settings() {
            let include = settings.core_settings.include_muted_counter_folders;
            self.dialogs
                .filters_sidebar
                .set_include_muted_in_badges(include);
        }

        // 1. Optional vertical folders sidebar (`dialogs::FiltersMenuWidget`, width = 72px).
        if show_vertical_sidebar {
            let sidebar_rect = Rect::from_min_size(
                full_rect.min,
                Vec2::new(layout.filters_width as f32, full_rect.height()),
            );
            self.dialogs.active_filter = session.active_filter();
            ui.scope_builder(UiBuilder::new().max_rect(sidebar_rect), |ui| {
                if let Some(act) = self
                    .dialogs
                    .show_vertical_sidebar(ui, session_backend, palette)
                {
                    self.handle_dialogs_action(act, session, session_backend, now_ms, &mut actions);
                }
            });
        }

        let body_rect = Rect::from_min_max(Pos2::new(body_left, full_rect.top()), full_rect.max);

        // 2. Column layout dispatch matching `MainWidget::updateControlsGeometry`.
        match layout.window_layout {
            WindowLayout::OneColumn => {
                self.tabbed_docked = false;
                let layer_over_dialogs = (self.settings_as_layer || self.info_as_layer)
                    && session.active_peer().is_zero();
                if session.is_main_section_shown() && !layer_over_dialogs {
                    chat_place = Some(body_rect);
                    self.render_main_column(
                        ui,
                        body_rect,
                        session,
                        session_backend,
                        theme_mode,
                        embedded_theme,
                        accent_color,
                        theme_colors,
                        palette,
                        strings,
                        now_ms,
                        &mut actions,
                    );
                } else {
                    list_place = Some(body_rect);
                    self.render_dialogs_column(
                        ui,
                        body_rect,
                        !show_vertical_sidebar,
                        false,
                        !show_vertical_sidebar,
                        session,
                        session_backend,
                        palette,
                        strings,
                        now_ms,
                        stories,
                        &mut actions,
                    );
                }
            }
            WindowLayout::Normal | WindowLayout::ThreeColumn => {
                let dialogs_w = layout.dialogs_width as f32;
                self.share_third_column(ui.ctx(), session);
                let third_w = if session.third_section().is_some() {
                    layout.third_width as f32
                } else {
                    0.0
                };
                let dock_w =
                    self.update_tabbed_dock(session, body_rect.width(), dialogs_w, third_w);
                let main_w = (body_rect.width() - dialogs_w - third_w - dock_w).max(0.0);

                let dialogs_rect =
                    Rect::from_min_size(body_rect.min, Vec2::new(dialogs_w, body_rect.height()));
                let main_rect = Rect::from_min_size(
                    Pos2::new(dialogs_rect.right(), body_rect.top()),
                    Vec2::new(main_w, body_rect.height()),
                );
                let third_rect = Rect::from_min_size(
                    Pos2::new(main_rect.right(), body_rect.top()),
                    Vec2::new(third_w, body_rect.height()),
                );
                let dock_rect = Rect::from_min_size(
                    Pos2::new(main_rect.right(), body_rect.top()),
                    Vec2::new(dock_w, body_rect.height()),
                );

                let is_wide = dialogs_w >= COLUMN_MIN_WIDTH_LEFT as f32;
                list_place = is_wide.then_some(dialogs_rect);
                chat_place = Some(main_rect);
                self.render_dialogs_column(
                    ui,
                    dialogs_rect,
                    !show_vertical_sidebar,
                    layout.dialogs_small_column,
                    !show_vertical_sidebar,
                    session,
                    session_backend,
                    palette,
                    strings,
                    now_ms,
                    stories,
                    &mut actions,
                );
                self.guard_recording(session);

                self.render_main_column(
                    ui,
                    main_rect,
                    session,
                    session_backend,
                    theme_mode,
                    embedded_theme,
                    accent_color,
                    theme_colors,
                    palette,
                    strings,
                    now_ms,
                    &mut actions,
                );

                if third_w > 0.0 {
                    self.render_third_column(
                        ui,
                        third_rect,
                        session,
                        session_backend,
                        theme_colors,
                        &mut actions,
                    );
                }
                if dock_w > 0.0 {
                    self.render_docked_tabbed_panel(
                        ui,
                        dock_rect,
                        session_backend,
                        palette,
                        &mut actions,
                    );
                }

                // 1px column divider shadows (`_sideShadow`, `_thirdShadow`).
                ui.painter().line_segment(
                    [
                        Pos2::new(dialogs_rect.right(), body_rect.top()),
                        Pos2::new(dialogs_rect.right(), body_rect.bottom()),
                    ],
                    Stroke::new(1.0, palette.divider),
                );
                if third_w > 0.0 {
                    ui.painter().line_segment(
                        [
                            Pos2::new(third_rect.left(), body_rect.top()),
                            Pos2::new(third_rect.left(), body_rect.bottom()),
                        ],
                        Stroke::new(1.0, palette.divider),
                    );
                }

                // Resizable splitter 1 (dialogs | main), `st::historyResizeWidth = 6px`.
                self.handle_first_splitter(
                    ui,
                    body_rect,
                    dialogs_rect.right(),
                    session,
                    &mut actions,
                );

                // Resizable splitter 2 (main | third) when ThreeColumn third section is open.
                if third_w > 0.0 {
                    self.handle_third_splitter(
                        ui,
                        body_rect,
                        third_rect.left(),
                        session,
                        &mut actions,
                    );
                }
            }
        }

        self.history.finish_view_once_out_of_sight(session_backend);

        // Poll AudioPlayerBar's MusicListenTracker every frame across all layout modes
        // (including OneColumn dialogs view) so track end and 60s pause reports always flush.
        self.poll_music_listen_reports(session_backend, now_ms);

        // 3. Floating bottom-left connection status pill (`_connecting`, hidden in OneColumn).
        let pill_layout = connection_indicator.update(
            tg_app_core::clock::now(),
            session_backend.connection_status(),
            session_backend.proxy_enabled(),
            strings,
        );
        if pill_layout.visible && !session.adaptive().is_one_column() {
            let pill_pos = Pos2::new(body_rect.left() + 10.0, body_rect.bottom() - 44.0);
            egui::Area::new(Id::unique("tg_connecting_pill"))
                .order(egui::Order::Foreground)
                .fixed_pos(pill_pos)
                .show(ui.ctx(), |ui| {
                    if let Some(act) = connection_indicator.show(ui, palette, strings, &pill_layout)
                    {
                        match act {
                            ConnectionWidgetAction::OpenProxySettings => {
                                actions.push(MainWidgetAction::OpenProxySettings);
                            }
                            ConnectionWidgetAction::RetryNow => {
                                actions.push(MainWidgetAction::RetryConnection);
                            }
                        }
                    }
                });
        }

        if self.settings_as_layer
            && let Some(SectionMemento::Settings { page }) = session.main_section().cloned()
        {
            self.render_settings_layer(
                ui,
                full_rect,
                page,
                session,
                session_backend,
                embedded_theme,
                accent_color,
                palette,
                &mut actions,
            );
        }

        if self.info_as_layer
            && let Some(SectionMemento::PeerInfo { peer_id, tab }) = session.main_section().cloned()
        {
            crate::window::info_layer::render_info_layer(
                ui,
                full_rect,
                &mut self.main_info,
                (peer_id, tab),
                session,
                session_backend,
                palette,
                theme_colors,
                &mut actions,
            );
        }

        let now_secs = ui.ctx().input(|i| i.time);
        for act in std::mem::take(&mut self.window_actions) {
            self.apply_history_action(act, session, session_backend, now_secs, &mut actions);
        }
        if let Some((from_peer, msg_ids, options)) = self.pending_forward.take() {
            actions.push(MainWidgetAction::OpenForwardBox {
                from_peer,
                msg_ids,
                options,
            });
        }

        if session.columns_mut().take_dirty() {
            actions.push(MainWidgetAction::PersistSettings);
        }
        self.guard_recording(session);

        self.show_dialogs_question(
            ui.ctx(),
            session,
            session_backend,
            theme_colors,
            &mut actions,
        );
        let places = Places {
            body: full_rect,
            list: list_place,
            chat: chat_place,
            layer: self.settings_as_layer || self.info_as_layer,
            active: session.active_peer(),
        };
        let back = self
            .undo_toast
            .show(ui.ctx(), places, session_backend, theme_colors);
        for peer in back {
            self.notify_external_message(peer, session_backend);
            self.dialogs.inner.reread_list();
        }

        actions
    }

    /// Whether the chat is on screen, also behind a layer.
    fn is_chat_shown(&self, session: &SessionController) -> bool {
        !session.active_peer().is_zero()
            && match session.main_section() {
                None | Some(SectionMemento::PeerHistory { .. }) => true,
                Some(SectionMemento::Settings { .. }) => self.settings_as_layer,
                Some(SectionMemento::PeerInfo { .. }) => self.info_as_layer,
                Some(_) => false,
            }
    }

    /// Asks whether the recording on screen can go; `false` when there is none.
    pub(crate) fn ask_to_discard(&mut self, session: &SessionController) -> bool {
        self.is_chat_shown(session) && self.history.ask_to_discard()
    }

    /// Whatever leads away from a recording, a click, a key or a notification, waits for the answer
    /// whether the recording can be thrown away (`MainWidget::preventsCloseSection`).
    fn guard_recording(&mut self, session: &mut SessionController) {
        if !self.history.has_recording() {
            self.recorded_at = None;
            return;
        }
        let (shown, view) = (session.shown(), self.history.view_place());
        let chat_shown = self.is_chat_shown(session);
        let here = |(there, of): &(ShownState, ViewPlace)| {
            there.chat().0 == shown.chat().0 && of.has_same_field(&view)
        };
        if chat_shown && self.recorded_at.as_ref().is_none_or(here) {
            self.recorded_at = Some((shown, view));
            return;
        }
        let Some((there, of)) = self.recorded_at.take() else {
            self.history.pause_recording();
            return;
        };
        self.leaving = Some((shown, self.history.take_view_place()));
        let (peer_id, msg_id) = there.chat();
        self.last_jumped_msg = msg_id.is_regular().then_some((peer_id, msg_id));
        session.show_again(there);
        self.history.go_to_view_place(of);
        self.history.ask_to_discard();
        // The next frame knows the place again.
        self.recorded_at = Some((session.shown(), self.history.view_place()));
    }

    /// Asks whether a recording can go, and goes where the person was going.
    fn ask_about_recording(
        &mut self,
        ui: &mut Ui,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        palette: &Palette,
    ) {
        let Some(gone) = self.history.show_discard_box(ui, palette, session_backend) else {
            return;
        };
        ui.ctx().request_repaint();
        let leaving = self.leaving.take();
        if !gone {
            self.kept_recording = true;
        } else if let Some((shown, view)) = leaving {
            self.recorded_at = None;
            self.last_jumped_msg = None;
            session.show_again(shown);
            self.history.go_to_view_place(view);
        }
    }

    /// Whether the person said since the last call that a recording stays.
    pub(crate) fn take_kept_recording(&mut self) -> bool {
        std::mem::take(&mut self.kept_recording)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dialogs_column(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        show_horizontal_folders: bool,
        compact_small_column: bool,
        show_hamburger: bool,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        palette: &Palette,
        strings: &dyn Strings,
        now_ms: i64,
        stories: Option<&mut AppStoriesHost>,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        self.dialogs.active_filter = session.active_filter();
        let active_peer = session.active_peer();
        tg_app_info::dialogs::search::sync_global_media(
            &mut self.dialogs.search_state,
            &self.dialogs.search_query,
            &*session_backend,
            tg_app_info::dialogs::backend::DialogsBackend::search_version(&*session_backend),
        );

        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            // tdesktop puts the collapsed stories at the right end of the search field and the
            // expanded ones right under the search bar (`Dialogs::Widget::updateControlsGeometry`).
            let mut stories = stories;
            let mut strip_shown = false;
            let mut strip_page = None;
            if let Some(host) = stories.as_deref() {
                let hidden = host.store().sources(tg_stories::StorySourcesList::Hidden);
                self.dialogs.inner.hidden_stories =
                    tg_app_info::dialogs::list_cache::HiddenStories {
                        total: hidden.len(),
                        unread: hidden.iter().filter(|s| s.unread_count > 0).count(),
                    };
            }
            let shown_action = self.dialogs.show_column_with_search_row(
                ui,
                session_backend,
                active_peer,
                show_horizontal_folders,
                compact_small_column,
                show_hamburger,
                false,
                palette,
                strings,
                &mut |ui, row| {
                    let mut stories_left = None;
                    if let Some(host) = stories.as_deref_mut() {
                        let strip = host.strip_mut();
                        strip.show_list_of(row.archive);
                        let mut field_rect = row.field_rect;
                        if let Some(small) = strip.collapsed_rect(field_rect) {
                            // The lock slides to the end of the field while the stories open.
                            let room = field_rect.right() - small.left();
                            stories_left = Some(small.left() + room * strip.expanded_part());
                        } else {
                            // "Add story" stands left of the lock.
                            field_rect.max.x -= row.lock_width;
                        }
                        host.show_strip(
                            ui,
                            StoriesSearchSlot {
                                field_rect,
                                field_bg: row.field_bg,
                                column_rect: row.column_rect,
                                list_scroll_y: row.list_scroll_y,
                                list_scroll_max: row.list_scroll_max,
                            },
                            palette,
                        );
                        strip_page = strip_page.or(host.take_page_request());
                        strip_shown = true;
                    }
                    stories_left
                },
            );
            if !strip_shown && let Some(host) = stories {
                host.hide_strip();
            }
            if let Some(page) = strip_page {
                self.show_strip_page(page, session, session_backend);
            }
            if let Some(act) = shown_action {
                self.handle_dialogs_action(act, session, session_backend, now_ms, actions);
                // The list above was painted with the chat open before this click; the history
                // below paints the chat it opened. Run the pass again (without the input) so the
                // shown frame highlights the same chat the history shows, as tdesktop repaints
                // both together.
                if session.active_peer() != active_peer {
                    ui.ctx()
                        .request_discard("the chat list painted the chat open before the click");
                }
            }
        });
    }

    fn handle_dialogs_action(
        &mut self,
        act: DialogsPanelAction,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        now_ms: i64,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        match act {
            DialogsPanelAction::OpenMainMenu => actions.push(MainWidgetAction::OpenMainMenu),
            DialogsPanelAction::LockApp => actions.push(MainWidgetAction::LockNow),
            DialogsPanelAction::OpenPasscodeSettings => {
                actions.push(MainWidgetAction::OpenPrivacySettings);
            }
            DialogsPanelAction::SelectPeer(peer_id) => {
                // Not `mark_read`: like `HistoryInner::readTill`, only the messages shown on
                // screen are read, so the unread bar and counter survive until they are seen.
                let reselected = self.history.active_peer() == peer_id;
                session.show_peer_history(
                    peer_id,
                    SectionShow::clear_stack(),
                    MsgId::SHOW_AT_UNREAD,
                );
                // `Widget::chosenRow`: in one column "View as messages" opens the chat itself.
                let as_messages = session.adaptive().is_one_column()
                    && session_backend.views_forum_as_messages(peer_id);
                if session_backend.is_forum_peer(peer_id) && !as_messages {
                    self.history
                        .open_section(HistorySectionKind::ForumTopics { peer_id });
                } else {
                    self.history.close_section();
                }
                self.history.close_monoforum_section();
                // A click on the open chat jumps to its end; a newly opened chat is positioned
                // by `ShowAtUnreadMsgId` (first unread message or the bottom).
                if reselected {
                    self.history.request_scroll_to_bottom(peer_id);
                }
                self.tabbed_panel.hide_fast();
                self.autocomplete.dismiss();
                self.last_jumped_msg = None;
            }
            DialogsPanelAction::JumpToDate(peer_id) => {
                // The search may be left open in another chat: the date is one of that chat.
                if self.history.active_peer() != peer_id {
                    let show = SectionShow::clear_stack();
                    session.show_peer_history(peer_id, show, MsgId::SHOW_AT_UNREAD);
                }
                let title = session_backend
                    .peer_summary(peer_id)
                    .map_or_else(String::new, |peer| peer.title);
                let now = HistoryBackend::current_unix_time(session_backend)
                    .unwrap_or_else(tg_app_info::dialogs::mute_label::unix_now);
                self.history.open_calendar_box(peer_id, title, now as i32);
            }
            // `Controller::showThread`: a found message of the open topic is shown in it.
            DialogsPanelAction::SelectMessage { peer_id, msg_id }
                if self
                    .dialogs
                    .search_state
                    .search_place()
                    .is_some_and(|of| self.history.search_place() == Some((peer_id, of))) =>
            {
                self.history
                    .show_found_in_place(msg_id, session_backend, now_ms);
            }
            DialogsPanelAction::SelectMessage { peer_id, msg_id } => {
                session.show_peer_history(peer_id, SectionShow::clear_stack(), msg_id);
                self.tabbed_panel.hide_fast();
                self.autocomplete.dismiss();
                self.last_jumped_msg = None;
                if self.history.active_peer() == peer_id {
                    self.history
                        .jump_to_message(msg_id, session_backend, now_ms);
                    self.last_jumped_msg = Some((peer_id, msg_id));
                }
            }
            DialogsPanelAction::SelectFolder(filter_id) => {
                session.set_active_filter(filter_id);
                self.dialogs.active_filter = filter_id;
            }
            DialogsPanelAction::OpenFoldersSettings => {
                let settings_backend = session_backend.create_settings_backend();
                let ctrl = self.ensure_settings(settings_backend);
                ctrl.push_section(SettingsSection::Folders);
                self.last_settings_page = Some(SettingsPage::Main);
                session.show_settings(SettingsPage::Main);
            }
            DialogsPanelAction::OpenBotApp(peer_id) => {
                actions.push(MainWidgetAction::OpenMiniApp {
                    bot_id: peer_id,
                    url: None,
                    start_param: None,
                    confirm_open: false,
                    origin: MiniAppOrigin::default(),
                });
            }
            DialogsPanelAction::ActivateSuggestion(suggestion) => {
                let (embedded, accent) = self.last_theme;
                crate::window::shortcuts_wiring::activate_promo_suggestion(
                    self,
                    suggestion,
                    session,
                    session_backend,
                    embedded,
                    accent,
                    actions,
                );
            }
            DialogsPanelAction::Toast(msg) => actions.push(MainWidgetAction::Toast(msg)),
            DialogsPanelAction::Archived(chats) => {
                let active = session.active_peer();
                self.undo_toast.archived(chats, active, session_backend);
            }
            DialogsPanelAction::Refused(refusal) => {
                let error = UserFacingError::LimitBox(refusal);
                actions.push(MainWidgetAction::UserError(error));
            }
            DialogsPanelAction::CreateFolder(chats) => {
                actions.push(MainWidgetAction::CreateFolder(chats));
            }
            DialogsPanelAction::Ask(question) => {
                self.ask_dialogs_question(question, session_backend);
            }
            DialogsPanelAction::OpenInNewWindow(peer_id) => {
                actions.push(MainWidgetAction::OpenInNewWindow(peer_id));
            }
            DialogsPanelAction::OpenMuteFor(peer_id) => {
                actions.push(MainWidgetAction::InfoEvent(InfoWrapEvent::OpenMuteFor(
                    peer_id,
                )));
            }
            DialogsPanelAction::OpenSelectTone(peer_id) => {
                actions.push(MainWidgetAction::InfoEvent(InfoWrapEvent::OpenSelectTone(
                    peer_id,
                )));
            }
            DialogsPanelAction::ConfirmDelete {
                peer_id,
                just_clear,
            } => {
                actions.push(MainWidgetAction::InfoEvent(if just_clear {
                    InfoWrapEvent::OpenClearHistory(peer_id)
                } else {
                    InfoWrapEvent::OpenDelete {
                        peer_id,
                        message_ids: Vec::new(),
                    }
                }));
            }
            // `Filler::addBlockUser`: a blocked bot restarts, a user gets `PeerMenuBlockUserBox`,
            // unblocking and blocking a bot happen directly.
            DialogsPanelAction::ToggleBlock(peer_id) => {
                let profile =
                    tg_app_core::info::backend::InfoBackend::peer_profile(session_backend, peer_id);
                let kind = profile.as_ref().map(|p| p.kind);
                let blocked = profile.as_ref().is_some_and(|p| p.is_blocked);
                if blocked && kind == Some(tg_app_info::info::InfoPeerKind::Bot) {
                    actions.push(MainWidgetAction::InfoEvent(InfoWrapEvent::RestartBot(
                        peer_id,
                    )));
                } else if !blocked
                    && let Some(p) =
                        profile.filter(|p| p.kind == tg_app_info::info::InfoPeerKind::User)
                {
                    let name = p
                        .title
                        .split_whitespace()
                        .next()
                        .unwrap_or(&p.title)
                        .to_owned();
                    actions.push(MainWidgetAction::InfoEvent(InfoWrapEvent::OpenBlockUser {
                        peer_id,
                        name,
                    }));
                } else if let Some(toast) = tg_app_info::dialogs::inner::toggle_block_from_chat_list(
                    session_backend,
                    peer_id,
                ) {
                    actions.push(MainWidgetAction::Toast(toast));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_main_column(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        theme_mode: ThemeMode,
        embedded_theme: EmbeddedType,
        accent_color: Option<ThemeColor>,
        theme_colors: &dyn Colors,
        palette: &Palette,
        strings: &dyn Strings,
        now_ms: i64,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        let slide_offset = session
            .active_slide_offset(tg_app_core::clock::now(), rect.width().min(140.0))
            .unwrap_or(0.0);
        if session.is_animating() {
            ui.ctx().request_repaint();
        }
        let shifted_rect = rect.translate(Vec2::new(slide_offset, 0.0));

        // Ensure the single shared AudioPlayerBar is wired to the session's MediaBackend (with
        // real cpal in app, headless in tests) and propagate live CoreSettings into HistoryWidget.
        self.ensure_shared_audio_attached(session_backend);
        self.sync_live_core_settings();

        // Single unified top AudioPlayerBar docked above the main column (shared across History
        // and Media/Info/Settings sections).
        let mut content_top = shifted_rect.top();
        if self.history.media_runtime().audio_player_bar().is_visible() {
            let bar_rect = Rect::from_min_size(
                shifted_rect.min,
                Vec2::new(shifted_rect.width(), MEDIA_PLAYER_HEIGHT),
            );
            let mut bar_ev = None;
            ui.scope_builder(UiBuilder::new().max_rect(bar_rect), |ui| {
                ui.set_clip_rect(rect);
                bar_ev = self
                    .history
                    .media_runtime_mut()
                    .show_top_audio_bar_with_base(
                        ui,
                        Some(session_backend as &dyn MediaBackend),
                        palette,
                        now_ms,
                    );
            });
            if let Some(ev) = bar_ev {
                match ev {
                    AudioPlayerBarEvent::Closed => {
                        self.history.media_runtime_mut().clear_unmuted_round_video();
                    }
                    AudioPlayerBarEvent::ShowItem(full_id)
                        if let Some(account) =
                            self.history.media_runtime().account_of_message(full_id) =>
                    {
                        self.player_click = Some((account, full_id));
                    }
                    AudioPlayerBarEvent::ShowItem(full_id) => {
                        let pid = PeerId(full_id.peer.0);
                        let mid = MsgId(
                            full_id
                                .msg
                                .0
                                .clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                                as i32,
                        );
                        session.show_peer_history(pid, SectionShow::clear_stack(), mid);
                        self.last_jumped_msg = None;
                    }
                }
            }
            content_top = bar_rect.bottom();
        }

        let content_rect = Rect::from_min_max(
            Pos2::new(shifted_rect.left(), content_top),
            shifted_rect.max,
        );

        ui.scope_builder(UiBuilder::new().max_rect(content_rect), |ui| {
            ui.set_clip_rect(rect);
            let section = session.main_section().cloned();
            if !matches!(section, Some(SectionMemento::Statistics { .. })) {
                self.leave_statistics();
            }
            match section {
                Some(SectionMemento::Settings { .. }) if self.settings_as_layer => {
                    self.render_history_section(
                        ui,
                        session,
                        session_backend,
                        palette,
                        strings,
                        now_ms,
                        actions,
                    );
                }
                Some(SectionMemento::PeerInfo { .. }) if self.info_as_layer => {
                    self.render_history_section(
                        ui,
                        session,
                        session_backend,
                        palette,
                        strings,
                        now_ms,
                        actions,
                    );
                }
                Some(SectionMemento::Settings { page }) => {
                    self.render_settings_section(
                        ui,
                        page,
                        session,
                        session_backend,
                        embedded_theme,
                        accent_color,
                        actions,
                    );
                }
                Some(SectionMemento::Statistics { peer_id, screen }) => {
                    self.render_statistics_section(
                        ui,
                        peer_id,
                        screen,
                        session,
                        session_backend,
                        theme_mode,
                        actions,
                    );
                }
                Some(SectionMemento::PeerInfo { peer_id, tab }) => {
                    show_info_page(&mut self.main_info, peer_id, tab, session_backend);
                    let events = show_info_with_sound_toggle(
                        &mut self.main_info,
                        peer_id,
                        ui,
                        session_backend,
                        false,
                        theme_colors,
                    );
                    for ev in events {
                        match ev {
                            InfoWrapEvent::CloseOrBack => {
                                session.show_back_from_stack(SectionShow::forward());
                            }
                            InfoWrapEvent::OpenHistory(pid) => {
                                session.show_peer_history(
                                    pid,
                                    SectionShow::forward(),
                                    MsgId::SHOW_AT_UNREAD,
                                );
                            }
                            other => actions.push(MainWidgetAction::InfoEvent(other)),
                        }
                    }
                }
                Some(SectionMemento::PeerHistory { .. }) | None => {
                    self.render_history_section(
                        ui,
                        session,
                        session_backend,
                        palette,
                        strings,
                        now_ms,
                        actions,
                    );
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_settings_section(
        &mut self,
        ui: &mut Ui,
        page: SettingsPage,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        embedded_theme: EmbeddedType,
        accent_color: Option<ThemeColor>,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        if self.settings.is_none() {
            self.ensure_settings(session_backend.create_settings_backend());
        }
        let Some(ctrl) = self.settings.as_mut() else {
            return;
        };

        ctrl.host_top_bar = self.settings_as_layer;
        ctrl.core_settings.chat_filters_horizontal = !session.filters_enabled();
        ctrl.live_theme
            .follow(embedded_theme, accent_color, self.custom_palette.as_deref());
        ctrl.chat.system_dark_mode = self.system_dark_mode;
        ctrl.chat.system_accent = self.system_accent;
        ctrl.privacy.top_peers_enabled =
            tg_app_info::dialogs::backend::DialogsBackend::top_peers_enabled(session_backend);

        if self.last_settings_page != Some(page) {
            self.last_settings_page = Some(page);
            let mapped = SettingsSection::from_shell_page(page);
            ctrl.section_stack.clear();
            ctrl.section_stack.push(SettingsSection::Main);
            if mapped != SettingsSection::Main {
                ctrl.section_stack.push(mapped);
            }
            if page == SettingsPage::Connection {
                ctrl.advanced.panel = AdvancedSubPanel::ProxyEditor;
            }
        }

        use tg_app_info::dialogs::backend::DialogsBackend;
        use tg_app_settings::settings::suggestions::{VALIDATE_PASSWORD, VALIDATE_PHONE};
        let promo = DialogsBackend::promo_data(session_backend);
        let suggests = |key: &str| {
            promo
                .as_ref()
                .is_some_and(|promo| promo.pending_suggestions.iter().any(|k| k == key))
        };
        ctrl.suggestions.validate_phone = suggests(VALIDATE_PHONE);
        ctrl.suggestions.validate_password = suggests(VALIDATE_PASSWORD);

        let before_kind = ctrl.live_theme.kind;
        let before_accent = ctrl.live_theme.accent;
        let before_file = ctrl.live_theme.is_file_theme;
        let before_lang = ctrl.language.active_lang_code.clone();

        let emitted = ctrl.show(ui, session_backend.connection_status(), session.layout());
        for key in ctrl.suggestions.take_dismissed() {
            // Hidden at once; the server is told in the background.
            let _ = DialogsBackend::dismiss_promo_suggestion(session_backend, None, key);
        }

        if ctrl.live_theme.kind != before_kind
            || ctrl.live_theme.accent != before_accent
            || ctrl.live_theme.is_file_theme != before_file
        {
            actions.push(MainWidgetAction::ApplyTheme {
                kind: ctrl.live_theme.kind,
                accent: ctrl.live_theme.accent,
            });
        }
        if ctrl.language.active_lang_code != before_lang {
            actions.push(MainWidgetAction::ApplyLanguage(
                ctrl.language.active_lang_code.clone(),
            ));
        }

        if let Some(act) = emitted {
            match act {
                SettingsAction::Back => {
                    self.last_settings_page = None;
                    session.show_back_from_stack(SectionShow::forward());
                }
                SettingsAction::NavigatePage(next_page) => {
                    session.show_settings(next_page);
                }
                SettingsAction::ToggleTheme => {
                    actions.push(MainWidgetAction::ToggleTheme);
                }
                SettingsAction::ToggleFoldersSidebar => {
                    actions.push(MainWidgetAction::ToggleFoldersSidebar);
                }
                SettingsAction::OpenPasscodeSetup => {
                    actions.push(MainWidgetAction::OpenPasscodeSetup);
                }
                SettingsAction::SetConnectionStatus(status) => {
                    session_backend.set_connection_status(status);
                }
                SettingsAction::SetProxyEnabled(enabled) => {
                    session_backend.set_proxy_enabled(enabled);
                }
                SettingsAction::OpenPayments(screen) => {
                    actions.push(MainWidgetAction::OpenPayments { screen, slug: None });
                }
                SettingsAction::OpenBusiness => {
                    actions.push(MainWidgetAction::OpenBusiness);
                }
                SettingsAction::OpenEditSelfColor => {
                    actions.push(MainWidgetAction::OpenEditSelfColor);
                }
                SettingsAction::OpenLink(url) => actions.push(MainWidgetAction::OpenLink(url)),
                SettingsAction::OpenProfileQr => {
                    let me = HistoryBackend::self_peer(session_backend).0;
                    actions.push(MainWidgetAction::InfoEvent(InfoWrapEvent::OpenPeerQr(me)));
                }
                SettingsAction::OpenChat(peer) => {
                    self.last_settings_page = None;
                    let place = MsgId::SHOW_AT_UNREAD;
                    session.show_peer_history(PeerId(peer), SectionShow::default(), place);
                }
                SettingsAction::OpenDownloads => {
                    let me = HistoryBackend::self_peer(session_backend).0;
                    session.show_downloads(me);
                }
                SettingsAction::ToggleTopPeers(enabled) => {
                    let _ = tg_app_info::dialogs::backend::DialogsBackend::toggle_top_peers(
                        session_backend,
                        enabled,
                    );
                    ctrl.privacy.top_peers_enabled =
                        tg_app_info::dialogs::backend::DialogsBackend::top_peers_enabled(
                            session_backend,
                        );
                }
                SettingsAction::RequestLogout => {
                    actions.push(MainWidgetAction::RequestLogout);
                }
                SettingsAction::ConfirmScaleRestart(scale) => {
                    actions.push(MainWidgetAction::ConfirmScaleRestart(scale));
                }
                SettingsAction::RestartWithFont(family) => {
                    actions.push(MainWidgetAction::RestartWithFont(family));
                }
            }
        }

        // Push any settings modified in this frame directly into HistoryWidget::apply_core_settings.
        self.sync_live_core_settings();
    }

    /// The statistics are not on screen any more, however they were left.
    fn leave_statistics(&mut self) {
        if self.last_stats_key.take().is_some()
            && let Some(statistics) = &mut self.statistics
        {
            statistics.forget();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_statistics_section(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        screen: StatisticsScreen,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        theme_mode: ThemeMode,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        session_backend.set_stats_target_peer(peer_id);
        let stats = self.statistics.get_or_insert_with(|| {
            StatisticsScreenHost::new(session_backend.create_stats_backend(), theme_mode)
        });
        if self.last_stats_key != Some((peer_id, screen)) {
            stats.open_screen_fresh(screen);
            self.last_stats_key = Some((peer_id, screen));
        }
        stats.sync_theme(theme_mode);
        let closed = stats.show(ui, true);
        if stats.take_open_affiliate_peer().is_some() {
            actions.push(bot_earn_affiliate_action(
                session_backend.peer_summary(peer_id).as_ref(),
            ));
        }
        if closed {
            self.last_stats_key = None;
            session.show_back_from_stack(SectionShow::forward());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_history_section(
        &mut self,
        ui: &mut Ui,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        palette: &Palette,
        strings: &dyn Strings,
        now_ms: i64,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        let peer_id = session.active_peer();
        let can_go_back =
            history_can_go_back(session, self.settings_as_layer || self.info_as_layer);
        let info_open = session.third_section().is_some();
        let is_chat_wide = session.adaptive().is_chat_wide();

        if peer_id.is_zero() {
            self.chat_on_screen = PeerId::ZERO;
            self.history.chat_closed();
            self.render_empty_chat_pane(ui, palette, strings);
            return;
        }
        if let Some(reason) = session_backend.peer_unavailable_reason(peer_id) {
            actions.push(self.leave_unavailable_peer(session, peer_id, reason));
            self.render_empty_chat_pane(ui, palette, strings);
            ui.ctx().request_repaint();
            return;
        }
        self.chat_on_screen = peer_id;
        self.history
            .set_one_column(session.adaptive().is_one_column());
        self.history
            .set_searches_in_column(!session.adaptive().is_one_column());
        self.history
            .set_menu_elsewhere(self.switcher_open || self.dialogs.inner.is_context_menu_open());
        if self.prepared_chat != peer_id {
            self.prepared_chat = peer_id;
            session_backend.prepare_open_chat(peer_id);
        }

        // Looked for once, when a pull begins: the place it leads to stays the same.
        if self.history.wants_next_unread_channel() {
            let promoted = session_backend
                .promo_data()
                .and_then(|promo| promo.promo_peer);
            let shown = |peer| {
                Some(peer) != promoted && session_backend.peer_unavailable_reason(peer).is_none()
            };
            let folder = session.active_filter();
            let next =
                super::next_unread::next_unread_channel(&*session_backend, folder, peer_id, shown);
            self.history.set_next_unread_channel(next);
        }

        if session_backend.is_live_session() {
            self.history.set_is_premium(
                tg_app_core::chat_helpers::backend::ChatHelpersBackend::is_premium(session_backend),
            );
        }
        let note = super::field_helpers::suggestion_keys(
            ui.ctx(),
            &mut self.history,
            &mut self.autocomplete,
            session_backend,
        );
        actions.extend(note.map(MainWidgetAction::Toast));
        let free = !self.history.selects_messages();
        self.dialogs.keep_search_focus(ui.ctx(), free);
        let mode_before = self.history.chat_compose_mut().mode.clone();
        let emitted = self.history.show_with_backend(
            ui,
            peer_id,
            session_backend,
            can_go_back,
            info_open,
            is_chat_wide,
            palette,
            strings,
        );
        self.intercept_message_menu_forward(peer_id, mode_before);
        self.follow_column_search();

        let target_msg = session.active_msg_id();
        if target_msg.is_regular() && self.last_jumped_msg != Some((peer_id, target_msg)) {
            self.history
                .jump_to_message(target_msg, session_backend, now_ms);
            self.last_jumped_msg = Some((peer_id, target_msg));
        }

        // A section of the chat can be shown before the chat itself: then the field is not its own yet.
        if self.history.active_peer() == peer_id
            && self
                .pending_compose_prefill
                .as_ref()
                .is_some_and(|(target_peer, _)| *target_peer == peer_id)
            && let Some((_, text)) = self.pending_compose_prefill.take()
        {
            let compose = self.history.chat_compose_mut();
            compose.text = text.clone();
            compose
                .rich_edit
                .set_text_with_entities(tg_text::TextWithEntities::simple(text));
        }

        let now_secs = ui.ctx().input(|i| i.time);
        if let Some(act) = emitted {
            self.apply_history_action(act, session, session_backend, now_secs, actions);
        }
        for error in self.history.take_user_errors() {
            actions.push(MainWidgetAction::UserError(error));
        }

        // Wire chat_helpers FieldAutocompleteView & TabbedPanel directly to the compose bar.
        let compose_rect = self.history.last_compose_rect();
        if compose_rect.is_positive() {
            self.render_chat_helpers(ui.ctx(), compose_rect, session_backend, palette, actions);
        }
        self.ask_about_recording(ui, session, session_backend, palette);
    }

    fn render_chat_helpers(
        &mut self,
        ctx: &egui::Context,
        compose_rect: Rect,
        session_backend: &mut dyn AppSession,
        palette: &Palette,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        let now_secs = ctx.input(|i| i.time);
        // A panel that was opened for another place is not for this one.
        let place = self.history.field_place();
        if self
            .panel_place
            .replace(place)
            .is_some_and(|of| of != place)
            && !self.tabbed_docked
        {
            self.tabbed_panel.hide_fast();
        }

        // 1. Field autocomplete (`@mention`, `#hashtag`, `/command`, `:emoji`, single-emoji stickers).
        let note = super::field_helpers::show_autocomplete(
            ctx,
            &mut self.history,
            &mut self.autocomplete,
            &mut self.emoji_cache,
            palette,
            session_backend,
        );
        actions.extend(note.map(MainWidgetAction::Toast));

        // The emoji button of the send files box (`SendFilesBox::setupEmojiPanel`).
        let files_button = self.history.files_emoji_button();
        if self.history.take_files_emoji_pressed() {
            if self.panel_for_files {
                self.tabbed_panel.toggle_animated(now_secs);
            } else {
                self.panel_for_files = true;
                self.tabbed_docked = false;
                self.tabbed_panel
                    .set_active_tab(tg_app_settings::chat_helpers::SelectorTab::Emoji);
                self.tabbed_panel.show_animated(now_secs);
            }
        }
        let files_box = tg_app_history::history::compose_boxes::FILES_BOX;
        if tg_ui::over::is_covered_besides(ctx, files_box) && !self.tabbed_docked {
            // It would come before the page in the order of the keys.
            self.tabbed_panel.hide_fast();
        }
        if self.panel_for_files && files_button.is_none() {
            self.panel_for_files = false;
            self.tabbed_panel.hide_fast();
        }
        self.tabbed_panel
            .selector_mut()
            .set_emoji_only(self.panel_for_files);
        self.history
            .set_files_emoji_panel_open(self.panel_for_files && self.tabbed_panel.is_open());
        self.history
            .set_emoji_panel_open(!self.panel_for_files && self.tabbed_panel.is_open());
        let anchor = super::field_helpers::panel_anchor(compose_rect, files_button);

        // 2. Floating Emoji / Stickers / GIFs tabbed panel anchored above compose bar (the docked
        //    third-column mode renders in `render_docked_tabbed_panel`).
        if self.tabbed_panel.is_rendered() && !self.tabbed_docked {
            let mut panel_events = Vec::new();
            let _ = self.tabbed_panel.show(
                ctx,
                anchor,
                session_backend,
                &mut self.emoji_cache,
                palette,
                |ev| panel_events.push(ev),
            );
            if self.panel_for_files {
                // `TabbedSelector::Mode::EmojiOnly`.
                panel_events.retain(|ev| {
                    matches!(
                        ev,
                        ChatHelpersEvent::EmojiChosen { .. }
                            | ChatHelpersEvent::CustomEmojiChosen { .. }
                    )
                });
                // The box was clicked last, so it would be over the panel.
                ctx.move_to_top(egui::LayerId::new(
                    egui::Order::Foreground,
                    Id::unique("tg_tabbed_panel_area"),
                ));
            }
            self.handle_tabbed_panel_events(panel_events, session_backend, now_secs, actions);
        }
    }

    fn handle_tabbed_panel_events(
        &mut self,
        panel_events: Vec<ChatHelpersEvent>,
        session_backend: &mut dyn AppSession,
        now_secs: f64,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        if self.tabbed_panel.take_sticker_settings_requested() {
            if !self.tabbed_docked {
                self.tabbed_panel.hide_animated(now_secs);
            }
            actions.push(MainWidgetAction::OpenStickerSetsSettings);
        }
        for event in panel_events {
            let note = super::field_helpers::panel_event(
                event,
                &mut self.history,
                &mut self.tabbed_panel,
                self.tabbed_docked,
                session_backend,
                now_secs,
            );
            actions.extend(note.map(MainWidgetAction::Toast));
        }
    }

    /// The third column has room for one of the two: the emoji that open take the place of the
    /// profile (`HistoryWidget::toggleTabbedSelectorMode`), a profile that opens takes theirs
    /// (`Window::Columns::setThirdSectionInfoEnabled`).
    fn share_third_column(&mut self, ctx: &egui::Context, session: &mut SessionController) {
        let profile = matches!(
            session.third_section(),
            Some(SectionMemento::PeerInfo { .. })
        );
        // The panel of a box over the chat stays with the box.
        let of_a_box = self.panel_for_files || tg_ui::over::is_covered(ctx);
        if !profile || !self.tabbed_panel.is_open() || of_a_box {
            return;
        }
        if self.tabbed_docked {
            self.tabbed_panel.hide_fast();
        } else {
            session.close_third_section();
        }
    }

    /// Decides whether the tabbed selector docks as a third column this frame
    /// (`HistoryWidget::toggleTabbedSelectorMode` with `canShowThirdSection`) and returns the
    /// column width to reserve (`0.0` keeps the floating panel).
    fn update_tabbed_dock(
        &mut self,
        session: &SessionController,
        body_w: f32,
        dialogs_w: f32,
        third_w: f32,
    ) -> f32 {
        let history_shown = !session.active_peer().is_zero()
            && match session.main_section() {
                Some(SectionMemento::PeerHistory { .. }) | None => true,
                Some(SectionMemento::Settings { .. }) => self.settings_as_layer,
                Some(SectionMemento::PeerInfo { .. }) => self.info_as_layer,
                Some(_) => false,
            };
        let eligible = history_shown
            && !self.panel_for_files
            && third_w <= 0.0
            && body_w >= minimal_three_column_width(dialogs_w > 0.0) as f32
            && body_w - dialogs_w - TABBED_DOCK_WIDTH >= COLUMN_MIN_WIDTH_MAIN as f32;
        if eligible {
            // A docked section has no show/hide animation.
            if self.tabbed_panel.is_rendered() && !self.tabbed_panel.is_open() {
                self.tabbed_panel.hide_fast();
            } else if self.tabbed_panel.is_open() && self.tabbed_panel.is_animating() {
                self.tabbed_panel.show_immediate();
            }
        }
        self.tabbed_docked = eligible && self.tabbed_panel.is_open();
        self.docked_tabbed_rect = None;
        if self.tabbed_docked {
            TABBED_DOCK_WIDTH
        } else {
            0.0
        }
    }

    /// Renders the docked full-height Emoji / Stickers / GIFs column (`ChatHelpers::TabbedSection`)
    /// through [`TabbedPanel::show_docked`] in the slot reserved by [`Self::update_tabbed_dock`].
    fn render_docked_tabbed_panel(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        session_backend: &mut dyn AppSession,
        palette: &Palette,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        self.docked_tabbed_rect = Some(rect);
        let now_secs = ui.ctx().input(|i| i.time);
        let mut events = Vec::new();
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(rect);
            let _ = self.tabbed_panel.show_docked(
                ui,
                rect,
                session_backend,
                &mut self.emoji_cache,
                palette,
                |ev| events.push(ev),
            );
        });
        self.handle_tabbed_panel_events(events, session_backend, now_secs, actions);
    }

    /// Does what a chat view asked for: in the main window or in a separate one.
    fn apply_history_action(
        &mut self,
        act: HistoryAction,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        now_secs: f64,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        match act {
            HistoryAction::Back => {
                self.tabbed_panel.hide_fast();
                session.show_back_from_stack(SectionShow::forward());
            }
            HistoryAction::TogglePeerInfo(pid) => {
                session.toggle_peer_info(pid);
            }
            HistoryAction::ShowPeerInfo(pid) => {
                session.show_peer_info_layer(pid);
            }
            HistoryAction::SendMessage { peer_id, .. } => {
                Backend::mark_read(session_backend, peer_id);
            }
            HistoryAction::ForwardMessages {
                from_peer,
                msg_ids,
                options,
            } => {
                self.request_forward_box(from_peer, msg_ids);
                if let Some((.., asked)) = &mut self.pending_forward {
                    *asked = options;
                }
            }
            HistoryAction::OpenSection(section) => {
                let peer_id = section.peer_id();
                session.show_peer_history(peer_id, SectionShow::forward(), MsgId::SHOW_AT_END);
                self.history.open_section(section);
            }
            HistoryAction::CommentsUnavailable { reason, was_open } => {
                actions.push(MainWidgetAction::PeerUnavailable { reason, was_open });
            }
            HistoryAction::OpenStickerSet(set) => {
                actions.push(MainWidgetAction::OpenStickerSet(set));
            }
            HistoryAction::OpenMedia {
                peer_id,
                msg_id,
                album_index,
            } => {
                actions.push(MainWidgetAction::OpenHistoryMedia {
                    peer_id,
                    msg_id,
                    album_index,
                });
            }
            HistoryAction::OpenVideoAt {
                peer_id,
                msg_id,
                position_ms,
            } => {
                actions.push(MainWidgetAction::OpenVideoAt {
                    peer_id,
                    msg_id,
                    position_ms,
                });
            }
            HistoryAction::SearchTag(tag) => {
                actions.push(MainWidgetAction::SearchTag(tag));
            }
            HistoryAction::OpenLink(url) => {
                actions.push(MainWidgetAction::OpenLink(url));
            }
            HistoryAction::SaveFileAs {
                peer_id,
                msg_id,
                file_name,
            } => actions.push(MainWidgetAction::SaveFileAs {
                peer_id,
                msg_id,
                file_name,
            }),
            HistoryAction::OpenFile {
                peer_id,
                msg_id,
                file_name,
            } => actions.push(MainWidgetAction::OpenFile {
                peer_id,
                msg_id,
                file_name,
            }),
            HistoryAction::OpenHiddenLink { url, force_confirm } => {
                actions.push(MainWidgetAction::OpenHiddenLink { url, force_confirm });
            }
            HistoryAction::OpenInvoice { invoice_id, .. } => {
                actions.push(MainWidgetAction::OpenPayments {
                    screen: tg_app_info::payments::PaymentsScreen::Checkout,
                    slug: Some(invoice_id),
                });
            }
            HistoryAction::TopicCommand {
                peer_id,
                topic_root_id,
                command,
            } => {
                actions.push(MainWidgetAction::TopicCommand {
                    peer_id,
                    topic_root_id,
                    command,
                });
            }
            HistoryAction::AskDeleteTopic {
                peer_id,
                topic_root_id,
            } => {
                actions.push(MainWidgetAction::AskDeleteTopic {
                    peer_id,
                    topic_root_id,
                });
            }
            HistoryAction::AskSensitive { peer_id, msg_id } => {
                actions.push(MainWidgetAction::AskSensitive { peer_id, msg_id });
            }
            HistoryAction::UnlockPaidMedia {
                peer_id,
                msg_id,
                stars_amount,
                title,
            } => {
                actions.push(MainWidgetAction::OpenPayments {
                    screen: tg_app_info::payments::PaymentsScreen::Stars,
                    slug: Some(format!(
                        "paid_media:{}:{}:{}:{}",
                        peer_id.0, msg_id.0, stars_amount, title
                    )),
                });
            }
            HistoryAction::BuyStars => {
                actions.push(MainWidgetAction::OpenPayments {
                    screen: tg_app_info::payments::PaymentsScreen::Stars,
                    slug: None,
                });
            }
            HistoryAction::OpenMiniApp {
                bot_id,
                url,
                start_param,
                confirm_open,
                origin,
            } => {
                actions.push(MainWidgetAction::OpenMiniApp {
                    bot_id,
                    url,
                    start_param,
                    confirm_open,
                    origin,
                });
            }
            HistoryAction::SwitchInlineChooseChat {
                bot_id,
                bot_username,
                query,
                peer_types,
            } => {
                actions.push(MainWidgetAction::SwitchInlineChooseChat {
                    bot_id,
                    bot_username,
                    query,
                    peer_types,
                });
            }
            HistoryAction::SwitchInlineToPeer {
                target_peer,
                bot_id,
                bot_username,
                query,
            } => {
                actions.push(MainWidgetAction::SwitchInlineToPeer {
                    target_peer,
                    bot_id,
                    bot_username,
                    query,
                });
            }
            HistoryAction::ToggleEmojiPanel(_) => {
                self.tabbed_panel.toggle_animated(now_secs);
            }
            HistoryAction::OpenStory { peer_id, story_id } => {
                actions.push(MainWidgetAction::OpenStory { peer_id, story_id });
            }
            HistoryAction::OpenGiveawayInfo {
                peer_id,
                msg_id,
                channel_id,
                launch_msg_id,
            } => {
                actions.push(MainWidgetAction::OpenGiveawayInfo {
                    peer_id,
                    msg_id,
                    channel_id,
                    launch_msg_id,
                });
            }
            HistoryAction::OpenVideoStream {
                peer_id,
                msg_id,
                call_id,
                access_hash,
                rtmp_stream,
                title,
            } => {
                actions.push(MainWidgetAction::OpenVideoStream {
                    peer_id,
                    msg_id,
                    call_id,
                    access_hash,
                    rtmp_stream,
                    title,
                });
            }
            HistoryAction::OpenModerateMessages {
                peer_id,
                peer_title,
                message_ids,
                participants,
            } => {
                actions.push(MainWidgetAction::OpenModerateMessages {
                    peer_id,
                    peer_title,
                    message_ids,
                    participants,
                });
            }
            HistoryAction::OpenMusicAttach(pid) => {
                actions.push(MainWidgetAction::OpenMusicAttach(pid));
            }
            HistoryAction::OpenNextUnreadChannel(next_peer_id) => {
                // Read meanwhile on another device: there is nothing to go for.
                let row = session_backend.dialog_by_peer(next_peer_id);
                if row.is_some_and(|row| row.badges.unread_counter <= 0) {
                    return;
                }
                session.show_peer_history(
                    next_peer_id,
                    SectionShow::clear_stack(),
                    MsgId::SHOW_AT_UNREAD,
                );
            }
            HistoryAction::OpenPeerProfile(uid) => {
                let own = own_peer(session_backend);
                session.show_person(uid, own, SectionShow::forward());
            }
            HistoryAction::Toast(msg) => actions.push(MainWidgetAction::Toast(msg)),
            HistoryAction::ToggleArchive(peer_id) => {
                let told = self.toggle_archived(peer_id, session.active_peer(), session_backend);
                actions.extend(told.map(MainWidgetAction::Toast));
            }
            HistoryAction::LeaveNews(peer_id) => {
                let row = session_backend.dialog_by_peer(peer_id);
                if row.is_some_and(|row| row.username.is_some()) {
                    let out = ChannelMove::OutOfNews;
                    self.history
                        .move_channel(session_backend, peer_id, out, now_secs);
                } else {
                    self.dialogs_question = Some(
                        tg_app_info::dialogs::widget::DialogsQuestion::LeaveNews(peer_id),
                    );
                }
            }
            HistoryAction::PeerMenu { peer_id, command } => {
                crate::window::peer_menu_actions::run_peer_menu_command(
                    peer_id,
                    command,
                    session,
                    session_backend,
                    actions,
                );
                if command == tg_app_history::history::peer_menu::PeerMenuCommand::StoryArchive {
                    let info = if session.third_section().is_some() {
                        &mut self.third_info
                    } else {
                        &mut self.main_info
                    };
                    info.set_peer(peer_id);
                    info.open_stories(true);
                }
            }
        }
    }

    /// Opens what was chosen in the menu of a userpic in the stories strip
    /// (`Dialogs::Stories::FillSourceMenu`).
    fn show_strip_page(
        &mut self,
        page: StripPage,
        session: &mut SessionController,
        session_backend: &dyn AppSession,
    ) {
        match page {
            StripPage::Chat(peer) => session.show_peer_history(
                PeerId(peer.0),
                SectionShow::forward(),
                MsgId::SHOW_AT_UNREAD,
            ),
            StripPage::Profile(peer) => {
                session.show_peer_info(PeerId(peer.0), SectionShow::forward());
            }
            StripPage::OwnStories { archive } => {
                let Some(own) = own_peer(session_backend) else {
                    return;
                };
                session.show_person(own, Some(own), SectionShow::forward());
                let info = if session.third_section().is_some() {
                    &mut self.third_info
                } else {
                    &mut self.main_info
                };
                info.set_peer(own);
                info.open_stories(archive);
            }
        }
    }

    /// Turns a Forward chosen in the message menu / selection bar this frame (which
    /// `HistoryWidget` starts as an in-place `ComposeMode::Forward`) into the "Forward to..."
    /// box, restoring the composer.
    fn intercept_message_menu_forward(&mut self, peer_id: PeerId, mode_before: ComposeMode) {
        if matches!(mode_before, ComposeMode::Forward { .. }) {
            return;
        }
        let compose = self.history.chat_compose_mut();
        let started = match &compose.mode {
            ComposeMode::Forward {
                from_peer, msg_ids, ..
            } if *from_peer == peer_id => Some((*from_peer, msg_ids.clone())),
            _ => None,
        };
        if let Some((from_peer, msg_ids)) = started {
            compose.mode = mode_before;
            self.request_forward_box(from_peer, msg_ids);
        }
    }

    /// Empty chat pane (`HistoryWidget::paintEvent` without a peer): the chat wallpaper with the
    /// centered `lng_willbe_history` service pill (`msgServiceFont`, `msgServicePadding`,
    /// `msgPadding`), raised by the hidden composer height.
    fn render_empty_chat_pane(&mut self, ui: &mut Ui, palette: &Palette, strings: &dyn Strings) {
        let rect = ui.max_rect();
        let dialog_colors = DialogColors::new(palette);
        let mut bg = dialog_colors.color("msgServiceBg");
        let fg = dialog_colors.color("msgServiceFg");
        let background = tg_app_settings::themes::active_chat_background(ui.ctx());
        if let Ok(mut background) = background.lock() {
            background.set_dark_mode(is_dark_palette(palette));
            background.paint(ui, rect, None);
            // The bubble takes the tone of the wallpaper (`ChatTheme::adjustPalette`).
            let paper = &background.resolve_for_peer(None).wallpaper;
            let tone = if paper.is_theme() {
                None
            } else {
                Some(background.average_color(None))
            };
            if let Some(tone) = tone {
                let base = tg_ui::theme::egui_color_to_theme(bg);
                bg = tg_ui::theme::theme_color_to_egui(tg_theme::theme_adjusted_color(base, tone));
            }
        }

        let galley = ui.painter().layout_no_wrap(
            strings.select_chat_prompt().to_owned(),
            font_id_from_style(st::semibold_font),
            fg,
        );
        let (padding, service) = (st::msg_padding, st::msg_service_padding);
        let margin = st::msg_service_margin;
        let w = galley.size().x.ceil() + (padding.left.0 + padding.right.0) as f32;
        let h = galley.size().y.round() + (service.top.0 + service.bottom.0) as f32;
        // `fieldHeight() + 2 * st::historySendPadding`.
        let composer_h = st::history_send_size.height.0 as f32;
        let free = rect.height() - composer_h - h - (margin.top.0 + margin.bottom.0) as f32;
        let pill = Rect::from_min_size(
            Pos2::new(
                rect.left() + ((rect.width() - w) / 2.0).floor(),
                rect.top() + margin.top.0 as f32 + (free / 2.0).floor().max(0.0),
            ),
            Vec2::new(w, h),
        );
        ui.painter()
            .rect_filled(pill, CornerRadius::same((h * 0.5).round() as u8), bg);
        ui.painter().galley(
            pill.min + Vec2::new(padding.left.0 as f32, service.top.0 as f32),
            galley,
            fg,
        );
    }

    /// Renders Settings as tdesktop's centered `Info::LayerWidget` over a dimmed scrim, with the
    /// layer top bar (`st::infoLayerTopBar`: title, search, menu and close buttons).
    #[allow(clippy::too_many_arguments)]
    fn render_settings_layer(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        page: SettingsPage,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        embedded_theme: EmbeddedType,
        accent_color: Option<ThemeColor>,
        palette: &Palette,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        let ctx = ui.ctx().clone();
        let (content_height, scrolled) = self.settings.as_ref().map_or((0.0, 0.0), |ctrl| {
            (ctrl.content_height(), ctrl.content_scrolled())
        });
        let layer = fit_layer_height(
            body,
            settings_layer_rect(body),
            SETTINGS_LAYER_HEADER_HEIGHT + content_height - 1.0,
            scrolled,
        );
        let is_till_bottom = layer.bottom() >= body.bottom();
        let radius = st::box_radius.0.clamp(0, 32) as u8;
        let area_id = ui.make_persistent_id("tg_settings_layer");
        let over = tg_ui::over::Over::page(&ctx, "tg_settings_layer");
        // The recorder of shortcuts takes every key, Escape too.
        let settings = self.settings.as_ref();
        let recording = settings.is_some_and(|s| s.shortcuts.recording.is_some());
        let mut header_event = None;
        Area::new(area_id)
            .order(Order::Middle)
            .fixed_pos(body.min)
            .constrain(false)
            .show(&ctx, |ui| {
                ui.set_clip_rect(body);
                let scrim = ui.interact(body, area_id.with("scrim"), Sense::click());
                tg_ui::dim::dim(ui.painter(), body, 1.0);
                let bottom = if is_till_bottom { 0 } else { radius };
                let corners = CornerRadius {
                    nw: radius,
                    ne: radius,
                    sw: bottom,
                    se: bottom,
                };
                ui.painter().rect_filled(layer, corners, palette.window_bg);

                // Settings body below the layer header, which replaces the controller's own
                // top bar (one search control, as in `Info::LayerWidget`).
                let header = Rect::from_min_size(
                    layer.min,
                    Vec2::new(layer.width(), SETTINGS_LAYER_HEADER_HEIGHT),
                );
                let content = Rect::from_min_max(
                    Pos2::new(layer.left(), header.bottom()),
                    layer.max - Vec2::new(0.0, f32::from(bottom)),
                );
                ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
                    ui.set_clip_rect(content);
                    self.render_settings_section(
                        ui,
                        page,
                        session,
                        session_backend,
                        embedded_theme,
                        accent_color,
                        actions,
                    );
                });

                header_event = self.settings_layer_header(ui, header, radius, palette);

                if over.beside(scrim.clicked())
                    && ctx
                        .input(|i| i.pointer.interact_pos())
                        .is_some_and(|p| !layer.contains(p))
                {
                    header_event = Some(SettingsLayerEvent::Close);
                }
            });

        if !recording && over.back() {
            // As the cross in the header: the search goes first.
            let search = self.settings.as_mut().filter(|ctrl| {
                ctrl.section_stack.len() <= 1
                    && (settings_search_open(&ctx) || !ctrl.search_query.is_empty())
            });
            if let Some(ctrl) = search {
                ctrl.search_query.clear();
                set_settings_search_open(&ctx, false);
            } else if !self
                .settings
                .as_mut()
                .is_some_and(SettingsController::pop_section)
            {
                header_event = Some(SettingsLayerEvent::Close);
            }
        }
        if self.settings_layer_menu_open {
            let over = tg_ui::over::Over::menu(&ctx, "tg_settings_layer_menu");
            if over.back() {
                self.settings_layer_menu_open = false;
            }
            self.settings_layer_menu(&ctx, layer, palette, &mut header_event);
        }

        let Some(event) = header_event else {
            return;
        };
        match event {
            SettingsLayerEvent::Close => {
                self.settings_layer_menu_open = false;
                self.last_settings_page = None;
                set_settings_search_open(&ctx, false);
                session.show_back_from_stack(SectionShow::forward());
            }
            SettingsLayerEvent::Back => {
                if let Some(ctrl) = self.settings.as_mut() {
                    ctrl.pop_section();
                }
            }
            SettingsLayerEvent::ToggleMenu => {
                self.settings_layer_menu_open = !self.settings_layer_menu_open;
            }
            SettingsLayerEvent::Search => {
                if let Some(ctrl) = self.settings.as_mut() {
                    ctrl.section_stack.truncate(1);
                }
                set_settings_search_open(&ctx, true);
            }
            SettingsLayerEvent::EditProfile => {
                self.settings_layer_menu_open = false;
                if let Some(ctrl) = self.settings.as_mut() {
                    ctrl.push_section(SettingsSection::Information);
                }
            }
            SettingsLayerEvent::CreateTheme => {
                self.settings_layer_menu_open = false;
                let editor = tg_app_settings::themes::ThemesTab::Editor;
                tg_app_settings::themes::AppThemesHost::open(&ctx, Some(editor));
            }
            SettingsLayerEvent::Logout => {
                self.settings_layer_menu_open = false;
                actions.push(MainWidgetAction::RequestLogout);
            }
        }
    }

    /// Paints the 56 px layer header (`st::infoLayerTopBar`) and returns the clicked control.
    fn settings_layer_header(
        &mut self,
        ui: &mut Ui,
        header: Rect,
        radius: u8,
        palette: &Palette,
    ) -> Option<SettingsLayerEvent> {
        let mut event = None;
        // Swallow clicks on the header background so the hidden settings top bar never reacts.
        let _ = ui.interact(
            header,
            ui.make_persistent_id("tg_settings_layer_header"),
            Sense::click(),
        );
        ui.painter().rect_filled(
            header,
            CornerRadius {
                nw: radius,
                ne: radius,
                sw: 0,
                se: 0,
            },
            palette.window_bg,
        );
        let (depth, title) = self.settings.as_ref().map_or_else(
            || (1, tg_lang::tr::lng_menu_settings()),
            |ctrl| {
                let depth = ctrl.section_stack.len().max(1);
                let title = if depth > 1 {
                    ctrl.current_section().localized_title()
                } else {
                    tg_lang::tr::lng_menu_settings()
                };
                (depth, title)
            },
        );
        let section = self
            .settings
            .as_ref()
            .map_or(SettingsSection::Main, SettingsController::current_section);
        let more = tg_lang::tr::lng_profile_action_short_more();
        let mut buttons = vec![(
            &st::info_layer_top_bar_close,
            tg_lang::tr::lng_close(),
            SettingsLayerEvent::Close,
        )];
        if matches!(section, SettingsSection::Main | SettingsSection::Chat) {
            let menu = &st::info_layer_top_bar_menu;
            buttons.push((menu, more, SettingsLayerEvent::ToggleMenu));
        }
        if section == SettingsSection::Main {
            let search = &st::info_layer_top_bar_search;
            let name = tg_lang::tr::lng_dlg_filter();
            buttons.push((search, name, SettingsLayerEvent::Search));
        }
        let shown: Vec<_> = buttons
            .iter()
            .map(|(style, name, _)| (*style, name.clone()))
            .collect();
        match layer_top_bar(ui, header, &title, depth > 1, &shown, palette) {
            Some(LayerBarClick::Back) => event = Some(SettingsLayerEvent::Back),
            Some(LayerBarClick::Button(index)) => event = buttons.get(index).map(|b| b.2),
            None => {}
        }

        // The search field itself is the Settings body's (`settings_search.cpp` pins it under
        // the top bar); the header only opens it and its × closes it first.
        let searching = depth == 1
            && (settings_search_open(ui.ctx())
                || self
                    .settings
                    .as_ref()
                    .is_some_and(|ctrl| !ctrl.search_query.is_empty()));
        if searching && event == Some(SettingsLayerEvent::Close) {
            if let Some(ctrl) = self.settings.as_mut() {
                ctrl.search_query.clear();
            }
            set_settings_search_open(ui.ctx(), false);
            event = None;
        }
        event
    }

    /// `Settings::Main::fillTopBarMenu`: "Edit profile" and the attention "Log out" item.
    fn settings_layer_menu(
        &mut self,
        ctx: &egui::Context,
        layer: Rect,
        palette: &Palette,
        event: &mut Option<SettingsLayerEvent>,
    ) {
        let pos = Pos2::new(layer.right() - 8.0 - 200.0, layer.top() + 44.0);
        let response = Area::new(Id::unique("tg_settings_layer_menu"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(palette.window_bg)
                    .corner_radius(CornerRadius::same(8))
                    .shadow(egui::Shadow {
                        offset: [0, 2],
                        blur: 10,
                        spread: 0,
                        color: Color32::from_black_alpha(48),
                    })
                    .inner_margin(egui::Margin::symmetric(0, 6))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let is_chat = self
                            .settings
                            .as_ref()
                            .is_some_and(|c| c.current_section() == SettingsSection::Chat);
                        let chat_items = vec![(
                            st::menu_icon_change_colors,
                            tg_lang::tr::lng_settings_bg_theme_create(),
                            palette.window_bold_fg,
                            SettingsLayerEvent::CreateTheme,
                        )];
                        let main_items = vec![
                            (
                                st::menu_icon_edit,
                                tg_lang::tr::lng_settings_information(),
                                palette.window_bold_fg,
                                SettingsLayerEvent::EditProfile,
                            ),
                            (
                                st::menu_icon_leave_attention,
                                tg_lang::tr::lng_settings_logout(),
                                palette.attention_fg,
                                SettingsLayerEvent::Logout,
                            ),
                        ];
                        let items = if is_chat { chat_items } else { main_items };
                        for (icon, label, color, item_event) in items {
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(200.0, 36.0), Sense::click());
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::MenuItem, true, &label)
                            });
                            if resp.hovered() {
                                ui.painter().rect_filled(rect, 0.0, palette.window_bg_over);
                            }
                            let icon_color = if item_event == SettingsLayerEvent::Logout {
                                palette.attention_fg
                            } else {
                                palette.window_sub_text_fg
                            };
                            paint_style_icon(
                                ui.painter(),
                                Rect::from_center_size(
                                    Pos2::new(rect.left() + 26.0, rect.center().y),
                                    Vec2::splat(24.0),
                                ),
                                icon,
                                &DefaultPaletteResolver,
                                Some(icon_color),
                            );
                            ui.painter().text(
                                Pos2::new(rect.left() + 56.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                &label,
                                font_id_from_style(st::normal_font),
                                color,
                            );
                            if resp.clicked() {
                                *event = Some(item_event);
                            }
                        }
                    });
            })
            .response;
        if event.is_none()
            && ctx.input(|i| i.pointer.any_click())
            && ctx
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|p| !response.rect.contains(p))
        {
            self.settings_layer_menu_open = false;
        }
    }

    fn render_third_column(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        session: &mut SessionController,
        session_backend: &mut dyn AppSession,
        theme_colors: &dyn Colors,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        let Some(SectionMemento::PeerInfo { peer_id, tab }) = session.third_section().cloned()
        else {
            return;
        };
        show_info_page(&mut self.third_info, peer_id, tab, session_backend);
        let mut events = Vec::new();
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            events = show_info_with_sound_toggle(
                &mut self.third_info,
                peer_id,
                ui,
                session_backend,
                true,
                theme_colors,
            );
        });
        for ev in events {
            match ev {
                InfoWrapEvent::CloseOrBack => session.close_third_section(),
                InfoWrapEvent::OpenHistory(pid) => {
                    session.show_peer_history(pid, SectionShow::forward(), MsgId::SHOW_AT_UNREAD);
                }
                other => actions.push(MainWidgetAction::InfoEvent(other)),
            }
        }
    }

    fn handle_first_splitter(
        &mut self,
        ui: &mut Ui,
        body_rect: Rect,
        splitter_x: f32,
        session: &mut SessionController,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        let half = HISTORY_RESIZE_WIDTH as f32 * 0.5;
        let hit_rect = Rect::from_min_max(
            Pos2::new(splitter_x - half, body_rect.top()),
            Pos2::new(splitter_x + half, body_rect.bottom()),
        );
        let resp = ui.interact(hit_rect, Id::unique("tg_first_col_splitter"), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if resp.dragged() {
            self.dragging_first_splitter = true;
            if let Some(pointer) = resp.interact_pointer_pos() {
                let new_w = (pointer.x - body_rect.left()).round() as i32;
                let body_w = body_rect.width().round() as i32;
                let ratio = dialogs_drag_to_ratio(new_w, body_w);
                let nochat = !session.is_main_section_shown();
                session
                    .columns_mut()
                    .update_dialogs_width_ratio(ratio, nochat);
            }
        } else if self.dragging_first_splitter {
            self.dragging_first_splitter = false;
            actions.push(MainWidgetAction::PersistSettings);
        }
    }

    fn handle_third_splitter(
        &mut self,
        ui: &mut Ui,
        body_rect: Rect,
        splitter_x: f32,
        session: &mut SessionController,
        actions: &mut Vec<MainWidgetAction>,
    ) {
        let half = HISTORY_RESIZE_WIDTH as f32 * 0.5;
        let hit_rect = Rect::from_min_max(
            Pos2::new(splitter_x - half, body_rect.top()),
            Pos2::new(splitter_x + half, body_rect.bottom()),
        );
        let resp = ui.interact(hit_rect, Id::unique("tg_third_col_splitter"), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if resp.dragged() {
            self.dragging_third_splitter = true;
            if let Some(pointer) = resp.interact_pointer_pos() {
                let new_w = (body_rect.right() - pointer.x).round() as i32;
                session.columns_mut().set_third_column_width(new_w);
            }
        } else if self.dragging_third_splitter {
            self.dragging_third_splitter = false;
            session.columns_mut().finish_third_column_resize();
            actions.push(MainWidgetAction::PersistSettings);
        }
    }
}

/// Header controls of the Settings layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsLayerEvent {
    Close,
    Back,
    Search,
    ToggleMenu,
    EditProfile,
    CreateTheme,
    Logout,
}

/// Whether `palette` is a dark (Night) palette, judged by `windowBg` luminance.
fn is_dark_palette(palette: &Palette) -> bool {
    let bg = palette.window_bg;
    u32::from(bg.r()) + u32::from(bg.g()) + u32::from(bg.b()) < 3 * 128
}

/// Builds the action that opens the Stars Affiliate join list for the bot shown in
/// [`BotEarnView`] (`showSection(BotStarRef::Join::Make(peer()))` in `info_bot_earn_list.cpp`).
///
/// The bot is identified by its username, falling back to its title.
#[must_use]
pub fn bot_earn_affiliate_action(
    bot: Option<&tg_app_core::stand_in::types::PeerSummary>,
) -> MainWidgetAction {
    let slug = bot
        .and_then(|p| p.username.clone().or_else(|| Some(p.title.clone())))
        .filter(|s| !s.trim().is_empty());
    MainWidgetAction::OpenPayments {
        screen: tg_app_info::payments::PaymentsScreen::Affiliate,
        slug,
    }
}

/// The own account.
pub(crate) fn own_peer(session_backend: &dyn AppSession) -> Option<PeerId> {
    session_backend.current_user().map(|user| user.id)
}

/// Turns `info` to the page the window asks for: for the own account "My Profile", itself as a
/// person, or Saved Messages (`Info::Memento::Default`).
pub(crate) fn show_info_page(
    info: &mut InfoWrapWidget,
    peer_id: PeerId,
    tab: InfoTab,
    session_backend: &dyn AppSession,
) {
    let is_own = || own_peer(session_backend) == Some(peer_id);
    match tab {
        InfoTab::Downloads => info.show_downloads_root(peer_id),
        InfoTab::MyProfile => info.show_my_profile_root(peer_id),
        InfoTab::Media => info.show_media_root(
            peer_id,
            tg_app_core::info::backend::SharedMediaTab::PhotosVideos,
        ),
        InfoTab::Files => {
            info.show_media_root(peer_id, tg_app_core::info::backend::SharedMediaTab::Files)
        }
        InfoTab::Overview | InfoTab::Links if is_own() => {
            info.show_saved_messages_root(peer_id);
        }
        _ => info.set_peer(peer_id),
    }
}

/// Shows a profile column and applies its Mute menu's "Disable sound / Enable sound"
/// (`FillMuteMenu` toggles `NotifySound::none` at once, TGB-2873): the menu is told whether
/// the chat is silent before the frame, and a toggle picked in it is saved after.
pub(crate) fn show_info_with_sound_toggle(
    info: &mut InfoWrapWidget,
    peer_id: PeerId,
    ui: &mut Ui,
    session_backend: &mut dyn AppSession,
    third_column: bool,
    theme_colors: &dyn Colors,
) -> Vec<InfoWrapEvent> {
    use tg_app_info::dialogs::backend::DialogsBackend;
    if peer_id != PeerId::ZERO {
        let silent = DialogsBackend::dialog_notify_sound(session_backend, peer_id).none;
        info.set_notify_sound_silent(peer_id, silent);
        let caps = tg_app_history::history::backend::HistoryBackend::peer_menu_caps(
            session_backend,
            peer_id,
        );
        if let Some(caps) = caps {
            let role = tg_app_info::info::ChatRole {
                am_in: caps.am_in,
                am_creator: caps.am_creator,
            };
            info.set_chat_role(peer_id, role);
        }
    }
    let mut events = info.show(ui, session_backend, third_column, theme_colors);
    if let Some((peer, enable)) = info.take_sound_toggle_request()
        && let Err(err) = DialogsBackend::set_dialog_sound_enabled(session_backend, peer, enable)
    {
        events.push(InfoWrapEvent::Toast(tg_app_core::user_error::toast_error(
            "main widget",
            &err,
        )));
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_session::MockSession;
    use tg_app_history::history::compose::SendShortcut;
    use tg_app_media::media::inline::InlinePlaybackKind;
    use tg_app_settings::settings::SettingsSection;
    use tg_audio::{
        AudioType, DocumentId, FullMsgId, MediaKind, MsgId as AudioMsgIdNum, PeerId as AudioPeerId,
    };
    use tg_core::settings::InputSubmitSettings;

    #[test]
    fn main_widget_propagates_live_core_settings_to_history() {
        let mock = MockSession::new(true);
        let mut mw = MainWidget::new();
        mw.open_settings_section(
            SettingsSection::Advanced,
            Box::new(mock.handle()),
            EmbeddedType::DayBlue,
            None,
        );

        // Mutate live settings in SettingsController (power saving + autoplay + submit + volume).
        {
            let ctrl = mw.settings_mut().expect("settings initialized");
            ctrl.advanced.power_saving.stickers_chat = true;
            ctrl.advanced.power_saving.chat_spoiler = true;
            let mut dl = ctrl.backend.auto_download();
            dl.autoplay_gifs = false;
            dl.autoplay_round_videos = false;
            ctrl.backend.set_auto_download(dl);
            ctrl.core_settings.send_submit_way = InputSubmitSettings::CtrlEnter;
            ctrl.core_settings.song_volume = 0.42;
            ctrl.core_settings.loop_animated_stickers = false;
        }

        mw.sync_live_core_settings();

        let policy = &mw.history_mut().media_runtime().policy;
        assert!(!policy.allows_inline(InlinePlaybackKind::Gif));
        assert!(!policy.allows_inline(InlinePlaybackKind::RoundVideo));
        assert!(!policy.allows_inline(InlinePlaybackKind::VideoSticker));
        assert!(!policy.allows_lottie_loop());
        assert!(!policy.allows_spoiler_particles());
        assert_eq!(mw.history_mut().send_shortcut(), SendShortcut::CtrlEnter);
        assert!((mw.audio_player_bar().volume() - 0.42).abs() < 1e-6);

        // Re-enabling settings propagates immediately on next sync.
        {
            let ctrl = mw.settings_mut().expect("settings initialized");
            ctrl.advanced.power_saving.stickers_chat = false;
            ctrl.advanced.power_saving.chat_spoiler = false;
            let mut dl = ctrl.backend.auto_download();
            dl.autoplay_gifs = true;
            dl.autoplay_round_videos = true;
            ctrl.backend.set_auto_download(dl);
            ctrl.core_settings.loop_animated_stickers = true;
            ctrl.core_settings.send_submit_way = InputSubmitSettings::Enter;
        }
        mw.sync_live_core_settings();

        let policy2 = &mw.history_mut().media_runtime().policy;
        assert!(policy2.allows_inline(InlinePlaybackKind::Gif));
        assert!(policy2.allows_inline(InlinePlaybackKind::RoundVideo));
        assert!(policy2.allows_inline(InlinePlaybackKind::VideoSticker));
        assert!(policy2.allows_lottie_loop());
        assert!(policy2.allows_spoiler_particles());
        assert_eq!(mw.history_mut().send_shortcut(), SendShortcut::Enter);
    }

    #[test]
    fn main_widget_uses_one_shared_audio_player_bar_and_stays_headless_in_tests() {
        let mock = MockSession::new(true);
        let mut mw = MainWidget::new();

        // Tests default to headless (software mixer only, no cpal stream).
        assert!(!mw.hardware_audio_enabled());
        assert!(!mw.history_mut().media_runtime().hardware_audio_enabled());
        assert!(!mw.audio_player_bar().is_visible());

        // 1. Playing a voice message from History drives the shared AudioPlayerBar.
        let peer = PeerId::from_chat(2001);
        mw.history_mut().media_runtime_mut().toggle_or_seek_voice(
            peer,
            MsgId(108),
            "Taylor Brooks",
            6,
            None,
        );
        assert!(mw.audio_player_bar().is_visible());
        assert_eq!(mw.audio_player_bar().active_type(), AudioType::Voice);

        // 2. Playing a track from the shared MediaBackend (MockSession) drives the EXACT SAME bar.
        let mock_audio_id = AudioMsgId::new(
            DocumentId(9100),
            FullMsgId::new(AudioPeerId(2001), AudioMsgIdNum(9100)),
            MediaKind::AudioFile,
            5_000,
            0,
        );
        // Register a track into MockSession's audio source via history play_external_audio_track fallback
        // or play one of MockSession's built-in audio tracks.
        let builtin_track = mock
            .siblings_in_chat(2001, tg_app_media::media::backend::MediaItemId(1))
            .into_iter()
            .find_map(|item| {
                let id = AudioMsgId::new(
                    DocumentId(item.id.0),
                    FullMsgId::new(
                        AudioPeerId(item.peer_id),
                        AudioMsgIdNum(i64::from(item.msg_id)),
                    ),
                    MediaKind::AudioFile,
                    item.duration_ms.max(1000),
                    0,
                );
                mock.audio_track_metadata(id).map(|_| id)
            })
            .unwrap_or(mock_audio_id);
        let _ = mw.play_audio_track(&mock, builtin_track, false);
        assert!(mw.audio_player_bar().is_visible());
        // Still headless because cfg!(test) keeps hardware_audio_enabled == false.
        assert!(!mw.history_mut().media_runtime().hardware_audio_enabled());
    }
}
