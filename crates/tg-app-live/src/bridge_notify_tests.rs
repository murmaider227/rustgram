//! Live bug (alpha.2): right after login a desktop notification popped up for every message
//! loaded with the chat list. Only live, still-unread incoming messages may notify
//! (`History::newItemAdded` -> `HistoryItem::showNotification`, `history/history.cpp:1688-1699`,
//! `history/history_item.cpp:4641-4671,4900-4908`).

use super::*;
use tg_data::TextWithEntities;
use tg_data::UserId;

const SELF_UID: u64 = 7_001;
const PEER_UID: u64 = 7_002;

fn peer() -> DataPeerId {
    DataPeerId::from_user(UserId(PEER_UID))
}

fn incoming(id: i64) -> tg_data::Message {
    tg_data::Message::new_text(
        peer(),
        DataMsgId(id),
        Some(peer()),
        1_760_000_000,
        TextWithEntities::plain("hello".to_owned()),
    )
}

fn notifications(state: &LiveBridgeState) -> Vec<MsgId> {
    state
        .drain_notify_events()
        .into_iter()
        .filter_map(|ev| match ev {
            IncomingNotifyEvent::Notification(n) => Some(n.msg_id),
            _ => None,
        })
        .collect()
}

/// Inserts `msg` (as history or as a live update) and replays the broadcast change events
/// through the bridge.
async fn insert_and_bridge(
    session: &Arc<RwLock<Session>>,
    state: &LiveBridgeState,
    msg: tg_data::Message,
    live: bool,
) {
    let events = {
        let mut s = session.write().await;
        let mut rx = s.subscribe();
        if live {
            s.insert_new_unread_message(msg);
        } else {
            s.insert_message(msg);
        }
        let mut out = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            out.push(ev);
        }
        out
    };
    for ev in events {
        handle_change_event(session, state, 1, ev).await;
    }
}

fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("tokio runtime")
        .block_on(fut)
}

#[test]
fn history_and_dialog_messages_never_notify() {
    block_on(history_and_dialog_messages_never_notify_body());
}

async fn history_and_dialog_messages_never_notify_body() {
    let session = Arc::new(RwLock::new(Session::new(UserId(SELF_UID))));
    let state = LiveBridgeState::new();
    for id in 1..=5 {
        insert_and_bridge(&session, &state, incoming(id), false).await;
    }
    assert!(
        notifications(&state).is_empty(),
        "messages loaded with the chat list or a history slice must not notify"
    );
}

#[test]
fn live_unread_message_notifies_but_read_or_outgoing_do_not() {
    block_on(live_unread_message_notifies_body());
}

async fn live_unread_message_notifies_body() {
    let session = Arc::new(RwLock::new(Session::new(UserId(SELF_UID))));
    let state = LiveBridgeState::new();
    insert_and_bridge(&session, &state, incoming(10), false).await;
    {
        let mut s = session.write().await;
        if let Some(h) = s.history_mut(peer()) {
            h.inbox_read(DataMsgId(20), Some(0));
        }
    }
    // Already read on the server (id <= read inbox watermark).
    insert_and_bridge(&session, &state, incoming(15), true).await;
    // Outgoing.
    let mut out = incoming(21);
    out.flags.insert(tg_data::MessageFlags::OUTGOING);
    insert_and_bridge(&session, &state, out, true).await;
    assert!(
        notifications(&state).is_empty(),
        "read or outgoing: no notification"
    );

    insert_and_bridge(&session, &state, incoming(22), true).await;
    assert_eq!(notifications(&state), vec![MsgId(22)]);
}

/// "Remind me" and a scheduled message, when the server sends them.
#[test]
fn a_reminder_and_a_scheduled_message_notify_when_they_go_out() {
    let own = DataPeerId::from_user(UserId(SELF_UID));
    for chat in [own, peer()] {
        block_on(async {
            let session = Arc::new(RwLock::new(Session::new(UserId(SELF_UID))));
            let state = LiveBridgeState::new();
            session.write().await.ensure_history(chat).unread_count = Some(0);
            let message = |id, flags| {
                let mut message = incoming(id);
                message.peer_id = chat;
                message.from_id = Some(own);
                message.flags |= flags | tg_data::MessageFlags::OUTGOING;
                message
            };
            let plain = message(30, tg_data::MessageFlags::empty());
            insert_and_bridge(&session, &state, plain, true).await;
            assert!(notifications(&state).is_empty(), "typed just now");
            let due = message(31, tg_data::MessageFlags::IS_OR_WAS_SCHEDULED);
            insert_and_bridge(&session, &state, due, true).await;
            let told = state.drain_notify_events();
            let shown = told.iter().find_map(|event| match event {
                IncomingNotifyEvent::Notification(shown) => Some(shown),
                _ => None,
            });
            let shown = shown.expect("a notification");
            assert!(shown.is_from_scheduled && shown.outgoing);
            assert_eq!(shown.is_self_chat, chat == own);
            // It is unread, until somebody looks.
            let mut session = session.write().await;
            let unread = |s: &Session| s.history(chat).expect("history").unread_count;
            assert_eq!(unread(&session), Some(1));
            session.mark_inbox_read(chat, DataMsgId(31), None);
            assert_eq!(unread(&session), Some(0));
        });
    }
}

fn group() -> DataPeerId {
    DataPeerId::from_channel(tg_data::ChannelId(500))
}

/// Does `act` to a session with a group with topics and returns what the bridge tells the
/// notification system.
fn told(act: impl FnOnce(&mut Session)) -> Vec<IncomingNotifyEvent> {
    block_on(async {
        let session = Arc::new(RwLock::new(Session::new(UserId(SELF_UID))));
        let state = LiveBridgeState::new();
        let events = {
            let mut s = session.write().await;
            let mut channel = tg_data::Channel::new(tg_data::ChannelId(500));
            channel.flags |= tg_data::ChannelFlags::MEGAGROUP | tg_data::ChannelFlags::FORUM;
            s.upsert_channel(channel, PeerUpdateFlags::NAME);
            s.ensure_history(group());
            let topic = s.ensure_forum(group()).ensure_topic(DataMsgId(7));
            topic.unread_count = Some(2);
            topic.last_known_server_msg_id = DataMsgId(60);
            let mut rx = s.subscribe();
            act(&mut s);
            std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>()
        };
        for event in events {
            handle_change_event(&session, &state, 1, event).await;
        }
        state.drain_notify_events()
    })
}

#[test]
fn a_topic_read_or_deleted_elsewhere_is_told() {
    let till = |read_till_id| IncomingNotifyEvent::TopicRead {
        session_id: 1,
        peer_id: from_data_peer(group()),
        topic_root_id: MsgId(7),
        read_till_id,
    };
    let read = told(|s| {
        s.mark_topic_inbox_read(group(), DataMsgId(7), DataMsgId(60), None);
    });
    assert!(read.contains(&till(MsgId(60))), "{read:?}");
    let deleted = told(|s| {
        s.delete_forum_topic(group(), DataMsgId(7), false);
    });
    assert!(deleted.contains(&till(MsgId::SHOW_AT_END)), "{deleted:?}");
}

#[test]
fn a_group_one_is_taken_out_of_is_told() {
    let events = told(|s| {
        let mut channel = s.channel(tg_data::ChannelId(500)).expect("group").clone();
        channel.flags |= tg_data::ChannelFlags::LEFT;
        s.upsert_channel(channel, PeerUpdateFlags::CHANNEL_AM_IN);
    });
    let gone = IncomingNotifyEvent::HistoryRead {
        session_id: 1,
        peer_id: from_data_peer(group()),
        read_till_id: MsgId::SHOW_AT_END,
    };
    assert_eq!(events, [gone]);
}

#[test]
fn a_change_of_a_new_message_is_told_and_of_an_old_one_not() {
    let now = crate::convert::now_unix_i32();
    for (date, count) in [(now, 1), (now - 4_000, 0)] {
        let events = told(|s| {
            let mut msg = incoming(10);
            msg.date = date;
            s.insert_message(msg.clone());
            msg.content = tg_data::Message::new_text(
                peer(),
                msg.id,
                None,
                date,
                TextWithEntities::plain("changed".to_owned()),
            )
            .content;
            s.edit_message(msg);
        });
        let changed = events.iter().filter(|event| {
            matches!(event, IncomingNotifyEvent::MessageEdited(now) if now.text == "changed")
        });
        assert_eq!(changed.count(), count);
    }
}

/// Who wrote to a channel of this account: the thread of the notification, its title, and what is
/// told when it was read elsewhere. Who only reads the channel has one chat with it.
#[test]
fn a_direct_message_to_an_own_channel_names_its_person() {
    let direct = DataPeerId::from_channel(tg_data::ChannelId(702));
    let told = |runs_it: bool| {
        block_on(async {
            let session = Arc::new(RwLock::new(Session::new(UserId(SELF_UID))));
            let state = LiveBridgeState::new();
            {
                let mut s = session.write().await;
                let mut channel = tg_data::Channel::new(tg_data::ChannelId(701));
                channel.flags |= tg_data::ChannelFlags::BROADCAST;
                channel.flags.set(tg_data::ChannelFlags::CREATOR, runs_it);
                channel.monoforum_link = Some(tg_data::ChannelId(702));
                s.upsert_channel(channel, PeerUpdateFlags::NAME);
                let mut messages = tg_data::Channel::new(tg_data::ChannelId(702));
                messages.flags =
                    tg_data::ChannelFlags::MEGAGROUP | tg_data::ChannelFlags::MONOFORUM;
                messages.monoforum_link = Some(tg_data::ChannelId(701));
                s.upsert_channel(messages, PeerUpdateFlags::NAME);
                let mut anna = tg_data::User::new(UserId(PEER_UID), false);
                anna.first_name = "Anna".to_owned();
                s.upsert_user(anna, PeerUpdateFlags::NAME);
            }
            let mut message = incoming(10);
            message.peer_id = direct;
            message.saved_peer_id = Some(peer());
            insert_and_bridge(&session, &state, message, true).await;
            let mut events = {
                let mut s = session.write().await;
                let mut rx = s.subscribe();
                s.read_direct_messages(tg_data::ChannelId(702), peer(), DataMsgId(10), Some(0));
                std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>()
            };
            for event in events.drain(..) {
                handle_change_event(&session, &state, 1, event).await;
            }
            state.drain_notify_events()
        })
    };
    let person = |events: &[IncomingNotifyEvent]| {
        events.iter().find_map(|event| match event {
            IncomingNotifyEvent::Notification(n) => {
                Some((n.monoforum_peer_id, n.topic_title.clone()))
            }
            _ => None,
        })
    };
    let anna = from_data_peer(peer());
    let events = told(true);
    let title = person(&events).expect("told").1.expect("a title");
    assert_eq!(person(&events).expect("told").0, anna);
    assert!(!title.is_empty());
    let read = IncomingNotifyEvent::DirectRead {
        session_id: 1,
        peer_id: from_data_peer(direct),
        person: anna,
        read_till_id: MsgId(10),
    };
    assert!(events.contains(&read), "{events:?}");
    assert_eq!(
        person(&told(false)),
        Some((tg_app_core::stand_in::types::PeerId::ZERO, None))
    );
}
