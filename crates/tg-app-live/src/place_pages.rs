//! The messages of a topic, of comments, of one chat in Saved Messages and of the direct messages
//! of a channel, in pages and without waiting (`Data::RepliesList`, `Data::SavedSublist`).
//!
//! [`LiveHistorySectionsState`] keeps the messages of each place that was opened. What is loaded
//! without a gap is a list of intervals of message numbers; a page never crosses a gap. An
//! interval that reaches the newest message has no upper end, so new messages belong to it.
//! Messages are read from the session when a page is taken: reactions, views, edits and pins show
//! without a request of their own.

use std::collections::VecDeque;
use std::time::Instant;

use super::*;
use crate::list_loads::retry_after;
use tg_app_core::history::backend::{HistorySlice, Loadable, ServiceAction as UiServiceAction};
use tg_app_core::history::places::{HeldRange, PageAt, comments_divider, held_of, page_of};

/// Most messages of a place that stay when nothing shows it any more.
const KEPT_WHEN_CLOSED: usize = 2 * SECTION_HISTORY_LIMIT as usize;
const NEWEST: i32 = i32::MAX;

/// Message numbers known without a gap: from (0: from the first message on) and to ([`NEWEST`]:
/// up to whatever comes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Interval {
    from: i32,
    to: i32,
}

/// The loaded intervals of a place, in order and apart from each other.
#[derive(Debug, Default)]
struct Intervals(Vec<Interval>);

impl Intervals {
    fn add(&mut self, new: Interval) {
        let mut joined = new;
        self.0.retain(|old| {
            let apart = old.to < joined.from || old.from > joined.to;
            if !apart {
                joined.from = joined.from.min(old.from);
                joined.to = joined.to.max(old.to);
            }
            apart
        });
        self.0.push(joined);
        self.0.sort_unstable_by_key(|i| i.from);
    }

    fn around(&self, id: i32) -> Option<Interval> {
        self.0.iter().copied().find(|i| i.from <= id && id <= i.to)
    }

    fn newest(&self) -> Option<Interval> {
        self.around(NEWEST)
    }
}

#[derive(Debug, Clone, Copy)]
enum Request {
    InFlight,
    /// Answered, and not looked at since; after so many failures.
    Done(u32),
    /// Refused at that moment, so many times in a row.
    Failed(Instant, u32),
}

/// What is loaded and asked for, by place.
#[derive(Debug, Default)]
pub(super) struct PlacePages {
    loaded: HashMap<ThreadKey, Intervals>,
    requests: HashMap<(SendPlace, PageAt), Request>,
    /// How many messages of a place are not here.
    not_loaded: HashMap<ThreadKey, usize>,
    /// How many lists show a place.
    open: HashMap<SendPlace, usize>,
    /// The chat kept loaded for a place that is shown.
    keeps_loaded: HashMap<SendPlace, PeerId>,
    /// Direct messages of channels, by channel and person.
    pub(super) direct: HashMap<(PeerId, PeerId), Vec<HistoryMessage>>,
    /// Messages deleted while a page was on its way: the answer can still have them.
    gone: HashSet<(PeerId, MsgId)>,
    /// How far a place is read, while the server is told.
    reading: HashMap<ThreadKey, MsgId>,
    /// The last messages that came with an update of their own.
    heard: VecDeque<(PeerId, MsgId)>,
}

/// How many messages [`PlacePages::heard`] remembers.
const HEARD: usize = 512;

impl PlacePages {
    pub(super) fn hear(&mut self, peer: PeerId, id: MsgId) {
        let too_many = (self.heard.len() + 1).saturating_sub(HEARD);
        self.heard.drain(..too_many);
        self.heard.push_back((peer, id));
    }

    fn waits_for_a_page(&self) -> bool {
        let in_flight = |request: &Request| matches!(request, Request::InFlight);
        self.requests.values().any(in_flight)
    }
}

/// Takes the deleted `ids` of `peer` out of every place, and returns where they were
/// (`RepliesList::subscribeToUpdates`, `SavedSublist::subscribeToUpdates`: `itemRemoved`).
pub(super) fn forget_deleted(
    state: &mut LiveHistorySectionsState,
    peer: PeerId,
    ids: &HashSet<i32>,
) -> Vec<(ThreadKey, HistoryMessage)> {
    if state.pages.waits_for_a_page() {
        let gone = ids.iter().map(|&id| (peer, MsgId(id)));
        state.pages.gone.extend(gone);
    }
    let (mut taken, mut roots) = (Vec::new(), Vec::new());
    let mut take = |thread: ThreadKey, list: &mut Vec<HistoryMessage>| {
        let out = list.extract_if(.., |m| ids.contains(&m.id.0));
        taken.extend(out.map(|m| (thread, m)));
    };
    for (&(peer_id, topic_root_id), list) in &mut state.topic_messages {
        if peer_id == peer {
            let thread = ThreadKey::Topic {
                peer_id,
                topic_root_id,
            };
            take(thread, list);
        }
    }
    let saved = state.saved_sublist_messages.iter_mut();
    for (&(peer_id, sublist_peer_id), list) in saved.chain(&mut state.pages.direct) {
        if peer_id == peer {
            let thread = ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            };
            take(thread, list);
        }
    }
    for (&(peer_id, root_msg_id), meta) in &mut state.discussion_threads {
        if meta.discussion_peer_id == peer {
            let thread = ThreadKey::Replies {
                peer_id,
                root_msg_id,
            };
            take(thread, &mut meta.comments);
            // The post itself: nothing can be done to it any more (`ChatWidget::_repliesRoot`).
            let root = meta.discussion_root_msg_id;
            if ids.contains(&root.0)
                && let Some(post) = meta.root_post.take()
            {
                roots.push((thread, HistoryMessage { id: root, ..post }));
            }
        }
    }
    taken.append(&mut roots);
    taken
}

/// The topic or the comments `message` belongs to. In a forum what names no topic is in "General"
/// (`HistoryItem::topicRootId`), also an answer there.
pub(super) fn thread_root_of(session: &Session, message: &tg_data::Message) -> Option<MsgId> {
    let named = message
        .reply_to
        .as_ref()
        .and_then(|r| r.top_msg_id.or(r.reply_to_msg_id));
    if let Some(topic) = message.topic_root_id() {
        return Some(from_data_msg(topic));
    }
    // The notice about a new topic is its first message.
    if let MessageContent::Service(action) = &message.content
        && matches!(**action, tg_data::ServiceAction::TopicCreate { .. })
    {
        return Some(from_data_msg(message.id));
    }
    let in_forum = session
        .peer(message.peer_id)
        .and_then(tg_data::Peer::as_channel)
        .is_some_and(tg_data::Channel::is_forum);
    if in_forum {
        return Some(FORUM_GENERAL_TOPIC_ID);
    }
    named.map(from_data_msg)
}

/// A new message is in the session. The update that brought it reaches the places by itself
/// ([`apply_message_to_section_caches`]), but what `updates.getDifference` and
/// `updates.getChannelDifference` bring after a pause has no such update.
///
/// Returns `false` when nobody knows whose message it is, see [`message_unheard`].
pub(crate) async fn message_added(session: &Arc<RwLock<Session>>, id: DataFullMsgId) -> bool {
    let Some(state) = known_sections_state(session).filter(|_| id.msg.is_server()) else {
        return true;
    };
    let session = session.read().await;
    let (Some(message), Ok(mut guard)) = (session.message(id), state.lock()) else {
        return true;
    };
    let state = &mut *guard;
    let (peer, msg_id) = (from_data_peer(id.peer), from_data_msg(id.msg));
    if let Some(root) = thread_root_of(&session, message) {
        list_pages::topic_message(state, &session, message, root);
        let topic = state.topic_messages.get_mut(&(peer, root));
        let topic = topic.map(|list| (root, list));
        let comments = state
            .discussion_threads
            .iter_mut()
            .filter(|(_, m)| m.discussion_peer_id == peer && m.discussion_root_msg_id == root)
            .map(|(&(_, post), meta)| (post, &mut meta.comments));
        for (thread, list) in topic.into_iter().chain(comments) {
            if list.iter().all(|m| m.id != msg_id) {
                let mut shown = message_to_history_message(&session, message);
                shown.extra.thread_id = Some(thread);
                upsert_ordered_message(list, shown);
            }
        }
    }
    for meta in state.discussion_threads.values_mut() {
        let here = meta.comments.last().is_some_and(|m| m.id == msg_id);
        if meta.discussion_peer_id == peer && here {
            meta.max_id = meta.max_id.max(Some(msg_id));
        }
    }
    let has = |lists: &HashMap<(PeerId, PeerId), _>| lists.keys().any(|(p, _)| *p == peer);
    let of_a_person = has(&state.saved_sublist_messages)
        || has(&state.pages.direct)
        || state.saved_sublists_loaded.contains(&peer);
    !of_a_person || state.pages.heard.contains(&(peer, msg_id))
}

/// Some time after [`message_added`]: no update came with the message, and the session does not
/// keep to which chat of Saved Messages, or to whose direct messages, it belongs. The places of
/// `peer` ask the server for their end again.
pub(crate) fn message_unheard(session: &Arc<RwLock<Session>>, peer: PeerId, id: MsgId) -> bool {
    let Some(state) = known_sections_state(session) else {
        return false;
    };
    let Ok(mut state) = state.lock() else {
        return false;
    };
    let unheard = !state.pages.heard.contains(&(peer, id));
    if unheard {
        open_ends(&mut state, Some(peer));
        list_pages::restart(&mut state, ServerList::SavedChats(peer));
    }
    unheard
}

/// The end of the places of `peer` (of all chats: `None`) is not known any more: messages were
/// skipped (`RepliesList::applyDifferenceTooLong`).
pub(super) fn open_ends(state: &mut LiveHistorySectionsState, peer: Option<PeerId>) {
    let threads: Vec<ThreadKey> = state.pages.loaded.keys().copied().collect();
    for thread in threads {
        let lives_in = match thread {
            ThreadKey::Replies {
                peer_id,
                root_msg_id,
            } => state
                .discussion_threads
                .get(&(peer_id, root_msg_id))
                .map(|meta| meta.discussion_peer_id),
            thread => Some(thread.peer_id()),
        };
        if peer.is_some() && lives_in != peer {
            continue;
        }
        let newest = kept(state, thread).last().map(|m| m.id.0);
        if let Some(loaded) = state.pages.loaded.get_mut(&thread) {
            loaded.0.retain_mut(|interval| {
                if interval.to == NEWEST {
                    interval.to = newest.unwrap_or(0);
                }
                interval.to >= interval.from && interval.to > 0
            });
        }
    }
}

/// The server skipped messages of `peer` (of all chats: `None`).
pub(crate) fn messages_skipped(session: &Arc<RwLock<Session>>, peer: Option<PeerId>) {
    if let Some(state) = known_sections_state(session)
        && let Ok(mut state) = state.lock()
    {
        open_ends(&mut state, peer);
    }
}

/// Messages taken out of their places until the server agrees that they are deleted.
pub(crate) struct Hidden {
    state: Arc<Mutex<LiveHistorySectionsState>>,
    peer: PeerId,
    ids: HashSet<i32>,
    messages: Vec<(ThreadKey, HistoryMessage)>,
}

impl Hidden {
    /// The server refused: they are back where they were.
    pub(crate) fn bring_back(self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let (peer, ids) = (self.peer, self.ids);
        let gone = &mut state.pages.gone;
        gone.retain(|(p, id)| *p != peer || !ids.contains(&id.0));
        for (thread, message) in self.messages {
            if let ThreadKey::Replies {
                peer_id,
                root_msg_id,
            } = thread
                && let Some(meta) = state.discussion_threads.get_mut(&(peer_id, root_msg_id))
                && meta.discussion_root_msg_id == message.id
            {
                meta.root_post = Some(message);
                continue;
            }
            // Own chat or not: the list is there, or the place was let go of meanwhile.
            let own_chat = match thread {
                ThreadKey::SavedSublist {
                    peer_id,
                    sublist_peer_id,
                } if state
                    .saved_sublist_messages
                    .contains_key(&(peer_id, sublist_peer_id)) =>
                {
                    peer_id
                }
                _ => PeerId::ZERO,
            };
            if let Some(list) = kept_mut(&mut state, thread, own_chat) {
                upsert_ordered_message(list, message);
            }
        }
    }
}

/// The session has let go of a message: it was deleted, whoever said so.
pub(crate) fn message_deleted(
    session: &Arc<RwLock<Session>>,
    held: &Session,
    peer: PeerId,
    id: MsgId,
) {
    if id.0 > 0
        && let Some(state) = known_sections_state(session)
        && let Ok(mut state) = state.lock()
    {
        list_pages::topic_message_deleted(&mut state, held, peer, id);
        forget_deleted(&mut state, peer, &HashSet::from([id.0]));
    }
}

/// Where the messages of a thread live on the server.
#[derive(Debug, Clone, Copy)]
struct Source {
    peer: PeerId,
    /// The root for `messages.getReplies`.
    top: Option<MsgId>,
    /// The chat for `messages.getSavedHistory`.
    saved: Option<PeerId>,
}

/// The read state of a place.
#[derive(Debug, Clone, Copy, Default)]
struct ReadState {
    inbox_till: Option<MsgId>,
    outbox_till: Option<MsgId>,
    /// `None` when nobody knows how many are left after a part was read.
    unread: Option<i32>,
    /// The newest message of the place, as far as known.
    newest: Option<MsgId>,
}

impl ReadState {
    fn has_unread(&self) -> bool {
        self.unread.map_or_else(
            || self.newest.map(|id| id.0) > self.inbox_till.map(|id| id.0),
            |unread| unread > 0,
        )
    }
}

/// The messages kept for `thread`.
fn kept(state: &LiveHistorySectionsState, thread: ThreadKey) -> &[HistoryMessage] {
    let list = match thread {
        ThreadKey::Main(_) => None,
        ThreadKey::Topic {
            peer_id,
            topic_root_id,
        } => state.topic_messages.get(&(peer_id, topic_root_id)),
        ThreadKey::Replies {
            peer_id,
            root_msg_id,
        } => state
            .discussion_threads
            .get(&(peer_id, root_msg_id))
            .map(|meta| &meta.comments),
        ThreadKey::SavedSublist {
            peer_id,
            sublist_peer_id,
        } => {
            let key = (peer_id, sublist_peer_id);
            state
                .saved_sublist_messages
                .get(&key)
                .or_else(|| state.pages.direct.get(&key))
        }
    };
    list.map_or(&[], Vec::as_slice)
}

fn kept_mut(
    state: &mut LiveHistorySectionsState,
    thread: ThreadKey,
    own_chat: PeerId,
) -> Option<&mut Vec<HistoryMessage>> {
    match thread {
        ThreadKey::Main(_) => None,
        ThreadKey::Topic {
            peer_id,
            topic_root_id,
        } => Some(
            state
                .topic_messages
                .entry((peer_id, topic_root_id))
                .or_default(),
        ),
        ThreadKey::Replies {
            peer_id,
            root_msg_id,
        } => state
            .discussion_threads
            .get_mut(&(peer_id, root_msg_id))
            .map(|meta| &mut meta.comments),
        ThreadKey::SavedSublist {
            peer_id,
            sublist_peer_id,
        } => {
            let lists = if peer_id == own_chat {
                &mut state.saved_sublist_messages
            } else {
                &mut state.pages.direct
            };
            Some(lists.entry((peer_id, sublist_peer_id)).or_default())
        }
    }
}

/// How many messages of `thread` stay unread once it is read up to `till`: counted when its end is
/// loaded, else what was read meanwhile is taken off `before` (up to where it was read, and how
/// many were unread). `None` when neither is known (`ComputeUnreadCountLocally`).
pub(super) fn unread_after(
    state: &LiveHistorySectionsState,
    thread: ThreadKey,
    before: Option<(MsgId, i32)>,
    till: MsgId,
) -> Option<i32> {
    let interval = state.pages.loaded.get(&thread)?.around(till.0)?;
    let incoming = |from: i32, to: i32| {
        let part = within(kept(state, thread), Interval { from, to });
        i32::try_from(part.iter().filter(|m| !m.outgoing).count()).ok()
    };
    if interval.to == NEWEST {
        return incoming(till.0.saturating_add(1), NEWEST);
    }
    let (was, unread) = before.filter(|(was, _)| interval.from <= was.0 && was.0 <= till.0)?;
    let read = incoming(was.0.saturating_add(1), till.0)?;
    // Something after the loaded part is unread: nobody said that the end was reached.
    Some((unread - read).max(1))
}

/// A part of a place, and whether it is the first and the last of it.
#[derive(Debug, Default)]
struct Part {
    messages: Vec<HistoryMessage>,
    at_top: bool,
    at_bottom: bool,
}

/// The messages of `list`, in the order of the numbers, that `interval` covers.
fn within(list: &[HistoryMessage], interval: Interval) -> &[HistoryMessage] {
    let from = list.partition_point(|m| m.id.0 < interval.from);
    let to = list.partition_point(|m| m.id.0 <= interval.to);
    &list[from..to.max(from)]
}

/// Puts `messages` into `list`, which is in the order of the numbers.
fn merge(list: &mut Vec<HistoryMessage>, messages: Vec<HistoryMessage>) {
    let new: HashSet<MsgId> = messages.iter().map(|m| m.id).collect();
    list.retain(|m| !new.contains(&m.id));
    list.extend(messages);
    list.sort_by_key(|m| m.id.0);
}

fn total_of(resp: &tl_enums::messages::Messages) -> Option<i32> {
    match resp {
        tl_enums::messages::Messages::Messages(m) => i32::try_from(m.messages.len()).ok(),
        tl_enums::messages::Messages::Slice(m) => Some(m.count),
        tl_enums::messages::Messages::ChannelMessages(m) => Some(m.count),
        tl_enums::messages::Messages::NotModified(_) => None,
    }
}

impl LiveSession {
    /// [`unread_after`] for a topic, from what the session knows of it now.
    pub(crate) fn unread_in_topic_after(
        &self,
        peer: PeerId,
        root: MsgId,
        till: MsgId,
    ) -> Option<i32> {
        let thread = ThreadKey::Topic {
            peer_id: peer,
            topic_root_id: root,
        };
        let read = self.read_state_of(thread);
        let state = sections_state_for(self);
        let guard = state.lock().ok()?;
        unread_after(&guard, thread, read.inbox_till.zip(read.unread), till)
    }

    /// The person deleted `ids` of `peer`: they go from its places at once.
    pub(crate) fn hide_in_places(&self, peer: PeerId, ids: &[MsgId]) -> Hidden {
        let state = sections_state_for(self);
        let ids: HashSet<i32> = ids.iter().map(|id| id.0).collect();
        let messages = state
            .lock()
            .map(|mut guard| forget_deleted(&mut guard, peer, &ids))
            .unwrap_or_default();
        Hidden {
            state,
            peer,
            ids,
            messages,
        }
    }

    fn own_chat(&self) -> PeerId {
        read_session(self, |s| from_data_peer(s.self_peer_id()))
    }

    fn source_of(&self, thread: ThreadKey) -> Option<Source> {
        match thread {
            ThreadKey::Main(_) => None,
            ThreadKey::Topic {
                peer_id,
                topic_root_id,
            } => Some(Source {
                peer: peer_id,
                top: Some(topic_root_id),
                saved: None,
            }),
            ThreadKey::Replies {
                peer_id,
                root_msg_id,
            } => {
                let state = sections_state_for(self);
                let guard = state.lock().ok()?;
                let meta = guard.discussion_threads.get(&(peer_id, root_msg_id))?;
                Some(Source {
                    peer: meta.discussion_peer_id,
                    top: Some(meta.discussion_root_msg_id),
                    saved: None,
                })
            }
            ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            } => Some(Source {
                peer: peer_id,
                top: None,
                saved: Some(sublist_peer_id),
            }),
        }
    }

    /// See [`HistoryBackend::place_peer`](tg_app_core::history::backend::HistoryBackend::place_peer).
    pub(crate) fn place_peer_live(&self, place: SendPlace) -> Option<PeerId> {
        match place.thread {
            ThreadKey::Replies { .. } => self.source_of(place.thread).map(|s| s.peer),
            thread => Some(thread.peer_id()),
        }
    }

    /// Loads the page `at` of `thread` and waits for it (`RepliesList::loadAround`, `loadBefore`,
    /// `loadAfter`; the same requests with `messages.getSavedHistory` in `SavedSublist`).
    pub(super) fn fetch_place_page(&self, thread: ThreadKey, at: PageAt) -> Result<(), String> {
        let source = self
            .source_of(thread)
            .ok_or_else(|| "The comments are not known.".to_owned())?;
        let limit = SECTION_HISTORY_LIMIT;
        let (offset_id, add_offset) = match at {
            PageAt::Around(id) if id.0 <= 0 || id == MsgId::SHOW_AT_END => (0, 0),
            PageAt::Around(id) => (id.0, -limit / 2),
            PageAt::Before(id) => (id.0, 0),
            PageAt::After(id) => (id.0.saturating_add(1), -limit),
        };
        let input = |peer| input_peer(self, peer).ok_or_else(|| "Peer not found.".to_owned());
        let own_chat = self.own_chat();
        let state = sections_state_for(self);
        if let Ok(mut guard) = state.lock() {
            // From now on what arrives is kept: the answer may be older than it.
            let _ = kept_mut(&mut guard, thread, own_chat);
        }
        let resp = if let Some(top) = source.top {
            let peer = input(source.peer)?;
            invoke_rpc(
                self,
                tl_fns::messages::GetReplies {
                    peer,
                    msg_id: top.0,
                    offset_id,
                    offset_date: 0,
                    add_offset,
                    limit,
                    max_id: 0,
                    min_id: 0,
                    hash: 0,
                },
            )?
        } else {
            let parent_peer = if source.peer == own_chat {
                None
            } else {
                Some(input(source.peer)?)
            };
            invoke_rpc(
                self,
                tl_fns::messages::GetSavedHistory {
                    parent_peer,
                    peer: input(source.saved.unwrap_or(source.peer))?,
                    offset_id,
                    offset_date: 0,
                    add_offset,
                    limit,
                    max_id: 0,
                    min_id: 0,
                    hash: 0,
                },
            )?
        };
        let total = total_of(&resp);
        let (raw, chats, users, pts) = extract_messages_payload(resp);
        if let Some(pts) = pts
            && let Some(channel) = to_data_peer(source.peer).to_channel()
        {
            let _ = self.apply_channel_pts(channel, pts, 0);
        }
        let complete =
            total.is_some_and(|total| i32::try_from(raw.len()).is_ok_and(|n| n >= total));
        crate::layer233_extras::note_suggested_posts(self, source.peer, &raw);

        let outbox_till = match thread {
            ThreadKey::Replies { .. } => self.read_state_of(thread).outbox_till,
            _ => None,
        };
        let messages = write_session(self, |session| {
            apply_tl_users_and_chats(session, &users, &chats);
            let own = session.self_user_id();
            let gone = |id: MsgId| {
                let state = state.lock();
                state.is_ok_and(|s| s.pages.gone.contains(&(source.peer, id)))
            };
            raw.iter()
                .filter_map(|raw| message_from_tl(raw, own))
                .filter(|message| !gone(from_data_msg(message.id)))
                .map(|message| {
                    let mut shown = message_to_history_message(session, &message);
                    mark_thread(&mut shown, thread);
                    if let Some(till) = outbox_till.filter(|_| shown.outgoing) {
                        shown.is_read = shown.id.0 <= till.0;
                    }
                    session.insert_existing_message(message);
                    shown
                })
                .collect::<Vec<_>>()
        });
        // The page is as long as the server says, whatever of it was deleted meanwhile.
        let ids = || raw.iter().filter_map(tl_message_id);
        let (oldest, newest) = (ids().min(), ids().max());
        let interval = match (oldest, newest) {
            _ if complete => Interval {
                from: 0,
                to: NEWEST,
            },
            (Some(oldest), Some(newest)) => match at {
                PageAt::Around(_) if offset_id == 0 => Interval {
                    from: oldest,
                    to: NEWEST,
                },
                // The page has one side only when the place ends there.
                PageAt::Around(id) => Interval {
                    from: if oldest >= id.0 { 0 } else { oldest },
                    to: if newest <= id.0 { NEWEST } else { newest },
                },
                PageAt::Before(id) => Interval {
                    from: oldest,
                    to: id.0,
                },
                PageAt::After(id) => Interval {
                    from: id.0,
                    to: newest,
                },
            },
            // Nothing is there: this side of the place ends.
            _ => match at {
                PageAt::Around(_) => Interval {
                    from: 0,
                    to: NEWEST,
                },
                PageAt::Before(id) => Interval { from: 0, to: id.0 },
                PageAt::After(id) => Interval {
                    from: id.0,
                    to: NEWEST,
                },
            },
        };
        let mut guard = state.lock().map_err(|_| "lock poisoned".to_owned())?;
        if let Some(list) = kept_mut(&mut guard, thread, own_chat) {
            merge(list, messages);
        }
        guard.pages.loaded.entry(thread).or_default().add(interval);
        if let Some(total) = total.and_then(|total| usize::try_from(total).ok()) {
            let here = kept(&guard, thread).len();
            let away = total.saturating_sub(here);
            guard.pages.not_loaded.insert(thread, away);
        }
        // All of them are here (`ReconcileSkippedCounts`): no page above is left to ask for.
        let end = guard.pages.loaded.get(&thread).and_then(Intervals::newest);
        if let (Some(end), Some(total)) = (end, total) {
            let here = kept(&guard, thread)
                .iter()
                .filter(|m| m.id.0 >= end.from)
                .count();
            if i32::try_from(here).is_ok_and(|here| here >= total)
                && let Some(loaded) = guard.pages.loaded.get_mut(&thread)
            {
                loaded.add(Interval { from: 0, ..end });
            }
        }
        if let ThreadKey::SavedSublist {
            peer_id,
            sublist_peer_id,
        } = thread
            && let Some(total) = total.and_then(|total| u32::try_from(total).ok())
            && let Some(sub) = guard.saved_sublists.get_mut(&peer_id).and_then(|list| {
                list.iter_mut()
                    .find(|s| s.sublist_peer_id == sublist_peer_id)
            })
        {
            sub.message_count = total;
        }
        Ok(())
    }

    /// Everything a page needs that is not there yet, and waits for it.
    fn fetch_place(&self, place: SendPlace, at: PageAt) -> Result<(), String> {
        if place.scheduled {
            // Without a wait for a request that may be on its way: its answer can fail.
            return self
                .refresh_scheduled_messages(place.thread.peer_id(), now_unix_ms(), true)
                .map(|_| ());
        }
        if let ThreadKey::Replies {
            peer_id,
            root_msg_id,
        } = place.thread
            && self.source_of(place.thread).is_none()
        {
            self.load_discussion_meta(peer_id, root_msg_id)?;
            self.keep_loaded(place);
        }
        // Opened at the unread messages: which they are is known only now.
        let at = match at {
            PageAt::Around(MsgId::SHOW_AT_UNREAD) => PageAt::Around(self.opening_anchor(place)),
            at => at,
        };
        self.fetch_place_page(place.thread, at)
    }

    /// Where a place opened at its unread messages starts: the last message read, or the end.
    fn opening_anchor(&self, place: SendPlace) -> MsgId {
        let read = self.read_state_of(place.thread);
        match read.inbox_till {
            Some(till) if read.has_unread() && till.0 > 1 => till,
            // Never opened before: from the first message on.
            _ if read.has_unread() => MsgId(1),
            _ => MsgId::SHOW_AT_END,
        }
    }

    /// Whether the page `at` can be cut from what is loaded; asks for it otherwise.
    fn place_ready(&self, place: SendPlace, at: PageAt) -> Loadable<()> {
        if let ThreadKey::Topic {
            peer_id,
            topic_root_id,
        } = place.thread
        {
            self.topic_opened(peer_id, topic_root_id);
        }
        let state = sections_state_for(self);
        let opening = match at {
            PageAt::Around(MsgId::SHOW_AT_UNREAD) => self.opening_anchor(place),
            PageAt::Around(id) | PageAt::Before(id) | PageAt::After(id) => id,
        };
        let Ok(mut guard) = state.lock() else {
            return Loadable::Failed;
        };
        let known = if place.scheduled {
            guard.scheduled_loaded.contains(&place.thread.peer_id())
        } else {
            let anchor = if opening.0 <= 0 { NEWEST } else { opening.0 };
            guard
                .pages
                .loaded
                .get(&place.thread)
                .and_then(|loaded| loaded.around(anchor))
                .is_some_and(|interval| {
                    let more = |want: &dyn Fn(i32) -> bool| {
                        kept(&guard, place.thread).iter().any(|m| {
                            want(m.id.0) && interval.from <= m.id.0 && m.id.0 <= interval.to
                        })
                    };
                    match at {
                        PageAt::Around(_) => true,
                        PageAt::Before(id) => interval.from == 0 || more(&|m| m < id.0),
                        PageAt::After(id) => interval.to == NEWEST || more(&|m| m > id.0),
                    }
                })
        };
        let key = (place, at);
        match guard.pages.requests.get(&key).copied() {
            Some(Request::InFlight) => return Loadable::Loading,
            Some(Request::Failed(when, times)) if !known && when.elapsed() < retry_after(times) => {
                return Loadable::Failed;
            }
            Some(Request::Done(times)) if !known => {
                // The answer did not have it; do not ask in a circle.
                guard
                    .pages
                    .requests
                    .insert(key, Request::Failed(Instant::now(), times + 1));
                return Loadable::Failed;
            }
            Some(Request::Failed(..)) if !known => {}
            _ => {
                guard.pages.requests.remove(&key);
            }
        }
        if known {
            return Loadable::Ready(());
        }
        let failed = match guard.pages.requests.insert(key, Request::InFlight) {
            Some(Request::Failed(_, times)) => times,
            _ => 0,
        };
        drop(guard);
        let live = self.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            let result = live.fetch_place(place, at);
            let request = match result {
                Ok(()) => Request::Done(failed),
                Err(error) => {
                    debug!(?place, %error, "a page of a place was not loaded");
                    Request::Failed(Instant::now(), failed + 1)
                }
            };
            if let Ok(mut guard) = sections_state_for(&live).lock() {
                guard.pages.requests.insert(key, request);
                if !guard.pages.waits_for_a_page() {
                    guard.pages.gone.clear();
                }
            }
            live.bridge_state().notify_ui();
        });
        Loadable::Loading
    }

    fn read_state_of(&self, thread: ThreadKey) -> ReadState {
        match thread {
            ThreadKey::Main(_) => ReadState::default(),
            ThreadKey::Topic {
                peer_id,
                topic_root_id,
            } => read_session(self, |s| {
                s.forum(to_data_peer(peer_id))
                    .and_then(|forum| forum.topic(to_data_msg(topic_root_id)))
                    .map(|topic| ReadState {
                        inbox_till: Some(from_data_msg(topic.read_inbox_max_id)),
                        outbox_till: Some(from_data_msg(topic.read_outbox_max_id)),
                        unread: topic.unread_count,
                        newest: topic.top_message_id.map(from_data_msg),
                    })
                    .unwrap_or_default()
            }),
            ThreadKey::Replies {
                peer_id,
                root_msg_id,
            } => self
                .discussion_read_state(peer_id, root_msg_id)
                .map(|read| {
                    // What is read in the group is read in its comments
                    // (`RepliesList::computeInboxReadTillFull`, `computeOutboxReadTillFull`).
                    let group = to_data_peer(read.discussion_peer_id);
                    let (inbox, outbox) = read_session(self, |s| {
                        let channel = s.peer(group).and_then(tg_data::Peer::as_channel);
                        let joined = channel.is_some_and(|c| !c.is_forum() && c.am_in());
                        let history = s.history(group).filter(|_| joined);
                        history.map_or((None, None), |h| {
                            let till = |id| Some(from_data_msg(id)).filter(|id| id.0 > 0);
                            (till(h.inbox_read_till_id()), till(h.outbox_read_till_id()))
                        })
                    });
                    ReadState {
                        inbox_till: read.read_inbox_max_id.max(inbox),
                        outbox_till: read.read_outbox_max_id.max(outbox),
                        unread: Some(read.unread_count),
                        newest: read.max_id,
                    }
                })
                .unwrap_or_default(),
            ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            } => crate::layer233_extras::direct_read_state(self, peer_id, sublist_peer_id)
                .map(|(inbox, outbox, unread)| ReadState {
                    inbox_till: Some(inbox),
                    outbox_till: Some(outbox),
                    unread: Some(unread),
                    newest: None,
                })
                .unwrap_or_default(),
        }
    }

    /// Some of the loaded messages of `interval`, as they are now: those `choose` picks by their
    /// index. At the ends of the place the post above comments and what is still being sent come
    /// with them. Only what is picked is read from the session.
    fn messages_of(
        &self,
        thread: ThreadKey,
        interval: Interval,
        choose: impl FnOnce(&[HistoryMessage]) -> std::ops::Range<usize>,
    ) -> Part {
        let Some(source) = self.source_of(thread) else {
            return Part::default();
        };
        let state = sections_state_for(self);
        let (mut messages, root_post, any, at_top, at_bottom) = {
            let Ok(guard) = state.lock() else {
                return Part::default();
            };
            let here = within(kept(&guard, thread), interval);
            let chosen = choose(here);
            let (from, to) = (chosen.start.min(here.len()), chosen.end.min(here.len()));
            let root_post = match thread {
                ThreadKey::Replies {
                    peer_id,
                    root_msg_id,
                } => guard
                    .discussion_threads
                    .get(&(peer_id, root_msg_id))
                    .and_then(|meta| meta.root_post.clone()),
                _ => None,
            };
            (
                here[from..to.max(from)].to_vec(),
                root_post,
                !here.is_empty(),
                from == 0 && interval.from == 0,
                to == here.len() && interval.to == NEWEST,
            )
        };
        if at_top && let (Some(top), Some(post)) = (source.top, root_post) {
            // The copy of the post in the discussion group: actions are for this one.
            let root = HistoryMessage {
                id: top,
                peer_id: source.peer,
                ..post
            };
            let divider = comments_divider(&root, any);
            messages.splice(0..0, [root, divider]);
        }
        let outbox_till = self.read_state_of(thread).outbox_till;
        let peer = to_data_peer(source.peer);
        self.refresh_from_session(peer, &mut messages);
        for message in &mut messages {
            mark_thread(message, thread);
            if message.outgoing
                && let Some(till) = outbox_till.filter(|till| till.0 > 0)
            {
                message.is_read = message.id.0 <= till.0;
            }
            if source.top == Some(message.id) {
                // The post is not shown as a forward of itself (`isDiscussionPost`).
                message.forward = None;
                message.extra.replies_count = None;
            }
        }
        self.decorate_live_messages(source.peer, &mut messages);
        if at_bottom {
            self.append_pending_of_thread(thread, &mut messages);
        }
        Part {
            messages,
            at_top,
            at_bottom,
        }
    }

    fn with_read_state(
        &self,
        thread: ThreadKey,
        interval: Interval,
        mut slice: HistorySlice,
    ) -> HistorySlice {
        slice.total_count = self.count_of(thread);
        let read = self.read_state_of(thread);
        let till = match read.inbox_till {
            Some(till) if till.0 > 0 => till,
            _ if read.has_unread() => MsgId(0),
            _ => return slice,
        };
        let state = sections_state_for(self);
        let Ok(guard) = state.lock() else {
            return slice;
        };
        let here = within(kept(&guard, thread), interval);
        let after_read = here.partition_point(|m| m.id.0 <= till.0);
        let mut unread = here[after_read..].iter().filter(|m| !m.outgoing).peekable();
        // Not the first message of a part that starts later: older unread ones are missing.
        let from_the_first = interval.from <= till.0;
        slice.first_unread_id = unread.peek().map(|m| m.id).filter(|_| from_the_first);
        let here = unread.count() as u32;
        slice.unread_count = if interval.to == NEWEST && from_the_first {
            here
        } else {
            let at_least = here.max(u32::from(read.has_unread()));
            let known = read.unread.and_then(|unread| u32::try_from(unread).ok());
            known.unwrap_or(at_least)
        };
        slice
    }

    /// How many messages `thread` has, with the post and the line above comments.
    fn count_of(&self, thread: ThreadKey) -> usize {
        let above = if matches!(thread, ThreadKey::Replies { .. }) {
            2
        } else {
            0
        };
        let state = sections_state_for(self);
        state.lock().map_or(0, |guard| {
            let away = guard.pages.not_loaded.get(&thread).copied().unwrap_or(0);
            kept(&guard, thread).len() + away + above
        })
    }

    /// Whether all of a topic is loaded and is, but for its first message, one's own
    /// (`RepliesList::canDeleteMyTopic`).
    pub(crate) fn has_own_messages_only(&self, peer_id: PeerId, topic_root_id: MsgId) -> bool {
        /// `kMaxMessagesToDeleteMyTopic`.
        const MOST: usize = 10;
        let topic = ThreadKey::Topic {
            peer_id,
            topic_root_id,
        };
        let Some(interval) = self.interval_at(topic, MsgId::SHOW_AT_END) else {
            return false;
        };
        let part = self.messages_of(topic, interval, |here| 0..here.len().min(MOST + 2));
        let mut others = part.messages.iter().filter(|m| m.id != topic_root_id);
        part.at_top
            && part.at_bottom
            && others.clone().count() <= MOST
            && others.all(|m| m.outgoing)
    }

    fn interval_at(&self, thread: ThreadKey, id: MsgId) -> Option<Interval> {
        let state = sections_state_for(self);
        let guard = state.lock().ok()?;
        let loaded = guard.pages.loaded.get(&thread)?;
        if id.0 <= 0 || id == MsgId::SHOW_AT_END {
            loaded.newest()
        } else {
            loaded.around(id.0)
        }
    }

    /// See [`HistoryBackend::place_page`](tg_app_core::history::backend::HistoryBackend::place_page).
    pub(crate) fn place_page_live(
        &self,
        place: SendPlace,
        at: PageAt,
        before: usize,
        after: usize,
    ) -> Loadable<HistorySlice> {
        self.settle_section_sends();
        match self.place_ready(place, at) {
            Loadable::Ready(()) => {}
            Loadable::Loading => return Loadable::Loading,
            Loadable::Failed => return Loadable::Failed,
        }
        if place.scheduled {
            return tg_app_core::history::places::default_place_page(
                self, place, at, before, after,
            );
        }
        let at = match at {
            PageAt::Around(MsgId::SHOW_AT_UNREAD) => PageAt::Around(self.opening_anchor(place)),
            at => at,
        };
        let (PageAt::Around(id) | PageAt::Before(id) | PageAt::After(id)) = at;
        let Some(interval) = self.interval_at(place.thread, id) else {
            return Loadable::Failed;
        };
        let part = self.messages_of(place.thread, interval, |here| {
            // One more on each side: whether something is left there.
            let near = here.partition_point(|m| m.id.0 < id.0);
            match at {
                PageAt::Around(id) if id.0 <= 0 || id == MsgId::SHOW_AT_END => {
                    here.len().saturating_sub(before + after + 1)..here.len()
                }
                PageAt::Around(_) => near.saturating_sub(before + 1)..near + after + 2,
                PageAt::Before(_) => near.saturating_sub(before + 1)..near + 1,
                PageAt::After(_) => near..near + after + 2,
            }
        });
        let mut slice = page_of(&part.messages, at, before, after);
        slice.loaded_at_top &= part.at_top;
        slice.loaded_at_bottom &= part.at_bottom;
        Loadable::Ready(self.with_read_state(place.thread, interval, slice))
    }

    /// See [`HistoryBackend::place_now`](tg_app_core::history::backend::HistoryBackend::place_now).
    pub(crate) fn place_now_live(&self, place: SendPlace, held: HeldRange) -> Option<HistorySlice> {
        self.settle_section_sends();
        if place.scheduled {
            // Not before the first answer: asking would wait for it.
            let known = sections_state_for(self)
                .lock()
                .is_ok_and(|g| g.scheduled_loaded.contains(&place.thread.peer_id()));
            if !known {
                return None;
            }
            return tg_app_core::history::places::default_place_now(self, place, held);
        }
        let holds = |interval: &Interval| interval.from <= held.first.0;
        let end = self.interval_at(place.thread, held.last.unwrap_or(MsgId::SHOW_AT_END));
        // The end is not known any more: the list keeps its part, and asks for what is after it.
        let interval = end
            .filter(holds)
            .or_else(|| self.interval_at(place.thread, held.first))?;
        let part = self.messages_of(place.thread, interval, |here| {
            let from = here.partition_point(|m| m.id.0 < held.first.0);
            let to = held.last.map_or(here.len(), |last| {
                here.partition_point(|m| m.id.0 <= last.0)
            });
            from..to
        });
        let mut slice = held_of(&part.messages, held);
        slice.loaded_at_top &= part.at_top;
        slice.loaded_at_bottom &= part.at_bottom;
        Some(self.with_read_state(place.thread, interval, slice))
    }

    /// Lists that show a place keep its chat loaded; a place nobody shows keeps its newest
    /// messages only.
    pub(crate) fn set_place_open_live(&self, place: SendPlace, open: bool) {
        self.count_open_place(place, open);
        self.keep_loaded(place);
    }

    /// Keeps the chat of `place` loaded while it is shown; the chat of comments is known only once
    /// they were asked for.
    fn keep_loaded(&self, place: SendPlace) {
        let peer = self.place_peer_live(place);
        let state = sections_state_for(self);
        let change = {
            let Ok(mut guard) = state.lock() else {
                return;
            };
            let shown = guard.pages.open.contains_key(&place);
            match (shown, guard.pages.keeps_loaded.get(&place).copied(), peer) {
                (true, None, Some(peer)) => {
                    guard.pages.keeps_loaded.insert(place, peer);
                    Some((peer, true))
                }
                (false, Some(kept), _) => {
                    guard.pages.keeps_loaded.remove(&place);
                    Some((kept, false))
                }
                _ => None,
            }
        };
        if let Some((peer, open)) = change {
            self.count_open_history(peer, open);
        }
    }

    fn count_open_place(&self, place: SendPlace, open: bool) {
        let state = sections_state_for(self);
        let Ok(mut guard) = state.lock() else {
            return;
        };
        let count = guard.pages.open.entry(place).or_default();
        *count = if open {
            *count + 1
        } else {
            count.saturating_sub(1)
        };
        if *count > 0 {
            return;
        }
        guard.pages.open.remove(&place);
        guard
            .pages
            .requests
            .retain(|(p, _), request| *p != place || matches!(request, Request::InFlight));
        if place.scheduled {
            // Its messages are not those of the thread, which another view may show.
            return;
        }
        let thread = place.thread;
        let messages = kept(&guard, thread);
        let Some(oldest) = messages
            .len()
            .checked_sub(KEPT_WHEN_CLOSED)
            .and_then(|index| messages.get(index))
            .map(|m| m.id.0)
        else {
            return;
        };
        let newest = guard.pages.loaded.get(&thread).and_then(Intervals::newest);
        let own_chat = match thread {
            ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            } if guard
                .saved_sublist_messages
                .contains_key(&(peer_id, sublist_peer_id)) =>
            {
                peer_id
            }
            _ => PeerId::ZERO,
        };
        let keep_from = newest.map_or(NEWEST, |i| i.from.max(oldest));
        if let Some(list) = kept_mut(&mut guard, thread, own_chat) {
            let before = list.len();
            list.retain(|m| m.id.0 >= keep_from);
            let dropped = before - list.len();
            *guard.pages.not_loaded.entry(thread).or_default() += dropped;
        }
        let intervals = newest.map(|i| Interval {
            from: keep_from,
            ..i
        });
        guard
            .pages
            .loaded
            .insert(thread, Intervals(intervals.into_iter().collect()));
    }

    /// Reads every topic of a group or a bot with topics to its end (`MarkAsReadThread` in
    /// `menu/menu_mark_as_read.cpp`). `false`: `peer_id` has no topics.
    pub(crate) fn mark_topics_read(&mut self, peer_id: PeerId) -> bool {
        let unread = self.read_session(|s| {
            let peer = to_data_peer(peer_id);
            s.peer(peer).filter(|peer| peer.is_forum())?;
            let topics = s.forum(peer).into_iter().flat_map(|f| f.topics.values());
            let unread = topics.filter(|topic| topic.unread_count != Some(0));
            Some(
                unread
                    .map(|t| (from_data_msg(t.root_id), t.last_known_server_msg_id))
                    .collect::<Vec<_>>(),
            )
        });
        let Some(unread) = unread else {
            return false;
        };
        for (topic_root_id, last) in unread {
            let topic = ThreadKey::Topic {
                peer_id,
                topic_root_id,
            };
            self.mark_place_read_live(SendPlace::thread(topic), from_data_msg(last));
        }
        true
    }

    /// See [`HistoryBackend::mark_place_read`](tg_app_core::history::backend::HistoryBackend::mark_place_read):
    /// the read state changes now, the server hears of it in the background
    /// (`RepliesList::readTill`, `SavedSublist::readTill`).
    pub(crate) fn mark_place_read_live(&mut self, place: SendPlace, max_id: MsgId) {
        if place.scheduled || max_id.0 <= 0 {
            return;
        }
        let Some(source) = self.source_of(place.thread) else {
            return;
        };
        let read = self.read_state_of(place.thread);
        if read.inbox_till.is_some_and(|till| till.0 >= max_id.0) {
            return;
        }
        let Some(peer) = input_peer(self, source.peer) else {
            return;
        };
        let mut asks_count = None;
        let person = if let Some(top) = source.top {
            crate::engagement::discussion_read_locally(self, source.peer, top, max_id);
            None
        } else {
            let Some(saved) = source.saved.filter(|_| source.peer != self.own_chat()) else {
                return;
            };
            let Some(person) = input_peer(self, saved) else {
                return;
            };
            let state = sections_state_for(self);
            let before = read.inbox_till.zip(read.unread);
            let left = state
                .lock()
                .ok()
                .and_then(|guard| unread_after(&guard, place.thread, before, max_id));
            crate::layer233_extras::direct_read_locally(self, source.peer, saved, max_id, left);
            // The server says it when it knows what was read.
            asks_count = left
                .is_none()
                .then(|| (to_data_peer(source.peer), to_data_peer(saved)));
            Some(person)
        };

        // One request at a time: what is read while it is on its way goes with the next one
        // (`RepliesList::sendReadTillRequest`, there after a pause of three seconds).
        let state = sections_state_for(self);
        let thread = place.thread;
        let Ok(mut guard) = state.lock() else {
            return;
        };
        if let Some(wanted) = guard.pages.reading.get_mut(&thread) {
            *wanted = MsgId(wanted.0.max(max_id.0));
            return;
        }
        guard.pages.reading.insert(thread, max_id);
        drop(guard);
        let rpc = self.runtime().rpc().clone();
        let session = Arc::clone(self.runtime().session());
        self.ui_rpc.push(async move {
            let mut till = max_id;
            loop {
                let told = tell_read(&rpc, &peer, source.top, person.as_ref(), till).await;
                if let Err(error) = told {
                    debug!(%error, "the server was not told what was read");
                }
                let Ok(mut guard) = state.lock() else {
                    return;
                };
                match guard.pages.reading.get(&thread) {
                    Some(&wanted) if wanted.0 > till.0 => till = wanted,
                    _ => {
                        guard.pages.reading.remove(&thread);
                        break;
                    }
                }
            }
            if let Some((direct, person)) = asks_count {
                session.write().await.request_direct(direct, person);
            }
        });
    }
}

/// `messages.readDiscussion` for a topic or comments, `messages.readSavedHistory` for the direct
/// messages with `person`.
async fn tell_read<C: RpcClient<Error: std::fmt::Display>>(
    rpc: &C,
    peer: &tl_enums::InputPeer,
    top: Option<MsgId>,
    person: Option<&tl_enums::InputPeer>,
    till: MsgId,
) -> Result<bool, String> {
    if let Some(top) = top {
        let request = tl_fns::messages::ReadDiscussion {
            peer: peer.clone(),
            msg_id: top.0,
            read_max_id: till.0,
        };
        return with_rpc_timeout(SECTIONS_RPC_TIMEOUT, rpc.invoke(&request)).await;
    }
    let Some(person) = person else {
        return Ok(false);
    };
    let request = tl_fns::messages::ReadSavedHistory {
        parent_peer: peer.clone(),
        peer: person.clone(),
        max_id: till.0,
    };
    with_rpc_timeout(SECTIONS_RPC_TIMEOUT, rpc.invoke(&request)).await
}

/// Notes on `message` which thread it is shown in.
pub(super) fn mark_thread(message: &mut HistoryMessage, thread: ThreadKey) {
    match thread {
        ThreadKey::Topic {
            topic_root_id: root,
            ..
        }
        | ThreadKey::Replies {
            root_msg_id: root, ..
        } => {
            message.extra.thread_id = Some(root);
            if let Some(UiServiceAction::AboutTopic { inside, .. }) = &message.service {
                message.service = Some(UiServiceAction::Custom(inside.clone()));
            }
        }
        ThreadKey::SavedSublist {
            sublist_peer_id, ..
        } => message.extra.saved_from_peer = Some(sublist_peer_id),
        ThreadKey::Main(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_join_where_they_touch_and_keep_gaps() {
        let mut loaded = Intervals::default();
        loaded.add(Interval {
            from: 50,
            to: NEWEST,
        });
        loaded.add(Interval { from: 10, to: 20 });
        assert_eq!(loaded.around(15), Some(Interval { from: 10, to: 20 }));
        assert_eq!(loaded.around(30), None);
        assert_eq!(loaded.newest().map(|i| i.from), Some(50));
        // The page before 50 ends at 50 itself.
        loaded.add(Interval { from: 18, to: 50 });
        assert_eq!(loaded.0.len(), 1);
        assert_eq!(loaded.around(15).map(|i| i.to), Some(NEWEST));
    }
}
