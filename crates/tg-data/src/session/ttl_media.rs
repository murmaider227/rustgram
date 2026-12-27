//! Self-destructing ("view once" and timed) media.
//!
//! Port of `HistoryItem::isIncomingUnreadMedia`, `markMediaAndMentionRead` (the self-destruct
//! part), `applyMediaContentsRead`, `clearMediaAsExpired` (`history/history_item.cpp`),
//! `ShowTtlMediaAsExpired` (same file) and `Session::checkSelfDestructItems`
//! (`data/data_session.cpp`).
//!
//! An expired attachment stays in the message without its file (id 0, no sizes), exactly like
//! the server sends a self-destructing photo or video that was already viewed.

use super::*;
use crate::message::DocumentData;

/// `ttl_seconds` of media that can be viewed once (`Data::kTimeToLiveSingleView`).
pub const TTL_SINGLE_VIEW: i32 = i32::MAX;

impl Message {
    /// Self-destruct time of this message's photo, video, voice or video message in seconds
    /// ([`TTL_SINGLE_VIEW`] for view-once media), `None` for other messages
    /// (`Data::Media::ttlSeconds`).
    #[must_use]
    pub fn ttl_media_seconds(&self) -> Option<i32> {
        match self.media()? {
            MessageMedia::Photo(photo) => photo.ttl_seconds,
            MessageMedia::Document(document) => document.ttl_seconds,
            _ => None,
        }
        .filter(|&ttl| ttl > 0)
    }

    /// This copy replaces `stored`. It may be older (a `getDifference` of a slow server that
    /// arrives after the media was viewed), and viewed media does not become unread again or get
    /// its file back.
    pub(super) fn keep_ttl_media_viewed(&mut self, stored: &Self) {
        if stored.ttl_media_seconds().is_none()
            || stored.flags.contains(MessageFlags::MEDIA_IS_UNREAD)
            || self.ttl_media_seconds().is_none()
        {
            return;
        }
        self.flags.remove(MessageFlags::MEDIA_IS_UNREAD);
        if stored.ttl_media_cleared() {
            self.content = stored.content.clone();
        }
    }

    /// The message comes from the server, which may not know yet that its media was viewed here.
    /// `counting`: its countdown still runs, so it can be looked at until that ends.
    pub(super) fn apply_ttl_media_viewed(&mut self, counting: bool) {
        if self.is_outgoing() || self.ttl_media_seconds().is_none() {
            return;
        }
        self.flags.remove(MessageFlags::MEDIA_IS_UNREAD);
        if !counting {
            let _ = self.clear_ttl_media();
        }
    }

    /// Drops the file and the caption, and returns the media that was there.
    fn clear_ttl_media(&mut self) -> Option<MessageMedia> {
        let MessageContent::Regular { text, media } = &mut self.content else {
            return None;
        };
        let cleared = match &*media {
            MessageMedia::Photo(photo) => MessageMedia::Photo(Box::new(PhotoData {
                ttl_seconds: photo.ttl_seconds,
                ..PhotoData::default()
            })),
            MessageMedia::Document(document) => MessageMedia::Document(Box::new(DocumentData {
                kind: document.kind,
                ttl_seconds: document.ttl_seconds,
                ..DocumentData::default()
            })),
            _ => return None,
        };
        *text = Default::default();
        Some(std::mem::replace(media, cleared))
    }

    /// Whether the self-destructing attachment lost its file (viewed, or its time ran out).
    fn ttl_media_cleared(&self) -> bool {
        message_media_key(self) == Some(0)
    }
}

impl Session {
    /// Whether the self-destructing media of `message` can no longer be opened at `now`: its
    /// file is gone, or it was received, viewed and its countdown is over
    /// (`ShowTtlMediaAsExpired`).
    #[must_use]
    pub fn ttl_media_expired(&self, message: &Message, now: TimeId) -> bool {
        if message.ttl_media_seconds().is_none() {
            return false;
        }
        message.ttl_media_cleared()
            || (!message.is_outgoing()
                && !message.flags.contains(MessageFlags::MEDIA_IS_UNREAD)
                && self
                    .ttl_media_destroy_at(message.full_id())
                    .is_none_or(|at| at <= now))
    }

    /// When the opened timed media of `id` is destroyed (`HistoryItem::mediaDestroyAt`).
    #[must_use]
    pub fn ttl_media_destroy_at(&self, id: FullMsgId) -> Option<TimeId> {
        self.ttl_destroy_at.get(&id).copied()
    }

    /// The user saw the first frame, or heard the first sound, of received self-destructing
    /// media: it is viewed from now on, and timed media starts its countdown. Returns `false`
    /// when there is nothing to report to the server (sent, already viewed or other media).
    pub fn ttl_media_opened(&mut self, id: FullMsgId, now: TimeId) -> bool {
        let Some(message) = self.messages.get(&id) else {
            return false;
        };
        let Some(ttl) = message.ttl_media_seconds() else {
            return false;
        };
        if message.is_outgoing() || !message.flags.contains(MessageFlags::MEDIA_IS_UNREAD) {
            return false;
        }
        let _ = self.mark_messages_contents_read(Some(id.peer), &[id.msg]);
        self.ttl_viewed.insert(id);
        if ttl != TTL_SINGLE_VIEW {
            self.ttl_destroy_at.insert(id, now.saturating_add(ttl));
        }
        true
    }

    /// `ids` were viewed before the program was started again, and the server may not know it: they
    /// stay viewed whenever they are loaded. Returns the media removed from loaded messages.
    pub fn restore_viewed_ttl_media(&mut self, ids: &[FullMsgId]) -> Vec<MessageMedia> {
        let mut removed = Vec::new();
        for &id in ids {
            self.ttl_viewed.insert(id);
            let received = self
                .messages
                .get(&id)
                .is_some_and(|m| m.ttl_media_seconds().is_some() && !m.is_outgoing());
            if received {
                let _ = self.mark_messages_contents_read(Some(id.peer), &[id.msg]);
                removed.extend(self.expire_ttl_media(id));
            }
        }
        removed
    }

    /// The contents of `ids` were read on another device, or by the other side
    /// (`updateReadMessagesContents`): view-once media expires at once, timed media `ttl`
    /// seconds after `read_date` (`HistoryItem::applyMediaContentsRead`). Returns the ids not
    /// loaded, like [`Self::mark_messages_contents_read`].
    pub fn apply_contents_read_elsewhere(
        &mut self,
        peer_id: Option<PeerId>,
        ids: &[MsgId],
        read_date: Option<TimeId>,
        now: TimeId,
    ) -> Vec<MsgId> {
        let unread_ttl: Vec<(FullMsgId, i32)> = ids
            .iter()
            .filter_map(|&msg_id| {
                let peer = peer_id.or_else(|| self.non_channel_messages.get(&msg_id).copied())?;
                let message = self.messages.get(&FullMsgId::new(peer, msg_id))?;
                let ttl = message.ttl_media_seconds()?;
                message
                    .flags
                    .contains(MessageFlags::MEDIA_IS_UNREAD)
                    .then(|| (message.full_id(), ttl))
            })
            .collect();
        let unknown = self.mark_messages_contents_read(peer_id, ids);
        for (id, ttl) in unread_ttl {
            let destroy_at = read_date
                .filter(|&date| date > 0 && ttl != TTL_SINGLE_VIEW)
                .map(|date| date.saturating_add(ttl))
                .filter(|&at| at > now);
            if let Some(at) = destroy_at {
                self.ttl_destroy_at.insert(id, at);
            } else {
                let _ = self.expire_ttl_media(id);
            }
        }
        unknown
    }

    /// Drops the file and the caption of `id`'s self-destructing media
    /// (`HistoryItem::clearMediaAsExpired`). Returns the media that was there, so its cached
    /// copies can be removed too.
    pub fn expire_ttl_media(&mut self, id: FullMsgId) -> Option<MessageMedia> {
        self.ttl_destroy_at.remove(&id);
        let message = self.messages.get(&id)?;
        message.ttl_media_seconds()?;
        if message.ttl_media_cleared() {
            return None;
        }
        let removed = self.message_mut(id)?.clear_ttl_media()?;
        self.changes.message_updated(id, MessageUpdateFlags::EDITED);
        self.sync_dialog_lists(id.peer);
        Some(removed)
    }

    /// Whether an opened timed media is due at `now` ([`Self::expire_due_ttl_media`]).
    #[must_use]
    pub fn has_due_ttl_media(&self, now: TimeId) -> bool {
        self.ttl_destroy_at.values().any(|&at| at <= now)
    }

    /// Expires every opened timed media whose countdown ended by `now` and returns the media
    /// that was removed (`Session::checkSelfDestructItems`).
    pub fn expire_due_ttl_media(&mut self, now: TimeId) -> Vec<MessageMedia> {
        let due: Vec<FullMsgId> = self
            .ttl_destroy_at
            .iter()
            .filter_map(|(&id, &at)| (at <= now).then_some(id))
            .collect();
        due.into_iter()
            .filter_map(|id| self.expire_ttl_media(id))
            .collect()
    }
}
