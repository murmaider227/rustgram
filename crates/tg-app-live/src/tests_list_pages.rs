//! Lists to their end: topics, chats in Saved Messages, direct messages of a channel and shared
//! media, against a server that cuts its pages by date and number as Telegram does.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tg_app_core::history::backend::{HistoryBackend, Layer233ExtrasBackend, ListState, ServerList};
use tg_app_core::info::backend::{InfoBackend, SharedMediaTab};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_data::{ChannelFlags, PeerId as DataPeerId, UserId};
use tg_tl::{
    Deserializable, Identifiable, Serializable, enums as tl_enums, functions as tl_fns,
    types as tl_types,
};

use super::tests_public_groups::{change_group, group, session};
use super::tests_reply_preview_wave4::tl_photo_media;
use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, Reply, SELF_ID, tl_message, tl_user, tl_user_peer, wait_until,
};
use crate::LiveSession;
use crate::list_loads::Wanted;
use crate::window_waits::while_drawing;

const DATE: i32 = 1_790_000_000;

#[derive(Debug, Clone)]
pub(super) struct Topic {
    pub(super) id: i32,
    pub(super) title: String,
    /// Its last message, and when it was written.
    pub(super) top: i32,
    pub(super) date: i32,
    pub(super) pinned: bool,
    pub(super) unread: i32,
}

pub(super) fn tl_group() -> tl_enums::Peer {
    tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: 700 })
}

/// Topic 2 is the oldest one and so on; every second has its last message.
pub(super) fn topics(count: i32) -> Vec<Topic> {
    let topic = |id| Topic {
        id,
        title: format!("Topic {id}"),
        top: 10_000 + id,
        date: DATE + id,
        pinned: false,
        unread: 0,
    };
    (2..2 + count).map(topic).collect()
}

pub(super) fn message_of(id: i32, date: i32, topic: i32, text: &str) -> tl_enums::Message {
    let reply = Reply {
        to: topic,
        ..Reply::default()
    };
    let mut message = tl_message(id, tl_group(), PEER_ID, text, Some(reply));
    if let tl_enums::Message::Message(message) = &mut message {
        message.date = date;
        if let Some(tl_enums::MessageReplyHeader::MessageReplyHeader(reply)) = &mut message.reply_to
        {
            reply.forum_topic = true;
        }
    }
    message
}

fn tl_topic(topic: &Topic) -> tl_enums::ForumTopic {
    tl_enums::ForumTopic::ForumTopic(tl_types::ForumTopic {
        my: false,
        closed: false,
        pinned: topic.pinned,
        short: false,
        hidden: false,
        title_missing: false,
        id: topic.id,
        date: DATE,
        peer: tl_group(),
        title: topic.title.clone(),
        icon_color: 0x6F_B9_F0,
        icon_emoji_id: None,
        top_message: topic.top,
        read_inbox_max_id: topic.top - topic.unread,
        read_outbox_max_id: 0,
        unread_count: topic.unread,
        unread_mentions_count: 0,
        unread_reactions_count: 0,
        unread_poll_votes_count: 0,
        draft: None,
        from_id: tl_user_peer(PEER_ID),
        notify_settings: tl_enums::PeerNotifySettings::PeerNotifySettings(
            tl_types::PeerNotifySettings {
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
            },
        ),
    })
}

fn topics_answer(page: &[Topic], count: usize) -> Vec<u8> {
    let text = |t: &Topic| message_of(t.top, t.date, t.id, &format!("last of {}", t.id));
    tl_enums::messages::ForumTopics::ForumTopics(tl_types::messages::ForumTopics {
        order_by_create_date: false,
        count: count as i32,
        topics: page.iter().map(tl_topic).collect(),
        messages: page.iter().map(text).collect(),
        chats: Vec::new(),
        users: Vec::new(),
        pts: 0,
        top_icons: None,
    })
    .to_bytes()
}

/// The topics the server has, and whether it is out of order.
#[derive(Clone)]
pub(super) struct Server {
    pub(super) topics: Arc<Mutex<Vec<Topic>>>,
    pub(super) broken: Arc<AtomicBool>,
}

impl Server {
    pub(super) fn answer(&self, ctor: u32, bytes: &[u8]) -> Option<Vec<u8>> {
        if self.broken.load(Ordering::SeqCst) {
            return Some(Vec::new());
        }
        let mut all = self.topics.lock().unwrap().clone();
        all.sort_by_key(|t| std::cmp::Reverse((t.pinned, t.date, t.top)));
        if ctor == tl_fns::messages::GetForumTopicsByID::CONSTRUCTOR_ID {
            let ask = tl_fns::messages::GetForumTopicsByID::from_bytes(bytes).unwrap();
            all.retain(|t| ask.topics.contains(&t.id));
            return Some(topics_answer(&all, all.len()));
        }
        if ctor != tl_fns::messages::GetForumTopics::CONSTRUCTOR_ID {
            return None;
        }
        let ask = tl_fns::messages::GetForumTopics::from_bytes(bytes).unwrap();
        if let Some(query) = &ask.q {
            all.retain(|t| t.title.contains(query.as_str()));
        }
        let count = all.len();
        if ask.offset_topic != 0 {
            all.retain(|t| !t.pinned && (t.date, t.top) < (ask.offset_date, ask.offset_id));
        }
        all.truncate(ask.limit as usize);
        Some(topics_answer(&all, count))
    }
}

pub(super) fn forum(topics: Vec<Topic>) -> (FakeRpcClient, LiveSession, Server) {
    let (rpc, live) = session();
    change_group(&live, |g| g.flags |= ChannelFlags::FORUM);
    let server = Server {
        topics: Arc::new(Mutex::new(topics)),
        broken: Arc::default(),
    };
    let answers = server.clone();
    rpc.set_handler(move |ctor, bytes| answers.answer(ctor, bytes));
    (rpc, live, server)
}

const TOPICS: fn() -> ServerList = || ServerList::Topics(group());

pub(super) fn shown_topics(live: &LiveSession) -> Vec<i32> {
    let topics = while_drawing(|| live.forum_topics(group()));
    topics.iter().map(|t| t.root_id.0).collect()
}

pub(super) fn wait(live: &LiveSession) {
    assert!(live.wait_for_lists(Duration::from_secs(10)));
}

pub(super) fn first_page(live: &LiveSession) -> Vec<i32> {
    let _ = shown_topics(live);
    wait(live);
    shown_topics(live)
}

/// Scrolls down until there is nothing more.
fn to_the_end(live: &LiveSession, list: ServerList) {
    let mut pages = 0;
    while live.list_total(list).is_some() {
        while_drawing(|| live.load_more_of_list(list));
        wait(live);
        pages += 1;
        assert!(pages < 20, "no end");
    }
}

pub(super) fn say(rpc: &FakeRpcClient, message: tl_enums::Message) {
    rpc.push_updates(tl_enums::Updates::Updates(tl_types::Updates {
        updates: vec![tl_enums::Update::NewChannelMessage(
            tl_types::UpdateNewChannelMessage {
                message,
                pts: 0,
                pts_count: 0,
            },
        )],
        users: vec![tl_user(PEER_ID, "Peer Two")],
        chats: Vec::new(),
        date: DATE,
        seq: 0,
    }));
}

#[test]
fn topics_are_loaded_to_their_end_and_no_page_twice() {
    let mut all = topics(1_100);
    all[0].pinned = true;
    all[1].pinned = true;
    let (rpc, live, _) = forum(all);
    let first = first_page(&live);
    assert_eq!(first.len(), 20);
    assert_eq!(
        first[..3],
        [3, 2, 1_101],
        "the pinned ones, then the newest"
    );
    assert_eq!(live.list_total(TOPICS()), Some(1_100));
    for _ in 0..3 {
        while_drawing(|| live.load_more_of_list(TOPICS()));
    }
    assert_eq!(live.list_state(TOPICS()), ListState::Loading);
    to_the_end(&live, TOPICS());

    let shown = shown_topics(&live);
    let expected: Vec<i32> = [3, 2].into_iter().chain((4..=1_101).rev()).collect();
    assert_eq!(shown, expected);
    assert_eq!(live.list_total(TOPICS()), None);
    let asked = rpc.calls::<tl_fns::messages::GetForumTopics>();
    let mut offsets: Vec<i32> = asked.iter().map(|a| a.offset_topic).collect();
    let limits: Vec<i32> = asked.iter().map(|a| a.limit).collect();
    assert_eq!(limits[..3], [20, 500, 500]);
    let before = offsets.len();
    offsets.sort_unstable();
    offsets.dedup();
    assert_eq!(offsets.len(), before, "a page was asked for twice");
    while_drawing(|| live.load_more_of_list(TOPICS()));
    wait(&live);
    let after = rpc.calls::<tl_fns::messages::GetForumTopics>().len();
    assert_eq!(after, before, "nothing is left to ask for");
}

/// A group muted for an hour: the hour is over, or the phone lets it sound again.
#[test]
fn topics_sound_again_with_their_group() {
    let (_rpc, live, _) = forum(topics(3));
    first_page(&live);
    let peer = crate::convert::to_data_peer(group());
    let muted = || {
        let topics = live.forum_topics(group());
        topics.iter().filter(|topic| topic.muted).count()
    };
    let (all, own) = (
        live.forum_topics(group()),
        live.forum_topics(group())[0].root_id,
    );
    assert_eq!((all.len(), muted()), (3, 0));
    let own = crate::convert::to_data_msg(own);
    live.write_session(|s| s.set_topic_muted(peer, own, Some(0), false));
    live.write_session(|s| s.set_history_muted(peer, true));
    assert!(wait_until(|| muted() == 2), "one is set to sound");
    live.write_session(|s| s.set_history_muted(peer, false));
    assert!(wait_until(|| muted() == 0));
}

#[test]
fn a_page_of_topics_that_fails_is_asked_for_again() {
    let (rpc, live, server) = forum(topics(60));
    first_page(&live);
    server.broken.store(true, Ordering::SeqCst);
    while_drawing(|| live.load_more_of_list(TOPICS()));
    wait(&live);
    assert_eq!(live.list_state(TOPICS()), ListState::Failed);
    assert_eq!(shown_topics(&live).len(), 20, "what is here stays");
    assert_eq!(live.list_total(TOPICS()), Some(60));
    let asked = || rpc.calls::<tl_fns::messages::GetForumTopics>().len();
    let before = asked();
    while_drawing(|| live.load_more_of_list(TOPICS()));
    wait(&live);
    assert_eq!(asked(), before, "not at once");
    server.broken.store(false, Ordering::SeqCst);
    live.list_loads.retry_now(TOPICS());
    to_the_end(&live, TOPICS());
    assert_eq!(shown_topics(&live).len(), 60);
}

/// A topic of a later page gets a message: it goes to the top on the server, so no later page has
/// it any more.
#[test]
fn a_topic_that_moves_up_before_its_page_came_is_not_lost() {
    let (rpc, live, server) = forum(topics(60));
    first_page(&live);
    {
        let mut topics = server.topics.lock().unwrap();
        let old = topics.iter_mut().find(|t| t.id == 5).unwrap();
        (old.top, old.date, old.unread) = (20_000, DATE + 900, 3);
    }
    say(&rpc, message_of(20_000, DATE + 900, 5, "back again"));
    assert!(wait_until(|| first_page(&live)[0] == 5));
    let shown = live.forum_topics(group());
    assert_eq!(
        (shown[0].title.as_str(), shown[0].unread_count),
        ("Topic 5", 3)
    );
    to_the_end(&live, TOPICS());
    let mut all = shown_topics(&live);
    assert_eq!(all[0], 5);
    all.sort_unstable();
    assert_eq!(all, (2..62).collect::<Vec<_>>());
}

#[test]
fn a_topic_created_between_two_pages_stays_and_is_counted() {
    let (rpc, live, _) = forum(topics(60));
    first_page(&live);
    say(&rpc, created(20_000, "Fresh"));
    assert!(wait_until(|| shown_topics(&live)[0] == 20_000));
    assert_eq!(live.list_total(TOPICS()), Some(61));
    let general = |live: &LiveSession| {
        let topics = live.forum_topics(group());
        topics.iter().any(|t| t.root_id == MsgId(1))
    };
    assert!(!general(&live), "the notice belongs to its own topic");
    to_the_end(&live, TOPICS());
    let shown = live.forum_topics(group());
    assert_eq!(shown[0].title, "Fresh");
    assert_eq!(shown.len(), 61);
}

pub(super) fn created(id: i32, title: &str) -> tl_enums::Message {
    tl_enums::Message::Service(tl_types::MessageService {
        out: false,
        mentioned: false,
        media_unread: false,
        reactions_are_possible: false,
        silent: false,
        post: false,
        legacy: false,
        id,
        from_id: Some(tl_user_peer(PEER_ID)),
        peer_id: tl_group(),
        saved_peer_id: None,
        reply_to: None,
        date: DATE + 900,
        action: tl_enums::MessageAction::TopicCreate(tl_types::MessageActionTopicCreate {
            title_missing: false,
            title: title.to_owned(),
            icon_color: 0x6F_B9_F0,
            icon_emoji_id: None,
        }),
        reactions: None,
        ttl_period: None,
    })
}

#[test]
fn the_search_finds_topics_whose_page_is_not_here() {
    let (rpc, live, _) = forum(topics(300));
    first_page(&live);
    let search = |query: &str, more| {
        while_drawing(|| live.search_topics(group(), query, more));
        wait(&live);
        while_drawing(|| live.search_topics(group(), query, false))
    };
    let found = search("Topic 17", false);
    let ids: Vec<i32> = found.ids.iter().map(|id| id.0).collect();
    assert_eq!(ids, [179, 178, 177, 176, 175, 174, 173, 172, 171, 170, 17]);
    assert_eq!(found.state, ListState::Ready);
    let shown = shown_topics(&live);
    assert!(ids.iter().all(|id| shown.contains(id)));

    let first = search("Topic 1", false);
    assert_eq!(first.ids.len(), 50, "a page of the search");
    let all = search("Topic 1", true);
    assert_eq!(all.ids.len(), 100);
    search("Topic 1", true);
    search("Topic 1", true);
    assert_eq!(search("Topic 1", true).ids.len(), 110);
    let asked = || rpc.calls::<tl_fns::messages::GetForumTopics>().len();
    let before = asked();
    search("Topic 1", true);
    assert_eq!(asked(), before, "it is known where the search ends");
    // Nothing of it moved the pages of the whole list.
    to_the_end(&live, TOPICS());
    assert_eq!(shown_topics(&live).len(), 300);
    let _ = search("Topic 2", false);
    assert!(
        rpc.calls::<tl_fns::messages::GetForumTopics>()
            .iter()
            .all(|a| { a.q.as_deref() != Some("Topic 2") }),
        "all topics are here"
    );
}

/// `updatePinnedForumTopics` with a topic that is not here, or without the order.
#[test]
fn pins_of_topics_that_are_not_here_load_the_list_again() {
    // The order of the update is the one of the server's list, whichever of them comes first.
    for order in [Some(vec![61, 5]), None] {
        let (rpc, live, server) = forum(topics(60));
        first_page(&live);
        for topic in server.topics.lock().unwrap().iter_mut() {
            topic.pinned = topic.id == 5 || topic.id == 61;
        }
        rpc.push_updates(tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
            update: tl_enums::Update::PinnedForumTopics(tl_types::UpdatePinnedForumTopics {
                peer: tl_group(),
                order,
            }),
            date: DATE,
        }));
        assert!(wait_until(|| first_page(&live)[..2] == [61, 5]));
        assert_eq!(live.list_state(TOPICS()), ListState::Ready);
        to_the_end(&live, TOPICS());
        assert_eq!(shown_topics(&live).len(), 60);
    }
}

/// A page that was asked for before the topics are loaded again is older than the reload: it is not
/// taken (`Forum::reloadTopics` cancels the running request).
#[test]
fn a_page_from_before_the_topics_are_loaded_again_is_not_taken() {
    let (rpc, live, server) = forum(topics(60));
    let asked = Arc::new(AtomicUsize::new(0));
    let open = Arc::new([AtomicBool::new(false), AtomicBool::new(false)]);
    let (answers, asks, gates) = (server.clone(), Arc::clone(&asked), Arc::clone(&open));
    rpc.set_handler(move |ctor, bytes| {
        let answer = answers.answer(ctor, bytes);
        if ctor == tl_fns::messages::GetForumTopics::CONSTRUCTOR_ID
            && let Some(gate) = gates.get(asks.fetch_add(1, Ordering::SeqCst))
        {
            assert!(wait_until(|| gate.load(Ordering::SeqCst)));
        }
        answer
    });
    let known = || {
        let session = live.runtime().session().blocking_read();
        let forum = session.forum(DataPeerId(group().0));
        forum.map_or((0, 0), |f| (f.next_page().0, f.topics.len()))
    };

    let _ = shown_topics(&live);
    assert!(wait_until(|| asked.load(Ordering::SeqCst) == 1));
    for topic in server.topics.lock().unwrap().iter_mut() {
        topic.pinned = topic.id == 5 || topic.id == 61;
    }
    rpc.push_updates(tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
        update: tl_enums::Update::PinnedForumTopics(tl_types::UpdatePinnedForumTopics {
            peer: tl_group(),
            order: None,
        }),
        date: DATE,
    }));
    assert!(wait_until(|| known().0 == 1), "loaded again");
    assert!(wait_until(|| asked.load(Ordering::SeqCst) == 2));
    // The old answer comes first.
    open[0].store(true, Ordering::SeqCst);
    assert!(wait_until(|| known().1 > 0));
    open[1].store(true, Ordering::SeqCst);
    assert!(wait_until(|| first_page(&live)[..2] == [61, 5]));
}

fn own() -> PeerId {
    PeerId(DataPeerId::from_user(UserId(SELF_ID as u64)).0)
}

fn person(id: i32) -> tl_enums::Peer {
    tl_user_peer(i64::from(id) + 5_000)
}

/// Chats in Saved Messages (`channel: None`) or people who wrote to a channel, by number; the
/// higher the newer.
pub(super) fn dialogs_answer(ids: &[i32], total: usize, channel: bool) -> Vec<u8> {
    let chat = if channel {
        tl_group()
    } else {
        tl_user_peer(SELF_ID)
    };
    let message = |id: &i32| {
        let mut message = tl_message(*id, chat.clone(), PEER_ID, &format!("note {id}"), None);
        if let tl_enums::Message::Message(message) = &mut message {
            message.date = DATE + *id;
            message.saved_peer_id = Some(person(*id % 1_000));
        }
        message
    };
    let dialog = |id: &i32| {
        let peer = person(*id % 1_000);
        if channel {
            tl_enums::SavedDialog::MonoForumDialog(tl_types::MonoForumDialog {
                unread_mark: false,
                nopaid_messages_exception: false,
                peer,
                top_message: *id,
                read_inbox_max_id: 0,
                read_outbox_max_id: 0,
                unread_count: 1,
                unread_reactions_count: 0,
                draft: None,
            })
        } else {
            tl_enums::SavedDialog::SavedDialog(tl_types::SavedDialog {
                pinned: false,
                peer,
                top_message: *id,
            })
        }
    };
    let (dialogs, messages): (Vec<_>, Vec<_>) =
        ids.iter().map(|id| (dialog(id), message(id))).unzip();
    let users: Vec<_> = ids
        .iter()
        .map(|id| {
            tl_user(
                i64::from(*id % 1_000) + 5_000,
                &format!("Person {}", id % 1_000),
            )
        })
        .collect();
    if ids.len() == total {
        let all = tl_types::messages::SavedDialogs {
            dialogs,
            messages,
            chats: Vec::new(),
            users,
        };
        tl_enums::messages::SavedDialogs::SavedDialogs(all).to_bytes()
    } else {
        let slice = tl_types::messages::SavedDialogsSlice {
            count: total as i32,
            dialogs,
            messages,
            chats: Vec::new(),
            users,
        };
        tl_enums::messages::SavedDialogs::Slice(slice).to_bytes()
    }
}

fn saved_server(rpc: &FakeRpcClient, count: i32, channel: bool) -> Arc<AtomicBool> {
    let broken = Arc::new(AtomicBool::new(false));
    let bad = Arc::clone(&broken);
    rpc.set_handler(move |ctor, bytes| {
        if ctor == tl_fns::messages::GetPinnedSavedDialogs::CONSTRUCTOR_ID {
            return Some(dialogs_answer(&[], 0, channel));
        }
        if ctor == tl_fns::messages::GetSavedDialogsByID::CONSTRUCTOR_ID {
            return Some(dialogs_answer(&[2_003], 1, channel));
        }
        if ctor != tl_fns::messages::GetSavedDialogs::CONSTRUCTOR_ID {
            return None;
        }
        if bad.load(Ordering::SeqCst) {
            return Some(Vec::new());
        }
        let ask = tl_fns::messages::GetSavedDialogs::from_bytes(bytes).unwrap();
        let below = if ask.offset_id == 0 {
            i32::MAX
        } else {
            ask.offset_id
        };
        let all = (1..=count).rev().filter(|id| *id < below);
        let page: Vec<i32> = all.take(ask.limit as usize).collect();
        Some(dialogs_answer(&page, count as usize, channel))
    });
    broken
}

/// The list takes a new message before the rest of the session does: the person who comes with it is
/// known by name all the same.
#[test]
fn a_saved_chat_that_is_new_here_has_its_name_at_once() {
    let (rpc, live) = session();
    let _ = saved_server(&rpc, 250, false);
    live.saved_sublists(own());
    wait(&live);
    let mut news = tl_message(2_003, tl_user_peer(SELF_ID), SELF_ID, "kept", None);
    if let tl_enums::Message::Message(news) = &mut news {
        (news.date, news.saved_peer_id) = (DATE + 2_003, Some(person(3)));
    }
    let update = tl_enums::Updates::Updates(tl_types::Updates {
        updates: vec![tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
            message: news,
            pts: 0,
            pts_count: 0,
        })],
        users: vec![tl_user(5_003, "Person 3")],
        chats: Vec::new(),
        date: DATE,
        seq: 0,
    });
    crate::history_sections::apply_updates_for_live_session(&live, &update);
    assert_eq!(live.saved_sublists(own())[0].title, "Person 3");
}

#[test]
fn saved_chats_are_loaded_to_their_end() {
    let (rpc, live) = session();
    let broken = saved_server(&rpc, 250, false);
    let list = ServerList::SavedChats(own());
    let shown = || while_drawing(|| live.saved_sublists(own()));
    shown();
    wait(&live);
    assert_eq!(shown().len(), 20);
    assert_eq!(live.list_total(list), Some(250));
    broken.store(true, Ordering::SeqCst);
    while_drawing(|| live.load_more_of_list(list));
    wait(&live);
    assert_eq!(live.list_state(list), ListState::Failed);
    assert_eq!(shown().len(), 20);
    broken.store(false, Ordering::SeqCst);
    live.list_loads.retry_now(list);

    // A chat whose page is not here gets a message: it is the first one from now on.
    let mut news = tl_message(2_003, tl_user_peer(SELF_ID), SELF_ID, "kept", None);
    if let tl_enums::Message::Message(news) = &mut news {
        (news.date, news.saved_peer_id) = (DATE + 2_003, Some(person(3)));
    }
    rpc.push_updates(tl_enums::Updates::Updates(tl_types::Updates {
        updates: vec![tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
            message: news,
            pts: 0,
            pts_count: 0,
        })],
        users: vec![tl_user(5_003, "Person 3")],
        chats: Vec::new(),
        date: DATE,
        seq: 0,
    }));
    assert!(wait_until(|| shown()[0].title == "Person 3"));
    assert_eq!(shown()[0].last_preview, "kept");
    to_the_end(&live, list);
    let all = shown();
    assert_eq!((all.len(), all[0].title.as_str()), (250, "Person 3"));
    let newest_first = all
        .windows(2)
        .all(|w| w[0].last_date_unix >= w[1].last_date_unix);
    assert!(newest_first);
    assert!(
        all.iter().all(|chat| chat.message_count == 0),
        "nobody counted them"
    );
    let asked = rpc.calls::<tl_fns::messages::GetSavedDialogs>();
    let offsets: Vec<i32> = asked.iter().map(|a| a.offset_id).collect();
    // The last page is empty: only then it is known that there are no more. The start may be
    // asked for again when the update of the new message comes late.
    assert!(offsets.starts_with(&[0, 231]), "{offsets:?}");
    assert!(offsets.ends_with(&[231, 131, 31, 1]), "{offsets:?}");
}

#[test]
fn direct_messages_of_a_channel_are_loaded_to_their_end_and_follow() {
    let (rpc, mut live) = session();
    saved_server(&rpc, 250, true);
    let list = ServerList::DirectMessages(group());
    let shown = |live: &mut LiveSession| while_drawing(|| live.monoforum_sublists(group()));
    shown(&mut live);
    wait(&live);
    assert_eq!(shown(&mut live).len(), 100);
    assert_eq!(live.list_total(list), Some(250));
    to_the_end(&live, list);
    let all = shown(&mut live);
    assert_eq!(all.len(), 250);
    assert_eq!(
        (all[0].title.as_str(), all[249].title.as_str()),
        ("Person 250", "Person 1")
    );

    let mut news = tl_message(2_003, tl_group(), PEER_ID, "hello", None);
    if let tl_enums::Message::Message(news) = &mut news {
        news.saved_peer_id = Some(person(3));
    }
    say(&rpc, news);
    assert!(
        wait_until(|| shown(&mut live)[0].title == "Person 3"),
        "who wrote last is first"
    );
    assert_eq!(shown(&mut live).len(), 250);
}

const PHOTOS: SharedMediaTab = SharedMediaTab::PhotosVideos;

fn photo(id: i32) -> tl_enums::Message {
    let mut message = tl_message(id, tl_user_peer(PEER_ID), PEER_ID, "", None);
    if let tl_enums::Message::Message(message) = &mut message {
        message.media = Some(tl_photo_media(i64::from(id) + 90_000));
    }
    message
}

#[test]
fn shared_media_is_loaded_to_its_end() {
    let (rpc, live) = session();
    let broken = Arc::new(AtomicBool::new(false));
    let bad = Arc::clone(&broken);
    // The first answer waits until the test has seen that the list loads.
    let held = Arc::new(AtomicBool::new(true));
    let waits = Arc::clone(&held);
    rpc.set_handler(move |ctor, bytes| {
        if ctor != tl_fns::messages::Search::CONSTRUCTOR_ID {
            return None;
        }
        while waits.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        if bad.load(Ordering::SeqCst) {
            return Some(Vec::new());
        }
        let ask = tl_fns::messages::Search::from_bytes(bytes).unwrap();
        let below = if ask.offset_id == 0 {
            i32::MAX
        } else {
            ask.offset_id
        };
        let all = (101..=350).rev().filter(|id| *id < below);
        // The server may send less than it was asked for.
        let page = all.take(ask.limit.min(90) as usize).map(photo).collect();
        let slice = tl_types::messages::MessagesSlice {
            inexact: false,
            count: 250,
            next_rate: None,
            offset_id_offset: None,
            search_flood: None,
            messages: page,
            topics: Vec::new(),
            chats: Vec::new(),
            users: Vec::new(),
        };
        Some(tl_enums::messages::Messages::Slice(slice).to_bytes())
    });
    let peer = PeerId(DataPeerId::from_user(UserId(PEER_ID as u64)).0);
    let shown = || -> Vec<i32> {
        let items = while_drawing(|| live.shared_media(peer, PHOTOS, ""));
        items.iter().map(|item| item.id()).collect()
    };
    let state = || live.shared_media_state(peer, PHOTOS, "");
    let more = || while_drawing(|| live.load_more_shared_media(peer, PHOTOS, ""));
    assert!(shown().is_empty());
    assert_eq!(
        (state().complete, state().next),
        (false, ListState::Loading)
    );
    held.store(false, Ordering::SeqCst);
    wait(&live);
    assert_eq!(shown(), (261..=350).rev().collect::<Vec<_>>());
    assert_eq!((state().complete, state().next), (false, ListState::Ready));

    // A photo that comes in between is the first one, and one that is deleted goes.
    let runtime = Arc::clone(live.runtime());
    let update = |update| {
        rpc.push_updates(tl_enums::Updates::UpdateShort(tl_types::UpdateShort {
            update,
            date: DATE,
        }));
    };
    let _ = &runtime;
    update(tl_enums::Update::NewMessage(tl_types::UpdateNewMessage {
        message: photo(400),
        pts: 0,
        pts_count: 0,
    }));
    assert!(wait_until(|| shown().first() == Some(&400)));
    // The chat itself was scrolled up to an old photo: here its page is not there yet.
    {
        let mut session = live.runtime().session().blocking_write();
        tg_api::convert::apply_tl_message(&mut session, &photo(120));
        tg_api::convert::apply_tl_message(&mut session, &photo(401));
    }
    assert!(wait_until(|| shown().first() == Some(&401)));
    assert_eq!(shown().last(), Some(&261), "no gap");

    broken.store(true, Ordering::SeqCst);
    more();
    wait(&live);
    assert_eq!(state().next, ListState::Failed);
    assert_eq!(shown().len(), 92, "what is here stays");
    broken.store(false, Ordering::SeqCst);
    live.list_loads
        .retry_now(Wanted::Media(peer, PHOTOS, String::new()));
    let mut pages = 0;
    while !state().complete {
        more();
        more();
        wait(&live);
        pages += 1;
        assert!(pages < 10, "no end");
    }
    let expected: Vec<i32> = [401, 400].into_iter().chain((101..=350).rev()).collect();
    assert_eq!(shown(), expected);
    let asked = || rpc.calls::<tl_fns::messages::Search>().len();
    let before = asked();
    more();
    wait(&live);
    assert_eq!(asked(), before, "nothing is left to ask for");
}
