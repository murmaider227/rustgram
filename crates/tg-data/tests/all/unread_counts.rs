//! A chat's unread count follows tdesktop (TGB-3160): only a message added as new
//! (`NewMessageType::Unread`) raises it, and a read lowers it as soon as the messages read
//! since the old read mark are loaded (`History::countStillUnreadLocal`).

use tg_data::*;

const PEER: u64 = 300;

fn peer() -> PeerId {
    PeerId::from_user(UserId(PEER))
}

fn incoming(id: i64) -> Message {
    Message::new_text(
        peer(),
        MsgId(id),
        Some(peer()),
        1_700_000_000 + id as i32,
        TextWithEntities::plain(format!("message {id}")),
    )
}

fn outgoing(id: i64) -> Message {
    let mut m = Message::new_text(
        peer(),
        MsgId(id),
        Some(PeerId::from_user(UserId(1))),
        1_700_000_000 + id as i32,
        TextWithEntities::plain(format!("message {id}")),
    );
    m.flags.insert(MessageFlags::OUTGOING);
    m
}

/// A chat in the main list, read up to 999, with `unread` unread messages per the server.
fn session_with_unread(unread: i32) -> Session {
    let mut session = Session::new(UserId(1));
    let mut user = User::new(UserId(PEER), false);
    user.first_name = "Peer".to_owned();
    session.upsert_user(user, PeerUpdateFlags::NAME);
    let history = session.ensure_history(peer());
    history.in_chat_list = true;
    history.folder = Some(None);
    history.inbox_read_before = Some(MsgId(1000));
    history.unread_count = Some(unread);
    session.sync_dialog_lists(peer());
    session
}

fn unread(session: &Session) -> Option<i32> {
    session.history(peer()).and_then(|h| h.unread_count)
}

#[test]
fn a_message_stored_with_a_dialogs_page_keeps_the_server_count() {
    // The dialog says 91 unread; its top message (and the startup catch-up's messages) are
    // stored like history and are already part of that count.
    let mut session = session_with_unread(91);
    session.insert_message(incoming(1091));
    session.insert_message(incoming(1092));
    assert_eq!(unread(&session), Some(91));
}

#[test]
fn a_catch_up_update_adds_like_history_and_keeps_the_count() {
    let mut session = session_with_unread(91);
    session.apply_sent_or_new_message_typed(incoming(1091), false);
    assert_eq!(unread(&session), Some(91));
}

#[test]
fn a_live_new_message_still_raises_the_count() {
    let mut session = session_with_unread(91);
    session.insert_new_unread_message(incoming(1091));
    session.apply_sent_or_new_message_typed(incoming(1092), true);
    // Our own message and a message below the read mark do not count.
    session.insert_new_unread_message(outgoing(1093));
    session.insert_new_unread_message(incoming(900));
    assert_eq!(unread(&session), Some(93));
    // The same message again is not new.
    session.insert_new_unread_message(incoming(1091));
    assert_eq!(unread(&session), Some(93));
}

/// The chat opened at its first unread message: 990..=1039 is loaded, the bottom is not.
fn session_opened_at_first_unread() -> Session {
    let mut session = session_with_unread(91);
    let page: Vec<Message> = (990..1040)
        .map(|id| {
            if id % 5 == 0 {
                outgoing(id)
            } else {
                incoming(id)
            }
        })
        .collect();
    session.add_history_slice(
        peer(),
        page,
        MsgRange::new(MsgId(990), MsgId(1039)),
        Some(400),
    );
    session
}

#[test]
fn reading_loaded_unread_messages_lowers_the_count() {
    let mut session = session_opened_at_first_unread();
    // 1000..=1019 is read: 20 messages, 4 of them ours (1000, 1005, 1010, 1015).
    session.mark_inbox_read(peer(), MsgId(1019), None);
    assert_eq!(unread(&session), Some(91 - 16));
    assert!(session.take_dialog_entry_requests().is_empty());
    // Reading on from there subtracts only what was read since.
    session.mark_inbox_read(peer(), MsgId(1029), None);
    assert_eq!(unread(&session), Some(91 - 16 - 8));
}

#[test]
fn the_local_read_applies_when_it_can_count() {
    let mut session = session_opened_at_first_unread();
    assert!(session.read_inbox_till_local(peer(), MsgId(1019)));
    assert_eq!(unread(&session), Some(75));
    assert_eq!(
        session.history(peer()).map(History::inbox_read_till_id),
        Some(MsgId(1019))
    );
}

#[test]
fn the_local_read_waits_for_the_server_when_it_cannot_count() {
    let mut session = session_opened_at_first_unread();
    // 1039 is loaded, 1060 is past the loaded page: nothing can be counted.
    assert!(!session.read_inbox_till_local(peer(), MsgId(1060)));
    assert_eq!(unread(&session), Some(91));
    assert_eq!(
        session.history(peer()).map(History::inbox_read_till_id),
        Some(MsgId(999))
    );
    assert!(session.take_dialog_entry_requests().is_empty());
}

#[test]
fn a_read_that_cannot_be_counted_requests_the_dialog_entry() {
    let mut session = session_opened_at_first_unread();
    // The server confirmed a read past the loaded page (or another client read the chat).
    session.mark_inbox_read(peer(), MsgId(1060), None);
    assert_eq!(session.take_dialog_entry_requests(), vec![peer()]);
    // A stale read asks for nothing.
    session.mark_inbox_read(peer(), MsgId(1010), None);
    assert!(session.take_dialog_entry_requests().is_empty());
    // A read with the server's count needs no request either.
    session.mark_inbox_read(peer(), MsgId(1070), Some(12));
    assert_eq!(unread(&session), Some(12));
    assert!(session.take_dialog_entry_requests().is_empty());
}

#[test]
fn counting_with_the_bottom_loaded_still_counts_what_is_left() {
    let mut session = session_with_unread(91);
    let bottom: Vec<Message> = (1000..1010).map(incoming).collect();
    session.add_history_slice(
        peer(),
        bottom,
        MsgRange::new(MsgId(1000), SERVER_MAX_MSG_ID),
        Some(10),
    );
    // The server count (91) is wrong for this tiny chat, but the loaded messages from the
    // old read mark show 4 of them were read: tdesktop subtracts them first.
    session.mark_inbox_read(peer(), MsgId(1003), None);
    assert_eq!(unread(&session), Some(87));
}

#[test]
fn a_deletion_the_server_refused_leaves_the_chat_as_it_was() {
    let mut session = session_with_unread(2);
    for id in [998, 999] {
        session.insert_message(outgoing(id));
    }
    for id in [1001, 1002] {
        session.insert_message(incoming(id));
    }
    let state = |s: &Session| {
        let history = s.history(peer()).expect("chat");
        let loaded: Vec<bool> = [998, 999, 1001, 1002]
            .into_iter()
            .map(|id| s.message(FullMsgId::new(peer(), MsgId(id))).is_some())
            .collect();
        (
            loaded,
            history.top_message_id,
            history.chat_list_time_id,
            history.unread_count,
            history.loaded_ranges.clone(),
        )
    };
    let before = state(&session);
    let ids = [MsgId(999), MsgId(1002)];
    let deleted: Vec<Message> = ids
        .iter()
        .filter_map(|&id| session.message(FullMsgId::new(peer(), id)).cloned())
        .collect();
    assert_eq!(session.delete_messages(peer(), &ids), 2);
    assert_eq!(unread(&session), Some(1));
    session.restore_messages(deleted.clone());
    assert_eq!(state(&session), before);
    // Loaded from the server again meanwhile: nothing is counted twice.
    session.restore_messages(deleted);
    assert_eq!(state(&session), before);
}

/// `History::shouldBeInChatList`: a basic group that became a supergroup leaves the chat list for
/// good, also when the server sends its last service message after the supergroup.
#[test]
fn a_migrated_group_is_not_shown_twice() {
    let old = PeerId::from_chat(ChatId(800));
    let new = PeerId::from_channel(ChannelId(900));
    let message = |id: i64, peer: PeerId| {
        let mut message = incoming(id);
        message.peer_id = peer;
        message
    };
    let mut session = Session::new(UserId(1));
    session.upsert_chat(Chat::new(ChatId(800)), PeerUpdateFlags::NAME);
    session.set_history_folder(old, None);
    session.apply_sent_or_new_message(message(1, old));
    assert!(
        session
            .main_list()
            .indexed()
            .contains(DialogKey::History(old))
    );

    let mut supergroup = Channel::new(ChannelId(900));
    supergroup.set_flags(ChannelFlags::MEGAGROUP);
    session.upsert_channel(supergroup, PeerUpdateFlags::NAME);
    session.apply_migration(ChatId(800), ChannelId(900));
    session.apply_sent_or_new_message(message(2, old));
    session.set_history_folder(new, None);
    session.apply_sent_or_new_message(message(3, new));

    assert!(
        session
            .main_list()
            .indexed()
            .contains(DialogKey::History(new))
    );
    assert!(
        !session
            .main_list()
            .indexed()
            .contains(DialogKey::History(old))
    );
}

const GROUP: ChannelId = ChannelId(500);

fn group() -> PeerId {
    PeerId::from_channel(GROUP)
}

/// A group with topics in the main list whose own messages say `own` unread.
fn session_with_topics(own: i32, unread_in_topics: &[i32]) -> Session {
    let mut session = Session::new(UserId(1));
    let mut channel = Channel::new(GROUP);
    channel.flags |= ChannelFlags::MEGAGROUP | ChannelFlags::FORUM;
    session.upsert_channel(channel, PeerUpdateFlags::NAME);
    let history = session.ensure_history(group());
    history.in_chat_list = true;
    history.folder = Some(None);
    history.unread_count = Some(own);
    session.sync_dialog_lists(group());
    for (i, &unread) in unread_in_topics.iter().enumerate() {
        let id = MsgId(1 + i as i64);
        session.ensure_forum(group()).ensure_topic(id).unread_count = Some(unread);
    }
    session.topics_counted(group());
    session
}

#[test]
fn a_group_with_topics_counts_unread_topics_and_not_messages() {
    let mut session = session_with_topics(1000, &[40, 0, 2]);
    let badges = session.chat_list_badges_state(group());
    assert_eq!((badges.unread_counter, badges.unread_muted), (2, false));
    // For folders and the tray it is one chat with the messages of its topics.
    let all = session.main_list().unread_state();
    assert_eq!((all.chats, all.messages, all.chats_muted), (1, 42, 0));

    // Reading a topic takes it away, reading the last one the chat too.
    session.mark_topic_inbox_read(group(), MsgId(1), MsgId(90), Some(0));
    assert_eq!(session.chat_list_badges_state(group()).unread_counter, 1);
    assert_eq!(session.main_list().unread_state().messages, 2);
    session.mark_topic_inbox_read(group(), MsgId(3), MsgId(90), Some(0));
    assert!(!session.chat_list_badges_state(group()).unread);
    assert_eq!(session.main_list().unread_state().chats, 0);
}

#[test]
fn muted_topics_count_only_when_there_is_no_other() {
    let mut session = session_with_topics(0, &[5, 7]);
    let muted = PeerNotifySettings {
        mute_until: Some(i32::MAX),
        ..PeerNotifySettings::default()
    };
    let mute = |session: &mut Session, id: i64| {
        let topic = session.ensure_forum(group()).ensure_topic(MsgId(id));
        topic.notify = muted.clone();
        topic.muted = true;
        session.topics_counted(group());
    };
    mute(&mut session, 1);
    let badges = session.chat_list_badges_state(group());
    assert_eq!((badges.unread_counter, badges.unread_muted), (1, false));
    let all = session.main_list().unread_state();
    assert_eq!((all.chats, all.chats_muted), (1, 0));
    assert_eq!((all.messages, all.messages_muted), (12, 5));

    mute(&mut session, 2);
    let badges = session.chat_list_badges_state(group());
    assert_eq!((badges.unread_counter, badges.unread_muted), (2, true));
    let all = session.main_list().unread_state();
    assert_eq!((all.chats, all.chats_muted), (1, 1));
}

#[test]
fn topics_are_muted_with_their_group_unless_they_have_settings_of_their_own() {
    let mut session = session_with_topics(0, &[5, 7]);
    let topic = session.ensure_forum(group()).ensure_topic(MsgId(2));
    topic.notify.mute_until = Some(0);
    session.set_history_muted(group(), true);
    let all = session.main_list().unread_state();
    assert_eq!((all.messages, all.messages_muted), (12, 5));
    assert_eq!(all.chats_muted, 0);
}

/// Somebody deleted a topic: all that comes are its deleted messages, the first of them, too.
#[test]
fn a_topic_whose_first_message_is_deleted_is_asked_for() {
    let mut session = session_with_topics(0, &[1, 2]);
    let _ = session.take_topic_requests(9);
    session.delete_messages(group(), &[MsgId(1), MsgId(50)]);
    assert!(!session.has_topic_requests(), "no topic begins with these");
    session.delete_messages(group(), &[MsgId(2), MsgId(50)]);
    assert_eq!(session.take_topic_requests(9), vec![group()]);
    let asked = session.ensure_forum(group()).take_stale_batch();
    assert_eq!(asked, vec![MsgId(2)]);
}

#[test]
fn a_folder_without_read_chats_follows_the_topics() {
    let mut session = session_with_topics(9, &[0]);
    session.set_filter(ChatFilter {
        id: 2,
        flags: ChatFilterFlags::GROUPS | ChatFilterFlags::NO_READ,
        ..ChatFilter::default()
    });
    assert_eq!(session.filter_dialogs(2).map(<[DialogKey]>::len), Some(0));
    session
        .ensure_forum(group())
        .ensure_topic(MsgId(1))
        .unread_count = Some(3);
    session.topics_counted(group());
    assert_eq!(session.filter_dialogs(2).map(<[DialogKey]>::len), Some(1));
}

#[test]
fn a_group_in_the_list_asks_once_for_its_first_topics() {
    let mut session = session_with_topics(0, &[]);
    assert_eq!(session.take_topic_requests(9), vec![group()]);
    session.sync_dialog_lists(group());
    assert!(!session.has_topic_requests());
    // A topic that is not here is asked for by its number.
    session.request_topic(group(), MsgId(77));
    assert_eq!(session.take_topic_requests(9), vec![group()]);
    assert_eq!(
        session.ensure_forum(group()).take_stale_batch(),
        vec![MsgId(77)]
    );
}

#[test]
fn a_message_in_a_chat_without_a_known_count_asks_the_server() {
    let mut session = session_with_unread(0);
    session.ensure_history(peer()).unread_count = None;
    session.insert_new_unread_message(incoming(1091));
    assert_eq!(unread(&session), None);
    assert_eq!(session.take_dialog_entry_requests(), vec![peer()]);
}

#[test]
fn a_reaction_to_a_message_that_is_not_here_asks_the_server() {
    let mut session = session_with_unread(0);
    let id = FullMsgId::new(peer(), MsgId(5));
    session.update_message_reactions(id, MessageReactionsSummary::default());
    assert!(session.take_dialog_entry_requests().is_empty());
    session.ensure_history(peer()).unread_reactions_count = 1;
    session.update_message_reactions(id, MessageReactionsSummary::default());
    assert_eq!(session.take_dialog_entry_requests(), vec![peer()]);
}

#[test]
fn a_reaction_in_a_topic_is_shown_on_the_row_of_its_group() {
    let mut session = session_with_topics(0, &[0]);
    let mut own = Message::new_text(
        group(),
        MsgId(50),
        Some(PeerId::from_user(UserId(1))),
        1_700_000_000,
        TextWithEntities::plain("mine".to_owned()),
    );
    own.flags.insert(MessageFlags::OUTGOING);
    session.insert_message(own);
    let reactions = |unread| MessageReactionsSummary {
        recent_reactors: vec![RecentReactor {
            peer_id: peer(),
            reaction: ReactionId::Emoji("👍".to_owned()),
            date: 0,
            unread,
            my: false,
        }],
        ..MessageReactionsSummary::default()
    };
    let id = FullMsgId::new(group(), MsgId(50));
    session.update_message_reactions(id, reactions(true));
    assert!(session.chat_list_badges_state(group()).reaction);
    session.update_message_reactions(id, reactions(false));
    assert!(!session.chat_list_badges_state(group()).reaction);
}

#[test]
fn a_topic_read_elsewhere_asks_how_much_is_left() {
    let mut session = session_with_topics(0, &[9]);
    let _ = session.take_topic_requests(9);
    let topic = session.ensure_forum(group()).ensure_topic(MsgId(1));
    topic.last_known_server_msg_id = MsgId(100);
    session.mark_topic_inbox_read(group(), MsgId(1), MsgId(60), None);
    assert_eq!(session.take_topic_requests(9), vec![group()]);
}

#[test]
fn a_draft_of_a_topic_stays_when_the_topic_changes() {
    let mut session = session_with_topics(0, &[0]);
    let key = DraftKey::cloud(MsgId(1), PeerId::ZERO);
    let draft = |text: &str| Draft {
        text: TextWithEntities::plain(text.to_owned()),
        ..Draft::default()
    };
    let shown = |session: &Session| {
        let topic = session.forum_topic(group(), MsgId(1)).expect("topic");
        topic.draft.as_ref().map(|draft| draft.text.text.clone())
    };
    session.set_draft(
        group(),
        DraftKey::cloud(MsgId::ZERO, PeerId::ZERO),
        draft("all"),
    );
    assert_eq!(shown(&session), None, "of the group, not of the topic");
    session.set_draft(group(), key, draft("later"));
    assert_eq!(shown(&session).as_deref(), Some("later"));
    session.clear_draft(group(), key);
    assert_eq!(shown(&session), None);
}

fn in_topic(id: i64, topic: i64) -> Message {
    let mut m = Message::new_text(
        group(),
        MsgId(id),
        Some(peer()),
        1_700_000_000,
        TextWithEntities::plain(format!("message {id}")),
    );
    if topic != 1 {
        m.reply_to = Some(ReplyInfo {
            top_msg_id: Some(MsgId(topic)),
            reply_to_msg_id: Some(MsgId(topic)),
            forum_topic: true,
            ..ReplyInfo::default()
        });
    }
    m
}

fn mention(mut message: Message, unread: bool) -> Message {
    message.flags.insert(MessageFlags::MENTIONS_ME);
    message.flags.set(MessageFlags::MEDIA_IS_UNREAD, unread);
    message
}

#[test]
fn a_deleted_unread_message_leaves_the_number_of_its_topic() {
    let mut session = session_with_topics(0, &[1, 2]);
    let named = mention(in_topic(50, 2), true);
    session.insert_message(in_topic(40, 1));
    session.insert_message(named);
    let topic = session.ensure_forum(group()).ensure_topic(MsgId(2));
    topic.unread_mentions_count = 1;
    topic.read_inbox_max_id = MsgId(45);
    session.topics_counted(group());
    assert_eq!(session.main_list().unread_state().messages, 3);

    // The one of "General" names no topic.
    session.delete_messages(group(), &[MsgId(40)]);
    assert_eq!(session.chat_list_badges_state(group()).unread_counter, 1);
    session.delete_messages(group(), &[MsgId(50)]);
    let topic = session.forum_topic(group(), MsgId(2)).expect("topic");
    assert_eq!(
        (topic.unread_count, topic.unread_mentions_count),
        (Some(1), 0)
    );
    assert_eq!(session.main_list().unread_state().messages, 1);

    // One that was read before is in no number.
    session.insert_message(in_topic(44, 2));
    session.delete_messages(group(), &[MsgId(44)]);
    assert_eq!(session.main_list().unread_state().messages, 1);
}

#[test]
fn a_deletion_the_server_refused_brings_the_number_of_the_topic_back() {
    let mut session = session_with_topics(0, &[0, 1]);
    let message = in_topic(50, 2);
    session.insert_message(message.clone());
    session.delete_messages(group(), &[MsgId(50)]);
    assert_eq!(session.main_list().unread_state().messages, 0);
    session.restore_messages(vec![message]);
    assert_eq!(session.main_list().unread_state().messages, 1);
}

#[test]
fn a_reaction_seen_in_general_leaves_the_row() {
    let mut session = session_with_topics(0, &[0]);
    let mut own = in_topic(50, 1);
    own.flags.insert(MessageFlags::OUTGOING);
    session.insert_message(own);
    let reactions = MessageReactionsSummary {
        recent_reactors: vec![RecentReactor {
            peer_id: peer(),
            reaction: ReactionId::Emoji("👍".to_owned()),
            date: 0,
            unread: true,
            my: false,
        }],
        ..MessageReactionsSummary::default()
    };
    session.update_message_reactions(FullMsgId::new(group(), MsgId(50)), reactions);
    assert!(session.chat_list_badges_state(group()).reaction);
    session.mark_messages_reactions_read(group(), &[MsgId(50)]);
    assert!(!session.chat_list_badges_state(group()).reaction);
}

#[test]
fn an_older_answer_does_not_bring_read_messages_of_a_topic_back() {
    let mut session = session_with_topics(0, &[9]);
    session.mark_topic_inbox_read(group(), MsgId(1), MsgId(90), Some(0));
    // The page of topics was on its way when the topic was read.
    session.mark_topic_inbox_read(group(), MsgId(1), MsgId(60), Some(9));
    assert!(!session.chat_list_badges_state(group()).unread);
}

#[test]
fn a_mention_that_is_read_already_is_not_counted() {
    let mentions = |s: &Session| s.history(peer()).map_or(0, |h| h.unread_mentions_count);
    let mut session = session_with_unread(0);
    // Read on the phone while this program was offline.
    session.insert_new_unread_message(mention(incoming(1091), false));
    assert_eq!(mentions(&session), 0);
    session.insert_new_unread_message(mention(incoming(1092), true));
    assert_eq!(mentions(&session), 1);
    // Its author changes the read one, and deletes it.
    session.edit_message(mention(incoming(1091), false));
    session.delete_messages(peer(), &[MsgId(1091)]);
    assert_eq!(mentions(&session), 1);
    session.edit_message(mention(incoming(1092), false));
    assert_eq!(mentions(&session), 0);
}

#[test]
fn a_mute_for_a_time_ends_in_the_list_too() {
    let until = |at| PeerNotifySettings {
        mute_until: Some(at),
        ..PeerNotifySettings::default()
    };
    let mut session = session_with_topics(0, &[5]);
    session.set_peer_notify(group(), until(100), 50);
    let topic = session.ensure_forum(group()).ensure_topic(MsgId(1));
    topic.notify = until(200);
    topic.muted = true;
    session.topics_counted(group());
    assert!(!session.has_finished_mutes(99));
    assert!(session.has_finished_mutes(100));
    session.unmute_finished(100);
    assert!(session.history(group()).is_some_and(|h| !h.muted));
    assert!(session.chat_list_badges_state(group()).unread_muted);
    assert!(!session.has_finished_mutes(199));
    session.unmute_finished(200);
    assert!(!session.chat_list_badges_state(group()).unread_muted);
    assert_eq!(session.main_list().unread_state().chats_muted, 0);
    assert!(!session.has_finished_mutes(i32::MAX - 1));
}

#[test]
fn chats_of_a_community_are_muted_with_it() {
    let community = PeerId::from_channel(ChannelId(501));
    let mut session = session_with_topics(0, &[5]);
    let mut hub = Channel::new(ChannelId(501));
    hub.flags |= ChannelFlags::COMMUNITY;
    session.upsert_channel(hub, PeerUpdateFlags::NAME);
    session
        .channel_mut(GROUP)
        .expect("group")
        .linked_community_id = Some(ChannelId(501));
    let until = |at| PeerNotifySettings {
        mute_until: at,
        ..PeerNotifySettings::default()
    };
    session.set_peer_notify(community, until(Some(i32::MAX)), 50);
    assert!(session.history(group()).is_some_and(|h| h.muted));
    // Its own setting goes first.
    session.set_peer_notify(group(), until(Some(0)), 50);
    assert!(session.history(group()).is_some_and(|h| !h.muted));
    session.set_peer_notify(group(), until(None), 50);
    assert!(session.history(group()).is_some_and(|h| h.muted));
    session.set_peer_notify(community, until(None), 50);
    assert!(session.history(group()).is_some_and(|h| !h.muted));
}

const DIRECT: ChannelId = ChannelId(700);

fn person(id: u64) -> PeerId {
    PeerId::from_user(UserId(id))
}

fn direct() -> PeerId {
    PeerId::from_channel(DIRECT)
}

/// The direct messages of a channel, whose own numbers say `own` unread.
fn session_with_direct_messages(runs_channel: bool, own: i32) -> Session {
    let mut session = Session::new(UserId(1));
    let mut channel = Channel::new(ChannelId(701));
    channel.flags |= ChannelFlags::BROADCAST;
    channel.monoforum_link = Some(DIRECT);
    if runs_channel {
        channel.flags |= ChannelFlags::CREATOR;
    }
    session.upsert_channel(channel, PeerUpdateFlags::NAME);
    let mut messages = Channel::new(DIRECT);
    messages.flags |= ChannelFlags::MEGAGROUP | ChannelFlags::MONOFORUM;
    messages.monoforum_link = Some(ChannelId(701));
    session.upsert_channel(messages, PeerUpdateFlags::NAME);
    let history = session.ensure_history(direct());
    history.in_chat_list = true;
    history.folder = Some(None);
    history.unread_count = Some(own);
    session.sync_dialog_lists(direct());
    session
}

fn direct_message(id: i64, from: u64) -> Message {
    let text = TextWithEntities::plain("hello".to_owned());
    let mut message =
        Message::new_text(direct(), MsgId(id), Some(person(from)), 1_700_000_000, text);
    message.saved_peer_id = Some(person(from));
    message
}

#[test]
fn direct_messages_of_an_own_channel_count_people_and_not_messages() {
    let mut session = session_with_direct_messages(true, 40);
    assert_eq!(
        session.next_direct_request(&Default::default()),
        Some(direct())
    );
    assert!(
        session.take_direct_request(direct()).is_empty(),
        "the first page"
    );
    for (id, unread) in [(11, 30), (12, 9), (13, 0)] {
        let sublist = session.ensure_monoforum(DIRECT).ensure_sublist(person(id));
        sublist.unread_count = Some(unread);
        sublist.read_inbox_max_id = MsgId(100);
        sublist.top_message_id = Some(MsgId(100 + id as i64));
    }
    session.direct_messages_loaded(direct());
    let badge = |session: &Session| session.chat_list_badges_state(direct()).unread_counter;
    assert_eq!(badge(&session), 2);
    // For folders and the tray it is one chat with the messages of all.
    let all = session.main_list().unread_state();
    assert_eq!((all.chats, all.messages), (1, 39));

    // A third person writes, twice; the second one is read; the first one in part.
    session.insert_new_unread_message(direct_message(201, 13));
    session.insert_new_unread_message(direct_message(202, 13));
    assert_eq!(badge(&session), 3);
    session.read_direct_messages(DIRECT, person(12), MsgId(112), None);
    assert_eq!(badge(&session), 2);
    assert_eq!(session.main_list().unread_state().messages, 32);
    session.read_direct_messages(DIRECT, person(11), MsgId(105), None);
    assert_eq!(
        session.take_direct_request(direct()),
        [person(11)],
        "how many are left?"
    );
    // What the server said before it knew of the reading changes nothing.
    let first = session.ensure_monoforum(DIRECT).ensure_sublist(person(11));
    first.unread_count = Some(4);
    first.apply_inbox_read_till(MsgId(100), Some(30));
    assert_eq!(
        (first.unread_count, first.read_inbox_max_id),
        (Some(4), MsgId(105))
    );
    session.delete_messages(direct(), &[MsgId(201), MsgId(202)]);
    assert_eq!(badge(&session), 1);

    // Somebody new is asked about.
    session.insert_new_unread_message(direct_message(203, 14));
    assert_eq!(session.take_direct_request(direct()), [person(14)]);
}

#[test]
fn a_muted_channel_mutes_its_direct_messages_and_a_reader_has_one_chat() {
    let mut session = session_with_direct_messages(true, 1);
    session.take_direct_request(direct());
    let sublist = session.ensure_monoforum(DIRECT).ensure_sublist(person(11));
    sublist.unread_count = Some(3);
    session.ensure_history(direct()).muted = true;
    session.direct_messages_loaded(direct());
    let badges = session.chat_list_badges_state(direct());
    assert_eq!((badges.unread_counter, badges.unread_muted), (1, true));
    let all = session.main_list().unread_state();
    assert_eq!((all.chats_muted, all.messages_muted), (1, 3));

    let session = session_with_direct_messages(false, 5);
    assert_eq!(session.next_direct_request(&Default::default()), None);
    assert_eq!(session.chat_list_badges_state(direct()).unread_counter, 5);
}
