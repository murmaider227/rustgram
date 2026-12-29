//! The own account as a person, for "My Profile" (`Info::Stories::MakeMyProfile`), and the page of
//! Saved Messages.
//!
//! Everything is read in the background ([`LiveSession::read_page`]): the page shows what the
//! session knows and says when the rest is on its way or did not come. A change on another device
//! makes what was read old ([`tell_story_change`]), and the open page reads it again.

use std::time::Duration;

use tg_api::convert::{apply_tl_user_full, apply_tl_users_and_chats, message_media_from_tl};
use tg_app_core::business::model::{BusinessLocation, WorkingHours};
use tg_app_core::history::backend::{ListState, SavedReactionTagItem, ServerList};
use tg_app_core::info::backend::{STILL_LOADING, SharedMediaThumb};
use tg_app_core::info::own_profile::{
    CoverColors, CoverLook, OwnHours, OwnProfile, Rating, RatingDetails, SavedChatRow, SavedChats,
    SavedTag, WornColors,
};
use tg_app_core::settings::backend::SettingsBackend;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::themes::backend::PeerProfileColorSet;
use tg_data::{PeerId as DataPeerId, UNKNOWN_PHOTO_ID};
use tg_tl::{enums as tl_enums, functions as tl_fns};

use crate::bridge::LiveBridgeState;
use crate::convert::{format_dialogs_date_at, from_data_peer, now_unix_i32, peer_to_info_profile};
use crate::profile_info_extras::invoke_rpc;
use crate::session::LiveSession;

/// How long what the page read counts as new while it is open.
const READ_AGAIN: Duration = Duration::from_secs(60);
/// The name of [`load_full`] for [`LiveSession::read_page`].
const FULL: &str = "own profile";

/// What `users.getFullUser` tells about the own account and the session does not keep.
#[derive(Debug, Clone, Default)]
struct OwnFull {
    hours: Option<OwnHours>,
    location: Option<BusinessLocation>,
    /// What the rating will be, and when.
    pending: Option<(Rating, i32)>,
}

/// The stories that can be seen now, the oldest first, and which of them were not seen.
type ActiveStories = Vec<(i32, bool)>;

fn active_name(peer: PeerId) -> String {
    format!("stories active {}", peer.0)
}

/// `ApiWrap::requestFullPeer` for the own account.
fn load_full(live: &LiveSession) -> Result<OwnFull, String> {
    let request = tl_fns::users::GetFullUser {
        id: tl_enums::InputUser::Self_,
    };
    let tl_enums::users::UserFull::UserFull(answer) = invoke_rpc(live, request)?;
    live.write_session(|session| {
        apply_tl_users_and_chats(session, &answer.users, &answer.chats);
        apply_tl_user_full(session, &answer.full_user);
    });
    let tl_enums::UserFull::UserFull(full) = &answer.full_user;
    let hours = full.business_work_hours.as_ref();
    let hours: Option<WorkingHours> = hours.map(crate::business::working_hours_from_tl);
    let location = full.business_location.as_ref();
    let pending = full.stars_my_pending_rating.as_ref().map(rating_from_tl);
    Ok(OwnFull {
        pending: pending.zip(full.stars_my_pending_rating_date),
        hours: hours.filter(WorkingHours::is_enabled).map(|hours| {
            // Without the zones the hours count as if the business was where the reader is.
            let zones = crate::business::known_timezones(live);
            let zone = zones.iter().find(|zone| zone.id == hours.timezone_id);
            OwnHours {
                utc_offset: zone.map(|zone| zone.utc_offset),
                hours,
            }
        }),
        location: location.map(crate::business::business_location_from_tl),
    })
}

fn rating_from_tl(rating: &tl_enums::StarsRating) -> Rating {
    let tl_enums::StarsRating::StarsRating(rating) = rating;
    let number = |stars: i64| i32::try_from(stars).unwrap_or(i32::MAX);
    Rating {
        level: rating.level,
        stars: number(rating.stars),
        this_level_stars: number(rating.current_level_stars),
        next_level_stars: number(rating.next_level_stars.unwrap_or(0)),
    }
}

/// `Data::Stories::requestPeerStories` for the own account.
fn load_active(live: &LiveSession, me: PeerId) -> Result<ActiveStories, String> {
    let request = tl_fns::stories::GetPeerStories {
        peer: tl_enums::InputPeer::Self_,
    };
    let tl_enums::stories::PeerStories::PeerStories(answer) = invoke_rpc(live, request)?;
    let tl_enums::PeerStories::PeerStories(stories) = answer.stories;
    let read_till = stories.max_read_id.unwrap_or(0);
    let mut active = Vec::new();
    for story in &stories.stories {
        let id = match story {
            tl_enums::StoryItem::StoryItem(story) => {
                let media = message_media_from_tl(&story.media);
                crate::profile_extras::keep_story_media(live, me, story.id, media);
                story.id
            }
            tl_enums::StoryItem::Skipped(story) => story.id,
            tl_enums::StoryItem::Deleted(_) => continue,
        };
        active.push((id, id > read_till));
    }
    active.sort_unstable();
    Ok(active)
}

fn cover_colors(set: &PeerProfileColorSet) -> Option<CoverColors> {
    let rgb = |color: &tg_theme::Color| {
        u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b)
    };
    (!set.bg.is_empty()).then(|| CoverColors {
        bg: set.bg.iter().map(rgb).collect(),
        story: set.story.iter().map(rgb).collect(),
    })
}

/// How far a page of [`LiveSession::read_page`] is.
fn state_of<T>(page: &Result<T, String>) -> ListState {
    match page {
        Ok(_) => ListState::Ready,
        Err(why) if why == STILL_LOADING => ListState::Loading,
        Err(_) => ListState::Failed,
    }
}

impl LiveSession {
    pub(crate) fn own_profile_live(&self) -> Option<OwnProfile> {
        let me = self.read_session(|session| session.self_peer_id());
        let full = self.read_page(FULL.to_owned(), READ_AGAIN, load_full);
        let own_id = from_data_peer(me);
        let active = self.read_shown(active_name(own_id), READ_AGAIN, move |live| {
            load_active(live, own_id)
        });
        let active = active.unwrap_or_default();
        let now = now_unix_i32();
        let mut profile = self.read_session(|session| peer_to_info_profile(session, me, now))?;
        let (mut look, has_photo, note, gifts, color) = self.read_session(|session| {
            let peer = session.peer(me)?;
            let user = peer.as_user()?;
            let common = &user.common;
            profile.title = crate::preview_text::peer_real_name(session, me);
            profile.emoji_status_id = crate::peer_emoji_status::profile_emoji_status_id(peer, now);
            let photo = common.userpic_photo_id;
            let has_photo = photo != UNKNOWN_PHOTO_ID && photo.0 != 0;
            let rating = user.stars_rating;
            // An expired status is none, though the session still has it.
            let status = crate::peer_emoji_status::current_status(peer, now);
            let worn = status.and_then(|status| status.colors);
            let pattern = worn
                .map(|worn| worn.pattern_id.0)
                .filter(|id| *id != 0)
                .unwrap_or(common.profile_background_emoji_id.0);
            let rated = rating.level != 0 || rating.this_level_stars != 0;
            let look = CoverLook {
                pattern_emoji_id: (pattern != 0).then_some(pattern),
                rating_level: rated.then_some(rating.level),
                rating: rated.then_some(RatingDetails {
                    now: Rating {
                        level: rating.level,
                        stars: rating.stars,
                        this_level_stars: rating.this_level_stars,
                        next_level_stars: rating.next_level_stars,
                    },
                    pending: None,
                }),
                worn: worn.map(|worn| WornColors {
                    center: worn.center,
                    edge: worn.edge,
                    pattern: worn.pattern,
                    text: worn.text,
                }),
                video_photo_id: (has_photo && common.userpic_has_video).then_some(photo.0 as i64),
                ..CoverLook::default()
            };
            let gifts = u32::try_from(user.peer_gifts_count).unwrap_or(0);
            let color = common.color_profile_index;
            Some((look, has_photo, user.note.text.clone(), gifts, color))
        })?;
        // `Data::OnlineText`: whoever looks at the page is online.
        profile.status = tg_lang::tr::lng_status_online();
        profile.is_online = true;
        if let Some(color) = color {
            let sets = self.profile_color_sets(color);
            (look.day, look.night) = sets.unwrap_or_default();
        }
        look.story_ring = active.iter().map(|(_, is_new)| *is_new).collect();
        let emoji: Vec<u64> = [profile.emoji_status_id, look.pattern_emoji_id]
            .into_iter()
            .flatten()
            .collect();
        if !emoji.is_empty() {
            crate::custom_emoji_loader::request(self, &emoji);
        }
        let state = state_of(&full);
        let full = full.unwrap_or_default();
        if let Some(rating) = &mut look.rating {
            rating.pending = full.pending;
        }
        Some(OwnProfile {
            profile,
            look,
            has_photo,
            phone_hidden: SettingsBackend::profile(self).phone_hidden,
            hours: full.hours,
            location: full.location,
            note,
            active_stories: active.iter().map(|(id, _)| *id).collect(),
            gifts_count: gifts,
            state,
        })
    }

    /// The colours of a profile by day and night (`Api::PeerColors::colorProfileFor`).
    fn profile_color_sets(&self, index: u8) -> Option<(Option<CoverColors>, Option<CoverColors>)> {
        let (_, known) = self.cached_peer_profile_colors();
        if known.is_empty() {
            self.load_later("profile colors".to_owned(), |live| {
                live.refresh_peer_profile_colors_if_due(0, true).map(drop)
            });
            return None;
        }
        let option = known.iter().find(|option| option.color_id == index)?;
        Some((cover_colors(&option.light), cover_colors(&option.dark)))
    }

    pub(crate) fn saved_chats_live(&self, peer: PeerId) -> SavedChats {
        let now = now_unix_i32();
        let list = ServerList::SavedChats(peer);
        let rows = self.saved_sublists_now(peer).into_iter();
        let rows: Vec<SavedChatRow> = rows
            .map(|chat| SavedChatRow {
                peer_id: chat.sublist_peer_id,
                title: chat.title,
                preview: chat.last_preview,
                date: if chat.last_date_unix > 0 {
                    format_dialogs_date_at(chat.last_date_unix, now)
                } else {
                    String::new()
                },
                is_my_notes: chat.is_my_notes,
                is_pinned: chat.is_pinned,
            })
            .collect();
        SavedChats {
            total: self.list_total_live(list),
            state: if rows.is_empty() && self.is_saved_dialogs_unsupported() {
                ListState::Ready
            } else {
                self.list_state_live(list)
            },
            rows,
        }
    }

    pub(crate) fn saved_tags_live(&self) -> Vec<SavedTag> {
        let tag = |tag: SavedReactionTagItem| SavedTag {
            emoji: tag.emoji,
            title: tag.title.filter(|title| !title.is_empty()),
            count: tag.count,
        };
        let tags: Vec<SavedTag> = self
            .saved_reaction_tags_live(None)
            .into_iter()
            .map(tag)
            .collect();
        let custom = tags.iter().filter_map(|t| t.emoji.strip_prefix("custom:"));
        let custom: Vec<u64> = custom.filter_map(|id| id.parse().ok()).collect();
        if !custom.is_empty() {
            crate::custom_emoji_loader::request(self, &custom);
        }
        tags
    }

    /// The preview of a story of a list that was read.
    pub(crate) fn story_thumb_live(&self, peer: PeerId, story: i32) -> SharedMediaThumb {
        let Some(media) = crate::profile_extras::kept_story_media(self, peer, story) else {
            return SharedMediaThumb::Unavailable;
        };
        self.media_cache.shared_media_thumb_for_media(
            &media,
            self.runtime().rpc(),
            self.runtime().tokio_handle(),
            self.bridge_state(),
        )
    }

    /// The frames of a video photo (`Ui::VideoUserpicPlayer`).
    pub(crate) fn profile_video_frames_live(
        &self,
        peer: PeerId,
        photo: i64,
    ) -> tg_app_core::core_types::video_userpic::VideoUserpicFetch {
        crate::video_userpic::video_userpic_frames_live(self, peer, photo)
    }
}

/// A story of `peer` was posted, changed, seen or deleted, here or on another device.
pub(crate) fn tell_story_change(state: &LiveBridgeState, update: &tl_enums::Update) {
    let peer = match update {
        tl_enums::Update::Story(update) => &update.peer,
        tl_enums::Update::ReadStories(update) => &update.peer,
        _ => return,
    };
    tell_story_lists(
        state,
        from_data_peer(tg_api::convert::peer_id_from_tl(peer)),
    );
}

/// The lists of stories of `peer` changed.
pub(crate) fn tell_story_lists(state: &LiveBridgeState, peer: PeerId) {
    let peer = peer.0;
    state.mark_shown_old(format!("stories {peer} "));
    state.mark_shown_old(format!("stories active {peer}"));
    state.mark_shown_old(format!("stories archive {peer} "));
    state.mark_shown_old(format!("story albums {peer}"));
    state.mark_shown_old(format!("story album {peer} "));
}

/// The full info of `user` changed (`updateUser`): photo, bio, birthday, business, music, gifts.
pub(crate) fn tell_user_change(state: &LiveBridgeState, user: DataPeerId, own: DataPeerId) {
    let peer = from_data_peer(user).0;
    if user == own {
        state.mark_shown_old(FULL.to_owned());
        state.mark_shown_old(format!("story albums {peer}"));
    }
    state.mark_shown_old(format!("personal channel {peer}"));
    state.mark_shown_old(format!("profile photo {peer}"));
    tell_gift_change(state, peer);
}

/// Somebody sent a gift, or one of the own gifts changed.
pub(crate) fn tell_gift_change(state: &LiveBridgeState, own: i64) {
    state.mark_shown_old(format!("gifts {own} "));
}

/// [`tell_gift_change`] after a message about a gift: the number of gifts is another one too.
pub(crate) fn tell_new_gift(state: &LiveBridgeState, own: DataPeerId) {
    state.mark_shown_old(FULL.to_owned());
    tell_gift_change(state, from_data_peer(own).0);
}
