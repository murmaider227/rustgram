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
    /// `!PeerData::amRestricted(ChatRestriction::EmbedLinks)`.
    pub(crate) fn may_send_previews_live(&self, peer_id: PeerId) -> bool {
        self.read_session(|s| {
            let ctx = s.send_context();
            let peer = s.peer(to_data_peer(peer_id));
            peer.is_none_or(|peer| {
                let right = ChatBannedRights::EMBED_LINKS;
                peer.am_restricted(right, ctx).is_allowed()
            })
        })
    }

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

/// `TTLMenu::TTLValidator::can`: a person, or a group whose info the account may edit
/// (`canEditInformation`).
pub(crate) fn may_set_timer(peer: &Peer, ctx: SendCheckContext) -> bool {
    let may_edit = || {
        let right = ChatBannedRights::CHANGE_INFO;
        peer.am_restricted(right, ctx).is_allowed()
    };
    match peer {
        Peer::User(user) => {
            !user.is_self()
                && !user.is_notifications_user()
                && !user.is_inaccessible()
                && !user.is_verify_codes()
                && user.stars_per_message == 0
                && (!user.requires_premium_to_write() || ctx.account_premium)
        }
        Peer::Chat(chat) => chat.am_in() && may_edit(),
        Peer::Channel(channel) if channel.is_megagroup() => channel.am_in() && may_edit(),
        Peer::Channel(channel) => {
            let may = channel
                .admin_rights
                .contains(tg_data::ChatAdminRights::CHANGE_INFO);
            channel.am_in() && (channel.am_creator() || may)
        }
    }
}

fn rights_of(peer: &Peer, ctx: SendCheckContext) -> FileSendRights {
    let note = |right: ChatBannedRights, notes: &Notes| {
        let everyone = match peer.am_restricted(right, ctx) {
            RestrictionCheckResult::Allowed => return None,
            RestrictionCheckResult::WithEveryone => true,
            RestrictionCheckResult::Explicit => false,
        };
        if let Some(user) = peer.as_user() {
            return Some(
                if user.requires_premium_to_write() && !ctx.account_premium {
                    tr::lng_restricted_send_non_premium(peer.name())
                } else if right == ChatBannedRights::SEND_ROUNDVIDEOS {
                    tr::lng_restricted_send_video_messages(peer.name())
                } else {
                    tr::lng_restricted_send_voice_messages(peer.name())
                },
            );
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
        voice: note(
            ChatBannedRights::SEND_VOICES,
            &Notes {
                until: |d, t| tr::lng_restricted_send_voice_messages_until(d, t),
                explicit: tr::lng_restricted_send_voice_messages_group,
                everyone: tr::lng_restricted_send_voice_messages_all,
            },
        ),
        round: note(
            ChatBannedRights::SEND_ROUNDVIDEOS,
            &Notes {
                until: |d, t| tr::lng_restricted_send_video_messages_until(d, t),
                explicit: tr::lng_restricted_send_video_messages_group,
                everyone: tr::lng_restricted_send_video_messages_all,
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

    /// `TTLValidator::can`: members of a group may set the timer while they may edit its info.
    #[test]
    fn the_timer_is_for_people_and_for_groups_one_may_edit() {
        let may = |change: &dyn Fn(&mut Channel)| {
            let mut channel = Channel::new(ChannelId(77));
            channel.set_flags(ChannelFlags::MEGAGROUP);
            change(&mut channel);
            let peer = Peer::Channel(Box::new(channel));
            may_set_timer(&peer, SendCheckContext::default())
        };
        assert!(may(&|_| {}));
        assert!(!may(
            &|g| g.default_restrictions = ChatBannedRights::CHANGE_INFO
        ));
        assert!(!may(
            &|g| g.restrictions.flags = ChatBannedRights::CHANGE_INFO
        ));
        assert!(!may(&|g| g.flags.insert(ChannelFlags::LEFT)));
        // An admin may what members may not, and a channel is only for its admins.
        let edits = tg_data::ChatAdminRights::CHANGE_INFO;
        assert!(may(&|g| {
            g.default_restrictions = ChatBannedRights::CHANGE_INFO;
            g.admin_rights = edits;
        }));
        let as_channel = |g: &mut Channel| {
            g.flags.remove(ChannelFlags::MEGAGROUP);
            g.flags.insert(ChannelFlags::BROADCAST);
        };
        assert!(!may(&as_channel));
        assert!(may(&|g| {
            as_channel(g);
            g.admin_rights = edits;
        }));

        let may = |change: &dyn Fn(&mut tg_data::User)| {
            let mut user = tg_data::User::new(tg_data::UserId(7001), false);
            change(&mut user);
            may_set_timer(&Peer::User(Box::new(user)), SendCheckContext::default())
        };
        assert!(may(&|_| {}));
        assert!(!may(&|u| u.stars_per_message = 5));
        assert!(!may(&|u| u.flags.insert(tg_data::UserFlags::DELETED)));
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

    /// Voice and round video messages have rights of their own (a92fa2c6).
    #[test]
    fn a_group_can_forbid_voice_messages_and_not_round_videos() {
        let no_voice = group(|g| g.default_restrictions = ChatBannedRights::SEND_VOICES);
        assert_eq!(
            no_voice.voice,
            Some(tr::lng_restricted_send_voice_messages_all())
        );
        assert_eq!(no_voice.round, None);
        let no_round = group(|g| g.restrictions.flags = ChatBannedRights::SEND_ROUNDVIDEOS);
        assert_eq!(no_round.voice, None);
        assert_eq!(
            no_round.round,
            Some(tr::lng_restricted_send_video_messages_group())
        );

        let mut user = tg_data::User::new(tg_data::UserId(7001), false);
        user.first_name = "Mira".to_owned();
        user.flags
            .insert(tg_data::UserFlags::VOICE_MESSAGES_FORBIDDEN);
        let peer = Peer::User(Box::new(user));
        let refused = rights_of(&peer, SendCheckContext::default());
        let name = peer.name();
        assert_eq!(
            refused.voice,
            Some(tr::lng_restricted_send_voice_messages(name))
        );
        assert_eq!(
            refused.round,
            Some(tr::lng_restricted_send_video_messages(name))
        );
    }
}
