//! What a review of the lists that load in the background found.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tg_app_core::history::backend::{HistoryBackend, Layer233ExtrasBackend, Loadable};
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::MsgId;
use tg_data::{
    ChannelFlags, ChatBannedRights, FullMsgId, MsgId as DataMsgId, PeerId as DataPeerId,
};
use tg_tl::{
    Identifiable, Serializable, enums as tl_enums, functions as tl_fns, types as tl_types,
};

use super::tests_list_pages::{
    first_page, forum, message_of, say, shown_topics, tl_group, topics, wait,
};
use super::tests_public_groups::{change_group, group, session};
use super::tests_reply_targets::{
    FakeRpcClient, PEER_ID, Reply, SELF_ID, plain_messages, tl_message, tl_user, tl_user_peer,
    wait_until,
};
use crate::LiveSession;

const DATE: i32 = 1_790_000_000;

fn update(rpc: &FakeRpcClient, update: tl_enums::Update) {
    rpc.push_updates(tl_enums::Updates::Updates(tl_types::Updates {
        updates: vec![update],
        users: vec![tl_user(PEER_ID, "Peer Two")],
        chats: Vec::new(),
        date: DATE,
        seq: 0,
    }));
}

fn topic(live: &LiveSession, id: i32) -> tg_app_core::history::sections_model::ForumTopic {
    let topics = live.forum_topics(group());
    let topic = topics.into_iter().find(|t| t.root_id == MsgId(id));
    topic.expect("the topic")
}

/// The list of chats knows the last message of a chat. When the first page of the chat fails, it
/// must not stand for all of them: seen alone it would mark the chat as read.
#[test]
fn a_chat_whose_first_page_failed_does_not_show_its_last_message_as_all_there_is() {
    let (rpc, live) = session();
    {
        let mut session = live.runtime().session().blocking_write();
        let last = tl_message(500, tl_group(), PEER_ID, "the last one", None);
        tg_api::convert::apply_tl_message(&mut session, &last);
        let history = session.history_mut(DataPeerId(group().0));
        history.expect("the chat").unread_count = Some(100);
    }
    let fails = Arc::new(AtomicBool::new(true));
    let bad = Arc::clone(&fails);
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::messages::GetHistory::CONSTRUCTOR_ID).then(|| {
            if bad.load(Ordering::SeqCst) {
                return Vec::new();
            }
            let of = |id| tl_message(id, tl_group(), PEER_ID, "text", None);
            plain_messages((401..=500).rev().map(of).collect(), Vec::new())
        })
    });
    let page = || {
        let mut page = None;
        assert!(wait_until(|| {
            let read = live.try_load_slice_around(group(), MsgId::SHOW_AT_UNREAD, 40, 40);
            if let Loadable::Ready(ready) = read {
                page = Some(ready);
            }
            page.is_some()
        }));
        page.expect("a page")
    };
    let failed = page();
    assert!(
        failed.messages.is_empty(),
        "{} shown",
        failed.messages.len()
    );
    assert!(
        !failed.loaded_at_bottom,
        "nobody said that there is nothing"
    );
    fails.store(false, Ordering::SeqCst);
    assert!(wait_until(|| page().messages.len() > 10));
}

#[test]
fn a_new_message_counts_in_its_topic_and_moves_it_up() {
    let (rpc, live, _) = forum(topics(10));
    assert_eq!(first_page(&live)[0], 11);
    say(&rpc, message_of(20_000, DATE + 900, 4, "news"));
    assert!(wait_until(|| shown_topics(&live)[0] == 4));
    assert!(wait_until(|| topic(&live, 4).unread_count == 1));
    assert_eq!(topic(&live, 4).last_preview, "news");
    let mut mention = message_of(20_001, DATE + 901, 4, "you!");
    if let tl_enums::Message::Message(mention) = &mut mention {
        (mention.mentioned, mention.media_unread) = (true, true);
    }
    say(&rpc, mention);
    assert!(wait_until(|| topic(&live, 4).unread_count == 2));
    assert_eq!(topic(&live, 4).unread_mentions, 1);
}

#[test]
fn an_old_message_that_is_edited_is_not_the_last_one_of_its_topic() {
    let (rpc, live, _) = forum(topics(10));
    first_page(&live);
    let edit = |id, date, text: &str| {
        update(
            &rpc,
            tl_enums::Update::EditChannelMessage(tl_types::UpdateEditChannelMessage {
                message: message_of(id, date, 11, text),
                pts: 0,
                pts_count: 0,
            }),
        );
    };
    edit(9_000, DATE - 500, "old and edited");
    edit(10_011, DATE + 11, "last and edited");
    assert!(wait_until(
        || topic(&live, 11).last_preview == "last and edited"
    ));
    edit(9_000, DATE - 500, "old and edited again");
    say(&rpc, message_of(20_000, DATE + 900, 4, "news"));
    assert!(wait_until(|| shown_topics(&live)[0] == 4));
    assert_eq!(topic(&live, 11).last_preview, "last and edited");
    assert_eq!(topic(&live, 11).last_date_unix, DATE + 11);
}

/// The places and the session take the same update one after the other. What the session said
/// before it had the edit does not stay on screen.
#[test]
fn an_edit_stays_when_an_older_change_of_the_topic_is_told_late() {
    let (_, live, _) = forum(topics(10));
    first_page(&live);
    let edited = message_of(10_011, DATE + 11, 11, "edited");
    let update = tl_enums::Update::EditChannelMessage(tl_types::UpdateEditChannelMessage {
        message: edited.clone(),
        pts: 0,
        pts_count: 0,
    });
    let update = tl_enums::Updates::UpdateShort(tl_types::UpdateShort { update, date: DATE });
    crate::history_sections::apply_updates_for_live_session(&live, &update);
    assert_eq!(topic(&live, 11).last_preview, "edited");

    let session = live.runtime().session();
    let late =
        crate::history_sections::topic_changed(session, DataPeerId(group().0), DataMsgId(11));
    live.runtime().tokio_handle().block_on(late);
    assert_ne!(topic(&live, 11).last_preview, "edited", "the race");
    tg_api::convert::apply_tl_message(&mut session.blocking_write(), &edited);
    assert!(wait_until(|| topic(&live, 11).last_preview == "edited"));
}

#[test]
fn a_message_that_names_no_topic_counts_in_general() {
    let mut all = topics(5);
    all[0].id = 1;
    all[0].title = "General".to_owned();
    let (rpc, live, _) = forum(all);
    first_page(&live);
    say(
        &rpc,
        tl_message(20_000_000, tl_group(), PEER_ID, "hello all", None),
    );
    assert!(wait_until(|| topic(&live, 1).unread_count == 1));
    let read = live.read_session(|s| {
        let general = s.forum_topic(DataPeerId(group().0), DataMsgId(1));
        general.map(|t| t.last_known_server_msg_id)
    });
    assert_eq!(read, Some(DataMsgId(20_000_000)));
}

/// Ten of fifty messages were read on the phone: here nobody knows which.
#[test]
fn a_topic_read_in_part_elsewhere_keeps_the_rest_unread() {
    let mut all = topics(10);
    all[3].unread = 50;
    let (rpc, live, server) = forum(all);
    first_page(&live);
    let id = 5;
    assert_eq!(topic(&live, id).unread_count, 50);
    server.topics.lock().unwrap()[3].unread = 40;
    update(
        &rpc,
        tl_enums::Update::ReadChannelDiscussionInbox(tl_types::UpdateReadChannelDiscussionInbox {
            channel_id: 700,
            top_msg_id: id,
            read_max_id: 10_005 - 40,
            broadcast_id: None,
            broadcast_post: None,
        }),
    );
    let mut seen = Vec::new();
    assert!(
        wait_until(|| {
            seen.push(topic(&live, id).unread_count);
            seen.last() == Some(&40)
        }),
        "{seen:?}"
    );
    assert!(seen.iter().all(|&unread| unread >= 40), "{seen:?}");
}

#[test]
fn the_last_message_of_a_topic_that_is_deleted_gives_way_to_the_one_before() {
    let (rpc, live, server) = forum(topics(10));
    first_page(&live);
    server.topics.lock().unwrap()[9].top = 9_990;
    update(
        &rpc,
        tl_enums::Update::DeleteChannelMessages(tl_types::UpdateDeleteChannelMessages {
            channel_id: 700,
            messages: vec![10_011],
            pts: 0,
            pts_count: 0,
        }),
    );
    let by_id = tl_fns::messages::GetForumTopicsByID::CONSTRUCTOR_ID;
    assert!(wait_until(|| {
        let _ = shown_topics(&live);
        rpc.constructors().contains(&by_id)
    }));
    wait(&live);
    assert_eq!(
        rpc.constructors().iter().filter(|&&c| c == by_id).count(),
        1
    );
    assert_eq!(shown_topics(&live).len(), 10);
}

#[test]
fn an_icon_that_does_not_come_is_not_asked_for_in_every_frame() {
    let (rpc, live, _) = forum(topics(3));
    let icons = tl_fns::messages::GetCustomEmojiDocuments::CONSTRUCTOR_ID;
    rpc.set_handler(move |ctor, _| {
        (ctor == icons).then(|| Vec::<tl_enums::Document>::new().to_bytes())
    });
    {
        let mut session = live.runtime().session().blocking_write();
        let topic = session
            .ensure_forum(DataPeerId(group().0))
            .ensure_topic(DataMsgId(5));
        topic.icon_emoji_id = Some(tg_data::DocumentId(7_700_055));
    }
    let _ = live.topics_from_session(group());
    let asked = || rpc.constructors().iter().filter(|&&c| c == icons).count();
    let _ = live.forum_topics(group());
    assert!(wait_until(|| asked() == 1));
    for _ in 0..40 {
        let _ = live.forum_topics(group());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(asked(), 1);
}

/// The server sends messages of a group only to its members: whoever reads it from outside asks.
#[test]
fn a_group_read_from_outside_is_asked_for_its_news() {
    for outside in [true, false] {
        let (rpc, live) = session();
        change_group(&live, |g| g.flags.set(ChannelFlags::LEFT, outside));
        live.init_channel_pts(tg_data::ChannelId(700), 10)
            .expect("pts");
        let difference = tl_fns::updates::GetChannelDifference::CONSTRUCTOR_ID;
        let asked = || rpc.constructors().contains(&difference);
        live.set_history_open(group(), true);
        if outside {
            assert!(wait_until(asked), "nobody asks for new messages");
        } else {
            std::thread::sleep(Duration::from_millis(300));
            assert!(!asked(), "members are told");
        }
    }
}

#[test]
fn who_is_not_in_the_group_can_write_nothing_whatever_members_may_send() {
    let (_rpc, live) = session();
    let files = ChatBannedRights::FILES_SEND;
    change_group(&live, |g| {
        g.flags |= ChannelFlags::LEFT;
        g.default_restrictions = files;
    });
    let thread = ThreadKey::Topic {
        peer_id: group(),
        topic_root_id: MsgId(5),
    };
    let read_only = || live.file_send_rights(group(), Some(thread)).read_only;
    assert!(
        read_only(),
        "the button to join takes the place of the field"
    );
    change_group(&live, |g| g.flags.remove(ChannelFlags::LEFT));
    assert!(!read_only(), "a member writes text");
}

#[test]
fn direct_messages_read_on_another_device_lose_their_badge() {
    let (rpc, mut live) = session();
    let unread = Arc::new(AtomicBool::new(true));
    let left = Arc::clone(&unread);
    rpc.set_handler(move |ctor, _| {
        let known = ctor == tl_fns::messages::GetSavedDialogs::CONSTRUCTOR_ID
            || ctor == tl_fns::messages::GetSavedDialogsByID::CONSTRUCTOR_ID;
        known.then(|| {
            let left = left.load(Ordering::SeqCst);
            let mut last = tl_message(30, tl_group(), PEER_ID, "hello", None);
            if let tl_enums::Message::Message(last) = &mut last {
                last.saved_peer_id = Some(tl_user_peer(PEER_ID));
            }
            let dialog = tl_enums::SavedDialog::MonoForumDialog(tl_types::MonoForumDialog {
                unread_mark: false,
                nopaid_messages_exception: false,
                peer: tl_user_peer(PEER_ID),
                top_message: 30,
                read_inbox_max_id: if left { 27 } else { 30 },
                read_outbox_max_id: 0,
                unread_count: if left { 3 } else { 0 },
                unread_reactions_count: 0,
                draft: None,
            });
            tl_enums::messages::SavedDialogs::SavedDialogs(tl_types::messages::SavedDialogs {
                dialogs: vec![dialog],
                messages: vec![last],
                chats: Vec::new(),
                users: Vec::new(),
            })
            .to_bytes()
        })
    });
    let mut badge = || {
        live.monoforum_sublists(group())
            .first()
            .map(|p| p.unread_count)
    };
    assert!(wait_until(|| badge() == Some(3)));
    unread.store(false, Ordering::SeqCst);
    update(
        &rpc,
        tl_enums::Update::ReadMonoForumInbox(tl_types::UpdateReadMonoForumInbox {
            channel_id: 700,
            saved_peer_id: tl_user_peer(PEER_ID),
            read_max_id: 30,
        }),
    );
    assert!(wait_until(|| badge() == Some(0)));
}

fn pin_notice(id: i32, of: i32) -> tl_enums::Message {
    let with_reply = tl_message(
        id,
        tl_group(),
        PEER_ID,
        "",
        Some(Reply {
            to: of,
            ..Reply::default()
        }),
    );
    let tl_enums::Message::Message(with_reply) = with_reply else {
        unreachable!()
    };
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
        reply_to: with_reply.reply_to,
        date: DATE,
        action: tl_enums::MessageAction::PinMessage,
        reactions: None,
        ttl_period: None,
    })
}

/// A message far above was pinned: the text waits for it, and says so when it is gone.
#[test]
fn a_pinned_message_that_is_not_loaded_is_fetched_for_the_text() {
    use tg_app_core::dialogs::backend::DialogsBackend;
    for (of, expected) in [
        (50, "Peer Two pinned \"far above\""),
        (60, "Peer Two pinned a deleted message"),
    ] {
        let (rpc, live) = super::tests_reply_targets::build_live(
            DataPeerId(group().0),
            vec![pin_notice(1_000, of)],
        );
        rpc.set_handler(move |ctor, _| {
            (ctor == tl_fns::channels::GetMessages::CONSTRUCTOR_ID).then(|| {
                let found =
                    (of == 50).then(|| tl_message(50, tl_group(), SELF_ID, "far above", None));
                plain_messages(found.into_iter().collect(), Vec::new())
            })
        });
        // From the list of chats alone.
        let _ = live.dialog_slice(
            tg_app_core::dialogs::backend::DialogListQuery::Filter(
                tg_app_core::stand_in::types::FilterId::ALL,
            ),
            0,
            20,
        );
        let id = FullMsgId::new(DataPeerId(group().0), DataMsgId(1_000));
        let text = || {
            live.read_session(|s| {
                let message = s.message(id).expect("the notice");
                crate::preview_text::message_preview_text(s, message)
            })
        };
        let in_chat = || {
            let page = crate::window_waits::in_background(|| {
                live.load_slice_around(group(), MsgId::SHOW_AT_END, 20, 0)
            });
            let notice = page.messages.last().expect("the notice").clone();
            let service = notice.service.expect("a service message");
            service.display_text(&notice.sender_name)
        };
        let _ = in_chat();
        assert!(wait_until(|| text() == expected), "{}", text());
        assert_eq!(in_chat(), expected);
        let asked = rpc.calls::<tl_fns::channels::GetMessages>().len();
        assert_eq!(asked, 1, "once");
    }
}
