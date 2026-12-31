//! The line "{who} added you to this channel": no message of the server, the program makes it from
//! how the account got in.
//!
//! Port of `History::insertJoinedMessage`, `History::checkLocalMessages` (`history/history.cpp`)
//! and `HistoryItem::processAction` (`history/history_item.cpp`).

use super::*;
use crate::message::ServiceAction;
use crate::peer::JoinedAs;

impl Session {
    /// Takes over how the account got into `channel`; `None` when the server does not say.
    pub fn set_joined_as(&mut self, channel: ChannelId, joined: Option<JoinedAs>) {
        let peer_id = PeerId::from_channel(channel);
        let Some(Peer::Channel(known)) = self.peers.get_mut(&peer_id) else {
            return;
        };
        (known.joined, known.joined_known) = (joined, true);
        if let Some(line) = self.joined_line(peer_id)
            && let Some(history) = self.histories.get_mut(&peer_id)
            && line.date >= history.chat_list_time_id
        {
            history.chat_list_time_id = line.date;
            self.sync_dialog_lists(peer_id);
        }
        self.changes
            .peer_updated(peer_id, PeerUpdateFlags::FULL_INFO);
        self.changes
            .history_updated(peer_id, HistoryUpdateFlags::UNREAD_VIEW);
    }

    /// How the account got into the chat, when a line of its own tells of it.
    #[must_use]
    pub fn joined_line(&self, peer_id: PeerId) -> Option<JoinedAs> {
        let channel = self.peers.get(&peer_id)?.as_channel()?;
        let joined = channel.joined.filter(|_| channel.am_in())?;
        let told = channel
            .mg_info
            .as_ref()
            .is_some_and(|info| info.joined_message_found);
        // The basic group it was tells of that.
        let was_group = channel.is_megagroup()
            && self.migrated_from(peer_id).is_some()
            && self.message(FullMsgId::new(peer_id, MsgId(1))).is_some();
        let is_known = self
            .user(joined.inviter)
            .is_some_and(|user| !user.common.name.is_empty());
        (!channel.is_monoforum() && !told && !was_group && is_known).then_some(joined)
    }

    /// The same when it is the last thing in the chat, and so what the list of chats shows
    /// (`History::setLastMessage` of the line).
    #[must_use]
    pub fn joined_line_is_last(&self, peer_id: PeerId) -> Option<JoinedAs> {
        let line = self.joined_line(peer_id)?;
        let history = self.histories.get(&peer_id)?;
        let top = history
            .top_message_id
            .and_then(|id| self.message(FullMsgId::new(peer_id, id)));
        match top {
            Some(top) => top.date <= line.date,
            None => history.top_message_id.is_none(),
        }
        .then_some(line)
    }

    /// A message of a supergroup that says that the account joined takes the place of the line.
    pub(super) fn note_joined_message(&mut self, message: &Message) {
        let own = self.self_user_id();
        let is_own = message.from_id == Some(PeerId::from_user(own));
        let tells = match message.service_action() {
            Some(ServiceAction::ChatAddUser { users }) => users.contains(&own),
            Some(
                ServiceAction::ChatJoinedByLink { .. }
                | ServiceAction::ChatJoinedByRequest
                | ServiceAction::ChatJoinedViaCommunity { .. },
            ) => is_own,
            _ => false,
        };
        if tells
            && let Some(Peer::Channel(channel)) = self.peers.get_mut(&message.peer_id)
            && channel.is_megagroup()
        {
            channel.ensure_mg_info().joined_message_found = true;
        }
    }
}
