//! What the live program still knows after a restart.

use tg_api::{ApiCredentials, DcId, InvocationError, RpcClient};
use tg_app_core::chat_helpers::backend::ChatHelpersBackend as _;
use tg_data::UserId;
use tg_session::{SessionRuntimeConfig, WorkingDirOpenOptions};
use tg_tl::RemoteCall;

use super::*;
use crate::notifications::manager::NotificationSystem;
use crate::notifications::settings::{NotificationPreferences, NotifySettingsStore};
use crate::tray::MockTrayPlatform;

#[derive(Clone, Default)]
struct NoServer;

impl RpcClient for NoServer {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, _: &R) -> Result<R::Return, Self::Error> {
        Err(InvocationError::Dropped)
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        _: DcId,
        _: &R,
    ) -> Result<R::Return, Self::Error> {
        Err(InvocationError::Dropped)
    }

    fn main_dc_id(&self) -> DcId {
        2
    }

    fn set_main_dc_id(&self, _: DcId) {}
}

/// One run of the program over `dir`, with accounts in the slots 0 and 1.
fn start(dir: &std::path::Path) -> LiveActivePhase {
    let creds = ApiCredentials {
        api_id: 24_680,
        api_hash: "0123456789abcdef0123456789abcdef".to_owned(),
    };
    let manager = AccountManager::open_and_unlock(WorkingDirOpenOptions::new(dir, creds), b"")
        .expect("account manager");
    let system = NotificationSystem::headless(
        NotificationPreferences::default(),
        NotifySettingsStore::default(),
        dir.join("userpics"),
    );
    let mut host = MultiAccountWorkspaceHost::new_headless_with_tray(
        ShellSettings::default(),
        dir.join("shell.json"),
        system,
        Box::new(MockTrayPlatform::default()),
    );
    for slot in [1, 0] {
        let user = UserId(42 + slot as u64);
        let runtime = SessionRuntime::start(
            user,
            ErasedRpcClient::new(NoServer),
            SessionRuntimeConfig {
                init_updates_state: false,
                run_get_difference_on_start: false,
                load_initial_dialogs: false,
                fetch_self_user_on_start: false,
                ..SessionRuntimeConfig::default()
            },
        )
        .expect("runtime");
        host.add_account(
            slot,
            user,
            false,
            false,
            Arc::new(runtime),
            None,
            slot == 0,
            false,
        );
        configure_account_workspace_from_tdata(
            &mut host.account_mut(slot).expect("slot").workspace,
            &StoredSessionSettings::default(),
            manager.core_settings(),
            manager.global_config(),
            false,
            None,
            None,
        );
        host.load_downloads(slot, &manager);
    }
    LiveActivePhase::from_existing_host(
        tokio::runtime::Runtime::new().expect("tokio"),
        Arc::new(Mutex::new(Some(manager))),
        host,
    )
}

fn live(phase: &LiveActivePhase, slot: i32) -> LiveSession {
    phase
        .host
        .account(slot)
        .expect("slot")
        .workspace
        .live_session()
        .clone()
}

#[test]
fn recent_emoji_and_skin_tones_are_there_after_a_restart() {
    let dir = tempfile::tempdir().expect("dir");
    let ctx = egui::Context::default();
    let mut run = start(dir.path());
    let mut panel = live(&run, 0);
    let first = panel.recent_emoji();
    let hidden = first[1].clone();
    assert_ne!(first[0], "🦊");
    // Three times: the order goes by how often an emoji is used.
    for _ in 0..3 {
        panel.record_emoji_used("🦊");
        panel.record_emoji_used("❤\u{fe0f}");
    }
    panel.record_emoji_used("🦊");
    panel.hide_recent_emoji(&hidden);
    panel.save_emoji_variant("👋", tg_chat::emoji::SkinTone::Light);
    let recent = panel.recent_emoji();
    let shown = panel.emoji_variants().clone();
    assert_eq!(recent[..2], ["🦊", "❤\u{fe0f}"]);
    assert!(!recent.contains(&hidden));
    run.tick_settings_and_passcode(&ctx);

    // The other account shows the same ones at once.
    let mut other = live(&run, 1);
    assert_eq!(other.recent_emoji(), recent);
    assert_eq!(*other.emoji_variants(), shown);
    drop((panel, other));
    drop(run);

    let run = start(dir.path());
    let mut panel = live(&run, 0);
    assert_eq!(panel.recent_emoji(), recent);
    assert_eq!(*panel.emoji_variants(), shown);
}

#[test]
fn finished_downloads_are_in_the_list_after_a_restart_while_their_file_is_there() {
    use tg_app_core::info::backend::{DownloadStatus, InfoBackend as _};
    use tg_app_core::media::backend::{MediaBackend as _, MediaItemId, MediaRef};
    use tg_app_core::media::transfers::FileTarget;
    let dir = tempfile::tempdir().expect("dir");
    let ctx = egui::Context::default();
    let mut run = start(dir.path());
    let me = live(&run, 0);
    let peer = tg_data::PeerId::from_user(UserId(77));
    for (id, name) in [(5_u64, "first.pdf"), (6, "second.exe"), (7, "third.txt")] {
        let empty = tg_data::TextWithEntities::default;
        let id_of = tg_data::MsgId(id as i64);
        let mut message =
            tg_data::Message::new_text(peer, id_of, Some(peer), 1_750_000_000, empty());
        let document = tg_data::DocumentData {
            id: tg_data::DocumentId(id),
            file_name: name.to_owned(),
            size: 4,
            dc_id: 2,
            ..tg_data::DocumentData::default()
        };
        message.content = tg_data::MessageContent::Regular {
            text: empty(),
            media: tg_data::MessageMedia::Document(Box::new(document)),
        };
        me.write_session(|session| session.insert_message(message));
        // It is loaded already: there is no server here.
        let key = crate::live::media_cache::document_cache_key(2, id);
        let tag = crate::live::media_cache::MediaCacheTag::Document;
        me.media_cache()
            .put_blob(&key, tag, b"file")
            .expect("cache");
        let item = MediaRef::new(peer.0, id as i32, MediaItemId(id));
        let target = FileTarget::Save(dir.path().join(name));
        assert!(me.start_file_transfer(item, target).is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !me.transfers().is_empty() || !dir.path().join(name).exists() {
            assert!(std::time::Instant::now() < deadline, "{name} is not saved");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    let names = |live: &LiveSession| -> Vec<(String, bool)> {
        let list = live.downloads_list("");
        list.into_iter()
            .map(|e| (e.file_name, e.status == DownloadStatus::Completed))
            .collect()
    };
    let all = names(&me);
    assert_eq!(all.len(), 3);
    run.tick_settings_and_passcode(&ctx);
    drop(me);
    drop(run);

    // One file is changed by hand meanwhile.
    std::fs::write(dir.path().join("third.txt"), "longer now").expect("write");
    let mut run = start(dir.path());
    let me = live(&run, 0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while names(&me).is_empty() {
        assert!(std::time::Instant::now() < deadline, "the list stays empty");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(
        names(&me),
        all[1..],
        "newest first, without the changed file"
    );
    let first = &me.downloads_list("")[0];
    assert_eq!((first.peer_id.0, first.msg_id), (peer.0, 6));
    // Windows may give the folder of the test under its short name.
    let saved = dir.path().join("second.exe").canonicalize().expect("saved");
    let listed = first.local_path.as_deref().expect("a path");
    assert_eq!(
        std::path::Path::new(listed).canonicalize().expect("listed"),
        saved
    );
    assert!(names(&live(&run, 1)).is_empty(), "each account has its own");

    let mut me = me;
    me.clear_completed_downloads().expect("clear");
    run.tick_settings_and_passcode(&ctx);
    drop(me);
    drop(run);
    let run = start(dir.path());
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(names(&live(&run, 0)).is_empty());
}

#[test]
fn story_drafts_are_there_after_a_restart_and_go_with_the_account() {
    use tg_app_media::stories::{SendStoryBox, StoryDraft, StoryUploadMedia};
    let dir = tempfile::tempdir().expect("dir");
    let mut run = start(dir.path());
    let stories = |run: &mut LiveActivePhase| {
        let account = run.host.account_mut(0).expect("slot");
        let host = account.workspace.stories_host_mut();
        host.open_drafts(false);
        host.drafts()
            .iter()
            .map(|draft| draft.id)
            .collect::<Vec<_>>()
    };
    assert!(stories(&mut run).is_empty());
    let account = run.host.account_mut(0).expect("slot");
    let host = account.workspace.stories_host_mut();
    let peer = host.store().self_peer_id();
    let mut composer = SendStoryBox::new(peer, &[]);
    composer.set_media(StoryUploadMedia::Photo {
        bytes: vec![1, 2, 3],
        file_name: "a.jpg".to_owned(),
    });
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = i32::try_from(now.expect("now").as_secs()).expect("i32");
    let draft: StoryDraft = composer.to_draft(0, now);
    let id = host.save_draft(draft).expect("saved");
    drop(run);

    let mut run = start(dir.path());
    assert_eq!(stories(&mut run), [id]);
    run.host.remove_account(0);
    drop(run);
    let mut run = start(dir.path());
    assert!(stories(&mut run).is_empty(), "a log out removes them");
}

const KDF: tg_storage::PasscodeKdf = tg_storage::PasscodeKdf {
    kind: tg_crypto::PasscodeKdfKind::Argon2id,
    memory: 8,
    time: 1,
    parallel: 1,
};

fn synthetic_tl_user(id: i64, first_name: &str, is_self: bool) -> tg_tl::types::User {
    tg_tl::types::User {
        self_: is_self,
        contact: !is_self,
        mutual_contact: false,
        deleted: false,
        bot: false,
        bot_chat_history: false,
        bot_nochats: false,
        verified: false,
        restricted: false,
        min: false,
        bot_inline_geo: false,
        support: false,
        scam: false,
        apply_min_photo: false,
        fake: false,
        bot_attach_menu: false,
        premium: false,
        attach_menu_enabled: false,
        bot_can_edit: false,
        close_friend: false,
        stories_hidden: false,
        stories_unavailable: false,
        contact_require_premium: false,
        bot_business: false,
        bot_has_main_app: false,
        bot_forum_view: false,
        bot_forum_can_manage_topics: false,
        bot_can_manage_bots: false,
        bot_forum_sidebar: false,
        bot_guard: false,
        bot_guestchat: false,
        id,
        access_hash: Some(id * 17 + 1),
        first_name: Some(first_name.to_owned()),
        last_name: None,
        username: None,
        phone: None,
        photo: None,
        status: None,
        bot_info_version: None,
        restriction_reason: None,
        bot_inline_placeholder: None,
        lang_code: None,
        emoji_status: None,
        usernames: None,
        stories_max_id: None,
        color: None,
        profile_color: None,
        bot_active_users: None,
        bot_verification_icon: None,
        send_paid_messages_stars: None,
        linked_community_id: None,
    }
}

/// The program over `run`, with the page of a second login open.
fn adding_an_account(run: LiveActivePhase, dir: &std::path::Path) -> LiveAppHost {
    let mut app = LiveAppHost::bootstrap_with_env_vars(
        None,
        ShellSettings::default(),
        dir.join("shell.json"),
        dir.join("nothing"),
        "data".to_owned(),
        None,
        None,
    );
    app.phase = LivePhase::Active(Box::new(run));
    app.begin_add_account();
    assert_eq!(app.state(), LiveHostState::Intro);
    app
}

fn frame(app: &mut LiveAppHost, ctx: &egui::Context) {
    frame_with(app, ctx, Vec::new());
}

fn frame_with(app: &mut LiveAppHost, ctx: &egui::Context, events: Vec<egui::Event>) {
    let size = egui::Vec2::new(900.0, 700.0);
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        let ctx = ui.ctx().clone();
        app.show(&ctx, ui);
    });
    out.textures_delta.clear();
}

/// Types `passcode` over what is selected in the field and presses Enter.
fn type_passcode(app: &mut LiveAppHost, ctx: &egui::Context, passcode: &str) {
    let key = |pressed| egui::Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    if !passcode.is_empty() {
        frame_with(app, ctx, vec![egui::Event::Text(passcode.to_owned())]);
    }
    frame_with(app, ctx, vec![key(true)]);
    frame_with(app, ctx, vec![key(false)]);
}

/// "Back to …" of the page leads to the chats: it is locked like they are, and stays.
#[test]
fn the_page_of_a_second_login_is_locked_when_nobody_is_there() {
    let dir = tempfile::tempdir().expect("dir");
    let ctx = egui::Context::default();
    let mut run = start(dir.path());
    with_manager(&run.manager, |mgr| {
        // Without an account there is nothing to lock.
        let user = synthetic_tl_user(42, "Ann", true);
        mgr.complete_login(0, &user).expect("login");
        mgr.set_local_passcode_with_kdf(None, b"2468", KDF)
            .expect("a passcode");
        // A frame asks the system how long nobody was here, and a build server is always alone:
        // only the two times given below may lock. The windows hand their setting on, so it is
        // off there too.
        mgr.core_settings_mut().auto_lock = 0;
    });
    let verifier = make_passcode_verifier(&run.manager);
    for slot in [0, 1] {
        let ws = &mut run.host.account_mut(slot).expect("slot").workspace;
        let window = ws.controller_mut();
        window.set_external_passcode_verifier(Some(Arc::clone(&verifier)));
        window
            .main_widget_mut()
            .settings_mut()
            .expect("settings")
            .core_settings
            .auto_lock = 0;
    }
    let mut app = adding_an_account(run, dir.path());
    frame(&mut app, &ctx);
    let LivePhase::Intro(intro) = &mut app.phase else {
        panic!("the page is open");
    };
    let auto_lock = |intro: &LiveIntroPhase, seconds| {
        with_manager(&intro.manager, |mgr| {
            mgr.core_settings_mut().auto_lock = seconds;
        });
    };
    let now = crate::clock::now();
    auto_lock(intro, 60);
    intro.lock_when_idle(Some(Duration::from_secs(59)), now, &ctx);
    assert!(!intro.is_locked());
    intro.lock_when_idle(Some(Duration::from_secs(61)), now, &ctx);
    auto_lock(intro, 0);
    assert!(app.is_passcode_locked());
    frame(&mut app, &ctx);
    assert!(app.is_passcode_locked());

    // The login goes on after the passcode.
    let LivePhase::Intro(intro) = &mut app.phase else {
        panic!("the page waits under the lock");
    };
    let host = intro.background_host.as_mut().expect("the accounts");
    let ws = host.active_workspace_mut().expect("the window");
    ws.controller_mut().clear_passcode_lock();
    frame(&mut app, &ctx);
    assert_eq!(app.state(), LiveHostState::Intro);
    assert!(!app.is_passcode_locked());
}

/// The server ends the session of an account while its person logs in to it once more: the new
/// login stays, and the old account logs out as soon as the window is back.
#[test]
fn a_session_that_ended_during_a_second_login_is_not_the_one_that_stays() {
    let dir = tempfile::tempdir().expect("dir");
    let ctx = egui::Context::default();
    let user = synthetic_tl_user(42, "Ann", true);
    let run = start(dir.path());
    with_manager(&run.manager, |mgr| {
        mgr.complete_login(0, &user).expect("login")
    });
    let first = live(&run, 0);
    let mut app = adding_an_account(run, dir.path());
    let reason = tg_session::LogoutReason::Unauthorized {
        error: "SESSION_REVOKED".to_owned(),
    };
    let ended = SessionEvent::ForceLogout { reason };
    first.bridge_state().push_session_event(ended);
    frame(&mut app, &ctx);
    assert!(first.bridge_state().is_logged_out(), "it is not forgotten");
    assert!(
        !app.go_to_same_account(&user),
        "the new login is the good one"
    );
}

/// Three wrong passcodes are free, then one has to wait, before the first window too.
#[test]
fn the_passcode_of_the_start_cannot_be_guessed_without_a_pause() {
    let dir = tempfile::tempdir().expect("dir");
    let run = start(dir.path());
    with_manager(&run.manager, |mgr| {
        mgr.set_local_passcode_with_kdf(None, b"2468", KDF)
            .expect("a passcode");
    });
    drop(run);
    let mut app = LiveAppHost::bootstrap_with_env_vars(
        None,
        ShellSettings::default(),
        dir.path().join("shell.json"),
        dir.path().to_path_buf(),
        "data".to_owned(),
        Some("24680"),
        Some("0123456789abcdef0123456789abcdef"),
    );
    assert_eq!(app.state(), LiveHostState::PasscodeRequired);
    crate::clock::init_test_clock();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    // The field has the keyboard, and after a wrong passcode the typed one is selected: the next
    // one replaces it.
    for wrong in ["1", "2", "3"] {
        type_passcode(&mut app, &ctx, wrong);
    }
    type_passcode(&mut app, &ctx, "2468");
    assert_eq!(app.state(), LiveHostState::PasscodeRequired, "too soon");
    crate::clock::advance_test_now(Duration::from_secs(6));
    type_passcode(&mut app, &ctx, "");
    assert_ne!(app.state(), LiveHostState::PasscodeRequired);
    crate::clock::reset_test_clock();
}

/// Who forgot the passcode can log out before the first window, after a question.
#[test]
fn one_can_log_out_without_the_passcode_when_the_program_starts() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let dir = tempfile::tempdir().expect("dir");
    let run = start(dir.path());
    with_manager(&run.manager, |mgr| {
        let user = synthetic_tl_user(42, "Ann", true);
        mgr.complete_login(0, &user).expect("login");
        mgr.set_local_passcode_with_kdf(None, b"2468", KDF)
            .expect("a passcode");
    });
    drop(run);
    // What is kept by the number of the user: photos of story drafts and the storage of bots.
    let of_user = ["story_drafts/42/1.jpg", "bot_storage/user_42/1.tdef"];
    let of_user = of_user.map(|name| dir.path().join("tdata").join(name));
    for file in &of_user {
        std::fs::create_dir_all(file.parent().expect("a folder")).expect("a folder");
        std::fs::write(file, b"private").expect("a file");
    }
    let app = LiveAppHost::bootstrap_with_env_vars(
        None,
        ShellSettings::default(),
        dir.path().join("shell.json"),
        dir.path().to_path_buf(),
        "data".to_owned(),
        Some("24680"),
        Some("0123456789abcdef0123456789abcdef"),
    );
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::Vec2::new(900.0, 700.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut LiveAppHost| {
                let ctx = ui.ctx().clone();
                app.show(&ctx, ui);
            },
            app,
        );
    h.run_steps(5);
    let click = |h: &mut egui_kittest::Harness<'_, LiveAppHost>, label: &str| {
        h.get_by_label(label).click();
        h.run_steps(20);
    };
    click(&mut h, &tg_lang::tr::lng_passcode_logout());
    assert!(h.query_by_label(&tg_lang::tr::lng_sure_logout()).is_some());
    click(&mut h, &tg_lang::tr::lng_cancel());
    assert_eq!(h.state().state(), LiveHostState::PasscodeRequired);
    assert!(h.query_by_label(&tg_lang::tr::lng_sure_logout()).is_none());
    click(&mut h, &tg_lang::tr::lng_passcode_logout());
    let sure = tg_lang::tr::lng_settings_logout();
    h.get_all_by_label(&sure)
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .expect("the button of the question")
        .click();
    h.run_steps(20);
    assert_eq!(h.state().state(), LiveHostState::Intro, "a login follows");
    let LivePhase::Intro(intro) = &h.state().phase else {
        panic!("the login is open");
    };
    let left = with_manager(&intro.manager, |mgr| {
        (mgr.accounts_authed_count(), mgr.has_local_passcode())
    });
    assert_eq!(left, Some((0, false)), "nothing of the accounts is left");
    for file in &of_user {
        assert!(!file.exists(), "{} is left", file.display());
    }
}

/// The page of a second login has no bar over it: its back arrow leads to the account that was open.
#[test]
fn the_back_arrow_of_a_second_login_leads_to_the_account() {
    use egui_kittest::kittest::Queryable;
    let dir = tempfile::tempdir().expect("dir");
    let run = start(dir.path());
    with_manager(&run.manager, |mgr| {
        let user = synthetic_tl_user(42, "Ann", true);
        mgr.complete_login(0, &user).expect("login");
    });
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::Vec2::new(900.0, 700.0))
        .with_accessibility_check(false)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, app: &mut LiveAppHost| {
                let ctx = ui.ctx().clone();
                app.show(&ctx, ui);
            },
            adding_an_account(run, dir.path()),
        );
    h.run_steps(5);
    assert_eq!(h.state().state(), LiveHostState::Intro);
    assert!(h.query_by_label_contains("Back to").is_none());
    let back = tg_lang::tr::lng_go_back();
    assert_eq!(h.query_all_by_label(&back).count(), 1);
    h.get_by_label(&back).click();
    h.run_steps(20);
    let LivePhase::Active(active) = &h.state().phase else {
        panic!("the chats are open");
    };
    assert_eq!(active.host.active_slot(), 0);
}

/// A server that never answers.
#[derive(Clone)]
struct Silent;

impl RpcClient for Silent {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, _: &R) -> Result<R::Return, Self::Error> {
        std::future::pending().await
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        _: DcId,
        _: &R,
    ) -> Result<R::Return, Self::Error> {
        std::future::pending().await
    }

    fn main_dc_id(&self) -> DcId {
        2
    }

    fn set_main_dc_id(&self, _: DcId) {}
}

/// A window whose server never answers.
fn silent_window(dir: &std::path::Path) -> LiveActiveWorkspace {
    let runtime = SessionRuntime::start(
        UserId(42),
        ErasedRpcClient::new(Silent),
        SessionRuntimeConfig {
            init_updates_state: false,
            run_get_difference_on_start: false,
            load_initial_dialogs: false,
            fetch_self_user_on_start: false,
            ..SessionRuntimeConfig::default()
        },
    )
    .expect("runtime");
    LiveActiveWorkspace::new_headless(
        LiveSession::new(Arc::new(runtime), 42),
        ShellSettings::default(),
        dir.join("settings.json"),
        false,
    )
}

/// The main menu lists the Mini Apps of the account: it is drawn before they are here.
#[test]
fn the_main_menu_opens_before_its_mini_apps_are_here() {
    let dir = tempfile::tempdir().expect("dir");
    let mut window = silent_window(dir.path());
    let ctx = egui::Context::default();
    window.controller_mut().open_main_menu();
    let started = Instant::now();
    for _ in 0..3 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let ctx = ui.ctx().clone();
            let _ = window.show(&ctx, ui);
        });
        out.textures_delta.clear();
    }
    assert!(window.controller().is_main_menu_open());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the window waited"
    );
}

/// The boxes for a contact and a place open before the server has listed any.
#[test]
fn contacts_and_places_are_listed_when_they_come() {
    use tg_app_core::history::backend::HistoryBackend as _;
    let dir = tempfile::tempdir().expect("dir");
    let window = silent_window(dir.path());
    let started = Instant::now();
    for _ in 0..3 {
        assert!(window.live_session().contacts().is_empty());
        assert!(window.live_session().nearby_venues().is_empty());
        let there = window
            .live_session()
            .nearby_venues_for_coords(1.0, 2.0, "tea");
        assert!(there.is_empty());
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the window waited"
    );
}

/// A live story opens at once: the window does not wait for its name.
#[test]
fn a_live_story_opens_before_the_server_says_what_it_is() {
    let dir = tempfile::tempdir().expect("dir");
    let mut window = silent_window(dir.path());
    let story = VideoStreamDescriptor {
        call_id: 7,
        access_hash: 8,
        peer_id: 9,
        title: "Ann".to_owned(),
        call_link_slug: String::new(),
        join_msg_id: 0,
        rtmp_stream: false,
        stream_url: None,
        stream_dc_id: 0,
        is_live_story: true,
    };
    let started = Instant::now();
    window.open_live_story(story, &egui::Context::default());
    window.poll_live_story_info();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the window waited"
    );
    assert!(window.controller().media_overlay().video_stream().is_some());
}

/// The server does not hear of a log out: the window draws on, and the other account opens after it.
#[test]
fn a_log_out_does_not_hold_the_window() {
    let dir = tempfile::tempdir().expect("dir");
    let ctx = egui::Context::default();
    let creds = ApiCredentials {
        api_id: 24_680,
        api_hash: "0123456789abcdef0123456789abcdef".to_owned(),
    };
    let mut run = start(dir.path());
    // The servers are out of reach: the transport of this one waits for ever.
    let slow = tempfile::tempdir().expect("dir");
    let options = WorkingDirOpenOptions::new(slow.path(), creds)
        .with_transport_factory(Arc::new(tg_mtproto::FakeTransportFactory::new()))
        .with_logout_timeout(Duration::from_millis(1_500))
        .with_destroy_keys_timeout(Duration::from_millis(100));
    let mut manager = AccountManager::open_and_unlock(options, b"").expect("manager");
    for slot in [0, 1] {
        if slot > 0 {
            let added = manager.add_account(Environment::Production);
            assert_eq!(added.ok(), Some(slot));
        }
        let key = tg_crypto::AuthKey::new([0xA1 + slot as u8; 256]);
        let live = manager.account_mut(slot).expect("slot");
        live.client.import_persistent_keys(vec![(2, key)]);
        let user = synthetic_tl_user(42 + i64::from(slot), "Ann", true);
        manager.complete_login(slot, &user).expect("login");
    }
    run.manager = Arc::new(Mutex::new(Some(manager)));
    let mut app = LiveAppHost::bootstrap_with_env_vars(
        None,
        ShellSettings::default(),
        dir.path().join("shell.json"),
        dir.path().join("nothing"),
        "data".to_owned(),
        None,
        None,
    );
    // The account that stays has a window open.
    let other = run.host.account_mut(1).expect("slot");
    other
        .workspace
        .webview_host_mut()
        .open_instant_view_with_error(
            "https://telegra.ph/x",
            tg_app_media::webview::runtime_error::RuntimeErrorKind::InitFailed {
                details: "none".to_owned(),
            },
        );
    app.phase = LivePhase::Active(Box::new(run));
    let started = Instant::now();
    app.perform_logout(0);
    frame(&mut app, &ctx);
    let windows = ctx.memory(|m| {
        let layers = m.areas().visible_layer_ids();
        let above = layers.iter().filter(|l| l.order != egui::Order::Background);
        above.count()
    });
    assert!(windows > 0, "a window that is not drawn is destroyed");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the window waited"
    );
    assert_eq!(app.state(), LiveHostState::LoggingOut);
    while app.state() == LiveHostState::LoggingOut {
        assert!(started.elapsed() < Duration::from_secs(20), "it never ends");
        std::thread::sleep(Duration::from_millis(20));
        frame(&mut app, &ctx);
    }
    assert_eq!(app.state(), LiveHostState::Active);
    let LivePhase::Active(active) = &app.phase else {
        panic!("the other account is open");
    };
    assert_eq!(active.host.slot_indices(), [1]);
    let left = with_manager(&active.manager, |mgr| mgr.account(0).is_none());
    assert_eq!(left, Some(true), "its files are gone");
}

/// Pictures of the passcode page before the first window, of the page of a second login, and of the
/// main menu with several accounts.
#[test]
#[ignore = "captures PNGs under RUSTGRAM_SNAPSHOT_DIR (or temp dir)"]
fn capture_start_pages() {
    let dir = std::env::var_os("RUSTGRAM_SNAPSHOT_DIR").map_or_else(
        || std::env::temp_dir().join("rustgram-snap"),
        std::path::PathBuf::from,
    );
    std::fs::create_dir_all(&dir).expect("folder");
    let shot = |app: LiveAppHost, name: &str, typed: Option<&str>| {
        let mut h = egui_kittest::HarnessBuilder::default()
            .with_size(egui::Vec2::new(900.0, 640.0))
            .with_step_dt(1.0 / 30.0)
            .with_pixels_per_point(2.0)
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .renderer(tg_test_support::serialized_wgpu_renderer())
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .build_ui_state(
                |ui, app: &mut LiveAppHost| {
                    let ctx = ui.ctx().clone();
                    app.show(&ctx, ui);
                },
                app,
            );
        h.run_steps(40);
        if let Some(typed) = typed {
            h.event(egui::Event::Text(typed.to_owned()));
            h.run_steps(2);
            h.key_press(egui::Key::Enter);
            h.run_steps(40);
        }
        let image = h.render().expect("picture");
        image.save(dir.join(format!("{name}.png"))).expect("saved");
    };

    let place = tempfile::tempdir().expect("dir");
    let run = start(place.path());
    with_manager(&run.manager, |mgr| {
        mgr.set_local_passcode_with_kdf(None, b"2468", KDF)
            .expect("a passcode");
    });
    drop(run);
    for (name, typed) in [("start_passcode", None), ("start_wrong", Some("1234"))] {
        let app = LiveAppHost::bootstrap_with_env_vars(
            None,
            ShellSettings::default(),
            place.path().join("shell.json"),
            place.path().to_path_buf(),
            "data".to_owned(),
            Some("24680"),
            Some("0123456789abcdef0123456789abcdef"),
        );
        shot(app, name, typed);
    }

    let place = tempfile::tempdir().expect("dir");
    let mut run = start(place.path());
    with_manager(&run.manager, |mgr| {
        mgr.complete_login(0, &synthetic_tl_user(42, "Ann", true))
            .expect("login");
    });
    shot(adding_an_account(run, place.path()), "add_account", None);
    run = start(place.path());
    run.host
        .active_workspace_mut()
        .expect("window")
        .controller_mut()
        .open_main_menu();
    let mut app = LiveAppHost::bootstrap_with_env_vars(
        None,
        ShellSettings::default(),
        place.path().join("shell.json"),
        place.path().join("nothing"),
        "data".to_owned(),
        None,
        None,
    );
    app.phase = LivePhase::Active(Box::new(run));
    shot(app, "main_menu", None);
}

/// `-testmode` on a new profile must reach the servers, not only the parsed arguments: such a run once
/// opened its login on the production servers.
#[test]
fn a_new_profile_starts_on_the_servers_it_was_opened_with() {
    for environment in [Environment::Test, Environment::Production] {
        let dir = tempfile::tempdir().expect("dir");
        let profile = LiveProfile {
            working_dir: dir.path().to_path_buf(),
            data_name: "data".to_owned(),
            environment,
        };
        let creds = ApiCredentials {
            api_id: 24_680,
            api_hash: "0123456789abcdef0123456789abcdef".to_owned(),
        };
        let PreparedAccountManager::Unlocked { mut manager, .. } =
            prepare_account_manager(profile, creds)
        else {
            panic!("a new profile has no passcode");
        };
        let first = manager.active_account().expect("the first account");
        assert_eq!(first.environment, environment);

        let added = manager
            .add_account(manager.default_environment())
            .expect("a second account");
        let added = manager.account(added).expect("the second account");
        assert_eq!(added.environment, environment);
    }
}
