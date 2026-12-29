//! What one's own profile page shows and [`PeerProfile`] does not have
//! (`Info::Stories::MakeMyProfile`, `Info::Profile::TopBar` with `Source::Stories`).
//!
//! The own account is two things: a chat, Saved Messages, and a person. [`PeerProfile`] with
//! [`InfoPeerKind::SavedMessages`] is the chat in every list of chats; [`OwnProfile`] is the person.
//!
//! [`InfoPeerKind::SavedMessages`]: super::backend::InfoPeerKind::SavedMessages

use crate::business::model::{BusinessLocation, WorkingHours};
use crate::history::backend::ListState;
use crate::info::backend::PeerProfile;

/// The colours of a profile in one theme (`Data::ColorProfileSet`), `0xRRGGBB`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoverColors {
    /// One colour, or the outer and the inner one of a gradient.
    pub bg: Vec<u32>,
    /// The two colours of the ring around the photo.
    pub story: Vec<u32>,
}

/// The points somebody has for Stars that were spent (`Data::StarsRating`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rating {
    /// The level; negative ones exist.
    pub level: i32,
    /// The points.
    pub stars: i32,
    /// Where this level begins.
    pub this_level_stars: i32,
    /// Where the next one begins; `0` when there is none.
    pub next_level_stars: i32,
}

/// What the box about the rating tells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RatingDetails {
    /// The rating that others see.
    pub now: Rating,
    /// What it will be, and when (`Data::StarsRatingPending`).
    pub pending: Option<(Rating, i32)>,
}

/// The colours of a collectible that is worn as emoji status (`Data::EmojiStatusCollectible`),
/// `0xRRGGBB`. They take the place of [`CoverColors`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WornColors {
    /// Behind the photo.
    pub center: u32,
    /// Outside.
    pub edge: u32,
    /// The emoji around the photo.
    pub pattern: u32,
    /// Name and status.
    pub text: u32,
}

/// How the cover of a profile looks (`Info::Profile::TopBar`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoverLook {
    /// The colours by day, when the person chose some.
    pub day: Option<CoverColors>,
    /// The colours by night.
    pub night: Option<CoverColors>,
    /// The emoji around the photo.
    pub pattern_emoji_id: Option<u64>,
    /// The level of the rating; negative ones exist, `None` shows nothing.
    pub rating_level: Option<i32>,
    /// More about it, for a click.
    pub rating: Option<RatingDetails>,
    /// A collectible is worn.
    pub worn: Option<WornColors>,
    /// The active stories, one part of the ring each; `true` was not seen yet.
    pub story_ring: Vec<bool>,
    /// The photo, when it is a video.
    pub video_photo_id: Option<i64>,
}

impl CoverLook {
    /// The colours for the theme that is on.
    #[must_use]
    pub fn colors(&self, night: bool) -> Option<&CoverColors> {
        let set = if night { &self.night } else { &self.day };
        set.as_ref().filter(|set| !set.bg.is_empty())
    }
}

/// The opening hours of a business and where its clock stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnHours {
    /// When it is open, in its own time.
    pub hours: WorkingHours,
    /// The offset of its time zone from UTC in seconds, once the zones are known.
    pub utc_offset: Option<i32>,
}

/// One's own profile.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnProfile {
    /// Name, phone, bio, usernames and birthday. The kind stays the one of Saved Messages: it says
    /// "this is me" everywhere.
    pub profile: PeerProfile,
    /// The cover.
    pub look: CoverLook,
    /// Whether there is a photo; without one "Set Photo" is the way to have one.
    pub has_photo: bool,
    /// The phone is covered until it is clicked (`PhoneWithSpoilerValue`).
    pub phone_hidden: bool,
    /// Business hours.
    pub hours: Option<OwnHours>,
    /// Business address.
    pub location: Option<BusinessLocation>,
    /// The private note.
    pub note: String,
    /// The stories that can be seen now, the oldest first.
    pub active_stories: Vec<i32>,
    /// Gifts on the profile.
    pub gifts_count: u32,
    /// Whether everything is here. What is known shows before that.
    pub state: ListState,
}

/// One chat on the page of Saved Messages (`Data::SavedSublist`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedChatRow {
    /// Whose messages were saved.
    pub peer_id: crate::stand_in::types::PeerId,
    /// The name.
    pub title: String,
    /// The last saved message.
    pub preview: String,
    /// Its date, as the list of chats writes it.
    pub date: String,
    /// What one wrote oneself ("My Notes").
    pub is_my_notes: bool,
    /// Pinned to the top.
    pub is_pinned: bool,
}

/// The page of Saved Messages, as far as it is loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedChats {
    /// The chats, the pinned ones first.
    pub rows: Vec<SavedChatRow>,
    /// How many there are, once the server told.
    pub total: Option<usize>,
    /// Whether the next page is on its way, or did not come.
    pub state: ListState,
}

/// A tag of Saved Messages (`messages.getSavedReactionTags`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedTag {
    /// The emoji, or `custom:<document>`.
    pub emoji: String,
    /// The name one gave it.
    pub title: Option<String>,
    /// How many messages have it.
    pub count: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_without_colours_shows_none() {
        let set = |bg: &[u32]| {
            Some(CoverColors {
                bg: bg.to_vec(),
                story: Vec::new(),
            })
        };
        let look = CoverLook {
            day: set(&[0x11_22_33, 0x44_55_66]),
            night: set(&[]),
            ..CoverLook::default()
        };
        assert_eq!(look.colors(false).map(|c| c.bg.len()), Some(2));
        assert!(look.colors(true).is_none(), "an empty set is no colour");
        assert!(CoverLook::default().colors(false).is_none());
    }
}
