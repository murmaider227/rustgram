//! The places a message list can show, and how such a list reads its messages: the chat itself, a
//! topic, comments, one chat of Saved Messages, the direct messages of a channel, and scheduled
//! messages. Every place uses the same list widget (`HistoryView::ListWidget`); what differs is
//! where its pages come from and what "read" means there (`ListDelegate::listSource`,
//! `ListDelegate::listMarkReadTill`).
//!
//! A place is a [`SendPlace`]: peer, thread and kind. The messages of comments live in the
//! discussion group and not in the channel, see [`HistoryBackend::place_peer`].

use crate::history::backend::{
    HistoryBackend, HistoryMessage, HistorySlice, Loadable, SendPlace, ServiceAction,
};
use crate::history::sections_model::ThreadKey;
use crate::stand_in::types::{MsgId, PeerId};

/// Id of the line under the post in comments (`RepliesList::_divider`). No message has it.
pub const COMMENTS_DIVIDER_ID: MsgId = MsgId(i32::MIN + 7);

impl SendPlace {
    /// The plain history of a chat.
    #[must_use]
    pub const fn chat(peer_id: PeerId) -> Self {
        Self::thread(ThreadKey::Main(peer_id))
    }

    /// Whether this is the plain history of a chat.
    #[must_use]
    pub const fn is_chat(&self) -> bool {
        !self.scheduled && matches!(self.thread, ThreadKey::Main(_))
    }
}

/// Which messages of a place are asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageAt {
    /// Around this message, or [`MsgId::SHOW_AT_END`] / [`MsgId::SHOW_AT_UNREAD`].
    Around(MsgId),
    /// Older than this message.
    Before(MsgId),
    /// Newer than this message.
    After(MsgId),
}

/// The messages a list already holds, for [`HistoryBackend::place_now`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldRange {
    /// How many messages are held.
    pub count: usize,
    /// The oldest server message held.
    pub first: MsgId,
    /// The newest server message held; `None` when the list reaches the newest message, so what
    /// came since belongs to it.
    pub last: Option<MsgId>,
}

/// A page cut out of `all`, the complete messages of a place from oldest to newest.
#[must_use]
pub fn page_of(all: &[HistoryMessage], at: PageAt, before: usize, after: usize) -> HistorySlice {
    let position = |id: MsgId| all.iter().position(|m| m.id == id);
    // A message that is gone: where it would be.
    let nearest = |id: MsgId| {
        position(id).unwrap_or_else(|| {
            all.iter()
                .position(|m| m.id.0 > id.0 && m.id != COMMENTS_DIVIDER_ID)
                .unwrap_or(all.len())
        })
    };
    let (from, to) = match at {
        PageAt::Around(id) if !id.is_regular() || id == MsgId::SHOW_AT_END => {
            (all.len().saturating_sub(before + after), all.len())
        }
        PageAt::Around(id) => {
            let index = nearest(id);
            (
                index.saturating_sub(before),
                (index + after + 1).min(all.len()),
            )
        }
        PageAt::Before(id) => {
            let index = nearest(id);
            (index.saturating_sub(before), index)
        }
        PageAt::After(id) => {
            let index = position(id).map_or_else(|| nearest(id), |i| i + 1);
            (index, (index + after).min(all.len()))
        }
    };
    HistorySlice {
        messages: all[from..to].to_vec(),
        loaded_at_top: from == 0,
        loaded_at_bottom: to == all.len(),
        total_count: all.len(),
        first_unread_id: None,
        unread_count: 0,
    }
}

fn everything(messages: Vec<HistoryMessage>) -> HistorySlice {
    HistorySlice {
        total_count: messages.len(),
        messages,
        loaded_at_top: true,
        loaded_at_bottom: true,
        first_unread_id: None,
        unread_count: 0,
    }
}

/// What `held` covers of `all`, as it is now.
#[must_use]
pub fn held_of(all: &[HistoryMessage], held: HeldRange) -> HistorySlice {
    let from = all
        .iter()
        .position(|m| m.id == held.first || (m.id.0 > held.first.0))
        .unwrap_or(all.len());
    let to = held.last.map_or(all.len(), |last| {
        all.iter()
            .rposition(|m| m.id.is_regular() && m.id.0 <= last.0)
            .map_or(from, |i| i + 1)
            .max(from)
    });
    // The first message held may be the one that was deleted: then the list starts at the next.
    HistorySlice {
        messages: all[from..to].to_vec(),
        loaded_at_top: from == 0,
        loaded_at_bottom: to == all.len(),
        total_count: all.len(),
        first_unread_id: None,
        unread_count: 0,
    }
}

/// The line between a post and its comments (`RepliesList::injectRootDivider`).
#[must_use]
pub fn comments_divider(root: &HistoryMessage, any_comments: bool) -> HistoryMessage {
    let text = if any_comments {
        tg_lang::tr::lng_replies_discussion_started()
    } else {
        tg_lang::tr::lng_replies_no_comments()
    };
    HistoryMessage {
        id: COMMENTS_DIVIDER_ID,
        peer_id: root.peer_id,
        from_id: root.peer_id,
        date_unix: root.date_unix,
        is_read: true,
        service: Some(ServiceAction::Custom(text)),
        ..HistoryMessage::default()
    }
}

/// The complete list of comments: the post, the line and the comments.
#[must_use]
pub fn comments_with_root(
    root: HistoryMessage,
    comments: Vec<HistoryMessage>,
) -> Vec<HistoryMessage> {
    let divider = comments_divider(&root, !comments.is_empty());
    let mut all = Vec::with_capacity(comments.len() + 2);
    all.push(root);
    all.push(divider);
    all.extend(comments);
    all
}

/// The complete messages of a place from the reads that return all of them: what the default
/// [`HistoryBackend::place_page`] cuts its pages from. `None` for the plain chat, and while the
/// post of comments is not known.
pub fn whole_place<B: HistoryBackend + ?Sized>(
    backend: &B,
    place: SendPlace,
) -> Option<Vec<HistoryMessage>> {
    if place.scheduled {
        let topic = match place.thread {
            ThreadKey::Topic { topic_root_id, .. } => Some(topic_root_id),
            _ => None,
        };
        let mut all = backend.scheduled_messages(place.thread.peer_id(), topic);
        for message in &mut all {
            // The time it goes out is its time in this list.
            message.date_unix = message.extra.scheduled_date.unwrap_or(message.date_unix);
        }
        return Some(all);
    }
    match place.thread {
        ThreadKey::Main(_) => None,
        ThreadKey::Topic {
            peer_id,
            topic_root_id,
        } => Some(backend.load_topic_messages(peer_id, topic_root_id)),
        ThreadKey::Replies {
            peer_id,
            root_msg_id,
        } => backend
            .replies_root_and_comments(peer_id, root_msg_id)
            .map(|(root, comments)| comments_with_root(root, comments)),
        ThreadKey::SavedSublist {
            peer_id,
            sublist_peer_id,
        } => {
            let direct = backend
                .as_layer233_extras()
                .filter(|_| {
                    backend
                        .peer_info(peer_id)
                        .is_none_or(|info| !info.summary.is_saved_messages)
                })
                .map(|extras| extras.monoforum_sublist_messages(peer_id, sublist_peer_id));
            Some(
                direct.unwrap_or_else(|| {
                    backend.load_saved_sublist_messages(peer_id, sublist_peer_id)
                }),
            )
        }
    }
}

/// The default [`HistoryBackend::place_page`].
pub fn default_place_page<B: HistoryBackend + ?Sized>(
    backend: &B,
    place: SendPlace,
    at: PageAt,
    before: usize,
    after: usize,
) -> Loadable<HistorySlice> {
    if place.is_chat() {
        let peer_id = place.thread.peer_id();
        return match at {
            PageAt::Around(id) => backend.try_load_slice_around(peer_id, id, before, after),
            PageAt::Before(id) => backend.try_load_slice_before(peer_id, id, before),
            PageAt::After(id) => backend.try_load_slice_after(peer_id, id, after),
        };
    }
    whole_place(backend, place).map_or(Loadable::Failed, |all| {
        // Scheduled messages are in the order of their time, and all of them are known.
        if place.scheduled {
            return Loadable::Ready(everything(all));
        }
        Loadable::Ready(page_of(&all, at, before, after))
    })
}

/// The default [`HistoryBackend::place_now`].
pub fn default_place_now<B: HistoryBackend + ?Sized>(
    backend: &B,
    place: SendPlace,
    held: HeldRange,
) -> Option<HistorySlice> {
    if place.scheduled {
        return whole_place(backend, place).map(everything);
    }
    if !place.is_chat() {
        return whole_place(backend, place).map(|all| held_of(&all, held));
    }
    let peer_id = place.thread.peer_id();
    let newest = held.last.unwrap_or(MsgId::SHOW_AT_END);
    backend
        .try_load_slice_around(peer_id, newest, held.count + ROOM_FOR_NEW, 0)
        .ready()
        .map(|slice| {
            let total_count = slice.total_count;
            let (first_unread_id, unread_count) = (slice.first_unread_id, slice.unread_count);
            HistorySlice {
                total_count,
                first_unread_id,
                unread_count,
                ..held_of(&slice.messages, held)
            }
        })
}

/// Messages that may have come since a list was compared the last time.
pub const ROOM_FOR_NEW: usize = 50;

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(ids: &[i32]) -> Vec<HistoryMessage> {
        ids.iter()
            .map(|&id| HistoryMessage {
                id: MsgId(id),
                ..HistoryMessage::default()
            })
            .collect()
    }

    fn ids(slice: &HistorySlice) -> Vec<i32> {
        slice.messages.iter().map(|m| m.id.0).collect()
    }

    #[test]
    fn pages_are_cut_around_before_and_after() {
        let all = messages(&[1, 3, 5, 7, 9, -4]);
        let end = page_of(&all, PageAt::Around(MsgId::SHOW_AT_END), 2, 1);
        assert_eq!(ids(&end), [7, 9, -4]);
        assert!(end.loaded_at_bottom && !end.loaded_at_top);
        let around = page_of(&all, PageAt::Around(MsgId(5)), 1, 1);
        assert_eq!(ids(&around), [3, 5, 7]);
        // A message that was deleted: the page is around where it was.
        assert_eq!(ids(&page_of(&all, PageAt::Around(MsgId(6)), 1, 0)), [5, 7]);
        let before = page_of(&all, PageAt::Before(MsgId(5)), 40, 0);
        assert_eq!(ids(&before), [1, 3]);
        assert!(before.loaded_at_top && !before.loaded_at_bottom);
        let after = page_of(&all, PageAt::After(MsgId(7)), 0, 40);
        assert_eq!(ids(&after), [9, -4]);
        assert!(after.loaded_at_bottom);
    }

    #[test]
    fn a_held_range_grows_only_at_its_open_end() {
        let all = messages(&[1, 3, 5, 7, 9, -4]);
        let open = HeldRange {
            count: 3,
            first: MsgId(5),
            last: None,
        };
        assert_eq!(ids(&held_of(&all, open)), [5, 7, 9, -4]);
        let closed = HeldRange {
            count: 2,
            first: MsgId(2),
            last: Some(MsgId(5)),
        };
        assert_eq!(ids(&held_of(&all, closed)), [3, 5]);
        let gone = HeldRange {
            count: 2,
            first: MsgId(11),
            last: Some(MsgId(12)),
        };
        assert!(held_of(&all, gone).messages.is_empty());
    }
}
