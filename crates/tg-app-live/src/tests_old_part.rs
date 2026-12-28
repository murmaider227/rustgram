//! The messages from before a basic group became a supergroup, above those of the supergroup.
//!
//! A fake server holds both groups. Both number their messages from 1, as the real one does, so
//! an id that loses its group meets the wrong message.

use std::time::{Duration, Instant};

use tg_data::{
    ChannelFlags, Chat, ChatFlags, ChatId, MsgId as DataMsgId, PeerId as DataPeerId,
    PeerUpdateFlags,
};
use tg_tl::types as tl_types;
use tg_tl::{Deserializable, Identifiable, Serializable, enums as tl_enums, functions as tl_fns};

use super::tests_reply_preview_wave4::tl_photo_media;
use super::tests_reply_targets::{FakeRpcClient, PEER_ID, Reply, SELF_ID, build_live, tl_message};
use crate::LiveSession;
use tg_app_core::history::backend::{HistoryBackend, HistoryLiveUpdate, HistorySlice, Loadable};
use tg_app_core::stand_in::types::{MsgId, PeerId};

/// The megagroup `build_live` creates.
pub(super) const GROUP_ID: u64 = 700;
pub(super) const OLD_ID: u64 = 71;
/// Messages of the old group; the last one is the notice about the change.
pub(super) const OLD_TOTAL: i32 = 150;

pub(super) fn group() -> DataPeerId {
    DataPeerId::from_channel(tg_data::ChannelId(GROUP_ID))
}

pub(super) fn old_group() -> DataPeerId {
    DataPeerId::from_chat(ChatId(OLD_ID))
}

fn tl_group() -> tl_enums::Peer {
    tl_enums::Peer::Channel(tl_types::PeerChannel {
        channel_id: GROUP_ID as i64,
    })
}

fn tl_old() -> tl_enums::Peer {
    tl_enums::Peer::Chat(tl_types::PeerChat {
        chat_id: OLD_ID as i64,
    })
}

fn notice(id: i32, peer: tl_enums::Peer, action: tl_enums::MessageAction) -> tl_enums::Message {
    tl_enums::Message::Service(tl_types::MessageService {
        out: false,
        mentioned: false,
        media_unread: false,
        reactions_are_possible: false,
        silent: false,
        post: false,
        legacy: false,
        id,
        from_id: None,
        peer_id: peer,
        saved_peer_id: None,
        reply_to: None,
        date: 1_700_000_000 + id,
        action,
        reactions: None,
        ttl_period: None,
    })
}

/// Message 2 of either group is the same photo, message 4 is another one and is pinned.
fn with_extras(message: tl_enums::Message) -> tl_enums::Message {
    let tl_enums::Message::Message(mut message) = message else {
        return message;
    };
    message.media = match message.id {
        2 => Some(tl_photo_media(900)),
        4 if message.message.starts_with("old") => Some(tl_photo_media(904)),
        4 => Some(tl_photo_media(905)),
        _ => None,
    };
    message.pinned = message.id == 4;
    tl_enums::Message::Message(message)
}

/// Message `id` of the old group.
pub(super) fn old_message(id: i32) -> tl_enums::Message {
    if id == OLD_TOTAL {
        let action = tl_types::MessageActionChatMigrateTo {
            channel_id: GROUP_ID as i64,
        };
        return notice(id, tl_old(), tl_enums::MessageAction::ChatMigrateTo(action));
    }
    let from = if id % 3 == 0 { SELF_ID } else { PEER_ID };
    let reply = (id == 120).then(|| Reply {
        to: 5,
        ..Reply::default()
    });
    with_extras(tl_message(id, tl_old(), from, &format!("old {id}"), reply))
}

/// Message `id` of the supergroup: the first one is the notice about the change.
pub(super) fn new_message(id: i32) -> tl_enums::Message {
    if id == 1 {
        let action = tl_types::MessageActionChannelMigrateFrom {
            title: "Weekend plans".to_owned(),
            chat_id: OLD_ID as i64,
        };
        return notice(
            id,
            tl_group(),
            tl_enums::MessageAction::ChannelMigrateFrom(action),
        );
    }
    let from = if id % 3 == 0 { SELF_ID } else { PEER_ID };
    let reply = (id == 3).then(|| Reply {
        to: 7,
        peer: Some(tl_old()),
        ..Reply::default()
    });
    with_extras(tl_message(
        id,
        tl_group(),
        from,
        &format!("new {id}"),
        reply,
    ))
}

/// `messages.getHistory` the way the server answers it (see `tests_history_gaps`).
fn page(total: i32, offset_id: i32, add_offset: i32, limit: i32) -> Vec<i32> {
    let newest_first: Vec<i32> = (1..=total).rev().collect();
    let at = if offset_id == 0 {
        0
    } else {
        let below = newest_first.iter().position(|&id| id < offset_id);
        below.unwrap_or(newest_first.len())
    };
    let (at, len) = (at as i32, newest_first.len() as i32);
    let start = (at + add_offset).clamp(0, len);
    let end = (at + add_offset + limit).clamp(start, len);
    newest_first[start as usize..end as usize].to_vec()
}

fn serve_history(new_total: i32, bytes: &[u8]) -> Option<Vec<u8>> {
    let req = tl_fns::messages::GetHistory::from_bytes(bytes).ok()?;
    let ids = |total| page(total, req.offset_id, req.add_offset, req.limit);
    Some(if matches!(req.peer, tl_enums::InputPeer::Chat(_)) {
        old_answer(
            ids(OLD_TOTAL).into_iter().map(old_message).collect(),
            OLD_TOTAL,
        )
    } else {
        new_answer(
            ids(new_total).into_iter().map(new_message).collect(),
            new_total,
        )
    })
}

/// `messages.search`: the photos, the pinned message, or every message with a text, of the group
/// that is asked.
fn serve_search(new_total: i32, bytes: &[u8]) -> Option<Vec<u8>> {
    let req = tl_fns::messages::Search::from_bytes(bytes).ok()?;
    let is_old = is_old(&req.peer);
    let total = if is_old { OLD_TOTAL - 1 } else { new_total };
    let ids: Vec<i32> = match req.filter {
        tl_enums::MessagesFilter::InputMessagesFilterPinned => vec![4],
        tl_enums::MessagesFilter::InputMessagesFilterPhotoVideo => vec![4, 2],
        tl_enums::MessagesFilter::InputMessagesFilterEmpty => (2..=total).rev().collect(),
        _ => Vec::new(),
    };
    let ids: Vec<i32> = ids.into_iter().filter(|id| *id <= total).collect();
    let count = ids.len() as i32;
    let below = |id: &i32| req.offset_id == 0 || *id < req.offset_id;
    let shown = ids.into_iter().filter(below).take(req.limit as usize);
    Some(if is_old {
        old_answer(shown.map(old_message).collect(), count)
    } else {
        new_answer(shown.map(new_message).collect(), count)
    })
}

fn is_old(peer: &tl_enums::InputPeer) -> bool {
    matches!(peer, tl_enums::InputPeer::Chat(chat) if chat.chat_id == OLD_ID as i64)
}

/// Two photos in the supergroup, 30 in the old group.
fn serve_counters(bytes: &[u8]) -> Option<Vec<u8>> {
    let req = tl_fns::messages::GetSearchCounters::from_bytes(bytes).ok()?;
    let photos = if is_old(&req.peer) { 30 } else { 2 };
    let counters: Vec<tl_enums::messages::SearchCounter> = req
        .filters
        .into_iter()
        .map(|filter| {
            let is_photo = filter == tl_enums::MessagesFilter::InputMessagesFilterPhotoVideo;
            tl_enums::messages::SearchCounter::SearchCounter(tl_types::messages::SearchCounter {
                inexact: false,
                filter,
                count: if is_photo { photos } else { 0 },
            })
        })
        .collect();
    Some(counters.to_bytes())
}

/// 14 November 2023 is the day of the change; the day before is in the old group only.
const CHANGE_DAY: i32 = 1_699_920_000;

fn serve_calendar(bytes: &[u8]) -> Option<Vec<u8>> {
    let req = tl_fns::messages::GetSearchResultsCalendar::from_bytes(bytes).ok()?;
    let day = |date, min_msg_id, max_msg_id, count| {
        let period = tl_types::SearchResultsCalendarPeriod {
            date,
            min_msg_id,
            max_msg_id,
            count,
        };
        tl_enums::SearchResultsCalendarPeriod::SearchResultsCalendarPeriod(period)
    };
    let periods = if req.offset_id != 0 {
        Vec::new()
    } else if is_old(&req.peer) {
        vec![
            day(CHANGE_DAY, 100, 149, 50),
            day(CHANGE_DAY - 86_400, 1, 99, 99),
        ]
    } else {
        vec![day(CHANGE_DAY, 2, 3, 2)]
    };
    let answer = tl_types::messages::SearchResultsCalendar {
        inexact: false,
        count: 0,
        min_date: 0,
        min_msg_id: 1,
        offset_id_offset: None,
        periods,
        messages: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    };
    Some(tl_enums::messages::SearchResultsCalendar::SearchResultsCalendar(answer).to_bytes())
}

pub(super) fn old_answer(messages: Vec<tl_enums::Message>, count: i32) -> Vec<u8> {
    tl_enums::messages::Messages::Slice(tl_types::messages::MessagesSlice {
        inexact: false,
        count,
        next_rate: None,
        offset_id_offset: None,
        search_flood: None,
        messages,
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
    .to_bytes()
}

pub(super) fn new_answer(messages: Vec<tl_enums::Message>, count: i32) -> Vec<u8> {
    tl_enums::messages::Messages::ChannelMessages(tl_types::messages::ChannelMessages {
        inexact: false,
        pts: 1,
        count,
        offset_id_offset: None,
        messages,
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    })
    .to_bytes()
}

/// The session knows the supergroup's last message only, and where it came from when `linked`.
pub(super) fn setup(new_total: i32, linked: bool) -> (FakeRpcClient, LiveSession, PeerId) {
    let (rpc, live) = build_live(group(), vec![new_message(new_total)]);
    if linked {
        link(&live);
    }
    rpc.set_handler(move |ctor, bytes| match ctor {
        tl_fns::messages::GetHistory::CONSTRUCTOR_ID => serve_history(new_total, bytes),
        tl_fns::messages::Search::CONSTRUCTOR_ID => serve_search(new_total, bytes),
        tl_fns::messages::GetSearchCounters::CONSTRUCTOR_ID => serve_counters(bytes),
        tl_fns::messages::GetSearchResultsCalendar::CONSTRUCTOR_ID => serve_calendar(bytes),
        tl_fns::messages::DeleteMessages::CONSTRUCTOR_ID
        | tl_fns::channels::DeleteMessages::CONSTRUCTOR_ID => {
            let affected = tl_types::messages::AffectedMessages {
                pts: 1,
                pts_count: 0,
            };
            Some(tl_enums::messages::AffectedMessages::AffectedMessages(affected).to_bytes())
        }
        tl_fns::channels::DeleteHistory::CONSTRUCTOR_ID => {
            let nothing = tl_types::Updates {
                updates: Vec::new(),
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            };
            Some(tl_enums::Updates::Updates(nothing).to_bytes())
        }
        tl_fns::messages::DeleteHistory::CONSTRUCTOR_ID => {
            let affected = tl_types::messages::AffectedHistory {
                pts: 1,
                pts_count: 0,
                offset: 0,
            };
            Some(tl_enums::messages::AffectedHistory::AffectedHistory(affected).to_bytes())
        }
        _ => None,
    });
    (rpc, live, PeerId(group().0))
}

pub(super) fn link(live: &LiveSession) {
    live.write_session(|s| {
        let mut chat = Chat::new(ChatId(OLD_ID));
        chat.set_name("Weekend plans");
        chat.flags.insert(ChatFlags::DEACTIVATED);
        s.upsert_chat(chat, PeerUpdateFlags::all());
        s.apply_migration(ChatId(OLD_ID), tg_data::ChannelId(GROUP_ID));
    });
}

pub(super) fn ready(mut ask: impl FnMut() -> Loadable<HistorySlice>) -> HistorySlice {
    let start = Instant::now();
    loop {
        match ask() {
            Loadable::Ready(slice) => return slice,
            Loadable::Failed => panic!("the page failed to load"),
            Loadable::Loading => {}
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the page never arrived"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The id the view of the supergroup gives message `id` of the old group.
pub(super) fn old(id: i32) -> MsgId {
    MsgId(id).to_old_part().expect("a server id")
}

fn texts(slice: &HistorySlice) -> Vec<String> {
    slice.messages.iter().map(|m| m.text.text.clone()).collect()
}

/// Every message both groups show: neither notice has a text (`PrepareEmptyText`).
fn whole(new_total: i32) -> Vec<String> {
    let old = (1..OLD_TOTAL).map(|id| format!("old {id}"));
    old.chain((2..=new_total).map(|id| format!("new {id}")))
        .collect()
}

fn scroll_up(live: &LiveSession, peer: PeerId, mut slice: HistorySlice) -> HistorySlice {
    for _ in 0..50 {
        if slice.loaded_at_top {
            return slice;
        }
        let first = slice.messages.first().expect("a message to scroll from").id;
        let older = ready(|| live.try_load_slice_before(peer, first, 40));
        slice.loaded_at_top = older.loaded_at_top;
        slice.messages.splice(0..0, older.messages);
    }
    panic!("scrolling up never reached the top");
}

fn scroll_down(live: &LiveSession, peer: PeerId, mut slice: HistorySlice) -> HistorySlice {
    for _ in 0..50 {
        if slice.loaded_at_bottom {
            return slice;
        }
        let last = slice.messages.last().expect("a message to scroll from").id;
        let newer = ready(|| live.try_load_slice_after(peer, last, 40));
        slice.loaded_at_bottom = newer.loaded_at_bottom;
        slice.messages.extend(newer.messages);
    }
    panic!("scrolling down never reached the bottom");
}

#[test]
fn scrolling_up_goes_on_into_the_old_group_and_down_again() {
    for new_total in [1, 3, 95] {
        let (_rpc, live, peer) = setup(new_total, true);
        let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
        assert!(open.loaded_at_bottom);
        let all = scroll_up(&live, peer, open);
        assert_eq!(
            texts(&all),
            whole(new_total),
            "{new_total} new messages, up"
        );
        assert!(all.messages.iter().all(|m| m.peer_id == peer));
        let ids: Vec<i32> = all.messages.iter().map(|m| m.id.0).collect();
        assert!(ids.is_sorted(), "the ids keep the order of the messages");
        assert!(
            all.messages
                .iter()
                .filter(|m| m.id.is_old_part())
                .all(|m| m.is_read),
            "messages of a converted group are always read"
        );

        // A chat opened at an old message, on a session that has loaded nothing yet.
        let (_rpc, live, peer) = setup(new_total, true);
        let at = ready(|| live.try_load_slice_around(peer, old(20), 10, 10));
        assert!(!at.loaded_at_bottom && !at.loaded_at_top);
        assert!(
            at.messages
                .iter()
                .any(|m| m.id == old(20) && m.text.text == "old 20")
        );
        let all = scroll_down(&live, peer, scroll_up(&live, peer, at));
        assert_eq!(
            texts(&all),
            whole(new_total),
            "{new_total} new messages, down"
        );
    }
}

#[test]
fn the_blocking_reads_join_both_parts_too() {
    let (_rpc, live, peer) = setup(3, true);
    let open = crate::window_waits::in_background(|| {
        live.load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40)
    });
    assert_eq!(open.messages.last().unwrap().text.text, "new 3");
    assert!(open.messages.first().unwrap().id.is_old_part() || !open.loaded_at_top);
    let first = open.messages.first().unwrap().id;
    let above = crate::window_waits::in_background(|| live.load_slice_before(peer, first, 40));
    assert!(above.messages.iter().all(|m| m.id.is_old_part()));
    let below =
        crate::window_waits::in_background(|| live.load_slice_after(peer, old(OLD_TOTAL - 2), 10));
    assert_eq!(texts(&below), ["old 149", "new 2", "new 3"]);
    assert!(below.loaded_at_bottom);
}

/// Opened for the first time: only the full info of the group says where it came from.
#[test]
fn an_open_chat_learns_that_it_has_an_older_part() {
    let (_rpc, mut live, peer) = setup(3, false);
    let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    assert_eq!(texts(&open), ["new 2", "new 3"]);
    assert!(open.loaded_at_top, "nothing is known about an older part");
    let _ = live.drain_history_updates(peer);
    let version = live.chat_version(peer);

    link(&live);
    wait_for("the view hears of the older part", || {
        live.drain_history_updates(peer)
            .contains(&HistoryLiveUpdate::OlderMessagesFound)
    });
    assert_ne!(live.chat_version(peer), version);
    let all = scroll_up(
        &live,
        peer,
        HistorySlice {
            loaded_at_top: false,
            ..open
        },
    );
    assert_eq!(texts(&all), whole(3));
}

/// Someone who joined after the change: the server names no old group.
#[test]
fn a_group_without_an_older_part_asks_for_none() {
    let (rpc, live, peer) = setup(3, false);
    let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    assert!(open.loaded_at_top && open.loaded_at_bottom);
    assert_eq!(open.messages.len(), 2);
    let asked = rpc.calls::<tl_fns::messages::GetHistory>();
    assert!(!asked.is_empty());
    assert!(
        asked
            .iter()
            .all(|r| !matches!(r.peer, tl_enums::InputPeer::Chat(_)))
    );
}

#[test]
fn a_forum_shows_no_old_messages() {
    let (_rpc, live, peer) = setup(3, true);
    live.write_session(|s| {
        let mut channel = s.channel(tg_data::ChannelId(GROUP_ID)).unwrap().clone();
        channel.flags.insert(ChannelFlags::FORUM);
        s.upsert_channel(channel, PeerUpdateFlags::FULL_INFO);
    });
    let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    assert_eq!(texts(&open), ["new 2", "new 3"]);
    assert!(open.loaded_at_top);
}

#[test]
fn changes_of_old_messages_reach_the_view_with_its_ids() {
    let (_rpc, mut live, peer) = setup(3, true);
    let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    let _ = scroll_up(&live, peer, open);
    let _ = live.drain_history_updates(peer);
    let version = live.chat_version(peer);
    live.write_session(|s| {
        s.delete_messages(old_group(), &[DataMsgId(2)]);
    });
    let mut deleted = Vec::new();
    wait_for("the view hears of the deleted message", || {
        for update in live.drain_history_updates(peer) {
            if let HistoryLiveUpdate::MessagesDeleted(ids) = update {
                deleted.extend(ids);
            }
        }
        !deleted.is_empty()
    });
    assert_eq!(deleted, [old(2)], "not message 2 of the supergroup");
    assert_ne!(live.chat_version(peer), version);
}

#[test]
fn a_reply_in_the_old_part_points_into_the_old_part() {
    let (_rpc, live, peer) = setup(3, true);
    let slice = ready(|| live.try_load_slice_around(peer, old(120), 5, 5));
    let reply = slice.messages.iter().find(|m| m.id == old(120)).unwrap();
    assert_eq!(reply.reply.as_ref().unwrap().reply_to_msg_id, old(5));
    // Over the border too: message 3 of the supergroup answers message 7 of the old group.
    let slice = ready(|| live.try_load_slice_around(peer, MsgId(3), 0, 0));
    let reply = slice.messages.iter().find(|m| m.id == MsgId(3)).unwrap();
    assert_eq!(reply.reply.as_ref().unwrap().reply_to_msg_id, old(7));
}

/// `History::getReadyFor(ShowAtUnreadMsgId)`: unread messages of the old group come first, and
/// reading goes to the group a message is in.
#[test]
fn unread_messages_of_the_old_part_open_first_and_are_read_there() {
    let (rpc, mut live, peer) = setup(3, true);
    live.write_session(|s| {
        let h = s.ensure_history(old_group());
        h.unread_count = Some(20);
        h.inbox_read_before = Some(DataMsgId(131));
    });
    // The unread position is known once the messages around it are here.
    let _ = ready(|| live.try_load_slice_around(peer, old(131), 40, 40));
    let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_UNREAD, 40, 40));
    let first_unread = open.first_unread_id.expect("the unread bar");
    assert!(first_unread.is_old_part());
    assert!(open.messages.iter().any(|m| m.id == first_unread));

    live.mark_history_read(peer, old(140));
    type ReadOld = tl_fns::messages::ReadHistory;
    type ReadNew = tl_fns::channels::ReadHistory;
    wait_for("messages.readHistory", || {
        !rpc.calls::<ReadOld>().is_empty()
    });
    let req = rpc.calls::<ReadOld>().remove(0);
    assert!(matches!(req.peer, tl_enums::InputPeer::Chat(ref c) if c.chat_id == OLD_ID as i64));
    assert_eq!(req.max_id, 140);
    assert!(rpc.calls::<ReadNew>().is_empty());

    // Reading on in the supergroup is reading past everything above.
    live.mark_history_read(peer, MsgId(3));
    wait_for("both groups are read", || {
        let left = live.read_session(|s| s.history(old_group()).and_then(|h| h.unread_count));
        left == Some(0) && !rpc.calls::<ReadNew>().is_empty()
    });
}

/// Both parts loaded: the supergroup's messages 2 to 5, the old group's newest and message 2.
fn loaded() -> (FakeRpcClient, LiveSession, PeerId) {
    let (rpc, live, peer) = setup(5, true);
    let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    let _ = scroll_up(&live, peer, open);
    (rpc, live, peer)
}

/// One selection over the border: each group deletes its own message 2.
#[test]
fn deleting_over_the_border_asks_each_group_for_its_own_messages() {
    type DeleteOld = tl_fns::messages::DeleteMessages;
    type DeleteNew = tl_fns::channels::DeleteMessages;
    let (rpc, mut live, peer) = loaded();
    live.delete_messages(peer, &[old(2), old(7), MsgId(2)], true)
        .unwrap();
    wait_for("both requests", || {
        !rpc.calls::<DeleteOld>().is_empty() && !rpc.calls::<DeleteNew>().is_empty()
    });
    assert_eq!(rpc.calls::<DeleteOld>()[0].id, [2, 7]);
    assert_eq!(rpc.calls::<DeleteNew>()[0].id, [2]);

    // Only the old one: message 3 of the supergroup stays.
    let (rpc, mut live, peer) = loaded();
    live.delete_messages(peer, &[old(3)], false).unwrap();
    wait_for("messages.deleteMessages", || {
        !rpc.calls::<DeleteOld>().is_empty()
    });
    assert!(rpc.calls::<DeleteNew>().is_empty());
    let left = live.read_session(|s| {
        [group(), old_group()].map(|chat| {
            s.message(tg_data::FullMsgId::new(chat, DataMsgId(3)))
                .is_some()
        })
    });
    assert_eq!(left, [true, false]);
}

#[test]
fn forwarding_over_the_border_asks_each_group_for_its_own_messages() {
    type Forward = tl_fns::messages::ForwardMessages;
    let (rpc, mut live, peer) = loaded();
    let to = PeerId(DataPeerId::from_user(tg_data::UserId(PEER_ID as u64)).0);
    live.forward_messages(peer, &[old(2), MsgId(2), old(7), MsgId(3)], to)
        .unwrap();
    wait_for("both requests", || rpc.calls::<Forward>().len() >= 2);
    let asked: Vec<(bool, Vec<i32>)> = rpc
        .calls::<Forward>()
        .into_iter()
        .map(|req| (is_old(&req.from_peer), req.id))
        .collect();
    assert_eq!(asked, [(true, vec![2, 7]), (false, vec![2, 3])]);
}

#[test]
fn what_is_done_to_an_old_message_goes_to_the_old_group() {
    let (rpc, mut live, peer) = loaded();
    let _ = live.toggle_reaction(peer, old(2), "👍");
    let _ = live.toggle_reaction(peer, MsgId(2), "👍");
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    let mut reacted: Vec<(bool, i32)> = rpc
        .calls::<tl_fns::messages::SendReaction>()
        .into_iter()
        .map(|req| (is_old(&req.peer), req.msg_id))
        .collect();
    reacted.sort_unstable();
    assert_eq!(reacted, [(false, 2), (true, 2)]);

    crate::window_waits::in_background(|| {
        let _ = live.edit_message(peer, old(3), tg_text::TextWithEntities::simple("changed"));
    });
    let edited = rpc.calls::<tl_fns::messages::EditMessage>().remove(0);
    assert!(is_old(&edited.peer));
    assert_eq!(edited.id, 3);

    assert!(live.delete_item_of(peer, old(3)).unwrap().outgoing);
    assert!(!live.delete_item_of(peer, old(2)).unwrap().outgoing);
}

/// A view that lost its older part must not meet the message of the supergroup with that number.
#[test]
fn an_old_id_without_an_old_group_names_no_message() {
    let (rpc, mut live, peer) = setup(5, false);
    let _ = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    assert_eq!(live.home(peer, old(2)), (peer, MsgId(0)));
    assert_eq!(
        live.homes(peer, &[old(2), MsgId(3)]),
        [(peer, vec![MsgId(3)])]
    );
    assert!(live.inline_media_descriptor(peer, old(2)).is_none());
    live.delete_messages(peer, &[old(2)], true).unwrap();
    assert!(rpc.calls::<tl_fns::channels::DeleteMessages>().is_empty());
}

#[test]
fn the_search_goes_on_in_the_old_group() {
    let _background = crate::window_waits::as_background();
    let (_rpc, live, peer) = setup(5, true);
    // The supergroup has more than a page: only the number is of both.
    let first = live
        .search_chat_messages(peer, "trip", None, MsgId(0), 3)
        .unwrap();
    assert_eq!(first.ids, [MsgId(5), MsgId(4), MsgId(3)]);
    assert_eq!(first.total, 4 + 148);
    let second = live
        .search_chat_messages(peer, "trip", None, first.next_offset.unwrap(), 3)
        .unwrap();
    assert_eq!(second.ids, [MsgId(2), old(149), old(148), old(147)]);
    let third = live
        .search_chat_messages(peer, "trip", None, second.next_offset.unwrap(), 3)
        .unwrap();
    assert_eq!(third.ids, [old(146), old(145), old(144)]);
}

/// The list of chats finds the same as the search over the chat: the old group comes after.
#[test]
fn the_search_in_the_list_of_chats_goes_on_in_the_old_group() {
    use tg_app_core::dialogs::backend::{DialogsBackend, SearchRequest};
    let (_rpc, live, peer) = setup(5, true);
    let search = |limit: usize| {
        let request = SearchRequest {
            query: "trip".to_owned(),
            in_peer: Some(peer),
            messages_limit: limit,
            ..SearchRequest::default()
        };
        live.search_dialogs(&request)
    };
    wait_for("both groups", || search(20).messages.len() == 20);
    let found = search(20);
    assert_eq!(found.total_messages, 4 + 148);
    assert!(found.has_more_messages);
    assert!(found.messages.iter().all(|m| m.peer_id == peer));
    let ids: Vec<_> = found.messages.iter().map(|m| m.msg_id).collect();
    assert_eq!(ids[..5], [MsgId(5), MsgId(4), MsgId(3), MsgId(2), old(149)]);
    // To the end.
    wait_for("all", || !search(400).has_more_messages);
    assert_eq!(search(400).messages.len(), 4 + 148);
}

/// What was written since is found when the same is looked for again.
#[test]
fn a_new_search_asks_the_server_again() {
    use tg_app_core::dialogs::backend::{DialogsBackend, SearchRequest};
    let (rpc, live, peer) = setup(5, true);
    let request = SearchRequest {
        query: "trip".to_owned(),
        in_peer: Some(peer),
        ..SearchRequest::default()
    };
    let found = || !live.search_dialogs(&request).messages.is_empty();
    let asked = || rpc.calls::<tl_fns::messages::Search>().len();
    wait_for("the messages", found);
    let before = asked();
    assert!(found());
    assert_eq!(asked(), before, "a frame later: what is here is shown");
    live.forget_found_in(peer);
    wait_for("the messages again", found);
    assert!(asked() > before);
}

#[test]
fn pinned_messages_of_both_groups_are_listed_newest_first() {
    let (_rpc, live, peer) = setup(5, true);
    let ids = || -> Vec<MsgId> {
        live.pinned_messages(peer)
            .iter()
            .map(|p| p.msg_id)
            .collect()
    };
    wait_for("the pinned messages", || ids() == [MsgId(4), old(4)]);
    let full = live.pinned_full_messages(peer, None);
    let texts: Vec<&str> = full.iter().map(|m| m.text.text.as_str()).collect();
    assert_eq!(texts, ["new 4", "old 4"]);
}

#[test]
fn a_date_leads_to_the_first_message_of_the_day_in_either_group() {
    let (_rpc, live, peer) = setup(5, true);
    let days =
        crate::window_waits::once_loaded(&live, || live.search_results_calendar(peer, 2023, 11))
            .unwrap();
    let days: Vec<(u32, MsgId, MsgId, u32)> = days
        .iter()
        .map(|d| (d.day, d.min_msg_id, d.max_msg_id, d.count))
        .collect();
    assert_eq!(
        days,
        [(13, old(1), old(99), 99), (14, old(100), MsgId(3), 52)]
    );
}

#[test]
fn the_profile_lists_and_counts_the_media_of_both_groups() {
    use tg_app_core::info::backend::{InfoBackend, SharedMediaTab};
    let (_rpc, live, peer) = setup(5, true);
    let ids = || -> Vec<i32> {
        let media = live.shared_media(peer, SharedMediaTab::PhotosVideos, "");
        media.iter().map(|item| item.id()).collect()
    };
    wait_for("both lists to their end", || {
        ids().len() == 4 && {
            live.load_more_shared_media(peer, SharedMediaTab::PhotosVideos, "");
            live.shared_media_state(peer, SharedMediaTab::PhotosVideos, "")
                .complete
        }
    });
    assert_eq!(ids(), [4, 2, old(4).0, old(2).0]);
    wait_for("the numbers of both groups", || {
        live.want_media_counts(peer);
        live.peer_profile(peer).unwrap().media_counts.photos_videos == 32
    });
}

/// The viewer turns from the last photo of the old group to the first of the supergroup, from
/// whichever of them it was opened.
#[test]
fn the_viewer_turns_over_the_border() {
    use tg_app_core::media::backend::{MediaBackend, MediaItemId};
    use tg_app_core::session_api::AppSession;
    let (_rpc, live, peer) = loaded();
    let (old_peer, new_peer) = (old_group().0, group().0);
    for from in [old_peer, new_peer] {
        let photos: Vec<(i64, i32)> = live
            .siblings_in_chat(from, MediaItemId(900))
            .iter()
            .map(|item| (item.peer_id, item.msg_id))
            .collect();
        assert_eq!(
            photos,
            [(old_peer, 2), (old_peer, 4), (new_peer, 2), (new_peer, 4)]
        );
    }
    assert_eq!(
        live.message_home(peer, old(2)),
        (PeerId(old_peer), MsgId(2))
    );
    let of = |id| live.resolve_media_item_id(peer, id, None);
    assert_eq!(of(old(2)), of(MsgId(2)), "the same photo in both groups");
    assert_ne!(of(old(4)), of(MsgId(4)));
}

/// `ApiWrap::deleteHistory`: "Clear history" of the supergroup clears the old group too.
#[test]
fn clearing_the_history_clears_both_groups() {
    use tg_app_core::dialogs::backend::DialogsBackend;
    let (rpc, mut live, peer) = loaded();
    live.clear_history_for(peer, false).unwrap();
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    assert_eq!(rpc.calls::<tl_fns::channels::DeleteHistory>().len(), 1);
    let old_one = rpc.calls::<tl_fns::messages::DeleteHistory>().remove(0);
    assert!(is_old(&old_one.peer) && old_one.just_clear && !old_one.revoke);
    let left = live.read_session(|s| {
        [group(), old_group()].map(|chat| s.history_page_newest(chat, 10).messages.len())
    });
    assert_eq!(left, [0, 0]);
}

/// In the list of chats a group that just changed shows the last message before the change
/// (`History::computeChatListMessageFromLast`).
#[test]
fn the_notice_about_the_change_is_no_preview() {
    use tg_app_core::dialogs::backend::DialogListQuery;
    use tg_app_core::stand_in::types::FilterId;
    let (_rpc, live, peer) = setup(1, true);
    let _ = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    let row = live.read_session(|s| {
        let query = DialogListQuery::Filter(FilterId::ALL);
        crate::convert::dialog_item_from_session(s, group(), query, 1_800_000_000)
    });
    assert_eq!(row.unwrap().last_message, "old 149");
}

/// A method of a backend that takes a chat and a message must ask [`LiveSession::home`] where the
/// message is: without it a request about message 5 of the old group is one about message 5 of
/// the supergroup. This reads the source, so a method added later is seen too.
#[test]
fn every_method_that_names_a_message_looks_for_its_group() {
    // Scheduled messages and offers of suggested posts are never in the old group.
    let other_ids = [
        "send_scheduled_now",
        "send_scheduled_album_now",
        "reschedule_message",
        "suggested_post_for",
        "toggle_suggested_post_approval",
        // Has no request about the message.
        "apply_suggested_profile_photo",
        // Nothing is pinned in the old group; the id is unknown to the server.
        "pin_message",
    ];
    let files = [
        include_str!("session.rs"),
        include_str!("chat_helpers.rs"),
        include_str!("compose_ai.rs"),
        include_str!("layer233_extras.rs"),
        include_str!("payments.rs"),
    ];
    let mut seen = 0;
    for source in files {
        for block in source.split("\nimpl ").skip(1) {
            let block = block.split("\n}\n").next().unwrap_or(block);
            if !block
                .lines()
                .next()
                .unwrap_or("")
                .contains(" for LiveSession {")
            {
                continue;
            }
            for method in block.split("\n    fn ").skip(1) {
                let name = method.split(['(', '<']).next().unwrap_or("");
                let (args, body) = method.split_once(" {\n").unwrap_or((method, ""));
                let names_one =
                    args.contains(" peer_id: PeerId") && args.contains(" msg_id: MsgId");
                let names_some = args.contains("msg_ids: &[MsgId]") && !args.contains("from_peer");
                if !(names_one || names_some || args.contains("(peer_id: PeerId, msg_id: MsgId)"))
                    || other_ids.contains(&name)
                    || name == "delete_scheduled_messages"
                {
                    continue;
                }
                seen += 1;
                let looks = ["self.home(", "self.homes(", "own_ids(", "is_old_part()"]
                    .iter()
                    .any(|call| body.contains(call));
                assert!(looks, "{name} does not ask which group the message is in");
            }
        }
    }
    assert!(seen > 50, "only {seen} methods were found");
}

/// The server deletes no supergroup with too many members: then the messages of the old group stay
/// too, for everyone. With the supergroup they go.
#[test]
fn a_group_that_is_not_deleted_keeps_its_old_messages() {
    use tg_app_core::dialogs::backend::DialogsBackend;
    for refused in [true, false] {
        let (rpc, mut live, peer) = loaded();
        live.write_session(|s| {
            let mut channel = s.channel(tg_data::ChannelId(GROUP_ID)).unwrap().clone();
            channel.flags.insert(ChannelFlags::CREATOR);
            s.upsert_channel(channel, PeerUpdateFlags::FULL_INFO);
        });
        rpc.refuse_with(Some("CHANNEL_TOO_LARGE"));
        rpc.set_handler(move |ctor, _| match ctor {
            tl_fns::channels::DeleteChannel::CONSTRUCTOR_ID if !refused => {
                let nothing = tl_types::Updates {
                    updates: Vec::new(),
                    users: Vec::new(),
                    chats: Vec::new(),
                    date: 1,
                    seq: 0,
                };
                Some(tl_enums::Updates::Updates(nothing).to_bytes())
            }
            tl_fns::messages::DeleteHistory::CONSTRUCTOR_ID => {
                let affected = tl_types::messages::AffectedHistory {
                    pts: 1,
                    pts_count: 0,
                    offset: 0,
                };
                Some(tl_enums::messages::AffectedHistory::AffectedHistory(affected).to_bytes())
            }
            _ => None,
        });
        live.delete_chat(peer, true).unwrap();
        type Clear = tl_fns::messages::DeleteHistory;
        if refused {
            assert!(live.wait_chat_actions(Duration::from_secs(10)));
            assert!(rpc.calls::<Clear>().is_empty(), "deleted for everyone");
        } else {
            wait_for("the old group is cleared", || {
                !rpc.calls::<Clear>().is_empty()
            });
            let old_one = rpc.calls::<Clear>().remove(0);
            assert!(is_old(&old_one.peer) && old_one.revoke);
        }
    }
}

fn into_forum(live: &LiveSession) {
    live.write_session(|s| {
        let mut channel = s.channel(tg_data::ChannelId(GROUP_ID)).unwrap().clone();
        channel.flags.insert(ChannelFlags::FORUM);
        s.upsert_channel(channel, PeerUpdateFlags::FULL_INFO);
    });
}

/// `ApiWrap::deleteHistory` asks for `migrateFrom`, topics or not: when they are switched off the
/// messages would be back.
#[test]
fn clearing_a_forum_clears_the_group_it_was() {
    use tg_app_core::dialogs::backend::DialogsBackend;
    let (rpc, mut live, peer) = loaded();
    into_forum(&live);
    live.clear_history_for(peer, false).unwrap();
    assert!(live.wait_chat_actions(Duration::from_secs(10)));
    let old_one = rpc.calls::<tl_fns::messages::DeleteHistory>();
    assert_eq!(old_one.len(), 1);
    assert!(is_old(&old_one[0].peer));
}

/// The view knows an edit by the ids it asked with: under those of the old group its answer meets
/// nothing, and the box of a caption never closes.
#[test]
fn the_answer_to_an_edit_names_the_message_as_the_view_does() {
    use tg_app_core::core_types::dto::edit_caption::EditMediaCaptionRequest;
    let (_rpc, mut live, peer) = loaded();
    let text = tg_text::TextWithEntities::simple("changed");
    live.begin_edit_message(peer, old(3), text.clone()).unwrap();
    let mut answers = Vec::new();
    wait_for("the answer to the text", || {
        answers.extend(live.take_finished_submits());
        !answers.is_empty()
    });
    let caption = EditMediaCaptionRequest {
        caption: text,
        invert_media: false,
        spoiler: false,
        replacement_media: None,
    };
    live.edit_message_media(peer, old(2), caption).unwrap();
    wait_for("the answer to the caption", || {
        answers.extend(live.take_finished_submits());
        answers.len() > 1
    });
    let named: Vec<(PeerId, MsgId)> = answers.iter().map(|a| (a.peer_id, a.msg_id)).collect();
    assert_eq!(named, [(peer, old(3)), (peer, old(2))]);
}

/// A forward bar kept over a restart names old messages of a group that was not opened yet, and
/// nothing says yet where the group came from. The messages are not left out without a word.
#[test]
fn a_kept_forward_of_old_messages_is_not_lost() {
    use tg_app_core::history::pending_sends::ForwardDraft;
    let (rpc, mut live, peer) = setup(5, false);
    let to = PeerId(DataPeerId::from_user(tg_data::UserId(PEER_ID as u64)).0);
    let draft = ForwardDraft {
        from_peer: peer,
        msg_ids: vec![old(2), MsgId(3)],
        options: Default::default(),
    };
    live.save_forward_draft(to, Some(draft.clone()));
    assert_eq!(live.take_forward_draft(to), Some(draft.clone()));
    wait_for("the question where the group came from", || {
        !rpc.calls::<tl_fns::channels::GetFullChannel>().is_empty()
    });
    let sent = live.forward_messages(peer, &draft.msg_ids, to);
    assert!(sent.is_err(), "a part of the messages was left out");
    link(&live);
    live.forward_messages(peer, &draft.msg_ids, to).unwrap();
    wait_for("both requests", || {
        rpc.calls::<tl_fns::messages::ForwardMessages>().len() == 2
    });
}

/// Topics are switched on, or the person leaves, while old messages are on screen: the view does
/// not get the messages of the supergroup once more above them.
#[test]
fn a_view_whose_older_part_is_gone_gets_no_message_twice() {
    for change in [ChannelFlags::FORUM, ChannelFlags::LEFT] {
        let (_rpc, live, peer) = loaded();
        live.write_session(|s| {
            let mut channel = s.channel(tg_data::ChannelId(GROUP_ID)).unwrap().clone();
            channel.flags.insert(change);
            s.upsert_channel(channel, PeerUpdateFlags::FULL_INFO);
        });
        assert_eq!(live.old_part(peer), None);
        let above = ready(|| live.try_load_slice_before(peer, old(120), 40));
        assert_eq!(texts(&above), [""; 0]);
        assert!(above.loaded_at_top);
        let above =
            crate::window_waits::in_background(|| live.load_slice_before(peer, old(120), 40));
        assert_eq!(texts(&above), [""; 0]);
        let below = ready(|| live.try_load_slice_after(peer, old(149), 40));
        assert_eq!(texts(&below), ["new 2", "new 3", "new 4", "new 5"]);
        assert!(below.loaded_at_bottom);
    }
}

fn history_of_old(rpc: &FakeRpcClient) -> usize {
    let asked = rpc.calls::<tl_fns::messages::GetHistory>();
    asked.iter().filter(|r| is_old(&r.peer)).count()
}

/// The first page of the old group did not come: it is asked for again like any older page.
#[test]
fn an_old_group_that_did_not_answer_is_asked_again() {
    let (rpc, live, peer) = setup(3, true);
    rpc.set_handler(|ctor, bytes| {
        let req = tl_fns::messages::GetHistory::from_bytes(bytes).ok()?;
        (ctor == tl_fns::messages::GetHistory::CONSTRUCTOR_ID && !is_old(&req.peer))
            .then(|| serve_history(3, bytes))?
    });
    let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    assert_eq!(texts(&open), ["new 2", "new 3"]);
    wait_for("the lost request", || history_of_old(&rpc) == 1);
    let first = open.messages[0].id;
    let lost = ready(|| live.try_load_slice_before(peer, first, 40));
    assert!(lost.messages.is_empty() && !lost.loaded_at_top);

    rpc.set_handler(|_, bytes| serve_history(3, bytes));
    wait_for("the older messages", || {
        let page = live.try_load_slice_before(peer, first, 40).ready();
        page.is_some_and(|page| !page.messages.is_empty())
    });
}

/// Someone who was removed from the old group: the chat ends above the supergroup and nobody asks
/// for ever.
#[test]
fn an_old_group_the_server_does_not_give_is_the_end() {
    let (rpc, live, peer) = setup(3, true);
    rpc.set_handler(|_, bytes| {
        let req = tl_fns::messages::GetHistory::from_bytes(bytes).ok()?;
        (!is_old(&req.peer)).then(|| serve_history(3, bytes))?
    });
    rpc.refuse_with(Some("CHAT_ID_INVALID"));
    let open = ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    let first = open.messages[0].id;
    let above = ready(|| live.try_load_slice_before(peer, first, 40));
    assert!(above.messages.is_empty());
    assert!(above.loaded_at_top, "the list goes on loading");
    std::thread::sleep(Duration::from_millis(2_200));
    let again = ready(|| live.try_load_slice_before(peer, first, 40));
    assert!(again.loaded_at_top);
    assert_eq!(history_of_old(&rpc), 1);
}

/// The refusal comes between the look at the old group and the look at its messages.
#[test]
fn a_refusal_while_the_page_is_put_together_is_the_end() {
    let (rpc, live, peer) = setup(3, true);
    rpc.set_handler(|_, bytes| {
        let req = tl_fns::messages::GetHistory::from_bytes(bytes).ok()?;
        (!is_old(&req.peer)).then(|| serve_history(3, bytes))?
    });
    rpc.refuse_with(Some("CHAT_ID_INVALID"));
    let from = live.old_part(peer).expect("the old group");
    ready(|| live.try_load_slice_around(peer, MsgId::SHOW_AT_END, 60, 40));
    wait_for("the refusal", || live.old_part(peer).is_none());
    let mut page = HistorySlice {
        loaded_at_top: true,
        ..HistorySlice::default()
    };
    assert!(live.join_messages_of(peer, from, &mut page, 40));
    assert!(page.loaded_at_top, "the list goes on loading");
}

/// To save memory a chat that is not open can keep its last message alone; that of the old group
/// is the notice nobody sees.
#[test]
fn an_old_group_with_only_the_notice_loaded_goes_on_above_it() {
    let (_rpc, live, peer) = loaded();
    live.write_session(|s| {
        // The chat is closed; it is the one that was used last.
        s.set_history_open(group(), true);
        s.set_history_open(group(), false);
        s.set_message_budget(Some(0));
        s.set_message_budget(None);
    });
    let left = live.read_session(|s| s.history_page_newest(old_group(), 100).messages.len());
    assert_eq!(left, 1, "only the notice");
    let first = MsgId(2);
    let above = ready(|| live.try_load_slice_before(peer, first, 40));
    assert_eq!(above.messages.last().map(|m| m.id), Some(old(149)));
}

/// The view gets one number and one mark for both groups. A new message in the supergroup does not
/// make the old ones read, and the number goes down while the old ones are read.
#[test]
fn the_unread_number_of_the_view_is_of_both_groups() {
    let (_rpc, mut live, peer) = loaded();
    live.write_session(|s| {
        let h = s.ensure_history(old_group());
        h.unread_count = Some(20);
        h.inbox_read_before = Some(DataMsgId(131));
    });
    let _ = live.drain_history_updates(peer);
    let unread = |live: &mut LiveSession| {
        let mut told = None;
        wait_for("the unread number", || {
            for update in live.drain_history_updates(peer) {
                if let HistoryLiveUpdate::UnreadChanged {
                    unread_count,
                    inbox_read_till,
                } = update
                {
                    told = Some((unread_count, inbox_read_till));
                }
            }
            told.is_some()
        });
        told.unwrap()
    };
    live.write_session(|s| {
        s.mark_inbox_read(group(), DataMsgId(4), Some(1));
    });
    let (count, till) = unread(&mut live);
    assert_eq!(count, 21);
    assert_eq!(till, MsgId(0), "old messages are still unread");

    live.write_session(|s| s.mark_inbox_read(old_group(), DataMsgId(150), Some(0)));
    assert_eq!(unread(&mut live), (1, MsgId(4)));
}

/// "Mark as read" in the list of chats, for a group that was not opened yet
/// (`Menu::MarkAsRead` reads both).
#[test]
fn marking_a_chat_as_read_reads_the_old_group_too() {
    use tg_app_core::dialogs::backend::DialogsBackend;
    let (rpc, mut live, peer) = setup(3, true);
    live.write_session(|s| {
        let h = s.ensure_history(old_group());
        h.unread_count = Some(20);
        h.inbox_read_before = Some(DataMsgId(131));
        h.top_message_id = Some(DataMsgId(150));
    });
    live.mark_dialog_read(peer);
    wait_for("messages.readHistory", || {
        !rpc.calls::<tl_fns::messages::ReadHistory>().is_empty()
    });
}

#[test]
fn the_translate_window_asks_for_the_message_of_the_old_group() {
    use tg_app_core::core_types::dto::compose_ai::ComposeAiBackend;
    let (rpc, mut live, peer) = loaded();
    let text = tg_text::TextWithEntities::simple("old 5");
    crate::window_waits::in_background(|| {
        let _ = live.translate_text_modal(Some(peer), Some(old(5)), &text, "uk", None);
    });
    let asked = rpc.calls::<tl_fns::messages::TranslateText>().remove(0);
    assert!(asked.peer.as_ref().is_some_and(is_old));
    assert_eq!(asked.id, Some(vec![5]));
}

fn quote(text: &str) -> tg_app_core::history::sections_model::ReplyQuote {
    tg_app_core::history::sections_model::ReplyQuote {
        text: text.to_owned(),
        entities: Vec::new(),
        offset_utf16: 0,
    }
}

/// An answer with a quote to message 5 of the old group, as the field of the supergroup sends it.
fn answer_to_old(text: &str) -> tg_app_core::history::backend::SendMessageExtended {
    tg_app_core::history::backend::SendMessageExtended {
        text: tg_text::TextWithEntities::simple(text),
        reply_to: Some(old(5)),
        reply_quote: Some(quote("old")),
        ..Default::default()
    }
}

/// `ReplyToForMTP`: the message is sent to the supergroup and names the old group with the id the
/// message has there. In the view the answer points at the message it shows.
#[test]
fn an_answer_to_an_old_message_names_the_old_group() {
    let (rpc, mut live, peer) = loaded();
    rpc.hold();
    let shown = crate::window_waits::while_drawing(|| {
        live.send_message_extended(peer, answer_to_old("yes"))
    });
    let shown = shown.expect("a pending message");
    let reply = shown.reply.as_ref().expect("the answer shows its reply");
    assert_eq!(reply.reply_to_msg_id, old(5), "a click jumps to it");
    let slice = ready(|| live.try_load_slice_around(peer, shown.id, 5, 5));
    let again = slice.messages.iter().find(|m| m.id == shown.id).unwrap();
    assert_eq!(again.reply.as_ref().unwrap().reply_to_msg_id, old(5));
    wait_for("the request", || {
        !rpc.calls::<tl_fns::messages::SendMessage>().is_empty()
    });
    let sent = rpc.calls::<tl_fns::messages::SendMessage>().remove(0);
    assert!(
        matches!(&sent.peer, tl_enums::InputPeer::Channel(c) if c.channel_id == GROUP_ID as i64)
    );
    let Some(tl_enums::InputReplyTo::Message(to)) = sent.reply_to else {
        panic!("{:?}", sent.reply_to);
    };
    assert_eq!(to.reply_to_msg_id, 5);
    assert!(to.reply_to_peer_id.as_ref().is_some_and(is_old));
    assert_eq!(to.quote_text.as_deref(), Some("old"));
    rpc.answer();
}

/// A message of the supergroup is answered as before: its number alone could be of both.
#[test]
fn an_answer_to_a_new_message_names_no_other_group() {
    let (rpc, mut live, peer) = loaded();
    let answer = tg_app_core::history::backend::SendMessageExtended {
        reply_to: Some(MsgId(5)),
        ..answer_to_old("yes")
    };
    live.send_message_extended(peer, answer).expect("sent");
    wait_for("the request", || {
        !rpc.calls::<tl_fns::messages::SendMessage>().is_empty()
    });
    let sent = rpc.calls::<tl_fns::messages::SendMessage>().remove(0);
    let Some(tl_enums::InputReplyTo::Message(to)) = sent.reply_to else {
        panic!("{:?}", sent.reply_to);
    };
    assert_eq!((to.reply_to_msg_id, to.reply_to_peer_id), (5, None));
}

/// The text of a refused answer comes back with what it answers.
#[test]
fn a_refused_answer_to_an_old_message_is_the_draft_again() {
    use tg_app_core::history::sections_model::ThreadKey;
    let (rpc, mut live, peer) = loaded();
    rpc.set_handler(|_, _| None);
    live.send_message_extended(peer, answer_to_old("refused"))
        .expect("pending");
    let other = PeerId(DataPeerId::from_user(tg_data::UserId(PEER_ID as u64)).0);
    let thread = ThreadKey::Main(peer);
    wait_for("the draft", || {
        let _ = live.drain_history_updates(other);
        live.load_rich_draft(thread).is_some()
    });
    let draft = live.load_rich_draft(thread).expect("draft");
    assert_eq!(draft.text.text, "refused");
    assert_eq!(draft.reply_to, Some(old(5)));
    assert_eq!(draft.reply_quote.map(|q| q.text).as_deref(), Some("old"));
}

/// The draft with an answer to an old message is the same in the view, on the server and after a
/// restart, also while the session does not know yet what the group was before.
#[test]
fn a_draft_that_answers_an_old_message_keeps_it() {
    use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
    use tg_app_core::history::sections_model::ThreadKey;
    let (rpc, mut live, peer) = loaded();
    let thread = ThreadKey::Main(peer);
    let draft = RichThreadDraft {
        text: tg_text::TextWithEntities::simple("half"),
        reply_to: Some(old(5)),
        reply_quote: Some(quote("old")),
        ..RichThreadDraft::default()
    };
    crate::window_waits::while_drawing(|| live.save_rich_draft(thread, Some(draft.clone())));
    assert_eq!(live.load_rich_draft(thread), Some(draft.clone()));
    wait_for("the draft on the server", || {
        !rpc.calls::<tl_fns::messages::SaveDraft>().is_empty()
    });
    let saved = rpc.calls::<tl_fns::messages::SaveDraft>().remove(0);
    let Some(tl_enums::InputReplyTo::Message(to)) = saved.reply_to else {
        panic!("{:?}", saved.reply_to);
    };
    assert_eq!(to.reply_to_msg_id, 5);
    assert!(to.reply_to_peer_id.as_ref().is_some_and(is_old));

    // What the server gives another device.
    let kept = live.read_session(|s| {
        let history = s.history(group()).expect("the chat");
        history
            .draft(tg_data::DraftKey::cloud(DataMsgId(0), DataPeerId(0)))
            .or_else(|| history.draft(tg_data::DraftKey::local(DataMsgId(0), DataPeerId(0))))
            .cloned()
    });
    let kept = kept.expect("the draft");
    let reply = kept.reply.as_ref().expect("the reply");
    assert_eq!(reply.reply_to_peer_id, Some(old_group()));
    assert_eq!(reply.reply_to_msg_id, Some(DataMsgId(5)));
    let (_rpc, unlinked, _) = setup(5, false);
    let shown = unlinked.read_session(|s| crate::old_part::answered_in_view(s, group(), reply));
    assert_eq!(shown, Some(old(5)));
}

/// An Article answers an old message like a text does, before and after the server has it.
#[test]
fn an_article_that_answers_an_old_message_names_the_old_group() {
    use tg_iv::editor::EditorState;
    use tg_iv::rich_page::{
        InMemoryMediaResolver, RichBlock, RichMessageLimits, RichPage, SerializeRichMessageMode,
    };
    let page = RichPage {
        blocks: vec![RichBlock::paragraph("A long answer")],
        ..RichPage::default()
    };
    let editor = EditorState::from_rich_page(page.clone(), RichMessageLimits::default());
    let resolver = InMemoryMediaResolver::default();
    let input = editor.to_input_rich_message(SerializeRichMessageMode::FinalSubmit, &resolver);
    let input = input.value.expect("an article");
    let (rpc, mut live, peer) = loaded();
    let shown = crate::window_waits::while_drawing(|| {
        live.send_rich_message(peer, input, page, Some(old(5)), false)
    });
    let shown = shown.expect("a pending article");
    assert_eq!(shown.reply.expect("the reply").reply_to_msg_id, old(5));
    wait_for("the request", || {
        !rpc.calls::<tl_fns::messages::SendMessage>().is_empty()
    });
    let sent = rpc.calls::<tl_fns::messages::SendMessage>().remove(0);
    assert!(sent.rich_message.is_some());
    let Some(tl_enums::InputReplyTo::Message(to)) = sent.reply_to else {
        panic!("{:?}", sent.reply_to);
    };
    assert_eq!(to.reply_to_msg_id, 5);
    assert!(to.reply_to_peer_id.as_ref().is_some_and(is_old));
}

/// A file shows its answer to an old message, with the quote, already while it goes up.
#[test]
fn a_file_that_goes_up_shows_which_old_message_it_answers() {
    use tg_app_core::history::backend::{HistoryMedia, SendMessageExtended, VoiceAttachment};
    let (rpc, mut live, peer) = loaded();
    rpc.hold();
    let voice = SendMessageExtended {
        media: Some(HistoryMedia::Voice(VoiceAttachment {
            duration_secs: 1,
            waveform_5bit: vec![1],
            size_bytes: 8,
            is_unread: false,
            transcription: None,
        })),
        voice_ogg: Some(b"OggS1234".to_vec()),
        ..answer_to_old("")
    };
    let shown = live.send_message_extended(peer, voice).expect("pending");
    let header = shown.reply.expect("the reply");
    assert_eq!(header.reply_to_msg_id, old(5));
    assert_eq!(header.quote_text.as_deref(), Some("old"));
    let reply = live.read_session(|s| {
        let id = tg_data::FullMsgId::new(group(), crate::convert::to_data_msg(shown.id));
        s.message(id).and_then(|m| m.reply_to.clone())
    });
    let reply = reply.expect("the reply");
    assert_eq!(reply.reply_to_peer_id, Some(old_group()));
    assert_eq!(reply.reply_to_msg_id, Some(DataMsgId(5)));
    rpc.answer();
}

/// The button of a bot's keyboard from the time of the old group: the view answers the message
/// with the keyboard, which is in the old group.
#[test]
fn a_reply_button_of_the_old_group_answers_its_message_there() {
    use tg_bots::callback::{BotButtonAction, ButtonActivationContext, activate_button};
    let (rpc, mut live, peer) = loaded();
    let context = ButtonActivationContext {
        item_id: tg_bots::stand_in::FullMsgId {
            peer: tg_bots::stand_in::PeerId(peer.0),
            msg: tg_bots::stand_in::MsgId(old(5).0),
        },
        topic_root_id: None,
        bot_id: None,
        bot_verified: false,
        bot_inline_return_to: None,
        is_regular: true,
        ephemeral_id: None,
        request_in_flight: false,
    };
    let button = tg_bots::markup::MarkupButton::new("Yes", tg_bots::markup::ButtonKind::Default);
    let BotButtonAction::SendCommand {
        command, reply_to, ..
    } = activate_button(&button, &context)
    else {
        panic!("a text is sent");
    };
    let request = tg_app_core::history::backend::SendMessageExtended {
        text: tg_text::TextWithEntities::simple(command),
        reply_to: reply_to.map(|id| MsgId(id.msg.0)),
        ..Default::default()
    };
    live.send_message_extended(peer, request).expect("sent");
    wait_for("the request", || {
        !rpc.calls::<tl_fns::messages::SendMessage>().is_empty()
    });
    let sent = rpc.calls::<tl_fns::messages::SendMessage>().remove(0);
    let Some(tl_enums::InputReplyTo::Message(to)) = sent.reply_to else {
        panic!("{:?}", sent.reply_to);
    };
    assert_eq!(to.reply_to_msg_id, 5);
    assert!(to.reply_to_peer_id.as_ref().is_some_and(is_old));
}

/// The quote goes out as it was chosen: with its bold words, and with its place in a message that
/// says the same twice (`ReplyToForMTP`: `quote_entities`, `quote_offset`). It comes back so too.
#[test]
fn a_quote_keeps_its_formatting_and_its_place() {
    use tg_app_core::history::backend::{HistoryMedia, SendMessageExtended};
    use tg_app_core::history::sections_model::{ContactAttachment, ReplyQuote, ThreadKey};
    let quoted = ReplyQuote {
        text: "very bold".to_owned(),
        entities: vec![tg_text::EntityInText::new(tg_text::EntityType::Bold, 5, 4)],
        offset_utf16: 17,
    };
    let answer = |answered: MsgId| SendMessageExtended {
        text: tg_text::TextWithEntities::simple("yes"),
        reply_to: Some(answered),
        reply_quote: Some(quoted.clone()),
        ..SendMessageExtended::default()
    };
    for answered in [MsgId(5), old(5)] {
        let (rpc, mut live, peer) = loaded();
        live.send_message_extended(peer, answer(answered))
            .expect("a text");
        let file = SendMessageExtended {
            text: tg_text::TextWithEntities::default(),
            media: Some(HistoryMedia::Contact(ContactAttachment {
                phone_number: "100".to_owned(),
                first_name: "Test".to_owned(),
                last_name: String::new(),
                user_id: None,
            })),
            ..answer(answered)
        };
        live.send_message_extended(peer, file).expect("a contact");
        wait_for("the requests", || {
            !rpc.calls::<tl_fns::messages::SendMedia>().is_empty()
        });
        let text = rpc.calls::<tl_fns::messages::SendMessage>().remove(0);
        let media = rpc.calls::<tl_fns::messages::SendMedia>().remove(0);
        for reply in [text.reply_to, media.reply_to] {
            let Some(tl_enums::InputReplyTo::Message(to)) = reply else {
                panic!("{reply:?}");
            };
            assert_eq!(to.quote_text.as_deref(), Some("very bold"));
            assert_eq!(to.quote_offset, Some(17), "the place of the quote");
            let [tl_enums::MessageEntity::Bold(bold)] =
                &to.quote_entities.expect("the formatting")[..]
            else {
                panic!("one bold part");
            };
            assert_eq!((bold.offset, bold.length), (5, 4));
        }
    }

    let (rpc, mut live, peer) = loaded();
    rpc.set_handler(|_, _| None);
    live.send_message_extended(peer, answer(MsgId(5)))
        .expect("pending");
    let elsewhere = PeerId(DataPeerId::from_user(tg_data::UserId(PEER_ID as u64)).0);
    let thread = ThreadKey::Main(peer);
    wait_for("the draft", || {
        let _ = live.drain_history_updates(elsewhere);
        live.load_rich_draft(thread).is_some()
    });
    let draft = live.load_rich_draft(thread).expect("draft");
    assert_eq!(draft.reply_quote, Some(quoted));
}

/// Files go out with the same reply.
#[test]
fn a_file_that_answers_an_old_message_names_the_old_group() {
    let (rpc, mut live, peer) = loaded();
    let answer = tg_app_core::history::backend::SendMessageExtended {
        media: Some(tg_app_core::history::backend::HistoryMedia::Contact(
            tg_app_core::history::sections_model::ContactAttachment {
                phone_number: "100".to_owned(),
                first_name: "Test".to_owned(),
                last_name: String::new(),
                user_id: None,
            },
        )),
        ..answer_to_old("")
    };
    crate::window_waits::while_drawing(|| live.send_message_extended(peer, answer)).expect("sent");
    wait_for("the request", || {
        !rpc.calls::<tl_fns::messages::SendMedia>().is_empty()
    });
    let sent = rpc.calls::<tl_fns::messages::SendMedia>().remove(0);
    let Some(tl_enums::InputReplyTo::Message(to)) = sent.reply_to else {
        panic!("{:?}", sent.reply_to);
    };
    assert_eq!(to.reply_to_msg_id, 5);
    assert!(to.reply_to_peer_id.as_ref().is_some_and(is_old));
}

/// The days of the supergroup are here and those of the old group are not: the calendar goes on
/// waiting, or it would never ask for them again.
#[test]
fn the_calendar_waits_for_the_days_of_the_old_group() {
    use tg_app_core::history::backend::ListState;
    let (rpc, live, peer) = setup(5, true);
    crate::window_waits::in_background(|| {
        let filter = crate::search_and_info::SharedMediaFilter::Empty;
        live.get_search_results_calendar(peer, filter, 2023, 11)
            .expect("the days of the supergroup");
    });
    rpc.hold();
    let read = || {
        crate::window_waits::while_drawing(|| {
            let days = live.search_results_calendar(peer, 2023, 11);
            (days, live.calendar_state(peer, 2023, 11))
        })
    };
    let (days, state) = read();
    assert!(days.is_err(), "{days:?}");
    assert_eq!(state, ListState::Loading);
    rpc.answer();
    assert!(live.wait_for_lists(Duration::from_secs(20)));
    let (days, state) = read();
    assert_eq!(days.expect("the days of both").len(), 2);
    assert_eq!(state, ListState::Ready);
}
