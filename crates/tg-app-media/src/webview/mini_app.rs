//! Bot Mini App panel window hosting `tg_webview::WebView` and `tg_webview::MiniAppController`.
//!
//! Port origin: `Telegram/SourceFiles/ui/chat/attach/attach_bot_webview.cpp` and
//! `Telegram/SourceFiles/inline_bots/bot_attach_web_view.cpp`.

use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use egui::{
    Align, Align2, CornerRadius, CursorIcon, FontId, Id, Key, Layout, Modifiers, Panel, Pos2, Rect,
    RichText, Sense, Stroke, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
};
use tg_lang::tr;
use tg_theme::Palette as TgPalette;
use tg_ui::effects::InfiniteRadialAnimation;
use tg_ui::fonts::{ensure_tdesktop_fonts, font_id_from_style};
use tg_ui::icons::paint_style_icon;
use tg_ui::layers::{BoxButton, BoxButtonKind, BoxModal, LayerStack};
use tg_ui::stand_in::{
    BoxStyle, Colors, InfiniteRadialAnimationStyle, PopupMenuStyle, ToggleStyle,
};
use tg_ui::tg_style::{Icon as StyleIcon, st};
use tg_ui::widgets::buttons::IconKind;
use tg_ui::widgets::menu::{MenuItem, PopupMenuState};
use tg_webview::{
    AccessRequestStatus, DEFAULT_CUSTOM_SCHEME, FileDownloadStatus, HostEvent, MiniAppAction,
    MiniAppButtonState, MiniAppController, MiniAppPanelConfig, OpenLinkParams, PhoneRequestStatus,
    PopupArgs, PopupButton, PopupButtonType, PopupFloodGuard, SafeAreaInsets,
    SecondaryButtonPosition, ThemeChangedPayload, ViewportParams, WebMessage, WebView,
    WebViewBounds, WebViewCallbacks, WebViewConfig, availability, format_raw_post_event_script,
    is_allowed_navigation_scheme, needs_a_click, resolve_ripple_color, resolve_user_data_dir,
};

use crate::webview::backend::{
    AppWebViewEvent, BotInfo, ClipboardAccess, ExternalOpener, PreparedInlineMessageInfo,
    WebDownloadStep, WebViewBackend, WebViewBackendError, WebViewLaunchInfo, ask_web,
};
use crate::webview::bot_dialogs::{
    BotDownloadsManager, BotLocalStorage, DownloadFilePrompt, PreparedMessagePrompt,
    RequestChatPrompt, render_chat_choice, render_download_file_confirm_body,
    render_prepared_message_confirm_body,
};
use crate::webview::platform_win::{
    TakenWindow, client_size_for_hwnd, find_thread_window_by_title, win32_raw_handle,
};
use crate::webview::runtime_error::{
    ACTION_CLOSE_ERROR, ACTION_DOWNLOAD_WEBVIEW2, RuntimeErrorKind, push_runtime_error_box,
    render_runtime_error_body, render_unavailable_backdrop,
};
use crate::webview::strings;
use crate::webview::theme::{
    TgThemeColors, build_webview_theme_params, color_to_egui, compute_contrast_colors,
    egui_visuals_from_tg_palette,
};
use tg_app_core::core_types::platform_call::{
    PLATFORM_CALL_REPAINT_INTERVAL, PlatformCall, PlatformCallState,
};
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;
use tg_app_core::view_work::{Asks, HasWork, ViewWork};

/// Official Telegram Mini Apps Terms of Service URL.
pub const MINI_APPS_TERMS_URL: &str = "https://telegram.org/tos/mini-apps";

/// Height of the Bot Mini App panel header bar in logical pixels (`st::separatePanelTitleHeight`).
pub const MINI_APP_HEADER_HEIGHT: f32 = st::separate_panel_title_height.0 as f32;

/// Compact header height when in fullscreen mode.
pub const MINI_APP_FULLSCREEN_HEADER_HEIGHT: f32 = 40.0;

/// Default Bot Mini App panel width (`st::botWebViewPanelSize`).
pub const MINI_APP_DEFAULT_WIDTH: f32 = st::bot_web_view_panel_size.width.0 as f32;

/// Default Bot Mini App panel height (`st::botWebViewPanelSize`).
pub const MINI_APP_DEFAULT_HEIGHT: f32 = st::bot_web_view_panel_size.height.0 as f32;

/// Minimum panel width.
pub const MINI_APP_MIN_WIDTH: f32 = 340.0;

/// Minimum panel height.
pub const MINI_APP_MIN_HEIGHT: f32 = 420.0;

const MINI_APP_VIEWPORT_ID_STR: &str = "rustgram_bot_mini_app_panel";
/// Host events kept for [`MiniAppWindow::drain_emitted_host_events`] when nobody drains them.
const MAX_RECORDED_HOST_EVENTS: usize = 64;
const BUTTON_ROW_HEIGHT: f32 = 44.0;
const BUTTON_BAR_PAD_V: f32 = 10.0;
const BUTTON_BAR_PAD_H: f32 = 12.0;
const BUTTON_GAP: f32 = 8.0;
const TOAST_DURATION: Duration = Duration::from_secs(3);

const BOX_MINI_APP_POPUP: &str = "mini_app_popup";
const BOX_CONFIRM_CLOSE: &str = "mini_app_confirm_close";
const BOX_CONFIRM_EXT_LINK: &str = "mini_app_confirm_external_link";
const BOX_CONFIRM_REMOVE: &str = "mini_app_confirm_remove";
const BOX_CONFIRM_WRITE_ACCESS: &str = "mini_app_confirm_write_access";
const BOX_CONFIRM_PHONE: &str = "mini_app_confirm_phone";
const BOX_CONFIRM_LOCATION: &str = "mini_app_confirm_location";
const BOX_SCAN_QR_UNSUPPORTED: &str = "mini_app_scan_qr_unsupported";
const BOX_CONFIRM_DOWNLOAD_FILE: &str = "mini_app_confirm_download_file";
const BOX_CHOOSE_CHAT: &str = "mini_app_choose_chat";
const BOX_EMOJI_STATUS: &str = "mini_app_emoji_status";
const BOX_CONFIRM_PREPARED_MESSAGE: &str = "mini_app_confirm_prepared_message";

/// A download whose window is closed: the name of its file and its steps.
pub(super) type LeftDownload = (String, mpsc::Receiver<WebDownloadStep>);

/// Events delivered asynchronously from WebView2 COM callbacks to [`MiniAppWindow`].
#[derive(Debug, Clone)]
pub enum MiniAppBridgeEvent {
    /// Incoming Mini App JSON message (`window.Telegram.WebView.postEvent`).
    Message(WebMessage),
    /// User mouse or keyboard interaction inside the WebView2 surface, and when it was: the window
    /// may read it much later.
    UserInteraction(Instant),
    /// Navigation started.
    NavigationStart,
    /// Navigation completed (`success`).
    NavigationDone(bool),
    /// DOM fullscreen element toggled.
    DomFullscreenChanged(bool),
    /// Local Telegram link intercepted during top-level navigation.
    LocalUri(String),
    /// A link of the page for a new window (`target=_blank`, `window.open`) the person clicked.
    NewWindow(String),
    /// The page goes to an address of another program (`setExternalSchemeHandler`).
    ExternalApp(String),
    /// WebView2 renderer process crashed.
    ProcessFailed,
}

/// Active modal dialog displayed inside [`MiniAppWindow`]'s `tg-ui` [`LayerStack`].
#[derive(Debug, Clone)]
pub enum ActiveMiniAppModal {
    /// `web_app_open_popup` custom alert/confirm dialog.
    WebAppPopup(PopupArgs),
    /// Closing confirmation when `close_needs_confirmation` is enabled.
    ConfirmClose,
    /// External link confirmation when outside the 3-second user interaction window.
    ConfirmExternalLink(OpenLinkParams),
    /// The same for a link of Telegram that leads to a wallet
    /// (`LocalUriRequiresUserAction`), and whether the Mini App stays open.
    ConfirmLocalLink(String, bool),
    /// The same for an address of another program: always asked (`IsExternalAppUrlAllowed`).
    ConfirmExternalApp(String),
    /// Confirmation before removing the bot from the attachment/side menu.
    ConfirmRemoveFromMenu,
    /// Confirmation for `web_app_request_write_access`.
    ConfirmWriteAccess,
    /// Confirmation for `web_app_request_phone`.
    ConfirmPhone,
    /// Per-bot consent before `web_app_request_location` reads the device location
    /// (`Panel::requestPermission(Geolocation)`, `lng_bot_allow_location`).
    ConfirmLocation,
    /// Confirmation for `web_app_request_file_download` (`inline_bot_downloads.cpp`).
    ConfirmDownloadFile(DownloadFilePrompt),
    /// Confirmation for `web_app_send_prepared_message` (`inline_bot_confirm_prepared.cpp`).
    ConfirmPreparedMessage(PreparedMessagePrompt),
    /// The choice of a chat for `web_app_request_chat` (`ShowChoosePeerBox`).
    ChooseChat(RequestChatPrompt),
    /// `web_app_set_emoji_status` (`ConfirmEmojiStatusBox`): the status and its seconds.
    ConfirmEmojiStatus(u64, i32),
    /// `web_app_request_emoji_status_access` (`ConfirmEmojiStatusAccessBox`).
    ConfirmEmojiStatusAccess,
    /// Informational notice for `web_app_open_scan_qr_popup`.
    ScanQrUnsupported(PopupArgs),
    /// Missing WebView2 runtime or crash error box.
    RuntimeError(RuntimeErrorKind),
}

/// Top-level Bot Mini App panel window controller and renderer.
pub struct MiniAppWindow {
    bot: BotInfo,
    launch: WebViewLaunchInfo,
    controller: MiniAppController,
    flood_guard: PopupFloodGuard,
    device_storage: HashMap<String, String>,
    bot_storage: BotLocalStorage,
    bot_storage_dir: Option<PathBuf>,
    /// The folder of Settings for downloaded files.
    save_dir: Option<PathBuf>,
    bot_downloads: BotDownloadsManager,
    /// Downloads that run, by their number in `bot_downloads`.
    running_downloads: Vec<(u32, mpsc::Receiver<WebDownloadStep>)>,
    emitted_host_events: Vec<HostEvent>,
    webview: Option<WebView>,
    attached_hwnd: Option<isize>,
    taken_window: Option<TakenWindow>,
    /// Tells the windows of several accounts apart.
    window_number: u64,
    last_bounds: Option<WebViewBounds>,
    last_viewport_height: Option<i32>,
    webview_hidden_for_overlay: bool,
    webview_init_attempted: bool,
    tx_events: mpsc::Sender<MiniAppBridgeEvent>,
    rx_events: mpsc::Receiver<MiniAppBridgeEvent>,
    popup_menu: PopupMenuState,
    layer_stack: LayerStack,
    active_modal: Option<ActiveMiniAppModal>,
    pending_modals: Vec<ActiveMiniAppModal>,
    runtime_error: Option<RuntimeErrorKind>,
    loading: bool,
    fullscreen_synced: bool,
    toast: Option<(String, Instant)>,
    user_data_root: PathBuf,
    /// Unique folder name used as a throwaway WebView2 profile when no account folder is known.
    ephemeral_profile: String,
    open: bool,
    viewport_frames: u32,
    geo_provider: Arc<dyn tg_platform::geolocation::GeoLocationProvider>,
    /// Per-bot location consent for this panel: `None` = not asked yet.
    location_access: Option<bool>,
    /// Device location fix for `web_app_request_location`, in flight on a worker thread.
    location_pending: Option<PlatformCall<Option<tg_platform::geolocation::GeoLocation>>>,
    /// `web_app_open_location_settings` has no handler in tdesktop. A page may open the OS
    /// location settings once per window, and only after a location request it made was
    /// denied (by the user or because the OS blocks location); any other request is dropped.
    location_settings: LocationSettingsGate,
    posted_raw_events: Vec<(String, serde_json::Value)>,
    /// The server has not said yet which page to open.
    waits_for_page: bool,
    work: ViewWork<Self>,
    /// Counts the questions a page may ask side by side.
    asked: u64,
    /// The button of the open box the server is asked about.
    box_asks: Option<String>,
    /// Counts the boxes that were answered or closed: an answer closes its own box only.
    box_number: u64,
    /// The box was answered: it leaves the screen in the next frame.
    box_is_done: bool,
    /// Why the last try in the open box failed; the page hears it when the box is closed.
    box_error: Option<String>,
    /// What the host has to hear of answers that came between two frames.
    late_events: Vec<AppWebViewEvent>,
    /// Questions of the page that wait for the earlier ones.
    waiting_questions: VecDeque<PageQuestion>,
    /// The page has sent its data: once, as a reply button does.
    data_sent: bool,
    /// Invoices the page has opened.
    invoices: Vec<String>,
    /// The page the last message came from, and the one that may know the location.
    message_url: String,
    location_url: String,
}

/// What the page asked the server.
type PageQuestion = Box<dyn FnOnce(&mut MiniAppWindow, &mut dyn WebViewBackend) + Send>;

/// So many questions of a page are on their way: each holds a thread of the session.
const MAX_PAGE_QUESTIONS: usize = 8;
/// So many wait behind them.
const MAX_WAITING_QUESTIONS: usize = 1_000;

/// Scheme, host and port of `url`.
fn site_of(url: &str) -> &str {
    let host = url.find("://").map_or(0, |at| at + 3);
    let end = url[host..].find(['/', '?', '#']);
    &url[..end.map_or(url.len(), |at| host + at)]
}

impl HasWork for MiniAppWindow {
    fn work(&mut self) -> &mut ViewWork<Self> {
        &mut self.work
    }

    fn settle(&mut self) -> Vec<String> {
        for end in self.work.take_ends() {
            if let Some(note) = end(self) {
                self.show_toast(note);
            }
        }
        Vec::new()
    }
}

/// Whether the page may open the OS location settings (see `MiniAppWindow::location_settings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LocationSettingsGate {
    /// No denied location request yet: the event is dropped.
    #[default]
    Closed,
    /// A location request was denied: the next event opens the settings once.
    AllowedOnce,
    /// The settings were opened once for this window: later events are dropped.
    Used,
}

impl LocationSettingsGate {
    fn on_location_denied(&mut self) {
        if *self == Self::Closed {
            *self = Self::AllowedOnce;
        }
    }

    fn take(&mut self) -> bool {
        if *self == Self::AllowedOnce {
            *self = Self::Used;
            true
        } else {
            false
        }
    }
}

impl MiniAppWindow {
    /// Creates a new Bot Mini App panel window from a [`WebViewLaunchInfo`].
    #[must_use]
    pub fn new(launch: WebViewLaunchInfo) -> Self {
        let controller = MiniAppController::new(MiniAppPanelConfig {
            initial_url: launch.url.clone(),
            same_origin: launch.same_origin,
            allow_clipboard_read: launch.bot.allow_clipboard_read,
            fullscreen: launch.fullscreen,
        });
        let (tx_events, rx_events) = mpsc::channel();
        let fullscreen_synced = launch.fullscreen;
        let bot = launch.bot.clone();
        let user_data_root = default_webview_data_root();

        Self {
            bot,
            launch,
            controller,
            flood_guard: PopupFloodGuard::new(),
            device_storage: HashMap::new(),
            bot_storage: BotLocalStorage::new(),
            bot_storage_dir: None,
            save_dir: None,
            bot_downloads: BotDownloadsManager::new(),
            running_downloads: Vec::new(),
            emitted_host_events: Vec::new(),
            webview: None,
            attached_hwnd: None,
            taken_window: None,
            window_number: 0,
            last_bounds: None,
            last_viewport_height: None,
            webview_hidden_for_overlay: false,
            webview_init_attempted: false,
            tx_events,
            rx_events,
            popup_menu: PopupMenuState::new(),
            layer_stack: LayerStack::new(),
            active_modal: None,
            pending_modals: Vec::new(),
            runtime_error: None,
            loading: true,
            fullscreen_synced,
            toast: None,
            user_data_root,
            ephemeral_profile: next_ephemeral_profile_name(),
            open: true,
            viewport_frames: 0,
            geo_provider: tg_app_core::core_types::geo::default_geolocation_provider(),
            location_access: None,
            location_pending: None,
            location_settings: LocationSettingsGate::Closed,
            posted_raw_events: Vec::new(),
            waits_for_page: false,
            work: ViewWork::default(),
            asked: 0,
            box_asks: None,
            box_number: 0,
            box_is_done: false,
            box_error: None,
            late_events: Vec::new(),
            waiting_questions: VecDeque::new(),
            data_sent: false,
            invoices: Vec::new(),
            message_url: String::new(),
            location_url: String::new(),
        }
    }

    /// The window of a bot whose page is still asked for.
    #[must_use]
    pub fn opening(bot: BotInfo) -> Self {
        let mut window = Self::new(WebViewLaunchInfo {
            bot,
            url: String::new(),
            query_id: 0,
            fullscreen: false,
            same_origin: true,
            local_routes: None,
            origin: Default::default(),
        });
        window.waits_for_page = true;
        window.webview_init_attempted = true;
        window
    }

    /// The window belongs to this host: every account has one of its own.
    pub(super) const fn set_window_number(&mut self, number: u64) {
        self.window_number = number;
    }

    /// Whether the server has not said yet which page to open.
    #[must_use]
    pub const fn waits_for_page(&self) -> bool {
        self.waits_for_page
    }

    /// Asks the server beside everything else. A second question `key` waits for its first.
    fn ask<T: Send + 'static>(
        &mut self,
        backend: &mut dyn WebViewBackend,
        key: &str,
        work: impl FnOnce(&mut dyn WebViewBackend) -> T + Send + 'static,
        end: impl FnOnce(&mut Self, T) -> Option<String> + Send + 'static,
    ) {
        ask_web(self, backend, Asks::Beside, key, work, end);
    }

    /// [`Self::ask`] for questions a page can ask without end: only some are on their way.
    fn ask_in_turn(&mut self, backend: &mut dyn WebViewBackend, question: PageQuestion) -> bool {
        if self.waiting_questions.len() >= MAX_WAITING_QUESTIONS {
            return false;
        }
        self.waiting_questions.push_back(question);
        self.ask_waiting(backend);
        true
    }

    fn ask_waiting(&mut self, backend: &mut dyn WebViewBackend) {
        while self.work.waiting() < MAX_PAGE_QUESTIONS
            && let Some(question) = self.waiting_questions.pop_front()
        {
            question(self, backend);
        }
    }

    /// Whether the open box or a waiting one is of this kind.
    fn has_box(&self, kind: impl Fn(&ActiveMiniAppModal) -> bool) -> bool {
        let boxes = self.active_modal.iter().chain(&self.pending_modals);
        boxes.into_iter().any(kind)
    }

    /// Whether a question about a permission is open (`Panel::_inBlockingRequest`): the page gets
    /// no for any other one, or it could bury the window in boxes.
    fn asks_for_permission(&self) -> bool {
        self.work.is_running("may write")
            || self.has_box(|modal| {
                matches!(
                    modal,
                    ActiveMiniAppModal::ConfirmPhone
                        | ActiveMiniAppModal::ConfirmWriteAccess
                        | ActiveMiniAppModal::ConfirmEmojiStatusAccess
                )
            })
    }

    /// "Close anyway?" comes before every box of the page, once.
    fn ask_to_close(&mut self) {
        if !self.has_box(|modal| matches!(modal, ActiveMiniAppModal::ConfirmClose)) {
            self.pending_modals
                .insert(0, ActiveMiniAppModal::ConfirmClose);
        }
    }

    /// The query of the server this window keeps alive; 0 for none.
    #[must_use]
    pub const fn query_id(&self) -> u64 {
        self.launch.query_id
    }

    /// The person clicked in the page at this time.
    #[doc(hidden)]
    pub fn clicked_at(&mut self, at: Instant) {
        let _ = self.tx_events.send(MiniAppBridgeEvent::UserInteraction(at));
        while let Ok(MiniAppBridgeEvent::UserInteraction(at)) = self.rx_events.try_recv() {
            self.controller.record_user_interaction(at);
        }
    }

    /// Tells the page how an invoice it opened has ended.
    pub fn invoice_closed(&mut self, slug: &str, status: &str) {
        let opened = self.invoices.len();
        self.invoices.retain(|open| open != slug);
        if self.invoices.len() < opened {
            self.post_host_event(&HostEvent::InvoiceClosed {
                slug: slug.to_owned(),
                status: status.to_owned(),
            });
        }
    }

    /// A key no other question has.
    fn next_key(&mut self) -> String {
        self.asked += 1;
        format!("question {}", self.asked)
    }

    /// Asks what `button` of the open box stands for: the box stays until `end` says how it went.
    /// `Ok` closes it, an error closes it too unless `keeps` is set. When the person closed it
    /// before, the answer still counts.
    fn ask_from_box<T: Send + 'static>(
        &mut self,
        backend: &mut dyn WebViewBackend,
        modal: ActiveMiniAppModal,
        button: &str,
        keeps: bool,
        work: impl FnOnce(&mut dyn WebViewBackend) -> T + Send + 'static,
        end: impl FnOnce(&mut Self, T, bool) -> Result<Option<String>, String> + Send + 'static,
    ) {
        self.active_modal = Some(modal);
        self.box_asks = Some(button.to_owned());
        self.box_error = None;
        let number = self.box_number;
        let key = self.next_key();
        self.ask(backend, &key, work, move |window, answer| {
            let is_open = window.box_number == number;
            let ended = end(window, answer, is_open && keeps);
            let failed = ended.is_err();
            if is_open && failed && keeps {
                window.box_asks = None;
            } else if is_open {
                window.close_box();
            }
            ended.unwrap_or_else(Some)
        });
    }

    /// The open box is done with.
    fn close_box(&mut self) {
        self.active_modal = None;
        self.box_asks = None;
        self.box_error = None;
        self.box_number += 1;
        self.box_is_done = true;
    }

    /// Gives the window the answers that are there, also when it is closed. Returns what the host
    /// has to do.
    pub fn take_answers(&mut self) -> Vec<AppWebViewEvent> {
        self.settle();
        std::mem::take(&mut self.late_events)
    }

    /// Whether the server has not answered everything this window asked.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        !self.work.is_idle()
    }

    /// Overrides the OS geolocation provider used for `web_app_check_location` /
    /// `web_app_request_location` (inject `FakeGeoLocationProvider` in tests).
    pub fn set_geo_provider(
        &mut self,
        provider: Arc<dyn tg_platform::geolocation::GeoLocationProvider>,
    ) {
        self.geo_provider = provider;
    }

    /// Returns raw host-to-page JSON events emitted directly by this panel (observable in tests).
    #[must_use]
    pub fn posted_raw_events(&self) -> &[(String, serde_json::Value)] {
        &self.posted_raw_events
    }

    /// Creates a Mini App panel displaying an explicit runtime error (e.g. missing WebView2).
    #[must_use]
    pub fn with_runtime_error(launch: WebViewLaunchInfo, error: RuntimeErrorKind) -> Self {
        let mut win = Self::new(launch);
        win.runtime_error = Some(error.clone()); // local error: a kind, the page puts it into words
        win.pending_modals
            .push(ActiveMiniAppModal::RuntimeError(error));
        win.webview_init_attempted = true;
        win.loading = false;
        win
    }

    /// Attaches a per-account `tdata` storage directory for persisting [`BotLocalStorage`]
    /// and immediately loads any saved keys for this bot.
    #[must_use]
    pub fn with_bot_storage_dir(mut self, dir: PathBuf) -> Self {
        self.set_bot_storage_dir(Some(dir));
        self
    }

    /// Updates the per-account `tdata` storage directory and reloads this bot's saved keys.
    pub fn set_bot_storage_dir(&mut self, dir: Option<PathBuf>) {
        self.bot_storage_dir = dir;
        if let Some(ref storage_dir) = self.bot_storage_dir {
            if let Err(err) = self.bot_storage.load_bot_from_dir(self.bot.id, storage_dir) {
                tracing::warn!(bot_id = self.bot.id, %err, "Failed to load persisted BotLocalStorage");
            } else {
                self.device_storage.clear();
                for key in self.bot_storage.keys(self.bot.id) {
                    if let Some(val) = self.bot_storage.read(self.bot.id, &key) {
                        self.device_storage.insert(key, val.to_owned());
                    }
                }
            }
        }
    }

    /// Returns the configured per-account `tdata` storage directory for [`BotLocalStorage`], if any.
    #[must_use]
    pub fn bot_storage_dir(&self) -> Option<&std::path::Path> {
        self.bot_storage_dir.as_deref()
    }

    /// Overrides the fallback WebView2 user-data root folder when no per-account
    /// `bot_storage_dir` is attached.
    pub fn set_user_data_root(&mut self, root: PathBuf) {
        self.user_data_root = root;
    }

    /// Resolves the per-account WebView2 user-data profile directory for this bot.
    ///
    /// Security invariants: WebView2 profiles live inside the active account's folder under the
    /// working directory (`<bot_storage_dir>/webview/bot_<id>`), never in `%TEMP%` (B5). When no
    /// account folder is known the window gets a throwaway profile of its own
    /// (`<working_dir>/tdata/webview_profiles/ephemeral/webview/<unique>`), deleted on close, so
    /// cookies and storage are never shared between accounts (SEC2 L9).
    #[must_use]
    pub fn webview_user_data_dir(&self) -> PathBuf {
        match self.bot_storage_dir.as_deref() {
            Some(base) => resolve_user_data_dir(base, &format!("bot_{}", self.bot.id)),
            None => resolve_user_data_dir(
                &self.user_data_root.join("ephemeral"),
                &self.ephemeral_profile,
            ),
        }
    }

    /// Returns `true` when this window uses a throwaway profile (no account folder known).
    #[must_use]
    pub const fn uses_ephemeral_profile(&self) -> bool {
        self.bot_storage_dir.is_none()
    }

    /// Files of the page are saved where all downloads are: the folder of the account is hidden and
    /// goes with a log out.
    pub fn set_save_dir(&mut self, dir: Option<PathBuf>) {
        self.save_dir = dir;
    }

    /// The folder for the files of `web_app_request_file_download`: the one of Settings, or one of
    /// the account while there is none.
    #[must_use]
    pub fn downloads_dir(&self) -> PathBuf {
        if let Some(dir) = &self.save_dir {
            return dir.clone();
        }
        self.bot_storage_dir
            .as_deref()
            .unwrap_or(&self.user_data_root)
            .join("downloads")
    }

    /// Returns the active bot downloads manager (for inspection in tests and UI).
    #[must_use]
    pub const fn bot_downloads(&self) -> &BotDownloadsManager {
        &self.bot_downloads
    }

    /// Returns the current in-memory [`BotLocalStorage`] cache for this Mini App panel.
    #[must_use]
    pub const fn bot_storage(&self) -> &BotLocalStorage {
        &self.bot_storage
    }

    /// Drains host events dispatched to the Mini App page (also recorded when headless/no WebView2).
    pub fn drain_emitted_host_events(&mut self) -> Vec<HostEvent> {
        std::mem::take(&mut self.emitted_host_events)
    }

    /// Promotes the next queued modal into `active_modal` without requiring a rendered egui frame
    /// (useful in headless / unit tests before calling [`Self::resolve_active_modal`]).
    pub fn promote_pending_modal_headless(&mut self) -> Option<&ActiveMiniAppModal> {
        if self.active_modal.is_none() && !self.pending_modals.is_empty() {
            let next = self.pending_modals.remove(0);
            self.active_modal = Some(next);
        }
        self.active_modal.as_ref()
    }

    /// Selects a target recipient chat for an active or queued `ConfirmPreparedMessage` modal.
    pub fn set_prepared_message_recipient(
        &mut self,
        peer_id: tg_app_core::stand_in::types::PeerId,
        display_name: impl Into<String>,
    ) -> bool {
        let name = display_name.into();
        if let Some(ActiveMiniAppModal::ConfirmPreparedMessage(prompt)) = self.active_modal.as_mut()
        {
            prompt.recipient = Some((peer_id, name));
            return true;
        }
        for modal in &mut self.pending_modals {
            if let ActiveMiniAppModal::ConfirmPreparedMessage(prompt) = modal {
                prompt.recipient = Some((peer_id, name));
                return true;
            }
        }
        false
    }

    /// Returns whether this Mini App panel is still open.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Returns metadata for the bot hosting this Mini App.
    #[must_use]
    pub const fn bot(&self) -> &BotInfo {
        &self.bot
    }

    /// Returns the underlying [`MiniAppController`].
    #[must_use]
    pub const fn controller(&self) -> &MiniAppController {
        &self.controller
    }

    /// Mutable reference to the underlying [`MiniAppController`] (for tests & direct dispatch).
    pub fn controller_mut(&mut self) -> &mut MiniAppController {
        &mut self.controller
    }

    /// Returns the currently active modal, if any.
    #[must_use]
    pub const fn active_modal(&self) -> Option<&ActiveMiniAppModal> {
        self.active_modal.as_ref()
    }

    /// Returns the modals queued behind the active one.
    #[must_use]
    pub fn pending_modals(&self) -> &[ActiveMiniAppModal] {
        &self.pending_modals
    }

    /// Promotes the next queued modal to active without rendering (headless tests).
    #[doc(hidden)]
    pub fn promote_next_modal_headless(&mut self) -> bool {
        if self.active_modal.is_none() && !self.pending_modals.is_empty() {
            self.active_modal = Some(self.pending_modals.remove(0));
            return true;
        }
        false
    }

    /// Returns the per-bot location consent given in this panel (`None` = not asked yet).
    #[must_use]
    pub const fn location_access(&self) -> Option<bool> {
        self.location_access
    }

    /// Returns the attached Win32 `HWND`, if any.
    #[must_use]
    pub const fn attached_hwnd(&self) -> Option<isize> {
        self.attached_hwnd
    }

    /// Returns the OS window title for this Mini App panel.
    #[must_use]
    pub fn window_title(&self) -> String {
        format!("{} — {}", self.bot.title, strings::MINI_APP_TITLE_SUFFIX)
    }

    /// Closes the panel immediately and releases the WebView2 controller.
    pub fn close_immediately(&mut self) {
        self.open = false;
        if let Some(wv) = self.webview.take() {
            wv.close();
        }
        if self.uses_ephemeral_profile() {
            let _ = std::fs::remove_dir_all(self.webview_user_data_dir());
        }
    }

    /// Requests closing the panel, honoring `close_needs_confirmation` (`web_app_setup_closing_behavior`).
    pub fn request_close(&mut self) -> bool {
        match self.controller.on_window_close_requested() {
            MiniAppAction::ClosePanel => {
                self.close_immediately();
                true
            }
            MiniAppAction::ConfirmClosePanel => {
                self.ask_to_close();
                false
            }
            _ => false,
        }
    }

    /// Pushes updated `tg-theme` palette parameters to the WebView2 host and the Mini App JS bridge.
    pub fn apply_theme(&mut self, palette: &TgPalette) {
        let action = self.controller.on_palette_changed(palette);
        if let Some(wv) = &self.webview {
            let params = build_webview_theme_params(palette);
            let _ = wv.update_theme(&params);
        }
        if let MiniAppAction::PostEvent(ev) = action {
            self.post_host_event(&ev);
        }
    }

    /// Computes content safe-area insets matching `Panel::sendContentSafeArea` in `attach_bot_webview.cpp`.
    #[must_use]
    pub fn compute_content_safe_area(&self) -> SafeAreaInsets {
        SafeAreaInsets {
            top: if self.controller.state().fullscreen {
                MINI_APP_FULLSCREEN_HEADER_HEIGHT as i32
            } else {
                0
            },
            right: 0,
            bottom: 0,
            left: 0,
        }
    }

    /// Computes the logical pixel height needed for the bottom action buttons bar.
    #[must_use]
    pub fn bottom_bar_height(&self) -> f32 {
        let st = self.controller.state();
        let has_main = st.main_button.is_visible;
        let has_sec = st.secondary_button.is_visible;
        match (has_main, has_sec) {
            (false, false) => 0.0,
            (true, false) | (false, true) => BUTTON_ROW_HEIGHT + BUTTON_BAR_PAD_V * 2.0,
            (true, true) => match st.secondary_position {
                SecondaryButtonPosition::Left | SecondaryButtonPosition::Right => {
                    BUTTON_ROW_HEIGHT + BUTTON_BAR_PAD_V * 2.0
                }
                SecondaryButtonPosition::Top | SecondaryButtonPosition::Bottom => {
                    BUTTON_ROW_HEIGHT * 2.0 + BUTTON_GAP + BUTTON_BAR_PAD_V * 2.0
                }
            },
        }
    }

    /// Processes a raw incoming [`WebMessage`] through [`MiniAppController`] and executes resulting actions.
    ///
    /// Security invariant (B1): every event (including geolocation commands) flows through
    /// [`MiniAppController::handle_web_message`] so close-state, payload-format, and same-origin
    /// checks are enforced uniformly before any host action runs.
    pub fn handle_web_message(
        &mut self,
        msg: &WebMessage,
        palette: &TgPalette,
        backend: &mut dyn WebViewBackend,
        external: &dyn ExternalOpener,
        clipboard: &dyn ClipboardAccess,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        self.message_url.clone_from(&msg.source_url);
        self.ask_waiting(backend);
        match self.controller.handle_web_message(msg, palette, now) {
            Ok(actions) => self.handle_actions(actions, backend, external, clipboard, now),
            Err(err) => {
                tracing::debug!(%err, "Ignored invalid Mini App bridge message");
                Vec::new()
            }
        }
    }

    /// Executes a batch of [`MiniAppAction`]s produced by [`MiniAppController`].
    pub fn handle_actions(
        &mut self,
        actions: Vec<MiniAppAction>,
        backend: &mut dyn WebViewBackend,
        external: &dyn ExternalOpener,
        clipboard: &dyn ClipboardAccess,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        let mut events = Vec::new();
        for action in actions {
            match action {
                MiniAppAction::PostEvent(ev) => {
                    // Replace default zero content safe area with our fullscreen-aware inset.
                    let adjusted = match ev {
                        HostEvent::ContentSafeAreaChanged(_) => {
                            HostEvent::ContentSafeAreaChanged(self.compute_content_safe_area())
                        }
                        other => other,
                    };
                    self.post_host_event(&adjusted);
                }
                MiniAppAction::SendDynamicViewport => {
                    self.send_viewport();
                }
                MiniAppAction::ClosePanel => {
                    self.close_immediately();
                }
                MiniAppAction::ConfirmClosePanel => {
                    self.ask_to_close();
                }
                // `WebViewInstance::botSendData`: once, and the window closes.
                MiniAppAction::SendData(_)
                    if self.data_sent || !self.launch.origin.may_send_data(self.bot.id) => {}
                MiniAppAction::SendData(data) => {
                    self.data_sent = true;
                    let button_text = self.launch.origin.button_text.clone();
                    let bot_id = self.bot.id;
                    let sent = data.clone();
                    let key = self.next_key();
                    // The answer is told after the window was closed.
                    self.ask(
                        backend,
                        &key,
                        move |backend| backend.send_web_app_data(bot_id, &button_text, &sent),
                        move |window, sent| {
                            if let Err(err) = sent {
                                let site = "messages.sendWebViewData";
                                return Some(user_error::refused_text(site, &err.to_string()));
                            }
                            let told = format!(
                                "{}{}{}{}",
                                strings::SENT_BYTES_PREFIX,
                                data.len(),
                                strings::SENT_BYTES_TO,
                                window.bot.username
                            );
                            let event = AppWebViewEvent::BotDataSent { bot_id, data };
                            window.late_events.push(event);
                            Some(told)
                        },
                    );
                    self.close_immediately();
                }
                // `botSwitchInlineQuery`: the window closes, and the chat has the query.
                MiniAppAction::SwitchInlineQuery { .. } if !backend.is_inline_bot(self.bot.id) => {}
                MiniAppAction::SwitchInlineQuery { chat_types, query } => {
                    let chat = chat_types.is_empty().then(|| {
                        let own = PeerId::from_user(self.bot.id);
                        self.launch.origin.chat.unwrap_or(own)
                    });
                    events.push(AppWebViewEvent::SwitchInlineQuery {
                        bot_id: self.bot.id,
                        chat_types,
                        query,
                        chat,
                    });
                    self.close_immediately();
                }
                MiniAppAction::OpenTgLink { url, .. } => {
                    let wallet = backend.old_wallet_bot();
                    events.extend(self.open_local_link(url, true, &wallet, now));
                }
                MiniAppAction::OpenExternalLink {
                    params,
                    needs_confirmation,
                } => {
                    if !is_allowed_navigation_scheme(&params.url, None) {
                        continue;
                    }
                    if needs_confirmation {
                        if self.asks_about_a_link() {
                            continue;
                        }
                        self.enqueue_modal(ActiveMiniAppModal::ConfirmExternalLink(params));
                    } else {
                        events.extend(self.execute_external_link(&params, external));
                    }
                }
                MiniAppAction::OpenInvoice { slug } => {
                    if self.invoices.contains(&slug) {
                        continue;
                    }
                    self.invoices.push(slug.clone());
                    events.push(AppWebViewEvent::OpenInvoice { slug });
                }
                MiniAppAction::ShowPopup(args) => {
                    if self.flood_guard.try_begin(now, args.ignore_flood_check) {
                        self.enqueue_modal(ActiveMiniAppModal::WebAppPopup(args));
                    } else {
                        // Throttled by flood guard -> immediately inform page popup closed.
                        self.post_host_event(&HostEvent::PopupClosed { button_id: None });
                    }
                }
                MiniAppAction::ShowScanQrUnsupported
                    if self.has_box(|m| matches!(m, ActiveMiniAppModal::ScanQrUnsupported(_))) => {}
                MiniAppAction::ShowScanQrUnsupported => {
                    self.enqueue_modal(ActiveMiniAppModal::ScanQrUnsupported(
                        MiniAppController::scan_qr_unsupported_popup(),
                    ));
                }
                MiniAppAction::ReadClipboard { req_id, allowed } => {
                    let data = if allowed { clipboard.read_text() } else { None };
                    self.post_host_event(&HostEvent::ClipboardTextReceived { req_id, data });
                }
                // `botCheckWriteAccess`: the box only when the bot may not write yet.
                MiniAppAction::RequestWriteAccess if self.asks_for_permission() => {
                    self.answer_write_access(false);
                }
                MiniAppAction::RequestWriteAccess => {
                    let bot_id = self.bot.id;
                    self.ask(
                        backend,
                        "may write",
                        move |backend| backend.can_send_message(bot_id),
                        |window, may| {
                            if matches!(may, Ok(true)) {
                                window.post_host_event(&HostEvent::WriteAccessRequested {
                                    status: AccessRequestStatus::Allowed,
                                });
                            } else {
                                window.enqueue_modal(ActiveMiniAppModal::ConfirmWriteAccess);
                            }
                            None
                        },
                    );
                }
                MiniAppAction::RequestPhone if self.asks_for_permission() => {
                    self.answer_phone(false);
                }
                MiniAppAction::RequestPhone => {
                    self.enqueue_modal(ActiveMiniAppModal::ConfirmPhone);
                }
                MiniAppAction::InvokeCustomMethod(req) => {
                    let bot_id = self.bot.id;
                    let (req_id, method, params) = (req.req_id, req.method, req.params);
                    let refused = HostEvent::CustomMethodInvoked {
                        req_id: req_id.clone(),
                        result: None,
                        error: Some("FLOOD".to_owned()),
                    };
                    let question: PageQuestion = Box::new(move |window, backend| {
                        let key = window.next_key();
                        window.ask(
                            backend,
                            &key,
                            move |backend| backend.invoke_custom_method(bot_id, &method, params),
                            move |window, answer| {
                                let (result, error) = match answer {
                                    Ok(result) => (Some(result), None),
                                    Err(error) => (None, Some(error)),
                                };
                                window.post_host_event(&HostEvent::CustomMethodInvoked {
                                    req_id,
                                    result,
                                    error,
                                });
                                None
                            },
                        );
                    });
                    if !self.ask_in_turn(backend, question) {
                        self.post_host_event(&refused);
                    }
                }
                MiniAppAction::DeviceStorageSave { req_id, key, value } => {
                    if self.bot_storage.write(self.bot.id, &key, value.clone()) {
                        match value {
                            Some(v) => {
                                self.device_storage.insert(key, v);
                            }
                            None => {
                                self.device_storage.remove(&key);
                            }
                        }
                        if let Some(ref dir) = self.bot_storage_dir
                            && let Err(err) = self.bot_storage.save_bot_to_dir(self.bot.id, dir)
                        {
                            tracing::warn!(bot_id = self.bot.id, %err, "Failed to persist BotLocalStorage");
                        }
                        self.post_host_event(&HostEvent::DeviceStorageKeySaved { req_id });
                    } else {
                        self.post_host_event(&HostEvent::DeviceStorageFailed {
                            req_id,
                            error: "QUOTA_EXCEEDED".to_owned(),
                        });
                    }
                }
                MiniAppAction::DeviceStorageGet { req_id, key } => {
                    let value = self
                        .bot_storage
                        .read(self.bot.id, &key)
                        .map(str::to_owned)
                        .or_else(|| self.device_storage.get(&key).cloned());
                    self.post_host_event(&HostEvent::DeviceStorageKeyReceived {
                        req_id,
                        value: value.into(),
                    });
                }
                MiniAppAction::DeviceStorageClear { req_id } => {
                    self.bot_storage.clear(self.bot.id);
                    self.device_storage.clear();
                    if let Some(ref dir) = self.bot_storage_dir
                        && let Err(err) = BotLocalStorage::delete_bot_from_dir(self.bot.id, dir)
                    {
                        tracing::warn!(bot_id = self.bot.id, %err, "Failed to clear persisted BotLocalStorage");
                    }
                    self.post_host_event(&HostEvent::DeviceStorageCleared { req_id });
                }
                // `botDownloadFile`: one question at a time, and the server says whether the
                // address belongs to the bot.
                MiniAppAction::DownloadFile(_)
                    if self.asks_for_download() || self.work.is_running("download") =>
                {
                    self.cancel_download();
                }
                MiniAppAction::DownloadFile(params) => {
                    let bot_id = self.bot.id;
                    let (name, url) = (params.file_name.clone(), params.url.clone());
                    self.ask(
                        backend,
                        "download",
                        move |backend| backend.check_download_file_params(bot_id, &name, &url),
                        move |window, may| {
                            if !matches!(may, Ok(true)) {
                                window.cancel_download();
                                return None;
                            }
                            window.enqueue_modal(ActiveMiniAppModal::ConfirmDownloadFile(
                                DownloadFilePrompt {
                                    bot_name: window.bot.title.clone(),
                                    // What is asked about is what is saved: a name can hide its
                                    // ending behind marks of the writing direction
                                    // (`FileNameFromUserString`).
                                    file_name: sanitize_bot_download_filename(&params.file_name),
                                    url: params.url,
                                },
                            ));
                            None
                        },
                    );
                }
                MiniAppAction::SendPreparedMessage(_)
                    if self.work.is_running("prepared")
                        || self.has_box(|m| {
                            matches!(m, ActiveMiniAppModal::ConfirmPreparedMessage(_))
                        }) =>
                {
                    self.post_host_event(&HostEvent::PreparedMessageFailed {
                        error: "UNKNOWN_ERROR".to_owned(),
                    });
                }
                MiniAppAction::SendPreparedMessage(params) => {
                    let bot_id = self.bot.id;
                    self.ask(
                        backend,
                        "prepared",
                        move |backend| {
                            let info = backend.get_prepared_inline_message(bot_id, &params.id)?;
                            let types = &info.allowed_peer_types;
                            let chats = backend.prepared_message_recipients(bot_id, types);
                            Ok((info, chats))
                        },
                        Self::show_prepared_message,
                    );
                }
                MiniAppAction::ShareGameScore => {
                    let url = format!("https://t.me/{}", self.bot.username);
                    events.push(AppWebViewEvent::ShareLink {
                        url,
                        title: self.bot.title.clone(),
                    });
                }
                MiniAppAction::CheckLocation => {
                    let status = self.geo_provider.status();
                    let payload = tg_app_core::core_types::geo::mini_app_location_checked_json(
                        status,
                        self.location_access,
                    );
                    self.post_raw_json_event("location_checked", payload);
                }
                MiniAppAction::RequestLocation => {
                    self.request_location_for_page();
                }
                MiniAppAction::OpenLocationSettings => {
                    if !self.location_settings.take() {
                        tracing::debug!(
                            "mini app: open_location_settings dropped (no denied location request)"
                        );
                        continue;
                    }
                    let uri = tg_platform::url_policy::WINDOWS_LOCATION_SETTINGS_URI;
                    let _ = external.open_url(uri);
                    events.push(AppWebViewEvent::OpenExternalUrl {
                        url: uri.to_owned(),
                    });
                }
                MiniAppAction::RequestChat(params)
                    if self.work.is_running("chat")
                        || self.has_box(|m| matches!(m, ActiveMiniAppModal::ChooseChat(_))) =>
                {
                    let why = "USER_DECLINED".to_owned();
                    self.answer_chat_request(params.req_id, Err(why));
                }
                MiniAppAction::RequestChat(params) => {
                    self.ask_for_chat(params.req_id, backend);
                }
                MiniAppAction::SetEmojiStatus { .. }
                    if self
                        .has_box(|m| matches!(m, ActiveMiniAppModal::ConfirmEmojiStatus(..))) =>
                {
                    self.post_host_event(&HostEvent::EmojiStatusFailed {
                        error: "USER_DECLINED".to_owned(),
                    });
                }
                MiniAppAction::SetEmojiStatus {
                    custom_emoji_id,
                    duration_secs,
                } => {
                    self.enqueue_modal(ActiveMiniAppModal::ConfirmEmojiStatus(
                        custom_emoji_id,
                        duration_secs,
                    ));
                }
                MiniAppAction::RequestEmojiStatusAccess
                    if backend.may_set_emoji_status(self.bot.id) =>
                {
                    self.answer_emoji_status_access(true);
                }
                MiniAppAction::RequestEmojiStatusAccess if self.asks_for_permission() => {
                    self.answer_emoji_status_access(false);
                }
                MiniAppAction::RequestEmojiStatusAccess => {
                    self.enqueue_modal(ActiveMiniAppModal::ConfirmEmojiStatusAccess);
                }
                // The page gets no answer in Telegram Desktop either; the person does.
                MiniAppAction::ShareToStory(_) => {
                    self.show_toast(tr::lng_bot_share_story_failed());
                }
                // Only a page that was opened to check the age is listened to
                // (`WebViewSourceAgeVerification`), and none is opened for that here.
                MiniAppAction::VerifyAge(_) => {}
            }
        }
        events.append(&mut self.late_events);
        events
    }

    /// Executes a Bot Panel header menu action (`"settings"`, `"reload"`, `"share"`,
    /// `"terms"`, `"remove_from_menu"`).
    pub fn handle_menu_action(
        &mut self,
        action_id: &str,
        external: &dyn ExternalOpener,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        match action_id {
            "settings" => {
                let action = self.controller.on_settings_button_clicked(now);
                if let MiniAppAction::PostEvent(ev) = action {
                    self.post_host_event(&ev);
                }
                Vec::new()
            }
            "reload" => {
                self.loading = true;
                if let Some(wv) = &self.webview {
                    let _ = wv.reload();
                }
                self.show_toast(strings::RELOADING_MINI_APP.to_owned());
                Vec::new()
            }
            "share" => {
                let url = format!("https://t.me/{}", self.bot.username);
                self.show_toast(format!("{}{}", strings::SHARING_PREFIX, self.bot.username));
                vec![AppWebViewEvent::ShareLink {
                    url,
                    title: self.bot.title.clone(),
                }]
            }
            "terms" => {
                let _ = external.open_url(MINI_APPS_TERMS_URL);
                vec![AppWebViewEvent::OpenExternalUrl {
                    url: MINI_APPS_TERMS_URL.to_owned(),
                }]
            }
            "remove_from_menu" => {
                self.enqueue_modal(ActiveMiniAppModal::ConfirmRemoveFromMenu);
                Vec::new()
            }
            "toggle_fullscreen" => {
                let next_fs = !self.controller.state().fullscreen;
                let event = if next_fs {
                    tg_webview::MiniAppEvent::WebAppRequestFullscreen
                } else {
                    tg_webview::MiniAppEvent::WebAppExitFullscreen
                };
                let actions = self
                    .controller
                    .handle_event(event, &TgPalette::default(), now);
                for act in actions {
                    if let MiniAppAction::PostEvent(ev) = act {
                        let adjusted = match ev {
                            HostEvent::ContentSafeAreaChanged(_) => {
                                HostEvent::ContentSafeAreaChanged(self.compute_content_safe_area())
                            }
                            other => other,
                        };
                        self.post_host_event(&adjusted);
                    }
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Resolves the currently open modal box when the user clicks `action_id` (or `"__close__"`).
    pub fn resolve_active_modal(
        &mut self,
        action_id: &str,
        backend: &mut dyn WebViewBackend,
        external: &dyn ExternalOpener,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        let mut events = self.resolve_modal(action_id, backend, external, now);
        events.append(&mut self.late_events);
        events
    }

    fn resolve_modal(
        &mut self,
        action_id: &str,
        backend: &mut dyn WebViewBackend,
        external: &dyn ExternalOpener,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        let Some(modal) = self.active_modal.take() else {
            return Vec::new();
        };
        if let Some(asking) = self.box_asks.take() {
            if asking == action_id {
                // A second click: the first one is on its way.
                self.box_asks = Some(asking);
                self.active_modal = Some(modal);
            } else {
                // Closed before the answer, which still counts.
                self.close_box();
            }
            return Vec::new();
        }
        let failed_before = self.box_error.take();
        self.box_number += 1;
        let bot_id = self.bot.id;
        match modal {
            ActiveMiniAppModal::WebAppPopup(_) => {
                self.flood_guard.finish(now);
                let button_id = if action_id == "__close__" {
                    None
                } else {
                    self.controller.record_user_interaction(now);
                    Some(action_id.to_owned())
                };
                self.post_host_event(&HostEvent::PopupClosed { button_id });
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmClose => {
                if action_id == "close_anyway" {
                    self.close_immediately();
                }
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmExternalLink(params) => {
                if action_id == "open" {
                    self.execute_external_link(&params, external)
                } else {
                    Vec::new()
                }
            }
            ActiveMiniAppModal::ConfirmLocalLink(uri, keep_open) => {
                if action_id == "open" {
                    self.follow_local_link(uri, keep_open)
                } else {
                    Vec::new()
                }
            }
            ActiveMiniAppModal::ConfirmExternalApp(url) => {
                if action_id != "open" {
                    return Vec::new();
                }
                let _ = external.open_app(&url);
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmRemoveFromMenu => {
                if action_id == "remove" {
                    self.ask_from_box(
                        backend,
                        ActiveMiniAppModal::ConfirmRemoveFromMenu,
                        action_id,
                        true,
                        move |backend| backend.remove_bot_from_menu(bot_id),
                        move |window, removed, _| {
                            removed.map_err(|err| {
                                let site = "messages.toggleBotInAttachMenu";
                                user_error::refused_text(site, &err.to_string())
                            })?;
                            window.close_immediately();
                            window
                                .late_events
                                .push(AppWebViewEvent::BotRemovedFromMenu { bot_id });
                            Ok(Some(tr::lng_bot_remove_from_menu_done()))
                        },
                    );
                }
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmWriteAccess if action_id == "allow" => {
                self.ask_from_box(
                    backend,
                    ActiveMiniAppModal::ConfirmWriteAccess,
                    action_id,
                    false,
                    move |backend| backend.allow_send_message(bot_id),
                    |window, answer, _| {
                        let ended = told_yes("bots.allowSendMessage", answer);
                        window.answer_write_access(ended.is_ok());
                        ended
                    },
                );
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmWriteAccess => {
                self.answer_write_access(false);
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmLocation => {
                let allowed = action_id == "allow";
                self.location_access = Some(allowed);
                if allowed {
                    self.controller.record_user_interaction(now);
                    self.post_current_location();
                } else {
                    self.location_settings.on_location_denied();
                    self.post_raw_json_event(
                        "location_requested",
                        tg_app_core::core_types::geo::mini_app_location_requested_json(None),
                    );
                }
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmPhone if action_id == "share" => {
                self.ask_from_box(
                    backend,
                    ActiveMiniAppModal::ConfirmPhone,
                    action_id,
                    false,
                    move |backend| backend.share_phone_with_bot(bot_id),
                    |window, answer, _| {
                        let ended = told_yes("messages.sendMedia", answer);
                        window.answer_phone(ended.is_ok());
                        ended
                    },
                );
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmPhone => {
                self.answer_phone(false);
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmDownloadFile(prompt) => {
                if action_id == "download" {
                    let downloads_dir = self.downloads_dir();
                    // A download that has not begun to write has no file yet.
                    let running = self.bot_downloads.list(self.bot.id).iter();
                    let running = running.filter(|entry| entry.loading);
                    let taken: Vec<_> = running.map(|entry| PathBuf::from(&entry.path)).collect();
                    match free_bot_download_path(&downloads_dir, &prompt.file_name, &taken) {
                        Ok(dest) => {
                            let safe_display = dest
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("download")
                                .to_owned();
                            let id = self.bot_downloads.start(
                                self.bot.id,
                                prompt.url.clone(),
                                dest.display().to_string(),
                            );
                            match backend.start_web_download(&prompt.url, &dest) {
                                Some(steps) => self.running_downloads.push((id, steps)),
                                None => self.bot_downloads.fail(self.bot.id, id, false),
                            }
                            self.post_host_event(&HostEvent::FileDownloadRequested {
                                status: FileDownloadStatus::Downloading,
                            });
                            self.show_toast(format!("Downloading {safe_display}…"));
                        }
                        Err(err) => {
                            tracing::warn!(%err, raw_name = %prompt.file_name, "Rejected unsafe bot download filename");
                            self.post_host_event(&HostEvent::FileDownloadRequested {
                                status: FileDownloadStatus::Cancelled,
                            });
                        }
                    }
                } else {
                    self.post_host_event(&HostEvent::FileDownloadRequested {
                        status: FileDownloadStatus::Cancelled,
                    });
                }
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmPreparedMessage(prompt) => {
                if action_id == "send" {
                    let Some(recipient_peer) = prompt.recipient.as_ref().map(|(pid, _)| *pid)
                    else {
                        // The box stays open until a chat is chosen, as the C++ preview box
                        // only sends after `PrepareChooseRecipientBox` picks a thread.
                        self.show_toast("Choose a chat to send the message to.".to_owned());
                        self.pending_modals
                            .insert(0, ActiveMiniAppModal::ConfirmPreparedMessage(prompt));
                        return Vec::new();
                    };
                    let (query_id, result_id) = (prompt.query_id, prompt.result_id.clone());
                    let sent = prompt.clone();
                    self.ask_from_box(
                        backend,
                        ActiveMiniAppModal::ConfirmPreparedMessage(prompt),
                        action_id,
                        true,
                        move |backend| {
                            backend.send_prepared_inline_message(
                                bot_id,
                                recipient_peer,
                                query_id,
                                &result_id,
                            )
                        },
                        move |window, answer, stays| {
                            let Err(err) = answer else {
                                window.post_host_event(&HostEvent::PreparedMessageSent);
                                let event = AppWebViewEvent::PreparedMessageSent {
                                    bot_id: sent.bot_id,
                                    prepared_id: sent.prepared_id,
                                    query_id: sent.query_id,
                                };
                                window.late_events.push(event);
                                let from = &sent.bot_name;
                                return Ok(Some(format!("Shared prepared message from {from}")));
                            };
                            let error = "MESSAGE_SEND_FAILED".to_owned();
                            if stays {
                                // Another chat may do: the page hears of it when the box closes.
                                window.box_error = Some(error); // local error: a code for the page
                            } else {
                                window.post_host_event(&HostEvent::PreparedMessageFailed { error });
                            }
                            let to = user_error::SendTarget::User;
                            let told = user_error::send_message(&err.message, to).into_text();
                            Err(told.unwrap_or_else(user_error::no_answer_text))
                        },
                    );
                } else {
                    self.post_host_event(&HostEvent::PreparedMessageFailed {
                        error: failed_before.unwrap_or_else(|| "USER_DECLINED".to_owned()),
                    });
                }
                Vec::new()
            }
            ActiveMiniAppModal::ChooseChat(prompt) => {
                let Some(peer) = prompt.chosen.filter(|_| action_id == "choose") else {
                    if action_id == "choose" {
                        // The box waits for a choice.
                        self.pending_modals
                            .insert(0, ActiveMiniAppModal::ChooseChat(prompt));
                    } else {
                        let why = failed_before.unwrap_or_else(|| "USER_DECLINED".to_owned());
                        self.answer_chat_request(prompt.req_id, Err(why));
                    }
                    return Vec::new();
                };
                let (req_id, button_id) = (prompt.req_id.clone(), prompt.button_id);
                let asked = req_id.clone();
                self.ask_from_box(
                    backend,
                    ActiveMiniAppModal::ChooseChat(prompt),
                    action_id,
                    true,
                    move |backend| backend.send_requested_chat(bot_id, &asked, button_id, peer),
                    move |window, sent, stays| {
                        let Err(err) = sent else {
                            window.answer_chat_request(req_id, Ok(()));
                            return Ok(None);
                        };
                        if stays {
                            window.box_error = Some(error_code(&err));
                        } else {
                            window.answer_chat_request(req_id, Err(error_code(&err)));
                        }
                        let site = "messages.sendBotRequestedPeer";
                        Err(user_error::refused_text(site, &err.to_string()))
                    },
                );
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmEmojiStatus(document_id, duration_secs) => {
                if action_id != "set" {
                    self.post_host_event(&HostEvent::EmojiStatusFailed {
                        error: "USER_DECLINED".to_owned(),
                    });
                    return Vec::new();
                }
                self.ask_from_box(
                    backend,
                    ActiveMiniAppModal::ConfirmEmojiStatus(document_id, duration_secs),
                    action_id,
                    false,
                    move |backend| backend.set_suggested_emoji_status(document_id, duration_secs),
                    |window, set, _| {
                        let ended = set.map(|()| None).map_err(|err| {
                            let site = "account.updateEmojiStatus";
                            (
                                error_code(&err),
                                user_error::refused_text(site, &err.to_string()),
                            )
                        });
                        window.post_host_event(&match &ended {
                            Ok(_) => HostEvent::EmojiStatusSet,
                            Err((error, _)) => HostEvent::EmojiStatusFailed {
                                error: error.clone(),
                            },
                        });
                        ended.map_err(|(_, told)| told)
                    },
                );
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmEmojiStatusAccess if action_id == "allow" => {
                self.ask_from_box(
                    backend,
                    ActiveMiniAppModal::ConfirmEmojiStatusAccess,
                    action_id,
                    false,
                    move |backend| backend.toggle_user_emoji_status_permission(bot_id, true),
                    |window, answer, _| {
                        let ended = told_yes("bots.toggleUserEmojiStatusPermission", answer);
                        window.answer_emoji_status_access(ended.is_ok());
                        ended
                    },
                );
                Vec::new()
            }
            ActiveMiniAppModal::ConfirmEmojiStatusAccess => {
                self.answer_emoji_status_access(false);
                Vec::new()
            }
            ActiveMiniAppModal::ScanQrUnsupported(_) => Vec::new(),
            ActiveMiniAppModal::RuntimeError(err) => {
                if action_id == ACTION_DOWNLOAD_WEBVIEW2
                    && let Some(url) = err.download_url()
                {
                    let _ = external.open_url(url);
                    return vec![AppWebViewEvent::OpenExternalUrl {
                        url: url.to_owned(),
                    }];
                }
                if action_id == ACTION_CLOSE_ERROR || action_id == "__close__" {
                    self.close_immediately();
                }
                Vec::new()
            }
        }
    }

    fn execute_external_link(
        &self,
        params: &OpenLinkParams,
        external: &dyn ExternalOpener,
    ) -> Vec<AppWebViewEvent> {
        if params.try_instant_view {
            vec![AppWebViewEvent::OpenInstantView {
                url: params.url.clone(),
                webpage_id: None,
                fragment: None,
            }]
        } else {
            let _ = external.open_url(&params.url);
            vec![AppWebViewEvent::OpenExternalUrl {
                url: params.url.clone(),
            }]
        }
    }

    /// `botHandleLocalUri`: a link to a wallet needs a click of the person, or their yes.
    fn open_local_link(
        &mut self,
        uri: String,
        keep_open: bool,
        wallet: &str,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        if !needs_a_click(&uri, wallet) || self.controller.consume_open_link_interaction(now) {
            return self.follow_local_link(uri, keep_open);
        }
        if !self.asks_about_a_link() {
            self.enqueue_modal(ActiveMiniAppModal::ConfirmLocalLink(uri, keep_open));
        }
        Vec::new()
    }

    fn follow_local_link(&mut self, uri: String, keep_open: bool) -> Vec<AppWebViewEvent> {
        if !keep_open {
            self.close_immediately();
        }
        vec![AppWebViewEvent::OpenTelegramLink { uri }]
    }

    /// One question about a link at a time.
    fn asks_about_a_link(&self) -> bool {
        self.has_box(|modal| {
            matches!(
                modal,
                ActiveMiniAppModal::ConfirmExternalLink(_)
                    | ActiveMiniAppModal::ConfirmLocalLink(..)
                    | ActiveMiniAppModal::ConfirmExternalApp(_)
            )
        })
    }

    /// `botRequestChat`: the server says what kind of chat the bot asks for.
    fn ask_for_chat(&mut self, req_id: String, backend: &mut dyn WebViewBackend) {
        use tg_bots::protocol::RequestedWebViewButton as Button;
        let bot_id = self.bot.id;
        let asked = req_id.clone();
        self.ask(
            backend,
            "chat",
            move |backend| {
                let button = backend.get_requested_web_view_button(bot_id, &asked)?;
                let chats = match &button {
                    Button::RequestPeer { query, .. } => backend.requested_chats(query),
                    _ => Vec::new(),
                };
                Ok::<_, WebViewBackendError>((button, chats))
            },
            move |window, asked| {
                match asked {
                    Ok((Button::RequestPeer { button_id, query }, candidates)) => {
                        window.enqueue_modal(ActiveMiniAppModal::ChooseChat(RequestChatPrompt {
                            req_id,
                            button_id,
                            candidates,
                            chosen: None,
                            adds_bot: query.is_bot_participant,
                        }));
                    }
                    // A bot of a bot cannot be made here yet.
                    Ok(_) => {
                        let why = "UNSUPPORTED_BUTTON_TYPE".to_owned();
                        window.answer_chat_request(req_id, Err(why));
                    }
                    Err(err) => window.answer_chat_request(req_id, Err(error_code(&err))),
                }
                None
            },
        );
    }

    fn answer_chat_request(&mut self, req_id: String, sent: Result<(), String>) {
        self.post_host_event(&match sent {
            Ok(()) => HostEvent::RequestedChatSent { req_id },
            Err(error) => HostEvent::RequestedChatFailed { req_id, error },
        });
    }

    fn answer_write_access(&mut self, allowed: bool) {
        self.post_host_event(&HostEvent::WriteAccessRequested {
            status: if allowed {
                AccessRequestStatus::Allowed
            } else {
                AccessRequestStatus::Cancelled
            },
        });
    }

    fn answer_phone(&mut self, sent: bool) {
        self.post_host_event(&HostEvent::PhoneRequested {
            status: if sent {
                PhoneRequestStatus::Sent
            } else {
                PhoneRequestStatus::Cancelled
            },
        });
    }

    fn answer_emoji_status_access(&mut self, allowed: bool) {
        self.post_host_event(&HostEvent::EmojiStatusAccessRequested {
            status: if allowed {
                AccessRequestStatus::Allowed
            } else {
                AccessRequestStatus::Cancelled
            },
        });
    }

    fn show_prepared_message(
        &mut self,
        prepared: Result<(PreparedInlineMessageInfo, Vec<(PeerId, String)>), WebViewBackendError>,
    ) -> Option<String> {
        let (info, candidates) = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                let error = error_code(&err);
                self.post_host_event(&HostEvent::PreparedMessageFailed { error });
                let _ = user_error::prepared_message(&err.message);
                return None;
            }
        };
        let preview_title = if info.preview_title.is_empty() {
            self.bot.title.clone()
        } else {
            info.preview_title
        };
        let preview_text = if info.preview_text.is_empty() {
            format!("Prepared message #{}", info.prepared_id)
        } else {
            info.preview_text
        };
        let prompt = PreparedMessagePrompt {
            bot_id: self.bot.id,
            bot_name: self.bot.username.clone(),
            prepared_id: info.prepared_id,
            query_id: info.query_id,
            result_id: info.result_id,
            preview_title,
            preview_text,
            allowed_peer_types: info.allowed_peer_types,
            candidates,
            recipient: None,
        };
        self.enqueue_modal(ActiveMiniAppModal::ConfirmPreparedMessage(prompt));
        None
    }

    fn cancel_download(&mut self) {
        self.post_host_event(&HostEvent::FileDownloadRequested {
            status: FileDownloadStatus::Cancelled,
        });
    }

    fn asks_for_download(&self) -> bool {
        let asked = self.pending_modals.iter().chain(&self.active_modal);
        asked
            .into_iter()
            .any(|modal| matches!(modal, ActiveMiniAppModal::ConfirmDownloadFile(_)))
    }

    /// The downloads that still run, each with the name of its file: they go on without the window
    /// (`InlineBots::Downloads` belongs to the session).
    pub(super) fn take_running_downloads(&mut self) -> Vec<LeftDownload> {
        let list = self.bot_downloads.list(self.bot.id);
        let name = |id: u32| {
            let entry = list.iter().find(|entry| entry.id == id)?;
            let name = Path::new(&entry.path).file_name()?;
            Some(name.to_string_lossy().into_owned())
        };
        let running = std::mem::take(&mut self.running_downloads).into_iter();
        running
            .map(|(id, steps)| (name(id).unwrap_or_default(), steps))
            .collect()
    }

    /// Takes the downloads further. Returns whether some still run.
    pub fn poll_downloads(&mut self) -> bool {
        let bot = self.bot.id;
        let mut notes = Vec::new();
        let list = &mut self.bot_downloads;
        self.running_downloads.retain(|(id, steps)| {
            loop {
                let step = match steps.try_recv() {
                    Ok(step) => step,
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(mpsc::TryRecvError::Disconnected) => WebDownloadStep::Failed,
                };
                let size = |bytes: u64| i64::try_from(bytes).unwrap_or(i64::MAX);
                match step {
                    WebDownloadStep::Progress { ready, total } if total > ready => {
                        list.update_progress(bot, *id, size(total), size(ready));
                    }
                    WebDownloadStep::Progress { .. } => {}
                    WebDownloadStep::Done { total } => {
                        list.complete(bot, *id, size(total));
                        let path = list.list(bot).iter().find(|entry| entry.id == *id);
                        let name = path.and_then(|entry| {
                            let name = std::path::Path::new(&entry.path).file_name()?;
                            Some(name.to_string_lossy().into_owned())
                        });
                        notes.push(format!("{} is downloaded.", name.unwrap_or_default()));
                        return false;
                    }
                    WebDownloadStep::Failed => {
                        list.fail(bot, *id, false);
                        notes.push(tr::lng_bot_download_failed("").trim().to_owned());
                        return false;
                    }
                }
            }
        });
        for note in notes {
            self.show_toast(note);
        }
        !self.running_downloads.is_empty()
    }

    /// Chooses a chat in an open or waiting box of `web_app_request_chat`.
    pub fn set_requested_chat(&mut self, peer: tg_app_core::stand_in::types::PeerId) {
        let boxes = self.active_modal.iter_mut().chain(&mut self.pending_modals);
        for modal in boxes {
            if let ActiveMiniAppModal::ChooseChat(prompt) = modal {
                prompt.chosen = Some(peer);
                return;
            }
        }
    }

    fn enqueue_modal(&mut self, modal: ActiveMiniAppModal) {
        self.pending_modals.push(modal);
    }

    fn post_host_event(&mut self, event: &HostEvent) {
        if self.emitted_host_events.len() >= MAX_RECORDED_HOST_EVENTS {
            self.emitted_host_events.remove(0);
        }
        self.emitted_host_events.push(event.clone());
        if let Some(wv) = &self.webview {
            let origin = self.launch.same_origin.then_some(self.launch.url.as_str());
            let _ = wv.post_host_event(event, origin);
        }
    }

    /// Answers `web_app_request_location`: asks for per-bot consent first, then reads the device
    /// location through the injected [`tg_platform::geolocation::GeoLocationProvider`].
    fn request_location_for_page(&mut self) {
        use tg_platform::geolocation::GeolocationStatus;
        let os_blocked = matches!(
            self.geo_provider.status(),
            GeolocationStatus::Disabled | GeolocationStatus::NotAvailable
        );
        // The yes was for one site; the window may show another one now.
        if site_of(&self.location_url) != site_of(&self.message_url) {
            self.location_access = None;
            self.location_pending = None;
            self.location_url.clone_from(&self.message_url);
        }
        match self.location_access {
            _ if os_blocked => {
                self.location_settings.on_location_denied();
                self.post_raw_json_event(
                    "location_requested",
                    tg_app_core::core_types::geo::mini_app_location_requested_json(None),
                );
            }
            Some(true) => self.post_current_location(),
            Some(false) => {
                self.location_settings.on_location_denied();
                self.post_raw_json_event(
                    "location_requested",
                    tg_app_core::core_types::geo::mini_app_location_requested_json(None),
                );
            }
            None => {
                let already_asking =
                    matches!(self.active_modal, Some(ActiveMiniAppModal::ConfirmLocation))
                        || self
                            .pending_modals
                            .iter()
                            .any(|m| matches!(m, ActiveMiniAppModal::ConfirmLocation));
                if !already_asking {
                    self.enqueue_modal(ActiveMiniAppModal::ConfirmLocation);
                }
            }
        }
    }

    /// Starts the device location fix on a worker thread; [`Self::poll_pending_location`] posts
    /// `location_requested` once it arrives. A request while one is running shares its answer.
    fn post_current_location(&mut self) {
        if self.location_pending.is_some() {
            return;
        }
        let provider = Arc::clone(&self.geo_provider);
        self.location_pending = Some(PlatformCall::spawn(
            "geolocation-miniapp",
            None,
            move || provider.resolve_current_exact_location().ok().flatten(),
        ));
    }

    /// Returns `true` while a device location fix for the page is running.
    #[must_use]
    pub const fn is_location_pending(&self) -> bool {
        self.location_pending.is_some()
    }

    /// Posts `location_requested` once the device location fix finishes.
    ///
    /// Returns `true` when an answer was posted this call.
    pub fn poll_pending_location(&mut self) -> bool {
        let Some(call) = self.location_pending.as_ref() else {
            return false;
        };
        let loc = match call.poll() {
            PlatformCallState::Pending => return false,
            PlatformCallState::Done(loc) => loc,
            PlatformCallState::Lost => None,
        };
        self.location_pending = None;
        let payload = tg_app_core::core_types::geo::mini_app_location_requested_json(loc);
        self.post_raw_json_event("location_requested", payload);
        true
    }

    /// Blocks up to `timeout` for the device location fix, then posts it (tests only).
    #[doc(hidden)]
    pub fn wait_pending_location(&mut self, timeout: Duration) -> bool {
        let Some(call) = self.location_pending.as_ref() else {
            return false;
        };
        let loc = match call.wait(timeout) {
            PlatformCallState::Pending => return false,
            PlatformCallState::Done(loc) => loc,
            PlatformCallState::Lost => None,
        };
        self.location_pending = None;
        let payload = tg_app_core::core_types::geo::mini_app_location_requested_json(loc);
        self.post_raw_json_event("location_requested", payload);
        true
    }

    fn post_raw_json_event(&mut self, event_name: &str, payload: serde_json::Value) {
        if self.posted_raw_events.len() >= MAX_RECORDED_HOST_EVENTS {
            self.posted_raw_events.remove(0);
        }
        self.posted_raw_events
            .push((event_name.to_owned(), payload.clone()));
        if let Some(wv) = &self.webview {
            // Where the person is goes to the page that was allowed to know, wherever the window
            // is by now.
            let launch = self.launch.same_origin.then_some(self.launch.url.as_str());
            let origin = if event_name == "location_requested" && !self.location_url.is_empty() {
                Some(self.location_url.as_str())
            } else {
                launch
            };
            if let Ok(encoded) = serde_json::to_string(&payload) {
                let script = format_raw_post_event_script(event_name, Some(&encoded), origin);
                let _ = wv.eval(&script);
            }
        }
    }

    fn send_viewport(&self) {
        if let Some(wv) = &self.webview {
            let origin = self.launch.same_origin.then_some(self.launch.url.as_str());
            if let Some(h) = self.last_viewport_height {
                let _ = wv.post_host_event(
                    &HostEvent::ViewportChanged(ViewportParams {
                        height: f64::from(h),
                        is_state_stable: true,
                        is_expanded: true,
                    }),
                    origin,
                );
            } else {
                let _ = wv.post_dynamic_viewport(origin);
            }
        }
    }

    fn show_toast(&mut self, message: String) {
        let Some(message) = tg_app_core::user_error::visible_toast_text(message) else {
            return;
        };
        if !self.open {
            // The window is closed: the main one tells it.
            self.late_events.push(AppWebViewEvent::Toast { message });
            return;
        }
        self.toast = Some((message, Instant::now()));
    }

    /// Renders this Mini App panel as a separate top-level `eframe` viewport.
    pub fn show_viewport(
        &mut self,
        ctx: &egui::Context,
        palette: &TgPalette,
        is_night: bool,
        backend: &mut dyn WebViewBackend,
        external: &dyn ExternalOpener,
        clipboard: &dyn ClipboardAccess,
    ) -> Vec<AppWebViewEvent> {
        if !self.open {
            return Vec::new();
        }
        let now = Instant::now();
        let mut events = self.take_answers();
        events.extend(self.drain_bridge_events(palette, backend, external, clipboard, now));
        if !self.open {
            return events;
        }
        if backend.is_web_view_result_sent(self.launch.query_id) {
            self.close_immediately();
            return events;
        }
        if !self.poll_pending_location() && self.location_pending.is_some() {
            ctx.request_repaint_after(PLATFORM_CALL_REPAINT_INTERVAL);
        }
        if self.poll_downloads() {
            ctx.request_repaint_after(PLATFORM_CALL_REPAINT_INTERVAL);
        }
        let title = self.window_title();
        let viewport_id = ViewportId::from_hash_of((MINI_APP_VIEWPORT_ID_STR, self.window_number));
        let builder = ViewportBuilder::default()
            .with_title(title.clone())
            .with_inner_size(Vec2::new(MINI_APP_DEFAULT_WIDTH, MINI_APP_DEFAULT_HEIGHT))
            .with_min_inner_size(Vec2::new(MINI_APP_MIN_WIDTH, MINI_APP_MIN_HEIGHT));

        ctx.show_viewport_immediate(viewport_id, builder, |vp_ui, _class| {
            let vp_ctx = vp_ui.ctx().clone();
            vp_ctx.set_visuals(egui_visuals_from_tg_palette(palette, is_night));

            // Handle OS close request, honoring closing confirmation.
            if vp_ctx.input(|i| i.viewport().close_requested()) && !self.request_close() {
                vp_ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }

            // Sync fullscreen state to viewport.
            let target_fs = self.controller.state().fullscreen;
            if target_fs != self.fullscreen_synced {
                vp_ctx.send_viewport_cmd(ViewportCommand::Fullscreen(target_fs));
                self.fullscreen_synced = target_fs;
            }

            self.viewport_frames = self.viewport_frames.saturating_add(1);

            // Ctrl+W / Esc close shortcut when no modal box is intercepting Escape.
            let close_shortcut = vp_ctx.input(|i| {
                i.modifiers.matches_logically(Modifiers::COMMAND) && i.key_pressed(Key::W)
            });
            if close_shortcut {
                let _ = self.request_close();
            }

            events.extend(
                self.render_window_contents(
                    vp_ui, palette, &title, backend, external, clipboard, now,
                ),
            );
        });

        events
    }

    /// Renders the Bot Mini App header, bottom buttons, `tg-ui` popups, and WebView2 child HWND.
    #[allow(clippy::too_many_arguments)]
    pub fn render_window_contents(
        &mut self,
        ui: &mut Ui,
        palette: &TgPalette,
        window_title: &str,
        backend: &mut dyn WebViewBackend,
        external: &dyn ExternalOpener,
        clipboard: &dyn ClipboardAccess,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        let ctx = ui.ctx().clone();
        ensure_tdesktop_fonts(&ctx);
        let mut events = Vec::new();
        let colors = TgThemeColors(palette);

        let header_bg_tg = self
            .controller
            .state()
            .header_color
            .unwrap_or(palette.window_bg);
        let header_h = if self.controller.state().fullscreen {
            MINI_APP_FULLSCREEN_HEADER_HEIGHT
        } else {
            MINI_APP_HEADER_HEIGHT
        };

        // 1. Bot Mini App Header Bar (Back/Close, Title + Verified badge, Menu, Close).
        Panel::top("tg_mini_app_header")
            .exact_size(header_h)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(color_to_egui(header_bg_tg)))
            .show(ui, |ui| {
                events.extend(self.render_header(ui, palette, header_bg_tg, now));
            });

        // 2. Bottom Main & Secondary Action Buttons bar driven by `MiniAppController::state`.
        let bottom_h = self.bottom_bar_height();
        if bottom_h > 0.0 {
            let bottom_bg_tg = self
                .controller
                .state()
                .bottom_bar_color
                .or(self.controller.state().background_color)
                .unwrap_or(palette.window_bg);
            Panel::bottom("tg_mini_app_bottom_bar")
                .exact_size(bottom_h)
                .show_separator_line(false)
                .frame(egui::Frame::NONE.fill(color_to_egui(bottom_bg_tg)))
                .show(ui, |ui| {
                    self.render_bottom_buttons(ui, palette, bottom_bg_tg, now);
                });
        }

        // 3. Central WebView area (or missing-runtime backdrop).
        let body_bg_tg = self
            .controller
            .state()
            .background_color
            .unwrap_or(palette.window_bg);
        let mut content_rect = Rect::NOTHING;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(color_to_egui(body_bg_tg)))
            .show(ui, |ui| {
                content_rect = ui.max_rect();
                if let Some(err) = &self.runtime_error {
                    render_unavailable_backdrop(ui, content_rect, palette, err);
                }
                if self.waits_for_page {
                    let color = color_to_egui(palette.window_active_text_fg);
                    paint_turning(&ctx, ui.painter(), content_rect.center(), color);
                }
            });

        // 4. Bot panel dropdown menu (`tg-ui` PopupMenu).
        let menu_items = self.build_menu_items();
        let menu_style = PopupMenuStyle::default_popup(&colors);
        let toggle_style = ToggleStyle::default_toggle(&colors);
        if let Some(action_id) = self.popup_menu.show(
            &ctx,
            Id::unique("tg_mini_app_menu"),
            &menu_items,
            &menu_style,
            &toggle_style,
        ) {
            events.extend(self.handle_menu_action(&action_id, external, now));
        }

        // 5. Promote next queued modal into `tg-ui` LayerStack when idle.
        if std::mem::take(&mut self.box_is_done) {
            let style = BoxStyle::default_box(&colors);
            self.layer_stack.clear(&ctx, &style);
        }
        if self.active_modal.is_none() && !self.pending_modals.is_empty() {
            let next = self.pending_modals.remove(0);
            self.push_modal_to_layer_stack(&ctx, palette, &next);
            self.active_modal = Some(next);
        }

        // 6. Render `tg-ui` LayerStack modal boxes (`web_app_open_popup`, closing confirmation, etc.).
        let box_style = BoxStyle::default_box(&colors);
        let active_snapshot = self.active_modal.clone();
        let bot_title = self.bot.title.clone();
        let bot_in_main_menu = self.bot.in_main_menu;
        let asks = self.box_asks.is_some();
        let mut inline_download_clicked = false;
        let mut chosen_recipient = None;
        let mut chosen_chat = None;
        let layer_event = self.layer_stack.show(
            &ctx,
            ctx.viewport_rect(),
            &box_style,
            &colors,
            |_box_id, ui| {
                if asks {
                    let size = Vec2::new(ui.available_width(), 24.0);
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    let color = color_to_egui(palette.window_active_text_fg);
                    paint_turning(&ctx, ui.painter(), rect.center(), color);
                }
                match &active_snapshot {
                    Some(ActiveMiniAppModal::ConfirmPreparedMessage(prompt)) => {
                        chosen_recipient =
                            render_prepared_message_confirm_body(ui, palette, prompt);
                    }
                    Some(ActiveMiniAppModal::ChooseChat(prompt)) => {
                        let none = "You have no chat that fits.";
                        chosen_chat = render_chat_choice(
                            ui,
                            palette,
                            &prompt.candidates,
                            prompt.chosen,
                            none,
                        );
                        // `RequestedPeerAddText`: the server adds the bot with the answer.
                        let mut chosen = prompt.candidates.iter();
                        if prompt.adds_bot
                            && let Some((_, chat)) =
                                chosen.find(|(peer, _)| Some(*peer) == prompt.chosen)
                        {
                            ui.add_space(8.0);
                            let text = tr::lng_request_peer_confirm_add_maybe(&bot_title, chat);
                            let color = colors.color("boxTextFg");
                            ui.label(RichText::new(text).size(14.0).color(color));
                        }
                    }
                    Some(modal) => {
                        inline_download_clicked = render_mini_app_modal_body(
                            ui,
                            palette,
                            modal,
                            &bot_title,
                            bot_in_main_menu,
                        );
                    }
                    None => {}
                }
            },
        );
        if let Some((peer, title)) = chosen_recipient {
            self.set_prepared_message_recipient(peer, title);
        }
        if let Some((peer, _)) = chosen_chat {
            self.set_requested_chat(peer);
        }
        if inline_download_clicked
            && let Some(ActiveMiniAppModal::RuntimeError(err)) = &self.active_modal
            && let Some(url) = err.download_url()
        {
            let _ = external.open_url(url);
            events.push(AppWebViewEvent::OpenExternalUrl {
                url: url.to_owned(),
            });
        }
        if let Some(ev) = layer_event {
            events.extend(self.resolve_active_modal(&ev.action_id, backend, external, now));
            // A box that asks the server, or was refused, stays with what was chosen in it.
            if self.active_modal.is_none() {
                self.box_is_done = false;
                self.layer_stack.clear(&ctx, &box_style);
            }
        }

        // 7. Transient toast overlay.
        self.render_toast(&ctx, palette);

        // 8. Sync native WebView2 child HWND.
        let overlay_active = self.popup_menu.is_open()
            || !self.layer_stack.is_empty()
            || self.active_modal.is_some();
        self.sync_native_webview(&ctx, window_title, content_rect, palette, overlay_active);

        let _ = clipboard;
        events
    }

    fn render_header(
        &mut self,
        ui: &mut Ui,
        palette: &TgPalette,
        header_bg: tg_theme::Color,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        let colors = TgThemeColors(palette);
        let contrast = compute_contrast_colors(header_bg);
        let bar_rect = ui.max_rect();
        let back_visible = self.controller.state().back_button_visible;

        ui.horizontal_centered(|ui| {
            ui.add_space(6.0);

            // Left control: Back button (when visible) or Close button.
            if back_visible {
                if header_icon_button(
                    ui,
                    st::separate_panel_back.icon,
                    &colors,
                    contrast,
                    strings::BACK_TOOLTIP,
                )
                .clicked()
                {
                    let act = self.controller.on_back_button_clicked(now);
                    if let MiniAppAction::PostEvent(ev) = act {
                        self.post_host_event(&ev);
                    }
                }
            } else if header_icon_button(
                ui,
                st::separate_panel_close.icon,
                &colors,
                contrast,
                &tr::lng_close(),
            )
            .clicked()
            {
                let _ = self.request_close();
            }

            ui.add_space(4.0);

            // Bot title + verified check badge + `@username` subtitle.
            ui.vertical(|ui| {
                ui.add_space(if self.controller.state().fullscreen {
                    3.0
                } else {
                    6.0
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(
                        RichText::new(&self.bot.title)
                            .font(font_id_from_style(st::separate_panel_title_font))
                            .strong()
                            .color(contrast.text),
                    );
                    if self.bot.verified {
                        let (badge_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_style_icon(
                            ui.painter(),
                            badge_rect,
                            st::dialogs_verified_icon,
                            &colors,
                            None,
                        );
                    }
                });
                if !self.controller.state().fullscreen {
                    ui.label(
                        RichText::new(format!("@{}", self.bot.username))
                            .size(11.5)
                            .color(contrast.muted),
                    );
                }
            });

            // Right controls: Close (when Back is shown on left) + Menu (`...`).
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                if back_visible
                    && header_icon_button(
                        ui,
                        st::separate_panel_close.icon,
                        &colors,
                        contrast,
                        &tr::lng_close(),
                    )
                    .clicked()
                {
                    let _ = self.request_close();
                }

                let menu_resp = header_icon_button(
                    ui,
                    st::separate_panel_menu.icon,
                    &colors,
                    contrast,
                    &tr::lng_bot_menu_button(),
                );
                if menu_resp.clicked() {
                    if self.popup_menu.is_open() {
                        self.popup_menu.close();
                    } else {
                        let anchor = Pos2::new(
                            menu_resp.rect.right() - 210.0,
                            menu_resp.rect.bottom() + 4.0,
                        );
                        let menu_style = PopupMenuStyle::default_popup(&colors);
                        self.popup_menu.open_at(ui.ctx(), anchor, &menu_style);
                    }
                }
            });
        });

        // Subtle 1px divider below header.
        ui.painter().line_segment(
            [
                Pos2::new(bar_rect.min.x, bar_rect.max.y - 0.5),
                Pos2::new(bar_rect.max.x, bar_rect.max.y - 0.5),
            ],
            Stroke::new(1.0, contrast.divider),
        );

        Vec::new()
    }

    fn render_bottom_buttons(
        &mut self,
        ui: &mut Ui,
        palette: &TgPalette,
        bottom_bg: tg_theme::Color,
        now: Instant,
    ) {
        let bar_rect = ui.max_rect();
        let contrast = compute_contrast_colors(bottom_bg);

        // Top 1px separator line.
        ui.painter().line_segment(
            [
                Pos2::new(bar_rect.min.x, bar_rect.min.y + 0.5),
                Pos2::new(bar_rect.max.x, bar_rect.min.y + 0.5),
            ],
            Stroke::new(1.0, contrast.divider),
        );

        let main_st = self.controller.state().main_button.clone();
        let sec_st = self.controller.state().secondary_button.clone();
        let sec_pos = self.controller.state().secondary_position;

        let inner_w = (bar_rect.width() - BUTTON_BAR_PAD_H * 2.0).max(100.0);
        let mut clicked_main = false;
        let mut clicked_secondary = false;

        ui.add_space(BUTTON_BAR_PAD_V);
        ui.horizontal(|ui| {
            ui.add_space(BUTTON_BAR_PAD_H);
            match (main_st.is_visible, sec_st.is_visible) {
                (true, false) => {
                    if paint_mini_app_button(ui, &main_st, inner_w, palette, true).clicked() {
                        clicked_main = true;
                    }
                }
                (false, true) => {
                    if paint_mini_app_button(ui, &sec_st, inner_w, palette, false).clicked() {
                        clicked_secondary = true;
                    }
                }
                (true, true) => match sec_pos {
                    SecondaryButtonPosition::Left => {
                        let half = ((inner_w - BUTTON_GAP) * 0.5).max(40.0);
                        ui.spacing_mut().item_spacing.x = BUTTON_GAP;
                        if paint_mini_app_button(ui, &sec_st, half, palette, false).clicked() {
                            clicked_secondary = true;
                        }
                        if paint_mini_app_button(ui, &main_st, half, palette, true).clicked() {
                            clicked_main = true;
                        }
                    }
                    SecondaryButtonPosition::Right => {
                        let half = ((inner_w - BUTTON_GAP) * 0.5).max(40.0);
                        ui.spacing_mut().item_spacing.x = BUTTON_GAP;
                        if paint_mini_app_button(ui, &main_st, half, palette, true).clicked() {
                            clicked_main = true;
                        }
                        if paint_mini_app_button(ui, &sec_st, half, palette, false).clicked() {
                            clicked_secondary = true;
                        }
                    }
                    SecondaryButtonPosition::Top => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = BUTTON_GAP;
                            if paint_mini_app_button(ui, &sec_st, inner_w, palette, false).clicked()
                            {
                                clicked_secondary = true;
                            }
                            if paint_mini_app_button(ui, &main_st, inner_w, palette, true).clicked()
                            {
                                clicked_main = true;
                            }
                        });
                    }
                    SecondaryButtonPosition::Bottom => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = BUTTON_GAP;
                            if paint_mini_app_button(ui, &main_st, inner_w, palette, true).clicked()
                            {
                                clicked_main = true;
                            }
                            if paint_mini_app_button(ui, &sec_st, inner_w, palette, false).clicked()
                            {
                                clicked_secondary = true;
                            }
                        });
                    }
                },
                (false, false) => {}
            }
        });

        if clicked_main
            && let Some(MiniAppAction::PostEvent(ev)) = self.controller.on_main_button_clicked(now)
        {
            self.post_host_event(&ev);
        }
        if clicked_secondary
            && let Some(MiniAppAction::PostEvent(ev)) =
                self.controller.on_secondary_button_clicked(now)
        {
            self.post_host_event(&ev);
        }
    }

    /// Builds the Bot Mini App header dropdown menu items (`attach_bot_webview.cpp:665-756`).
    #[must_use]
    pub fn build_menu_items(&self) -> Vec<MenuItem> {
        let mut items = Vec::new();
        if self.controller.state().settings_button_visible {
            items.push(
                MenuItem::action("settings", tr::lng_bot_settings()).with_icon(IconKind::Settings),
            );
        }
        items.push(
            MenuItem::action("reload", tr::lng_bot_reload_page()).with_icon(IconKind::Restore),
        );
        items.push(MenuItem::action("share", tr::lng_iv_share()).with_icon(IconKind::Send));
        let fs_label = if self.controller.state().fullscreen {
            strings::EXIT_FULLSCREEN
        } else {
            strings::FULLSCREEN
        };
        items.push(MenuItem::action("toggle_fullscreen", fs_label).with_icon(IconKind::Maximize));
        items.push(MenuItem::action("terms", tr::lng_bot_terms()).with_icon(IconKind::Info));

        if self.bot.in_attach_menu || self.bot.in_main_menu {
            items.push(MenuItem::Separator);
            let remove_label = if self.bot.in_main_menu {
                tr::lng_bot_remove_from_side_menu()
            } else {
                tr::lng_bot_remove_from_menu()
            };
            items.push(
                MenuItem::action("remove_from_menu", remove_label)
                    .with_icon(IconKind::Trash)
                    .attention(),
            );
        }
        items
    }

    fn push_modal_to_layer_stack(
        &mut self,
        ctx: &egui::Context,
        palette: &TgPalette,
        modal: &ActiveMiniAppModal,
    ) {
        let colors = TgThemeColors(palette);
        let style = BoxStyle::default_box(&colors);
        match modal {
            ActiveMiniAppModal::WebAppPopup(args) => {
                let title = if args.title.is_empty() {
                    self.bot.title.clone()
                } else {
                    args.title.clone()
                };
                let mut box_modal = BoxModal::new(BOX_MINI_APP_POPUP, title).width(340.0);
                for btn in &args.buttons {
                    box_modal = box_modal.add_button(popup_button_to_box_button(btn));
                }
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmClose => {
                let box_modal = BoxModal::new(BOX_CONFIRM_CLOSE, tr::lng_bot_close_warning_title())
                    .width(340.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::attention(
                        "close_anyway",
                        tr::lng_bot_close_warning_sure(),
                    ));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmExternalLink(_)
            | ActiveMiniAppModal::ConfirmLocalLink(..)
            | ActiveMiniAppModal::ConfirmExternalApp(_) => {
                let box_modal = BoxModal::new(BOX_CONFIRM_EXT_LINK, tr::lng_open_this_link())
                    .width(360.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::default_btn("open", tr::lng_open_link()));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmRemoveFromMenu => {
                let title = if self.bot.in_main_menu {
                    tr::lng_bot_remove_from_side_menu()
                } else {
                    tr::lng_bot_remove_from_menu()
                };
                let box_modal = BoxModal::new(BOX_CONFIRM_REMOVE, title)
                    .width(340.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::attention("remove", tr::lng_box_remove()));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmWriteAccess => {
                let box_modal =
                    BoxModal::new(BOX_CONFIRM_WRITE_ACCESS, tr::lng_bot_allow_write_title())
                        .width(340.0)
                        .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                        .add_button(BoxButton::default_btn(
                            "allow",
                            tr::lng_bot_allow_write_confirm(),
                        ));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmLocation => {
                let box_modal = BoxModal::new(BOX_CONFIRM_LOCATION, self.bot.title.clone())
                    .width(340.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::default_btn(
                        "allow",
                        tr::lng_bot_allow_permission_confirm(),
                    ));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmPhone => {
                let box_modal = BoxModal::new(BOX_CONFIRM_PHONE, strings::SHARE_PHONE_TITLE)
                    .width(340.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::default_btn(
                        "share",
                        tr::lng_bot_share_phone_confirm(),
                    ));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmDownloadFile(_) => {
                let box_modal = BoxModal::new(BOX_CONFIRM_DOWNLOAD_FILE, "Download File")
                    .fit_content()
                    .width(360.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::default_btn("download", "Download"));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmPreparedMessage(_) => {
                let box_modal =
                    BoxModal::new(BOX_CONFIRM_PREPARED_MESSAGE, "Share Prepared Message")
                        .fit_content()
                        .width(380.0)
                        .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                        .add_button(BoxButton::default_btn("send", "Send"));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ChooseChat(_) => {
                let box_modal = BoxModal::new(BOX_CHOOSE_CHAT, self.bot.title.clone())
                    .fit_content()
                    .width(360.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::default_btn("choose", tr::lng_box_ok()));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmEmojiStatus(..) => {
                let box_modal = BoxModal::new(BOX_EMOJI_STATUS, tr::lng_bot_emoji_status_title())
                    .fit_content()
                    .width(340.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::default_btn(
                        "set",
                        tr::lng_bot_emoji_status_confirm(),
                    ));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ConfirmEmojiStatusAccess => {
                let box_modal = BoxModal::new(BOX_EMOJI_STATUS, self.bot.title.clone())
                    .fit_content()
                    .width(340.0)
                    .add_button(BoxButton::default_btn("cancel", tr::lng_cancel()))
                    .add_button(BoxButton::default_btn(
                        "allow",
                        tr::lng_bot_emoji_status_access_allow(),
                    ));
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::ScanQrUnsupported(args) => {
                let mut box_modal = BoxModal::new(
                    BOX_SCAN_QR_UNSUPPORTED,
                    strings::QR_SCANNER_UNAVAILABLE_TITLE,
                )
                .width(340.0);
                for btn in &args.buttons {
                    box_modal = box_modal.add_button(popup_button_to_box_button(btn));
                }
                self.layer_stack.push(ctx, box_modal, &style);
            }
            ActiveMiniAppModal::RuntimeError(err) => {
                push_runtime_error_box(ctx, &mut self.layer_stack, palette, err, false);
            }
        }
    }

    fn drain_bridge_events(
        &mut self,
        palette: &TgPalette,
        backend: &mut dyn WebViewBackend,
        external: &dyn ExternalOpener,
        clipboard: &dyn ClipboardAccess,
        now: Instant,
    ) -> Vec<AppWebViewEvent> {
        let mut events = Vec::new();
        self.ask_waiting(backend);
        while let Ok(ev) = self.rx_events.try_recv() {
            match ev {
                MiniAppBridgeEvent::UserInteraction(at) => {
                    self.controller.record_user_interaction(at);
                }
                MiniAppBridgeEvent::Message(msg) => {
                    events.extend(
                        self.handle_web_message(&msg, palette, backend, external, clipboard, now),
                    );
                }
                MiniAppBridgeEvent::NavigationStart => {
                    self.loading = true;
                }
                MiniAppBridgeEvent::NavigationDone(_ok) => {
                    self.loading = false;
                    self.send_viewport();
                }
                MiniAppBridgeEvent::DomFullscreenChanged(fs) => {
                    let event = if fs {
                        tg_webview::MiniAppEvent::WebAppRequestFullscreen
                    } else {
                        tg_webview::MiniAppEvent::WebAppExitFullscreen
                    };
                    let actions = self.controller.handle_event(event, palette, now);
                    events.extend(self.handle_actions(actions, backend, external, clipboard, now));
                }
                MiniAppBridgeEvent::LocalUri(uri) => {
                    let wallet = backend.old_wallet_bot();
                    events.extend(self.open_local_link(uri, false, &wallet, now));
                }
                // The view lets only a click through (`IsUserInitiated`), and it opens in the
                // browser as it is (`setNavigationPolicyHandler`).
                MiniAppBridgeEvent::NewWindow(url) => {
                    let _ = external.open_url(&url);
                    events.push(AppWebViewEvent::OpenExternalUrl { url });
                }
                MiniAppBridgeEvent::ExternalApp(url) => {
                    if !self.launch.bot.is_game
                        && tg_platform::url_policy::validate_external_app_url(&url).is_ok()
                        && !self.asks_about_a_link()
                    {
                        self.enqueue_modal(ActiveMiniAppModal::ConfirmExternalApp(url));
                    }
                }
                MiniAppBridgeEvent::ProcessFailed => {
                    if let Some(wv) = self.webview.take() {
                        wv.close();
                    }
                    let err = RuntimeErrorKind::ProcessCrashed;
                    self.runtime_error = Some(err.clone()); // local error: a kind, the page puts it into words
                    self.enqueue_modal(ActiveMiniAppModal::RuntimeError(err));
                }
            }
        }
        events
    }

    fn sync_native_webview(
        &mut self,
        ctx: &egui::Context,
        window_title: &str,
        content_rect: Rect,
        palette: &TgPalette,
        overlay_active: bool,
    ) {
        if self.runtime_error.is_some() {
            return;
        }

        if !self.webview_init_attempted && self.viewport_frames >= 2 {
            self.try_attach_webview(ctx, window_title, content_rect, palette);
        }

        let Some(wv) = &self.webview else {
            return;
        };

        if overlay_active != self.webview_hidden_for_overlay {
            let _ = wv.set_visible(!overlay_active);
            self.webview_hidden_for_overlay = overlay_active;
        }

        if let Some(bounds) = self.compute_physical_bounds(ctx, content_rect)
            && self.last_bounds != Some(bounds)
        {
            let _ = wv.set_bounds(bounds);
            self.last_bounds = Some(bounds);
            let logical_h = (content_rect.height().round() as i32).max(1);
            if self.last_viewport_height != Some(logical_h) {
                self.last_viewport_height = Some(logical_h);
                self.send_viewport();
            }
        }
    }

    /// Locates the Win32 `HWND` for this Mini App viewport and embeds WebView2.
    pub fn try_attach_webview(
        &mut self,
        ctx: &egui::Context,
        window_title: &str,
        content_rect: Rect,
        palette: &TgPalette,
    ) {
        self.webview_init_attempted = true;

        let avail = availability();
        if let Some(err) = RuntimeErrorKind::from_availability(&avail) {
            self.runtime_error = Some(err.clone()); // local error: a kind, the page puts it into words
            self.enqueue_modal(ActiveMiniAppModal::RuntimeError(err));
            return;
        }

        let Some(hwnd) = find_thread_window_by_title(window_title) else {
            self.webview_init_attempted = false;
            return;
        };
        self.attached_hwnd = Some(hwnd);
        self.taken_window = Some(TakenWindow::new(hwnd));

        let Some(raw_handle) = win32_raw_handle(hwnd) else {
            let err = RuntimeErrorKind::InitFailed {
                details: strings::PARENT_HANDLE_UNAVAILABLE.to_owned(),
            };
            self.runtime_error = Some(err.clone()); // local error: a kind, the page puts it into words
            self.enqueue_modal(ActiveMiniAppModal::RuntimeError(err));
            return;
        };

        let bounds = self
            .compute_physical_bounds(ctx, content_rect)
            .unwrap_or_else(|| WebViewBounds::new(0, 48, 420, 632));

        let tx_msg = self.tx_events.clone();
        let tx_int = self.tx_events.clone();
        let tx_start = self.tx_events.clone();
        let tx_done = self.tx_events.clone();
        let tx_fs = self.tx_events.clone();
        let tx_nav = self.tx_events.clone();
        let tx_fail = self.tx_events.clone();
        let tx_new = self.tx_events.clone();
        let tx_app = self.tx_events.clone();
        let ctx_new = ctx.clone();
        let ctx_app = ctx.clone();
        let ctx_msg = ctx.clone();
        let ctx_done = ctx.clone();
        let ctx_fs = ctx.clone();
        let ctx_nav = ctx.clone();
        let ctx_fail = ctx.clone();

        let user_data_path = self.webview_user_data_dir();
        let config = WebViewConfig {
            opaque_bg: palette.window_bg,
            user_data_path: Some(user_data_path),
            debug: cfg!(debug_assertions),
            initial_bounds: Some(bounds),
            custom_scheme: DEFAULT_CUSTOM_SCHEME.to_owned(),
            scheme_router: self.launch.local_routes.clone(),
            callbacks: WebViewCallbacks {
                on_message: Some(Arc::new(move |msg| {
                    let _ = tx_msg.send(MiniAppBridgeEvent::Message(msg));
                    ctx_msg.request_repaint();
                })),
                on_interaction: Some(Arc::new(move || {
                    let _ = tx_int.send(MiniAppBridgeEvent::UserInteraction(Instant::now()));
                })),
                on_navigation_policy: Some(Arc::new(move |uri, _new_window| {
                    if is_local_telegram_uri(uri) {
                        let _ = tx_nav.send(MiniAppBridgeEvent::LocalUri(uri.to_owned()));
                        ctx_nav.request_repaint();
                        false
                    } else {
                        true
                    }
                })),
                on_navigation_start: Some(Arc::new(move || {
                    let _ = tx_start.send(MiniAppBridgeEvent::NavigationStart);
                })),
                on_navigation_done: Some(Arc::new(move |ok| {
                    let _ = tx_done.send(MiniAppBridgeEvent::NavigationDone(ok));
                    ctx_done.request_repaint();
                })),
                on_fullscreen_changed: Some(Arc::new(move |fs| {
                    let _ = tx_fs.send(MiniAppBridgeEvent::DomFullscreenChanged(fs));
                    ctx_fs.request_repaint();
                })),
                on_external_link: Some(Arc::new(move |url| {
                    let _ = tx_new.send(MiniAppBridgeEvent::NewWindow(url.to_owned()));
                    ctx_new.request_repaint();
                })),
                on_external_scheme: Some(Arc::new(move |url| {
                    let _ = tx_app.send(MiniAppBridgeEvent::ExternalApp(url.to_owned()));
                    ctx_app.request_repaint();
                })),
                on_process_failed: Some(Arc::new(move || {
                    let _ = tx_fail.send(MiniAppBridgeEvent::ProcessFailed);
                    ctx_fail.request_repaint();
                })),
                ..WebViewCallbacks::default()
            },
            ..WebViewConfig::default()
        };

        match WebView::create_from_raw(Some(raw_handle), config) {
            Ok(wv) => {
                let _ = wv.install_mini_app_bridge();
                let params = build_webview_theme_params(palette);
                let _ = wv.update_theme(&params);
                let _ = wv.navigate(&self.launch.url);
                let _ = wv.post_host_event(
                    &HostEvent::ThemeChanged(ThemeChangedPayload::from_palette(palette)),
                    None,
                );
                self.last_bounds = Some(bounds);
                self.last_viewport_height = Some((content_rect.height().round() as i32).max(1));
                self.webview = Some(wv);
            }
            Err(err) => {
                let kind = RuntimeErrorKind::from_webview_error(&err);
                self.runtime_error = Some(kind.clone());
                self.enqueue_modal(ActiveMiniAppModal::RuntimeError(kind));
            }
        }
    }

    fn compute_physical_bounds(
        &self,
        ctx: &egui::Context,
        content_rect: Rect,
    ) -> Option<WebViewBounds> {
        let ppp = ctx.pixels_per_point();
        let left_px = (content_rect.min.x * ppp).round() as i32;
        let top_px = (content_rect.min.y * ppp).round() as i32;
        let bottom_px = (self.bottom_bar_height() * ppp).round() as i32;
        let (w_px, h_px) = if let Some(hwnd) = self.attached_hwnd
            && let Some((cw, ch)) = client_size_for_hwnd(hwnd)
        {
            ((cw - left_px).max(1), (ch - top_px - bottom_px).max(1))
        } else {
            (
                (content_rect.width() * ppp).round().max(1.0) as i32,
                (content_rect.height() * ppp).round().max(1.0) as i32,
            )
        };
        Some(WebViewBounds::new(left_px, top_px, w_px, h_px))
    }

    fn render_toast(&mut self, ctx: &egui::Context, palette: &TgPalette) {
        let Some((msg, shown_at)) = &self.toast else {
            return;
        };
        if shown_at.elapsed() >= TOAST_DURATION {
            self.toast = None;
            return;
        }
        egui::Area::new(Id::unique("tg_mini_app_toast"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -76.0))
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(color_to_egui(palette.toast_bg))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(msg)
                                .size(12.5)
                                .color(color_to_egui(palette.toast_fg)),
                        );
                    });
            });
    }
}

/// Default WebView2 user-data root inside the application's working directory
/// (`<working_dir>/tdata/webview_profiles`), never `%TEMP%`.
#[must_use]
pub fn default_webview_data_root() -> PathBuf {
    let resolved = tg_core::launcher::resolve_working_dir(
        &tg_core::launcher::ParsedArgs::default(),
        &tg_core::launcher::WorkDirEnv::from_process(),
    );
    resolved.path.join("tdata").join("webview_profiles")
}

/// Sanitizes a bot-supplied file name (`web_app_request_file_download`) with the shared
/// [`tg_platform::file_safety::sanitize_filename`]: last path component only, no drive prefix,
/// illegal Windows or control characters, BiDi overrides (`U+202E`), trailing dots/spaces,
/// `.lnk`/`.scf`, or reserved DOS device names (including `"CON .txt"`).
#[must_use]
pub fn sanitize_bot_download_filename(raw: &str) -> String {
    tg_platform::file_safety::sanitize_filename(raw)
}

/// Resolves a safe, non-overwriting destination path strictly inside `downloads_dir` for a
/// bot-supplied `raw_file_name`, generating `"name (1).ext"` style unique names if a file
/// already exists.
pub fn resolve_safe_bot_download_path(
    downloads_dir: &Path,
    raw_file_name: &str,
) -> Result<PathBuf, String> {
    free_bot_download_path(downloads_dir, raw_file_name, &[])
}

fn free_bot_download_path(
    downloads_dir: &Path,
    raw_file_name: &str,
    taken: &[PathBuf],
) -> Result<PathBuf, String> {
    let is_free = |path: &PathBuf| !path.exists() && !taken.contains(path);
    let safe_name = sanitize_bot_download_filename(raw_file_name);
    let mut comps = Path::new(&safe_name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => {
            return Err(format!(
                "sanitized download filename '{safe_name}' is not a single normal path component"
            ));
        }
    }

    let candidate = downloads_dir.join(&safe_name);
    if candidate.parent() != Some(downloads_dir) {
        return Err("resolved download path escaped downloads directory".to_owned());
    }
    if is_free(&candidate) {
        return Ok(candidate);
    }

    let (stem, ext) = match safe_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (safe_name.as_str(), None),
    };
    for idx in 1_u32..=10_000 {
        let numbered = match ext {
            Some(e) => format!("{stem} ({idx}).{e}"),
            None => format!("{stem} ({idx})"),
        };
        let next = downloads_dir.join(&numbered);
        if next.parent() == Some(downloads_dir) && is_free(&next) {
            return Ok(next);
        }
    }
    Err("could not allocate unique download filename".to_owned())
}

/// Returns `true` if `uri` is a local Telegram/TON link that should be handed off to the app.
#[must_use]
pub fn is_local_telegram_uri(uri: &str) -> bool {
    let lower = uri.trim().to_ascii_lowercase();
    lower.starts_with("tg://")
        || lower.starts_with("ton://")
        || lower.starts_with("tonsite://")
        || lower.starts_with("https://t.me/")
        || lower.starts_with("http://t.me/")
}

fn popup_button_to_box_button(btn: &PopupButton) -> BoxButton {
    let label = if !btn.text.trim().is_empty() {
        btn.text.clone()
    } else {
        match btn.button_type {
            PopupButtonType::Ok => tr::lng_box_ok(),
            PopupButtonType::Close => tr::lng_close(),
            PopupButtonType::Cancel => tr::lng_cancel(),
            PopupButtonType::Default | PopupButtonType::Destructive => tr::lng_box_ok(),
        }
    };
    let kind = if btn.button_type == PopupButtonType::Destructive {
        BoxButtonKind::Attention
    } else {
        BoxButtonKind::Default
    };
    BoxButton {
        id: btn.id.clone(),
        label,
        kind,
    }
}

/// The error a page is told (`MTP::Error::type`).
/// The end of a question about a permission: an error or a "no" of the server is told.
fn told_yes(
    site: &str,
    answer: Result<bool, WebViewBackendError>,
) -> Result<Option<String>, String> {
    match answer {
        Ok(true) => Ok(None),
        Ok(false) => Err(user_error::no_answer_text()),
        Err(err) => Err(user_error::refused_text(site, &err.to_string())),
    }
}

fn error_code(err: &tg_app_core::webview::backend::WebViewBackendError) -> String {
    if err.code.is_empty() {
        "UNKNOWN_ERROR".to_owned()
    } else {
        err.code.clone()
    }
}

fn render_mini_app_modal_body(
    ui: &mut Ui,
    palette: &TgPalette,
    modal: &ActiveMiniAppModal,
    bot_title: &str,
    bot_in_main_menu: bool,
) -> bool {
    let colors = TgThemeColors(palette);
    let text_fg = colors.color("boxTextFg");
    match modal {
        ActiveMiniAppModal::WebAppPopup(args) => {
            ui.label(RichText::new(&args.text).size(14.0).color(text_fg));
            false
        }
        ActiveMiniAppModal::ScanQrUnsupported(_) => {
            ui.label(
                RichText::new(tr::lng_bot_no_scan_qr())
                    .size(14.0)
                    .color(text_fg),
            );
            false
        }
        ActiveMiniAppModal::ConfirmClose => {
            ui.label(
                RichText::new(tr::lng_bot_close_warning())
                    .size(14.0)
                    .color(text_fg),
            );
            false
        }
        ActiveMiniAppModal::ConfirmExternalLink(OpenLinkParams { url, .. })
        | ActiveMiniAppModal::ConfirmLocalLink(url, _)
        | ActiveMiniAppModal::ConfirmExternalApp(url) => {
            ui.label(
                RichText::new(strings::CONFIRM_EXTERNAL_LINK_BODY)
                    .size(14.0)
                    .color(text_fg),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(url.as_str())
                    .size(12.5)
                    .color(colors.color("windowActiveTextFg")),
            );
            false
        }
        ActiveMiniAppModal::ConfirmRemoveFromMenu => {
            let body = if bot_in_main_menu {
                tr::lng_bot_remove_from_side_menu_sure(bot_title)
            } else {
                tr::lng_bot_remove_from_menu_sure(bot_title)
            };
            ui.label(RichText::new(body).size(14.0).color(text_fg));
            false
        }
        ActiveMiniAppModal::ConfirmWriteAccess => {
            ui.label(
                RichText::new(tr::lng_bot_allow_write())
                    .size(14.0)
                    .color(text_fg),
            );
            false
        }
        ActiveMiniAppModal::ConfirmLocation => {
            ui.label(
                RichText::new(tr::lng_bot_allow_location())
                    .size(14.0)
                    .color(text_fg),
            );
            false
        }
        ActiveMiniAppModal::ConfirmPhone => {
            ui.label(
                RichText::new(tr::lng_bot_share_phone())
                    .size(14.0)
                    .color(text_fg),
            );
            false
        }
        ActiveMiniAppModal::ConfirmEmojiStatus(..) => {
            let text = tr::lng_bot_emoji_status_text(bot_title);
            ui.label(RichText::new(text).size(14.0).color(text_fg));
            false
        }
        ActiveMiniAppModal::ConfirmEmojiStatusAccess => {
            // The text marks two words as bold.
            let text = tr::lng_bot_emoji_status_access_text(bot_title, bot_title).replace("**", "");
            ui.label(RichText::new(text).size(14.0).color(text_fg));
            false
        }
        ActiveMiniAppModal::ConfirmDownloadFile(prompt) => {
            render_download_file_confirm_body(ui, palette, prompt);
            false
        }
        ActiveMiniAppModal::ChooseChat(_) => false,
        ActiveMiniAppModal::ConfirmPreparedMessage(prompt) => {
            let _ = render_prepared_message_confirm_body(ui, palette, prompt);
            false
        }
        ActiveMiniAppModal::RuntimeError(err) => render_runtime_error_body(ui, palette, err, None),
    }
}

fn header_icon_button(
    ui: &mut Ui,
    icon: StyleIcon,
    colors: &TgThemeColors<'_>,
    contrast: crate::webview::theme::ContrastColors,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .circle_filled(rect.center(), 17.0, contrast.control_hover);
    }
    paint_style_icon(ui.painter(), rect, icon, colors, Some(contrast.control));
    resp.on_hover_text(tooltip)
}

fn paint_mini_app_button(
    ui: &mut Ui,
    state: &MiniAppButtonState,
    width: f32,
    palette: &TgPalette,
    is_main: bool,
) -> egui::Response {
    let bg_tg = state.color.unwrap_or(if is_main {
        palette.window_bg_active
    } else {
        palette.window_bg_over
    });
    let fg_tg = state.text_color.unwrap_or(if is_main {
        palette.window_fg_active
    } else {
        palette.window_active_text_fg
    });
    let hover_tg = resolve_ripple_color(bg_tg);

    let sense = if state.is_active {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, BUTTON_ROW_HEIGHT), sense);
    if state.is_active && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let bg = if !state.is_active {
        color_to_egui(bg_tg).gamma_multiply(0.55)
    } else if resp.hovered() || resp.is_pointer_button_down_on() {
        color_to_egui(hover_tg)
    } else {
        color_to_egui(bg_tg)
    };
    let fg = if state.is_active {
        color_to_egui(fg_tg)
    } else {
        color_to_egui(fg_tg).gamma_multiply(0.75)
    };

    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        &state.text,
        FontId::proportional(14.0),
        fg,
    );

    if state.is_progress_visible {
        let colors = TgThemeColors(palette);
        let mut rad_st = InfiniteRadialAnimationStyle::box_loading(&colors);
        rad_st.color = fg;
        let spin_rect = Rect::from_center_size(
            Pos2::new(rect.max.x - 22.0, rect.center().y),
            Vec2::splat(18.0),
        );
        InfiniteRadialAnimation::new(rad_st).paint(ui.ctx(), ui.painter(), spin_rect);
    }

    resp
}

/// Paints the circle of something that is still loading.
pub(super) fn paint_turning(
    ctx: &egui::Context,
    painter: &egui::Painter,
    center: Pos2,
    color: egui::Color32,
) {
    let palette = TgPalette::default();
    let mut style = InfiniteRadialAnimationStyle::box_loading(&TgThemeColors(&palette));
    style.color = color;
    let size = Vec2::new(style.size.width, style.size.height);
    let circle = Rect::from_center_size(center, size);
    InfiniteRadialAnimation::new(style).paint(ctx, painter, circle);
}

/// Returns a process-unique folder name for a throwaway WebView2 profile.
fn next_ephemeral_profile_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("p{}_{n}_{nanos}", std::process::id())
}
