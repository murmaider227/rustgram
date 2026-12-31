//! Loads the stickers that messages of one emoji are drawn with (`Stickers::EmojiPack::refresh`,
//! `stickerForEmoji` in `chat_helpers/stickers_emoji_pack.cpp`).
//!
//! The set `inputStickerSetAnimatedEmoji` is asked for once, when the first such message comes;
//! the file of an emoji when a message has it. Everything runs in the background, one file after
//! the other, and ends in [`tg_ui::animated_emoji`].

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use tg_api::RpcClient;
use tg_app_core::history::backend::HistoryMessage;
use tg_data::DocumentData;
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tg_ui::animated_emoji::{
    animated_emoji, animated_emoji_key, register_toned_emoji, single_emoji, without_tone,
};
use tracing::debug;

use crate::ErasedRpcClient;
use crate::bridge::LiveBridgeState;
use crate::emoji_pack::tl_document_to_data;
use crate::list_loads::retry_after;
use crate::media::{document_to_location, download_file_bytes_async};
use crate::media_cache::{LiveMediaCache, decompress_tgs_to_lottie_json, document_cache_key};
use crate::session::LiveSession;

const RPC_TIMEOUT: Duration = Duration::from_secs(30);

type Set = Arc<HashMap<String, DocumentData>>;

#[derive(Default)]
struct State {
    set: Option<Set>,
    /// When the set or a file did not come, and how many times in a row.
    failed: Option<(Instant, u32)>,
    wanted: Vec<String>,
    /// Emoji that were asked for: what is loaded and what the set does not have.
    seen: HashSet<String>,
    running: bool,
}

type Shared = Arc<Mutex<State>>;
/// By the bridge of the session.
type States = Mutex<HashMap<usize, (Weak<LiveBridgeState>, Shared)>>;

fn state_for(live: &LiveSession) -> Shared {
    static STATES: OnceLock<States> = OnceLock::new();
    let bridge = live.bridge_state();
    let mut states = STATES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    states.retain(|_, (owner, _)| owner.strong_count() > 0);
    let (_, state) = states
        .entry(Arc::as_ptr(bridge) as usize)
        .or_insert_with(|| (Arc::downgrade(bridge), Shared::default()));
    Arc::clone(state)
}

/// Asks for the stickers of the messages that are one emoji. Never blocks.
pub(crate) fn request_for_messages(live: &LiveSession, messages: &[HistoryMessage]) {
    let single: Vec<String> = messages
        .iter()
        .filter(|msg| msg.media.is_none() && msg.service.is_none() && msg.text.entities.is_empty())
        .filter_map(|msg| single_emoji(&msg.text.text))
        .map(|emoji| animated_emoji_key(&emoji.text()))
        .collect();
    request(live, single);
}

/// Those of `emoji` that the set has a sticker for, in their order; none until the set is here.
/// Asks for the set and for the files of these stickers. Never blocks.
pub(crate) fn of_the_set(live: &LiveSession, emoji: &[String]) -> Vec<String> {
    let known: Vec<(&String, String)> = emoji
        .iter()
        .filter_map(|text| Some((text, animated_emoji_key(&single_emoji(text)?.text()))))
        .collect();
    // The last one is loaded first.
    request(
        live,
        known.iter().rev().map(|(_, key)| key.clone()).collect(),
    );
    let state = state_for(live);
    let set = {
        let st = state.lock().unwrap_or_else(PoisonError::into_inner);
        st.set.clone()
    };
    known
        .into_iter()
        .filter(|(_, key)| {
            let of_set = set.as_ref().is_some_and(|set| set.contains_key(key));
            of_set || animated_emoji(key).is_some()
        })
        .map(|(text, _)| text.clone())
        .collect()
}

fn request(live: &LiveSession, mut single: Vec<String>) {
    single.retain(|emoji| animated_emoji(emoji).is_none());
    if single.is_empty() {
        return;
    }
    let state = state_for(live);
    {
        let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
        let waits = |(at, times): (Instant, u32)| at.elapsed() < retry_after(times);
        if st.failed.is_some_and(waits) {
            return;
        }
        for emoji in single {
            if st.seen.insert(emoji.clone()) {
                st.wanted.push(emoji);
            }
        }
        if st.wanted.is_empty() || st.running {
            return;
        }
        st.running = true;
    }
    let job = Job {
        rpc: live.runtime().rpc().clone(),
        media_cache: live.media_cache().clone(),
        bridge: Arc::clone(live.bridge_state()),
        state,
    };
    live.runtime().tokio_handle().spawn(job.run());
}

struct Job {
    rpc: ErasedRpcClient,
    media_cache: LiveMediaCache,
    bridge: Arc<LiveBridgeState>,
    state: Shared,
}

impl Job {
    async fn run(self) {
        loop {
            let (emoji, set) = {
                let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(emoji) = st.wanted.pop() else {
                    st.running = false;
                    return;
                };
                (emoji, st.set.clone())
            };
            let came = self.load(&emoji, set).await;
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if came.is_some() {
                st.failed = None;
                continue;
            }
            // The rest would fail the same way; the next look at the chat asks again, later.
            let times = st.failed.map_or(0, |(_, times)| times);
            st.failed = Some((Instant::now(), times + 1));
            st.seen.remove(&emoji);
            for waiting in std::mem::take(&mut st.wanted) {
                st.seen.remove(&waiting);
            }
            st.running = false;
            return;
        }
    }

    /// `None` when the server did not give what is there.
    async fn load(&self, emoji: &str, set: Option<Set>) -> Option<()> {
        let set = match set {
            Some(set) => set,
            None => self.load_set().await?,
        };
        // One with a skin tone and no sticker of its own is the yellow one in that tone
        // (`EmojiPack::stickerForEmoji`).
        let own = set.get(emoji).map(|document| (document, 0));
        let toned = || {
            let (yellow, tone) = without_tone(emoji)?;
            Some((set.get(&yellow)?, tone))
        };
        let Some((document, tone)) = own.or_else(toned) else {
            return Some(());
        };
        let json = self.load_file(document).await?;
        register_toned_emoji(emoji, document.id.0, json, tone);
        self.bridge.notify_ui();
        Some(())
    }

    async fn load_set(&self) -> Option<Set> {
        let request = tl_fns::messages::GetStickerSet {
            stickerset: tl_enums::InputStickerSet::AnimatedEmoji,
            hash: 0,
        };
        let answer = tokio::time::timeout(RPC_TIMEOUT, self.rpc.invoke(&request)).await;
        let Ok(Ok(tl_enums::messages::StickerSet::StickerSet(data))) = answer else {
            debug!("the set of animated emoji did not come");
            return None;
        };
        let set = Arc::new(documents_by_emoji(&data));
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.set = Some(Arc::clone(&set));
        Some(set)
    }

    async fn load_file(&self, document: &DocumentData) -> Option<String> {
        let cache = self.media_cache.clone();
        let of_cache = document.clone();
        let cached =
            tokio::task::spawn_blocking(move || cache.cached_lottie_json_for_doc(&of_cache)).await;
        if let Ok(Some(json)) = cached {
            return Some(json);
        }
        let location = document_to_location(document);
        let size = (location.size > 0).then_some(location.size);
        let file = download_file_bytes_async(&self.rpc, location.dc_id, location.location, size);
        let bytes = tokio::time::timeout(RPC_TIMEOUT, file).await.ok()?.ok()?;
        let (cache, id) = (self.media_cache.clone(), document.id.0);
        let key = document_cache_key(document.dc_id, id);
        tokio::task::spawn_blocking(move || {
            let json = decompress_tgs_to_lottie_json(&bytes).ok()?;
            let _ = cache.put_tgs_sticker(id, &key, &bytes);
            Some(json)
        })
        .await
        .ok()?
    }
}

/// `EmojiPack::applySet`: the first animated sticker of every emoji.
fn documents_by_emoji(data: &tl_types::messages::StickerSet) -> HashMap<String, DocumentData> {
    let documents: HashMap<i64, DocumentData> = data
        .documents
        .iter()
        .filter_map(tl_document_to_data)
        .filter(|document| document.mime_type == "application/x-tgsticker")
        .map(|document| (document.id.0 as i64, document))
        .collect();
    let mut result = HashMap::new();
    for pack in &data.packs {
        let tl_enums::StickerPack::StickerPack(pack) = pack;
        let first = pack.documents.iter().find_map(|id| documents.get(id));
        if let Some(document) = first {
            result
                .entry(animated_emoji_key(&pack.emoticon))
                .or_insert_with(|| document.clone());
        }
    }
    result
}
