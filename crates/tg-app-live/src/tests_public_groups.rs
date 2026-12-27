//! What a trial with real public groups found.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tg_app_core::history::backend::{
    BackgroundFailure, HistoryBackend, Layer233ExtrasBackend, ListState, Loadable, ServerList,
};
use tg_app_core::history::pending_sends::ChatAction;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_data::{ChannelFlags, ChannelId, PeerId as DataPeerId};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_reply_targets::{FakeRpcClient, PEER_ID, build_live, tl_message, tl_user_peer};
use crate::LiveSession;
use crate::window_waits::while_drawing;

/// The answer takes so long that a window that waits for it would be noticed.
const SLOW: Duration = Duration::from_millis(400);

pub(super) fn group() -> PeerId {
    PeerId(DataPeerId::from_channel(ChannelId(700)).0)
}

pub(super) fn session() -> (FakeRpcClient, LiveSession) {
    let message = tl_message(10, tl_user_peer(PEER_ID), PEER_ID, "hello", None);
    build_live(
        DataPeerId::from_user(tg_data::UserId(PEER_ID as u64)),
        vec![message],
    )
}

/// Changes the group as the server would.
pub(super) fn change_group(live: &LiveSession, change: impl FnOnce(&mut tg_data::Channel)) {
    let session = Arc::clone(live.runtime().session());
    let mut session = session.blocking_write();
    change(session.channel_mut(ChannelId(700)).expect("the group"));
}

fn no_updates() -> tl_enums::Updates {
    tl_enums::Updates::Updates(tl_types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    })
}

#[test]
fn joining_does_not_wait_and_is_asked_for_once() {
    let (rpc, mut live) = session();
    change_group(&live, |g| g.flags |= ChannelFlags::LEFT);
    let refuse = Arc::new(AtomicBool::new(false));
    let refused = Arc::clone(&refuse);
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::channels::JoinChannel::CONSTRUCTOR_ID).then(|| {
            std::thread::sleep(SLOW);
            if refused.load(Ordering::SeqCst) {
                return Vec::new();
            }
            tl_enums::messages::ChatInviteJoinResult::Ok(
                tl_types::messages::ChatInviteJoinResultOk {
                    updates: no_updates(),
                },
            )
            .to_bytes()
        })
    });
    let started = Instant::now();
    for _ in 0..2 {
        while_drawing(|| live.join_chat(group())).expect("on its way");
    }
    assert!(started.elapsed() < SLOW / 2);
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    assert_eq!(rpc.calls::<tl_fns::channels::JoinChannel>().len(), 1);
    assert!(live.take_background_failures().is_empty());

    refuse.store(true, Ordering::SeqCst);
    live.join_chat(group()).expect("on its way");
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    let failures = live.take_background_failures();
    assert!(
        matches!(
            failures.as_slice(),
            [BackgroundFailure::Action {
                action: ChatAction::Join(true),
                ..
            }]
        ),
        "{failures:?}"
    );
}

fn messages_of(texts: &[&str]) -> Vec<u8> {
    let peer = tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 700 });
    let messages: Vec<_> = texts
        .iter()
        .zip(20..)
        .map(|(text, id)| tl_message(id, peer.clone(), PEER_ID, text, None))
        .collect();
    tl_enums::messages::Messages::Messages(tl_types::messages::Messages {
        messages,
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
    .to_bytes()
}

fn no_dialogs() -> Vec<u8> {
    tl_enums::messages::SavedDialogs::SavedDialogs(tl_types::messages::SavedDialogs {
        dialogs: Vec::new(),
        messages: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
    .to_bytes()
}

fn no_topics() -> Vec<u8> {
    tl_enums::messages::ForumTopics::ForumTopics(tl_types::messages::ForumTopics {
        order_by_create_date: false,
        count: 0,
        topics: Vec::new(),
        messages: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        pts: 0,
        top_icons: None,
    })
    .to_bytes()
}

type Read = fn(&mut LiveSession);

type ListCase = (ServerList, Read, u32, fn() -> Vec<u8>);

/// Every list, how the window reads it, its request and an answer to it.
fn lists() -> Vec<ListCase> {
    vec![
        (
            ServerList::Topics(group()),
            |live| drop(live.forum_topics(group())),
            tl_fns::messages::GetForumTopics::CONSTRUCTOR_ID,
            no_topics,
        ),
        (
            ServerList::SavedChats(group()),
            |live| drop(live.saved_sublists(group())),
            tl_fns::messages::GetPinnedSavedDialogs::CONSTRUCTOR_ID,
            no_dialogs,
        ),
        (
            ServerList::DirectMessages(group()),
            |live| drop(live.monoforum_sublists(group())),
            tl_fns::messages::GetSavedDialogs::CONSTRUCTOR_ID,
            no_dialogs,
        ),
        (
            ServerList::Pinned(group(), None),
            |live| drop(live.pinned_full_messages(group(), None)),
            tl_fns::messages::Search::CONSTRUCTOR_ID,
            || messages_of(&[]),
        ),
        (
            ServerList::Pinned(group(), Some(MsgId(5))),
            |live| drop(live.pinned_full_messages(group(), Some(MsgId(5)))),
            tl_fns::messages::Search::CONSTRUCTOR_ID,
            || messages_of(&[]),
        ),
        (
            ServerList::Scheduled(group()),
            |live| drop(live.scheduled_messages(group(), None)),
            tl_fns::messages::GetScheduledHistory::CONSTRUCTOR_ID,
            || messages_of(&[]),
        ),
    ]
}

#[test]
fn no_list_holds_the_window_and_one_that_failed_is_asked_for_again() {
    for (list, read, request, answer) in lists() {
        let (rpc, mut live) = session();
        change_group(&live, |g| g.flags |= ChannelFlags::FORUM);
        let (asked, fails) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(true)),
        );
        let (count, bad) = (Arc::clone(&asked), Arc::clone(&fails));
        rpc.set_handler(move |ctor, _| {
            if ctor == tl_fns::messages::GetSavedDialogs::CONSTRUCTOR_ID && ctor != request {
                return Some(no_dialogs());
            }
            (ctor == request).then(|| {
                count.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(SLOW);
                if bad.load(Ordering::SeqCst) {
                    // Nothing that could be read, as `500 RPC_CALL_FAIL` until the time limit.
                    Vec::new()
                } else {
                    answer()
                }
            })
        });
        let started = Instant::now();
        while_drawing(|| read(&mut live));
        assert_eq!(live.list_state(list), ListState::Loading, "{list:?}");
        // The window reads the session in every frame: the request does not keep it.
        live.read_session(|s| assert!(s.peer(DataPeerId(group().0)).is_some()));
        while_drawing(|| read(&mut live));
        assert!(started.elapsed() < SLOW / 2, "{list:?} held the window");

        let wait = |live: &LiveSession| assert!(live.wait_for_lists(Duration::from_secs(10)));
        wait(&live);
        assert_eq!(live.list_state(list), ListState::Failed, "{list:?}");
        while_drawing(|| read(&mut live));
        assert_eq!(live.list_state(list), ListState::Failed, "not at once");
        assert_eq!(asked.load(Ordering::SeqCst), 1, "{list:?}: once");

        fails.store(false, Ordering::SeqCst);
        live.list_loads.retry_now(list);
        while_drawing(|| read(&mut live));
        let again = live.list_state(list);
        assert_eq!(again, ListState::Failed, "{list:?}: the note stays");
        wait(&live);
        assert_eq!(live.list_state(list), ListState::Ready, "{list:?}: here");
        while_drawing(|| read(&mut live));
        assert_eq!(live.list_state(list), ListState::Ready);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "{list:?}: never again");
    }
}

/// The first page of the group, once the answer is there.
fn first_page(live: &LiveSession) -> tg_app_core::history::backend::HistorySlice {
    let started = Instant::now();
    loop {
        match live.try_load_slice_around(group(), MsgId::SHOW_AT_END, 40, 0) {
            Loadable::Ready(page) => return page,
            Loadable::Loading if started.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            state => panic!("{state:?}"),
        }
    }
}

#[test]
fn a_chat_without_its_first_page_is_not_an_empty_one() {
    let (rpc, live) = session();
    let fails = Arc::new(AtomicBool::new(true));
    let bad = Arc::clone(&fails);
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::messages::GetHistory::CONSTRUCTOR_ID).then(|| {
            if bad.load(Ordering::SeqCst) {
                Vec::new()
            } else {
                messages_of(&[])
            }
        })
    });
    let failed = first_page(&live);
    assert!(failed.messages.is_empty() && !failed.loaded_at_bottom);
    let asked = || rpc.calls::<tl_fns::messages::GetHistory>().len();
    let before = asked();
    first_page(&live);
    assert_eq!(asked(), before, "not at once");

    fails.store(false, Ordering::SeqCst);
    let started = Instant::now();
    let mut page = first_page(&live);
    while !page.loaded_at_bottom && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
        page = first_page(&live);
    }
    assert!(
        page.messages.is_empty() && page.loaded_at_bottom,
        "{page:?}"
    );
    assert_eq!(asked(), before + 1);
    first_page(&live);
    assert_eq!(asked(), before + 1, "an empty chat is not asked for again");
}
