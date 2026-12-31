//! "Clear history" and "Delete chat" with the `DeleteMessagesBox` "also delete for" choice.
//!
//! Port origin: `Telegram/SourceFiles/apiwrap.cpp` (`ApiWrap::clearHistory`,
//! `ApiWrap::deleteConversation`, `ApiWrap::deleteHistory`),
//! `Telegram/SourceFiles/data/data_histories.cpp` (`Histories::deleteAllMessages`) and
//! `Telegram/SourceFiles/data/data_peer.cpp` (`PeerData::canRevokeFullHistory`).

use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::stand_in::types::{FilterId, PeerId};
use tg_data::{ChatFilterFlags, Peer};
use tg_tl::functions as tl_fns;

use crate::convert::to_data_peer;
use crate::session::LiveSession;

/// `PeerData::canRevokeFullHistory`: another user (not a bot unless support, not deleted), or a
/// basic group / supergroup the account created.
pub(crate) fn can_revoke_full_history(live: &LiveSession, peer_id: PeerId) -> bool {
    let data_peer = to_data_peer(peer_id);
    let limits = HistoryBackend::revoke_limits(live);
    live.read_session(|s| match s.peer(data_peer) {
        // `revokePrivateInbox && revokePrivateTimeLimit == 0x7FFFFFFF`.
        Some(Peer::User(u)) => {
            limits.private_inbox
                && limits.private_time_limit == i32::MAX
                && !u.is_self()
                && (!u.is_bot() || u.is_support())
                && !u.is_inaccessible()
        }
        Some(Peer::Chat(chat)) => chat.am_creator(),
        Some(Peer::Channel(ch)) => ch.is_megagroup() && ch.am_creator(),
        None => false,
    })
}

/// `CanDeleteChatForEveryone` (`boxes/moderate_messages_box.cpp`): a channel the account
/// created (`ChannelData::canDelete`, not a monoforum), else `canRevokeFullHistory`.
pub(crate) fn can_delete_chat_for_everyone(live: &LiveSession, peer_id: PeerId) -> bool {
    let data_peer = to_data_peer(peer_id);
    let channel = live.read_session(|s| match s.peer(data_peer) {
        Some(Peer::Channel(ch)) => Some(ch.am_creator() && !ch.is_monoforum()),
        _ => None,
    });
    channel.unwrap_or_else(|| can_revoke_full_history(live, peer_id))
}

/// `FiltersWithChat`: folders whose included chats list `peer_id` and that stay valid without
/// it (`ChatFilter::withoutAlways`, `CanRemoveFromChatFilter`: another included chat or a rule
/// besides "exclude read / archived / muted").
pub(crate) fn folders_including_peer(live: &LiveSession, peer_id: PeerId) -> Vec<FilterId> {
    let data_peer = to_data_peer(peer_id);
    live.read_session(|s| {
        let ignored =
            ChatFilterFlags::NO_READ | ChatFilterFlags::NO_ARCHIVED | ChatFilterFlags::NO_MUTED;
        s.filters()
            .list()
            .iter()
            .filter(|f| {
                f.always.contains(&data_peer)
                    && (f.always.len() > 1 || !(f.flags - ignored).is_empty())
                    && s.filter_contains(f, data_peer)
            })
            .map(|f| FilterId(f.id))
            .collect()
    })
}

/// `RemoveChatFromFilters`: removes `peer_id` from the included chats of every folder of
/// [`folders_including_peer`] and sends each changed folder (`messages.updateDialogFilter`).
pub(crate) fn remove_peer_from_all_folders(live: &LiveSession, peer_id: PeerId) {
    remove_peer_from_folders(live, peer_id, folders_including_peer(live, peer_id));
}

/// [`remove_peer_from_all_folders`] for folders that were found before.
pub(crate) fn remove_peer_from_folders(
    live: &LiveSession,
    peer_id: PeerId,
    folders: Vec<FilterId>,
) {
    let data_peer = to_data_peer(peer_id);
    for filter_id in folders {
        let updated = live.read_session(|s| {
            let mut f = s.filters().get(filter_id.0)?.clone();
            f.always.remove(&data_peer).then_some(())?;
            Some((f.clone(), crate::session::data_filter_to_tl(&f, s)))
        });
        let Some((filter, tl_filter)) = updated else {
            continue;
        };
        live.write_session(|s| s.set_filter(filter.clone()));
        // tdesktop sends it without a fail handler (`RemoveChatFromFilters`).
        let filter_id = filter.id;
        live.queue_background_rpc(
            tl_fns::messages::UpdateDialogFilter {
                id: filter.id,
                filter: Some(tl_filter),
            },
            move |error| tracing::debug!(filter_id, %error, "messages.updateDialogFilter failed"),
        );
    }
    live.bridge.state().notify_ui();
}

/// `UserData::firstName` of user `peer_id`.
pub(crate) fn peer_first_name(live: &LiveSession, peer_id: PeerId) -> Option<String> {
    let data_peer = to_data_peer(peer_id);
    live.read_session(|s| match s.peer(data_peer) {
        Some(Peer::User(u)) if !u.first_name.is_empty() => Some(u.first_name.clone()),
        _ => None,
    })
}

/// `ApiWrap::clearHistory(peer, revoke)`: `channels.deleteHistory` (`for_everyone` when
/// `revoke`) for supergroups and channels, `messages.deleteHistory` with `just_clear` (and
/// `revoke`) for the rest, then clears the loaded messages locally.
pub(crate) fn clear_history_for(
    live: &LiveSession,
    peer_id: PeerId,
    revoke: bool,
) -> Result<(), String> {
    live.clear_chat(peer_id, revoke)?;
    clear_old_part(live, peer_id, revoke)
}

/// `ApiWrap::deleteHistory` with `migrateFrom`: what is cleared in a supergroup is cleared in the
/// basic group it came from, or its messages would stay in the view. With topics too: they show no
/// old messages, but the messages would be back when topics are switched off.
pub(crate) fn clear_old_part(
    live: &LiveSession,
    peer_id: PeerId,
    revoke: bool,
) -> Result<(), String> {
    match HistoryBackend::migrated_from(live, peer_id) {
        Some(from) => live.clear_chat(from, revoke),
        None => Ok(()),
    }
}
