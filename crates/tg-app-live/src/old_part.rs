//! The messages from before a basic group became a supergroup, shown above those of the
//! supergroup.
//!
//! Port origin: `History::migrateFrom` / `migrateToOrMe` / `isReadyFor` / `getReadyFor`
//! (`history/history.cpp`), `HistoryInner` and `HistoryWidget::loadMessages` /
//! `loadMessagesDown` with `_migrated` (`history/history_inner_widget.cpp`,
//! `history/history_widget.cpp`), `SparseIdsMergedSlice` (`data/data_sparse_ids.cpp`).
//!
//! On the server these are two chats, and both number their messages from 1. The view of the
//! supergroup gets the older ones with shifted ids ([`MsgId::to_old_part`], tdesktop's
//! `UniversalMsgId`), so within the view an id names one message. Whatever the view asks for a
//! message goes through [`LiveSession::home`] first, which gives back the group the message is in
//! and its id there.

use std::collections::BTreeMap;

use tg_api::{ApiError, InvocationError, LoadDirection};
use tg_app_core::core_types::dto::calendar::CalendarDayInfo;
use tg_app_core::history::backend::{
    ChatSearchPage, HistoryLiveUpdate, HistoryMedia, HistoryMessage, HistorySlice, Loadable,
    ServiceAction,
};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_data::{MsgId as DataMsgId, PeerId as DataPeerId, Session};
use tg_session::SessionError;

use crate::convert::{displays_nothing, from_data_msg, from_data_peer, to_data_peer};
use crate::session::LiveSession;

/// The basic group whose messages the view of `peer` shows above its own: known, the account is
/// in the supergroup (`PeerData::migrateFrom`), and it has no topics.
pub(crate) fn old_part_in(session: &Session, peer: DataPeerId) -> Option<DataPeerId> {
    let from = session.migrated_from(peer)?;
    let forum = session
        .peer(peer)
        .and_then(tg_data::Peer::as_channel)
        .is_some_and(tg_data::Channel::is_forum);
    (!forum).then_some(from)
}

/// Id of message `msg` of chat `peer` in the view of `shown`: the messages of the group `shown`
/// came from are shifted. `None` when that view does not show the message.
pub(crate) fn id_in_view(
    session: &Session,
    shown: DataPeerId,
    peer: DataPeerId,
    msg: DataMsgId,
) -> Option<MsgId> {
    if shown == peer {
        Some(from_data_msg(msg))
    } else if old_part_in(session, shown) == Some(peer) {
        from_data_msg(msg).to_old_part()
    } else {
        None
    }
}

/// The chats whose messages the view of `peer` shows, the older first, whichever of them is named.
pub(crate) fn parts_of(session: &Session, peer: DataPeerId) -> Vec<DataPeerId> {
    let shown = session.migrate_to_or_self(peer);
    match old_part_in(session, shown) {
        Some(from) => vec![from, shown],
        None => vec![peer],
    }
}

/// [`LiveSession::home`] for whoever holds the session itself.
pub(crate) fn home_in(session: &Session, id: tg_data::FullMsgId) -> tg_data::FullMsgId {
    let from = || session.peer(id.peer)?.as_channel()?.migrated_from();
    match (from_data_msg(id.msg).old_part_id(), from()) {
        (Some(MsgId(old)), Some(chat)) => {
            tg_data::FullMsgId::new(DataPeerId::from_chat(chat), DataMsgId(i64::from(old)))
        }
        _ => id,
    }
}

/// The message `id` of the view of `peer`, as a reply in that chat names it: with the chat it is
/// in when that is another one (`ReplyToForMTP`, `data/data_histories.cpp`: `reply_to_peer_id`).
pub(crate) fn reply_target(
    session: &Session,
    peer: DataPeerId,
    id: DataMsgId,
) -> (Option<DataPeerId>, DataMsgId) {
    let home = home_in(session, tg_data::FullMsgId::new(peer, id));
    ((home.peer != peer).then_some(home.peer), home.msg)
}

/// The other way round: the message `reply` of chat `peer` answers, as the view of `peer` names
/// it. `None` when that view does not show it.
pub(crate) fn answered_in_view(
    session: &Session,
    peer: DataPeerId,
    reply: &tg_data::ReplyInfo,
) -> Option<MsgId> {
    let id = reply.reply_to_msg_id?;
    match reply.reply_to_peer_id {
        Some(other) if other != peer => {
            // A draft can be read before the session knows what the group was before.
            let is_unknown = session.migrated_from(peer).is_none();
            if is_unknown && peer.to_channel().is_some() && other.to_chat().is_some() {
                return from_data_msg(id).to_old_part();
            }
            id_in_view(session, peer, other, id)
        }
        _ => Some(from_data_msg(id)),
    }
}

/// Turns messages of the basic group into messages of the view of `shown`. A message whose id
/// does not fit is left out.
pub(crate) fn into_view(shown: PeerId, messages: Vec<HistoryMessage>) -> Vec<HistoryMessage> {
    messages
        .into_iter()
        .filter_map(|message| message_into_view(shown, message))
        .collect()
}

fn message_into_view(shown: PeerId, mut message: HistoryMessage) -> Option<HistoryMessage> {
    message.id = message.id.to_old_part()?;
    message.peer_id = shown;
    // `HistoryItem::unread`: "All messages in converted chats are always read."
    message.is_read = true;
    let shift = |id: MsgId| id.to_old_part().unwrap_or(MsgId(0));
    if let Some(reply) = &mut message.reply {
        reply.reply_to_msg_id = shift(reply.reply_to_msg_id);
    }
    if let Some(ServiceAction::PinnedMessage { msg_id, .. }) = &mut message.service {
        *msg_id = shift(*msg_id);
    }
    if let Some(HistoryMedia::Album(items)) = &mut message.media {
        for item in items {
            item.msg_id = shift(item.msg_id);
        }
    }
    message.extra.thread_id = None;
    Some(message)
}

/// Whether the server said that the account does not get these messages. Everything else, such as
/// a lost connection, can be better the next time.
pub(crate) fn is_refusal(error: &SessionError) -> bool {
    match error {
        SessionError::Invocation(InvocationError::Rpc(error))
        | SessionError::Api(ApiError::Invocation(InvocationError::Rpc(error))) => {
            matches!(error.code, 400 | 403)
        }
        SessionError::InvalidPeer(_) => true,
        _ => false,
    }
}

impl LiveSession {
    /// The basic group whose messages the view of `peer_id` shows above its own. `None` also when
    /// the server does not give them: the chat ends above its own messages then.
    pub(crate) fn old_part(&self, peer_id: PeerId) -> Option<PeerId> {
        let peer = to_data_peer(peer_id);
        peer.to_channel()?;
        let from = self.read_session(|s| old_part_in(s, peer))?;
        let refused = self.cache.lock();
        if refused.is_ok_and(|cache| cache.refused_groups.contains(&from)) {
            return None;
        }
        // From now on a change of the old group is a change of this view.
        self.bridge_state().link_old_part(peer, from);
        Some(from_data_peer(from))
    }

    /// The chat message `msg_id` of the view of `peer_id` is in, and its id there. A message of
    /// the older part belongs to the basic group; every request about it goes there.
    pub(crate) fn home(&self, peer_id: PeerId, msg_id: MsgId) -> (PeerId, MsgId) {
        let Some(id) = msg_id.old_part_id() else {
            return (peer_id, msg_id);
        };
        match self.old_group(peer_id) {
            Some(from) => (from, id),
            // No message has this id: the request fails instead of meeting another message.
            None => (peer_id, MsgId(0)),
        }
    }

    /// `reply`, made for a message of the view of `peer`, as the server knows it: a message of the
    /// older part is named with its group. The quote stays.
    pub(crate) fn reply_at_home(
        &self,
        peer: DataPeerId,
        reply: Option<tg_tl::enums::InputReplyTo>,
    ) -> Option<tg_tl::enums::InputReplyTo> {
        let Some(tg_tl::enums::InputReplyTo::Message(mut message)) = reply else {
            return reply;
        };
        if MsgId(message.reply_to_msg_id).is_old_part() {
            let id = DataMsgId(i64::from(message.reply_to_msg_id));
            self.read_session(|s| {
                let (other, id) = reply_target(s, peer, id);
                if let Some(other) = other {
                    message.reply_to_msg_id = id.as_i32().unwrap_or(0);
                    message.reply_to_peer_id = Some(tg_api::convert::input_peer_for(s, other));
                }
            });
        }
        Some(tg_tl::enums::InputReplyTo::Message(message))
    }

    /// The basic group behind `peer_id`, also when the view does not show it any more.
    pub(crate) fn old_group(&self, peer_id: PeerId) -> Option<PeerId> {
        let peer = to_data_peer(peer_id);
        if peer.to_chat().is_some() {
            return Some(peer_id);
        }
        let from = self.read_session(|s| s.peer(peer)?.as_channel()?.migrated_from())?;
        Some(from_data_peer(DataPeerId::from_chat(from)))
    }

    /// `msg_ids` of the view of `peer_id`, each group with its own messages, the older first
    /// (one request goes to one group).
    pub(crate) fn homes(&self, peer_id: PeerId, msg_ids: &[MsgId]) -> Vec<(PeerId, Vec<MsgId>)> {
        if !msg_ids.iter().any(|id| id.is_old_part()) {
            return vec![(peer_id, msg_ids.to_vec())];
        }
        let (old, own): (Vec<MsgId>, Vec<MsgId>) = msg_ids.iter().partition(|id| id.is_old_part());
        let mut parts = Vec::with_capacity(2);
        if let Some(from) = self.old_group(peer_id) {
            parts.push((from, old.iter().filter_map(|id| id.old_part_id()).collect()));
        }
        if !own.is_empty() {
            parts.push((peer_id, own));
        }
        parts
    }

    /// `message`, which a request about [`Self::home`] of `asked` gave back, as the view of
    /// `peer_id` shows it.
    pub(crate) fn as_asked(
        &self,
        peer_id: PeerId,
        asked: MsgId,
        message: HistoryMessage,
    ) -> HistoryMessage {
        if !asked.is_old_part() {
            return message;
        }
        message_into_view(peer_id, message.clone()).unwrap_or(message)
    }

    /// Answers about messages of `home`, with the ids the view of `peer_id` has for them.
    pub(crate) fn ids_in_view(peer_id: PeerId, home: PeerId, ids: Vec<MsgId>) -> Vec<MsgId> {
        if home == peer_id {
            return ids;
        }
        ids.into_iter().filter_map(MsgId::to_old_part).collect()
    }

    /// A page of the older part, its messages as the view of `peer_id` has them.
    fn old_page(peer_id: PeerId, page: HistorySlice) -> HistorySlice {
        HistorySlice {
            messages: into_view(peer_id, page.messages),
            loaded_at_top: page.loaded_at_top,
            // The supergroup goes on below.
            loaded_at_bottom: false,
            total_count: page.total_count,
            first_unread_id: page.first_unread_id.and_then(MsgId::to_old_part),
            unread_count: page.unread_count,
        }
    }

    /// Whether [`HistoryBackend::load_slice_around`](tg_app_core::history::backend::HistoryBackend)
    /// for `around_id` opens in the older part: a message of it, or its unread messages
    /// (`History::getReadyFor`). Gives the group and what to look for there.
    pub(crate) fn around_in_old_part(
        &self,
        peer_id: PeerId,
        around_id: MsgId,
    ) -> Option<(PeerId, MsgId)> {
        if let Some(id) = around_id.old_part_id() {
            return Some((self.old_part(peer_id)?, id));
        }
        if around_id != MsgId::SHOW_AT_UNREAD {
            return None;
        }
        let from = self.old_part(peer_id)?;
        (self.unread_in_old(from) > 0).then_some((from, MsgId::SHOW_AT_UNREAD))
    }

    /// Unread messages of the basic group `from`; none when only the notice about the change is
    /// unread, which nobody sees.
    fn unread_in_old(&self, from: PeerId) -> u32 {
        let old = to_data_peer(from);
        let seen = self.read_session(|s| {
            s.first_unread_incoming(old)
                .and_then(|id| s.message(tg_data::FullMsgId::new(old, id)))
                .is_some_and(|m| !displays_nothing(m))
        });
        if seen { self.unread_count_of(from) } else { 0 }
    }

    /// The number and the mark the view of `peer_id` gets when one of its groups was read or got a
    /// message: the number is of both, and while old messages are unread the mark of the
    /// supergroup, which is below them all, says nothing.
    pub(crate) fn unread_of_both(&self, peer_id: PeerId, updates: &mut Vec<HistoryLiveUpdate>) {
        let is_unread =
            |u: &HistoryLiveUpdate| matches!(u, HistoryLiveUpdate::UnreadChanged { .. });
        if !updates.iter().any(is_unread) {
            return;
        }
        let Some(from) = self.old_part(peer_id) else {
            return;
        };
        let old = self.unread_in_old(from);
        let read_till = self.read_session(|s| {
            let history = s.history(to_data_peer(peer_id));
            history.map_or(MsgId(0), |h| from_data_msg(h.inbox_read_till_id()))
        });
        updates.retain(|u| !is_unread(u));
        updates.push(HistoryLiveUpdate::UnreadChanged {
            unread_count: old + self.unread_count_of(peer_id),
            inbox_read_till: if old > 0 { MsgId(0) } else { read_till },
        });
    }

    /// The page around a message of the older part. `slice` reads the group's own page.
    pub(crate) fn old_page_around(&self, peer_id: PeerId, slice: HistorySlice) -> HistorySlice {
        let mut page = Self::old_page(peer_id, slice);
        page.unread_count += self.unread_count_of(peer_id);
        page
    }

    fn unread_count_of(&self, peer_id: PeerId) -> u32 {
        self.read_session(|s| {
            s.history(to_data_peer(peer_id))
                .and_then(|h| h.unread_count)
                .map_or(0, |count| count.max(0) as u32)
        })
    }

    /// Goes on above a page of the supergroup that reaches its first message
    /// (`HistoryWidget::loadMessages` with `loadMigrated`): `slice` gets up to `room` older
    /// messages in front, when they are here. While they are requested the page only says that
    /// there is more, so a chat does not wait for its older part.
    ///
    /// `false` when there is nothing to show before the older messages are here.
    pub(crate) fn join_old_part(
        &self,
        peer_id: PeerId,
        slice: &mut HistorySlice,
        limit: usize,
    ) -> bool {
        if !slice.loaded_at_top {
            return true;
        }
        match self.old_part(peer_id) {
            Some(from) => self.join_messages_of(peer_id, from, slice, limit),
            None => true,
        }
    }

    /// [`Self::join_old_part`] for the group `from`. The server can refuse its messages at any
    /// moment here: then the chat ends above `slice`.
    pub(crate) fn join_messages_of(
        &self,
        peer_id: PeerId,
        from: PeerId,
        slice: &mut HistorySlice,
        limit: usize,
    ) -> bool {
        slice.loaded_at_top = false;
        self.forget_failed_open(from);
        let room = limit.saturating_sub(slice.messages.len());
        if room == 0 {
            return true;
        }
        if !self.history_ready_or_request(from, MsgId::SHOW_AT_END, LoadDirection::Around) {
            return !slice.messages.is_empty();
        }
        let mut older = self.slice_for_another_view(from, MsgId::SHOW_AT_END, room, 0);
        if older.messages.is_empty()
            && !older.loaded_at_top
            && let Some(notice) = self.oldest_at_the_end(from)
        {
            // Only the notice about the change is here, which nobody sees.
            if !self.history_ready_or_request(from, notice, LoadDirection::Before) {
                return !slice.messages.is_empty();
            }
            older = self.slice_before_now(from, notice, room);
        }
        if self.old_part(peer_id).is_none() {
            slice.loaded_at_top = true;
            return true;
        }
        let older = Self::old_page(peer_id, older);
        slice.loaded_at_top = older.loaded_at_top;
        slice.total_count += older.total_count;
        let newer = std::mem::replace(&mut slice.messages, older.messages);
        slice.messages.extend(newer);
        true
    }

    /// The first page of a chat is asked for once. When nothing of the old group came it is asked
    /// for again: its messages have no other way into the view.
    fn forget_failed_open(&self, from: PeerId) {
        let peer = to_data_peer(from);
        let nothing_there = self.read_session(|s| {
            s.history(peer)
                .is_none_or(|h| h.loaded_ranges.slices().is_empty())
        });
        if nothing_there && let Ok(mut cache) = self.cache.lock() {
            cache.history_loaded_peers.remove(&peer);
        }
    }

    /// The oldest message of the part of `peer_id` that is loaded at its end.
    fn oldest_at_the_end(&self, peer_id: PeerId) -> Option<MsgId> {
        self.read_session(|s| {
            let slices = s.history(to_data_peer(peer_id))?.loaded_ranges.slices();
            slices.last()?.messages.first().copied().map(from_data_msg)
        })
    }

    /// The page above `before_id` when that is in the older part. `None`: an ordinary page of the
    /// supergroup.
    pub(crate) fn old_page_before(
        &self,
        peer_id: PeerId,
        before_id: MsgId,
        limit: usize,
    ) -> Option<Loadable<HistorySlice>> {
        let id = before_id.old_part_id()?;
        // Topics were switched on or the person left: nothing goes on above what is shown.
        let top = || {
            Some(Loadable::Ready(HistorySlice {
                loaded_at_top: true,
                ..HistorySlice::default()
            }))
        };
        let Some(from) = self.old_part(peer_id) else {
            return top();
        };
        if !self.history_ready_or_request(from, id, LoadDirection::Before) {
            return Some(Loadable::Loading);
        }
        if self.old_part(peer_id).is_none() {
            // The answer that came just now was the refusal.
            return top();
        }
        let slice = self.slice_before_now(from, id, limit);
        Some(Loadable::Ready(Self::old_page(peer_id, slice)))
    }

    /// The page below `after_id` of the older part; after its last message the first messages of
    /// the supergroup (`HistoryWidget::loadMessagesDown`).
    pub(crate) fn old_page_after(
        &self,
        peer_id: PeerId,
        after_id: MsgId,
        limit: usize,
    ) -> Option<Loadable<HistorySlice>> {
        let id = after_id.old_part_id()?;
        let Some(from) = self.old_part(peer_id) else {
            if !self.history_ready_or_request(peer_id, MsgId(0), LoadDirection::After) {
                return Some(Loadable::Loading);
            }
            let first = self.slice_after_now(peer_id, MsgId(0), limit);
            return Some(Loadable::Ready(first));
        };
        if !self.history_ready_or_request(from, id, LoadDirection::After) {
            return Some(Loadable::Loading);
        }
        let slice = self.slice_after_now(from, id, limit);
        let ends = slice.loaded_at_bottom;
        let page = Self::old_page(peer_id, slice);
        if !ends || page.messages.len() >= limit {
            return Some(Loadable::Ready(page));
        }
        // `MsgId(0)`: from the first message of the supergroup on.
        if !self.history_ready_or_request(peer_id, MsgId(0), LoadDirection::After) {
            return Some(if page.messages.is_empty() {
                Loadable::Loading
            } else {
                Loadable::Ready(page)
            });
        }
        let first = self.slice_after_now(peer_id, MsgId(0), limit - page.messages.len());
        let mut messages = page.messages;
        messages.extend(first.messages);
        Some(Loadable::Ready(HistorySlice {
            messages,
            loaded_at_top: page.loaded_at_top,
            ..first
        }))
    }

    /// One page of the search in a chat over both parts (`Api::MessagesSearchMerged`): what is
    /// found in the supergroup, then what is found in the old group. The number is of both from
    /// the start.
    pub(crate) fn search_both_parts(
        &self,
        peer_id: PeerId,
        offset_id: MsgId,
        page: impl Fn(PeerId, MsgId) -> Result<ChatSearchPage, String>,
    ) -> Result<ChatSearchPage, String> {
        let older = |id: MsgId| -> Option<ChatSearchPage> {
            let from = self.old_part(peer_id)?;
            let found = page(from, id)
                .inspect_err(|error| tracing::debug!(%error, "the old group was not searched"))
                .ok()?;
            Some(ChatSearchPage {
                ids: Self::ids_in_view(peer_id, from, found.ids),
                next_offset: found.next_offset.and_then(MsgId::to_old_part),
                total: found.total,
            })
        };
        if let Some(id) = offset_id.old_part_id() {
            return Ok(older(id).unwrap_or_default());
        }
        let mut found = page(peer_id, offset_id)?;
        let is_first = offset_id.0 <= 0;
        let is_last = found.next_offset.is_none();
        if (is_first || is_last)
            && let Some(older) = older(MsgId(0))
        {
            found.total += older.total;
            if is_last {
                found.ids.extend(older.ids);
                found.next_offset = older.next_offset;
            }
        }
        Ok(found)
    }

    /// The days of a month with messages of both parts (`ApiWrap::resolveJumpToHistoryTime`): a
    /// day of the change starts with its first message in the old group.
    pub(crate) fn days_of_both_parts(
        &self,
        peer_id: PeerId,
        days: Vec<CalendarDayInfo>,
        month: impl Fn(PeerId) -> Result<Vec<CalendarDayInfo>, String>,
    ) -> Vec<CalendarDayInfo> {
        let Some(from) = self.old_part(peer_id) else {
            return days;
        };
        let older = match month(from) {
            Ok(older) => older,
            Err(error) => {
                tracing::debug!(%error, "the days of the old group did not come");
                return days;
            }
        };
        let mut both: BTreeMap<u32, CalendarDayInfo> =
            days.into_iter().map(|day| (day.day, day)).collect();
        for day in older {
            let (Some(min), Some(max)) =
                (day.min_msg_id.to_old_part(), day.max_msg_id.to_old_part())
            else {
                continue;
            };
            both.entry(day.day)
                .and_modify(|shown| {
                    shown.min_msg_id = min;
                    shown.count += day.count;
                })
                .or_insert(CalendarDayInfo {
                    min_msg_id: min,
                    max_msg_id: max,
                    ..day
                });
        }
        both.into_values().collect()
    }

    /// [`Self::history_ready_or_request`] for the reads that wait, also for a request that is on
    /// its way already.
    pub(crate) fn wait_for_history(&self, peer_id: PeerId, id: MsgId, direction: LoadDirection) {
        self.ensure_history_loaded(peer_id, id, direction);
        let start = std::time::Instant::now();
        while !self.history_ready_or_request(peer_id, id, direction)
            && start.elapsed() < crate::session::LIVE_RPC_TIMEOUT
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// What changed in the older part of the open chat `peer_id`, as its view shows it.
    pub(crate) fn drain_old_part(&mut self, peer_id: PeerId) -> Vec<HistoryLiveUpdate> {
        // Known once the view asked for it, so a chat without an older part costs one look.
        let Some(from) = self.bridge_state().old_part_of(to_data_peer(peer_id)) else {
            return Vec::new();
        };
        let from = from_data_peer(from);
        self.drain_history_delta(from)
            .into_iter()
            .filter_map(|update| update_into_view(peer_id, update))
            .collect()
    }
}

fn update_into_view(shown: PeerId, update: HistoryLiveUpdate) -> Option<HistoryLiveUpdate> {
    use HistoryLiveUpdate as U;
    match update {
        // Nothing is written in the old group any more: what "arrives" is a page the view asked
        // for and gets as a page.
        U::MessageAdded(_) => None,
        U::MessageEdited(m) => Some(U::MessageEdited(Box::new(message_into_view(shown, *m)?))),
        U::MessagesDeleted(ids) => {
            let ids: Vec<MsgId> = ids.into_iter().filter_map(MsgId::to_old_part).collect();
            (!ids.is_empty()).then_some(U::MessagesDeleted(ids))
        }
        U::ReloadRequired => Some(U::ReloadRequired),
        // `LiveSession::unread_of_both` makes one of both groups.
        U::UnreadChanged { .. } => Some(update),
        U::OutboxRead { .. }
        | U::OlderMessagesFound
        | U::LocalMessageSent { .. }
        | U::LocalMessageFailed { .. }
        | U::LocalMessageNotSent(_) => None,
    }
}
