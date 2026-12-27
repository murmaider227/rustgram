//! Recent emoji and chosen skin tones, kept in the settings of the program.
//!
//! Port of the emoji part of `core/core_settings.cpp`: `setRecentEmojiPreload`,
//! `recentEmojiSkip`, `emojiVariants` and what `serialize` writes of them. They belong to the
//! program, not to an account, so all accounts show the same ones.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use tg_chat::emoji::{EmojiVariants, RecentEmojiStore};
use tg_core::CoreSettings;
use tg_core::settings::RecentEmojiPreload;

use crate::session::LiveSession;

/// `EmojiOne::id`: the text without the mark that asks for the colored form.
fn saved_id(text: &str) -> String {
    tg_text::emoji::find_emoji(text, 0).map_or_else(|| text.to_owned(), |(e, _)| e.id().to_owned())
}

/// The text the panel shows for a saved id; the ids of custom emoji stay as they are.
fn shown_text(id: &str) -> String {
    tg_text::emoji::find_emoji(id, 0).map_or_else(|| id.to_owned(), |(e, _)| e.text().into_owned())
}

impl LiveSession {
    /// Takes over the recent emoji and skin tones of the settings.
    pub fn load_emoji_memory(&self, settings: &CoreSettings) {
        let preload = settings
            .recent_emoji_preload
            .iter()
            .map(|entry| (shown_text(&entry.id), entry.rating))
            .collect();
        let hidden: BTreeSet<String> = settings
            .recent_emoji_skip
            .iter()
            .map(|id| shown_text(id))
            .collect();
        if let Ok(mut recent) = self.chat_helpers.recent_emoji.lock() {
            *recent = RecentEmojiStore::restored(preload, hidden);
        }
        let mut variants = EmojiVariants::new();
        variants.set_legacy(settings.emoji_variants.clone());
        if let Ok(mut shared) = self.chat_helpers.shared_variants.lock() {
            *shared = variants;
        }
        self.chat_helpers
            .emoji_memory_changed
            .store(false, Ordering::Release);
    }

    /// Writes them into `settings` when they changed since the last call. Returns whether they
    /// did.
    pub fn store_emoji_memory(&self, settings: &mut CoreSettings) -> bool {
        if !self
            .chat_helpers
            .emoji_memory_changed
            .swap(false, Ordering::AcqRel)
        {
            return false;
        }
        if let Ok(recent) = self.chat_helpers.recent_emoji.lock() {
            let (list, hidden) = recent.to_save();
            settings.recent_emoji_preload = list
                .into_iter()
                .map(|(id, rating)| RecentEmojiPreload {
                    id: saved_id(&id),
                    rating,
                })
                .collect();
            settings.recent_emoji_skip = hidden.iter().map(|id| saved_id(id)).collect();
        }
        if let Ok(variants) = self.chat_helpers.shared_variants.lock() {
            settings.emoji_variants = variants.raw().clone();
        }
        true
    }
}
