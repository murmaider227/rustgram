//! Layer 234: forum topics come with `messages.peerDialogs`, `messages.dialogs` and differences
//! (`Data::ApplyResponseTopics`, tdesktop 7.4.6 `af34e533`).

use tg_api::convert::apply_tl_peer_dialogs;
use tg_data::{Channel, ChannelId, MsgId, PeerId, PeerUpdateFlags, Session, UserId};
use tg_tl::{enums as tl_enums, types as tl_types};

const NOW: i32 = 1_800_000_000;

fn channel_peer(id: i64) -> tl_enums::Peer {
    tl_enums::Peer::Channel(tl_types::PeerChannel { channel_id: id })
}

fn topic(channel_id: i64, id: i32, title: &str, unread_count: i32) -> tl_enums::ForumTopic {
    tl_enums::ForumTopic::ForumTopic(tl_types::ForumTopic {
        my: false,
        closed: false,
        pinned: false,
        short: false,
        hidden: false,
        title_missing: false,
        id,
        date: NOW - 100,
        peer: channel_peer(channel_id),
        title: title.to_owned(),
        icon_color: 0,
        icon_emoji_id: None,
        top_message: 50,
        read_inbox_max_id: 40,
        read_outbox_max_id: 40,
        unread_count,
        unread_mentions_count: 0,
        unread_reactions_count: 0,
        unread_poll_votes_count: 0,
        from_id: tl_enums::Peer::User(tl_types::PeerUser { user_id: 100 }),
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
        draft: None,
    })
}

fn peer_dialogs(topics: Option<Vec<tl_enums::ForumTopic>>) -> tl_types::messages::PeerDialogs {
    tl_types::messages::PeerDialogs {
        topics,
        dialogs: Vec::new(),
        messages: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        state: tl_enums::updates::State::State(tl_types::updates::State {
            pts: 1,
            qts: 0,
            date: NOW,
            seq: 1,
            unread_count: 0,
        }),
    }
}

fn session_with_channel(id: u64) -> Session {
    let mut session = Session::new(UserId(1));
    session.upsert_channel(Channel::new(ChannelId(id)), PeerUpdateFlags::empty());
    session
}

#[test]
fn topics_from_peer_dialogs_reach_their_forum() {
    let mut session = session_with_channel(30);
    let peer = PeerId::from_channel(ChannelId(30));
    let response = peer_dialogs(Some(vec![topic(30, 7, "Releases", 3)]));
    apply_tl_peer_dialogs(&mut session, &response, NOW);
    let applied = session.forum_topic(peer, MsgId(7)).expect("the topic");
    assert_eq!(applied.title, "Releases");
    assert_eq!(applied.top_message_id, Some(MsgId(50)));
}

#[test]
fn topics_of_an_unknown_forum_and_a_missing_list_change_nothing() {
    let mut session = session_with_channel(30);
    let response = peer_dialogs(Some(vec![topic(31, 7, "Elsewhere", 0)]));
    apply_tl_peer_dialogs(&mut session, &response, NOW);
    apply_tl_peer_dialogs(&mut session, &peer_dialogs(None), NOW);
    for id in [30, 31] {
        let peer = PeerId::from_channel(ChannelId(id));
        assert!(session.forum_topic(peer, MsgId(7)).is_none());
    }
}
