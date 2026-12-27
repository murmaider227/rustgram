//! Requests whose failure tdesktop ignores (`.send()` without `.fail()`) go out without the UI
//! waiting, and a failing server leaves the local change in place, as in tdesktop (TGB-3071).

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use tg_data::{ChatFilter, ChatFilterFlags, PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_reply_targets::{FakeRpcClient, PEER_ID, build_live, tl_message, tl_user_peer};
use crate::LiveSession;
use tg_app_core::dialogs::backend::{DialogListQuery, DialogsBackend};
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::settings::backend::SettingsBackend;
use tg_app_core::stand_in::types::{FilterId, PeerId};

/// Simulated round trip of the fake server, which then fails every request.
const ROUND_TRIP: Duration = Duration::from_millis(400);

fn data_peer() -> DataPeerId {
    DataPeerId::from_user(DataUserId(PEER_ID as u64))
}

fn peer() -> PeerId {
    PeerId(data_peer().0)
}

/// A session whose server answers every request with an error after [`ROUND_TRIP`].
fn slow_failing_server() -> (FakeRpcClient, LiveSession) {
    let (rpc, live) = build_live(
        data_peer(),
        vec![tl_message(
            10,
            tl_user_peer(PEER_ID),
            PEER_ID,
            "hello",
            None,
        )],
    );
    rpc.set_handler(|_, _| {
        std::thread::sleep(ROUND_TRIP);
        None
    });
    (rpc, live)
}

fn assert_returned_at_once(started: Instant, what: &str) {
    let waited = started.elapsed();
    eprintln!("{what} returned after {waited:?}");
    assert!(waited < ROUND_TRIP / 2, "{what}: the UI waited {waited:?}");
}

#[test]
fn mark_dialog_read_clears_the_unread_mark_without_waiting() {
    let (rpc, mut live) = slow_failing_server();
    live.write_session(|s| s.set_history_unread_mark(data_peer(), true));

    let started = Instant::now();
    live.mark_dialog_read(peer());
    assert_returned_at_once(started, "mark_dialog_read");

    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    assert!(live.flush_background_rpcs(Duration::from_secs(10)));
    assert_eq!(rpc.calls::<tl_fns::messages::MarkDialogUnread>().len(), 1);
    let still_marked = live.read_session(|s| s.history(data_peer()).is_some_and(|h| h.unread_mark));
    assert!(
        !still_marked,
        "tdesktop keeps the local change when the request fails"
    );
}

#[test]
fn clear_payment_info_does_not_wait_for_the_server() {
    let (rpc, mut live) = slow_failing_server();

    let started = Instant::now();
    live.clear_payment_info(true, false);
    assert_returned_at_once(started, "clear_payment_info");

    assert!(live.flush_background_rpcs(Duration::from_secs(10)));
    let calls = rpc.calls::<tl_fns::payments::ClearSavedInfo>();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].info);
    assert!(!calls[0].credentials);
}

#[test]
fn removing_a_chat_from_folders_sends_each_folder_without_waiting() {
    let (rpc, mut live) = slow_failing_server();
    live.write_session(|s| {
        for id in [3, 4] {
            s.set_filter(ChatFilter::new(
                id,
                tg_data::TextWithEntities {
                    text: format!("Folder {id}"),
                    entities: Vec::new(),
                },
                "",
                None,
                // A rule besides the chat itself keeps the folder valid without it.
                ChatFilterFlags::CONTACTS,
                BTreeSet::from([data_peer()]),
                Vec::new(),
                BTreeSet::new(),
            ));
        }
    });

    let started = Instant::now();
    live.remove_peer_from_all_folders(peer());
    assert_returned_at_once(started, "remove_peer_from_all_folders");

    assert!(live.flush_background_rpcs(Duration::from_secs(10)));
    let mut sent: Vec<i32> = rpc
        .calls::<tl_fns::messages::UpdateDialogFilter>()
        .iter()
        .map(|c| c.id)
        .collect();
    sent.sort_unstable();
    assert_eq!(sent, vec![3, 4]);
    let left_in_folders = live.read_session(|s| {
        [3, 4]
            .iter()
            .filter(|id| {
                s.filters()
                    .get(**id)
                    .is_some_and(|f| f.always.contains(&data_peer()))
            })
            .count()
    });
    assert_eq!(left_in_folders, 0, "the local folders keep the removal");
}

/// A server that takes every folder and knows `folder` as folder 5.
fn folder_server(folder: Option<tl_enums::DialogFilter>) -> (FakeRpcClient, LiveSession) {
    let (rpc, live) = slow_failing_server();
    rpc.set_handler(move |ctor, _| match ctor {
        tl_fns::messages::UpdateDialogFilter::CONSTRUCTOR_ID => Some(true.to_bytes()),
        tl_fns::messages::GetDialogFilters::CONSTRUCTOR_ID => {
            let filters = tl_types::messages::DialogFilters {
                tags_enabled: false,
                filters: vec![folder.clone()?],
            };
            Some(tl_enums::messages::DialogFilters::DialogFilters(filters).to_bytes())
        }
        _ => None,
    });
    (rpc, live)
}

fn set_folder(
    live: &LiveSession,
    flags: ChatFilterFlags,
    always: &[DataPeerId],
    pins: &[DataPeerId],
) {
    let title = tg_data::TextWithEntities {
        text: "Work ⭐".to_owned(),
        entities: vec![tg_data::TextEntity {
            offset: 5,
            length: 1,
            kind: tg_data::EntityKind::CustomEmoji {
                document_id: tg_data::DocumentId(777),
                force_static: false,
            },
        }],
    };
    let filter = ChatFilter::new(
        5,
        title,
        "",
        None,
        flags,
        always.iter().copied().collect(),
        pins.to_vec(),
        BTreeSet::new(),
    );
    live.write_session(|s| s.set_filter(filter));
}

const FOLDER: DialogListQuery = DialogListQuery::Filter(FilterId(5));

#[test]
fn a_pin_in_a_shared_folder_keeps_it_shared_and_keeps_its_name() {
    let (rpc, mut live) = folder_server(None);
    let flags = ChatFilterFlags::CHATLIST | ChatFilterFlags::STATIC_TITLE;
    set_folder(&live, flags, &[data_peer()], &[]);
    assert!(live.toggle_pin(peer(), FOLDER));
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    let sent = rpc.calls::<tl_fns::messages::UpdateDialogFilter>();
    let Some(tl_enums::DialogFilter::Chatlist(folder)) = &sent[0].filter else {
        panic!("the shared folder is sent as {:?}", sent[0].filter);
    };
    let tl_enums::TextWithEntities::TextWithEntities(title) = &folder.title;
    assert_eq!(title.entities.len(), 1, "the emoji of the name is gone");
    assert!(folder.title_noanimate);
    assert_eq!(
        (folder.pinned_peers.len(), folder.include_peers.len()),
        (1, 0)
    );
}

#[test]
fn a_pin_in_a_folder_drops_no_chat_that_is_not_loaded_yet() {
    let later = tl_enums::InputPeer::User(tl_types::InputPeerUser {
        user_id: 4_321,
        access_hash: 99,
    });
    let on_server = tl_enums::DialogFilter::DialogFilter(tl_types::DialogFilter {
        contacts: false,
        non_contacts: false,
        groups: false,
        broadcasts: false,
        bots: false,
        exclude_muted: false,
        exclude_read: false,
        exclude_archived: false,
        title_noanimate: false,
        id: 5,
        title: tl_enums::TextWithEntities::TextWithEntities(tl_types::TextWithEntities {
            text: "Work".to_owned(),
            entities: Vec::new(),
        }),
        emoticon: None,
        color: None,
        pinned_peers: Vec::new(),
        include_peers: vec![later.clone()],
        exclude_peers: Vec::new(),
    });
    let unknown = DataPeerId::from_user(DataUserId(4_321));

    let (rpc, mut live) = folder_server(Some(on_server));
    set_folder(
        &live,
        ChatFilterFlags::empty(),
        &[data_peer(), unknown],
        &[],
    );
    assert!(live.toggle_pin(peer(), FOLDER));
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    let sent = rpc.calls::<tl_fns::messages::UpdateDialogFilter>();
    let Some(tl_enums::DialogFilter::DialogFilter(folder)) = &sent[0].filter else {
        panic!("{:?}", sent[0].filter);
    };
    assert_eq!(folder.include_peers, vec![later]);

    // Without an answer the folder goes back to what it was.
    let (rpc, mut live) = folder_server(None);
    set_folder(
        &live,
        ChatFilterFlags::empty(),
        &[data_peer(), unknown],
        &[],
    );
    // The refusal does not come before the click was looked at.
    rpc.hold();
    assert!(live.toggle_pin(peer(), FOLDER), "it shows at once");
    rpc.answer();
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    let pinned = live.read_session(|s| s.filters().get(5).expect("folder").pinned.clone());
    assert!(pinned.is_empty(), "the pin is taken back: {pinned:?}");
    assert_eq!(live.take_background_failures().len(), 1);
    assert!(
        rpc.calls::<tl_fns::messages::UpdateDialogFilter>()
            .is_empty()
    );
}

#[test]
fn dragging_a_pin_in_a_folder_moves_the_chat_that_was_dragged() {
    let (_rpc, mut live) = folder_server(Some(tl_enums::DialogFilter::Default));
    let second = DataPeerId::from_user(DataUserId(5_555));
    let users = [super::tests_reply_targets::tl_user(5_555, "Second")];
    live.write_session(|s| {
        tg_api::convert::apply_tl_users_and_chats(s, &users, &[]);
        for user in [data_peer(), second] {
            s.insert_message(tg_data::Message::new_text(
                user,
                tg_data::MsgId(30),
                Some(user),
                1_750_000_000,
                tg_data::TextWithEntities::plain("hi"),
            ));
        }
    });
    // The first pin has no row: a group that is not loaded yet.
    let hidden = DataPeerId::from_chat(tg_data::ChatId(8_888));
    let pins = [hidden, data_peer(), second];
    set_folder(&live, ChatFilterFlags::empty(), &pins, &pins);
    let rows = live.dialog_slice(FOLDER, 0, 10).entries;
    let rows: Vec<_> = rows.iter().map(|row| row.peer_id).collect();
    assert_eq!(rows, vec![peer(), PeerId(second.0)]);

    assert!(live.reorder_pinned(FOLDER, 0, 1));
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    let order = live.read_session(|s| s.filters().get(5).expect("folder").pinned.clone());
    assert_eq!(order, vec![hidden, second, data_peer()]);
}
