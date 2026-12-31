//! The line "{who} added you to this channel" and the question to the server it is made from.
//!
//! Port of `GenerateJoinedText` (`history/history_item_helpers.cpp`) and
//! `ChatParticipants::requestSelf` (`api/api_chat_participants.cpp`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tg_api::channels::{
    ChannelParticipantKind, build_get_participant, channel_participant_from_tl,
};
use tg_api::convert::{apply_tl_users_and_chats, input_channel_for};
use tg_app_core::history::backend::HistoryMessage;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_data::{ChannelId, JoinedAs, Message, PeerId as DataPeerId, ServiceAction, Session};
use tg_lang::tr;
use tg_tl::enums as tl_enums;

use crate::convert::{message_to_history_message, to_data_peer};
use crate::session::LiveSession;

/// How long a question without an answer counts as asked.
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// When the server was asked about a channel.
pub(crate) type JoinedAsked = HashMap<ChannelId, Instant>;

/// The words of the line (`GenerateJoinedText`).
pub(crate) fn text(session: &Session, peer: DataPeerId, joined: JoinedAs) -> String {
    let name = |id| session.user(id).map(|user| user.common.name.clone());
    let who = name(joined.inviter).unwrap_or_default();
    let is_group = session
        .peer(peer)
        .and_then(tg_data::Peer::as_channel)
        .is_some_and(tg_data::Channel::is_megagroup);
    let is_own = joined.inviter == session.self_user_id();
    match (is_own, is_group, joined.via_request) {
        (false, true, _) => tr::lng_action_add_you_group(&who),
        (false, false, _) => tr::lng_action_add_you(&who),
        (true, true, true) => tr::lng_action_you_joined_by_request(),
        (true, true, false) => tr::lng_action_user_joined(&who),
        (true, false, true) => tr::lng_action_you_joined_by_request_channel(),
        (true, false, false) => tr::lng_action_you_joined(),
    }
}

/// The line as a message of the chat.
pub(crate) fn message(session: &Session, peer_id: PeerId) -> Option<HistoryMessage> {
    let peer = to_data_peer(peer_id);
    let joined = session.joined_line(peer)?;
    let action = ServiceAction::CustomAction {
        message: text(session, peer, joined),
    };
    let from = DataPeerId::from_user(joined.inviter);
    let line = Message::new_service(peer, tg_data::MsgId(1), Some(from), joined.date, action);
    let mut line = message_to_history_message(session, &line);
    (line.id, line.outgoing, line.is_read) = (MsgId::JOINED_LINE, false, true);
    Some(line)
}

/// Whether to ask how the account got into the channel. In the list of chats only for one without
/// newer messages: the line is not to be seen there otherwise (`History::applyDialog`).
fn is_wanted(session: &Session, peer: DataPeerId, is_open: bool) -> Option<ChannelId> {
    let channel = session.peer(peer)?.as_channel()?;
    if channel.joined_known || channel.am_creator() || !channel.am_in() || channel.is_monoforum() {
        return None;
    }
    let is_last = || {
        let top = session.history(peer)?.top_message_id?;
        let top = session.message(tg_data::FullMsgId::new(peer, top))?;
        Some(top.date <= channel.date)
    };
    (is_open || is_last().unwrap_or(false)).then(|| channel.channel_id())
}

/// Asks how the account got into the channels among `peers` it is not known of.
pub(crate) fn ask(live: &LiveSession, peers: &[DataPeerId], is_open: bool) {
    let wanted: Vec<_> = live.read_session(|s| {
        let wanted = peers.iter().filter_map(|&peer| is_wanted(s, peer, is_open));
        wanted.map(|id| (id, input_channel_for(s, id))).collect()
    });
    for (id, channel) in wanted {
        let now = Instant::now();
        let is_new = live.cache.lock().is_ok_and(|mut cache| {
            let before = cache.joined_asked.get(&id);
            let is_new = before.is_none_or(|at| now.duration_since(*at) > ASK_AGAIN);
            if is_new {
                cache.joined_asked.insert(id, now);
            }
            is_new
        });
        if !is_new || matches!(channel, tl_enums::InputChannel::Empty) {
            continue;
        }
        let request = build_get_participant(channel, tl_enums::InputPeer::Self_);
        let asker = live.clone();
        live.queue_background_rpc_then(
            request,
            move |answer| {
                let tl_enums::channels::ChannelParticipant::ChannelParticipant(answer) = answer;
                asker.write_session(|s| {
                    apply_tl_users_and_chats(s, &answer.users, &answer.chats);
                    let own = channel_participant_from_tl(&answer.participant);
                    let joined = match own.kind {
                        ChannelParticipantKind::Creator => None,
                        _ if own.is_self => own.inviter_id,
                        _ => None,
                    };
                    let joined = joined.map(|inviter| JoinedAs {
                        inviter,
                        date: own.date,
                        via_request: own.via_request,
                    });
                    s.set_joined_as(id, joined);
                });
                asker.bridge_state().notify_ui();
            },
            |error| tracing::debug!(%error, "channels.getParticipant about the own account failed"),
        );
    }
}
