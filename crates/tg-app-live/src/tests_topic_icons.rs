//! The picture of a topic, from the session to the window.

use std::sync::Arc;

use tg_app_core::stand_in::types::MsgId;
use tg_data::{ChannelFlags, ChannelId, MsgId as DataMsgId, PeerId as DataPeerId};

use super::tests_public_groups::{change_group, group, session};

#[test]
fn a_topic_without_an_icon_has_none() {
    let (_rpc, live) = session();
    change_group(&live, |g| g.flags |= ChannelFlags::FORUM);
    let peer = DataPeerId::from_channel(ChannelId(700));
    let icon = |id: Option<u64>| {
        let session = Arc::clone(live.runtime().session());
        let mut session = session.blocking_write();
        let topic = session.ensure_forum(peer).ensure_topic(DataMsgId(5));
        topic.icon_emoji_id = id.map(tg_data::DocumentId);
        drop(session);
        let topics = live.topics_from_session(group());
        let topic = topics.iter().find(|t| t.root_id == MsgId(5));
        topic.expect("the topic").custom_emoji.clone()
    };
    assert_eq!(icon(None), None);
    assert_eq!(icon(Some(0)), None, "the server may send a zero");
    assert_eq!(icon(Some(77)), Some("77".to_owned()));
}

#[test]
fn the_custom_emoji_of_a_topic_is_asked_for_once() {
    use tg_app_core::history::backend::HistoryBackend;
    use tg_tl::Identifiable;
    let (rpc, live) = session();
    change_group(&live, |g| g.flags |= ChannelFlags::FORUM);
    {
        let mut session = live.runtime().session().blocking_write();
        let peer = DataPeerId::from_channel(ChannelId(700));
        let topic = session.ensure_forum(peer).ensure_topic(DataMsgId(5));
        topic.icon_emoji_id = Some(tg_data::DocumentId(7_700_001));
    }
    let _ = live.topics_from_session(group());
    let id = tg_tl::functions::messages::GetCustomEmojiDocuments::CONSTRUCTOR_ID;
    let asked = || rpc.constructors().iter().filter(|&&c| c == id).count();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while asked() == 0 {
        assert!(std::time::Instant::now() < deadline, "never asked");
        assert_eq!(live.forum_topics(group()).len(), 1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let _ = live.forum_topics(group());
    assert_eq!(asked(), 1);
}
