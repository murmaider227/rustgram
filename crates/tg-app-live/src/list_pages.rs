//! Further pages of the lists of topics and of the chats in Saved Messages
//! (`Forum::requestTopics`, `Forum::requestSomeStale`, `SavedMessages::sendLoadMore`), and what
//! comes in between.
//!
//! The first page comes when a list is read, the next one when the window gets near the end of
//! what is here. A page starts where the one before ended, by date. So a topic that gets a message
//! before its page came is in no later page: it is asked for by its number.

use std::collections::BTreeSet;

use super::*;
use crate::list_loads::{Wanted, may_come_later};
use tg_app_core::history::backend::FoundTopics;

/// Topics asked for in one page of a search (`kSearchPerPage` in `dialogs/dialogs_widget.cpp`).
const TOPICS_PER_SEARCH: i32 = 50;

/// What the server found in the topics of a group.
#[derive(Debug, Default)]
struct TopicSearch {
    query: String,
    ids: Vec<MsgId>,
    offset: (i32, i32, i32),
    full: bool,
}

/// How far the lists are.
#[derive(Debug, Default)]
pub(super) struct ListPages {
    /// Lists that have further pages, and how many entries they have in all.
    rest: HashMap<ServerList, usize>,
    /// Lists that start again from their top.
    restart: HashSet<ServerList>,
    /// Topics that are talked about and not here.
    unknown: HashMap<PeerId, BTreeSet<MsgId>>,
    /// Opened topics that were asked for once: a deleted one never comes.
    opened: HashSet<(PeerId, MsgId)>,
    searches: HashMap<PeerId, TopicSearch>,
}

impl ListPages {
    /// So many more entries are in `list`.
    pub(super) fn count(&mut self, list: ServerList, more: isize) {
        if let Some(total) = self.rest.get_mut(&list) {
            *total = total.saturating_add_signed(more);
        }
    }

    /// Asks for what the server knows of the topic `id` now.
    pub(super) fn ask(&mut self, peer: PeerId, id: MsgId) {
        self.unknown.entry(peer).or_default().insert(id);
    }

    /// Asks for the topic `id` unless it is among `topics` (`Forum::requestTopic`).
    pub(super) fn ask_unless_known(
        &mut self,
        topics: &HashMap<PeerId, Vec<ForumTopic>>,
        peer: PeerId,
        id: MsgId,
    ) {
        let list = topics.get(&peer);
        if !list.is_some_and(|list| list.iter().any(|t| t.root_id == id)) {
            self.unknown.entry(peer).or_default().insert(id);
        }
    }
}

/// `list` is loaded again from its top; what is here stays until then
/// (`Forum::reloadTopics`, `SavedMessages::loadPinned`).
pub(super) fn restart(state: &mut LiveHistorySectionsState, list: ServerList) {
    let loaded = match list {
        ServerList::Topics(peer) => state.forum_topics_loaded.remove(&peer),
        ServerList::SavedChats(peer) => state.saved_sublists_loaded.remove(&peer),
        _ => false,
    };
    if loaded {
        state.lists.restart.insert(list);
    }
}

type Shared = Arc<Mutex<LiveHistorySectionsState>>;

pub(super) fn take_restart(state: &Shared, list: ServerList) -> bool {
    let state = state.lock();
    state.is_ok_and(|mut state| state.lists.restart.remove(&list))
}

pub(super) fn waits_for_restart(state: &Shared, list: ServerList) -> bool {
    let state = state.lock();
    state.is_ok_and(|state| state.lists.restart.contains(&list))
}

/// Messages of `peer` (of all chats: `None`) were skipped: its lists are loaded again
/// (`api_updates.cpp`: `Forum::reloadTopics` after `updates.channelDifferenceTooLong`).
pub(crate) fn lists_skipped(session: &Arc<RwLock<Session>>, peer: Option<PeerId>) {
    if let Some(state) = known_sections_state(session)
        && let Ok(mut state) = state.lock()
    {
        let here = |of: &PeerId| peer.is_none_or(|peer| peer == *of);
        let topics = state.forum_topics_loaded.iter().copied().filter(here);
        let topics = topics.map(ServerList::Topics);
        let saved = state.saved_sublists_loaded.iter().copied().filter(here);
        let lists: Vec<ServerList> = topics.chain(saved.map(ServerList::SavedChats)).collect();
        for list in lists {
            restart(&mut state, list);
        }
    }
}

/// Puts a topic that was just created into the session (`Forum::applyTopicAdded`).
pub(super) fn topic_created(
    session: &mut Session,
    service: &tl_types::MessageService,
    action: &tl_types::MessageActionTopicCreate,
) {
    let peer = peer_id_from_tl(&service.peer_id);
    let id = DataMsgId(i64::from(service.id));
    if session.forum(peer).is_none() || session.forum_topic(peer, id).is_some() {
        return;
    }
    let creator = service.from_id.as_ref().map(peer_id_from_tl);
    let topic = session.ensure_forum(peer).ensure_topic(id);
    topic.title = action.title.clone();
    topic.icon_color = action.icon_color;
    topic.icon_emoji_id = action
        .icon_emoji_id
        .filter(|&id| id != 0)
        .map(|id| tg_data::DocumentId(id as u64));
    topic.creator_id = creator.unwrap_or(DataPeerId::ZERO);
    topic.creation_date = service.date;
    topic.my = service.out;
    topic.top_message_id = Some(id);
    topic.last_message_date = service.date;
    topic.unread_count = Some(0);
}

/// The session knows something else of a topic: it was read, written to, changed or deleted.
pub(crate) async fn topic_changed(
    session: &Arc<RwLock<Session>>,
    peer: DataPeerId,
    root: DataMsgId,
) {
    let Some(state) = known_sections_state(session) else {
        return;
    };
    let session = session.read().await;
    if let Ok(mut state) = state.lock() {
        show_topic(&mut state, &session, peer, root);
    }
}

/// A group was muted or sounds again, here, on another device or because the time is over: its
/// topics without settings of their own follow it.
pub(crate) async fn group_muted(session: &Arc<RwLock<Session>>, peer: DataPeerId) {
    let Some(state) = known_sections_state(session) else {
        return;
    };
    let session = session.read().await;
    let Some(forum) = session.forum(peer) else {
        return;
    };
    let topics = forum.topics.values();
    let follow = topics.filter(|topic| topic.notify.mute_until.is_none());
    if let Ok(mut state) = state.lock() {
        for topic in follow {
            show_topic(&mut state, &session, peer, topic.root_id);
        }
    }
}

/// The session has the new text of a message. When it is the last one of a topic, the topic shows
/// it: what the update itself put there may have been replaced by the text from before.
pub(crate) async fn message_edited(session: &Arc<RwLock<Session>>, id: tg_data::FullMsgId) {
    let Some(state) = known_sections_state(session) else {
        return;
    };
    let session = session.read().await;
    let topics = session.forum(id.peer).into_iter();
    let mut topics = topics.flat_map(|forum| forum.topics.values());
    if let Some(topic) = topics.find(|topic| topic.top_message_id == Some(id.msg))
        && let Ok(mut state) = state.lock()
    {
        show_topic(&mut state, &session, id.peer, topic.root_id);
    }
}

/// Takes one topic of a loaded list from the session.
fn show_topic(
    state: &mut LiveHistorySectionsState,
    session: &Session,
    peer: DataPeerId,
    root: DataMsgId,
) {
    let (chat, id) = (from_data_peer(peer), from_data_msg(root));
    if !state.forum_topics_loaded.contains(&chat) {
        return;
    }
    let list = state.forum_topics.entry(chat).or_default();
    let at = list.iter().position(|t| t.root_id == id);
    let Some(topic) = session.forum_topic(peer, root) else {
        let deleted = session
            .forum(peer)
            .is_some_and(|forum| forum.deleted_topics.contains(&root));
        if let Some(at) = at.filter(|_| deleted) {
            list.remove(at);
            state.lists.count(ServerList::Topics(chat), -1);
        }
        return;
    };
    if topic.hidden {
        state.forum_hidden_topics.insert((chat, id));
    } else {
        state.forum_hidden_topics.remove(&(chat, id));
    }
    let mut shown = forum_topic_from_data(session, chat, topic, now_unix_i32());
    match at {
        Some(at) => {
            let old = &list[at];
            // A pin is shown before the server agrees.
            shown.is_pinned = old.is_pinned;
            if topic.unread_count.is_none() {
                shown.unread_count = old.unread_count;
            }
            if *old == shown {
                return;
            }
            list[at] = shown;
        }
        None => list.push(shown),
    }
    let order = state.forum_pinned_order.get(&chat);
    sort_forum_topics(list, order.map(Vec::as_slice));
}

/// The session has a new message of the topic `root`.
pub(super) fn topic_message(
    state: &mut LiveHistorySectionsState,
    session: &Session,
    message: &tg_data::Message,
    root: MsgId,
) {
    let peer = message.peer_id;
    let chat = from_data_peer(peer);
    let is_forum = session
        .peer(peer)
        .and_then(tg_data::Peer::as_channel)
        .is_some_and(tg_data::Channel::is_forum);
    if !is_forum || !state.forum_topics_loaded.contains(&chat) {
        return;
    }
    let topic = session.forum_topic(peer, to_data_msg(root));
    // After a pause the message comes without the numbers of its topic.
    if topic.is_some_and(|t| t.top_message_id.is_some_and(|top| top >= message.id)) {
        show_topic(state, session, peer, to_data_msg(root));
    } else {
        state.lists.unknown.entry(chat).or_default().insert(root);
    }
}

/// The last message of a topic was deleted: the server says which one is the last now
/// (`ForumTopic::requestChatListMessage`).
pub(super) fn topic_message_deleted(
    state: &mut LiveHistorySectionsState,
    session: &Session,
    peer: PeerId,
    id: MsgId,
) {
    if !state.forum_topics_loaded.contains(&peer) {
        return;
    }
    let forum = session.forum(to_data_peer(peer));
    let topics = forum.into_iter().flat_map(|forum| forum.topics.values());
    for topic in topics.filter(|t| t.top_message_id == Some(to_data_msg(id))) {
        let root = from_data_msg(topic.root_id);
        state.lists.unknown.entry(peer).or_default().insert(root);
    }
}

/// A message came into the chat `sub` of Saved Messages (`SavedSublist::applyMaybeLast`). Returns
/// whether the list changed.
pub(super) fn saved_message(
    session: &mut Session,
    state: &mut LiveHistorySectionsState,
    sub: PeerId,
    message: &tg_data::Message,
) -> bool {
    if message.is_service() || !message.id.is_server() {
        return false;
    }
    let own = from_data_peer(message.peer_id);
    let saved = session
        .saved_messages_mut()
        .ensure_sublist(to_data_peer(sub));
    if saved.top_message_id.is_some_and(|top| message.id < top) {
        return false;
    }
    saved.top_message_id = Some(message.id);
    saved.last_message_date = message.date;
    let Some(data) = session.saved_messages().sublist(to_data_peer(sub)) else {
        return false;
    };
    let mut shown = saved_sublist_from_data(session, data);
    let said = message_to_history_message(session, message);
    shown.last_preview = said.preview_snippet();
    shown.last_date_unix = said.date_unix;
    let Some(list) = state.saved_sublists.get_mut(&own) else {
        return false;
    };
    match list.iter_mut().find(|s| s.sublist_peer_id == sub) {
        Some(old) => {
            shown.is_pinned = old.is_pinned;
            shown.message_count = old.message_count;
            *old = shown;
        }
        None => list.push(shown),
    }
    let order = state.saved_pinned_order.get(&own);
    sort_saved_sublists(list, order.map(Vec::as_slice));
    true
}

impl LiveSession {
    /// A page of `list` is here. `rest`: there are further pages, and so many entries in all.
    pub(super) fn note_page(&self, list: ServerList, rest: Option<usize>) {
        let state = sections_state_for(self);
        let Ok(mut state) = state.lock() else {
            return;
        };
        match list {
            ServerList::Topics(peer) => state.forum_topics_loaded.insert(peer),
            ServerList::SavedChats(peer) => state.saved_sublists_loaded.insert(peer),
            _ => false,
        };
        match rest {
            Some(total) => state.lists.rest.insert(list, total),
            None => state.lists.rest.remove(&list),
        };
    }

    /// See [`HistoryBackend::list_total`](tg_app_core::history::backend::HistoryBackend::list_total).
    pub(crate) fn list_total_live(&self, list: ServerList) -> Option<usize> {
        if let ServerList::DirectMessages(peer) = list {
            return crate::layer233_extras::direct_messages_total(self, peer);
        }
        let state = sections_state_for(self);
        let state = state.lock().ok()?;
        let total = *state.lists.rest.get(&list)?;
        let here = match list {
            ServerList::Topics(peer) => state.forum_topics.get(&peer).map_or(0, Vec::len),
            ServerList::SavedChats(peer) => state.saved_sublists.get(&peer).map_or(0, Vec::len),
            _ => 0,
        };
        Some(total.max(here))
    }

    /// See [`HistoryBackend::load_more_of_list`](tg_app_core::history::backend::HistoryBackend::load_more_of_list).
    pub(crate) fn load_more_of_list_live(&self, list: ServerList) {
        if self.list_total_live(list).is_none() {
            return;
        }
        self.load_list(list, move |live| match list {
            ServerList::Topics(peer) => live.load_more_forum_topics(peer).map(drop),
            ServerList::SavedChats(peer) => live.load_more_saved_sublists(peer).map(drop),
            ServerList::DirectMessages(peer) => live.load_direct_messages(peer),
            ServerList::Pinned(..) | ServerList::Scheduled(_) => Ok(()),
        });
    }

    /// Asks for the topics that are talked about and not here (`Forum::requestSomeStale`).
    pub(super) fn load_unknown_topics(&self, peer: PeerId) {
        let waits = sections_state_for(self).lock().is_ok_and(|state| {
            let unknown = state.lists.unknown.get(&peer);
            unknown.is_some_and(|ids| !ids.is_empty())
        });
        if !waits {
            return;
        }
        self.load_list(Wanted::TopicsById(peer), move |live| {
            let state = sections_state_for(live);
            let ids: Vec<MsgId> = state.lock().map_or_else(
                |_| Vec::new(),
                |state| {
                    let ids = state.lists.unknown.get(&peer).into_iter().flatten();
                    ids.copied()
                        .take(tg_data::TOPICS_STALE_PER_REQUEST)
                        .collect()
                },
            );
            let answer = live.load_forum_topics_by_id(peer, &ids).map(drop);
            if answer.as_ref().is_err_and(|error| may_come_later(error)) {
                return answer;
            }
            // Those that were not sent do not exist.
            if let Ok(mut state) = state.lock()
                && let Some(unknown) = state.lists.unknown.get_mut(&peer)
            {
                unknown.retain(|id| !ids.contains(id));
            }
            Ok(())
        });
    }

    /// The topic `root` is shown: its name is asked for when its page is not here
    /// (`Forum::enforceTopicFor`).
    pub(super) fn topic_opened(&self, peer: PeerId, root: MsgId) {
        let state = sections_state_for(self);
        if let Ok(mut state) = state.lock()
            && state.forum_topics_loaded.contains(&peer)
            && state.lists.rest.contains_key(&ServerList::Topics(peer))
            && !state.lists.opened.contains(&(peer, root))
        {
            let state = &mut *state;
            state.lists.opened.insert((peer, root));
            state
                .lists
                .ask_unless_known(&state.forum_topics, peer, root);
        }
    }

    /// See [`HistoryBackend::search_topics`](tg_app_core::history::backend::HistoryBackend::search_topics).
    pub(crate) fn search_topics_live(&self, peer: PeerId, query: &str, more: bool) -> FoundTopics {
        let query = query.trim();
        if query.is_empty() || self.list_total_live(ServerList::Topics(peer)).is_none() {
            return FoundTopics::default();
        }
        let (ids, wanted) = {
            let state = sections_state_for(self);
            let Ok(mut state) = state.lock() else {
                return FoundTopics::default();
            };
            let search = state.lists.searches.entry(peer).or_default();
            if search.query != query {
                *search = TopicSearch {
                    query: query.to_owned(),
                    ..TopicSearch::default()
                };
            }
            let first = search.offset == (0, 0, 0);
            (search.ids.clone(), !search.full && (first || more))
        };
        let key = Wanted::TopicSearch(peer, query.to_owned());
        if wanted {
            let query = query.to_owned();
            self.load_list(key.clone(), move |live| {
                live.search_topics_page(peer, &query)
            });
        }
        let state = self.list_loads.state(key);
        FoundTopics { ids, state }
    }

    /// The next page of a search (`Dialogs::Widget::searchTopics`).
    fn search_topics_page(&self, peer: PeerId, query: &str) -> Result<(), String> {
        let state = sections_state_for(self);
        let offset = {
            let state = state.lock().map_err(|_| "lock poisoned".to_owned())?;
            let search = state.lists.searches.get(&peer);
            match search.filter(|search| search.query == query) {
                Some(search) => search.offset,
                // Something else is looked for by now.
                None => return Ok(()),
            }
        };
        let (date, id, topic) = offset;
        let query_sent = Some(query);
        let found = self.search_forum_topics(peer, query_sent, date, id, topic, TOPICS_PER_SEARCH);
        let topics = match found {
            Err(error) if may_come_later(&error) => return Err(error),
            found => found.unwrap_or_default(),
        };
        let next = topics.last().map(|last| {
            read_session(self, |session| {
                let root = to_data_msg(last.root_id);
                let forum = session.forum(to_data_peer(peer));
                let by_creation = forum.is_some_and(|forum| forum.order_by_create_date);
                let topic = forum.and_then(|forum| forum.topic(root));
                topic.map_or((date, id, last.root_id.0), |topic| {
                    let top = topic.top_message_id.and_then(DataMsgId::as_i32);
                    let date = if by_creation {
                        topic.creation_date
                    } else {
                        topic.last_message_date
                    };
                    (date, top.unwrap_or(id), last.root_id.0)
                })
            })
        });
        self.sync_forum_topics_cache(peer, now_unix_i32());
        if let Ok(mut state) = state.lock()
            && let Some(search) = state.lists.searches.get_mut(&peer)
            && search.query == query
        {
            for topic in &topics {
                if !search.ids.contains(&topic.root_id) {
                    search.ids.push(topic.root_id);
                }
            }
            search.full = next.is_none_or(|next| next.2 == search.offset.2);
            search.offset = next.unwrap_or(search.offset);
            // Refused, or nothing found: the first page was asked for all the same.
        }
        Ok(())
    }
}
