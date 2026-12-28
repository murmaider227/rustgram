//! What kinds of files the current user can send into a chat, with the note tdesktop shows when not.
//!
//! Port of `Data::RestrictionError` (`data/data_chat_participant_status.cpp`).

use tg_app_core::history::file_sending::FileSendRights;
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::PeerId;
use tg_data::{ChatBannedRights, Peer, RestrictionCheckResult, SendCheckContext};
use tg_history::datetime::{LocalDateTime, format_date_short, format_time_short};
use tg_lang::tr;

use crate::convert::to_data_peer;
use crate::session::LiveSession;

/// The three notes of one kind: for this user until a time, for this user, for everyone.
struct Notes {
    until: fn(&str, &str) -> String,
    explicit: fn() -> String,
    everyone: fn() -> String,
}

impl LiveSession {
    pub(crate) fn file_send_rights_live(
        &self,
        peer_id: PeerId,
        thread: Option<ThreadKey>,
    ) -> FileSendRights {
        let target = match thread {
            Some(thread @ ThreadKey::Replies { .. }) => {
                self.resolve_thread_send_target(peer_id, Some(thread), None, None)
                    .0
            }
            _ => peer_id,
        };
        self.read_session(|s| {
            let ctx = s.send_context();
            let id = to_data_peer(target);
            let Some(peer) = s.peer(id) else {
                return FileSendRights {
                    read_only: true,
                    ..FileSendRights::default()
                };
            };
            let topic_closed = matches!(thread, Some(ThreadKey::Topic { topic_root_id, .. })
                if s.forum_topic(id, crate::convert::to_data_msg(topic_root_id))
                    .is_some_and(|topic| topic.closed && !topic.my)
                    && !peer.as_channel().is_some_and(tg_data::Channel::has_admin_rights));
            let mut rights = rights_of(peer, ctx);
            rights.read_only = topic_closed
                || (rights.nothing_allowed().is_none()
                    && !peer.can_send_any_of(ChatBannedRights::FILES_SEND, false, ctx))
                // Who is not in the group may write nothing, whatever members may send.
                || peer.as_channel().is_some_and(|c| {
                    (c.is_broadcast() && !c.can_post_messages())
                        || (!c.am_in() && !peer.can_send_anything(false, ctx))
                });
            rights
        })
    }
}

fn rights_of(peer: &Peer, ctx: SendCheckContext) -> FileSendRights {
    let note = |right: ChatBannedRights, notes: &Notes| {
        let everyone = match peer.am_restricted(right, ctx) {
            RestrictionCheckResult::Allowed => return None,
            RestrictionCheckResult::WithEveryone => true,
            RestrictionCheckResult::Explicit => false,
        };
        if peer.as_user().is_some() {
            return Some(tr::lng_restricted_send_non_premium(peer.name()));
        }
        if everyone {
            return Some((notes.everyone)());
        }
        let until = peer.as_channel().map_or(0, |c| c.restrictions.until);
        Some(if tg_data::is_restricted_forever(until) {
            (notes.explicit)()
        } else {
            let at = LocalDateTime::from_unix_local(i64::from(until));
            (notes.until)(&format_date_short(at), &format_time_short(at))
        })
    };
    FileSendRights {
        photos: note(
            ChatBannedRights::SEND_PHOTOS,
            &Notes {
                until: |d, t| tr::lng_restricted_send_photos_until(d, t),
                explicit: tr::lng_restricted_send_photos,
                everyone: tr::lng_restricted_send_photos_all,
            },
        ),
        videos: note(
            ChatBannedRights::SEND_VIDEOS,
            &Notes {
                until: |d, t| tr::lng_restricted_send_videos_until(d, t),
                explicit: tr::lng_restricted_send_videos,
                everyone: tr::lng_restricted_send_videos_all,
            },
        ),
        gifs: note(
            ChatBannedRights::SEND_GIFS,
            &Notes {
                until: |d, t| tr::lng_restricted_send_gifs_until(d, t),
                explicit: tr::lng_restricted_send_gifs,
                everyone: tr::lng_restricted_send_gifs_all,
            },
        ),
        stickers: note(
            ChatBannedRights::SEND_STICKERS,
            &Notes {
                until: |d, t| tr::lng_restricted_send_stickers_until(d, t),
                explicit: tr::lng_restricted_send_stickers,
                everyone: tr::lng_restricted_send_stickers_all,
            },
        ),
        music: note(
            ChatBannedRights::SEND_AUDIOS,
            &Notes {
                until: |d, t| tr::lng_restricted_send_music_until(d, t),
                explicit: tr::lng_restricted_send_music,
                everyone: tr::lng_restricted_send_music_all,
            },
        ),
        files: note(
            ChatBannedRights::SEND_DOCS,
            &Notes {
                until: |d, t| tr::lng_restricted_send_files_until(d, t),
                explicit: tr::lng_restricted_send_files,
                everyone: tr::lng_restricted_send_files_all,
            },
        ),
        read_only: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_data::{Channel, ChannelFlags, ChannelId};

    fn group(change: impl FnOnce(&mut Channel)) -> FileSendRights {
        let mut group = Channel::new(ChannelId(7));
        group.set_flags(ChannelFlags::MEGAGROUP);
        change(&mut group);
        rights_of(&Peer::Channel(Box::new(group)), SendCheckContext::default())
    }

    #[test]
    fn the_note_says_who_may_not_send_and_until_when() {
        assert_eq!(group(|_| {}), FileSendRights::default());

        let all = group(|g| g.default_restrictions = ChatBannedRights::SEND_PHOTOS);
        assert_eq!(all.photos, Some(tr::lng_restricted_send_photos_all()));
        assert_eq!(all.files, None);

        let mine = |until| {
            group(|g| {
                g.restrictions.flags = ChatBannedRights::SEND_DOCS;
                g.restrictions.until = until;
            })
        };
        // The note has the local time of the reader.
        let end = tg_app_core::history::sections_model::ScheduleDateTime {
            year: 2033,
            month: 3,
            day: 1,
            hour: 9,
            minute: 5,
        };
        assert_eq!(
            mine(i32::try_from(end.to_unix_local()).expect("before 2038")).files,
            Some(tr::lng_restricted_send_files_until("01.03.33", "9:05"))
        );
        assert_eq!(mine(0).files, Some(tr::lng_restricted_send_files()));
    }
}
