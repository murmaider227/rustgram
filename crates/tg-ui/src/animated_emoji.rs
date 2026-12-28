//! The animations of single emoji (`Stickers::EmojiPack::_map`, `inputStickerSetAnimatedEmoji`):
//! a message of one emoji is drawn as the sticker the server has for it.
//!
//! The pictures are the same for every account, so there is one list, like the one of custom
//! emoji. The session fills it, the history reads it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use tg_text::emoji::{EmojiRef, find_emoji};

/// The sticker of one emoji.
#[derive(Debug)]
pub struct AnimatedEmoji {
    /// Its document.
    pub id: u64,
    /// The Lottie source of the document.
    pub json: Arc<str>,
    /// The skin tone its yellow is replaced with, `1..=5`; 0 leaves it as it is
    /// (`EmojiPack::Sticker::replacements`).
    pub tone: u8,
}

impl AnimatedEmoji {
    /// What its frames are kept by: every tone has frames of its own (`LottieCacheKeyShift`).
    #[must_use]
    pub const fn frames_id(&self) -> u64 {
        self.id
            .wrapping_add((self.tone as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }
}

impl PartialEq for AnimatedEmoji {
    fn eq(&self, other: &Self) -> bool {
        (self.id, self.tone) == (other.id, other.tone)
    }
}

impl Eq for AnimatedEmoji {}

static VERSION: AtomicU64 = AtomicU64::new(0);

type Known = RwLock<HashMap<String, Arc<AnimatedEmoji>>>;

fn known() -> &'static Known {
    static KNOWN: OnceLock<Known> = OnceLock::new();
    KNOWN.get_or_init(Known::default)
}

/// An emoji as the packs name it: without the variation selector.
#[must_use]
pub fn animated_emoji_key(emoji: &str) -> String {
    emoji.chars().filter(|c| *c != '\u{FE0F}').collect()
}

/// The emoji `text` consists of, when it is one and nothing else.
#[must_use]
pub fn single_emoji(text: &str) -> Option<EmojiRef> {
    let (emoji, len) = find_emoji(text, 0)?;
    let rest = text.get(len..)?;
    rest.chars()
        .all(|c| c == '\u{FE0F}' || c == ' ')
        .then_some(emoji)
}

/// An emoji with a skin tone as the yellow one and the number of the tone, `1..=5`
/// (`emoji->original()`, `variantIndex`); `None` for one without a tone.
#[must_use]
pub fn without_tone(emoji: &str) -> Option<(String, u8)> {
    let toned = single_emoji(emoji)?;
    let tone = u8::try_from(toned.variant_index(toned)).ok()?;
    let yellow = animated_emoji_key(&toned.original().text());
    (toned.colored() && (1..=5).contains(&tone)).then_some((yellow, tone))
}

/// Adds the sticker of `emoji`.
pub fn register_animated_emoji(emoji: &str, id: u64, json: impl Into<Arc<str>>) {
    register_toned_emoji(emoji, id, json, 0);
}

/// Adds the sticker of `emoji`, which is the yellow one in the skin tone `tone`.
pub fn register_toned_emoji(emoji: &str, id: u64, json: impl Into<Arc<str>>, tone: u8) {
    let sticker = Arc::new(AnimatedEmoji {
        id,
        json: json.into(),
        tone,
    });
    known()
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(animated_emoji_key(emoji), sticker);
    VERSION.fetch_add(1, Ordering::Release);
}

/// The sticker of `emoji`, once it is loaded (`EmojiPack::stickerForEmoji`).
#[must_use]
pub fn animated_emoji(emoji: &str) -> Option<Arc<AnimatedEmoji>> {
    known()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&animated_emoji_key(emoji))
        .cloned()
}

/// Goes up with every sticker that comes: messages of its emoji are laid out again.
#[must_use]
pub fn animated_emoji_version() -> u64 {
    VERSION.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_emoji_alone_is_single() {
        for (text, single) in [
            ("👍", true),
            ("❤️", true),
            ("👍 ", true),
            ("👍👍", false),
            ("👍 ok", false),
            ("ok", false),
            ("", false),
        ] {
            assert_eq!(single_emoji(text).is_some(), single, "{text:?}");
        }
    }

    #[test]
    fn a_tone_is_taken_apart() {
        assert_eq!(without_tone("👍🏻"), Some(("👍".to_owned(), 1)));
        assert_eq!(without_tone("👍🏿"), Some(("👍".to_owned(), 5)));
        assert_eq!(without_tone("👍"), None);
        assert_eq!(without_tone("🛸"), None);
    }

    #[test]
    fn the_variation_selector_makes_no_difference() {
        let before = animated_emoji_version();
        register_animated_emoji("\u{2708}\u{FE0F}", 77, "{}");
        assert!(animated_emoji_version() > before);
        assert_eq!(animated_emoji("\u{2708}").map(|s| s.id), Some(77));
        assert_eq!(animated_emoji("🛸"), None);
    }
}
