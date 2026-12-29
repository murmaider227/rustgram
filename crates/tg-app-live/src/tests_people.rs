//! Searching people, frequent contacts and what is clicked about them, with a slow server: the
//! window does not wait, only the last words of someone who types go out, and what was refused
//! goes back with a note.

use std::time::Duration;

use tg_data::{PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Deserializable, Identifiable, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, build_live, tl_message, tl_user, tl_user_peer, wait_until,
};
use crate::LiveSession;
use crate::convert::{from_data_peer, to_data_peer};
use crate::window_waits::{once_loaded, while_drawing};
use tg_app_core::dialogs::backend::{DialogsBackend, SearchRequest, SearchResults};
use tg_app_core::history::backend::{BusinessBotBarState, HistoryBackend, ListState};
use tg_app_core::settings::backend::{SettingsBackend, SettingsRead};
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;

const SOON: Duration = Duration::from_secs(10);
const FOUND_ID: i64 = 900;

fn person() -> PeerId {
    from_data_peer(DataPeerId::from_user(DataUserId(PEER_ID as u64)))
}

fn session() -> (FakeRpcClient, LiveSession) {
    let message = tl_message(10, tl_user_peer(PEER_ID), PEER_ID, "hello", None);
    let peer = DataPeerId::from_user(DataUserId(PEER_ID as u64));
    build_live(peer, vec![message])
}

fn told(live: &mut LiveSession) -> Vec<String> {
    let failures = HistoryBackend::take_background_failures(live);
    failures
        .iter()
        .filter_map(|failure| user_error::background_failure(failure).into_text())
        .collect()
}

fn request(query: &str) -> SearchRequest {
    SearchRequest {
        query: query.to_owned(),
        ..SearchRequest::default()
    }
}

fn found() -> Vec<u8> {
    tl_enums::contacts::Found::Found(tl_types::contacts::Found {
        my_results: Vec::new(),
        results: vec![tl_user_peer(FOUND_ID)],
        chats: Vec::new(),
        users: vec![tl_user(FOUND_ID, "Annabel")],
    })
    .to_bytes()
}

fn no_messages() -> Vec<u8> {
    tl_enums::messages::Messages::Messages(tl_types::messages::Messages {
        messages: Vec::new(),
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
    .to_bytes()
}

fn answers(ctor: u32) -> Option<Vec<u8>> {
    match ctor {
        c if c == tl_fns::contacts::Search::CONSTRUCTOR_ID => Some(found()),
        c if c == tl_fns::messages::SearchGlobal::CONSTRUCTOR_ID => Some(no_messages()),
        _ => None,
    }
}

fn look(live: &LiveSession, query: &str) -> SearchResults {
    while_drawing(|| live.search_dialogs(&request(query)))
}

#[test]
fn a_search_shows_that_it_goes_on_and_then_what_was_found() {
    let (rpc, live) = session();
    rpc.set_handler(|ctor, _| answers(ctor));
    rpc.hold();
    let first = look(&live, "annabel");
    assert_eq!(live.search_state(&request("annabel")), ListState::Loading);
    assert!(first.global_peers.is_empty());
    assert!(wait_until(|| !rpc.constructors().is_empty()));
    assert_eq!(live.search_state(&request("annabel")), ListState::Loading);
    rpc.answer();
    assert!(live.wait_for_lists(SOON));
    let shown = look(&live, "annabel");
    assert_eq!(live.search_state(&request("annabel")), ListState::Ready);
    assert_eq!(shown.global_peers.len(), 1);
    // Looking again asks nothing.
    let asked = rpc.constructors().len();
    let _ = look(&live, "annabel");
    assert!(live.wait_for_lists(SOON));
    assert_eq!(rpc.constructors().len(), asked);
}

#[test]
fn of_someone_who_types_on_only_the_first_and_the_last_words_go_out() {
    let (rpc, live) = session();
    rpc.set_handler(|ctor, _| answers(ctor));
    for typed in ["ann", "anna", "annab", "annabel"] {
        let _ = look(&live, typed);
        let _ = while_drawing(|| live.sponsored_peers(typed));
    }
    assert!(live.wait_for_lists(SOON));
    let words: Vec<_> = rpc
        .calls::<tl_fns::contacts::Search>()
        .into_iter()
        .map(|search| search.q)
        .collect();
    assert_eq!(words, ["ann", "annabel"]);
    let words: Vec<_> = rpc
        .calls::<tl_fns::contacts::GetSponsoredPeers>()
        .into_iter()
        .map(|search| search.q)
        .collect();
    assert_eq!(words, ["ann", "annabel"]);
}

#[test]
fn a_search_without_an_answer_says_so_and_is_tried_again() {
    let (rpc, live) = session();
    rpc.refuse_with(None);
    let _ = look(&live, "annabel");
    assert!(live.wait_for_lists(SOON));
    assert_eq!(live.search_state(&request("annabel")), ListState::Failed);
    let asked = rpc.constructors().len();
    let _ = look(&live, "annabel");
    assert_eq!(rpc.constructors().len(), asked, "not in every frame");

    rpc.set_handler(|ctor, _| answers(ctor));
    live.list_loads.retry_all_now();
    let shown = once_loaded(&live, || look(&live, "annabel"));
    assert_eq!(live.search_state(&request("annabel")), ListState::Ready);
    assert_eq!(shown.global_peers.len(), 1);
}

fn frequent(ids: &[i64]) -> Vec<u8> {
    let peers = ids.iter().map(|&id| {
        tl_enums::TopPeer::TopPeer(tl_types::TopPeer {
            peer: tl_user_peer(id),
            rating: 1.0,
        })
    });
    let category = tl_types::TopPeerCategoryPeers {
        category: tl_enums::TopPeerCategory::Correspondents,
        count: ids.len() as i32,
        peers: peers.collect(),
    };
    let answer = tl_types::contacts::TopPeers {
        categories: vec![tl_enums::TopPeerCategoryPeers::TopPeerCategoryPeers(
            category,
        )],
        chats: Vec::new(),
        users: Vec::new(),
    };
    tl_enums::contacts::TopPeers::TopPeers(answer).to_bytes()
}

fn is_get_top(ctor: u32) -> bool {
    ctor == tl_fns::contacts::GetTopPeers::CONSTRUCTOR_ID
}

/// A session that knows its frequent contacts.
fn with_frequent() -> (FakeRpcClient, LiveSession) {
    let (rpc, live) = session();
    rpc.set_handler(|ctor, _| is_get_top(ctor).then(|| frequent(&[PEER_ID])));
    let shown = once_loaded(&live, || while_drawing(|| live.top_peers()));
    assert_eq!(shown.len(), 1);
    (rpc, live)
}

#[test]
fn someone_taken_off_the_frequent_contacts_comes_back_after_a_refusal() {
    let (rpc, mut live) = with_frequent();
    rpc.refuse_with(Some("PEER_ID_INVALID"));
    rpc.hold();
    while_drawing(|| live.remove_top_peer(person()));
    assert!(while_drawing(|| live.top_peers()).is_empty(), "at once");
    rpc.answer();
    assert!(live.wait_box_work(SOON));
    assert_eq!(while_drawing(|| live.top_peers()).len(), 1);
    assert_eq!(told(&mut live).len(), 1);
}

#[test]
fn the_switch_of_the_frequent_contacts_goes_back_after_a_refusal() {
    let (rpc, mut live) = with_frequent();
    assert_eq!(live.suggests_frequent_contacts(), Some(true));
    rpc.refuse_with(None);
    rpc.hold();
    let _ = while_drawing(|| live.toggle_top_peers(false));
    let off = while_drawing(|| live.suggests_frequent_contacts());
    assert_eq!(off, Some(false), "at once");
    rpc.answer();
    assert!(live.wait_box_work(SOON));
    let shown = once_loaded(&live, || {
        while_drawing(|| live.suggests_frequent_contacts())
    });
    assert_eq!(shown, Some(true));
    assert_eq!(told(&mut live).len(), 1);
}

/// The list is on its way when the switch is clicked: it is from before the click.
#[test]
fn an_older_list_does_not_switch_the_frequent_contacts_on_again() {
    let (rpc, mut live) = session();
    let toggle = tl_fns::contacts::ToggleTopPeers::CONSTRUCTOR_ID;
    let is_off = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server = std::sync::Arc::clone(&is_off);
    rpc.set_handler(move |ctor, body| {
        use std::sync::atomic::Ordering::SeqCst;
        if ctor == toggle {
            let click = tl_fns::contacts::ToggleTopPeers::from_bytes(body).expect("click");
            server.store(!click.enabled, SeqCst);
            return Some(true.to_bytes());
        }
        let off = server.load(SeqCst);
        is_get_top(ctor).then(|| {
            std::thread::sleep(Duration::from_millis(300));
            if off {
                tl_enums::contacts::TopPeers::Disabled.to_bytes()
            } else {
                frequent(&[PEER_ID])
            }
        })
    });
    while_drawing(|| live.top_peers());
    assert!(wait_until(|| !rpc.constructors().is_empty()));
    let _ = while_drawing(|| live.toggle_top_peers(false));
    assert!(live.wait_settings_reads(SOON) && live.wait_box_work(SOON));
    assert_eq!(live.suggests_frequent_contacts(), Some(false));
    let shown = once_loaded(&live, || live.suggests_frequent_contacts());
    assert_eq!(shown, Some(false));
    assert!(!live.settings_read_failed(SettingsRead::TopPeers));
}

#[test]
fn the_bot_of_a_business_goes_back_after_a_refusal() {
    let (rpc, mut live) = session();
    let bot = BusinessBotBarState {
        bot_id: PeerId(77),
        bot_name: "Helper".to_owned(),
        bot_username: None,
        manage_url: None,
        can_reply: true,
        paused: false,
    };
    crate::profile_extras::set_business_bot_bar_state(&live, person(), Some(bot.clone()));
    rpc.hold();
    rpc.refuse_with(Some("BOT_BUSINESS_MISSING"));
    while_drawing(|| live.toggle_business_bot_paused(person(), true)).expect("clicked");
    let shown = while_drawing(|| live.business_bot_bar(person()));
    assert!(shown.is_some_and(|bot| bot.paused), "at once");
    while_drawing(|| live.disable_business_bot(person())).expect("clicked");
    assert!(live.business_bot_bar(person()).is_none(), "at once");
    rpc.answer();
    assert!(live.wait_box_work(SOON));
    assert_eq!(rpc.constructors().len(), 2);
    assert_eq!(told(&mut live).len(), 2);
    let shown = live.business_bot_bar(person());
    assert_eq!(shown.map(|bot| bot.bot_id), Some(bot.bot_id));
}

/// The bar comes with the full info of the person whose chat was opened, and an update of the
/// server takes it away.
#[test]
fn the_bot_of_a_business_is_shown_in_a_chat_that_was_opened() {
    use crate::open_chat_prefetch::{OpenChatRequest, start, wait_for_test};

    const BOT: i64 = 77;
    let (rpc, live) = session();
    let peer = to_data_peer(person());
    live.write_session(|s| {
        let person = s.peer_mut(peer).expect("the person");
        person.common_mut().loaded_status = tg_data::LoadedStatus::Normal;
    });
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::users::GetFullUser::CONSTRUCTOR_ID).then(|| {
            let mut answer = super::tests_profile_info_extras::make_user_full_with_personal_channel(
                PEER_ID, 5, "News", "news", 1,
            );
            let tl_enums::users::UserFull::UserFull(full) = &mut answer;
            full.users.push(tl_user(BOT, "Helper"));
            let tl_enums::UserFull::UserFull(person) = &mut full.full_user;
            let tl_enums::PeerSettings::PeerSettings(settings) = &mut person.settings;
            settings.business_bot_id = Some(BOT);
            settings.business_bot_manage_url = Some("https://t.me/helper".to_owned());
            settings.business_bot_can_reply = true;
            answer.to_bytes()
        })
    });
    assert!(live.business_bot_bar(person()).is_none());
    start(&live, peer);
    wait_for_test(&live, peer, OpenChatRequest::PersonInfo);
    assert_eq!(rpc.calls::<tl_fns::users::GetFullUser>().len(), 1);
    let bot = live.business_bot_bar(person()).expect("the bar");
    assert_eq!(bot.bot_name, "Helper");
    assert!(bot.can_reply && !bot.paused);
    // The chat is opened again: nothing is asked twice.
    start(&live, peer);
    assert_eq!(rpc.calls::<tl_fns::users::GetFullUser>().len(), 1);
}

#[test]
fn who_can_be_asked_who_read_a_message() {
    use tg_app_core::core_types::dto::engagement::ReadersRules;
    let (_rpc, live) = session();
    let peer = to_data_peer(person());
    assert_eq!(live.readers_rules(person()), ReadersRules::default());
    let group = DataPeerId::from_channel(tg_data::ChannelId(909));
    live.write_session(|s| {
        let tg_data::Peer::User(user) = s.peer_mut(peer).expect("the person") else {
            panic!("not a person");
        };
        user.bot_info = Some(tg_data::BotInfo::default());
        user.flags.insert(tg_data::UserFlags::READ_DATES_PRIVATE);
        let mut channel = tg_data::Channel::new(tg_data::ChannelId(909));
        channel.flags = tg_data::ChannelFlags::MEGAGROUP;
        channel.members_count = 7_000;
        s.upsert_channel(channel, tg_data::PeerUpdateFlags::NAME);
    });
    let bot = live.readers_rules(person());
    assert!(bot.is_bot && bot.read_dates_private);
    let group = live.readers_rules(from_data_peer(group));
    assert!(group.members == 7_000 && !group.is_monoforum);
}

/// It was forgotten with every restart: only channels were asked about.
#[test]
fn a_hidden_translation_is_known_in_every_kind_of_chat() {
    use crate::open_chat_prefetch::{OpenChatRequest, start, wait_for_test};

    const GROUP: i64 = 808;
    let (rpc, mut live) = session();
    let person_peer = to_data_peer(person());
    let group_peer = DataPeerId::from_chat(tg_data::ChatId(GROUP as u64));
    live.write_session(|s| {
        let person = s.peer_mut(person_peer).expect("the person");
        person.common_mut().loaded_status = tg_data::LoadedStatus::Normal;
        let mut group = tg_data::Chat::new(tg_data::ChatId(GROUP as u64));
        group.common.loaded_status = tg_data::LoadedStatus::Normal;
        s.upsert_chat(group, tg_data::PeerUpdateFlags::NAME);
    });
    rpc.set_handler(|ctor, _| match ctor {
        tl_fns::users::GetFullUser::CONSTRUCTOR_ID => {
            let mut answer = super::tests_profile_info_extras::make_user_full_with_personal_channel(
                PEER_ID, 5, "News", "news", 1,
            );
            let tl_enums::users::UserFull::UserFull(full) = &mut answer;
            let tl_enums::UserFull::UserFull(person) = &mut full.full_user;
            person.translations_disabled = true;
            Some(answer.to_bytes())
        }
        tl_fns::messages::GetFullChat::CONSTRUCTOR_ID => Some(full_group(GROUP).to_bytes()),
        tl_fns::messages::TogglePeerTranslations::CONSTRUCTOR_ID => Some(true.to_bytes()),
        _ => None,
    });
    for (peer, request) in [
        (person_peer, OpenChatRequest::PersonInfo),
        (group_peer, OpenChatRequest::GroupInfo),
    ] {
        let id = from_data_peer(peer);
        assert!(!live.peer_translations_known(id));
        start(&live, peer);
        wait_for_test(&live, peer, request);
        assert!(live.peer_translations_known(id), "{request:?}");
        assert!(live.peer_translations_disabled(id), "{request:?}");
        while_drawing(|| live.toggle_peer_translations(id, false)).expect("clicked");
        assert!(live.wait_chat_actions(SOON) && live.wait_box_work(SOON));
        assert!(!live.peer_translations_disabled(id), "it is back");
    }
}

/// No answer, or none is asked for: the bar is not missing for good.
#[test]
fn the_translation_bar_is_there_when_nobody_says_that_it_is_hidden() {
    use crate::open_chat_prefetch::{OpenChatRequest, start, wait_for_test};
    const GROUP: i64 = 808;
    let (rpc, live) = session();
    let person_peer = to_data_peer(person());
    let left = DataPeerId::from_chat(tg_data::ChatId(GROUP as u64));
    live.write_session(|s| {
        let person = s.peer_mut(person_peer).expect("the person");
        person.common_mut().loaded_status = tg_data::LoadedStatus::Normal;
        let mut group = tg_data::Chat::new(tg_data::ChatId(GROUP as u64));
        group.common.loaded_status = tg_data::LoadedStatus::Normal;
        group.flags |= tg_data::ChatFlags::LEFT;
        s.upsert_chat(group, tg_data::PeerUpdateFlags::NAME);
    });
    rpc.set_handler(|_, _| None);
    for peer in [person_peer, left] {
        let id = from_data_peer(peer);
        assert!(!live.peer_translations_known(id));
        start(&live, peer);
        wait_for_test(&live, peer, OpenChatRequest::PersonInfo);
        assert!(live.peer_translations_known(id), "{peer:?}");
        assert!(!live.peer_translations_disabled(id));
    }
}

fn full_group(id: i64) -> tl_enums::messages::ChatFull {
    let notify = tl_types::PeerNotifySettings {
        show_previews: None,
        silent: None,
        mute_until: None,
        ios_sound: None,
        android_sound: None,
        other_sound: None,
        stories_muted: None,
        stories_hide_sender: None,
        stories_ios_sound: None,
        stories_android_sound: None,
        stories_other_sound: None,
    };
    let people = tl_types::ChatParticipants {
        chat_id: id,
        participants: Vec::new(),
        version: 1,
    };
    let full = tl_types::ChatFull {
        can_set_username: false,
        has_scheduled: false,
        translations_disabled: true,
        has_welcome_messages: false,
        id,
        about: String::new(),
        participants: tl_enums::ChatParticipants::ChatParticipants(people),
        chat_photo: None,
        notify_settings: tl_enums::PeerNotifySettings::PeerNotifySettings(notify),
        exported_invite: None,
        bot_info: None,
        pinned_msg_id: None,
        folder_id: None,
        call: None,
        ttl_period: None,
        groupcall_default_join_as: None,
        theme_emoticon: None,
        requests_pending: None,
        recent_requesters: None,
        available_reactions: None,
        reactions_limit: None,
    };
    tl_enums::messages::ChatFull::ChatFull(tl_types::messages::ChatFull {
        full_chat: tl_enums::ChatFull::ChatFull(full),
        chats: Vec::new(),
        users: Vec::new(),
    })
}

/// What the first click showed was never on the server: nothing goes back to it.
#[test]
fn two_refused_clicks_end_where_they_began() {
    let (rpc, mut live) = session();
    let bot = BusinessBotBarState {
        bot_id: PeerId(77),
        bot_name: "Helper".to_owned(),
        bot_username: None,
        manage_url: None,
        can_reply: true,
        paused: false,
    };
    crate::profile_extras::set_business_bot_bar_state(&live, person(), Some(bot));
    rpc.hold();
    rpc.refuse_with(Some("BOT_BUSINESS_MISSING"));
    while_drawing(|| live.toggle_business_bot_paused(person(), true)).expect("clicked");
    while_drawing(|| live.toggle_business_bot_paused(person(), false)).expect("clicked");
    while_drawing(|| live.toggle_business_bot_paused(person(), true)).expect("clicked");
    let me = from_data_peer(live.read_session(|s| s.self_peer_id()));
    while_drawing(|| live.save_default_send_as(person(), me)).expect("clicked");
    while_drawing(|| live.save_default_send_as(person(), person())).expect("clicked");
    rpc.answer();
    assert!(live.wait_box_work(SOON));
    assert_eq!(told(&mut live).len(), 5);
    let shown = live.business_bot_bar(person());
    assert_eq!(shown.map(|bot| bot.paused), Some(false));
    assert_eq!(live.default_send_as_peer(person()), None);
}

/// A flood wait or a lost answer does not say that nobody has the name.
#[test]
fn a_bot_is_looked_for_again_when_the_server_did_not_say() {
    use tg_app_core::bots::backend::BotsBackend;
    let (rpc, live) = session();
    let look = |name: &str| {
        let found = while_drawing(|| live.resolve_inline_bot(name));
        assert!(live.wait_for_lists(SOON));
        found
    };
    for error in [Some("FLOOD_WAIT_9"), None] {
        rpc.refuse_with(error);
        assert!(look("gifbot").is_none());
        assert!(live.is_inline_bot_loading("gifbot"), "still to come");
    }
    rpc.refuse_with(Some("USERNAME_NOT_OCCUPIED"));
    assert!(look("nobodybot").is_none());
    assert!(!live.is_inline_bot_loading("nobodybot"), "nobody has it");
}

#[test]
fn a_sender_that_was_refused_is_not_chosen_any_more() {
    let (rpc, mut live) = session();
    rpc.hold();
    rpc.refuse_with(Some("SEND_AS_PEER_INVALID"));
    let me = from_data_peer(live.read_session(|s| s.self_peer_id()));
    while_drawing(|| live.save_default_send_as(person(), me)).expect("clicked");
    assert_eq!(live.default_send_as_peer(person()), Some(me), "at once");
    rpc.answer();
    assert!(live.wait_box_work(SOON));
    assert_eq!(live.default_send_as_peer(person()), None);
    assert_eq!(told(&mut live).len(), 1);
}

#[test]
fn the_pictures_suggested_for_a_photo_come_later_and_are_asked_for_again() {
    use tg_app_core::chat_helpers::backend::{ChatHelpersBackend, DefaultEmojiCatalogKind};
    let kind = DefaultEmojiCatalogKind::ProfilePhoto;
    let (rpc, live) = session();
    let look = || while_drawing(|| live.default_emoji_catalog(kind, false)).expect("a catalog");
    let asked = || {
        let ctor = tl_fns::account::GetDefaultProfilePhotoEmojis::CONSTRUCTOR_ID;
        rpc.constructors().iter().filter(|c| **c == ctor).count()
    };
    rpc.refuse_with(None);
    assert!(look().document_ids.is_empty());
    assert!(live.wait_for_lists(SOON));
    assert_eq!(live.default_emoji_catalog_state(kind), ListState::Failed);
    let _ = look();
    assert_eq!(asked(), 1, "not in every frame");

    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::account::GetDefaultProfilePhotoEmojis::CONSTRUCTOR_ID).then(|| {
            tl_enums::EmojiList::EmojiList(tl_types::EmojiList {
                hash: 5,
                document_id: vec![7, 8],
            })
            .to_bytes()
        })
    });
    live.list_loads
        .retry_now(crate::list_loads::Wanted::EmojiCatalog(kind));
    let shown = once_loaded(&live, look);
    assert_eq!(shown.document_ids.len(), 2);
    assert_eq!(live.default_emoji_catalog_state(kind), ListState::Ready);
    let _ = look();
    assert_eq!(asked(), 2);
}

#[test]
fn ads_that_could_not_be_hidden_come_back_with_a_note() {
    use tg_app_core::history::backend::Layer233ExtrasBackend;
    let (rpc, mut live) = session();
    rpc.hold();
    while_drawing(|| live.set_sponsored_hidden(true)).expect("at once");
    rpc.refuse_with(Some("PREMIUM_ACCOUNT_REQUIRED"));
    rpc.answer();
    let mut notes = Vec::new();
    assert!(wait_until(|| {
        notes.extend(told(&mut live));
        !notes.is_empty()
    }));
    assert_eq!(notes.len(), 1);
    assert!(
        !notes[0].contains("PREMIUM_ACCOUNT_REQUIRED"),
        "{}",
        notes[0]
    );
    assert!(!live.is_sponsored_hidden());
}

#[test]
fn the_session_is_free_while_quick_replies_load() {
    let (rpc, live) = session();
    rpc.hold();
    let loading = {
        let live = live.clone();
        std::thread::spawn(move || live.load_quick_reply_messages(5))
    };
    let ctor = tl_fns::messages::GetQuickReplyMessages::CONSTRUCTOR_ID;
    assert!(wait_until(|| rpc.constructors().contains(&ctor)));
    assert!(live.runtime().session().try_write().is_ok());
    rpc.set_handler(move |asked, _| (asked == ctor).then(no_messages));
    rpc.answer();
    let loaded = loading.join().expect("the thread").expect("an answer");
    assert!(loaded.is_empty());
}
