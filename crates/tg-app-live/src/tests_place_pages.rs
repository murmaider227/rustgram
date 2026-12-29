//! Topics, comments and direct messages of a channel come in pages, follow what happens to their
//! messages, and are read where they are.

use std::sync::{Arc, Mutex};

use tg_data::{ChannelId, FullMsgId as DataFullMsgId, PeerId as DataPeerId, UserId as DataUserId};
use tg_tl::{
    Deserializable, Identifiable, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, Reply, SELF_ID, build_live, tl_message, tl_user_peer, wait_until,
};
use crate::LiveSession;
use crate::convert::to_data_msg;
use tg_app_core::history::backend::{
    HistoryBackend, HistorySlice, Layer233ExtrasBackend, Loadable, SendPlace,
};
use tg_app_core::history::places::{COMMENTS_DIVIDER_ID, HeldRange, PageAt};
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{MsgId, PeerId};

const GROUP_ID: i64 = 700;
const BROADCAST_ID: i64 = 800;
const TOP: i32 = 5;

fn user() -> PeerId {
    PeerId(DataPeerId::from_user(DataUserId(PEER_ID as u64)).0)
}

fn group() -> PeerId {
    PeerId(DataPeerId::from_channel(ChannelId(GROUP_ID as u64)).0)
}

fn channel() -> PeerId {
    PeerId(DataPeerId::from_channel(ChannelId(BROADCAST_ID as u64)).0)
}

fn tl_group() -> tl_enums::Peer {
    tl_enums::Peer::Channel(tl_types::PeerChannel {
        channel_id: GROUP_ID,
    })
}

fn topic() -> SendPlace {
    SendPlace::thread(ThreadKey::Topic {
        peer_id: group(),
        topic_root_id: MsgId(TOP),
    })
}

fn comments() -> SendPlace {
    SendPlace::thread(ThreadKey::Replies {
        peer_id: channel(),
        root_msg_id: MsgId(40),
    })
}

fn direct() -> SendPlace {
    SendPlace::thread(ThreadKey::SavedSublist {
        peer_id: group(),
        sublist_peer_id: user(),
    })
}

fn in_thread(id: i32, from: i64, text: &str) -> tl_enums::Message {
    let reply = Reply {
        to: TOP,
        peer: None,
        quote: None,
        from_name: None,
        top: Some(TOP),
    };
    tl_message(id, tl_group(), from, text, Some(reply))
}

fn to_person(id: i32, text: &str) -> tl_enums::Message {
    let mut message = tl_message(id, tl_group(), PEER_ID, text, None);
    if let tl_enums::Message::Message(m) = &mut message {
        m.saved_peer_id = Some(tl_user_peer(PEER_ID));
    }
    message
}

/// Answers page requests for `ids` the way the server does.
#[derive(Clone)]
struct Pages {
    ids: Arc<Mutex<Vec<i32>>>,
    refuse: Arc<Mutex<bool>>,
    never_read: Arc<Mutex<bool>>,
    make: fn(i32) -> tl_enums::Message,
}

impl Pages {
    fn serve(rpc: &FakeRpcClient, ids: Vec<i32>, make: fn(i32) -> tl_enums::Message) -> Self {
        let pages = Self {
            ids: Arc::new(Mutex::new(ids)),
            refuse: Arc::default(),
            never_read: Arc::default(),
            make,
        };
        let own = pages.clone();
        rpc.set_handler(move |ctor, bytes| own.answer(ctor, bytes));
        pages
    }

    fn answer_all(&self, rpc: &FakeRpcClient) {
        let own = self.clone();
        rpc.set_handler(move |ctor, bytes| own.answer(ctor, bytes));
    }

    fn answer(&self, ctor: u32, bytes: &[u8]) -> Option<Vec<u8>> {
        if *self.refuse.lock().expect("refuse") {
            return None;
        }
        if ctor == tl_fns::messages::GetReplies::CONSTRUCTOR_ID {
            let r = tl_fns::messages::GetReplies::from_bytes(bytes).ok()?;
            assert_eq!(r.msg_id, TOP);
            return Some(self.page(r.offset_id, r.add_offset, r.limit));
        }
        if ctor == tl_fns::messages::GetSavedHistory::CONSTRUCTOR_ID {
            let r = tl_fns::messages::GetSavedHistory::from_bytes(bytes).ok()?;
            assert!(
                r.parent_peer.is_some(),
                "direct messages name their channel"
            );
            return Some(self.page(r.offset_id, r.add_offset, r.limit));
        }
        if ctor == tl_fns::messages::GetDiscussionMessage::CONSTRUCTOR_ID {
            let post = tl_message(TOP, tl_group(), PEER_ID, "The post", None);
            let ids = self.ids.lock().expect("ids").clone();
            let never_read = *self.never_read.lock().expect("never read");
            return Some(
                tl_enums::messages::DiscussionMessage::DiscussionMessage(
                    tl_types::messages::DiscussionMessage {
                        messages: vec![post],
                        max_id: ids.last().copied(),
                        read_inbox_max_id: (!never_read).then(|| ids[ids.len() - 3]),
                        read_outbox_max_id: None,
                        unread_count: if never_read { ids.len() as i32 } else { 2 },
                        chats: Vec::new(),
                        users: Vec::new(),
                    },
                )
                .to_bytes(),
            );
        }
        None
    }

    fn page(&self, offset_id: i32, add_offset: i32, limit: i32) -> Vec<u8> {
        let newest_first: Vec<i32> = {
            let ids = self.ids.lock().expect("ids");
            ids.iter().rev().copied().collect()
        };
        let start = newest_first
            .iter()
            .position(|&id| offset_id == 0 || id < offset_id)
            .unwrap_or(newest_first.len()) as i32
            + add_offset;
        let end = (start + limit).clamp(0, newest_first.len() as i32) as usize;
        let start = start.clamp(0, end as i32) as usize;
        tl_enums::messages::Messages::ChannelMessages(tl_types::messages::ChannelMessages {
            inexact: false,
            pts: 1,
            count: newest_first.len() as i32,
            offset_id_offset: None,
            messages: newest_first[start..end]
                .iter()
                .map(|&id| (self.make)(id))
                .collect(),
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        })
        .to_bytes()
    }
}

fn thread_message(id: i32) -> tl_enums::Message {
    in_thread(
        id,
        if id % 10 == 0 { SELF_ID } else { PEER_ID },
        &format!("message {id}"),
    )
}

fn direct_message(id: i32) -> tl_enums::Message {
    to_person(id, &format!("message {id}"))
}

fn live() -> (FakeRpcClient, LiveSession) {
    build_live(
        DataPeerId(user().0),
        vec![tl_message(
            10,
            tl_user_peer(PEER_ID),
            PEER_ID,
            "hello",
            None,
        )],
    )
}

/// Asks like a list does, frame by frame, until the page is there.
fn page(live: &LiveSession, place: SendPlace, at: PageAt) -> HistorySlice {
    let mut found = None;
    assert!(wait_until(|| {
        match live.place_page(place, at, 30, 30) {
            Loadable::Ready(slice) => found = Some(slice),
            Loadable::Loading => {}
            Loadable::Failed => panic!("the page {at:?} failed"),
        }
        found.is_some()
    }));
    found.expect("page")
}

fn ids(slice: &HistorySlice) -> Vec<i32> {
    slice.messages.iter().map(|m| m.id.0).collect()
}

fn update(update: tl_enums::Update) -> tl_enums::Updates {
    tl_enums::Updates::Updates(tl_types::Updates {
        updates: vec![update],
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_795_340_011,
        seq: 0,
    })
}

fn arrives(message: tl_enums::Message) -> tl_enums::Updates {
    update(tl_enums::Update::NewChannelMessage(
        tl_types::UpdateNewChannelMessage {
            message,
            pts: 1,
            pts_count: 0,
        },
    ))
}

#[test]
fn a_long_topic_opens_at_its_end_without_waiting_and_loads_both_ways() {
    let (rpc, live) = live();
    Pages::serve(&rpc, (101..=400).collect(), thread_message);
    let first = live.place_page(topic(), PageAt::Around(MsgId::SHOW_AT_END), 30, 30);
    assert!(
        first.is_loading(),
        "the caller does not wait for the server"
    );
    let end = page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END));
    assert_eq!(ids(&end).last(), Some(&400));
    assert!(end.loaded_at_bottom && !end.loaded_at_top);
    assert_eq!(end.total_count, 300, "all of them, loaded or not");

    let mut oldest = ids(&end)[0];
    while oldest > 101 {
        let older = page(&live, topic(), PageAt::Before(MsgId(oldest)));
        let got = ids(&older);
        assert_eq!(got.last(), Some(&(oldest - 1)), "no gap and no double");
        oldest = got[0];
        assert_eq!(older.loaded_at_top, oldest == 101);
    }
}

#[test]
fn a_jump_to_an_old_message_leaves_a_gap_that_later_pages_close() {
    let (rpc, live) = live();
    Pages::serve(&rpc, (101..=400).collect(), thread_message);
    page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END));
    let old = page(&live, topic(), PageAt::Around(MsgId(180)));
    assert!(ids(&old).contains(&180));
    assert!(!old.loaded_at_bottom && !old.loaded_at_top);
    // What the list at the end holds is still known, whatever else was looked at.
    let held = HeldRange {
        count: 40,
        first: MsgId(380),
        last: None,
    };
    let now = live.place_now(topic(), held).expect("known");
    assert_eq!(ids(&now), (380..=400).collect::<Vec<_>>());

    let mut newest = *ids(&old).last().expect("page");
    while newest < 400 {
        let newer = page(&live, topic(), PageAt::After(MsgId(newest)));
        assert_eq!(ids(&newer).first(), Some(&(newest + 1)));
        newest = *ids(&newer).last().expect("page");
    }
}

#[test]
fn an_open_topic_follows_new_edited_and_deleted_messages_and_reactions() {
    let (rpc, live) = live();
    Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END));
    let held = HeldRange {
        count: 40,
        first: MsgId(101),
        last: None,
    };
    let now = || live.place_now(topic(), held).expect("known");
    let before = live.place_version(topic());

    rpc.push_updates(arrives(in_thread(104, PEER_ID, "new one")));
    // A message of another topic of the same group stays out.
    let other = Reply {
        to: 6,
        peer: None,
        quote: None,
        from_name: None,
        top: Some(6),
    };
    rpc.push_updates(arrives(tl_message(
        105,
        tl_group(),
        PEER_ID,
        "elsewhere",
        Some(other),
    )));
    assert!(wait_until(|| ids(&now()) == [101, 102, 103, 104]));
    assert_ne!(live.place_version(topic()), before, "the list looks again");

    rpc.push_updates(update(tl_enums::Update::EditChannelMessage(
        tl_types::UpdateEditChannelMessage {
            message: in_thread(102, PEER_ID, "changed"),
            pts: 1,
            pts_count: 0,
        },
    )));
    assert!(wait_until(|| now().messages[1].text.text == "changed"));

    // Only the session knows of this change: no message comes with it.
    live.write_session(|s| {
        let id = DataFullMsgId::new(DataPeerId(group().0), to_data_msg(MsgId(103)));
        let mut message = s.message(id).expect("in the session").clone();
        message.views = Some(77);
        s.edit_message(message);
    });
    assert_eq!(now().messages[2].views, Some(77));

    rpc.push_updates(update(tl_enums::Update::DeleteChannelMessages(
        tl_types::UpdateDeleteChannelMessages {
            channel_id: GROUP_ID,
            messages: vec![101],
            pts: 1,
            pts_count: 0,
        },
    )));
    assert!(wait_until(|| ids(&now()) == [102, 103, 104]));
}

#[test]
fn comments_show_the_post_and_belong_to_the_discussion_group() {
    let (rpc, mut live) = live();
    Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    assert_eq!(live.place_peer(comments()), None, "not known yet");
    let all = page(&live, comments(), PageAt::Around(MsgId::SHOW_AT_UNREAD));
    assert_eq!(live.place_peer(comments()), Some(group()));
    assert_eq!(ids(&all), [TOP, COMMENTS_DIVIDER_ID.0, 101, 102, 103]);
    assert!(all.messages.iter().all(|m| m.peer_id == group()));
    assert_eq!(all.messages[0].text.text, "The post");
    assert_eq!(
        (all.first_unread_id, all.unread_count),
        (Some(MsgId(102)), 2)
    );

    live.mark_place_read(comments(), MsgId(103));
    let read = live.place_page(comments(), PageAt::Around(MsgId::SHOW_AT_END), 30, 30);
    assert_eq!(read.ready().map(|slice| slice.unread_count), Some(0));
    assert!(wait_until(|| {
        !rpc.calls::<tl_fns::messages::ReadDiscussion>().is_empty()
    }));
    let request = &rpc.calls::<tl_fns::messages::ReadDiscussion>()[0];
    assert_eq!((request.msg_id, request.read_max_id), (TOP, 103));
    assert!(matches!(
        &request.peer,
        tl_enums::InputPeer::Channel(c) if c.channel_id == GROUP_ID
    ));
}

#[test]
fn direct_messages_come_in_pages_follow_and_are_read_with_their_person() {
    let (rpc, mut live) = live();
    Pages::serve(&rpc, (101..=180).collect(), direct_message);
    let end = page(&live, direct(), PageAt::Around(MsgId::SHOW_AT_END));
    assert_eq!(ids(&end).last(), Some(&180));
    let older = page(&live, direct(), PageAt::Before(MsgId(ids(&end)[0])));
    assert!(!older.messages.is_empty());

    rpc.push_updates(arrives(to_person(181, "one more")));
    let held = HeldRange {
        count: 40,
        first: MsgId(170),
        last: None,
    };
    assert!(wait_until(|| {
        live.place_now(direct(), held)
            .is_some_and(|now| ids(&now).last() == Some(&181))
    }));
    live.mark_place_read(direct(), MsgId(181));
    assert!(wait_until(|| {
        rpc.calls::<tl_fns::messages::ReadSavedHistory>()
            .iter()
            .any(|r| r.max_id == 181 && matches!(r.peer, tl_enums::InputPeer::User(_)))
    }));
    assert!(rpc.calls::<tl_fns::messages::ReadHistory>().is_empty());
    assert!(live.suggested_post_for(group(), MsgId(181)).is_none());
}

#[test]
fn a_page_that_failed_is_asked_for_again_and_a_closed_topic_keeps_its_end() {
    let (rpc, live) = live();
    let server = Pages::serve(&rpc, (101..=400).collect(), thread_message);
    *server.refuse.lock().expect("refuse") = true;
    let at = PageAt::Around(MsgId::SHOW_AT_END);
    assert!(wait_until(|| {
        live.place_page(topic(), at, 30, 30) == Loadable::Failed
    }));
    let asked = rpc.calls::<tl_fns::messages::GetReplies>().len();
    assert_eq!(live.place_page(topic(), at, 30, 30), Loadable::Failed);
    assert_eq!(rpc.calls::<tl_fns::messages::GetReplies>().len(), asked);
    *server.refuse.lock().expect("refuse") = false;
    assert!(wait_until(|| {
        matches!(live.place_page(topic(), at, 30, 30), Loadable::Ready(_))
    }));

    live.set_place_open(topic(), true);
    live.set_place_open(topic(), true);
    let mut oldest = 351;
    while oldest > 101 {
        oldest = ids(&page(&live, topic(), PageAt::Before(MsgId(oldest))))[0];
    }
    let everything = HeldRange {
        count: 40,
        first: MsgId(101),
        last: None,
    };
    live.set_place_open(topic(), false);
    let now = live
        .place_now(topic(), everything)
        .expect("another list shows it");
    assert_eq!(now.messages.len(), 300);
    live.set_place_open(topic(), false);
    assert!(live.place_now(topic(), everything).is_none());
    let end = live.place_page(topic(), at, 30, 30).ready().expect("kept");
    assert_eq!(ids(&end).last(), Some(&400));
}

#[test]
fn a_second_view_of_a_chat_leaves_the_updates_to_the_main_view() {
    let (rpc, mut live) = live();
    let chat = SendPlace::chat(user());
    let at = PageAt::Around(MsgId::SHOW_AT_END);
    assert_eq!(ids(&page(&live, chat, at)), [10]);
    let _ = live.drain_history_updates(user());
    rpc.push_updates(update(tl_enums::Update::NewMessage(
        tl_types::UpdateNewMessage {
            message: tl_message(12, tl_user_peer(PEER_ID), PEER_ID, "to both", None),
            pts: 1,
            pts_count: 0,
        },
    )));
    let held = HeldRange {
        count: 1,
        first: MsgId(10),
        last: None,
    };
    assert!(wait_until(|| {
        live.place_now(chat, held)
            .is_some_and(|now| ids(&now) == [10, 12])
    }));
    let _ = live.place_page(chat, at, 30, 30);
    let heard = live.drain_history_updates(user());
    assert!(
        heard.iter().any(|u| matches!(
            u,
            tg_app_core::history::backend::HistoryLiveUpdate::MessageAdded(m) if m.id == MsgId(12)
        )),
        "{heard:?}"
    );

    // The chat stays loaded until the last view of it is gone.
    let open = || live.read_session(|s| s.is_history_open(DataPeerId(user().0)));
    live.set_history_open(user(), true);
    live.set_place_open(chat, true);
    assert!(wait_until(open));
    live.set_history_open(user(), false);
    std::thread::sleep(std::time::Duration::from_millis(60));
    assert!(open(), "the window still shows it");
    live.set_place_open(chat, false);
    assert!(wait_until(|| !open()));
}

#[test]
fn an_answer_to_a_direct_message_names_the_message_and_the_person() {
    let (rpc, mut live) = live();
    Pages::serve(&rpc, vec![101, 102], direct_message);
    page(&live, direct(), PageAt::Around(MsgId::SHOW_AT_END));
    let text = tg_text::TextWithEntities::simple("Yes");
    let sent = live
        .send_monoforum_reply(group(), user(), text, None, Some((MsgId(101), None)))
        .expect("queued");
    assert!(sent.is_sending);
    assert!(wait_until(|| {
        !rpc.calls::<tl_fns::messages::SendMessage>().is_empty()
    }));
    let request = &rpc.calls::<tl_fns::messages::SendMessage>()[0];
    let Some(tl_enums::InputReplyTo::Message(reply)) = &request.reply_to else {
        panic!("{:?}", request.reply_to);
    };
    assert_eq!(reply.reply_to_msg_id, 101);
    assert!(matches!(
        reply.monoforum_peer_id,
        Some(tl_enums::InputPeer::User(_))
    ));
}

fn deletes(ids: Vec<i32>) -> tl_enums::Updates {
    update(tl_enums::Update::DeleteChannelMessages(
        tl_types::UpdateDeleteChannelMessages {
            channel_id: GROUP_ID,
            messages: ids,
            pts: 1,
            pts_count: 0,
        },
    ))
}

/// A list that has everything from `first` on.
fn from(first: i32) -> HeldRange {
    HeldRange {
        count: 40,
        first: MsgId(first),
        last: None,
    }
}

fn held(live: &LiveSession, place: SendPlace, first: i32) -> Vec<i32> {
    live.place_now(place, from(first))
        .map(|now| ids(&now))
        .unwrap_or_default()
}

fn into_session(live: &LiveSession, message: &tl_enums::Message) {
    let own = DataUserId(SELF_ID as u64);
    let message = tg_api::convert::message_from_tl(message, own).expect("a message");
    live.write_session(|s| s.insert_new_unread_message(message));
}

fn make_forum(live: &LiveSession, topics: Vec<tg_data::ForumTopicData>) {
    let id = ChannelId(GROUP_ID as u64);
    live.write_session(|s| {
        s.channel_mut(id)
            .expect("the group")
            .flags
            .insert(tg_data::ChannelFlags::FORUM);
        let forum = s.ensure_forum(DataPeerId::from_channel(id));
        for topic in topics {
            forum.topics.insert(topic.root_id, topic);
        }
    });
}

#[test]
fn a_message_the_person_deletes_goes_from_the_topic_and_only_a_refusal_brings_it_back() {
    let (rpc, mut live) = live();
    let server = Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END));
    let own = server.clone();
    let taken = Arc::new(Mutex::new(true));
    let takes = Arc::clone(&taken);
    rpc.set_handler(move |ctor, bytes| {
        if ctor == tl_fns::channels::DeleteMessages::CONSTRUCTOR_ID {
            let affected = tl_types::messages::AffectedMessages {
                pts: 1,
                pts_count: 0,
            };
            let answer = tl_enums::messages::AffectedMessages::AffectedMessages(affected);
            std::thread::sleep(std::time::Duration::from_millis(60));
            return takes.lock().expect("takes").then(|| answer.to_bytes());
        }
        own.answer(ctor, bytes)
    });
    live.delete_messages(group(), &[MsgId(102)], true)
        .expect("queued");
    assert_eq!(held(&live, topic(), 101), [101, 103], "at once");
    assert!(wait_until(|| {
        !rpc.calls::<tl_fns::channels::DeleteMessages>().is_empty()
    }));
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert_eq!(held(&live, topic(), 101), [101, 103], "and for good");

    *taken.lock().expect("takes") = false;
    live.delete_messages(group(), &[MsgId(103)], true)
        .expect("queued");
    assert_eq!(held(&live, topic(), 101), [101]);
    assert!(wait_until(|| held(&live, topic(), 101) == [101, 103]));
}

#[test]
fn what_only_the_session_deleted_goes_from_every_place() {
    let (rpc, live) = live();
    Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    page(&live, comments(), PageAt::Around(MsgId::SHOW_AT_END));
    page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END));
    // `updates.getChannelDifference` after a pause: no update of its own.
    live.write_session(|s| s.delete_messages(DataPeerId(group().0), &[to_data_msg(MsgId(102))]));
    for place in [topic(), comments()] {
        assert!(
            wait_until(|| held(&live, place, 101) == [101, 103]),
            "{place:?}"
        );
    }
}

/// Answers page requests, but only after `updates` were taken in.
fn serve_after(rpc: &FakeRpcClient, server: &Pages, updates: tl_enums::Updates) {
    let (own, updates_of) = (server.clone(), rpc.clone());
    let updates = Mutex::new(Some(updates));
    rpc.set_handler(move |ctor, bytes| {
        let answer = own.answer(ctor, bytes);
        if ctor == tl_fns::messages::GetReplies::CONSTRUCTOR_ID
            && let Some(updates) = updates.lock().expect("updates").take()
        {
            updates_of.push_updates(updates);
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        answer
    });
}

#[test]
fn what_happens_while_the_first_page_loads_is_not_lost() {
    let (rpc, live) = live();
    let server = Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    serve_after(&rpc, &server, arrives(in_thread(104, PEER_ID, "meanwhile")));
    let at = PageAt::Around(MsgId::SHOW_AT_END);
    assert_eq!(ids(&page(&live, topic(), at)), [101, 102, 103, 104]);

    let (rpc, live) = self::live();
    let server = Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    serve_after(&rpc, &server, deletes(vec![102]));
    assert_eq!(ids(&page(&live, topic(), at)), [101, 103]);
}

#[test]
fn messages_that_come_after_a_pause_reach_their_places() {
    let (rpc, live) = live();
    let server = Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END));
    into_session(&live, &in_thread(104, PEER_ID, "from the difference"));
    assert!(wait_until(
        || held(&live, topic(), 101) == [101, 102, 103, 104]
    ));
    let shown = live.place_now(topic(), from(104)).expect("known");
    assert_eq!(shown.messages[0].extra.thread_id, Some(MsgId(TOP)));

    // Whose direct message it is, only the server knows: it is asked.
    Pages {
        make: direct_message,
        ..server.clone()
    }
    .answer_all(&rpc);
    page(&live, direct(), PageAt::Around(MsgId::SHOW_AT_END));
    server.ids.lock().expect("ids").push(105);
    into_session(&live, &to_person(105, "message 105"));
    assert!(wait_until(|| {
        live.place_now(direct(), from(101))
            .is_some_and(|now| !now.loaded_at_bottom)
    }));
    let more = page(&live, direct(), PageAt::After(MsgId(103)));
    assert_eq!((ids(&more), more.loaded_at_bottom), (vec![105], false));
    let end = page(&live, direct(), PageAt::After(MsgId(105)));
    assert!(end.messages.is_empty() && end.loaded_at_bottom);
}

#[test]
fn a_topic_asks_for_what_the_server_skipped() {
    let (rpc, live) = live();
    let server = Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END));
    server.ids.lock().expect("ids").extend([104, 105]);
    crate::history_sections::messages_skipped(live.runtime().session(), Some(group()));
    let now = live.place_now(topic(), from(101)).expect("what it had");
    assert_eq!(ids(&now), [101, 102, 103]);
    assert!(!now.loaded_at_bottom, "there may be more");
    let more = page(&live, topic(), PageAt::After(MsgId(103)));
    assert_eq!(ids(&more), [104, 105]);
}

#[test]
fn messages_of_the_general_topic_arrive_although_they_name_no_topic() {
    let (rpc, live) = live();
    make_forum(&live, Vec::new());
    let answer = Reply {
        to: 90,
        peer: None,
        quote: None,
        from_name: None,
        top: None,
    };
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::messages::GetReplies::CONSTRUCTOR_ID).then(|| {
            tl_enums::messages::Messages::ChannelMessages(tl_types::messages::ChannelMessages {
                inexact: false,
                pts: 1,
                count: 1,
                offset_id_offset: None,
                messages: vec![tl_message(90, tl_group(), PEER_ID, "first", None)],
                topics: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            })
            .to_bytes()
        })
    });
    let general = SendPlace::thread(ThreadKey::Topic {
        peer_id: group(),
        topic_root_id: MsgId(1),
    });
    page(&live, general, PageAt::Around(MsgId::SHOW_AT_END));
    rpc.push_updates(arrives(tl_message(91, tl_group(), PEER_ID, "plain", None)));
    let reply = tl_message(92, tl_group(), PEER_ID, "an answer", Some(answer));
    rpc.push_updates(arrives(reply));
    assert!(wait_until(|| held(&live, general, 90) == [90, 91, 92]));
}

fn half_read_topic() -> tg_data::ForumTopicData {
    let mut topic = tg_data::ForumTopicData::new(DataPeerId(group().0), to_data_msg(MsgId(TOP)));
    topic.title = "Plans".to_owned();
    topic.read_inbox_max_id = to_data_msg(MsgId(200));
    topic.unread_count = Some(180);
    topic.top_message_id = Some(to_data_msg(MsgId(400)));
    topic.last_known_server_msg_id = to_data_msg(MsgId(400));
    topic
}

#[test]
fn a_topic_read_in_part_keeps_its_unread_count_and_opens_where_the_person_stopped() {
    let (rpc, mut live) = live();
    make_forum(&live, vec![half_read_topic()]);
    Pages::serve(&rpc, (101..=400).collect(), thread_message);
    let at = PageAt::Around(MsgId::SHOW_AT_UNREAD);
    let first = page(&live, topic(), at);
    assert_eq!(first.first_unread_id, Some(MsgId(201)));
    assert_eq!(first.unread_count, 180);

    // Ten messages more, one of them own.
    live.mark_place_read(topic(), MsgId(210));
    let again = page(&live, topic(), at);
    assert_eq!(again.first_unread_id, Some(MsgId(211)), "not at the end");
    assert_eq!(again.unread_count, 171);
    let in_list = live.read_session(|s| {
        let forum = s.forum(DataPeerId(group().0)).expect("a forum");
        let topic = forum.topic(to_data_msg(MsgId(TOP))).expect("the topic");
        topic.unread_count
    });
    assert_eq!(in_list, Some(171));

    // At the end, with the first unread ones not loaded: no line above some message.
    let end = page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END));
    assert_eq!((end.first_unread_id, end.unread_count), (None, 171));
}

#[test]
fn the_server_is_told_once_how_far_a_place_is_read_and_never_about_older_messages() {
    let (rpc, mut live) = live();
    make_forum(&live, vec![half_read_topic()]);
    let server = Pages::serve(&rpc, (101..=400).collect(), thread_message);
    page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_UNREAD));
    rpc.set_handler(move |ctor, bytes| {
        if ctor == tl_fns::messages::ReadDiscussion::CONSTRUCTOR_ID {
            std::thread::sleep(std::time::Duration::from_millis(120));
            return Some(true.to_bytes());
        }
        server.answer(ctor, bytes)
    });
    // Looking at old messages.
    for id in 120..140 {
        live.mark_place_read(topic(), MsgId(id));
    }
    // Scrolling through the unread ones.
    for id in 201..=225 {
        live.mark_place_read(topic(), MsgId(id));
    }
    let asked = || -> Vec<i32> {
        let calls = rpc.calls::<tl_fns::messages::ReadDiscussion>();
        calls.iter().map(|r| r.read_max_id).collect()
    };
    assert!(wait_until(|| asked().last() == Some(&225)));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(asked(), [201, 225]);
}

#[test]
fn closing_the_scheduled_list_of_a_topic_leaves_the_topic_alone() {
    let (rpc, live) = live();
    Pages::serve(&rpc, (101..=400).collect(), thread_message);
    live.set_place_open(topic(), true);
    let mut oldest = ids(&page(&live, topic(), PageAt::Around(MsgId::SHOW_AT_END)))[0];
    while oldest > 101 {
        oldest = ids(&page(&live, topic(), PageAt::Before(MsgId(oldest))))[0];
    }
    let scheduled = SendPlace {
        scheduled: true,
        ..topic()
    };
    live.set_place_open(scheduled, true);
    live.set_place_open(scheduled, false);
    assert_eq!(held(&live, topic(), 101).len(), 300);
}

#[test]
fn the_scheduled_list_waits_for_the_answer_the_chat_button_asked_for() {
    let (rpc, live) = live();
    let answers = Arc::new(Mutex::new(false));
    let ready = Arc::clone(&answers);
    rpc.set_handler(move |ctor, _| {
        if ctor != tl_fns::messages::GetScheduledHistory::CONSTRUCTOR_ID {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        let answers = std::mem::replace(&mut *ready.lock().expect("ready"), true);
        answers.then(|| {
            let mut message = in_thread(7, SELF_ID, "later");
            if let tl_enums::Message::Message(m) = &mut message {
                m.from_scheduled = false;
                m.out = true;
            }
            tl_enums::messages::Messages::Messages(tl_types::messages::Messages {
                messages: vec![message],
                topics: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            })
            .to_bytes()
        })
    });
    // The button above the field of the chat asks first, and this answer fails.
    assert_eq!(live.scheduled_count(group()), 0);
    let place = SendPlace {
        scheduled: true,
        ..SendPlace::chat(group())
    };
    let at = PageAt::Around(MsgId::SHOW_AT_UNREAD);
    let first = live.place_page(place, at, 30, 30);
    assert!(first.is_loading(), "nobody knows yet: {first:?}");
    let mut shown = Vec::new();
    assert!(wait_until(|| {
        if let Loadable::Ready(slice) = live.place_page(place, at, 30, 30) {
            shown = ids(&slice);
        }
        !shown.is_empty()
    }));
    assert_eq!(shown, [7]);
}

#[test]
fn comments_opened_for_the_first_time_start_at_the_post_and_can_be_read() {
    let (rpc, live) = live();
    let server = Pages::serve(&rpc, (101..=300).collect(), thread_message);
    *server.never_read.lock().expect("never read") = true;
    let first = page(&live, comments(), PageAt::Around(MsgId::SHOW_AT_UNREAD));
    assert_eq!(ids(&first)[..3], [TOP, COMMENTS_DIVIDER_ID.0, 101]);
    assert_eq!(first.first_unread_id, Some(MsgId(101)));
    assert_eq!(first.unread_count, 200);
}

#[test]
fn a_deleted_post_goes_from_its_comments_and_the_comments_stay() {
    let (rpc, live) = live();
    Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    page(&live, comments(), PageAt::Around(MsgId::SHOW_AT_END));
    assert_eq!(held(&live, comments(), TOP).len(), 5);
    rpc.push_updates(deletes(vec![TOP]));
    assert!(wait_until(
        || held(&live, comments(), TOP) == [101, 102, 103]
    ));
}

#[test]
fn comments_read_in_their_group_are_read() {
    let (rpc, live) = live();
    let server = Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    *server.never_read.lock().expect("never read") = true;
    live.write_session(|s| {
        let group = DataPeerId(group().0);
        s.insert_message(tg_data::Message::new_text(
            group,
            to_data_msg(MsgId(102)),
            Some(DataPeerId(user().0)),
            1_795_340_000,
            tg_data::TextWithEntities::default(),
        ));
        s.mark_inbox_read(group, to_data_msg(MsgId(102)), Some(1));
    });
    let page = page(&live, comments(), PageAt::Around(MsgId::SHOW_AT_UNREAD));
    assert_eq!(page.first_unread_id, Some(MsgId(103)));
    assert_eq!(page.unread_count, 1);
}

/// Everything that can go out from a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Voice,
    Round,
    File,
    Sticker,
    Gif,
    Poll,
    PollWithExtras,
    Checklist,
    Location,
    Contact,
    Track,
    Tracks,
    Forward,
    Inline,
}

const KINDS: [Kind; 15] = [
    Kind::Text,
    Kind::Voice,
    Kind::Round,
    Kind::File,
    Kind::Sticker,
    Kind::Gif,
    Kind::Poll,
    Kind::PollWithExtras,
    Kind::Checklist,
    Kind::Location,
    Kind::Contact,
    Kind::Track,
    Kind::Tracks,
    Kind::Forward,
    Kind::Inline,
];

const STICKER: u64 = 9_001;

/// What the server got: the chat, what puts the message into its place, the answered message, the
/// time, whether it is silent and whether it has an offer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Got {
    chat: String,
    place: String,
    answers: Option<i32>,
    at: Option<i32>,
    silent: bool,
    offer: bool,
}

fn name_of(peer: &tl_enums::InputPeer) -> String {
    match peer {
        tl_enums::InputPeer::Channel(c) => format!("channel {}", c.channel_id),
        tl_enums::InputPeer::User(u) => format!("user {}", u.user_id),
        tl_enums::InputPeer::Self_ => "self".to_owned(),
        other => format!("{other:?}"),
    }
}

/// The place `reply_to` names, and the message it answers there.
fn place_in(reply_to: Option<&tl_enums::InputReplyTo>) -> (String, Option<i32>) {
    match reply_to {
        None => ("the chat".to_owned(), None),
        Some(tl_enums::InputReplyTo::Message(m)) => {
            let place = match (m.top_msg_id, &m.monoforum_peer_id) {
                (Some(top), None) => format!("topic {top}"),
                (None, Some(person)) => name_of(person),
                (None, None) => "the chat".to_owned(),
                both => format!("{both:?}"),
            };
            // A message of a topic that answers nothing names the topic's first message.
            let answers = (Some(m.reply_to_msg_id) != m.top_msg_id).then_some(m.reply_to_msg_id);
            (place, answers)
        }
        Some(tl_enums::InputReplyTo::MonoForum(m)) => (name_of(&m.monoforum_peer_id), None),
        Some(other) => (format!("{other:?}"), None),
    }
}

/// The last request that sent something.
fn got(rpc: &FakeRpcClient, kind: Kind) -> Option<Got> {
    let make = |peer: &_, reply: Option<&_>, at, silent, offer| {
        let (place, answers) = place_in(reply);
        Got {
            chat: name_of(peer),
            place,
            answers,
            at,
            silent,
            offer,
        }
    };
    match kind {
        Kind::Text => rpc
            .calls::<tl_fns::messages::SendMessage>()
            .last()
            .map(|r| {
                let offer = r.suggested_post.is_some();
                make(
                    &r.peer,
                    r.reply_to.as_ref(),
                    r.schedule_date,
                    r.silent,
                    offer,
                )
            }),
        Kind::Tracks => rpc
            .calls::<tl_fns::messages::SendMultiMedia>()
            .last()
            .map(|r| {
                make(
                    &r.peer,
                    r.reply_to.as_ref(),
                    r.schedule_date,
                    r.silent,
                    false,
                )
            }),
        Kind::Forward => rpc
            .calls::<tl_fns::messages::ForwardMessages>()
            .last()
            .map(|r| {
                let mut got = make(
                    &r.to_peer,
                    r.reply_to.as_ref(),
                    r.schedule_date,
                    r.silent,
                    false,
                );
                if let Some(top) = r.top_msg_id {
                    got.place = format!("topic {top}");
                }
                got
            }),
        Kind::Inline => rpc
            .calls::<tl_fns::messages::SendInlineBotResult>()
            .last()
            .map(|r| {
                make(
                    &r.peer,
                    r.reply_to.as_ref(),
                    r.schedule_date,
                    r.silent,
                    false,
                )
            }),
        _ => rpc.calls::<tl_fns::messages::SendMedia>().last().map(|r| {
            let offer = r.suggested_post.is_some();
            make(
                &r.peer,
                r.reply_to.as_ref(),
                r.schedule_date,
                r.silent,
                offer,
            )
        }),
    }
}

fn sticker_message() -> tl_enums::Message {
    let mut message = tl_message(12, tl_user_peer(PEER_ID), PEER_ID, "", None);
    if let tl_enums::Message::Message(m) = &mut message {
        m.media = Some(tl_enums::MessageMedia::Document(
            tl_types::MessageMediaDocument {
                nopremium: false,
                spoiler: false,
                video: false,
                round: false,
                voice: false,
                document: Some(tl_enums::Document::Document(tl_types::Document {
                    id: STICKER as i64,
                    access_hash: 5,
                    file_reference: vec![1],
                    date: 1_750_000_000,
                    mime_type: "image/webp".to_owned(),
                    size: 100,
                    thumbs: None,
                    video_thumbs: None,
                    dc_id: 2,
                    attributes: Vec::new(),
                })),
                alt_documents: None,
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
            },
        ));
    }
    message
}

fn send_kind(
    live: &mut LiveSession,
    kind: Kind,
    action: &tg_app_core::history::backend::SendAction,
) -> Result<(), String> {
    use tg_app_core::core_types::dto::todo::{CreateTodoListRequest, TodoItemInput};
    use tg_app_core::history::backend as model;
    use tg_app_core::history::file_sending::OutgoingContent;
    use tg_app_core::history::sections_model as sections;
    use tg_text::TextWithEntities;

    let media = |media| {
        action.fill(model::SendMessageExtended {
            media: Some(media),
            ..Default::default()
        })
    };
    let track = |document_id| tg_app_core::info::backend::SavedMusicTrack {
        document_id,
        access_hash: 1,
        file_reference: vec![1],
        title: "Song".to_owned(),
        performer: "Band".to_owned(),
        duration_secs: 60,
        size_bytes: 1_000,
        saved_on_profile: true,
    };
    let poll = sections::CreatePollRequest {
        question: "Tea or coffee?".to_owned(),
        options: vec!["Tea".to_owned(), "Coffee".to_owned()],
        is_anonymous: true,
        multiple_choice: false,
        is_quiz: false,
        correct_option: None,
        explanation: None,
        silent: false,
        schedule_date: None,
    };
    let to = action.peer_id();
    match kind {
        Kind::Text => live
            .send_message_extended(to, action.text_request("a text"))
            .map(drop),
        Kind::Voice => {
            let voice = model::VoiceAttachment {
                duration_secs: 2,
                waveform_5bit: vec![1, 2, 3],
                size_bytes: 4,
                is_unread: false,
                transcription: None,
            };
            let request = model::SendMessageExtended {
                voice_ogg: Some(b"OggS".to_vec()),
                ..media(model::HistoryMedia::Voice(voice))
            };
            live.send_message_extended(to, request).map(drop)
        }
        Kind::Round => {
            // Read in the background, so it stays as long as the test.
            thread_local! {
                static FOLDER: tempfile::TempDir = tempfile::tempdir().expect("a folder");
            }
            let path = FOLDER.with(|folder| folder.path().join("round.mp4"));
            std::fs::write(&path, b"a video").map_err(|e| e.to_string())?;
            let round = sections::RoundVideoAttachment {
                duration_secs: 2,
                diameter_px: 220,
                accent_rgb: ([0; 3], [0; 3]),
                is_unread: false,
            };
            let request = model::SendMessageExtended {
                round_video_path: path.to_str().map(str::to_owned),
                ..media(model::HistoryMedia::RoundVideo(round))
            };
            live.send_message_extended(to, request).map(drop)
        }
        Kind::File => {
            let file = model::DocumentAttachment {
                file_name: "plan.txt".to_owned(),
                size_bytes: 4,
                mime_type: "text/plain".to_owned(),
                thumb_rgb: None,
            };
            let request = model::SendMessageExtended {
                contents: vec![OutgoingContent {
                    path: "plan.txt".to_owned(),
                    bytes: b"plan".to_vec().into(),
                }],
                ..media(model::HistoryMedia::Document(file))
            };
            live.send_message_extended(to, request).map(drop)
        }
        Kind::Sticker => live
            .send_sticker_to(tg_chat::DocumentId(STICKER), action)
            .map(drop),
        Kind::Gif => live
            .send_gif_to(tg_chat::DocumentId(STICKER), "cat", action)
            .map(drop),
        Kind::Poll => live.send_poll_to(poll, None, action).map(drop),
        Kind::PollWithExtras => {
            let extras = Some(sections::PollMessageExtras::default());
            live.send_poll_to(poll, extras, action).map(drop)
        }
        Kind::Checklist => {
            let list = CreateTodoListRequest {
                title: TextWithEntities::simple("To do"),
                items: vec![TodoItemInput {
                    id: 1,
                    text: TextWithEntities::simple("One"),
                }],
                others_can_append: false,
                others_can_complete: false,
            };
            live.create_todo_list_to(list, action).map(drop)
        }
        Kind::Location => {
            let place = sections::LocationAttachment {
                lat: 1.0,
                lon: 2.0,
                venue_title: None,
                venue_address: None,
                live_period_secs: None,
            };
            live.send_message_extended(to, media(model::HistoryMedia::Location(place)))
                .map(drop)
        }
        Kind::Contact => {
            let contact = sections::ContactAttachment {
                user_id: None,
                first_name: "Mira".to_owned(),
                last_name: String::new(),
                phone_number: "+1".to_owned(),
            };
            live.send_message_extended(to, media(model::HistoryMedia::Contact(contact)))
                .map(drop)
        }
        Kind::Track => live.send_saved_music_to(&[track(1)], action).map(drop),
        Kind::Tracks => live
            .send_saved_music_to(&[track(1), track(2)], action)
            .map(drop),
        Kind::Forward => live
            .forward_messages_to(user(), &[MsgId(10)], Default::default(), action)
            .map(drop),
        Kind::Inline => {
            use tg_app_core::bots::backend::BotsBackend;
            let result = tg_bots::inline::InlineResult {
                query_id: 1,
                id: "r1".to_owned(),
                kind: tg_bots::inline::InlineResultKind::Article,
                title: "Result".to_owned(),
                description: String::new(),
                url: String::new(),
                content_url: String::new(),
                photo_id: None,
                document_id: None,
                dimensions: Default::default(),
                has_thumbnail: false,
                location: None,
                duration_secs: None,
                reply_markup: None,
            };
            live.send_inline_result_to(tg_bots::stand_in::UserId(PEER_ID as u64), &result, action)
        }
    }
}

/// A session that knows the comments, a sticker and nothing about the rest, and a server that only
/// takes files.
fn ready_to_send() -> (FakeRpcClient, LiveSession) {
    let (rpc, live) = live();
    let server = Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    page(&live, comments(), PageAt::Around(MsgId::SHOW_AT_END));
    into_session(&live, &sticker_message());
    rpc.set_handler(move |ctor, bytes| {
        if ctor == tl_fns::messages::SendInlineBotResult::CONSTRUCTOR_ID
            || ctor == tl_fns::messages::SendMultiMedia::CONSTRUCTOR_ID
        {
            let nothing = tl_types::Updates {
                updates: Vec::new(),
                users: Vec::new(),
                chats: Vec::new(),
                date: 1_795_340_011,
                seq: 0,
            };
            return Some(tl_enums::Updates::Updates(nothing).to_bytes());
        }
        if ctor == tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID {
            return Some(true.to_bytes());
        }
        if ctor == tl_fns::messages::UploadMedia::CONSTRUCTOR_ID {
            let tl_enums::Message::Message(m) = sticker_message() else {
                return None;
            };
            return m.media.map(|media| media.to_bytes());
        }
        server.answer(ctor, bytes)
    });
    (rpc, live)
}

#[test]
fn every_kind_of_message_reaches_the_place_it_was_sent_from() {
    use tg_app_core::history::backend::SendAction;
    let own = PeerId(DataPeerId::from_user(DataUserId(SELF_ID as u64)).0);
    let saved = SendPlace::thread(ThreadKey::SavedSublist {
        peer_id: own,
        sublist_peer_id: user(),
    });
    let later = |place: SendPlace| SendPlace {
        scheduled: true,
        ..place
    };
    let group_name = format!("channel {GROUP_ID}");
    let person = format!("user {PEER_ID}");
    let in_topic = format!("topic {TOP}");
    let places = [
        (topic(), group_name.as_str(), in_topic.as_str()),
        // The comments are in the discussion group, under the copy of the post.
        (comments(), &group_name, &in_topic),
        (direct(), &group_name, &person),
        (saved, "self", "the chat"),
        (SendPlace::chat(user()), &person, "the chat"),
        (later(SendPlace::chat(user())), &person, "the chat"),
        (later(topic()), &group_name, &in_topic),
    ];
    let (rpc, mut live) = ready_to_send();
    for (place, chat, thread) in places {
        for kind in KINDS {
            let before = got_count(&rpc, kind);
            let action = SendAction {
                reply_to: Some(MsgId(101)),
                silent: true,
                schedule_date: place.scheduled.then_some(1_995_400_000),
                ..SendAction::to(place)
            };
            send_kind(&mut live, kind, &action)
                .unwrap_or_else(|error| panic!("{kind:?} in {place:?}: {error}"));
            assert!(
                wait_until(|| got_count(&rpc, kind) > before),
                "{kind:?} in {place:?} never went out"
            );
            let expected = Got {
                chat: chat.to_owned(),
                place: thread.to_owned(),
                // A forward answers nothing.
                answers: (kind != Kind::Forward).then_some(101),
                at: action.schedule_date,
                silent: true,
                offer: false,
            };
            assert_eq!(got(&rpc, kind), Some(expected), "{kind:?} in {place:?}");
        }
    }
}

fn got_count(rpc: &FakeRpcClient, kind: Kind) -> usize {
    match kind {
        Kind::Text => rpc.calls::<tl_fns::messages::SendMessage>().len(),
        Kind::Tracks => rpc.calls::<tl_fns::messages::SendMultiMedia>().len(),
        Kind::Forward => rpc.calls::<tl_fns::messages::ForwardMessages>().len(),
        Kind::Inline => rpc.calls::<tl_fns::messages::SendInlineBotResult>().len(),
        _ => rpc.calls::<tl_fns::messages::SendMedia>().len(),
    }
}

#[test]
fn an_offer_goes_with_what_can_be_a_post_and_never_without_its_person() {
    use tg_app_core::core_types::dto::monoforum::{SuggestOptions, SuggestedPrice};
    use tg_app_core::history::backend::SendAction;
    let (rpc, mut live) = ready_to_send();
    let offer = SuggestOptions {
        price: Some(SuggestedPrice::stars(250)),
        schedule_date: None,
    };
    let action = SendAction {
        suggest: Some(offer),
        ..SendAction::to(direct())
    };
    for kind in [
        Kind::Text,
        Kind::Voice,
        Kind::File,
        Kind::Sticker,
        Kind::Gif,
        Kind::Poll,
    ] {
        let before = got_count(&rpc, kind);
        send_kind(&mut live, kind, &action).expect("sent");
        assert!(wait_until(|| got_count(&rpc, kind) > before), "{kind:?}");
        let got = got(&rpc, kind).expect("a request");
        assert!(got.offer, "{kind:?}");
        assert_eq!(got.place, format!("user {PEER_ID}"), "{kind:?}");
    }
    assert!(
        send_kind(&mut live, Kind::Tracks, &action).is_err(),
        "an album has no offer"
    );

    // Without a person the server would put the message into another list, and before the discussion
    // group of a post is known a comment would be a post of the channel.
    let unknown = PeerId(DataPeerId::from_channel(ChannelId(987_654)).0);
    let nobody = SendPlace::thread(ThreadKey::SavedSublist {
        peer_id: group(),
        sublist_peer_id: unknown,
    });
    let not_loaded = SendPlace::thread(ThreadKey::Replies {
        peer_id: channel(),
        root_msg_id: MsgId(77),
    });
    for place in [nobody, not_loaded] {
        for kind in KINDS {
            let before = got_count(&rpc, kind);
            assert!(
                send_kind(&mut live, kind, &SendAction::to(place)).is_err(),
                "{kind:?} in {place:?}"
            );
            assert_eq!(got_count(&rpc, kind), before, "{kind:?} in {place:?}");
        }
    }
}

#[test]
fn typing_is_told_where_it_happens() {
    use tg_app_core::history::backend::TypingAction;
    let (rpc, mut live) = ready_to_send();
    let told = || rpc.calls::<tl_fns::messages::SetTyping>();
    for (place, chat) in [(topic(), GROUP_ID), (comments(), GROUP_ID)] {
        let before = told().len();
        live.send_typing_in(place, TypingAction::Cancel);
        assert!(wait_until(|| told().len() > before), "{place:?}");
        let last = told().pop().expect("a request");
        assert_eq!(last.top_msg_id, Some(TOP), "{place:?}");
        assert_eq!(name_of(&last.peer), format!("channel {chat}"));
    }
}

#[test]
fn a_comment_begun_before_the_group_is_known_stays_and_is_no_draft_of_the_channel() {
    use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
    use tg_app_core::history::backend::TypingAction;
    let (rpc, mut live) = live();
    let server = Pages::serve(&rpc, vec![101, 102, 103], thread_message);
    let written = Some(RichThreadDraft {
        text: tg_text::TextWithEntities::simple("first thought"),
        ..RichThreadDraft::default()
    });
    live.save_place_draft(comments(), written.clone());
    live.send_typing_in(comments(), TypingAction::Typing);
    assert_eq!(live.load_place_draft(comments()), written);
    let drafts = || rpc.calls::<tl_fns::messages::SaveDraft>();
    assert!(
        !wait_until(|| !drafts().is_empty()),
        "the channel has no such draft"
    );
    assert!(rpc.calls::<tl_fns::messages::SetTyping>().is_empty());

    // The first page tells where the comments are.
    page(&live, comments(), PageAt::Around(MsgId::SHOW_AT_END));
    assert_eq!(live.load_place_draft(comments()), written, "still there");
    assert!(wait_until(|| !drafts().is_empty()), "now the server has it");
    let saved = drafts().pop().expect("a draft");
    assert_eq!(name_of(&saved.peer), format!("channel {GROUP_ID}"));
    assert_eq!(place_in(saved.reply_to.as_ref()).0, format!("topic {TOP}"));
    live.save_place_draft(comments(), None);
    assert_eq!(live.load_place_draft(comments()), None);
    drop(server);
}

#[test]
fn an_article_is_sent_as_who_was_chosen_for_the_chat() {
    let (rpc, mut live) = live();
    rpc.set_handler(|ctor, _| {
        (ctor == tl_fns::messages::SaveDefaultSendAs::CONSTRUCTOR_ID).then(|| true.to_bytes())
    });
    live.save_default_send_as(group(), channel())
        .expect("saved");
    let page = tg_iv::rich_page::RichPage::default();
    let input = tl_types::InputRichMessage {
        rtl: false,
        noautolink: false,
        blocks: Vec::new(),
        photos: None,
        documents: None,
        users: None,
    };
    let sent = live.send_rich_message(group(), input, page, None, false);
    sent.expect("sent");
    let sends = || rpc.calls::<tl_fns::messages::SendMessage>();
    assert!(wait_until(|| !sends().is_empty()));
    let as_whom = sends().pop().and_then(|r| r.send_as);
    let name = as_whom.as_ref().map(name_of);
    assert_eq!(name, Some(format!("channel {BROADCAST_ID}")));
}

/// Two topics with unread messages, the group in the main list and in a folder.
fn group_with_two_unread_topics(live: &LiveSession) {
    let mut other = half_read_topic();
    other.root_id = to_data_msg(MsgId(6));
    make_forum(live, vec![half_read_topic(), other]);
    live.write_session(|s| {
        let peer = DataPeerId(group().0);
        s.set_history_folder(peer, None);
        s.ensure_history(peer).unread_count = Some(0);
        s.set_filter(tg_data::ChatFilter {
            id: 2,
            flags: tg_data::ChatFilterFlags::GROUPS,
            ..tg_data::ChatFilter::default()
        });
        s.topics_counted(peer);
    });
}

fn unread_topics(live: &LiveSession) -> i32 {
    live.read_session(|s| {
        let badges = s.chat_list_badges_state(DataPeerId(group().0));
        badges.unread_counter
    })
}

fn topics_read(rpc: &FakeRpcClient) -> Vec<(i32, i32)> {
    let calls = rpc.calls::<tl_fns::messages::ReadDiscussion>();
    let mut read: Vec<_> = calls.iter().map(|r| (r.msg_id, r.read_max_id)).collect();
    read.sort_unstable();
    read
}

#[test]
fn marking_a_group_with_topics_as_read_reads_its_topics() {
    use tg_app_core::dialogs::backend::DialogsBackend;
    use tg_app_core::stand_in::types::FilterId;
    let ways: [fn(&mut LiveSession); 3] = [
        |live| live.mark_dialog_read(group()),
        |live| live.mark_folder_read(FilterId(2)),
        |live| live.mark_folder_read(FilterId::ALL),
    ];
    for way in ways {
        let (rpc, mut live) = live();
        rpc.set_handler(|_, _| Some(true.to_bytes()));
        group_with_two_unread_topics(&live);
        assert_eq!(unread_topics(&live), 2);
        way(&mut live);
        assert_eq!(unread_topics(&live), 0);
        assert!(wait_until(|| topics_read(&rpc) == [(TOP, 400), (6, 400)]));
    }
}

#[test]
fn mark_as_read_in_a_notification_reads_its_topic_only() {
    use tg_app_core::notifications::backend::NotifyBackend;
    let (rpc, mut live) = live();
    rpc.set_handler(|_, _| Some(true.to_bytes()));
    group_with_two_unread_topics(&live);
    NotifyBackend::mark_read(&mut live, 1, group(), MsgId(TOP), MsgId(400));
    assert_eq!(unread_topics(&live), 1);
    assert!(wait_until(|| topics_read(&rpc) == [(TOP, 400)]));
}

/// A topic follows its group until it has settings of its own; what it has goes out for the topic
/// alone and comes back when the server refuses.
#[test]
fn a_topic_is_muted_with_its_group_or_alone() {
    use tg_app_core::dialogs::backend::DialogsBackend;
    use tg_app_core::history::backend::HistoryBackend;
    let (rpc, mut live) = live();
    let is_change = |ctor| ctor == tl_fns::account::UpdateNotifySettings::CONSTRUCTOR_ID;
    rpc.set_handler(move |ctor, _| is_change(ctor).then(|| true.to_bytes()));
    group_with_two_unread_topics(&live);
    live.topics_from_session(group());
    let muted = |live: &LiveSession, id: i32| {
        let topics = live.known_topics(group());
        let topic = topics.iter().find(|t| t.root_id == MsgId(id));
        topic.expect("the topic").muted
    };
    let menu = |live: &LiveSession, id: i32| {
        HistoryBackend::topic_menu(live, group(), MsgId(id)).expect("the topic")
    };
    assert!(!muted(&live, TOP) && menu(&live, TOP).mute_until.is_none());

    live.mute_dialog_for(group(), i32::MAX).expect("mute");
    assert!(muted(&live, TOP) && muted(&live, 6));
    assert_eq!(menu(&live, TOP).mute_until, Some(i32::MAX));

    // One of them sounds in the muted group.
    live.mute_topic(group(), MsgId(TOP), 0).expect("unmute");
    assert!(!muted(&live, TOP) && muted(&live, 6));
    assert!(menu(&live, TOP).mute_until.is_none());
    let calls = || rpc.calls::<tl_fns::account::UpdateNotifySettings>();
    assert!(wait_until(|| calls().len() == 2));
    let tl_enums::InputNotifyPeer::InputNotifyForumTopic(topic) = &calls()[1].peer else {
        panic!("not about a topic: {:?}", calls()[1].peer);
    };
    assert_eq!(topic.top_msg_id, TOP);

    // The refusal comes when the state in between was looked at.
    let (refuse, looked_at) = std::sync::mpsc::channel::<()>();
    let looked_at = Mutex::new(looked_at);
    rpc.set_handler(move |ctor, _| {
        if is_change(ctor) {
            let _ = looked_at.lock().expect("one at a time").recv();
        }
        None
    });
    live.mute_topic(group(), MsgId(TOP), 3600).expect("mute");
    assert!(muted(&live, TOP));
    drop(refuse);
    assert!(wait_until(|| !muted(&live, TOP)), "refused: as before");
}

/// "Disable sound" and "Enable sound" in the menu of a topic.
#[test]
fn a_topic_loses_its_sound_alone_and_gets_its_tone_back() {
    use tg_app_core::history::backend::HistoryBackend;
    let (rpc, mut live) = live();
    let is_change = |ctor| ctor == tl_fns::account::UpdateNotifySettings::CONSTRUCTOR_ID;
    rpc.set_handler(move |ctor, _| is_change(ctor).then(|| true.to_bytes()));
    group_with_two_unread_topics(&live);
    let peer = DataPeerId(group().0);
    let tone = "ringtone:55".to_owned();
    live.write_session(|s| {
        s.set_topic_muted(peer, to_data_msg(MsgId(TOP)), Some(77), false);
        s.set_topic_sound(peer, to_data_msg(MsgId(TOP)), Some(tone.clone()));
    });
    let silent = |live: &LiveSession, id: i32| {
        let menu = HistoryBackend::topic_menu(live, group(), MsgId(id));
        menu.expect("the topic").silent
    };
    assert!(!silent(&live, TOP));
    live.set_topic_sound_enabled(group(), MsgId(TOP), false)
        .expect("off");
    assert!(silent(&live, TOP) && !silent(&live, 6), "only this one");
    let calls = || rpc.calls::<tl_fns::account::UpdateNotifySettings>();
    assert!(wait_until(|| calls().len() == 1));
    let sent = calls().remove(0);
    let tl_enums::InputNotifyPeer::InputNotifyForumTopic(topic) = &sent.peer else {
        panic!("not about a topic: {:?}", sent.peer);
    };
    assert_eq!(topic.top_msg_id, TOP);
    let tl_enums::InputPeerNotifySettings::InputPeerNotifySettings(settings) = &sent.settings;
    assert!(matches!(
        settings.sound,
        Some(tl_enums::NotificationSound::None)
    ));
    assert_eq!(settings.mute_until, Some(77), "the rest stays");

    live.set_topic_sound_enabled(group(), MsgId(TOP), true)
        .expect("on");
    assert!(!silent(&live, TOP));
    let now = live.read_session(|s| {
        let topic = s.forum_topic(peer, to_data_msg(MsgId(TOP)));
        topic.and_then(|t| t.notify.sound.clone())
    });
    assert_eq!(now, Some(tone));
}

/// `CalculateModerateOptions`, `ChannelData::canRestrictParticipant`.
#[test]
fn only_those_can_be_banned_whom_the_rights_reach() {
    let (_rpc, live) = live();
    group_with_two_unread_topics(&live);
    let of = |id: i64| PeerId(DataPeerId::from_user(DataUserId(id as u64)).0);
    let (owner, admin, member) = (of(901), of(902), of(903));
    let set = |rights, creator| {
        live.write_session(|s| {
            let peer = s.peer_mut(DataPeerId(group().0)).expect("the group");
            let tg_data::Peer::Channel(channel) = peer else {
                panic!("not a supergroup");
            };
            channel.flags.set(tg_data::ChannelFlags::CREATOR, creator);
            channel.admin_rights = rights;
            channel.discussion_link = Some(ChannelId(BROADCAST_ID as u64));
            let known = channel.mg_info.get_or_insert_default();
            known.creator = Some(DataUserId(901));
            known.admins.insert(DataUserId(902));
        });
    };
    let who = [group(), channel(), owner, admin, member];
    let can_ban = || who.map(|author| live.moderated_author(group(), author));
    let deletes = tg_data::ChatAdminRights::DELETE_MESSAGES;
    let nobody = None;
    set(deletes | tg_data::ChatAdminRights::BAN_USERS, false);
    let (yes, no) = (Some(true), Some(false));
    assert_eq!(can_ban(), [nobody, nobody, no, no, yes]);
    set(deletes, false);
    assert_eq!(can_ban(), [nobody, nobody, no, no, no], "only deletes");
    set(tg_data::ChatAdminRights::empty(), true);
    assert_eq!(can_ban(), [nobody, nobody, yes, yes, yes], "the owner");
}

/// The time limit is for each part the server deletes, not for all of them.
#[test]
#[ignore = "takes 12 seconds"]
fn a_long_topic_is_deleted_to_its_end() {
    let _background = crate::window_waits::as_background();
    let (rpc, mut live) = live();
    group_with_two_unread_topics(&live);
    let left = std::sync::atomic::AtomicI32::new(2);
    rpc.set_handler(move |ctor, _| {
        if ctor != tl_fns::messages::DeleteTopicHistory::CONSTRUCTOR_ID {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_secs(4));
        let offset = left.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        let part = tl_types::messages::AffectedHistory {
            pts: 1,
            pts_count: 0,
            offset: offset.max(0),
        };
        Some(tl_enums::messages::AffectedHistory::AffectedHistory(part).to_bytes())
    });
    live.delete_topic(group(), MsgId(TOP)).expect("deleted");
    let parts = rpc.calls::<tl_fns::messages::DeleteTopicHistory>();
    assert_eq!(parts.len(), 3);
    assert!(live.is_topic_deleted(group(), MsgId(TOP)));
}

#[test]
fn the_menu_of_a_topic_has_the_rights_of_the_person() {
    use tg_app_core::history::backend::HistoryBackend;
    let (_rpc, live) = live();
    group_with_two_unread_topics(&live);
    let menu = |id: i32| HistoryBackend::topic_menu(&live, group(), MsgId(id)).expect("known");
    let rights = |id: i32| {
        let menu = menu(id);
        [menu.can_edit, menu.can_close, menu.can_pin, menu.can_delete]
    };
    let role = |creator: bool| {
        live.write_session(|s| {
            let peer = s.peer_mut(DataPeerId(group().0)).expect("the group");
            let tg_data::Peer::Channel(channel) = peer else {
                panic!("not a supergroup");
            };
            channel.flags.set(tg_data::ChannelFlags::CREATOR, creator);
        });
    };
    role(false);
    assert_eq!(rights(TOP), [false; 4]);
    live.write_session(|s| {
        let forum = s.forum_mut(DataPeerId(group().0)).expect("topics");
        let topic = forum.topics.get_mut(&to_data_msg(MsgId(TOP)));
        topic.expect("the topic").my = true;
    });
    // One's own: it is not deleted before all of it is known to be one's own.
    assert_eq!(rights(TOP), [true, true, false, false]);
    role(true);
    assert_eq!(rights(TOP), [true; 4]);
    assert_eq!(rights(6), [true; 4]);
    assert_eq!(menu(TOP).pinned_limit, 5);
    let link = menu(TOP).link.expect("a link");
    assert!(link.ends_with(&format!("/{TOP}")), "{link}");
}
