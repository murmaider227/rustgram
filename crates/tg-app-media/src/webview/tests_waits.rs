//! Mini Apps and Instant View while the server is slow, refuses or answers a closed window.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};
use tg_app_core::stand_in::types::PeerId;
use tg_theme::Palette as TgPalette;
use tg_webview::{HostEvent, WebMessage};

use crate::webview::AppWebViewHost;
use crate::webview::backend::{
    AppWebViewEvent, BotInfo, ClipboardAccess, ExternalOpener, IvPageBundle, MiniAppOrigin,
    MiniAppSource, PreparedInlineMessageInfo, WebViewBackend, WebViewBackendError, WebViewJob,
    WebViewLaunchInfo, WebViewRequest,
};
use crate::webview::mini_app::{ActiveMiniAppModal, MiniAppWindow};
use crate::webview::mock::{
    MockWebViewBackend, SAMPLE_BOT_ID, SAMPLE_IV_SECOND_URL, SAMPLE_IV_URL,
};

type Answer<T> = Result<T, WebViewBackendError>;

#[derive(Default)]
struct Server {
    /// What was asked and is not answered.
    jobs: Vec<WebViewJob>,
    /// The names of the requests that were answered.
    asked: Vec<&'static str>,
    refuses: bool,
    /// The pages that are here.
    pages: Vec<String>,
    /// Queries whose result the bot has sent.
    sent: Vec<u64>,
    /// Queries that nobody uses any more.
    closed: Vec<u64>,
}

/// A session whose server answers when the test says so.
#[derive(Clone, Default)]
struct Later(Arc<Mutex<Server>>);

impl Later {
    /// The server answers everything it was asked.
    fn answer(&self) {
        let jobs = std::mem::take(&mut self.0.lock().expect("server").jobs);
        for job in jobs {
            job(&mut self.clone());
        }
    }

    fn refuses(&self, refuses: bool) {
        self.0.lock().expect("server").refuses = refuses;
    }

    fn waiting(&self) -> usize {
        self.0.lock().expect("server").jobs.len()
    }

    fn times(&self, name: &str) -> usize {
        let server = self.0.lock().expect("server");
        server.asked.iter().filter(|asked| **asked == name).count()
    }

    fn ask<T>(&self, name: &'static str, answer: impl FnOnce() -> Answer<T>) -> Answer<T> {
        let mut server = self.0.lock().expect("server");
        server.asked.push(name);
        if server.refuses {
            return Err(WebViewBackendError::new("REFUSED", "REFUSED"));
        }
        drop(server);
        answer()
    }
}

impl WebViewBackend for Later {
    fn run_webview_later(&mut self, job: WebViewJob) -> Option<WebViewJob> {
        self.0.lock().expect("server").jobs.push(job);
        None
    }

    fn known_bot(&self, bot_id: u64) -> Option<BotInfo> {
        Some(launch(bot_id).bot)
    }

    fn fetch_iv_page(&self, url: &str, id: Option<i64>) -> Answer<Option<IvPageBundle>> {
        if !self
            .0
            .lock()
            .expect("server")
            .pages
            .iter()
            .any(|page| page == url)
        {
            return Err(WebViewBackendError::new("NOT_LOADED", "NOT_LOADED"));
        }
        self.ask("page", || MockWebViewBackend::new().fetch_iv_page(url, id))
    }

    fn is_iv_page_loading(&self, url: &str) -> bool {
        let server = self.0.lock().expect("server");
        !server.pages.iter().any(|page| page == url)
    }

    fn request_web_view(&mut self, request: WebViewRequest) -> Answer<WebViewLaunchInfo> {
        let mut page = launch(request.bot_id);
        page.query_id = request.bot_id;
        page.origin = request.origin;
        self.ask("open", || Ok(page))
    }

    fn close_web_view(&mut self, query: u64) {
        self.0.lock().expect("server").closed.push(query);
        let _ = self.ask("closed", || Ok(()));
    }

    fn send_web_app_data(&mut self, _: u64, button: &str, _: &str) -> Answer<()> {
        assert_eq!(button, "Order", "the text of the button, not of the page");
        self.ask("data", || Ok(()))
    }

    fn is_web_view_result_sent(&self, query_id: u64) -> bool {
        self.0.lock().expect("server").sent.contains(&query_id)
    }

    fn invoke_custom_method(&mut self, _: u64, _: &str, params: Value) -> Result<Value, String> {
        self.ask("method", || Ok(params)).map_err(|err| err.message)
    }

    fn join_channel(&mut self, _: i64) -> Answer<()> {
        self.ask("join", || Ok(()))
    }

    fn remove_bot_from_menu(&mut self, _: u64) -> Answer<()> {
        self.ask("remove", || Ok(()))
    }

    fn get_prepared_inline_message(
        &mut self,
        _: u64,
        prepared_id: &str,
    ) -> Answer<PreparedInlineMessageInfo> {
        self.ask("prepared", || {
            Ok(PreparedInlineMessageInfo {
                prepared_id: prepared_id.to_owned(),
                query_id: 5,
                result_id: "r".to_owned(),
                preview_title: "Receipt".to_owned(),
                preview_text: "Paid".to_owned(),
                allowed_peer_types: Vec::new(),
            })
        })
    }

    fn send_prepared_inline_message(&mut self, _: u64, _: PeerId, _: i64, _: &str) -> Answer<()> {
        self.ask("send", || Ok(()))
    }

    fn can_send_message(&mut self, _: u64) -> Answer<bool> {
        self.ask("may write", || Ok(false))
    }

    fn allow_send_message(&mut self, _: u64) -> Answer<bool> {
        self.ask("allow", || Ok(true))
    }
}

/// Keeps what was opened outside.
#[derive(Clone, Default)]
struct Outside(Arc<Mutex<Vec<String>>>);

impl ExternalOpener for Outside {
    fn open_url(&self, url: &str) -> Result<(), String> {
        self.0.lock().expect("opened").push(url.to_owned());
        Ok(())
    }

    fn open_mailto(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct NoClipboard;

impl ClipboardAccess for NoClipboard {
    fn read_text(&self) -> Option<String> {
        None
    }

    fn write_text(&self, _: &str) -> bool {
        true
    }
}

const PAGE: &str = "https://bot.example/app";

fn launch(bot_id: u64) -> WebViewLaunchInfo {
    WebViewLaunchInfo {
        bot: BotInfo {
            id: bot_id,
            username: format!("bot_{bot_id}"),
            title: format!("Bot {bot_id}"),
            verified: false,
            in_attach_menu: true,
            in_main_menu: false,
            allow_clipboard_read: false,
            is_game: false,
        },
        url: PAGE.to_owned(),
        query_id: 0,
        same_origin: true,
        fullscreen: false,
        local_routes: None,
        origin: MiniAppOrigin::in_chat(MiniAppSource::ReplyButton, PeerId::from_user(bot_id))
            .with_text("Order"),
    }
}

fn request(bot_id: u64) -> WebViewRequest {
    WebViewRequest {
        bot_id,
        start_param: None,
        url_override: None,
        fullscreen: false,
        theme_params_json: "{}".to_owned(),
        origin: Default::default(),
    }
}

struct App {
    win: MiniAppWindow,
    server: Later,
}

impl App {
    fn new() -> Self {
        Self {
            win: MiniAppWindow::new(launch(SAMPLE_BOT_ID)),
            server: Later::default(),
        }
    }

    /// An app that was opened there.
    fn opened(origin: MiniAppOrigin) -> Self {
        let mut page = launch(SAMPLE_BOT_ID);
        page.origin = origin;
        Self {
            win: MiniAppWindow::new(page),
            server: Later::default(),
        }
    }

    /// The page posts an event.
    fn posts(&mut self, event: &Value) -> Vec<AppWebViewEvent> {
        let msg = WebMessage {
            text: event.to_string(),
            source_url: PAGE.to_owned(),
        };
        self.win.handle_web_message(
            &msg,
            &TgPalette::default(),
            &mut self.server.clone(),
            &Outside::default(),
            &NoClipboard,
            Instant::now(),
        )
    }

    fn click(&mut self, button: &str) -> Vec<AppWebViewEvent> {
        self.win.resolve_active_modal(
            button,
            &mut self.server.clone(),
            &Outside::default(),
            Instant::now(),
        )
    }

    /// The server answers, and the next frame takes it.
    fn answer(&mut self) -> Vec<AppWebViewEvent> {
        self.server.answer();
        self.win.take_answers()
    }

    /// The box "Send this message" with a chosen chat.
    fn with_prepared_message() -> Self {
        let mut app = Self::new();
        app.posts(&json!(["web_app_send_prepared_message", { "id": "7" }]));
        assert!(!app.win.promote_next_modal_headless(), "asked first");
        app.answer();
        assert!(app.win.promote_next_modal_headless());
        assert!(app.win.set_prepared_message_recipient(PeerId(3), "Ann"));
        app
    }

    fn chosen(&self) -> Option<&str> {
        match self.win.active_modal()? {
            ActiveMiniAppModal::ConfirmPreparedMessage(prompt) => {
                prompt.recipient.as_ref().map(|(_, name)| name.as_str())
            }
            _ => None,
        }
    }
}

fn sent(events: &[HostEvent]) -> usize {
    let is_sent = |event: &&HostEvent| matches!(event, HostEvent::PreparedMessageSent);
    events.iter().filter(is_sent).count()
}

fn is_told(events: &[AppWebViewEvent]) -> bool {
    let is_toast = |event: &AppWebViewEvent| matches!(event, AppWebViewEvent::Toast { .. });
    events.iter().any(is_toast)
}

#[test]
fn a_prepared_message_is_sent_once_and_its_box_stays_until_then() {
    let mut app = App::with_prepared_message();
    app.click("send");
    app.click("send");
    assert_eq!(app.server.waiting(), 1);
    assert_eq!(app.chosen(), Some("Ann"));
    let events = app.answer();
    assert!(matches!(
        events[..],
        [AppWebViewEvent::PreparedMessageSent { .. }]
    ));
    assert!(app.win.active_modal().is_none());
    assert_eq!(app.server.times("send"), 1);
    assert_eq!(sent(&app.win.drain_emitted_host_events()), 1);
}

#[test]
fn a_refused_prepared_message_keeps_the_chosen_chat() {
    let mut app = App::with_prepared_message();
    app.server.refuses(true);
    app.click("send");
    app.answer();
    assert_eq!(app.chosen(), Some("Ann"));
    let failed = |event: &HostEvent| matches!(event, HostEvent::PreparedMessageFailed { .. });
    let events = app.win.drain_emitted_host_events();
    assert!(!events.iter().any(failed), "it may still be sent");
    // Closing it now tells the page why.
    app.click("cancel");
    let error = "MESSAGE_SEND_FAILED".to_owned();
    let events = app.win.drain_emitted_host_events();
    assert!(events.contains(&HostEvent::PreparedMessageFailed { error }));
}

#[test]
fn an_answer_after_the_box_was_closed_counts_and_leaves_the_next_box_alone() {
    let mut app = App::with_prepared_message();
    app.click("send");
    app.click("cancel");
    assert!(app.win.active_modal().is_none());
    app.posts(&json!(["web_app_request_phone", {}]));
    assert!(app.win.promote_next_modal_headless());
    app.answer();
    assert_eq!(sent(&app.win.drain_emitted_host_events()), 1);
    assert!(matches!(
        app.win.active_modal(),
        Some(ActiveMiniAppModal::ConfirmPhone)
    ));
}

#[test]
fn a_page_that_asks_twice_whether_it_may_write_opens_one_box() {
    let mut app = App::new();
    app.posts(&json!(["web_app_request_write_access", {}]));
    app.posts(&json!(["web_app_request_write_access", {}]));
    app.answer();
    assert_eq!(app.win.pending_modals().len(), 1);
    assert!(app.win.promote_next_modal_headless());
    app.server.refuses(true);
    app.click("allow");
    app.answer();
    let refused = HostEvent::WriteAccessRequested {
        status: tg_webview::AccessRequestStatus::Cancelled,
    };
    assert!(app.win.drain_emitted_host_events().contains(&refused));
    assert!(app.win.active_modal().is_none());
}

#[test]
fn data_that_was_not_sent_is_told_after_the_window_closed_itself() {
    let mut app = App::new();
    app.posts(&json!(["web_app_data_send", { "data": "order" }]));
    assert!(!app.win.is_open() || app.win.is_waiting());
    app.win.close_immediately();
    app.server.refuses(true);
    let events = app.answer();
    assert!(is_told(&events), "{events:?}");
    assert!(!app.win.is_waiting());
}

fn host(server: &Later, outside: &Outside) -> AppWebViewHost {
    AppWebViewHost::with_dependencies(
        Box::new(server.clone()),
        Box::new(outside.clone()),
        Box::new(NoClipboard),
    )
}

#[test]
fn a_mini_app_opens_at_once_and_a_closed_one_stays_closed() {
    let server = Later::default();
    let mut host = host(&server, &Outside::default());
    host.open_mini_app(request(1));
    assert!(host.mini_app().expect("open").waits_for_page());
    server.answer();
    host.show_opened();
    assert!(!host.mini_app().expect("open").waits_for_page());

    // Another one is opened, and a third before the server has answered.
    host.open_mini_app(request(2));
    host.open_mini_app(request(3));
    server.answer();
    host.show_opened();
    assert_eq!(host.mini_app().expect("open").bot().id, 3);

    host.open_mini_app(request(4));
    host.close_mini_app();
    server.answer();
    host.show_opened();
    assert!(host.mini_app().is_none());
}

#[test]
fn a_mini_app_the_server_refuses_is_told_and_its_window_goes_away() {
    let server = Later::default();
    let mut host = host(&server, &Outside::default());
    host.open_mini_app(request(1));
    server.refuses(true);
    server.answer();
    host.show_opened();
    assert!(host.mini_app().is_none());
    assert!(is_told(&host.take_events()));
}

#[test]
fn the_article_that_was_clicked_last_is_shown() {
    let (server, outside) = (Later::default(), Outside::default());
    let come = |url: &str| {
        let mut server = server.0.lock().expect("server");
        server.pages.push(url.to_owned());
    };
    let mut host = host(&server, &outside);
    let ctx = egui::Context::default();
    let frame = |host: &mut AppWebViewHost| {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            host.update_and_render(ui.ctx(), Default::default());
        });
        out.textures_delta.clear();
    };
    host.open_instant_view(SAMPLE_IV_URL, None, None);
    frame(&mut host);
    assert!(host.instant_view().is_none(), "it is still loading");
    come(SAMPLE_IV_URL);
    frame(&mut host);
    let shown = |host: &AppWebViewHost| {
        let article = host.instant_view().expect("open");
        article.controller().current_url().to_owned()
    };
    let first = shown(&host);

    let none = "https://example.test/none";
    for url in [none, SAMPLE_IV_SECOND_URL] {
        host.open_instant_view(url, None, None);
        frame(&mut host);
    }
    assert_eq!(shown(&host), first, "it stays until the next one is here");
    come(none);
    come(SAMPLE_IV_SECOND_URL);
    frame(&mut host);
    assert_ne!(shown(&host), first);
    assert!(outside.0.lock().expect("opened").is_empty());
}

/// How often the page was told `event`.
fn told(app: &mut App, event: fn(&HostEvent) -> bool) -> usize {
    let events = app.win.drain_emitted_host_events();
    events.iter().filter(|told| event(told)).count()
}

fn boxes(app: &App) -> usize {
    app.win.pending_modals().len() + usize::from(app.win.active_modal().is_some())
}

#[test]
fn data_is_sent_once_and_the_window_closes() {
    let mut app = App::new();
    for _ in 0..3 {
        app.posts(&json!(["web_app_data_send", { "data": "order" }]));
    }
    assert_eq!(app.server.waiting(), 1);
    assert!(!app.win.is_open());
}

#[test]
fn a_page_that_asks_without_end_does_not_hold_all_threads_of_the_session() {
    let mut app = App::new();
    for number in 0..100 {
        let request = json!({
            "req_id": number.to_string(),
            "method": "getStorageValues",
            "params": {},
        });
        app.posts(&json!(["web_app_invoke_custom_method", request]));
    }
    let running = app.server.waiting();
    assert!(running <= 10, "{running} at a time");
    for _ in 0..100 {
        app.answer();
        app.posts(&json!(["web_app_request_viewport", {}]));
    }
    assert_eq!(app.server.times("method"), 100, "every one is asked");
}

#[test]
fn a_page_cannot_bury_the_question_whether_to_close_it() {
    let mut app = App::new();
    app.posts(&json!(["web_app_setup_closing_behavior", { "need_confirmation": true }]));
    for _ in 0..50 {
        app.posts(&json!(["web_app_request_phone", {}]));
        app.posts(&json!(["web_app_open_scan_qr_popup", {}]));
        app.posts(&json!(["web_app_request_write_access", {}]));
    }
    app.answer();
    assert!(boxes(&app) < 5, "{} boxes", boxes(&app));
    assert!(!app.win.request_close());
    assert!(!app.win.request_close(), "asked once");
    assert!(app.win.promote_next_modal_headless());
    let first = app.win.active_modal();
    assert!(matches!(first, Some(ActiveMiniAppModal::ConfirmClose)));
    let refused = |event: &HostEvent| matches!(event, HostEvent::PhoneRequested { .. });
    assert!(told(&mut app, refused) > 0, "the page hears no");
}

#[test]
fn a_page_hears_how_its_invoice_ended() {
    let mut app = App::new();
    app.posts(&json!(["web_app_open_invoice", { "slug": "abc" }]));
    app.win.invoice_closed("other", "paid");
    let closed = |event: &HostEvent| matches!(event, HostEvent::InvoiceClosed { .. });
    assert_eq!(told(&mut app, closed), 0);
    app.win.invoice_closed("abc", "paid");
    app.win.invoice_closed("abc", "paid");
    assert_eq!(told(&mut app, closed), 1);
}

#[test]
fn a_link_that_was_opened_long_after_a_click_is_asked_about() {
    let mut app = App::new();
    let click = Instant::now().checked_sub(std::time::Duration::from_secs(60));
    app.win.clicked_at(click.expect("a minute ago"));
    app.posts(&json!(["web_app_open_link", { "url": "https://example.com/" }]));
    assert_eq!(boxes(&app), 1);
}

#[test]
fn a_closed_mini_app_is_not_kept_alive() {
    let server = Later::default();
    let mut host = host(&server, &Outside::default());
    host.open_mini_app(request(1));
    server.answer();
    host.show_opened();
    host.close_mini_app();
    assert_eq!(server.times("closed"), 1);
    // The person did not wait for this one.
    host.open_mini_app(request(2));
    host.mini_app_mut().expect("open").close_immediately();
    server.answer();
    host.show_opened();
    assert_eq!(server.times("closed"), 2);
}

const CHAT: PeerId = PeerId(3);

#[test]
fn only_a_page_of_a_reply_button_sends_data() {
    let own = PeerId::from_user(SAMPLE_BOT_ID);
    let places = [
        MiniAppOrigin::default(),
        MiniAppOrigin::in_chat(MiniAppSource::InlineButton, own),
        MiniAppOrigin::in_chat(MiniAppSource::BotMenu, own),
        MiniAppOrigin::in_chat(MiniAppSource::AttachMenu, CHAT),
        // A keyboard in a group: the bot would not know whom it is from.
        MiniAppOrigin::in_chat(MiniAppSource::ReplyButton, CHAT),
    ];
    for place in places {
        let mut app = App::opened(place.clone());
        app.posts(&json!(["web_app_setup_main_button", { "is_visible": true, "text": "Pay" }]));
        app.posts(&json!(["web_app_data_send", { "data": "order" }]));
        app.answer();
        assert_eq!(app.server.times("data"), 0, "{place:?}");
        assert!(app.win.is_open(), "{place:?}");
    }
    let mut app = App::new();
    app.posts(&json!(["web_app_data_send", { "data": "order" }]));
    app.answer();
    assert_eq!(app.server.times("data"), 1);
}

#[test]
fn a_link_to_a_wallet_waits_for_a_click() {
    let wallets = [
        "/wallet",
        "/sendgrams?startapp=tonconnect-v__2",
        "/resolve?domain=wallet",
    ];
    for path in &wallets[..2] {
        let mut app = App::new();
        let open = json!(["web_app_open_tg_link", { "path_full": path }]);
        assert!(app.posts(&open).is_empty(), "{path}");
        assert!(app.posts(&open).is_empty(), "{path}");
        assert_eq!(app.win.pending_modals().len(), 1, "one question");
        assert!(app.win.promote_next_modal_headless());
        assert!(app.click("cancel").is_empty());

        app.posts(&open);
        assert!(app.win.promote_next_modal_headless());
        let opened = app.click("open");
        assert!(matches!(
            opened[..],
            [AppWebViewEvent::OpenTelegramLink { .. }]
        ));
        assert!(app.win.is_open(), "the page stays");

        app.win.clicked_at(Instant::now());
        assert_eq!(app.posts(&open).len(), 1, "a click is enough");
        assert!(app.posts(&open).is_empty(), "for one link");
    }
    let mut app = App::new();
    for path in [
        "/durov",
        "/wallet?start=1",
        "/shop?startapp=tonconnect-v__2",
        wallets[2],
    ] {
        let open = json!(["web_app_open_tg_link", { "path_full": path }]);
        assert_eq!(app.posts(&open).len(), 1, "{path}");
    }
}

/// Every way to the wallet that the links of the window know: a page fills in no transfer by itself.
#[test]
fn no_link_goes_around_the_question_to_the_wallet() {
    for path in [
        "/sendgrams",
        "/sendgrams/",
        "/sendgrams?to=EQabc&amount=100",
        "/sendgrams/?to=EQabc&amount=100",
        "/SendGrams#x",
        "/shop?domain=sendgrams&startapp=tonconnect-v__2",
        "/sendgrams/x?startapp=tonconnect-v__2",
        "/sendgrams?startapp=x&startapp=tonconnect-v__2",
    ] {
        let mut app = App::new();
        let open = json!(["web_app_open_tg_link", { "path_full": path }]);
        assert!(app.posts(&open).is_empty(), "{path}");
        assert_eq!(app.win.pending_modals().len(), 1, "{path}");
    }
}

#[test]
fn a_query_goes_to_the_chat_the_app_was_opened_in() {
    let mut app = App::opened(MiniAppOrigin::in_chat(MiniAppSource::AttachMenu, CHAT));
    let events = app.posts(&json!(["web_app_switch_inline_query", { "query": "cats" }]));
    assert!(matches!(
        &events[..],
        [AppWebViewEvent::SwitchInlineQuery { chat: Some(CHAT), query, .. }] if query == "cats"
    ));
    assert!(!app.win.is_open());

    let mut app = App::opened(MiniAppOrigin::in_chat(MiniAppSource::AttachMenu, CHAT));
    let ask = json!(["web_app_switch_inline_query", { "query": "", "chat_types": ["users"] }]);
    let events = app.posts(&ask);
    assert!(matches!(
        events[..],
        [AppWebViewEvent::SwitchInlineQuery { chat: None, .. }]
    ));
}

/// One frame of the windows of `host`.
fn frame(host: &mut AppWebViewHost) {
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        host.render_windows(ui.ctx(), tg_app_core::stand_in::theme::ThemeMode::Day);
    });
    output.textures_delta.clear();
}

#[test]
fn the_window_closes_when_the_bot_has_sent_the_result() {
    let server = Later::default();
    let mut host = host(&server, &Outside::default());
    host.open_mini_app(request(7));
    server.answer();
    frame(&mut host);
    assert!(host.mini_app().is_some_and(|app| app.query_id() == 7));
    server.0.lock().expect("server").sent.push(8);
    frame(&mut host);
    assert!(host.mini_app().is_some(), "the result of another page");
    server.0.lock().expect("server").sent.push(7);
    frame(&mut host);
    assert!(host.mini_app().is_none());
}

/// The server prolongs a query from its answer on: also for a page nobody waits for any more.
#[test]
fn a_mini_app_that_was_replaced_before_it_came_is_not_kept_alive() {
    let server = Later::default();
    let closed = || std::mem::take(&mut server.0.lock().expect("server").closed);
    let new_host = || {
        AppWebViewHost::with_dependencies(
            Box::new(server.clone()),
            Box::new(Outside::default()),
            Box::new(NoClipboard),
        )
    };
    // The answers come after the second click.
    let mut host = new_host();
    host.open_mini_app(request(1));
    host.open_mini_app(request(2));
    server.answer();
    host.show_opened();
    assert_eq!(host.mini_app().expect("the second").query_id(), 2);
    assert_eq!(closed(), [1]);

    // The first one has come, but no frame has seen it.
    host.open_mini_app(request(3));
    assert_eq!(closed(), [2]);
    server.answer();
    host.open_mini_app(request(4));
    assert_eq!(closed(), [3]);
    server.answer();
    host.set_passcode_locked(true);
    assert_eq!(closed(), [4]);
    host.set_passcode_locked(false);

    // One that is shown is ended once.
    host.open_mini_app(request(5));
    server.answer();
    host.show_opened();
    assert_eq!(closed(), [0_u64; 0]);
    host.close_mini_app();
    assert_eq!(closed(), [5]);
}
