//! Which channel a pull past the end of an open channel leads to (`FindNextUnreadChannel` in
//! `history/history_view_pull_to_next_channel.cpp`).

use tg_app_core::dialogs::backend::{DialogListQuery, DialogsBackend};
use tg_app_core::stand_in::types::{FilterId, PeerId};
use tg_app_history::history::pull_to_next_channel::NextUnreadChannelHint;

/// The first channel with unread messages, muted or not, in the order of the lists: the open
/// folder, the other folders, all chats, the archive. `shown` leaves out chats that cannot be
/// opened and the promoted one.
pub fn next_unread_channel(
    backend: &dyn DialogsBackend,
    active: FilterId,
    current: PeerId,
    shown: impl Fn(PeerId) -> bool,
) -> Option<NextUnreadChannelHint> {
    let folders = backend.chat_folders();
    let others = folders.iter().map(|folder| folder.id);
    let others = others.filter(|&id| id != active && id != FilterId::ALL);
    let all = (active != FilterId::ALL).then_some(FilterId::ALL);
    let lists = std::iter::once(active).chain(others).chain(all);
    let lists = lists
        .map(DialogListQuery::Filter)
        .chain(std::iter::once(DialogListQuery::Archive));
    let shown = |peer| peer != current && shown(peer);
    lists
        .filter_map(|list| backend.first_unread_channel(list, &shown))
        .next()
        .map(|row| NextUnreadChannelHint {
            peer_id: row.peer_id,
            title: row.title,
            unread_count: row.badges.unread_counter.max(0) as u32,
            color_index: row.color_index,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_session::MockSession;
    use tg_app_core::dialogs::backend::DialogPeerKind;

    fn channels(backend: &dyn DialogsBackend, list: DialogListQuery) -> Vec<PeerId> {
        let rows = backend.dialog_slice(list, 0, usize::MAX).entries;
        let unread = rows
            .into_iter()
            .filter(|row| row.kind == DialogPeerKind::Channel && row.badges.unread_counter > 0);
        unread.map(|row| row.peer_id).collect()
    }

    #[test]
    fn the_first_unread_channel_of_the_list_comes_next_and_then_the_archive() {
        let mock = MockSession::new(true).handle();
        let main = channels(&mock, DialogListQuery::Filter(FilterId::ALL));
        let first = *main.first().expect("an unread channel in the demo");
        let next = |current, shown: &dyn Fn(PeerId) -> bool| {
            next_unread_channel(&mock, FilterId::ALL, current, shown).map(|hint| hint.peer_id)
        };
        assert_eq!(next(PeerId::ZERO, &|_| true), Some(first));
        assert_ne!(next(first, &|_| true), Some(first), "not the open one");
        let archived = channels(&mock, DialogListQuery::Archive);
        let rest = next(PeerId::ZERO, &|peer| !main.contains(&peer));
        assert_eq!(rest, archived.first().copied());
        assert_eq!(next(PeerId::ZERO, &|_| false), None);
    }
}
