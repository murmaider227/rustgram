//! Live application host (`LiveAppHost`) driving real `tg-session` lifecycle in `egui`:
//! credential validation (`RUSTGRAM_API_ID`/`RUSTGRAM_API_HASH`), `tdata` passcode unlock,
//! session resume, real `IntroWidget::with_rpc_client` over `MtprotoRpc`, and the unified
//! desktop workspace ([`LiveActiveWorkspace`]) powered by [`WindowController`].
//!
//! Port origin: `Telegram/SourceFiles/core/application.cpp`,
//! `Telegram/SourceFiles/main/main_domain.cpp`, and `Telegram/SourceFiles/window/window_controller.cpp`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{
    Align, CentralPanel, CornerRadius, Frame, Id, Key, Layout, Modifiers, Order, Pos2, Rect,
    RichText, Sense, Stroke, Ui, UiBuilder, Vec2,
};
use tg_api::{ApiCredentials, LoginStep};
use tg_app_core::core_types::startup_types::StartupPrefs;
use tg_core::domain::Environment;
use tg_core::{CoreSettings, GlobalConfig};
use tg_data::UserId;
use tg_session::{
    AccountManager, ENV_API_HASH, ENV_API_ID, LogoutReason, SessionEvent, SessionRuntime,
    SessionRuntimeConfig, StoredSessionSettings, WorkingDirOpenOptions, load_api_credentials,
    load_api_credentials_from_vars,
};
use tg_stories::StoriesStore;
use tg_ui::theme::ThemeManager;
use tracing::{info, warn};

use crate::business::BusinessScreenHost;
use crate::calls::AppCallsHost;
use crate::chat_helpers::{ChatHelpersEvent, TabbedPanel};
use crate::core_types::erased_rpc::ErasedRpcClient;
use crate::history::inline_media::default_hardware_audio_enabled;
use crate::intro::{IntroAction, IntroWidget};
use crate::live::bridge::RuntimeBridgedRpc;
use crate::live::convert::now_unix_i32;
use crate::live::multi_account::{MultiAccountFrameAction, MultiAccountWorkspaceHost};
use crate::live::session::{LiveSession, start_mtproto_erased_on};
use crate::live::settings_sync::{
    core_window_position_to_shell, persist_all_settings_to_tdata, shell_window_position_to_core,
};
use crate::media::VideoStreamDescriptor;
use crate::notifications::AppNotifyTrayHost;
use crate::notifications::settings::NotifySettingsStore;
use crate::payments::PaymentsScreenHost;
use crate::session_api::AppSession;
use crate::settings::boxes::{BoxButton, Pressed, confirm_box};
use crate::settings::local_passcode::{
    AutoLockController, LocalPasscodeCommand, PasscodeProof, PasscodeVerifierFn,
};
use crate::stand_in::backend::Backend;
use crate::stand_in::settings::{ShellSettings, WindowPosition};
use crate::stand_in::strings::TgLangStrings;
use crate::stand_in::theme::Palette;
use crate::stand_in::types::{
    AuthUser, CodeSentInfo, CodeVerifyOutcome, ConnectionStatus, DialogEntry, FilterId,
    FolderFilter, MessageItem, PeerId, PeerSummary,
};
use crate::startup::updater::UpdateSnapshot;
use crate::stories::AppStoriesHost;
use crate::stories::backend::StoriesBackend;
use crate::webview::AppWebViewHost;
use crate::webview::backend::{
    ClipboardAccess, ExternalOpener, PlatformExternalOpener, WebViewRequest,
};
use crate::webview::platform_win::PlatformClipboard;
use crate::webview::theme::build_webview_theme_params;
use crate::window::controller::{RootScreen, WebViewHostRequest, WindowController};
use crate::window::lock_widgets::{PasscodeLockAction, PasscodeLockWidget};

/// What the page before the first window says when the accounts cannot be used.
const NOT_OPENED: &str = "The saved accounts could not be opened.";
const NOT_SAVED: &str = "The account could not be saved on this computer. Log in again.";
const NO_FOLDER: &str = "The folder of the accounts could not be opened. Is there free space, and may Rustgram write there?";

/// How long the end of the program waits for changes that are still being sent.
const SAVES_WAIT: Duration = Duration::from_millis(1500);
/// How long it waits for an account that is logging out: both steps of that have a time limit.
const LOGOUT_WAIT: Duration = tg_session::account::DEFAULT_LOGOUT_TIMEOUT
    .saturating_add(tg_session::account::DEFAULT_DESTROY_KEYS_TIMEOUT)
    .saturating_add(Duration::from_secs(1));

/// High-level state discriminant of [`LiveAppHost`] (inspectable in tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveHostState {
    /// `RUSTGRAM_API_ID` or `RUSTGRAM_API_HASH` is missing or invalid.
    MissingCredentials,
    /// Opening `tdata` or initializing the Tokio runtime failed.
    BootstrapError,
    /// `tdata` is protected by a local passcode that must be entered first.
    PasscodeRequired,
    /// Showing the real `IntroWidget` login flow over `MtprotoRpc`.
    Intro,
    /// Authenticated multi-column workspace backed by [`LiveSession`].
    Active,
    /// The server is told that an account logs out.
    LoggingOut,
}

/// Minimal `Backend` shim passed to `IntroWidget::show` while unauthenticated in live mode.
///
/// `IntroWidget` itself drives all real auth RPCs through its `RpcClient` (`RuntimeBridgedRpc<MtprotoRpc>`).
struct IntroStatusShim {
    connection_status: ConnectionStatus,
    proxy_enabled: bool,
}

impl Default for IntroStatusShim {
    fn default() -> Self {
        Self {
            connection_status: ConnectionStatus::Connected,
            proxy_enabled: false,
        }
    }
}

impl Backend for IntroStatusShim {
    fn current_user(&self) -> Option<&AuthUser> {
        None
    }
    fn send_login_code(&mut self, _phone: &str) -> Result<CodeSentInfo, String> {
        Err("This is not available.".to_owned())
    }
    fn verify_login_code(&mut self, _code: &str) -> Result<CodeVerifyOutcome, String> {
        Err("This is not available.".to_owned())
    }
    fn verify_cloud_password(&mut self, _password: &str) -> Result<AuthUser, String> {
        Err("This is not available.".to_owned())
    }
    fn logout(&mut self) {}
    fn folders(&self) -> Vec<FolderFilter> {
        Vec::new()
    }
    fn dialogs(&self, _folder: FilterId, _query: &str) -> Vec<DialogEntry> {
        Vec::new()
    }
    fn peer_summary(&self, _peer_id: PeerId) -> Option<PeerSummary> {
        None
    }
    fn history_slice(&self, _peer_id: PeerId) -> Vec<MessageItem> {
        Vec::new()
    }
    fn send_message(&mut self, _peer_id: PeerId, _text: &str) -> Result<MessageItem, String> {
        Err("Not signed in.".to_owned())
    }
    fn mark_read(&mut self, _peer_id: PeerId) {}
    fn toggle_mute(&mut self, _peer_id: PeerId) -> bool {
        false
    }
    fn connection_status(&self) -> ConnectionStatus {
        self.connection_status
    }
    fn proxy_enabled(&self) -> bool {
        self.proxy_enabled
    }
    fn set_connection_status(&mut self, status: ConnectionStatus) {
        self.connection_status = status;
    }
    fn set_proxy_enabled(&mut self, enabled: bool) {
        self.proxy_enabled = enabled;
    }
    fn retry_connection(&mut self) {}
}

struct NoopExternalOpener;

impl ExternalOpener for NoopExternalOpener {
    fn open_url(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
}

struct NoopClipboard;

impl ClipboardAccess for NoopClipboard {
    fn read_text(&self) -> Option<String> {
        None
    }

    fn write_text(&self, _text: &str) -> bool {
        true
    }
}

/// Complete live-mode desktop workspace hosting the shared [`WindowController`],
/// [`AppCallsHost`], [`AppStoriesHost`], [`AppNotifyTrayHost`], [`AppWebViewHost`],
/// and live Business / Payments overlays over one [`LiveSession`].
///
/// Generic over `C: RpcClient` so integration tests can drive the exact same active
/// workspace over an in-process fake RPC client without touching the network.
pub struct LiveActiveWorkspace {
    controller: WindowController,
    live_session: LiveSession,
    /// When the colours of names were asked for (`Api::PeerColors`).
    colors_asked: Option<std::time::Instant>,
    applied_theme_gen: u64,
    calls_host: AppCallsHost,
    stories_host: AppStoriesHost,
    notify_tray: Option<AppNotifyTrayHost>,
    webview_host: AppWebViewHost,
    business_host: Option<BusinessScreenHost>,
    business_open: bool,
    payments_host: Option<PaymentsScreenHost>,
    payments_open: bool,
    /// The emoji panel over the text of a gift.
    gift_emoji: GiftEmoji,
    platform_overlays_enabled: bool,
    web_proxy_carrier: crate::live::web_proxy_carrier::WebProxyCarrierHost,
    /// Stories lists loading on a background thread (see [`spawn_stories_bootstrap`]).
    pending_stories: Option<std::sync::mpsc::Receiver<StoriesStore>>,
    /// A link to a story that waits for them.
    story_link: Option<(tg_data::PeerId, Option<i32>)>,
    /// What the server says about the live story with this call.
    live_story_info: Option<(i64, std::sync::mpsc::Receiver<LiveStoryInfo>)>,
}

type LiveStoryInfo = Result<crate::live::dice_pack::ResolvedVideoStreamInfo, String>;

/// Loads the stories lists (`stories.getAllStories` and read states) on a background thread, the
/// way tdesktop's `Data::Stories` preloads them asynchronously: those requests take hundreds of
/// milliseconds and used to block building the workspace before the first frame. Returns `None`
/// when the thread cannot be spawned, and the caller then loads them in place.
fn spawn_stories_bootstrap(
    live_session: &LiveSession,
    self_story_peer: tg_data::PeerId,
    egui_ctx: Option<&egui::Context>,
) -> Option<std::sync::mpsc::Receiver<StoriesStore>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut session = live_session.clone();
    let ctx = egui_ctx.cloned();
    std::thread::Builder::new()
        .name("stories-bootstrap".to_owned())
        .spawn(move || {
            let mut store = StoriesStore::new(self_story_peer);
            let now = StoriesBackend::server_now(&session);
            session.bootstrap_stories_store(&mut store, now);
            let _ = tx.send(store);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        })
        .ok()
        .map(|_| rx)
}

/// The emoji panel over the text of a gift, while it was opened.
#[derive(Default)]
struct GiftEmoji {
    panel: Option<TabbedPanel>,
    cache: tg_emoji::EmojiTextureCache,
}

impl LiveActiveWorkspace {
    /// Builds a full live desktop workspace wired to `live_session`, including tray/notifications,
    /// calls host, stories host, webview host, and live overlay screens.
    #[must_use]
    pub fn new(
        live_session: LiveSession,
        settings: ShellSettings,
        settings_path: PathBuf,
        egui_ctx: Option<&egui::Context>,
    ) -> Self {
        Self::new_internal(live_session, settings, settings_path, egui_ctx, true)
    }

    /// Builds a full live desktop workspace without creating an individual OS tray icon
    /// (used by [`MultiAccountWorkspaceHost`], which owns a single shared tray & notification host
    /// across all running accounts).
    #[must_use]
    pub fn new_without_tray(
        live_session: LiveSession,
        settings: ShellSettings,
        settings_path: PathBuf,
        egui_ctx: Option<&egui::Context>,
    ) -> Self {
        Self::new_internal(live_session, settings, settings_path, egui_ctx, false)
    }

    fn new_internal(
        mut live_session: LiveSession,
        settings: ShellSettings,
        settings_path: PathBuf,
        egui_ctx: Option<&egui::Context>,
        with_tray: bool,
    ) -> Self {
        if let Some(ctx) = egui_ctx {
            live_session.set_egui_ctx(ctx.clone());
        }
        let enable_hw_audio = default_hardware_audio_enabled();
        let calls_host =
            AppCallsHost::with_backend(live_session.create_calls_backend(), enable_hw_audio)
                .with_demo_shortcuts(false);

        let self_story_peer = StoriesBackend::self_peer_id(&live_session);
        let mut stories_store = StoriesStore::new(self_story_peer);
        let pending_stories = spawn_stories_bootstrap(&live_session, self_story_peer, egui_ctx);
        if pending_stories.is_none() {
            let now = StoriesBackend::server_now(&live_session);
            live_session.bootstrap_stories_store(&mut stories_store, now);
        }
        let stories_host =
            AppStoriesHost::with_backend(stories_store, live_session.create_stories_backend());

        let notify_tray = with_tray.then(|| {
            AppNotifyTrayHost::with_backend(
                live_session.create_notify_backend(),
                NotifySettingsStore::default(),
                Box::new(|_| {}),
            )
        });
        let webview_host = AppWebViewHost::with_dependencies(
            live_session.create_webview_backend(),
            Box::new(PlatformExternalOpener),
            Box::new(PlatformClipboard),
        );

        let live_session_clone = live_session.clone();
        let mut controller = WindowController::with_session(live_session, settings, settings_path);
        controller.set_file_sources(Some(std::sync::Arc::new(super::system_files::SystemFiles)));
        if let Some(ctx) = egui_ctx {
            controller.theme_manager_mut().apply_to_egui(ctx);
            if with_tray {
                crate::live::export::install_live_export_hooks(
                    ctx,
                    controller.theme_mode(),
                    &live_session_clone,
                );
                crate::live::themes::install_live_themes_hooks(ctx, &live_session_clone);
            }
        }
        let applied_theme_gen = controller.theme_generation();

        Self {
            controller,
            live_session: live_session_clone,
            applied_theme_gen,
            colors_asked: None,
            calls_host,
            stories_host,
            notify_tray,
            webview_host,
            business_host: None,
            business_open: false,
            payments_host: None,
            payments_open: false,
            gift_emoji: GiftEmoji::default(),
            platform_overlays_enabled: true,
            web_proxy_carrier: crate::live::web_proxy_carrier::WebProxyCarrierHost::new(),
            pending_stories,
            story_link: None,
            live_story_info: None,
        }
    }

    /// Builds a deterministic headless live workspace for tests (no OS tray icon, no hardware
    /// audio streams, no OS external browser launch).
    #[must_use]
    pub fn new_headless(
        mut live_session: LiveSession,
        settings: ShellSettings,
        settings_path: PathBuf,
        bootstrap_stories: bool,
    ) -> Self {
        let calls_host = AppCallsHost::with_backend(live_session.create_calls_backend(), false)
            .with_demo_shortcuts(false);

        let self_story_peer = StoriesBackend::self_peer_id(&live_session);
        let mut stories_store = StoriesStore::new(self_story_peer);
        if bootstrap_stories {
            let now = StoriesBackend::server_now(&live_session);
            live_session.bootstrap_stories_store(&mut stories_store, now);
        } else {
            live_session.attach_stories_updates_listener();
        }
        let stories_host =
            AppStoriesHost::with_backend(stories_store, live_session.create_stories_backend());

        let webview_host = AppWebViewHost::with_dependencies(
            live_session.create_webview_backend(),
            Box::new(NoopExternalOpener),
            Box::new(NoopClipboard),
        );

        let live_session_clone = live_session.clone();
        let controller = WindowController::with_session(live_session, settings, settings_path);
        Self {
            controller,
            live_session: live_session_clone,
            applied_theme_gen: u64::MAX,
            colors_asked: None,
            calls_host,
            stories_host,
            notify_tray: None,
            webview_host,
            business_host: None,
            business_open: false,
            payments_host: None,
            payments_open: false,
            gift_emoji: GiftEmoji::default(),
            platform_overlays_enabled: false,
            web_proxy_carrier: crate::live::web_proxy_carrier::WebProxyCarrierHost::new(),
            pending_stories: None,
            story_link: None,
            live_story_info: None,
        }
    }

    /// Returns a shared reference to the inner [`WindowController`].
    #[must_use]
    pub const fn controller(&self) -> &WindowController {
        &self.controller
    }

    /// Connects profile data directories (`iv_cache`, `video_drafts`, `exports`) and native file
    /// dialog wiring to this workspace's [`AppWebViewHost`] and [`WindowController`].
    pub fn apply_profile_data_paths(&mut self, working_dir: &std::path::Path) {
        let _ = crate::startup::apply_profile_data_paths_native(
            working_dir,
            &mut self.webview_host,
            &mut self.controller,
        );
        self.stories_host.keep_drafts_in(working_dir);
    }

    /// Returns a shared reference to the underlying [`LiveSession`].
    #[must_use]
    pub const fn live_session(&self) -> &LiveSession {
        &self.live_session
    }

    /// Returns a mutable reference to the underlying [`LiveSession`].
    pub fn live_session_mut(&mut self) -> &mut LiveSession {
        &mut self.live_session
    }

    /// Returns a mutable reference to the inner [`WindowController`].
    pub fn controller_mut(&mut self) -> &mut WindowController {
        &mut self.controller
    }

    /// Returns a shared reference to the live [`AppCallsHost`].
    #[must_use]
    pub const fn calls_host(&self) -> &AppCallsHost {
        &self.calls_host
    }

    /// A call of any account begins or ends: what sounds waits for its end.
    pub fn set_in_call(&mut self, in_call: bool) {
        self.controller.set_in_call(in_call);
        self.stories_host.set_in_call(in_call);
    }

    /// Returns a mutable reference to the live [`AppCallsHost`].
    pub fn calls_host_mut(&mut self) -> &mut AppCallsHost {
        &mut self.calls_host
    }

    /// Returns a shared reference to the live [`AppStoriesHost`].
    #[must_use]
    pub const fn stories_host(&self) -> &AppStoriesHost {
        &self.stories_host
    }

    /// Returns a mutable reference to the live [`AppStoriesHost`].
    pub fn stories_host_mut(&mut self) -> &mut AppStoriesHost {
        &mut self.stories_host
    }

    /// Returns the hidden Web proxy carrier host.
    pub fn web_proxy_carrier_mut(
        &mut self,
    ) -> &mut crate::live::web_proxy_carrier::WebProxyCarrierHost {
        &mut self.web_proxy_carrier
    }

    /// Returns a mutable reference to the live [`AppWebViewHost`].
    pub fn webview_host_mut(&mut self) -> &mut AppWebViewHost {
        &mut self.webview_host
    }

    /// Returns a mutable reference to the live [`AppNotifyTrayHost`], when enabled.
    pub fn notify_tray_mut(&mut self) -> Option<&mut AppNotifyTrayHost> {
        self.notify_tray.as_mut()
    }

    /// Returns `true` when the live Payments / Stars / Gifts / Passport overlay is open.
    #[must_use]
    pub const fn payments_open(&self) -> bool {
        self.payments_open
    }

    /// Closes the live Payments / Stars / Gifts / Passport overlay if open.
    pub fn close_payments(&mut self) {
        if let Some(host) = self.payments_host.as_mut() {
            host.closed();
        }
        self.payments_open = false;
    }

    /// Returns a shared reference to the live [`PaymentsScreenHost`], if initialized.
    #[must_use]
    pub fn payments_host(&self) -> Option<&PaymentsScreenHost> {
        self.payments_host.as_ref()
    }

    /// Returns a mutable reference to the live [`PaymentsScreenHost`], if initialized.
    pub fn payments_host_mut(&mut self) -> Option<&mut PaymentsScreenHost> {
        self.payments_host.as_mut()
    }

    /// Returns `true` when the live Telegram Business overlay is open.
    #[must_use]
    pub const fn business_open(&self) -> bool {
        self.business_open
    }

    fn open_story(&mut self, peer: tg_data::PeerId, story: Option<i32>) {
        if self.pending_stories.is_some() {
            // The lists are on their way and will replace the ones that are here.
            self.story_link = Some((peer, story));
        } else if !self.stories_host.open_story_deep_link(peer, story)
            && !self.stories_host.open_story_by_id(peer, story)
        {
            self.controller
                .show_toast("Story is unavailable or expired.");
        }
    }

    fn poll_pending_stories(&mut self) {
        let Some(rx) = self.pending_stories.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(store) => {
                *self.stories_host.store_mut() = store;
                self.pending_stories = None;
                if let Some((peer, story)) = self.story_link.take() {
                    self.open_story(peer, story);
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.pending_stories = None,
        }
    }

    /// Renders one complete frame of the live workspace, returning `true` if logout was requested.
    pub fn show(&mut self, ctx: &egui::Context, ui: &mut Ui) -> bool {
        let _draws = tg_app_core::core_types::drawing_thread::draws();
        self.live_session.set_egui_ctx(ctx.clone());

        let current_gen = self.controller.theme_generation();
        if self.applied_theme_gen != current_gen {
            self.controller.theme_manager_mut().apply_to_egui(ctx);
            self.applied_theme_gen = current_gen;
        }

        let mut request_logout = false;

        // 1. Drain high-level SessionEvents (ForceLogout, SyncError, Ready).
        self.live_session.follow_peer_colors(&mut self.colors_asked);
        let session_events = self.live_session.bridge_state().drain_session_events();
        for ev in session_events {
            self.live_session.settings_changed_elsewhere(&ev);
            match ev {
                SessionEvent::ForceLogout { reason } => match reason {
                    // The server's explanation in a box; logout when it closes
                    // (`Application::forceLogOut`, `core/application.cpp:1080-1096`).
                    LogoutReason::ServerDrop {
                        notification_type,
                        message,
                        entities,
                    } => {
                        tracing::warn!(%notification_type, "server dropped the session");
                        self.controller.show_forced_logout_box_rich(
                            crate::live_host::forced_logout_text(message, entities),
                        );
                    }
                    // A fatal `401` logs out silently, straight to the intro screen
                    // (`Main::Account::logOut`, `main/main_account.cpp:469-473` and `531-542`),
                    // unless the forced-logout box is up: then it logs out when that closes.
                    LogoutReason::Unauthorized { .. } => {
                        if !self.controller.is_forced_logout_shown() {
                            request_logout = true;
                        }
                    }
                },
                // A failed sync is only logged and retried, never shown
                // (`Api::Updates::differenceFail`, `api/api_updates.cpp:630-636`).
                SessionEvent::SyncError(_) => {}
                SessionEvent::Ready => {
                    self.live_session.refresh_cached_views();
                }
                _ => {}
            }
        }

        // 2. Install the background-loaded stories lists once ready, then drain asynchronous live
        //    story updates into the StoriesStore (they stay queued until the lists are installed).
        self.poll_pending_stories();
        if self.pending_stories.is_none() {
            let now = StoriesBackend::server_now(&self.live_session);
            let _ = self
                .live_session
                .drain_story_updates(self.stories_host.store_mut(), now);
        }

        // 3. Dispatch pre-queued deep-link overlays (e.g. IPC `tg://call?slug=`) and render Calls.
        if !self.controller.is_passcode_locked() {
            self.dispatch_deep_link_overlay_requests(ctx);
        }
        self.calls_host
            .set_passcode_locked(self.controller.is_passcode_locked());
        self.calls_host.update_and_render(ui);

        // 3b. Feed freshly decoded live RTMP/HLS stream frames into the viewer before painting.
        let pre_stream_now_ms = self.controller.elapsed_ms();
        crate::live::video_stream_loop::sync_live_video_stream(
            &self.live_session,
            self.controller.media_overlay_mut(),
            pre_stream_now_ms,
        );

        // 4. Render the unified WindowController + MainWidget + embedded StoriesStrip. Nothing is
        //    marked read while a host overlay covers the chat (SEC3-A A2).
        let host_overlay_open = self.stories_host.has_open_window()
            || self.business_open
            || self.payments_open
            || crate::wallet::AppWalletHost::is_open(ctx);
        self.controller
            .main_widget_mut()
            .history_mut()
            .inner_mut()
            .set_host_overlay_open(host_overlay_open);
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
            self.controller
                .show_with_stories(ui, Some(&mut self.stories_host));
        });

        let locked = self.controller.is_passcode_locked();
        self.calls_host.set_passcode_locked(locked);
        if locked {
            self.close_for_passcode_lock(ctx);
        } else {
            self.webview_host.set_passcode_locked(false);
        }
        if self.controller.take_open_recent_calls_request() && !locked {
            self.calls_host.open_recent_calls();
        }
        if let Some((peer_id, video)) = self.controller.take_start_call_request()
            && !locked
        {
            self.calls_host.start_outgoing_call(peer_id, video);
        }
        if !locked {
            self.dispatch_deep_link_overlay_requests(ctx);
        }
        if self.controller.take_logout_requested() {
            request_logout = true;
        }

        // 5. Dispatch queued Instant View / Mini App / External URL requests.
        self.dispatch_webview_requests();

        // 6. Drive notifications / tray host & poll notification chat opens.
        let palette = self.controller.palette();
        let theme_mode = self.controller.theme_mode();
        if let Some(notify_tray) = self.notify_tray.as_mut() {
            let controller = &self.controller;
            notify_tray.set_read_chats(
                controller.chat_read_now(),
                controller.chats_read_in_windows(),
            );
            notify_tray.set_read_direct(controller.direct_read_now());
            notify_tray.update_and_render(
                ctx,
                &palette,
                self.controller.root_screen() == RootScreen::PasscodeLock,
            );
        }
        self.controller.poll_notification_opens(Some(ctx));

        // 7. Render WebView / Instant View host and route events back to WindowController.
        self.webview_host.update_and_render(ctx, theme_mode);
        for ev in self.webview_host.take_events() {
            self.controller.handle_webview_event(ev, ctx);
        }
        if self
            .web_proxy_carrier
            .pump(self.live_session.proxy_controller())
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // 8. Live keyboard overlays: Statistics (Ctrl+Shift+T), Business (Ctrl+Shift+B),
        //    Payments/Passport (Ctrl+Shift+P), plus Export & Theme Studio. None of them (nor
        //    their shortcuts) run while the passcode lock is shown.
        if locked {
            return request_logout;
        }
        self.update_and_render_live_overlays(ctx, &palette, theme_mode);

        // 9. Tick StoriesStore timers and render fullscreen StoryViewerOverlay when open.
        self.stories_host.set_video_sound_output(Some(
            self.controller
                .main_widget()
                .audio_player_bar()
                .video_sound_output(),
        ));
        // Until the lists are here, updates of stories stay queued: they would go into a store
        // that is thrown away.
        if self.pending_stories.is_none() || self.stories_host.has_open_window() {
            self.stories_host.update_and_render(ctx, &palette);
        }
        self.controller
            .set_story_protected(ctx, self.stories_host.needs_screenshot_protection());
        if self.stories_host.has_video_sound() {
            self.controller.close_pip();
        }
        if let Some(stream_desc) = self.stories_host.viewer_mut().take_pending_video_stream() {
            self.open_live_story(stream_desc, ctx);
        }
        self.poll_live_story_info();
        if self.stories_host.take_open_premium_request() {
            // The page would lie under the story.
            self.stories_host.close_for_passcode_lock();
            self.open_live_payments_premium();
        }
        if let Some(url) = self.stories_host.take_link_request() {
            self.stories_host.close_for_passcode_lock();
            self.controller.open_hidden_link(&url);
        }
        if self.stories_host.take_update_app_request() {
            self.controller.request_update_check();
        }

        // 9b. Ensure any live video stream opened during this frame starts polling immediately
        //     (or stops immediately if the overlay was closed).
        let post_stream_now_ms = self.controller.elapsed_ms();
        crate::live::video_stream_loop::sync_live_video_stream(
            &self.live_session,
            self.controller.media_overlay_mut(),
            post_stream_now_ms,
        );

        request_logout
    }

    /// Opens a live story at once; its name and the number of viewers come later.
    fn open_live_story(&mut self, stream: VideoStreamDescriptor, ctx: &egui::Context) {
        let now_ms = self.controller.elapsed_ms();
        let (tx, rx) = std::sync::mpsc::channel();
        let (live, ctx) = (self.live_session.clone(), ctx.clone());
        let (call_id, access_hash) = (stream.call_id, stream.access_hash);
        let asked = std::thread::Builder::new()
            .name("live-story-info".to_owned())
            .spawn(move || {
                let info =
                    crate::live::dice_pack::fetch_video_stream_info(&live, call_id, access_hash);
                let _ = tx.send(info);
                ctx.request_repaint();
            });
        self.live_story_info = asked.ok().map(|_| (call_id, rx));
        let overlay = self.controller.media_overlay_mut();
        overlay.open_video_stream(stream, now_ms);
        if let Some(viewer) = overlay.video_stream_mut() {
            viewer.set_comments_unavailable();
        }
    }

    /// Shows what the server said about the live story that is open.
    fn poll_live_story_info(&mut self) {
        let Some((call_id, rx)) = &self.live_story_info else {
            return;
        };
        let call_id = *call_id;
        let info = match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
            Ok(info) => Some(info),
        };
        self.live_story_info = None;
        let viewer = self.controller.media_overlay_mut().video_stream_mut();
        let Some(viewer) = viewer.filter(|viewer| viewer.descriptor().call_id == call_id) else {
            return;
        };
        match info {
            Some(Ok(info)) => viewer.update_metadata(
                Some(info.title),
                info.participants_count.max(0) as u32,
                false,
            ),
            Some(Err(err)) if err.contains("has ended") => viewer.mark_finished(),
            Some(Err(_)) | None => {}
        }
    }

    /// Closes every window that could show account content over the passcode lock: Mini App and
    /// Instant View windows, the story viewer, the Business / Payments overlays and the wallet
    /// (`Application::closeAdditionalWindows`, `application.cpp:197-203, 1432-1440`). The
    /// controller closes its own boxes, media viewer, PiP and round video.
    pub fn close_for_passcode_lock(&mut self, ctx: &egui::Context) {
        self.webview_host.set_passcode_locked(true);
        self.stories_host.close_for_passcode_lock();
        self.business_open = false;
        // What is still paid for tells its end after the lock.
        self.close_payments();
        crate::wallet::AppWalletHost::close(ctx);
        let now_ms = self.controller.elapsed_ms();
        crate::live::video_stream_loop::sync_live_video_stream(
            &self.live_session,
            self.controller.media_overlay_mut(),
            now_ms,
        );
    }

    /// Draws the windows of an account that is not in the main window. Returns whether it has to
    /// come there (a page opened a link, a chat or an invoice), and the notes for whoever is there.
    pub(super) fn show_windows_behind(
        &mut self,
        ctx: &egui::Context,
        theme_mode: crate::stand_in::theme::ThemeMode,
        locked: bool,
    ) -> (bool, Vec<String>) {
        self.webview_host.set_passcode_locked(locked);
        if locked || !self.webview_host.has_windows() {
            return (false, Vec::new());
        }
        self.webview_host.render_windows(ctx, theme_mode);
        let mut comes = false;
        let mut notes = Vec::new();
        for event in self.webview_host.take_events() {
            use crate::webview::backend::AppWebViewEvent as Event;
            comes |= matches!(
                event,
                Event::OpenTelegramLink { .. }
                    | Event::OpenChannel { .. }
                    | Event::OpenInvoice { .. }
                    | Event::OpenTonSite { .. }
                    | Event::ShareLink { .. }
                    | Event::SwitchInlineQuery { .. }
            );
            if let Event::Toast { message } = event {
                notes.push(message);
            } else {
                self.controller.handle_webview_event(event, ctx);
            }
        }
        (comes, notes)
    }

    /// Returns `true` when any window that must not show over the lock is open (for tests).
    #[must_use]
    pub fn has_additional_windows_open(&self) -> bool {
        self.webview_host.instant_view().is_some()
            || self.webview_host.mini_app().is_some()
            || self.stories_host.has_open_window()
            || self.business_open
            || self.payments_open
    }

    /// Flushes shell settings and shuts down auxiliary hosts cleanly on exit or logout.
    pub fn on_exit(&mut self) {
        crate::live::video_stream_loop::stop_live_video_stream(&self.live_session);
        self.calls_host.on_exit();
        self.webview_host.on_exit();
        self.web_proxy_carrier.close();
        if let Some(notify_tray) = self.notify_tray.as_mut() {
            notify_tray.on_exit();
        }
        self.live_session.stop_all_prolong_web_views();
        self.controller.save_open_draft();
        self.stories_host.on_exit();
        self.live_session.finish_drafts();
        if let Some(host) = &self.business_host
            && !host.finish(SAVES_WAIT)
        {
            tracing::warn!("a change of the business pages was not sent before the end");
        }
        self.controller.flush_settings();
    }

    /// The Business pages of this account; they load after they opened.
    fn open_business_host(&mut self) {
        if self.business_host.is_none() {
            let backend = self.live_session.create_business_backend();
            self.business_host = Some(BusinessScreenHost::new(backend));
        } else if let Some(host) = &mut self.business_host {
            host.reopened();
        }
    }

    /// Opens the live Payments overlay on `PaymentsScreen::Premium` (read-only plan preview).
    fn open_live_payments_premium(&mut self) {
        if self.payments_host.is_none() {
            let payments = self.live_session.create_payments_backend();
            let passport = self.live_session.create_passport_backend();
            self.payments_host = Some(PaymentsScreenHost::new(payments, passport));
        }
        if let Some(host) = self.payments_host.as_mut() {
            host.select_screen(crate::payments::PaymentsScreen::Premium);
        }
        self.payments_open = true;
    }

    fn dispatch_deep_link_overlay_requests(&mut self, ctx: &egui::Context) {
        let requests = self.controller.take_deep_link_overlay_requests();
        for req in requests {
            if crate::live::themes::dispatch_themes_deep_link_overlay(ctx, &req) {
                continue;
            }
            match req {
                crate::window::deep_links::DeepLinkOverlayRequest::OpenPayments {
                    screen,
                    slug,
                } => {
                    if self.payments_host.is_none() {
                        let payments = self.live_session.create_payments_backend();
                        let passport = self.live_session.create_passport_backend();
                        self.payments_host = Some(PaymentsScreenHost::new(payments, passport));
                    }
                    if let Some(host) = self.payments_host.as_mut()
                        && let Err(err) = host.open_deep_link_request(screen, slug.as_deref())
                    {
                        let kind = crate::live_host::payments_link_kind(screen);
                        self.controller
                            .show_user_error(tg_app_core::user_error::payments_link(kind, &err));
                    }
                    self.payments_open = true;
                }
                crate::window::deep_links::DeepLinkOverlayRequest::OpenBusiness => {
                    self.open_business_host();
                    self.business_open = true;
                }
                crate::window::deep_links::DeepLinkOverlayRequest::OpenStoryBox { drafts } => {
                    if drafts {
                        self.stories_host.open_drafts(false);
                    } else {
                        self.stories_host.open_composer();
                    }
                }
                crate::window::deep_links::DeepLinkOverlayRequest::OpenStory {
                    peer_id,
                    story_id,
                } => {
                    let data_peer = crate::live::convert::to_data_peer(peer_id);
                    self.open_story(data_peer, story_id);
                }
                crate::window::deep_links::DeepLinkOverlayRequest::ComposeStory => {
                    self.stories_host.open_composer();
                }
                crate::window::deep_links::DeepLinkOverlayRequest::ComposeStoryAs(peer_id) => {
                    let peer = crate::live::convert::to_data_peer(peer_id);
                    self.stories_host.open_composer_as(peer);
                }
                crate::window::deep_links::DeepLinkOverlayRequest::JoinCall {
                    peer_id,
                    slug_or_hash,
                } => {
                    self.calls_host
                        .handle_join_call_deep_link(peer_id, slug_or_hash);
                }
                crate::window::deep_links::DeepLinkOverlayRequest::OpenTheme { .. }
                | crate::window::deep_links::DeepLinkOverlayRequest::OpenBackground { .. }
                | crate::window::deep_links::DeepLinkOverlayRequest::OpenShareTheme { .. } => {}
                crate::window::deep_links::DeepLinkOverlayRequest::OpenWallet { action } => {
                    crate::live::wallet::handle_wallet_deep_link(
                        ctx,
                        &action,
                        &mut self.controller,
                    );
                }
            }
        }
    }

    fn dispatch_webview_requests(&mut self) {
        let requests = self.controller.take_webview_requests();
        if requests.is_empty() {
            return;
        }
        let theme_params_json =
            build_webview_theme_params(self.controller.theme_manager().palette()).json;
        for req in requests {
            match req {
                WebViewHostRequest::OpenInstantView {
                    url,
                    webpage_id,
                    fragment,
                } => {
                    self.webview_host
                        .open_instant_view(&url, webpage_id, fragment.as_deref());
                }
                WebViewHostRequest::OpenMiniApp {
                    bot_id,
                    start_param,
                    origin,
                } => {
                    let bot_u64 = bot_id.max(0) as u64;
                    let url_override = self
                        .controller
                        .session_backend_mut()
                        .take_pending_mini_app_url(PeerId::from_user(bot_u64));
                    self.webview_host.open_mini_app(WebViewRequest {
                        bot_id: bot_u64,
                        start_param,
                        url_override,
                        fullscreen: false,
                        theme_params_json: theme_params_json.clone(),
                        origin,
                    });
                }
                WebViewHostRequest::OpenExternalUrl(url) => {
                    if self.platform_overlays_enabled {
                        let _ = PlatformExternalOpener.open_url(&url);
                    }
                }
            }
        }
    }

    /// The emoji panel of the text of a gift (`AddStarGiftMessageField`).
    fn show_gift_emoji(&mut self, ctx: &egui::Context, palette: &Palette) {
        let is_open = self.payments_open;
        let text = self
            .payments_host
            .as_mut()
            .filter(|_| is_open)
            .and_then(PaymentsScreenHost::gift_text);
        let Some(flow) = text else {
            self.gift_emoji.panel = None;
            return;
        };
        let now = ctx.input(|i| i.time);
        if flow.take_emoji_pressed() {
            self.gift_emoji
                .panel
                .get_or_insert_with(|| {
                    let mut panel = TabbedPanel::new();
                    panel.selector_mut().set_emoji_only(true);
                    panel.set_active_tab(crate::chat_helpers::SelectorTab::Emoji);
                    panel
                })
                .toggle_animated(now);
        }
        let (Some(panel), Some(button)) = (&mut self.gift_emoji.panel, flow.emoji_button()) else {
            return;
        };
        let cache = &mut self.gift_emoji.cache;
        let mut chosen = Vec::new();
        let _ = panel.show(
            ctx,
            button,
            &mut self.live_session,
            cache,
            palette,
            |event| match event {
                ChatHelpersEvent::EmojiChosen { emoji } => chosen.push((emoji, None)),
                ChatHelpersEvent::CustomEmojiChosen {
                    document_id, emoji, ..
                } => chosen.push((emoji, Some(document_id))),
                _ => {}
            },
        );
        for (emoji, custom) in chosen {
            match custom {
                Some(document_id) => flow.insert_custom_emoji(&emoji, document_id),
                None => flow.insert_emoji(&emoji),
            }
        }
        let layer = egui::Id::unique("tg_tabbed_panel_area");
        ctx.move_to_top(egui::LayerId::new(egui::Order::Foreground, layer));
    }

    /// A gift was sent: its box is gone, and the chat with it is shown (`SendGiftBox`).
    fn follow_sent_gift(&mut self) {
        let Some(host) = self.payments_host.as_mut() else {
            return;
        };
        let Some((peer, note)) = host.take_sent_gift() else {
            return;
        };
        host.closed();
        self.payments_open = false;
        self.controller.show_chat(peer);
        if !note.is_empty() {
            self.controller.show_toast(note);
        }
    }

    fn update_and_render_live_overlays(
        &mut self,
        ctx: &egui::Context,
        palette: &Palette,
        theme_mode: crate::stand_in::theme::ThemeMode,
    ) {
        // The keys that open a page close it too; an open one sees them only while it draws itself.
        let toggles = |i: &egui::InputState, key| {
            let modifiers = Modifiers::COMMAND | Modifiers::SHIFT;
            i.modifiers.matches_logically(modifiers) && i.key_pressed(key)
        };
        let (stats_pressed, business_pressed, payments_pressed) =
            ctx.input(|i| (toggles(i, Key::T), toggles(i, Key::B), toggles(i, Key::P)));

        // Ctrl+Shift+T: open live Statistics screen for the currently active peer.
        if stats_pressed {
            if let Some(peer_id) = self.controller.active_focused_peer() {
                self.controller.open_statistics_for_peer(peer_id, false);
            } else {
                self.controller
                    .show_toast("Select a channel, supergroup, or bot chat to view statistics.");
            }
        }

        // Ctrl+Shift+B: toggle live Telegram Business & Premium overlay.
        if business_pressed {
            self.business_open = !self.business_open;
            if self.business_open {
                self.open_business_host();
            }
        }
        // What was saved counts also after the pages were closed, and a failure is told.
        if let Some(host) = self.business_host.as_mut().filter(|_| !self.business_open) {
            host.settle();
            if let Some(text) = host.take_late_failure() {
                self.controller.show_toast(text);
            }
        }
        if self.business_open
            && let Some(host) = self.business_host.as_mut()
            && render_modal_overlay_panel(
                ctx,
                "tg_live_business_overlay",
                palette,
                460.0,
                640.0,
                440.0,
                |ui, beside| {
                    let again = ui.input(|i| toggles(i, Key::B));
                    host.show(ui, palette, true)
                        || again
                        || beside
                        || (tg_ui::over::back_here(ui.ctx()) && !host.go_back())
                },
            )
        {
            self.business_open = false;
        }
        if self
            .business_host
            .as_mut()
            .is_some_and(BusinessScreenHost::take_open_payments_premium)
        {
            self.business_open = false;
            self.open_live_payments_premium();
        }

        // Ctrl+Shift+P: developer Payments overlay, only with `TGFORK_PAYMENTS_DEV_OVERLAY=1`.
        if payments_pressed && crate::payments::dev_overlay_enabled() {
            self.payments_open = !self.payments_open;
            if self.payments_open && self.payments_host.is_none() {
                let payments = self.live_session.create_payments_backend();
                let passport = self.live_session.create_passport_backend();
                self.payments_host = Some(PaymentsScreenHost::new(payments, passport));
            }
        }
        let (payments_min_w, payments_max_w) = self
            .payments_host
            .as_ref()
            .and_then(PaymentsScreenHost::panel_width_hint)
            .map_or((440.0, 620.0), |w| (w, w));
        if self.payments_open
            && let Some(host) = self.payments_host.as_mut()
            && render_modal_overlay_panel(
                ctx,
                "tg_live_payments_overlay",
                palette,
                payments_min_w,
                payments_max_w,
                420.0,
                |ui, beside| {
                    let again =
                        crate::payments::dev_overlay_enabled() && ui.input(|i| toggles(i, Key::P));
                    host.show(ui, palette, true)
                        || again
                        || (beside && host.may_close())
                        || (tg_ui::over::back_here(ui.ctx()) && !host.go_back())
                },
            )
        {
            host.closed();
            self.payments_open = false;
        }
        self.show_gift_emoji(ctx, palette);
        self.follow_sent_gift();
        if let Some(host) = self.payments_host.as_mut() {
            // While the panel is closed the window tells what became of what was asked in it.
            let notes = if self.payments_open {
                Vec::new()
            } else {
                host.settle()
            };
            let failed = host.take_failed_links();
            for (link, status) in host.take_ended_invoices() {
                self.webview_host.invoice_closed(&link, status);
            }
            for note in notes {
                self.controller.show_toast(note);
            }
            for (screen, error) in failed {
                let kind = crate::live_host::payments_link_kind(screen);
                let error = tg_app_core::user_error::payments_link(kind, &error);
                self.controller.show_user_error(error);
            }
        }

        if self.platform_overlays_enabled {
            crate::live::export::ensure_live_export_hooks(ctx, theme_mode, &self.live_session);
            crate::live::themes::ensure_live_themes_hooks(ctx, &self.live_session);
            crate::live::userpic_images::ensure_live_userpics(ctx, &self.live_session);
            crate::export::AppExportHost::update_and_render(ctx, palette, theme_mode);
            crate::wallet::AppWalletHost::update_and_render(ctx, palette, theme_mode);
            crate::themes::AppThemesHost::hydrate_default_background_emojis(
                ctx,
                &self.live_session,
            );
            crate::themes::AppThemesHost::update_and_render(
                ctx,
                palette.layer_backdrop,
                palette.divider,
            );
            self.controller.exchange_studio_theme(ctx);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_modal_overlay_panel(
    ctx: &egui::Context,
    id_prefix: &'static str,
    palette: &Palette,
    min_w: f32,
    max_w: f32,
    min_h: f32,
    // The second one: a click beside the panel.
    render_body: impl FnOnce(&mut Ui, bool) -> bool,
) -> bool {
    let screen_rect = ctx.content_rect();
    let panel_w = (screen_rect.width() * 0.62).clamp(min_w, max_w);
    let panel_h = (screen_rect.height() - 48.0).max(min_h);
    let panel_pos = Pos2::new(
        screen_rect.center().x - panel_w / 2.0,
        screen_rect.top() + 24.0,
    );

    let over = tg_ui::over::Over::page(ctx, id_prefix);
    let (mut close_requested, mut beside) = (false, false);
    egui::Area::new(Id::unique((id_prefix, "backdrop")))
        .order(Order::Middle)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(screen_rect.size(), Sense::click());
            ui.painter()
                .rect_filled(screen_rect, CornerRadius::ZERO, palette.layer_backdrop);
            beside = over.beside(resp.clicked());
        });

    egui::Area::new(Id::unique((id_prefix, "panel")))
        .order(Order::Foreground)
        .fixed_pos(panel_pos)
        .show(ctx, |ui| {
            let panel_rect = Rect::from_min_size(panel_pos, Vec2::new(panel_w, panel_h));
            ui.painter()
                .rect_filled(panel_rect, CornerRadius::same(10), palette.window_bg);
            ui.painter().rect_stroke(
                panel_rect,
                CornerRadius::same(10),
                Stroke::new(1.0, palette.divider),
                egui::StrokeKind::Inside,
            );
            let inner = panel_rect.shrink(2.0);
            ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                ui.set_clip_rect(inner);
                if render_body(ui, beside) {
                    close_requested = true;
                }
            });
        });

    close_requested
}

type ManagerSlot = Arc<Mutex<Option<AccountManager>>>;

/// Mirrors the active workspace's passcode lock onto every account (the lock is app-wide in
/// tdesktop, `application.cpp:1433`): locking one locks all of them and closes their additional
/// windows; unlocking unlocks all. Returns the new app-wide lock state.
pub fn sync_app_wide_passcode_lock(
    host: &mut MultiAccountWorkspaceHost,
    app_locked: bool,
    ctx: &egui::Context,
) -> bool {
    let active_slot = host.active_slot();
    let active_locked = host
        .active_workspace()
        .is_some_and(|ws| ws.controller().is_passcode_locked());
    if active_locked == app_locked {
        return app_locked;
    }
    for slot in host.slot_indices() {
        if slot == active_slot {
            continue;
        }
        if let Some(entry) = host.account_mut(slot) {
            let ws = &mut entry.workspace;
            if active_locked {
                ws.controller_mut().lock_for_app_wide_passcode();
                ws.close_for_passcode_lock(ctx);
            } else {
                ws.controller_mut().clear_passcode_lock();
            }
        }
    }
    ctx.request_repaint();
    active_locked
}

/// Undoes an account switch (Main Menu, tray menu, cross-account notification click) or an
/// "Add Account" request made during a frame that started locked, and reports no action.
pub fn refuse_account_switch_while_locked(
    host: &mut MultiAccountWorkspaceHost,
    was_locked: bool,
    slot_before: i32,
    action: MultiAccountFrameAction,
) -> MultiAccountFrameAction {
    if !was_locked {
        return action;
    }
    if host.active_slot() != slot_before {
        host.switch_to(slot_before);
    }
    match action {
        MultiAccountFrameAction::SwitchedAccount(_) | MultiAccountFrameAction::AddAccount => {
            MultiAccountFrameAction::None
        }
        other => other,
    }
}

fn with_manager<R>(slot: &ManagerSlot, f: impl FnOnce(&mut AccountManager) -> R) -> Option<R> {
    let mut guard = slot.lock().ok()?;
    let mgr = guard.as_mut()?;
    Some(f(mgr))
}

fn take_manager(slot: &ManagerSlot) -> Option<AccountManager> {
    slot.lock().ok()?.take()
}

fn put_manager(slot: &ManagerSlot, manager: AccountManager) {
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(manager);
    }
}

/// `Main::Account::destroyStaleAuthorizationKeys`: the keys of a login that is over are taken from
/// the servers when the program starts. One that is not gone from there stays on disk for the next
/// start.
fn destroy_stale_keys(rt: &tokio::runtime::Runtime, manager: &ManagerSlot) {
    let work = with_manager(manager, |mgr| {
        let slots = mgr.account_slots();
        let work = slots
            .iter()
            .map(|s| (s.index, mgr.pending_keys_work(s.index)));
        let work = work.filter_map(|(slot, work)| Some((slot, work?)));
        work.collect::<Vec<_>>()
    });
    for (slot, work) in work.unwrap_or_default() {
        let manager = Arc::clone(manager);
        rt.spawn(async move {
            let result = work.await;
            let kept = with_manager(&manager, |mgr| mgr.keys_destroyed(slot, &result));
            if let Some(Err(err)) = kept {
                warn!(slot, error = %err, "the destroyed keys are not taken from the disk");
            }
        });
    }
}

fn make_passcode_verifier(manager: &ManagerSlot) -> PasscodeVerifierFn {
    let mgr = Arc::clone(manager);
    Arc::new(move |candidate: &str| {
        mgr.lock().is_ok_and(|guard| {
            guard
                .as_ref()
                .is_some_and(|m| m.check_local_passcode(candidate.as_bytes()))
        })
    })
}

/// Stores what the page of the local passcode asks for. A person whom the system knows needs no
/// passcode, as long as the system may unlock the program.
pub fn store_passcode(
    manager: &mut AccountManager,
    command: &LocalPasscodeCommand,
) -> tg_session::Result<()> {
    let (proof, new) = match command {
        LocalPasscodeCommand::Set {
            proof,
            new_passcode,
        } => (proof, new_passcode.as_bytes()),
        LocalPasscodeCommand::Remove { proof } => (proof, b"".as_slice()),
    };
    match proof {
        PasscodeProof::NotNeeded => {
            manager.set_local_passcode(None, new)?;
            // `LocalPasscodeEnter`: Windows Hello may unlock from the first passcode on.
            if cfg!(windows) {
                manager.core_settings_mut().system_unlock_enabled = true;
                if let Err(err) = manager.persist_core_settings() {
                    warn!(error = %err, "failed to save that Windows Hello may unlock");
                }
            }
        }
        PasscodeProof::Typed(current) => {
            manager.set_local_passcode(Some(current.as_bytes()), new)?;
        }
        PasscodeProof::System => manager.set_local_passcode_by_system(new)?,
    }
    Ok(())
}

/// The folder of Settings > "Download path" (`Core::Settings::downloadPath`): empty is the
/// default one, `tmp` the temporary folder (`FileDialog::Tmp()`).
#[must_use]
pub fn downloads_dir_for(download_path: &str) -> std::path::PathBuf {
    match download_path.trim() {
        "" => crate::live::multi_account::resolve_default_downloads_dir(),
        "tmp" => std::env::temp_dir().join("rustgram_downloads"),
        path => path.into(),
    }
}

/// "Launch minimized": the start with the system reads it before any account is open.
fn save_start_minimized(global: &GlobalConfig) {
    let dir = &global.working_dir;
    if dir.as_os_str().is_empty() {
        return;
    }
    let mut prefs = StartupPrefs::load_from(dir);
    prefs.start_minimized_on_autostart = global.start_minimized;
    if let Err(error) = prefs.save_to(dir) {
        warn!(%error, "failed to save \"launch minimized\"");
    }
}

/// Takes "Disable notifications" of the tray menu over into the settings of the active account's
/// window, from where they are saved and reach the other accounts.
pub fn save_tray_toggle(host: &mut MultiAccountWorkspaceHost) {
    let Some(mut core) = host
        .active_workspace()
        .and_then(|ws| ws.controller().main_widget().settings())
        .map(|s| s.core_settings.clone())
    else {
        return;
    };
    let toggled = host
        .notify_tray_mut()
        .is_some_and(|tray| tray.save_tray_toggle(&mut core));
    if toggled
        && let Some(settings) = host
            .active_workspace_mut()
            .and_then(|ws| ws.controller_mut().main_widget_mut().settings_mut())
    {
        settings.core_settings = core;
    }
}

/// Speakers, microphone and camera of Settings > Speakers and Camera, for the next call and the
/// running one (`Calls::Call::setCurrentAudioDevice`). A call without devices of its own uses
/// the ones for everything else.
pub fn apply_call_devices(ws: &mut LiveActiveWorkspace, core: &CoreSettings) {
    let of_calls =
        |own: &String, common: &String| if own.is_empty() { common } else { own }.clone();
    let output = of_calls(&core.call_playback_device_id, &core.playback_device_id);
    let input = of_calls(&core.call_capture_device_id, &core.capture_device_id);
    let calls = ws.calls_host_mut().backend_mut();
    let now = calls.audio_settings();
    let is_default = |id: &str| matches!(id, "" | "default");
    let same =
        |used: &str, chosen: &str| used == chosen || (is_default(used) && is_default(chosen));
    if !same(&now.input_device_id, &input) || !same(&now.output_device_id, &output) {
        calls.set_audio_devices(input, output);
    }
    calls.set_call_volumes(core.call_output_volume, core.call_input_volume);
    if !core.camera_device_id.is_empty() {
        calls.set_camera_device(core.camera_device_id.clone());
    }
}

/// [`apply_call_devices`] when the settings of the devices changed from `old` to `new`. Any other
/// change (each move of the window is one) leaves the devices chosen in the call alone.
pub fn apply_changed_call_devices(
    ws: &mut LiveActiveWorkspace,
    old: &CoreSettings,
    new: &CoreSettings,
) {
    let devices = |core: &CoreSettings| {
        [
            &core.playback_device_id,
            &core.capture_device_id,
            &core.call_playback_device_id,
            &core.call_capture_device_id,
            &core.camera_device_id,
        ]
        .map(String::clone)
    };
    if devices(old) != devices(new) {
        apply_call_devices(ws, new);
    }
}

#[allow(clippy::too_many_arguments)]
fn configure_account_workspace_from_tdata(
    ws: &mut LiveActiveWorkspace,
    stored_session: &StoredSessionSettings,
    core_settings: &CoreSettings,
    global_config: &GlobalConfig,
    has_passcode: bool,
    verifier: Option<PasscodeVerifierFn>,
    notify_tray: Option<&mut AppNotifyTrayHost>,
) -> u64 {
    ws.live_session_mut().apply_stored_session_settings(
        stored_session,
        (
            core_settings.autoplay.videos,
            core_settings.autoplay.gifs,
            core_settings.autoplay.round_videos,
        ),
    );
    ws.controller_mut()
        .set_external_passcode_verifier(verifier.clone());
    if !global_config.working_dir.as_os_str().is_empty() {
        let tdata_dir = global_config.working_dir.join("tdata");
        ws.live_session().attach_webview_tdata_dir(tdata_dir, None);
        ws.apply_profile_data_paths(&global_config.working_dir);
    }
    ws.live_session().load_emoji_memory(core_settings);
    ws.live_session()
        .set_platform_translation_live(core_settings.use_platform_translation);
    apply_call_devices(ws, core_settings);

    let settings_backend = Box::new(ws.live_session().handle());
    {
        let main = ws.controller_mut().main_widget_mut();
        let ctrl = main.ensure_settings(settings_backend);
        ctrl.seed_from_tdata(
            core_settings.clone(),
            global_config.clone(),
            has_passcode,
            verifier,
        );
        main.apply_core_settings(core_settings);
    }

    let live_handle = ws.live_session().handle();
    if let Some(notify_tray) = notify_tray {
        live_handle.sync_notify_settings_store(
            notify_tray.settings_store_mut(),
            i64::from(now_unix_i32()),
        );
    }
    ws.live_session().notify_settings_version()
}

struct LiveIntroPhase {
    rt: tokio::runtime::Runtime,
    manager: ManagerSlot,
    active_index: i32,
    intro: IntroWidget,
    shim: IntroStatusShim,
    /// Pre-login Proxy Settings & `AddProxyBox` modal opened by `IntroAction::OpenSettings`.
    proxy_modal: crate::live::shortcuts_wiring::IntroProxyModal,
    /// When adding an additional account from an already signed-in session, keeps existing
    /// accounts' `SessionRuntime`s running in the background and allows cancelling back.
    background_host: Option<Box<MultiAccountWorkspaceHost>>,
    /// Slot index to reactivate if the user cancels "Add Account".
    return_to_slot: Option<i32>,
    /// Locks the accounts behind the page of a second login.
    auto_lock: AutoLockController,
}

impl LiveIntroPhase {
    /// Whether the accounts behind the page are locked: then the lock is shown instead of it.
    fn is_locked(&self) -> bool {
        let host = self.background_host.as_ref();
        host.and_then(|host| host.active_workspace())
            .is_some_and(|ws| ws.controller().is_passcode_locked())
    }

    /// `Application::checkAutoLock` over the page of a second login: "Back" leads to the chats.
    fn lock_when_idle(&mut self, idle: Option<Duration>, now: Instant, ctx: &egui::Context) {
        let is_locked = self.is_locked();
        let Some(host) = self.background_host.as_mut() else {
            return;
        };
        let Some((has_passcode, seconds)) = with_manager(&self.manager, |mgr| {
            (mgr.has_local_passcode(), mgr.core_settings().auto_lock)
        }) else {
            return;
        };
        let locks = &mut self.auto_lock;
        if locks.check_with_idle(has_passcode, is_locked, seconds, idle, now) {
            if let Some(ws) = host.active_workspace_mut() {
                ws.controller_mut().setup_passcode_lock();
                ws.close_for_passcode_lock(ctx);
            }
            sync_app_wide_passcode_lock(host, false, ctx);
        } else if has_passcode && !is_locked && seconds > 0 {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}

struct LiveActivePhase {
    rt: tokio::runtime::Runtime,
    manager: ManagerSlot,
    host: MultiAccountWorkspaceHost,
    auto_lock: AutoLockController,
    last_persisted_core: CoreSettings,
    last_persisted_global: GlobalConfig,
    last_persisted_sessions: BTreeMap<i32, StoredSessionSettings>,
    last_notify_sync_versions: BTreeMap<i32, u64>,
    last_window_pos: WindowPosition,
    /// App-wide passcode lock (`Core::Application::_passcodeLock`): every account is locked
    /// together and account switching is refused while it is set.
    app_locked: bool,
    /// The window title that was set last.
    last_title: String,
}

impl LiveActivePhase {
    fn from_existing_host(
        rt: tokio::runtime::Runtime,
        manager: ManagerSlot,
        mut host: MultiAccountWorkspaceHost,
    ) -> Self {
        if let Some(dir) = with_manager(&manager, |mgr| mgr.working_dir().to_path_buf())
            && let Some(ws) = host.active_workspace_mut()
        {
            ws.controller_mut().install_restore_windows(&dir);
            crate::live::themes::ensure_theme_store(ws.controller_mut(), &manager);
        }
        let slots = host.slot_indices();
        let (core, global, stored_sessions) = with_manager(&manager, |mgr| {
            let core = mgr.core_settings().clone();
            let global = mgr.global_config().clone();
            let mut sessions = BTreeMap::new();
            for &slot in &slots {
                let stored = mgr.load_session_settings(slot).unwrap_or_default();
                sessions.insert(slot, stored);
            }
            (core, global, sessions)
        })
        .unwrap_or_else(|| {
            (
                CoreSettings::default(),
                GlobalConfig::default(),
                BTreeMap::new(),
            )
        });

        let mut notify_versions = BTreeMap::new();
        for &slot in &slots {
            if let Some(entry) = host.account(slot) {
                notify_versions.insert(
                    slot,
                    entry.workspace.live_session().notify_settings_version(),
                );
            }
        }
        let last_window_pos = host.settings().window_position;
        if !core.download_path.is_empty() {
            host.set_downloads_dir(downloads_dir_for(&core.download_path));
        }

        let app_locked = host
            .active_workspace()
            .is_some_and(|ws| ws.controller().is_passcode_locked());
        Self {
            rt,
            manager,
            host,
            auto_lock: AutoLockController::new(),
            last_persisted_core: core,
            last_persisted_global: global,
            last_persisted_sessions: stored_sessions,
            last_notify_sync_versions: notify_versions,
            last_window_pos,
            app_locked,
            last_title: String::new(),
        }
    }

    /// Renders one frame; while the app is locked an account switch (Main Menu, tray menu or a
    /// notification click from another account) is undone and reported as no action.
    fn show_frame(&mut self, ctx: &egui::Context, ui: &mut Ui) -> MultiAccountFrameAction {
        let was_locked = self.app_locked;
        let slot_before = self.host.active_slot();
        if let Some(ws) = self.host.active_workspace_mut() {
            crate::live::themes::ensure_theme_store(ws.controller_mut(), &self.manager);
        }
        let action = self.host.show(ctx, ui);
        let action =
            refuse_account_switch_while_locked(&mut self.host, was_locked, slot_before, action);
        self.tick_settings_and_passcode(ctx);
        let title = super::window_title::window_title(&self.host);
        if self.last_title != title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
        self.app_locked = sync_app_wide_passcode_lock(&mut self.host, self.app_locked, ctx);
        action
    }

    fn tick_settings_and_passcode(&mut self, ctx: &egui::Context) {
        // 1. Drain and apply any local passcode set/change/remove command from Settings UI.
        let passcode_cmd = self
            .host
            .active_workspace_mut()
            .and_then(|ws| ws.controller_mut().main_widget_mut().settings_mut())
            .and_then(|s| s.take_passcode_command());
        if let Some(cmd) = passcode_cmd {
            self.apply_passcode_command(cmd);
        }

        // 2. Keep CoreSettings::window_position aligned with live window geometry.
        if let Some(ws) = self.host.active_workspace_mut() {
            let shell_pos = ws.controller().settings().window_position;
            if shell_pos != self.last_window_pos {
                self.last_window_pos = shell_pos;
                if let Some(settings_ctrl) = ws.controller_mut().main_widget_mut().settings_mut() {
                    let scale = settings_ctrl.global_config.config_scale;
                    settings_ctrl.core_settings.window_position =
                        shell_window_position_to_core(shell_pos, scale);
                }
            }
        }

        save_tray_toggle(&mut self.host);
        with_manager(&self.manager, |mgr| self.host.save_downloads(mgr));

        // Recent emoji and skin tones belong to the program (`Core::Settings`).
        if let Some(ws) = self.host.active_workspace_mut() {
            let live = ws.live_session().clone();
            if let Some(settings) = ws.controller_mut().main_widget_mut().settings_mut() {
                live.store_emoji_memory(&mut settings.core_settings);
            }
        }

        // 3. Persist modified CoreSettings, GlobalConfig, and per-account StoredSessionSettings.
        let active_slot = self.host.active_slot();
        let snapshot = self
            .host
            .active_workspace()
            .and_then(|ws| ws.controller().main_widget().settings())
            .map(|s| (s.core_settings.clone(), s.global_config.clone()));

        let all_slots = self.host.slot_indices();
        let mut dirty_sessions: Vec<(i32, StoredSessionSettings)> = Vec::new();
        for &slot in &all_slots {
            let Some(entry) = self.host.account(slot) else {
                continue;
            };
            if entry.workspace.live_session().take_session_settings_dirty() {
                let base = self
                    .last_persisted_sessions
                    .get(&slot)
                    .cloned()
                    .unwrap_or_default();
                let next = entry
                    .workspace
                    .live_session()
                    .collect_stored_session_settings(&base);
                if next != base {
                    dirty_sessions.push((slot, next));
                }
            }
        }

        if let Some((core, global)) = snapshot {
            let core_changed = core != self.last_persisted_core;
            let global_changed = global != self.last_persisted_global;

            if core_changed {
                for &slot in &all_slots {
                    if let Some(entry) = self.host.account_mut(slot) {
                        apply_changed_call_devices(
                            &mut entry.workspace,
                            &self.last_persisted_core,
                            &core,
                        );
                    }
                }
                if let Some(notify_tray) = self.host.notify_tray_mut() {
                    notify_tray.apply_core_settings(&core);
                }
                self.host.set_all_accounts_unread_prefs(
                    core.include_muted_counter,
                    core.count_unread_messages,
                );
                for &slot in &all_slots {
                    if let Some(entry) = self.host.account(slot) {
                        let live = entry.workspace.live_session();
                        live.set_platform_translation_live(core.use_platform_translation);
                    }
                }
            }

            if core.download_path != self.last_persisted_core.download_path {
                self.host
                    .set_downloads_dir(downloads_dir_for(&core.download_path));
            }
            if global.start_minimized != self.last_persisted_global.start_minimized {
                save_start_minimized(&global);
            }

            if core_changed || global_changed {
                // Propagate domain-wide CoreSettings & GlobalConfig to inactive account workspaces
                // so switching accounts never reverts recent settings changes.
                for &slot in &all_slots {
                    if slot == active_slot {
                        continue;
                    }
                    if let Some(entry) = self.host.account_mut(slot) {
                        entry.workspace.live_session().load_emoji_memory(&core);
                        let main = entry.workspace.controller_mut().main_widget_mut();
                        if let Some(settings_ctrl) = main.settings_mut() {
                            settings_ctrl.core_settings = core.clone();
                            settings_ctrl.global_config = global.clone();
                        }
                        if core_changed {
                            main.apply_core_settings(&core);
                        }
                    }
                }
            }

            if core_changed || global_changed || !dirty_sessions.is_empty() {
                let active_session = dirty_sessions
                    .iter()
                    .find(|(slot, _)| *slot == active_slot)
                    .map(|(_, ss)| ss);
                let persist_res = with_manager(&self.manager, |mgr| -> tg_session::Result<()> {
                    persist_all_settings_to_tdata(
                        mgr,
                        active_slot,
                        &core,
                        &global,
                        active_session,
                    )?;
                    for (slot, ss) in &dirty_sessions {
                        if *slot != active_slot {
                            mgr.save_session_settings(*slot, ss)?;
                        }
                    }
                    Ok(())
                });
                match persist_res {
                    Some(Ok(())) => {
                        self.last_persisted_core = core;
                        self.last_persisted_global = global;
                        for (slot, ss) in dirty_sessions {
                            self.last_persisted_sessions.insert(slot, ss);
                        }
                    }
                    Some(Err(err)) => {
                        warn!(error = %err, "failed to persist settings to tdata");
                    }
                    None => {}
                }
            }
        } else if !dirty_sessions.is_empty() {
            let persist_res = with_manager(&self.manager, |mgr| -> tg_session::Result<()> {
                for (slot, ss) in &dirty_sessions {
                    mgr.save_session_settings(*slot, ss)?;
                }
                Ok(())
            });
            if let Some(Ok(())) = persist_res {
                for (slot, ss) in dirty_sessions {
                    self.last_persisted_sessions.insert(slot, ss);
                }
            } else if let Some(Err(err)) = persist_res {
                warn!(error = %err, "failed to persist session settings to tdata");
            }
        }

        // 4. Sync scope defaults & per-peer notification exceptions into shared NotifySettingsStore.
        let mut changed_notify_handles = Vec::new();
        for &slot in &all_slots {
            let Some(entry) = self.host.account(slot) else {
                continue;
            };
            let notify_ver = entry.workspace.live_session().notify_settings_version();
            if self.last_notify_sync_versions.get(&slot).copied() != Some(notify_ver) {
                changed_notify_handles.push((
                    slot,
                    notify_ver,
                    entry.workspace.live_session().handle(),
                ));
            }
        }
        if !changed_notify_handles.is_empty() {
            let now_unix = i64::from(now_unix_i32());
            if let Some(notify_tray) = self.host.notify_tray_mut() {
                for (_, _, live_handle) in &changed_notify_handles {
                    live_handle
                        .sync_notify_settings_store(notify_tray.settings_store_mut(), now_unix);
                }
            }
            for (slot, notify_ver, _) in changed_notify_handles {
                self.last_notify_sync_versions.insert(slot, notify_ver);
            }
        }

        // 5. Evaluate OS idle time for automatic local passcode lock (`Application::checkAutoLock`).
        let Some((has_passcode, is_locked, auto_lock_secs)) =
            self.host.active_workspace().map(|ws| {
                let has_passcode = ws.controller().has_local_passcode();
                let is_locked = ws.controller().root_screen() == RootScreen::PasscodeLock;
                let auto_lock_secs = ws
                    .controller()
                    .main_widget()
                    .settings()
                    .map(|s| s.core_settings.auto_lock)
                    .unwrap_or(self.last_persisted_core.auto_lock);
                (has_passcode, is_locked, auto_lock_secs)
            })
        else {
            return;
        };

        let now = crate::clock::now();
        let idle = self.auto_lock.idle(ctx, now);
        let locks = &mut self.auto_lock;
        if locks.check_with_idle(has_passcode, is_locked, auto_lock_secs, idle, now) {
            if let Some(ws) = self.host.active_workspace_mut() {
                ws.controller_mut().setup_passcode_lock();
            }
            ctx.request_repaint();
        } else if has_passcode && !is_locked && auto_lock_secs > 0 {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn apply_passcode_command(&mut self, cmd: LocalPasscodeCommand) {
        let Some(result) = with_manager(&self.manager, |mgr| store_passcode(mgr, &cmd)) else {
            return;
        };

        match result {
            Ok(()) => {
                let shown = self.host.active_slot();
                let (has_passcode, updated_core) = with_manager(&self.manager, |m| {
                    (m.has_local_passcode(), m.core_settings().clone())
                })
                .unwrap_or((false, self.last_persisted_core.clone()));
                let verifier = has_passcode.then(|| make_passcode_verifier(&self.manager));
                for slot in self.host.slot_indices() {
                    if let Some(entry) = self.host.account_mut(slot) {
                        entry
                            .workspace
                            .controller_mut()
                            .set_external_passcode_verifier(verifier.clone());
                        if let Some(settings_ctrl) = entry
                            .workspace
                            .controller_mut()
                            .main_widget_mut()
                            .settings_mut()
                        {
                            settings_ctrl.core_settings.system_unlock_enabled =
                                updated_core.system_unlock_enabled;
                            settings_ctrl
                                .sync_local_passcode_from_tdata(has_passcode, verifier.clone());
                            if slot == shown {
                                settings_ctrl.local_passcode.change_stored(&cmd);
                            } else {
                                settings_ctrl.local_passcode.clear_manage_session();
                            }
                        }
                    }
                }
                self.last_persisted_core.system_unlock_enabled = updated_core.system_unlock_enabled;
                self.auto_lock.reset();
            }
            Err(err) => {
                let ws = self.host.active_workspace_mut();
                let settings =
                    ws.and_then(|ws| ws.controller_mut().main_widget_mut().settings_mut());
                if let Some(settings) = settings {
                    let is_wrong = matches!(err, tg_session::SessionError::IncorrectPasscode);
                    let page = &mut settings.local_passcode;
                    page.change_refused(&err.to_string(), is_wrong);
                }
            }
        }
    }

    fn flush_settings_to_tdata(&mut self) {
        let (mut core, global) = self
            .host
            .active_workspace()
            .and_then(|ws| ws.controller().main_widget().settings())
            .map(|s| (s.core_settings.clone(), s.global_config.clone()))
            .unwrap_or_else(|| {
                (
                    self.last_persisted_core.clone(),
                    self.last_persisted_global.clone(),
                )
            });
        let shell_pos = self.host.settings().window_position;
        core.window_position = shell_window_position_to_core(shell_pos, global.config_scale);

        let slots = self.host.slot_indices();
        let mut collected: Vec<(i32, StoredSessionSettings)> = Vec::with_capacity(slots.len());
        for slot in slots {
            if let Some(entry) = self.host.account(slot) {
                let base = self
                    .last_persisted_sessions
                    .get(&slot)
                    .cloned()
                    .unwrap_or_default();
                let ss = entry
                    .workspace
                    .live_session()
                    .collect_stored_session_settings(&base);
                collected.push((slot, ss));
            }
        }

        let active_slot = self.host.active_slot();
        let active_ss = collected
            .iter()
            .find(|(slot, _)| *slot == active_slot)
            .map(|(_, ss)| ss);
        let persist_res = with_manager(&self.manager, |mgr| -> tg_session::Result<()> {
            persist_all_settings_to_tdata(mgr, active_slot, &core, &global, active_ss)?;
            for (slot, ss) in &collected {
                if *slot != active_slot {
                    mgr.save_session_settings(*slot, ss)?;
                }
            }
            Ok(())
        });
        match persist_res {
            Some(Ok(())) => {
                self.last_persisted_core = core;
                self.last_persisted_global = global;
                for (slot, ss) in collected {
                    self.last_persisted_sessions.insert(slot, ss);
                }
            }
            Some(Err(err)) => {
                warn!(error = %err, "failed to flush settings to tdata");
            }
            None => {}
        }
    }
}

enum LivePhase {
    MissingCredentials {
        message: String,
    },
    BootstrapError {
        message: String,
    },
    PasscodeRequired {
        rt: tokio::runtime::Runtime,
        manager: Box<AccountManager>,
        page: Box<PasscodeLockWidget>,
        /// "Are you sure you want to log out?" is on screen.
        asks_logout: bool,
    },
    Intro(Box<LiveIntroPhase>),
    Active(Box<LiveActivePhase>),
    LoggingOut(Box<LiveLogoutPhase>),
}

/// The server is told that an account logs out. That can take a while without a network, and the
/// window goes on drawing.
struct LiveLogoutPhase {
    active: Box<LiveActivePhase>,
    /// The account that is shown afterwards.
    remaining_slot: Option<i32>,
    answer: std::sync::mpsc::Receiver<AccountManager>,
}

/// Top-level live-mode coordinator owned by [`crate::app::TgforkApp`] when launched with
/// `--live` or `RUSTGRAM_LIVE=1`.
pub struct LiveAppHost {
    egui_ctx: Option<egui::Context>,
    theme_manager: ThemeManager,
    applied_theme_gen: u64,
    strings: TgLangStrings,
    settings: ShellSettings,
    settings_path: PathBuf,
    profile: LiveProfile,
    phase: LivePhase,
    update_snapshot: UpdateSnapshot,
    widget_helper_path: Option<PathBuf>,
    window_hwnd: usize,
    native_hwnd: isize,
    /// Activations received before `tdata` was unlocked, replayed once an account is active.
    queued_activations: Vec<crate::startup::ipc::IncomingActivation>,
    /// The passcode was forgotten: the other accounts log out after this one.
    logs_out_everyone: bool,
}

/// Which profile live mode opens, and on which servers its new accounts start.
#[derive(Debug, Clone)]
pub struct LiveProfile {
    /// Folder that holds `tdata`.
    pub working_dir: PathBuf,
    /// Name of the key file (`-key`, normally `data`).
    pub data_name: String,
    /// Servers of an account that has none stored yet: the test servers with `-testmode`.
    pub environment: Environment,
}

impl LiveAppHost {
    /// Bootstraps live mode with `RUSTGRAM_API_ID` / `RUSTGRAM_API_HASH` from the process
    /// environment, falling back to the credentials compiled into this build.
    #[must_use]
    pub fn bootstrap(
        egui_ctx: Option<egui::Context>,
        settings: ShellSettings,
        settings_path: PathBuf,
        profile: LiveProfile,
    ) -> Self {
        let creds_res = load_api_credentials();
        Self::bootstrap_with_credentials_result(
            egui_ctx,
            settings,
            settings_path,
            profile,
            creds_res,
        )
    }

    /// Bootstraps live mode from a [`LiveBootstrapPrefetch`] started before the window was created
    /// (falls back to [`Self::bootstrap`] if the prefetch thread died).
    #[must_use]
    pub fn bootstrap_prefetched(
        egui_ctx: Option<egui::Context>,
        settings: ShellSettings,
        settings_path: PathBuf,
        profile: LiveProfile,
        prefetch: LiveBootstrapPrefetch,
    ) -> Self {
        let Some((creds_res, prepared)) = prefetch.wait() else {
            return Self::bootstrap(egui_ctx, settings, settings_path, profile);
        };
        Self::bootstrap_with_parts(
            egui_ctx,
            settings,
            settings_path,
            profile,
            creds_res,
            prepared,
        )
    }

    /// Bootstraps live mode using explicit raw environment variable values (for deterministic tests).
    #[must_use]
    pub fn bootstrap_with_env_vars(
        egui_ctx: Option<egui::Context>,
        settings: ShellSettings,
        settings_path: PathBuf,
        working_dir: PathBuf,
        data_name: String,
        api_id_raw: Option<&str>,
        api_hash_raw: Option<&str>,
    ) -> Self {
        let creds_res = load_api_credentials_from_vars(api_id_raw, api_hash_raw);
        Self::bootstrap_with_credentials_result(
            egui_ctx,
            settings,
            settings_path,
            LiveProfile {
                working_dir,
                data_name,
                environment: Environment::Production,
            },
            creds_res,
        )
    }

    fn bootstrap_with_credentials_result(
        egui_ctx: Option<egui::Context>,
        settings: ShellSettings,
        settings_path: PathBuf,
        profile: LiveProfile,
        creds_res: tg_session::Result<ApiCredentials>,
    ) -> Self {
        Self::bootstrap_with_parts(egui_ctx, settings, settings_path, profile, creds_res, None)
    }

    fn bootstrap_with_parts(
        egui_ctx: Option<egui::Context>,
        settings: ShellSettings,
        settings_path: PathBuf,
        profile: LiveProfile,
        creds_res: tg_session::Result<ApiCredentials>,
        prepared: Option<PreparedAccountManager>,
    ) -> Self {
        let theme_manager = settings.restored_theme_manager();
        if let Some(ctx) = egui_ctx.as_ref() {
            tg_ui::fonts::register_tdesktop_fonts(ctx);
            theme_manager.apply_to_egui(ctx);
        }
        let applied_theme_gen = theme_manager.generation();

        let phase = match creds_res {
            Err(err) => LivePhase::MissingCredentials {
                message: format_missing_credentials_message(&err.to_string()),
            },
            Ok(credentials) => match prepared {
                Some(prepared) => finish_account_manager_phase(
                    egui_ctx.clone(),
                    &settings,
                    settings_path.clone(),
                    prepared,
                ),
                None => init_account_manager_phase(
                    egui_ctx.clone(),
                    &settings,
                    settings_path.clone(),
                    profile.clone(),
                    credentials,
                ),
            },
        };

        Self {
            egui_ctx,
            theme_manager,
            applied_theme_gen,
            strings: TgLangStrings::new(),
            settings,
            settings_path,
            profile,
            phase,
            update_snapshot: UpdateSnapshot::default(),
            widget_helper_path: None,
            window_hwnd: 0,
            native_hwnd: 0,
            queued_activations: Vec::new(),
            logs_out_everyone: false,
        }
    }

    /// Returns the current high-level live host state.
    #[must_use]
    pub fn state(&self) -> LiveHostState {
        match self.phase {
            LivePhase::MissingCredentials { .. } => LiveHostState::MissingCredentials,
            LivePhase::BootstrapError { .. } => LiveHostState::BootstrapError,
            LivePhase::PasscodeRequired { .. } => LiveHostState::PasscodeRequired,
            LivePhase::Intro(_) => LiveHostState::Intro,
            LivePhase::Active(_) => LiveHostState::Active,
            LivePhase::LoggingOut(_) => LiveHostState::LoggingOut,
        }
    }

    /// Returns the diagnostic message when in `MissingCredentials` or `BootstrapError` state.
    #[must_use]
    pub fn status_message(&self) -> Option<&str> {
        match &self.phase {
            LivePhase::MissingCredentials { message } | LivePhase::BootstrapError { message } => {
                Some(message.as_str())
            }
            _ => None,
        }
    }

    /// Returns the active color palette derived from `ThemeManager`.
    #[must_use]
    pub fn palette(&self) -> Palette {
        if let LivePhase::Active(active) = &self.phase
            && let Some(ws) = active.host.active_workspace()
        {
            ws.controller().palette()
        } else {
            Palette::from_theme_manager(&self.theme_manager)
        }
    }

    /// Updates the native window handle (`HWND` on Windows, `0` otherwise) used for
    /// screenshot protection synchronization on the active account workspace.
    pub fn set_native_hwnd(&mut self, hwnd: isize) {
        self.native_hwnd = hwnd;
        if let LivePhase::Active(active) = &mut self.phase {
            active.host.set_native_hwnd(hwnd);
        }
    }

    /// Updates the update-banner snapshot forwarded from `StartupContext`.
    pub fn set_update_snapshot(&mut self, snapshot: UpdateSnapshot) {
        if let LivePhase::Active(active) = &mut self.phase {
            active.host.set_update_snapshot(snapshot.clone());
        }
        self.update_snapshot = snapshot;
    }

    /// Forwards the startup-resolved `rustgram-widget-helper.exe` path to the active workspaces.
    pub fn set_widget_helper_path(&mut self, path: PathBuf) {
        if let LivePhase::Active(active) = &mut self.phase {
            active.host.set_widget_helper_path(path.clone());
        }
        self.widget_helper_path = Some(path);
    }

    /// Sets the parent main-window Win32 `HWND` for native passkey dialogs.
    pub fn set_window_hwnd(&mut self, hwnd: usize) {
        if self.window_hwnd == hwnd {
            return;
        }
        self.window_hwnd = hwnd;
        self.sync_window_hwnd_to_phase();
    }

    fn sync_window_hwnd_to_phase(&mut self) {
        match &mut self.phase {
            LivePhase::Active(active) => active.host.set_window_hwnd(self.window_hwnd),
            LivePhase::Intro(intro) => intro.intro.set_passkey_window_hwnd(self.window_hwnd),
            _ => {}
        }
    }

    /// Opens Settings directly (`-tosettings` CLI flag) when in the active live workspace.
    pub fn open_settings(&mut self) {
        if let LivePhase::Active(active) = &mut self.phase
            && let Some(ws) = active.host.active_workspace_mut()
        {
            ws.controller_mut().open_settings();
        }
    }

    /// Forwards a single-instance IPC activation (`tg://` links, `-sendpath`) to the active workspace
    /// (or opens a `tg://proxy`/`tg://socks` link in the pre-login Intro proxy dialog).
    pub fn handle_incoming_activation(
        &mut self,
        activation: crate::startup::ipc::IncomingActivation,
        ctx: &egui::Context,
    ) {
        match &mut self.phase {
            LivePhase::Active(active) => {
                if let Some(ws) = active.host.active_workspace_mut() {
                    ws.controller_mut()
                        .handle_incoming_activation(activation, ctx);
                }
            }
            LivePhase::PasscodeRequired { .. } | LivePhase::LoggingOut(_) => {
                self.queued_activations.push(activation);
            }
            LivePhase::Intro(intro_phase) => {
                if let Some(url) = activation.urls.first() {
                    let current =
                        with_manager(&intro_phase.manager, |m| m.proxy_settings().clone())
                            .unwrap_or_default();
                    let _ = intro_phase.proxy_modal.open_from_url(url, current);
                    ctx.request_repaint();
                }
            }
            _ => {}
        }
    }

    /// The tray and notifications host of the signed-in workspaces (`None` before sign-in).
    pub fn notify_tray_host_mut(&mut self) -> Option<&mut AppNotifyTrayHost> {
        if let LivePhase::Active(active) = &mut self.phase {
            active.host.notify_tray_mut()
        } else {
            None
        }
    }

    /// The active live workspace's window controller (`None` before sign-in).
    pub fn active_controller_mut(&mut self) -> Option<&mut WindowController> {
        if let LivePhase::Active(active) = &mut self.phase {
            active
                .host
                .active_workspace_mut()
                .map(|ws| ws.controller_mut())
        } else {
            None
        }
    }

    /// Drains a pending UI-originated updater action from the active live workspace.
    pub fn take_update_action(&mut self) -> Option<crate::startup::updater::UpdateUiAction> {
        if let LivePhase::Active(active) = &mut self.phase
            && let Some(ws) = active.host.active_workspace_mut()
        {
            ws.controller_mut().take_update_action()
        } else {
            None
        }
    }

    /// Drains any pending `(auto_update, install_beta)` change from the active live workspace.
    pub fn take_update_prefs_change(&mut self) -> Option<(bool, bool)> {
        if let LivePhase::Active(active) = &mut self.phase
            && let Some(ws) = active.host.active_workspace_mut()
        {
            ws.controller_mut().take_update_prefs_change()
        } else {
            None
        }
    }

    /// Displays a transient toast notification in the active live workspace.
    pub fn show_toast(&mut self, message: impl Into<String>) {
        if let LivePhase::Active(active) = &mut self.phase
            && let Some(ws) = active.host.active_workspace_mut()
        {
            ws.controller_mut().show_toast(message);
        }
    }

    /// Records updated window geometry into shell settings.
    pub fn note_window_position(&mut self, pos: WindowPosition) {
        self.settings.window_position = pos.clamped();
        if let LivePhase::Active(active) = &mut self.phase {
            active.host.note_window_position(pos);
        }
    }

    /// Returns whether the OS native window frame is enabled (`CoreSettings::native_window_frame`).
    #[must_use]
    pub fn native_window_frame(&self) -> bool {
        if let LivePhase::Active(active) = &self.phase
            && let Some(ws) = active.host.active_workspace()
        {
            return ws.controller().native_window_frame();
        }
        self.settings.native_window_frame
    }

    /// Returns whether the active live workspace currently uses a dark theme.
    #[must_use]
    pub fn is_dark_theme(&self) -> bool {
        if let LivePhase::Active(active) = &self.phase
            && let Some(ws) = active.host.active_workspace()
        {
            return ws.controller().theme_mode() == crate::stand_in::theme::ThemeMode::Night;
        }
        self.settings.theme_mode == crate::stand_in::theme::ThemeMode::Night
    }

    /// Returns `true` when the live host is locked behind a local passcode screen.
    #[must_use]
    pub fn is_passcode_locked(&self) -> bool {
        match &self.phase {
            LivePhase::PasscodeRequired { .. } => true,
            LivePhase::Active(active) => active
                .host
                .active_workspace()
                .is_some_and(|ws| ws.controller().root_screen() == RootScreen::PasscodeLock),
            LivePhase::Intro(intro) => intro.is_locked(),
            _ => false,
        }
    }

    /// Returns the active [`Palette`] for rendering the custom frameless title bar.
    #[must_use]
    pub fn current_palette(&self) -> Palette {
        if let LivePhase::Active(active) = &self.phase
            && let Some(ws) = active.host.active_workspace()
        {
            return ws.controller().palette();
        }
        Palette::from_theme_manager(&self.theme_manager)
    }

    /// Returns the active workspace's unified [`crate::media::player_bar::AudioPlayerBar`], if any.
    #[must_use]
    pub fn active_audio_player_bar(&self) -> Option<&crate::media::player_bar::AudioPlayerBar> {
        if let LivePhase::Active(active) = &self.phase
            && let Some(ws) = active.host.active_workspace()
        {
            return Some(ws.controller().main_widget().audio_player_bar());
        }
        None
    }

    /// Returns mutable access to the active workspace's unified
    /// [`crate::media::player_bar::AudioPlayerBar`], if any.
    pub fn active_audio_player_bar_mut(
        &mut self,
    ) -> Option<&mut crate::media::player_bar::AudioPlayerBar> {
        if let LivePhase::Active(active) = &mut self.phase
            && let Some(ws) = active.host.active_workspace_mut()
        {
            return Some(ws.controller_mut().player_bar_mut());
        }
        None
    }

    /// Renders one frame of the live host inside `ui`.
    pub fn show(&mut self, ctx: &egui::Context, ui: &mut Ui) {
        let _draws = tg_app_core::core_types::drawing_thread::draws();
        if self.egui_ctx.is_none() {
            self.egui_ctx = Some(ctx.clone());
        }

        let mut retry_bootstrap = false;
        let mut is_unlocked = false;
        let mut completed_login: Option<tg_tl::types::User> = None;
        let mut password_news = None;
        let mut cancel_add_account_to_slot: Option<i32> = None;
        let mut active_action = MultiAccountFrameAction::None;

        if !matches!(self.phase, LivePhase::Active(_)) {
            let current_gen = self.theme_manager.generation();
            if self.applied_theme_gen != current_gen {
                self.theme_manager.apply_to_egui(ctx);
                self.applied_theme_gen = current_gen;
            }
        }

        if !self.finish_logout(Duration::ZERO) {
            let palette = Palette::from_theme_manager(&self.theme_manager);
            let frame = Frame::NONE.fill(palette.window_bg);
            CentralPanel::default().frame(frame).show(ui, |ui| {
                let color = palette.window_active_text_fg;
                ui.centered_and_justified(|ui| ui.add(egui::Spinner::new().color(color)));
            });
            // A window that is left out of one frame is destroyed: the Mini Apps of the accounts that
            // stay would come back empty.
            if let LivePhase::LoggingOut(leaving) = &mut self.phase {
                let _ = leaving.active.host.show_windows_behind(ctx, None);
            }
            return;
        }

        match &mut self.phase {
            LivePhase::LoggingOut(_) => {}
            LivePhase::MissingCredentials { message } => {
                let palette = Palette::from_theme_manager(&self.theme_manager);
                render_status_screen(
                    ui,
                    &palette,
                    "This build has no access to Telegram",
                    message,
                    true,
                    &mut retry_bootstrap,
                );
            }
            LivePhase::BootstrapError { message } => {
                let palette = Palette::from_theme_manager(&self.theme_manager);
                render_status_screen(
                    ui,
                    &palette,
                    "Rustgram could not start",
                    message,
                    true,
                    &mut retry_bootstrap,
                );
            }
            LivePhase::PasscodeRequired {
                manager,
                page,
                asks_logout,
                ..
            } => {
                let palette = Palette::from_theme_manager(&self.theme_manager);
                let mut failure = None;
                let action = CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        let unlock = |typed: &str| match manager.unlock(typed.as_bytes()) {
                            Ok(()) => true,
                            Err(tg_session::SessionError::IncorrectPasscode) => false,
                            Err(err) => {
                                failure = Some(err);
                                false
                            }
                        };
                        page.show_with(ui, unlock, &palette, &self.strings)
                    })
                    .inner;
                if let Some(err) = failure {
                    warn!(error = %err, "the accounts could not be opened");
                    page.show_error(NOT_OPENED.to_owned());
                }
                match action {
                    Some(PasscodeLockAction::Unlock) => is_unlocked = true,
                    Some(PasscodeLockAction::RequestLogout) => *asks_logout = true,
                    None => {}
                }
                if *asks_logout {
                    let pressed = confirm_box(
                        ctx,
                        "start_logout",
                        "",
                        &tg_lang::tr::lng_sure_logout(),
                        BoxButton::attention(tg_lang::tr::lng_settings_logout()),
                        |_| {},
                        &self.theme_manager,
                    );
                    *asks_logout = pressed == Pressed::Nothing;
                    if pressed == Pressed::Button(0) {
                        match manager.reset_with_forgotten_passcode() {
                            Ok(()) => is_unlocked = true,
                            Err(err) => {
                                warn!(error = %err, "could not log out without the passcode");
                                page.show_error(tg_lang::hardcoded::server_error().to_owned());
                            }
                        }
                    }
                }
            }
            LivePhase::Intro(intro_phase) if intro_phase.is_locked() => {
                if let Some(host) = intro_phase.background_host.as_mut() {
                    let slot = host.active_slot();
                    let action = host.show(ctx, ui);
                    active_action = refuse_account_switch_while_locked(host, true, slot, action);
                    sync_app_wide_passcode_lock(host, true, ctx);
                }
            }
            LivePhase::Intro(intro_phase) => {
                let now = crate::clock::now();
                let idle = intro_phase.auto_lock.idle(ctx, now);
                intro_phase.lock_when_idle(idle, now, ctx);
                let palette = Palette::from_theme_manager(&self.theme_manager);
                let mut others = None;
                if let Some(bg) = intro_phase.background_host.as_mut() {
                    others = Some(bg.active_slot());
                    if let Some(target_slot) = bg.poll_background_only(ctx) {
                        cancel_add_account_to_slot = Some(target_slot);
                    }
                }
                let mut open_proxy_settings = false;
                CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                    match intro_phase
                        .intro
                        .show(ui, &mut intro_phase.shim, &palette, &self.strings)
                    {
                        Some(IntroAction::SignedIn(_)) => {
                            if let Some(user) = intro_phase.intro.passkey_authorized_user() {
                                completed_login = Some(user.clone());
                            } else if let LoginStep::Authorized { user, .. } =
                                intro_phase.intro.login_step()
                            {
                                completed_login = Some((**user).clone());
                            }
                            password_news = intro_phase.intro.take_password_news();
                        }
                        Some(IntroAction::OpenSettings) => open_proxy_settings = true,
                        Some(IntroAction::LeaveLogin) => {
                            cancel_add_account_to_slot = intro_phase.return_to_slot.or(others);
                        }
                        None => {}
                    }
                });
                let open_with = open_proxy_settings.then(|| {
                    with_manager(&intro_phase.manager, |mgr| mgr.proxy_settings().clone())
                        .unwrap_or_default()
                });
                let manager = &intro_phase.manager;
                if let Some(enabled) = crate::live::shortcuts_wiring::drive_intro_proxy_modal(
                    &mut intro_phase.proxy_modal,
                    open_with,
                    ctx,
                    &palette,
                    &self.theme_manager,
                    |next| {
                        with_manager(manager, |mgr| mgr.set_proxy_settings(next))
                            .unwrap_or(Ok(()))
                            .map_err(|err| err.to_string())
                    },
                ) {
                    intro_phase.shim.set_proxy_enabled(enabled);
                }
            }
            LivePhase::Active(active) => {
                if !self.queued_activations.is_empty()
                    && let Some(ws) = active.host.active_workspace_mut()
                {
                    for activation in std::mem::take(&mut self.queued_activations) {
                        ws.controller_mut()
                            .handle_incoming_activation(activation, ctx);
                    }
                }
                with_manager(&active.manager, |mgr| {
                    crate::live::wallet::sync_live_wallets_for_host(ctx, &active.host, mgr);
                });
                active_action = active.show_frame(ctx, ui);
            }
        }

        if retry_bootstrap {
            let creds = load_api_credentials();
            self.phase = match creds {
                Err(err) => LivePhase::MissingCredentials {
                    message: format_missing_credentials_message(&err.to_string()),
                },
                Ok(credentials) => init_account_manager_phase(
                    self.egui_ctx.clone(),
                    &self.settings,
                    self.settings_path.clone(),
                    self.profile.clone(),
                    credentials,
                ),
            };
            self.sync_window_hwnd_to_phase();
            if let LivePhase::Active(active) = &mut self.phase {
                active.host.set_native_hwnd(self.native_hwnd);
            }
            ctx.request_repaint();
            return;
        }

        if is_unlocked {
            self.open_after_passcode();
            ctx.request_repaint();
            return;
        }

        if let Some(target_slot) = cancel_add_account_to_slot {
            self.cancel_add_account(target_slot);
            ctx.request_repaint();
            return;
        }

        if let Some(user) = completed_login {
            if !self.go_to_same_account(&user) {
                self.transition_intro_to_active(&user);
            }
            if let Some(news) = password_news {
                self.show_toast(news);
            }
            ctx.request_repaint();
            return;
        }

        match active_action {
            MultiAccountFrameAction::None => {}
            MultiAccountFrameAction::SwitchedAccount(target_slot) => {
                if let LivePhase::Active(active) = &mut self.phase {
                    if let Some(Err(err)) =
                        with_manager(&active.manager, |mgr| mgr.switch_account(target_slot))
                    {
                        warn!(target_slot, error = %err, "failed to persist active account switch");
                    }
                    active.last_window_pos = active.host.settings().window_position;
                    let mode = active
                        .host
                        .active_workspace()
                        .map_or(self.settings.theme_mode, |ws| ws.controller().theme_mode());
                    let next_session = active.host.active_workspace().map(|ws| ws.live_session());
                    crate::live::export::sync_live_export_hooks(Some(ctx), mode, next_session);
                    crate::live::themes::sync_live_themes_hooks(Some(ctx), next_session);
                }
                ctx.request_repaint();
            }
            MultiAccountFrameAction::AddAccount => {
                self.begin_add_account();
                ctx.request_repaint();
            }
            MultiAccountFrameAction::LogoutAccount(slot) => {
                // "Log out" on the lock over the page of a second login.
                self.cancel_add_account(slot);
                if let LivePhase::Active(active) = &mut self.phase
                    && let Some(ws) = active.host.active_workspace_mut()
                {
                    self.logs_out_everyone = ws.controller_mut().take_forgot_passcode();
                }
                self.perform_logout(slot);
                ctx.request_repaint();
            }
        }
    }

    /// Flushes persisted account auth keys, shuts down the live runtimes, and saves shell settings.
    pub fn on_exit(&mut self) {
        // It ends by itself, with a time limit; then what is left is saved.
        self.finish_logout(LOGOUT_WAIT);
        let placeholder = LivePhase::BootstrapError {
            message: "Shutting down.".to_owned(),
        };
        let prev = std::mem::replace(&mut self.phase, placeholder);
        match prev {
            LivePhase::Active(mut active) => {
                if let Some(ctx) = self.egui_ctx.as_ref() {
                    if !crate::themes::AppThemesHost::finish_saves(ctx, SAVES_WAIT) {
                        warn!("a theme was not saved before the end");
                    }
                    crate::live::export::clear_live_export_hooks(ctx, self.settings.theme_mode);
                    crate::live::themes::clear_live_themes_hooks(ctx);
                }
                active.flush_settings_to_tdata();
                with_manager(&active.manager, |mgr| {
                    sync_host_premium_to_manager(&active.host, mgr);
                });
                active.host.on_exit();
                self.settings = active.host.settings().clone();
                if let Some(Err(err)) =
                    with_manager(&active.manager, AccountManager::save_all_accounts)
                {
                    warn!(error = %err, "failed to save live accounts on exit");
                }
                drop(active.host);
                with_manager(&active.manager, AccountManager::shutdown);
                active.rt.shutdown_timeout(Duration::from_secs(2));
            }
            LivePhase::Intro(mut intro_phase) => {
                if let Some(mut bg) = intro_phase.background_host.take() {
                    with_manager(&intro_phase.manager, |mgr| {
                        sync_host_premium_to_manager(&bg, mgr);
                    });
                    bg.on_exit();
                    self.settings = bg.settings().clone();
                    drop(bg);
                }
                self.save_settings_on_exit();
                with_manager(&intro_phase.manager, |mgr| {
                    if let Err(err) = mgr.save_all_accounts() {
                        warn!(error = %err, "failed to save accounts on exit");
                    }
                    mgr.shutdown();
                });
                intro_phase.rt.shutdown_timeout(Duration::from_secs(2));
            }
            LivePhase::PasscodeRequired {
                mut manager, rt, ..
            } => {
                self.save_settings_on_exit();
                manager.shutdown();
                rt.shutdown_timeout(Duration::from_secs(2));
            }
            LivePhase::MissingCredentials { .. }
            | LivePhase::BootstrapError { .. }
            | LivePhase::LoggingOut(_) => {
                self.save_settings_on_exit();
            }
        }
    }

    /// Writes the shell settings on exit; a failed write is logged, not dropped.
    fn save_settings_on_exit(&self) {
        if let Err(err) = self.settings.save_to(&self.settings_path) {
            warn!(error = %err, "failed to save settings on exit");
        }
    }

    /// The accounts are open: goes on from the page of the passcode.
    fn open_after_passcode(&mut self) {
        let placeholder = LivePhase::BootstrapError {
            message: String::new(),
        };
        let prev = std::mem::replace(&mut self.phase, placeholder);
        let LivePhase::PasscodeRequired { rt, manager, .. } = prev else {
            self.phase = prev;
            return;
        };
        self.phase = build_phase_after_unlock(
            self.egui_ctx.clone(),
            &self.settings,
            self.settings_path.clone(),
            &self.update_snapshot,
            rt,
            *manager,
        );
        self.sync_window_hwnd_to_phase();
        if let LivePhase::Active(active) = &mut self.phase {
            active.host.set_native_hwnd(self.native_hwnd);
            if let Some(ref helper_path) = self.widget_helper_path {
                active.host.set_widget_helper_path(helper_path.clone());
            }
        }
    }

    fn begin_add_account(&mut self) {
        let placeholder = LivePhase::BootstrapError {
            message: String::new(),
        };
        let prev = std::mem::replace(&mut self.phase, placeholder);
        let LivePhase::Active(mut active) = prev else {
            self.phase = prev;
            return;
        };

        active.flush_settings_to_tdata();
        with_manager(&active.manager, |mgr| {
            sync_host_premium_to_manager(&active.host, mgr);
        });
        let return_slot = active.host.active_slot();
        let add_result = with_manager(&active.manager, |mgr| {
            let new_index = mgr.add_account(mgr.default_environment())?;
            let rpc = mgr.account(new_index).map(|a| a.rpc.clone());
            let credentials = mgr.credentials().clone();
            let is_test_mode = mgr.default_environment() == Environment::Test;
            Ok::<_, tg_session::SessionError>((new_index, rpc, credentials, is_test_mode))
        });

        match add_result {
            Some(Ok((new_index, Some(rpc), credentials, is_test_mode))) => {
                let bridged_rpc = RuntimeBridgedRpc::new(rpc, active.rt.handle().clone());
                let mut intro = IntroWidget::with_rpc_client(credentials, bridged_rpc);
                intro.set_passkey_window_hwnd(self.window_hwnd);
                intro.set_test_mode(is_test_mode);
                intro.disable_language_link();
                intro.begin_second_login();
                let mut shim = IntroStatusShim::default();
                if let Some(enabled) =
                    with_manager(&active.manager, |mgr| mgr.proxy_settings().is_enabled())
                {
                    shim.set_proxy_enabled(enabled);
                }
                self.phase = LivePhase::Intro(Box::new(LiveIntroPhase {
                    rt: active.rt,
                    manager: active.manager,
                    active_index: new_index,
                    intro,
                    shim,
                    proxy_modal: crate::live::shortcuts_wiring::IntroProxyModal::new(),
                    background_host: Some(Box::new(active.host)),
                    return_to_slot: Some(return_slot),
                    auto_lock: AutoLockController::new(),
                }));
            }
            Some(Ok((_, None, _, _))) | None => {
                self.phase = LivePhase::Active(active);
            }
            Some(Err(err)) => {
                if let Some(ws) = active.host.active_workspace_mut() {
                    let shown = match &err {
                        tg_session::SessionError::Domain(
                            tg_core::DomainError::AccountLimitReached { limit },
                        ) => tg_app_core::user_error::accounts_limit(*limit),
                        other => {
                            tg_app_core::user_error::no_handler("add account", &other.to_string())
                        }
                    };
                    ws.controller_mut().show_user_error(shown);
                }
                self.phase = LivePhase::Active(active);
            }
        }
    }

    fn cancel_add_account(&mut self, target_slot: i32) {
        let placeholder = LivePhase::BootstrapError {
            message: String::new(),
        };
        let prev = std::mem::replace(&mut self.phase, placeholder);
        let LivePhase::Intro(mut intro_phase) = prev else {
            self.phase = prev;
            return;
        };

        if let Some(mut host) = intro_phase.background_host.take() {
            let return_slot = if host.account(target_slot).is_some() {
                target_slot
            } else {
                intro_phase
                    .return_to_slot
                    .unwrap_or_else(|| host.active_slot())
            };
            if let Some(Err(err)) = with_manager(&intro_phase.manager, |mgr| {
                mgr.cancel_pending_account(return_slot)
            }) {
                warn!(return_slot, error = %err, "cancel_pending_account failed");
            }
            host.set_native_hwnd(self.native_hwnd);
            host.switch_to(return_slot);
            let mode = host
                .active_workspace()
                .map_or(self.settings.theme_mode, |ws| ws.controller().theme_mode());
            let next_session = host.active_workspace().map(|ws| ws.live_session());
            crate::live::export::sync_live_export_hooks(self.egui_ctx.as_ref(), mode, next_session);
            crate::live::themes::sync_live_themes_hooks(self.egui_ctx.as_ref(), next_session);
            self.phase = LivePhase::Active(Box::new(LiveActivePhase::from_existing_host(
                intro_phase.rt,
                intro_phase.manager,
                *host,
            )));
            self.sync_window_hwnd_to_phase();
        } else {
            self.phase = LivePhase::Intro(intro_phase);
        }
    }

    /// Whether `user` is here already: then that account opens, and the second login ends.
    fn go_to_same_account(&mut self, user: &tg_tl::types::User) -> bool {
        let LivePhase::Intro(intro) = &self.phase else {
            return false;
        };
        if intro.background_host.is_none() {
            return false;
        }
        let index = intro.active_index;
        // Its session ended meanwhile: the new login takes its place, and it logs out.
        let is_over = |slot| {
            let entry = intro.background_host.as_ref().and_then(|h| h.account(slot));
            entry.is_some_and(|e| e.workspace.live_session().bridge_state().is_logged_out())
        };
        let left = with_manager(&intro.manager, |mgr| {
            let existing = mgr
                .slot_of_same_user(index, user)
                .filter(|&slot| !is_over(slot))?;
            Some((existing, mgr.leave_second_login(index, existing)))
        });
        let Some(Some((existing, left))) = left else {
            return false;
        };
        match left {
            Ok(work) => {
                intro.rt.spawn(work);
            }
            Err(err) => warn!(existing, error = %err, "the second login is not ended"),
        }
        self.cancel_add_account(existing);
        true
    }

    fn transition_intro_to_active(&mut self, user: &tg_tl::types::User) {
        let placeholder = LivePhase::BootstrapError {
            message: String::new(),
        };
        let prev = std::mem::replace(&mut self.phase, placeholder);
        let LivePhase::Intro(intro_phase) = prev else {
            self.phase = prev;
            return;
        };

        let login_info = with_manager(&intro_phase.manager, |mgr| {
            mgr.complete_login(intro_phase.active_index, user)?;
            let acc = mgr
                .account(intro_phase.active_index)
                .map(|a| (a.rpc.clone(), a.environment == Environment::Test));
            let core_settings = mgr.core_settings().clone();
            let global_config = mgr.global_config().clone();
            let has_passcode = mgr.has_local_passcode();
            let stored_session = mgr
                .load_session_settings(intro_phase.active_index)
                .unwrap_or_default();
            Ok::<_, tg_session::SessionError>((
                acc,
                core_settings,
                global_config,
                has_passcode,
                stored_session,
            ))
        });

        let (acc_info, core_settings, global_config, has_passcode, stored_session) =
            match login_info {
                Some(Ok(info)) => info,
                Some(Err(err)) => {
                    warn!(error = %err, "complete_login failed after IntroWidget authorization");
                    self.phase = LivePhase::BootstrapError {
                        message: NOT_SAVED.to_owned(),
                    };
                    return;
                }
                None => {
                    self.phase = LivePhase::BootstrapError {
                        message: NOT_SAVED.to_owned(),
                    };
                    return;
                }
            };

        let user_id = UserId::from_tl(user.id);
        let Some((rpc, is_test_mode)) = acc_info else {
            self.phase = LivePhase::BootstrapError {
                message: NOT_SAVED.to_owned(),
            };
            return;
        };

        let runtime = match start_mtproto_erased_on(
            user_id,
            rpc,
            intro_phase.rt.handle().clone(),
            live_runtime_config(),
        ) {
            Ok(r) => Arc::new(r),
            Err(err) => {
                warn!(error = %err, "the session could not be started");
                self.phase = LivePhase::BootstrapError {
                    message: NOT_OPENED.to_owned(),
                };
                return;
            }
        };
        runtime.seed_self_user(user);

        let tdata_dir = with_manager(&intro_phase.manager, |mgr| mgr.working_dir().join("tdata"))
            .unwrap_or_else(|| self.profile.working_dir.join("tdata"));
        let mut host = intro_phase.background_host.map(|b| *b).unwrap_or_else(|| {
            let mut effective_shell = self.settings.clone();
            if let Some(restored_pos) = core_window_position_to_shell(core_settings.window_position)
            {
                effective_shell.window_position = restored_pos;
            }
            let mut h = MultiAccountWorkspaceHost::new(effective_shell, self.settings_path.clone());
            h.set_update_snapshot(self.update_snapshot.clone());
            if let Some(ref helper_path) = self.widget_helper_path {
                h.set_widget_helper_path(helper_path.clone());
            }
            h.set_window_hwnd(self.window_hwnd);
            h
        });
        host.set_tdata_dir(tdata_dir);
        host.set_native_hwnd(self.native_hwnd);

        host.add_account(
            intro_phase.active_index,
            user_id,
            is_test_mode,
            user.premium,
            runtime,
            self.egui_ctx.as_ref(),
            true,
            true,
        );
        with_manager(&intro_phase.manager, |mgr| {
            host.attach_drafts(intro_phase.active_index, mgr);
            host.load_downloads(intro_phase.active_index, mgr);
        });
        if let Some(ctx) = self.egui_ctx.as_ref() {
            with_manager(&intro_phase.manager, |mgr| {
                crate::live::wallet::install_live_wallet_for_account(
                    ctx,
                    intro_phase.active_index,
                    &host,
                    mgr,
                );
            });
        }

        let verifier = has_passcode.then(|| make_passcode_verifier(&intro_phase.manager));
        if let Some(entry) = host.account_mut(intro_phase.active_index) {
            configure_account_workspace_from_tdata(
                &mut entry.workspace,
                &stored_session,
                &core_settings,
                &global_config,
                has_passcode,
                verifier,
                None,
            );
        }
        let live_handle = host
            .account(intro_phase.active_index)
            .map(|e| e.workspace.live_session().handle());
        if let Some(notify_tray) = host.notify_tray_mut() {
            notify_tray.apply_core_settings(&core_settings);
            if let Some(handle) = live_handle {
                handle.sync_notify_settings_store(
                    notify_tray.settings_store_mut(),
                    i64::from(now_unix_i32()),
                );
            }
        }
        host.set_all_accounts_unread_prefs(
            core_settings.include_muted_counter,
            core_settings.count_unread_messages,
        );

        let mode = host
            .active_workspace()
            .map_or(self.settings.theme_mode, |ws| ws.controller().theme_mode());
        let next_session = host.active_workspace().map(|ws| ws.live_session());
        crate::live::export::sync_live_export_hooks(self.egui_ctx.as_ref(), mode, next_session);
        crate::live::themes::sync_live_themes_hooks(self.egui_ctx.as_ref(), next_session);

        self.phase = LivePhase::Active(Box::new(LiveActivePhase::from_existing_host(
            intro_phase.rt,
            intro_phase.manager,
            host,
        )));
    }

    fn perform_logout(&mut self, slot: i32) {
        let placeholder = LivePhase::BootstrapError {
            message: String::new(),
        };
        let prev = std::mem::replace(&mut self.phase, placeholder);
        let LivePhase::Active(mut active) = prev else {
            self.phase = prev;
            return;
        };

        active.flush_settings_to_tdata();
        with_manager(&active.manager, |mgr| {
            sync_host_premium_to_manager(&active.host, mgr);
        });
        self.settings = active.host.settings().clone();
        self.theme_manager.set_embedded(
            self.settings.resolved_embedded_type(),
            self.settings.resolved_accent_color(),
        );

        let remaining_slot = active.host.remove_account(slot);
        if let Some(ctx) = self.egui_ctx.as_ref() {
            crate::live::export::clear_live_export_hooks(ctx, self.settings.theme_mode);
            crate::live::themes::clear_live_themes_hooks(ctx);
        }
        active.last_persisted_sessions.remove(&slot);
        active.last_notify_sync_versions.remove(&slot);

        let Some(mut manager) = take_manager(&active.manager) else {
            self.phase = LivePhase::BootstrapError {
                message: "The log out did not come to an end. Start Rustgram again.".to_owned(),
            };
            return;
        };

        let (tx, answer) = std::sync::mpsc::channel();
        let ctx = self.egui_ctx.clone();
        active.rt.spawn(async move {
            if let Err(err) = manager.logout_account(slot).await {
                warn!(slot, error = %err, "logout_account returned error");
            }
            let _ = tx.send(manager);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        self.phase = LivePhase::LoggingOut(Box::new(LiveLogoutPhase {
            active,
            remaining_slot,
            answer,
        }));
        // Mostly the server answers at once: then nothing is shown in between.
        self.finish_logout(Duration::from_millis(50));
    }

    /// Goes on after [`Self::perform_logout`] when the server answered, or gave no answer in time.
    /// Waits for that at most `wait`; `false` while it is still on its way.
    fn finish_logout(&mut self, wait: Duration) -> bool {
        use std::sync::mpsc::RecvTimeoutError;
        let LivePhase::LoggingOut(leaving) = &self.phase else {
            return true;
        };
        let answer = leaving.answer.recv_timeout(wait);
        if matches!(answer, Err(RecvTimeoutError::Timeout)) {
            return false;
        }
        let placeholder = LivePhase::BootstrapError {
            message: String::new(),
        };
        let LivePhase::LoggingOut(leaving) = std::mem::replace(&mut self.phase, placeholder) else {
            return true;
        };
        let LiveLogoutPhase {
            mut active,
            remaining_slot,
            ..
        } = *leaving;
        let Ok(mut manager) = answer else {
            self.phase = LivePhase::BootstrapError {
                message: "The log out did not come to an end. Start Rustgram again.".to_owned(),
            };
            return true;
        };

        if let Some(fallback_slot) = remaining_slot {
            let target_slot = manager
                .active_index()
                .filter(|&idx| active.host.account(idx).is_some())
                .unwrap_or(fallback_slot);
            active.host.switch_to(target_slot);
            let _ = manager.switch_account(target_slot);
            put_manager(&active.manager, manager);
            active.last_window_pos = active.host.settings().window_position;
            let mode = active
                .host
                .active_workspace()
                .map_or(self.settings.theme_mode, |ws| ws.controller().theme_mode());
            let next_session = active.host.active_workspace().map(|ws| ws.live_session());
            crate::live::export::sync_live_export_hooks(self.egui_ctx.as_ref(), mode, next_session);
            crate::live::themes::sync_live_themes_hooks(self.egui_ctx.as_ref(), next_session);
            self.phase = LivePhase::Active(active);
            if self.logs_out_everyone {
                self.perform_logout(target_slot);
                return !matches!(self.phase, LivePhase::LoggingOut(_));
            }
        } else {
            self.logs_out_everyone = false;
            drop(active.host);
            self.phase = build_phase_after_unlock(
                self.egui_ctx.clone(),
                &self.settings,
                self.settings_path.clone(),
                &self.update_snapshot,
                active.rt,
                manager,
            );
            self.sync_window_hwnd_to_phase();
        }
        true
    }
}

fn sync_host_premium_to_manager(host: &MultiAccountWorkspaceHost, manager: &mut AccountManager) {
    for (slot, is_premium) in host.slot_premium_states() {
        if let Err(err) = manager.set_account_premium(slot, is_premium) {
            warn!(slot, is_premium, error = %err, "failed to sync account premium flag");
        }
    }
}

fn format_missing_credentials_message(reason: &str) -> String {
    format!(
        "Telegram gives every program two keys of its own, and this build came without them \
         ({reason}).\n\n\
         A download from the releases page has them. For a build of your own get `api_id` and \
         `api_hash` at https://my.telegram.org and set these variables before the start:\n\n\
           {ENV_API_ID}=<your_numeric_api_id>\n\
           {ENV_API_HASH}=<your_api_hash>\n\n\
         `--demo` shows the program without an account."
    )
}

fn init_account_manager_phase(
    egui_ctx: Option<egui::Context>,
    settings: &ShellSettings,
    settings_path: PathBuf,
    profile: LiveProfile,
    credentials: ApiCredentials,
) -> LivePhase {
    let prepared = prepare_account_manager(profile, credentials);
    finish_account_manager_phase(egui_ctx, settings, settings_path, prepared)
}

/// Live `SessionRuntime`s started before the window exists, keyed by account slot.
type EarlyRuntimes = BTreeMap<i32, Result<Arc<SessionRuntime<ErasedRpcClient>>, String>>;

/// The part of the live bootstrap that needs neither the window nor the `egui` context: the
/// Tokio runtime, opening and unlocking `tdata`, and starting each account's `SessionRuntime`
/// (which opens the MTProto connection).
enum PreparedAccountManager {
    Failed(String),
    PasscodeRequired {
        rt: tokio::runtime::Runtime,
        manager: AccountManager,
    },
    Unlocked {
        rt: tokio::runtime::Runtime,
        manager: AccountManager,
        early_runtimes: EarlyRuntimes,
    },
}

fn prepare_account_manager(
    profile: LiveProfile,
    credentials: ApiCredentials,
) -> PreparedAccountManager {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(tg_session::runtime::default_worker_threads())
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            warn!(error = %err, "the runtime could not be started");
            return PreparedAccountManager::Failed(NOT_OPENED.to_owned());
        }
    };
    crate::startup::profiler::mark("live_tokio_rt");

    let opts = WorkingDirOpenOptions::new(profile.working_dir, credentials)
        .with_data_name(profile.data_name)
        .with_environment(profile.environment);
    let mut manager = match AccountManager::open(opts) {
        Ok(m) => m,
        Err(err) => {
            warn!(error = %err, "tdata could not be opened");
            return PreparedAccountManager::Failed(NO_FOLDER.to_owned());
        }
    };
    crate::startup::profiler::mark("live_account_manager_open");

    match manager.needs_passcode() {
        Ok(true) => PreparedAccountManager::PasscodeRequired { rt, manager },
        Ok(false) => match manager.unlock(b"") {
            Ok(()) => {
                crate::startup::profiler::mark("live_account_manager_unlock");
                let early_runtimes = start_account_runtimes(&rt, &manager);
                PreparedAccountManager::Unlocked {
                    rt,
                    manager,
                    early_runtimes,
                }
            }
            Err(err) => {
                warn!(error = %err, "tdata could not be unlocked");
                PreparedAccountManager::Failed(NOT_OPENED.to_owned())
            }
        },
        Err(err) => {
            warn!(error = %err, "it is not known whether tdata has a passcode");
            PreparedAccountManager::Failed(NOT_OPENED.to_owned())
        }
    }
}

fn finish_account_manager_phase(
    egui_ctx: Option<egui::Context>,
    settings: &ShellSettings,
    settings_path: PathBuf,
    prepared: PreparedAccountManager,
) -> LivePhase {
    match prepared {
        PreparedAccountManager::Failed(message) => LivePhase::BootstrapError { message },
        PreparedAccountManager::PasscodeRequired { rt, manager } => {
            let mut page = PasscodeLockWidget::at_start();
            page.set_system_unlock_enabled(manager.core_settings().system_unlock_enabled);
            page.set_windows_hello_verifier(Some(Arc::new(
                tg_platform::windows_hello::WinRtWindowsHelloVerifier::new(),
            )));
            LivePhase::PasscodeRequired {
                rt,
                manager: Box::new(manager),
                page: Box::new(page),
                asks_logout: false,
            }
        }
        PreparedAccountManager::Unlocked {
            rt,
            manager,
            early_runtimes,
        } => build_phase_after_unlock_with(
            egui_ctx,
            settings,
            settings_path,
            &UpdateSnapshot::default(),
            rt,
            manager,
            early_runtimes,
        ),
    }
}

/// Authenticated account slots in `tdata` order.
fn authed_account_slots(manager: &AccountManager) -> Vec<i32> {
    manager
        .account_slots()
        .into_iter()
        .filter(|s| s.user_id.is_some())
        .map(|s| s.index)
        .collect()
}

/// The app's `SessionRuntime` settings. At start tdesktop sends `updates.getState` only and
/// requests the chat list from `stateDone` (`api/api_updates.cpp:258,480-489`); with a fresh state
/// a `getDifference` right after it has nothing to catch up, and the first chat-list page would
/// wait for that extra round trip.
fn live_runtime_config() -> SessionRuntimeConfig {
    SessionRuntimeConfig {
        run_get_difference_on_start: false,
        ..SessionRuntimeConfig::default()
    }
}

/// Starts a live `SessionRuntime` for every authenticated slot, so the MTProto connection, the
/// temporary auth key and its binding are under way before the window is created.
fn start_account_runtimes(rt: &tokio::runtime::Runtime, manager: &AccountManager) -> EarlyRuntimes {
    let mut runtimes = EarlyRuntimes::new();
    for slot in authed_account_slots(manager) {
        let Some(account) = manager.account(slot) else {
            continue;
        };
        let Some(user_id) = account.user_id else {
            continue;
        };
        let started = start_mtproto_erased_on(
            user_id,
            account.rpc.clone(),
            rt.handle().clone(),
            SessionRuntimeConfig {
                initial_self_user: account.self_user.clone(),
                ..live_runtime_config()
            },
        )
        .map(Arc::new)
        .map_err(|err| err.to_string());
        runtimes.insert(slot, started);
    }
    crate::startup::profiler::mark("live_start_mtproto");
    runtimes
}

/// Result of [`LiveBootstrapPrefetch`]: the API credentials from the environment and, when they
/// loaded, the prepared account manager.
type PrefetchedLive = (
    tg_session::Result<ApiCredentials>,
    Option<PreparedAccountManager>,
);

/// Live-mode startup work that runs on a background thread while `eframe` creates the window and
/// the GL context (see [`PreparedAccountManager`]).
pub struct LiveBootstrapPrefetch {
    rx: std::sync::mpsc::Receiver<PrefetchedLive>,
}

impl LiveBootstrapPrefetch {
    /// Starts the prefetch thread for `profile` with the API credentials from
    /// the environment. Returns `None` if the thread cannot be spawned.
    #[must_use]
    pub fn spawn(profile: LiveProfile) -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("live-bootstrap".to_owned())
            .spawn(move || {
                let creds_res = load_api_credentials();
                let prepared = creds_res
                    .as_ref()
                    .ok()
                    .map(|c| prepare_account_manager(profile, c.clone()));
                let _ = tx.send((creds_res, prepared));
            })
            .ok()
            .map(|_| Self { rx })
    }

    fn wait(self) -> Option<PrefetchedLive> {
        self.rx.recv().ok()
    }
}

fn build_phase_after_unlock(
    egui_ctx: Option<egui::Context>,
    settings: &ShellSettings,
    settings_path: PathBuf,
    update_snapshot: &UpdateSnapshot,
    rt: tokio::runtime::Runtime,
    manager: AccountManager,
) -> LivePhase {
    build_phase_after_unlock_with(
        egui_ctx,
        settings,
        settings_path,
        update_snapshot,
        rt,
        manager,
        EarlyRuntimes::new(),
    )
}

fn build_phase_after_unlock_with(
    egui_ctx: Option<egui::Context>,
    settings: &ShellSettings,
    settings_path: PathBuf,
    update_snapshot: &UpdateSnapshot,
    rt: tokio::runtime::Runtime,
    manager: AccountManager,
    mut early_runtimes: EarlyRuntimes,
) -> LivePhase {
    let Some(active_index) = manager.active_index() else {
        return LivePhase::BootstrapError {
            message: NOT_OPENED.to_owned(),
        };
    };

    // Start a live SessionRuntime for EVERY authenticated account slot so inactive accounts
    // remain active in the background (unread counters + notifications), matching tdesktop.
    let authed_slots = authed_account_slots(&manager);

    if !authed_slots.is_empty() {
        let core_settings = manager.core_settings().clone();
        let global_config = manager.global_config().clone();
        let has_passcode = manager.has_local_passcode();

        let mut effective_shell = settings.clone();
        if let Some(restored_pos) = core_window_position_to_shell(core_settings.window_position) {
            effective_shell.window_position = restored_pos;
        }
        let last_window_pos = effective_shell.window_position;

        let mut host = MultiAccountWorkspaceHost::new(effective_shell, settings_path);
        host.set_tdata_dir(manager.working_dir().join("tdata"));
        host.set_update_snapshot(update_snapshot.clone());

        let target_active = if authed_slots.contains(&active_index) {
            active_index
        } else {
            authed_slots[0]
        };

        let mut stored_sessions: BTreeMap<i32, StoredSessionSettings> = BTreeMap::new();
        for &slot in &authed_slots {
            let Some(account) = manager.account(slot) else {
                continue;
            };
            let Some(user_id) = account.user_id else {
                continue;
            };
            info!(
                index = slot,
                user_id = user_id.0,
                main_dc = account.main_dc_id(),
                active = (slot == target_active),
                "resuming saved live session from tdata"
            );
            let started = early_runtimes.remove(&slot).unwrap_or_else(|| {
                start_mtproto_erased_on(
                    user_id,
                    account.rpc.clone(),
                    rt.handle().clone(),
                    live_runtime_config(),
                )
                .map(Arc::new)
                .map_err(|err| err.to_string())
            });
            let runtime = match started {
                Ok(r) => r,
                Err(err) => {
                    warn!(slot, error = %err, "the session could not be started");
                    return LivePhase::BootstrapError {
                        message: NOT_OPENED.to_owned(),
                    };
                }
            };
            let is_premium = account.self_user.as_ref().is_some_and(|u| u.premium);
            if let Some(u) = account.self_user.as_ref() {
                runtime.seed_self_user(u);
            }
            stored_sessions.insert(
                slot,
                manager.load_session_settings(slot).unwrap_or_default(),
            );
            host.add_account(
                slot,
                user_id,
                account.environment == Environment::Test,
                is_premium,
                runtime,
                egui_ctx.as_ref(),
                slot == target_active,
                true,
            );
            host.attach_drafts(slot, &manager);
            host.load_downloads(slot, &manager);
            if let Some(ctx) = egui_ctx.as_ref() {
                crate::live::wallet::install_live_wallet_for_account(ctx, slot, &host, &manager);
            }
        }

        let manager_slot: ManagerSlot = Arc::new(Mutex::new(Some(manager)));
        let verifier = has_passcode.then(|| make_passcode_verifier(&manager_slot));
        let mut last_notify_sync_versions: BTreeMap<i32, u64> = BTreeMap::new();
        let mut live_handles = Vec::new();
        for &slot in &authed_slots {
            let stored = stored_sessions.get(&slot).cloned().unwrap_or_default();
            if let Some(entry) = host.account_mut(slot) {
                let notify_ver = configure_account_workspace_from_tdata(
                    &mut entry.workspace,
                    &stored,
                    &core_settings,
                    &global_config,
                    has_passcode,
                    verifier.clone(),
                    None,
                );
                last_notify_sync_versions.insert(slot, notify_ver);
                live_handles.push(entry.workspace.live_session().handle());
            }
        }
        if let Some(notify_tray) = host.notify_tray_mut() {
            notify_tray.apply_core_settings(&core_settings);
            let now_unix = i64::from(now_unix_i32());
            for handle in live_handles {
                handle.sync_notify_settings_store(notify_tray.settings_store_mut(), now_unix);
            }
        }
        host.set_all_accounts_unread_prefs(
            core_settings.include_muted_counter,
            core_settings.count_unread_messages,
        );

        let mode = host
            .active_workspace()
            .map_or(settings.theme_mode, |ws| ws.controller().theme_mode());
        let active_session = host.active_workspace().map(|ws| ws.live_session());
        crate::live::export::sync_live_export_hooks(egui_ctx.as_ref(), mode, active_session);
        crate::live::themes::sync_live_themes_hooks(egui_ctx.as_ref(), active_session);

        destroy_stale_keys(&rt, &manager_slot);
        return LivePhase::Active(Box::new(LiveActivePhase {
            rt,
            manager: manager_slot,
            host,
            auto_lock: AutoLockController::new(),
            last_persisted_core: core_settings,
            last_persisted_global: global_config,
            last_persisted_sessions: stored_sessions,
            last_notify_sync_versions,
            last_window_pos,
            app_locked: false,
            last_title: String::new(),
        }));
    }

    let Some(account) = manager.account(active_index) else {
        return LivePhase::BootstrapError {
            message: NOT_OPENED.to_owned(),
        };
    };

    let credentials = manager.credentials().clone();
    let bridged_rpc = RuntimeBridgedRpc::new(account.rpc.clone(), rt.handle().clone());
    let mut intro = IntroWidget::with_rpc_client(credentials, bridged_rpc);
    intro.set_test_mode(account.environment == Environment::Test);
    let mut shim = IntroStatusShim::default();
    let initial_proxy_enabled = manager.proxy_settings().is_enabled();
    shim.set_proxy_enabled(initial_proxy_enabled);
    let manager_slot: ManagerSlot = Arc::new(Mutex::new(Some(manager)));
    destroy_stale_keys(&rt, &manager_slot);
    LivePhase::Intro(Box::new(LiveIntroPhase {
        rt,
        manager: manager_slot,
        active_index,
        intro,
        shim,
        proxy_modal: crate::live::shortcuts_wiring::IntroProxyModal::new(),
        background_host: None,
        return_to_slot: None,
        auto_lock: AutoLockController::new(),
    }))
}

fn render_status_screen(
    ui: &mut Ui,
    palette: &Palette,
    heading: &str,
    body: &str,
    show_retry: bool,
    retry_clicked: &mut bool,
) {
    CentralPanel::default()
        .frame(Frame::NONE.fill(palette.window_bg))
        .show(ui, |ui| {
            ui.with_layout(
                Layout::centered_and_justified(egui::Direction::TopDown),
                |ui| {
                    Frame::NONE
                        .fill(palette.window_bg_over)
                        .stroke(Stroke::new(1.0, palette.divider))
                        .corner_radius(10.0)
                        .inner_margin(24.0)
                        .show(ui, |ui| {
                            ui.set_max_width(540.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(heading)
                                        .size(20.0)
                                        .strong()
                                        .color(palette.window_fg),
                                );
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(body)
                                        .size(13.5)
                                        .color(palette.window_sub_text_fg),
                                );
                                ui.add_space(18.0);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button(tg_lang::tr::lng_quit_from_tray()).clicked() {
                                        tg_app_media::tray::window_close::request_quit(ui.ctx());
                                    }
                                    if show_retry
                                        && ui
                                            .button(tg_lang::tr::lng_bot_download_retry())
                                            .clicked()
                                    {
                                        *retry_clicked = true;
                                    }
                                });
                            });
                        });
                },
            );
        });
}

#[cfg(test)]
#[path = "tests_restart.rs"]
mod tests_restart;
