//! Searching stickers and GIFs does not hold up the panel: it shows what is known, and what the
//! server finds is added when it is there (`StickersListWidget::sendSearchRequest`,
//! `GifsListWidget::sendInlineRequest`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tg_app_core::chat_helpers::backend::{
    GifItem, SearchStickerSetsResult, SearchStickersPage, SearchStickersRequest,
};
use tg_chat::{DocumentId as ChatDocId, StickerSetId};
use tracing::debug;

use crate::session::LiveSession;

/// `kSearchRequestDelay`: while someone types, only the last query is searched for.
const TYPING_PAUSE: Duration = Duration::from_millis(400);
/// The panel asks in every frame: after a failure not before this time.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// One question to the server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Search {
    /// Sets with this in their name.
    Sets(String),
    /// Stickers for an emoji.
    ForEmoji(String),
    Gifs(String),
    /// Single stickers, in pages.
    Stickers {
        query: String,
        emoticon: String,
        emojis: bool,
        lang_codes: Vec<String>,
        offset: i32,
        limit: i32,
    },
    /// Sets of custom emoji.
    EmojiSets(String, bool),
}

impl Search {
    fn of(request: &SearchStickersRequest) -> Self {
        Self::Stickers {
            query: request.query.trim().to_owned(),
            emoticon: request.emoticon.trim().to_owned(),
            emojis: request.emojis,
            lang_codes: request.lang_codes.clone(),
            offset: request.offset,
            limit: request.limit,
        }
    }

    fn query(&self) -> &str {
        match self {
            Self::Sets(query)
            | Self::ForEmoji(query)
            | Self::Gifs(query)
            | Self::EmojiSets(query, _)
            | Self::Stickers { query, .. } => query,
        }
    }

    fn run(&self, live: &LiveSession) -> Result<(), String> {
        match self {
            Self::Sets(query) => live.search_sticker_sets(query, false).map(drop),
            Self::ForEmoji(emoji) => live.fetch_stickers_by_emoji(emoji).map(drop),
            Self::Gifs(query) => live.search_gifs_page(query, "").map(drop),
            Self::EmojiSets(query, exclude_featured) => live
                .search_emoji_sticker_sets_live(query, *exclude_featured)
                .map(drop),
            Self::Stickers {
                query,
                emoticon,
                emojis,
                lang_codes,
                offset,
                limit,
            } => live
                .search_stickers_remote_live(&SearchStickersRequest {
                    emojis: *emojis,
                    query: query.clone(),
                    emoticon: emoticon.clone(),
                    lang_codes: lang_codes.clone(),
                    offset: *offset,
                    limit: *limit,
                })
                .map(drop),
        }
    }
}

type Kind = std::mem::Discriminant<Search>;

/// Searches under way, and those that failed.
#[derive(Debug, Default)]
pub(crate) struct Searches {
    running: HashSet<Search>,
    failed: HashMap<Search, (Instant, String)>,
    /// The last search of each kind and its time.
    last: HashMap<Kind, (Instant, Search)>,
}

impl Searches {
    pub(crate) fn are_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// Notes the start of `search`; returns how long to wait for the person to type on, `None`
    /// when there is nothing to start.
    fn begin(&mut self, search: &Search) -> Option<Duration> {
        self.failed.retain(|_, (at, _)| at.elapsed() < RETRY_AFTER);
        if self.failed.contains_key(search) || !self.running.insert(search.clone()) {
            return None;
        }
        let kind = std::mem::discriminant(search);
        let before = self.last.insert(kind, (Instant::now(), search.clone()));
        let typing = before.is_some_and(|(at, _)| at.elapsed() < TYPING_PAUSE);
        Some(if typing { TYPING_PAUSE } else { Duration::ZERO })
    }

    fn is_last(&self, search: &Search) -> bool {
        let last = self.last.get(&std::mem::discriminant(search));
        last.is_some_and(|(_, last)| last == search)
    }
}

/// Ends a search, also when its thread panics.
struct Running {
    live: LiveSession,
    search: Search,
}

impl Drop for Running {
    fn drop(&mut self) {
        let state = self.live.ch_state();
        if let Ok(mut g) = state.inner.lock() {
            g.searches.running.remove(&self.search);
        }
        state.background_idle.notify_all();
        self.live.bridge_state().mark_views_changed();
        self.live.bridge_state().notify_ui();
    }
}

impl LiveSession {
    /// Asks the server for `search` unless it is asked already.
    fn start_search(&self, search: Search) {
        let state = Arc::clone(self.ch_state());
        let Some(pause) = state
            .inner
            .lock()
            .ok()
            .and_then(|mut g| g.searches.begin(&search))
        else {
            return;
        };
        let running = Running {
            live: self.clone(),
            search,
        };
        self.runtime().tokio_handle().spawn(async move {
            tokio::time::sleep(pause).await;
            let _ = tokio::task::spawn_blocking(move || {
                let Running { live, search } = &running;
                let still_wanted = |live: &Self| {
                    let g = live.ch_state().inner.lock();
                    g.is_ok_and(|g| g.searches.is_last(search))
                };
                if !pause.is_zero() && !still_wanted(live) {
                    return;
                }
                if let Err(error) = search.run(live) {
                    debug!(?search, %error, "the search failed");
                    if let Ok(mut g) = live.ch_state().inner.lock() {
                        let failure = (Instant::now(), error);
                        g.searches.failed.insert(search.clone(), failure);
                    }
                }
            })
            .await;
        });
    }

    /// Whether the server is still asked for something with this query.
    pub(crate) fn is_search_running(&self, query: &str) -> bool {
        let query = query.trim();
        self.ch_state()
            .inner
            .lock()
            .is_ok_and(|g| g.searches.running.iter().any(|s| s.query() == query))
    }

    /// The error of `search`, told once: whoever asks after that wants to try again.
    fn take_search_error(&self, search: &Search) -> Option<String> {
        let mut g = self.ch_state().inner.lock().ok()?;
        g.searches.failed.remove(search).map(|(_, error)| error)
    }

    pub(crate) fn found_sets(&self, query: &str) -> Vec<StickerSetId> {
        let (known, ask) = self.known_sticker_sets(query);
        if ask {
            self.start_search(Search::Sets(query.to_owned()));
        }
        known
    }

    pub(crate) fn found_for_emoji(&self, emoji: &str) -> Vec<ChatDocId> {
        let (known, ask) = self.known_stickers_by_emoji(emoji);
        if ask {
            self.start_search(Search::ForEmoji(emoji.to_owned()));
        }
        known
    }

    pub(crate) fn found_gifs(&self, query: &str) -> Vec<GifItem> {
        let (known, ask) = self.known_gifs(query);
        if ask {
            self.start_search(Search::Gifs(query.to_owned()));
        }
        known
    }

    /// A page of single stickers; an empty one while [`Self::is_search_running`].
    pub(crate) fn found_remote_stickers(
        &self,
        request: &SearchStickersRequest,
    ) -> Result<SearchStickersPage, String> {
        let search = Search::of(request);
        if let Some(error) = self.take_search_error(&search) {
            return Err(error);
        }
        let (known, ask) = self.known_remote_stickers(request);
        if ask {
            self.start_search(search);
        }
        Ok(known)
    }

    /// Sets of custom emoji; none while [`Self::is_search_running`].
    pub(crate) fn found_emoji_sets(
        &self,
        query: &str,
        exclude_featured: bool,
    ) -> Result<SearchStickerSetsResult, String> {
        let search = Search::EmojiSets(query.trim().to_owned(), exclude_featured);
        if let Some(error) = self.take_search_error(&search) {
            return Err(error);
        }
        let (known, ask) = self.known_emoji_sets(query, exclude_featured);
        if ask {
            self.start_search(search);
        }
        Ok(known)
    }
}
