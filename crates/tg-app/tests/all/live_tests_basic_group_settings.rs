//! "Edit group" of a basic group in the real window: a setting only a supergroup has turns the group
//! into one (`ApiWrap::migrateChat`), and the box, the chat, the profile, the chat list and the
//! unsent text go on with the supergroup.
//!
//! An in-process fake server with synthetic peers; no network.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tempfile::TempDir;
use tg_api::rpc::RpcError;
use tg_api::{DcId, InvocationError, RpcClient};
use tg_app::boxes::BoxKind;
use tg_app::boxes::edit_peer::EditPeerInfoBoxState;
use tg_app::history::backend::HistoryBackend;
use tg_app::info::backend::InfoBackend;
use tg_app::live::{ErasedRpcClient, LiveSession};
use tg_app::stand_in::backend::Backend;
use tg_app::stand_in::settings::ShellSettings;
use tg_app::stand_in::types::{FilterId, MsgId, PeerId};
use tg_app::window::controller::WindowController;
use tg_app::window::section::{SectionMemento, SectionShow};
use tg_app_core::history::sections_model::ThreadKey;
use tg_data::{
    ChannelId, Chat, ChatFlags, ChatId, LoadedStatus, Message, MsgId as DataMsgId,
    PeerId as DataPeerId, PeerUpdateFlags, User, UserId as DataUserId,
};
use tg_session::{SessionRuntime, SessionRuntimeConfig};
use tg_tl::{
    Deserializable, Identifiable, RemoteCall, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use crate::common::build_widget_harness;
use crate::send_wait::wait_screen;

const OLD: u64 = 7001;
const NEW: u64 = 7100;

type Answer = Result<Vec<u8>, InvocationError>;

/// Answers every request of a kind the same way.
#[derive(Clone, Default)]
struct FakeServer {
    answers: Arc<Mutex<HashMap<u32, Answer>>>,
    asked: Arc<Mutex<Vec<u32>>>,
    /// Requests wait for their answers while this is set.
    slow: Arc<std::sync::atomic::AtomicBool>,
}

impl FakeServer {
    fn answer<F: Identifiable>(&self, answer: &impl Serializable) {
        let answer = Ok(answer.to_bytes());
        self.answers
            .lock()
            .unwrap()
            .insert(F::CONSTRUCTOR_ID, answer);
    }

    fn refuse<F: Identifiable>(&self, name: &str) {
        let error = InvocationError::Rpc(RpcError::new(400, name));
        self.answers
            .lock()
            .unwrap()
            .insert(F::CONSTRUCTOR_ID, Err(error));
    }

    fn be_slow(&self, slow: bool) {
        self.slow.store(slow, std::sync::atomic::Ordering::Release);
    }

    fn times_asked<F: Identifiable>(&self) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|c| **c == F::CONSTRUCTOR_ID).count()
    }
}

impl RpcClient for FakeServer {
    type Error = InvocationError;

    async fn invoke<R: RemoteCall + Send + Sync>(&self, req: &R) -> Result<R::Return, Self::Error> {
        let bytes = req.to_bytes();
        let ctor = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        self.asked.lock().unwrap().push(ctor);
        while self.slow.load(std::sync::atomic::Ordering::Acquire) {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        let answer = self.answers.lock().unwrap().get(&ctor).cloned();
        let raw = answer.unwrap_or(Err(InvocationError::Dropped))?;
        R::Return::from_bytes(&raw).map_err(|e| InvocationError::Deserialize(e.to_string()))
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        _dc: DcId,
        req: &R,
    ) -> Result<R::Return, Self::Error> {
        self.invoke(req).await
    }

    fn main_dc_id(&self) -> DcId {
        2
    }

    fn set_main_dc_id(&self, _dc_id: DcId) {}
}

fn updates(chats: Vec<tl_enums::Chat>) -> tl_enums::Updates {
    tl_enums::Updates::Updates(tl_types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats,
        date: 1_700_000_100,
        seq: 0,
    })
}

/// The supergroup the group becomes.
fn supergroup() -> tl_types::Channel {
    tl_types::Channel {
        creator: true,
        left: false,
        broadcast: false,
        verified: false,
        megagroup: true,
        restricted: false,
        signatures: false,
        min: false,
        scam: false,
        has_link: false,
        has_geo: false,
        slowmode_enabled: false,
        call_active: false,
        call_not_empty: false,
        fake: false,
        gigagroup: false,
        noforwards: false,
        join_to_send: false,
        join_request: false,
        forum: false,
        stories_hidden: false,
        stories_hidden_min: false,
        stories_unavailable: false,
        signature_profiles: false,
        autotranslation: false,
        broadcast_messages_allowed: false,
        monoforum: false,
        forum_tabs: false,
        forum_sidebar: false,
        in_news: false,
        id: NEW as i64,
        access_hash: Some(77),
        title: "Weekend plans".to_owned(),
        username: None,
        photo: tl_enums::ChatPhoto::Empty,
        date: 1_700_000_100,
        restriction_reason: None,
        admin_rights: None,
        banned_rights: None,
        default_banned_rights: None,
        participants_count: Some(4),
        usernames: None,
        stories_max_id: None,
        color: None,
        profile_color: None,
        emoji_status: None,
        level: None,
        subscription_until_date: None,
        bot_verification_icon: None,
        send_paid_messages_stars: None,
        linked_monoforum_id: None,
        linked_community_id: None,
        pinned_msg_id: None,
    }
}

/// `messages.migrateChat`: the old group points to the supergroup.
fn migration() -> tl_enums::Updates {
    let old = tl_types::Chat {
        creator: true,
        left: false,
        deactivated: true,
        call_active: false,
        call_not_empty: false,
        noforwards: false,
        id: OLD as i64,
        title: "Weekend plans".to_owned(),
        photo: tl_enums::ChatPhoto::Empty,
        participants_count: 4,
        date: 1_700_000_000,
        version: 2,
        migrated_to: Some(tl_enums::InputChannel::InputChannel(
            tl_types::InputChannel {
                channel_id: NEW as i64,
                access_hash: 77,
            },
        )),
        admin_rights: None,
        default_banned_rights: None,
    };
    let new = supergroup();
    updates(vec![
        tl_enums::Chat::Chat(old),
        tl_enums::Chat::Channel(new),
    ])
}

struct Window {
    server: FakeServer,
    live: LiveSession,
    ctrl: WindowController,
    _rt: tokio::runtime::Runtime,
    _dir: TempDir,
}

fn old() -> PeerId {
    PeerId::from_chat(OLD)
}

fn new() -> PeerId {
    PeerId::from_channel(NEW)
}

fn add_message(live: &LiveSession, id: i64, peer: DataPeerId, text: &str) {
    live.write_session(|s| {
        let from = DataPeerId::from_user(DataUserId(100));
        let date = 1_700_000_000 + id as i32;
        let text = tg_data::TextWithEntities::plain(text);
        s.set_history_folder(peer, None);
        s.apply_sent_or_new_message(Message::new_text(
            peer,
            DataMsgId(id),
            Some(from),
            date,
            text,
        ));
    });
}

/// The window of the creator of a basic group with four members: its chat is open.
fn group_window() -> (Window, PeerId) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let server = FakeServer::default();
    server.answer::<tl_fns::messages::MigrateChat>(&migration());
    server.answer::<tl_fns::channels::ToggleForum>(&updates(Vec::new()));
    server.answer::<tl_fns::messages::SaveDraft>(&true);
    let runtime = SessionRuntime::start_on(
        DataUserId(100),
        ErasedRpcClient::new(server.clone()),
        rt.handle().clone(),
        SessionRuntimeConfig {
            load_initial_dialogs: false,
            ..SessionRuntimeConfig::default()
        },
    )
    .expect("start the session");
    let live = LiveSession::new(Arc::new(runtime), 1);
    live.write_session(|s| {
        let mut me = User::new(DataUserId(100), true);
        me.set_name("Taylor", "Kim", "Taylor Kim", "taylor");
        s.upsert_user(me, PeerUpdateFlags::empty());
        let mut group = Chat::new(ChatId(OLD));
        group.set_name("Weekend plans");
        group.flags = ChatFlags::CREATOR;
        group.count = 4;
        group.common.loaded_status = LoadedStatus::Full;
        s.upsert_chat(group, PeerUpdateFlags::empty());
    });
    add_message(&live, 1, DataPeerId::from_chat(ChatId(OLD)), "Hello");

    let dir = TempDir::new().expect("settings folder");
    let settings = dir.path().join("settings.json");
    let mut ctrl = WindowController::with_boxed_session(
        Box::new(live.clone()),
        ShellSettings::default(),
        settings,
    );
    let session = ctrl.session_mut().expect("the main window");
    session.show_peer_history(old(), SectionShow::instant_clear_stack(), MsgId(1));
    let window = Window {
        server,
        live,
        ctrl,
        _rt: rt,
        _dir: dir,
    };
    (window, old())
}

/// The profile and "Edit group" are open over the chat.
fn edit_group() -> Harness<'static, Window> {
    let (mut window, group) = group_window();
    let session = window.ctrl.session_mut().expect("the main window");
    session.show_peer_info_layer(group);
    let mut harness = build_widget_harness(window, Vec2::new(1024.0, 768.0), |ui, w| {
        w.ctrl.show(ui);
    });
    for _ in 0..3 {
        harness.step();
    }
    let ctx = harness.ctx.clone();
    let window = harness.state_mut();
    let profile = window.live.peer_profile(old()).expect("the profile");
    let kind = BoxKind::EditPeerInfo(EditPeerInfoBoxState::from_profile(&profile));
    window
        .ctrl
        .box_host_mut()
        .push_immediate(kind, &tg_app::info::colors::InfoColors::default());
    ctx.request_repaint();
    for _ in 0..3 {
        harness.step();
    }
    harness
}

fn edited(window: &mut Window) -> &mut EditPeerInfoBoxState {
    match window.ctrl.box_host_mut().top_kind_mut() {
        Some(BoxKind::EditPeerInfo(state)) => state,
        other => panic!("\"Edit group\" is not open: {other:?}"),
    }
}

fn listed(window: &Window) -> Vec<PeerId> {
    let rows = Backend::dialogs(&window.live, FilterId::ALL, "");
    rows.iter().map(|row| row.peer.id).collect()
}

fn click_topics(harness: &mut Harness<'_, Window>) {
    let label = tg_lang::tr::lng_forum_topics_switch();
    harness.get_by_label(&label).scroll_to_me();
    for _ in 0..20 {
        harness.step();
    }
    harness.get_by_label(&label).click();
    for _ in 0..3 {
        harness.step();
    }
}

#[test]
fn topics_in_a_new_group_go_on_in_the_supergroup() {
    let mut harness = edit_group();
    let window = harness.state_mut();
    assert_eq!(listed(window), [old()]);
    window
        .ctrl
        .main_widget_mut()
        .history_mut()
        .compose_mut()
        .text = "who brings the tent".into();
    "Weekend plans 2".clone_into(&mut edited(window).title);

    click_topics(&mut harness);
    wait_screen(&mut harness, "the answer", |h| {
        !h.state().ctrl.box_host().is_waiting()
    });
    steps(&mut harness, 3);

    let window = harness.state_mut();
    assert_eq!(
        window.server.times_asked::<tl_fns::messages::MigrateChat>(),
        1
    );
    assert_eq!(
        window.server.times_asked::<tl_fns::channels::ToggleForum>(),
        1
    );
    let state = edited(window);
    assert_eq!(state.peer_id, new(), "the box edits the supergroup");
    assert_eq!(state.title, "Weekend plans 2", "what was typed stays");
    assert!(state.mgmt.is_forum, "the switch is on");

    let session = window.ctrl.session().expect("the main window");
    assert_eq!(session.active_peer(), new());
    assert!(matches!(
        session.main_section(),
        Some(SectionMemento::PeerInfo { peer_id, .. }) if *peer_id == new()
    ));

    // The server sends the last message of the old group and the first of the new one.
    add_message(&window.live, 2, DataPeerId::from_chat(ChatId(OLD)), "moved");
    add_message(
        &window.live,
        1,
        DataPeerId::from_channel(ChannelId(NEW)),
        "moved here",
    );
    assert_eq!(listed(window), [new()], "the old group is not shown twice");

    let live = &window.live;
    assert_eq!(
        window
            .ctrl
            .main_widget_mut()
            .history_mut()
            .compose_mut()
            .text,
        "who brings the tent"
    );
    let draft = |peer| {
        live.load_rich_draft(ThreadKey::Main(peer))
            .map(|d| d.text.text)
    };
    assert_eq!(draft(new()).as_deref(), Some("who brings the tent"));
    assert_eq!(draft(old()), None, "the text is used once");
}

#[test]
fn a_refused_migration_is_told_where_the_person_is() {
    let mut harness = edit_group();
    harness
        .state()
        .server
        .refuse::<tl_fns::messages::MigrateChat>("CHAT_ADMIN_REQUIRED");

    click_topics(&mut harness);

    wait_screen(&mut harness, "the error is on screen", |h| {
        h.state().ctrl.layer_stack().toast_text().is_some()
    });
    let window = harness.state_mut();
    let toast = window.ctrl.layer_stack().toast_text();
    assert_eq!(toast, Some("CHAT_ADMIN_REQUIRED"));
    let state = edited(window);
    assert_eq!(state.peer_id, old());
    assert!(!state.mgmt.is_forum);
}

#[test]
fn a_basic_group_is_not_offered_what_it_cannot_have() {
    let mut harness = edit_group();
    let hide_members = tg_lang::tr::lng_profile_hide_participants();
    let gigagroup = tg_lang::tr::lng_rights_gigagroup_convert();
    let stickers = tg_lang::tr::lng_group_stickers();
    let only_supergroups = [
        hide_members.as_str(),
        &gigagroup,
        &stickers,
        "Appearance & Color",
        "Community",
    ];
    for label in only_supergroups {
        assert!(harness.query_by_label(label).is_none(), "{label}");
    }
    let permissions = tg_lang::tr::lng_manage_peer_permissions();
    harness.get_by_label(&permissions);

    click_topics(&mut harness);
    wait_screen(&mut harness, "the answer", |h| {
        !h.state().ctrl.box_host().is_waiting() && h.query_by_label(&hide_members).is_some()
    });
    for label in only_supergroups {
        harness.get_by_label(label);
    }
}

/// The box for a new channel, at the step that saves.
fn new_channel() -> BoxKind {
    use tg_app::boxes::create_peer::{ChannelVisibility, CreateChannelBoxState, CreateChannelStep};
    let mut state = CreateChannelBoxState::new();
    state.name = "Weekend news".to_owned();
    state.visibility = ChannelVisibility::Private;
    state.step = CreateChannelStep::ChannelType;
    BoxKind::CreateChannel(state)
}

fn created() -> tl_enums::Updates {
    let mut channel = supergroup();
    channel.id = 7200;
    channel.title = "Weekend news".to_owned();
    channel.megagroup = false;
    channel.broadcast = true;
    updates(vec![tl_enums::Chat::Channel(channel)])
}

fn window_with(kind: BoxKind) -> Harness<'static, Window> {
    let (window, _) = group_window();
    let mut harness = build_widget_harness(window, Vec2::new(1024.0, 768.0), |ui, w| {
        w.ctrl.show(ui);
    });
    let colors = tg_app::info::colors::InfoColors::default();
    let host = harness.state_mut().ctrl.box_host_mut();
    host.push_immediate(kind, &colors);
    steps(&mut harness, 3);
    harness
}

fn steps(harness: &mut Harness<'_, Window>, count: usize) {
    for _ in 0..count {
        harness.step();
    }
}

/// Requests this thread waited for: it is the one that draws.
fn waited_for(run: impl FnOnce()) -> Vec<&'static str> {
    use tg_app_core::core_types::drawing_thread;
    static WAITED: Mutex<Vec<(std::thread::ThreadId, &'static str)>> = Mutex::new(Vec::new());
    drawing_thread::watch(|name| {
        let me = std::thread::current().id();
        WAITED.lock().unwrap().push((me, name));
    });
    let before = drawing_thread::mark(true);
    run();
    drawing_thread::mark(before);
    let me = std::thread::current().id();
    let waited = WAITED.lock().unwrap();
    waited.iter().filter(|w| w.0 == me).map(|w| w.1).collect()
}

#[test]
fn the_window_goes_on_while_a_channel_is_created() {
    let mut harness = window_with(new_channel());
    let server = harness.state().server.clone();
    server.be_slow(true);
    server.refuse::<tl_fns::channels::CreateChannel>("USER_RESTRICTED");
    let save = tg_lang::tr::lng_settings_save();
    let waited = waited_for(|| {
        harness.get_by_label(&save).click();
        steps(&mut harness, 5);
        // The button turns; a second click asks nothing.
        harness.get_by_label(&save).click();
        steps(&mut harness, 5);
    });
    assert_eq!(waited, Vec::<&str>::new());
    assert!(harness.state().ctrl.box_host().is_waiting());

    server.be_slow(false);
    wait_screen(&mut harness, "the answer", |h| {
        !h.state().ctrl.box_host().is_waiting()
    });
    assert_eq!(server.times_asked::<tl_fns::channels::CreateChannel>(), 1);
    let Some(BoxKind::CreateChannel(state)) = harness.state().ctrl.box_host().top_kind() else {
        panic!("the box is gone with what was typed");
    };
    assert_eq!(state.name, "Weekend news");
    assert_eq!(state.error.as_deref(), Some("USER_RESTRICTED"));

    server.answer::<tl_fns::channels::CreateChannel>(&created());
    // The box grows by the line of the error, and its buttons move.
    steps(&mut harness, 3);
    harness.get_by_label(&save).click();
    let channel = PeerId::from_channel(7200);
    wait_screen(&mut harness, "the new channel is open", |h| {
        let session = h.state().ctrl.session();
        session.is_some_and(|s| s.active_peer() == channel)
    });
    assert!(harness.state().ctrl.box_host().is_empty());
}

#[test]
fn a_channel_created_after_escape_is_in_the_list_and_the_chat_stays() {
    let mut harness = window_with(new_channel());
    let server = harness.state().server.clone();
    server.be_slow(true);
    server.answer::<tl_fns::channels::CreateChannel>(&created());
    harness
        .get_by_label(&tg_lang::tr::lng_settings_save())
        .click();
    steps(&mut harness, 3);
    harness.key_press(egui::Key::Escape);
    steps(&mut harness, 3);
    assert!(harness.state().ctrl.box_host().is_empty(), "Escape works");
    server.be_slow(false);
    wait_screen(&mut harness, "the person is told", |h| {
        h.state().ctrl.layer_stack().toast_text().is_some()
    });
    let session = harness.state().ctrl.session().expect("the main window");
    assert_eq!(session.active_peer(), old());
    let channel = PeerId::from_channel(7200);
    assert!(harness.state().live.peer_profile(channel).is_some());
}

#[test]
fn topics_are_switched_on_while_the_window_goes_on() {
    let mut harness = edit_group();
    let server = harness.state().server.clone();
    server.be_slow(true);
    server.refuse::<tl_fns::channels::ToggleForum>("CHAT_ADMIN_REQUIRED");
    let waited = waited_for(|| click_topics(&mut harness));
    assert_eq!(waited, Vec::<&str>::new());
    assert!(edited(harness.state_mut()).mgmt.is_forum, "shown at once");
    server.be_slow(false);
    wait_screen(&mut harness, "the switch goes back", |h| {
        !edited(h.state_mut()).mgmt.is_forum
    });
    let toast = harness.state().ctrl.layer_stack().toast_text();
    assert_eq!(toast, Some("CHAT_ADMIN_REQUIRED"));
}

/// Pictures of a box while it saves and after an error, 1024x768.
#[test]
#[ignore = "writes PNGs; run with TGFORK_SHOTS_DIR set"]
fn saving_box_shots() {
    let Some(dir) = std::env::var_os("TGFORK_SHOTS_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("shots dir");
    let (window, _) = group_window();
    let server = window.server.clone();
    let mut harness = egui_kittest::HarnessBuilder::default()
        .with_size(Vec2::new(1024.0, 768.0))
        .with_pixels_per_point(2.0)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(crate::common::serialized_wgpu_renderer())
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(|ui, w: &mut Window| w.ctrl.show(ui), window);
    let save = |harness: &mut Harness<'_, Window>, name: &str| {
        steps(harness, 20);
        let image = harness.render().expect("render");
        image.save(dir.join(name)).expect("save");
    };
    let colors = tg_app::info::colors::InfoColors::default();
    let host = harness.state_mut().ctrl.box_host_mut();
    host.push_immediate(new_channel(), &colors);
    steps(&mut harness, 5);
    server.be_slow(true);
    harness
        .get_by_label(&tg_lang::tr::lng_settings_save())
        .click();
    save(&mut harness, "1_box_while_it_saves.png");
    server.be_slow(false);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while harness.state().ctrl.box_host().is_waiting() {
        assert!(std::time::Instant::now() < deadline, "no answer");
        harness.step();
    }
    save(&mut harness, "2_box_after_no_answer.png");
}

/// Pictures of the send menu and of "New Group", 1024x768.
#[test]
#[ignore = "writes PNGs; run with TGFORK_SHOTS_DIR set"]
fn menu_and_new_group_shots() {
    use tg_app::boxes::create_peer::CreateGroupBoxState;
    let Some(dir) = std::env::var_os("TGFORK_SHOTS_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("shots dir");
    let (window, _) = group_window();
    let friend = PeerId::from_user(300);
    window.live.write_session(|s| {
        let people = [
            (300, "Mira Chen", 40 * 86_400),
            (301, "Theo Park", 30 * 3600),
            (302, "Riley Stone", 5 * 3600),
            (303, "Sam Rivera", 180),
        ];
        let now = std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs() as i32;
        for (id, name, ago) in people {
            let mut user = User::new(DataUserId(id), false);
            user.set_name(name, "", name, "");
            user.access_hash = id;
            user.contact_status = tg_data::peer::ContactStatus::Contact;
            user.lastseen = tg_data::LastseenStatus::online_till_status(now - ago, false, false);
            user.common.loaded_status = LoadedStatus::Full;
            s.upsert_user(user, PeerUpdateFlags::empty());
        }
    });
    add_message(
        &window.live,
        5,
        DataPeerId::from_user(DataUserId(300)),
        "Hello",
    );
    let mut harness = egui_kittest::HarnessBuilder::default()
        .with_size(Vec2::new(1024.0, 768.0))
        .with_pixels_per_point(2.0)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(crate::common::serialized_wgpu_renderer())
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(|ui, w: &mut Window| w.ctrl.show(ui), window);
    let save = |harness: &mut Harness<'_, Window>, name: &str| {
        for _ in 0..20 {
            harness.step();
        }
        let image = harness.render().expect("render");
        image.save(dir.join(name)).expect("save");
    };

    let session = harness.state_mut().ctrl.session_mut().expect("window");
    session.show_peer_history(friend, SectionShow::instant_clear_stack(), MsgId(5));
    for _ in 0..5 {
        harness.step();
    }
    let history = harness.state_mut().ctrl.main_widget_mut().history_mut();
    history.compose_mut().text = "See you at six".to_owned();
    harness.step();
    harness.get_by_label("Send").click_secondary();
    save(&mut harness, "2_send_menu.png");
    let history = harness.state_mut().ctrl.main_widget_mut().history_mut();
    history.compose_mut().send_menu_open = false;

    let kind = BoxKind::CreateGroup(CreateGroupBoxState::new());
    let colors = tg_app::info::colors::InfoColors::default();
    harness
        .state_mut()
        .ctrl
        .box_host_mut()
        .push_immediate(kind, &colors);
    for _ in 0..5 {
        harness.step();
    }
    harness.event(egui::Event::Text("Weekend hike".to_owned()));
    save(&mut harness, "3_new_group.png");
    if let Some(BoxKind::CreateGroup(group)) =
        harness.state_mut().ctrl.box_host_mut().top_kind_mut()
    {
        group.name = "Weekend hike".to_owned();
        group.advance_to_members().expect("a name");
    }
    save(&mut harness, "4_members.png");
}
