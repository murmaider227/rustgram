//! The direct messages of the channels this account runs: who wrote, as the row of the channel and
//! the badge of the app count them.
//!
//! Port of the counting in `data/data_saved_messages.cpp`, `data/data_saved_sublist.cpp` and
//! `History::chatListUnreadState` for `peer->monoforum()`. Who only writes to a channel has one
//! ordinary chat with it.

use super::*;
use crate::saved::{SAVED_STALE_PER_REQUEST, SavedMessagesState, SavedSublistData};

impl Session {
    /// Whether `peer_id` holds the direct messages of a channel that this account runs
    /// (`PeerData::monoforum`).
    #[must_use]
    pub fn manages_direct_messages(&self, peer_id: PeerId) -> bool {
        let direct = self.peers.get(&peer_id).and_then(Peer::as_channel);
        let link = direct.filter(|direct| direct.is_monoforum());
        link.and_then(|direct| self.channel(direct.monoforum_link?))
            .is_some_and(Channel::can_access_monoforum)
    }

    /// Whose direct message `message` is, when this account runs the channel it was sent to
    /// (`HistoryItem::sublistPeerId` for `amMonoforumAdmin`).
    #[must_use]
    pub fn direct_person(&self, message: &Message) -> Option<PeerId> {
        let person = message.saved_peer_id?;
        self.manages_direct_messages(message.peer_id)
            .then_some(person)
    }

    /// Who wrote to the channel of `peer_id`, when this account runs it.
    pub(super) fn direct_messages(&self, peer_id: PeerId) -> Option<&SavedMessagesState> {
        let people = self.monoforums.get(&peer_id.to_channel()?)?;
        self.manages_direct_messages(peer_id).then_some(people)
    }

    /// Asks for the first people of `peer_id`, whose row is in a chat list now
    /// (`SavedMessages::preloadSublists`).
    pub(super) fn preload_direct_messages(&mut self, peer_id: PeerId) {
        let Some(channel) = peer_id.to_channel() else {
            return;
        };
        if self.manages_direct_messages(peer_id) {
            let people = self.ensure_monoforum(channel);
            if !std::mem::replace(&mut people.preload_asked, true) && !people.is_counted {
                self.direct_requests.insert(peer_id);
            }
        }
    }

    /// Asks what the server knows of `person` in the direct messages `peer_id`
    /// (`SavedMessages::requestSublist`).
    pub fn request_direct(&mut self, peer_id: PeerId, person: PeerId) {
        if let Some(channel) = peer_id.to_channel()
            && self.manages_direct_messages(peer_id)
        {
            self.ensure_monoforum(channel).stale_peers.insert(person);
            self.direct_requests.insert(peer_id);
        }
    }

    /// The loaded message `id` came or was brought back (1), or goes (-1)
    /// (`SavedSublist::changeUnreadCountByMessage`).
    pub(super) fn count_in_direct(&mut self, id: FullMsgId, delta: i32) {
        let Some(message) = self.messages.get(&id) else {
            return;
        };
        let person = message.saved_peer_id;
        let Some((person, channel)) = person.zip(id.peer.to_channel()) else {
            return;
        };
        if message.is_outgoing() || !message.is_regular() || !self.manages_direct_messages(id.peer)
        {
            return;
        }
        let people = self.ensure_monoforum(channel);
        if delta > 0
            && let Some(sublist) = people.sublist_mut(person)
        {
            sublist.top_message_id = sublist.top_message_id.max(Some(id.msg));
        }
        match people.sublist_mut(person) {
            Some(sublist) if id.msg <= sublist.read_inbox_max_id => return,
            Some(SavedSublistData {
                unread_count: Some(count),
                ..
            }) => *count = (*count + delta).max(0),
            // Somebody new, or somebody after the first page.
            _ => {
                self.request_direct(id.peer, person);
                return;
            }
        }
        self.topics_counted(id.peer);
    }

    /// The messages of `person` were read up to `till`, here (`left` stay unread) or on another
    /// device (`SavedSublist::readTill`, `setInboxReadTill`).
    pub fn read_direct_messages(
        &mut self,
        channel: ChannelId,
        person: PeerId,
        till: MsgId,
        left: Option<i32>,
    ) {
        let sublist = self.ensure_monoforum(channel).ensure_sublist(person);
        let is_new = till > sublist.read_inbox_max_id;
        sublist.apply_inbox_read_till(till, left);
        sublist.unread_mark = false;
        let is_known = sublist.unread_count == Some(0) || left.is_some() || !is_new;
        let peer_id = PeerId::from_channel(channel);
        self.changes.send(ChangeEvent::DirectRead {
            peer_id,
            person,
            till,
        });
        if !is_known {
            self.request_direct(peer_id, person);
        }
        self.topics_counted(peer_id);
    }

    /// The first people of `peer_id` are here, or the list was refused: its row counts them.
    pub fn direct_messages_loaded(&mut self, peer_id: PeerId) {
        if let Some(channel) = peer_id.to_channel() {
            self.ensure_monoforum(channel).is_counted = true;
            self.topics_counted(peer_id);
        }
    }

    /// The next channel whose people are to be asked for, leaving out those in `busy`.
    #[must_use]
    pub fn next_direct_request(&self, busy: &BTreeSet<PeerId>) -> Option<PeerId> {
        self.direct_requests.difference(busy).next().copied()
    }

    /// The people of `peer_id` are being asked for: the single ones in the answer, or the first
    /// page when there are none.
    pub fn take_direct_request(&mut self, peer_id: PeerId) -> Vec<PeerId> {
        self.direct_requests.remove(&peer_id);
        let Some(channel) = peer_id.to_channel() else {
            return Vec::new();
        };
        let people = self.ensure_monoforum(channel);
        if !people.is_counted {
            // They are in the first page, or asked for after it.
            return Vec::new();
        }
        let batch = people.take_stale_batch();
        debug_assert!(batch.len() <= SAVED_STALE_PER_REQUEST);
        if !people.stale_peers.is_empty() {
            self.direct_requests.insert(peer_id);
        }
        batch
    }

    /// The server did not answer about `people`: [`Self::retry_direct_request`] asks again.
    pub fn keep_direct_people(&mut self, peer_id: PeerId, people: &[PeerId]) {
        if let Some(channel) = peer_id.to_channel() {
            self.ensure_monoforum(channel).stale_peers.extend(people);
        }
    }

    /// Asks for the people of `peer_id` that wait, or for its first page.
    pub fn retry_direct_request(&mut self, peer_id: PeerId) {
        if let Some(channel) = peer_id.to_channel() {
            let state = self.ensure_monoforum(channel);
            if !state.is_counted || !state.stale_peers.is_empty() {
                self.direct_requests.insert(peer_id);
            }
        }
    }
}
