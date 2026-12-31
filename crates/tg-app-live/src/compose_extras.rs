//! Live compose extras for [`LiveSession`]: Send-As peers (`channels.getSendAs`,
//! `messages.saveDefaultSendAs`), slow mode (`ChannelFull.slowmode_seconds` /
//! `slowmode_next_send_date` and send blocking), link previews (`messages.getWebPagePreview`
//! and `InputMediaWebPage` media size/placement options), translation (`messages.translateText`,
//! `messages.togglePeerTranslations`, "Do not translate" languages), reactions
//! (`messages.getAvailableReactions` cached by hash, multi-reaction toggle,
//! `messages.getMessageReactionsList`, `messages.setDefaultReaction`,
//! `messages.getSavedReactionTags`), and polls (`messages.getPollVotes`, retract vote via
//! empty `messages.sendVote`, stop poll via `messages.editMessage` with `closed = true`).
//!
//! Port origin:
//! - `Telegram/SourceFiles/main/session/send_as_peers.cpp`
//! - `Telegram/SourceFiles/history/history_widget.cpp` (slowmode countdown & send blocking)
//! - `Telegram/SourceFiles/history/view/controls/history_view_webpage_processor.cpp`
//! - `Telegram/SourceFiles/history/view/history_view_translate_bar.cpp`
//! - `Telegram/SourceFiles/api/api_who_reacted.cpp`
//! - `Telegram/SourceFiles/data/data_message_reactions.cpp`
//! - `Telegram/SourceFiles/api/api_polls.cpp`

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use tg_api::convert::{
    apply_tl_chat_full, apply_tl_users_and_chats, apply_tl_web_page, input_channel_for,
    input_peer_for, peer_id_from_tl,
};
use tg_api::{RpcClient, SendOptions};
use tg_data::{
    DocumentId, FullMsgId as DataFullMsgId, MessageMedia, MsgId as DataMsgId, Peer,
    PeerId as DataPeerId, ReactionId, Session, TranslationFlag, WebPageId,
};
use tg_tl::{RemoteCall, enums as tl_enums, functions as tl_fns, types as tl_types};
use tracing::debug;

use crate::bridge::LiveBridgeState;
use crate::chat_actions::{Answer, Change, Lane, Thing};
use crate::convert::{
    avatar_rgb_for_color_index, from_data_peer, message_to_history_message, now_unix_i32,
    now_unix_i64, peer_primary_username, to_data_msg, to_data_peer, ui_text_to_tl_entities,
};
use crate::history_sections::make_reply_to_message;
use crate::list_loads::{Wanted, may_come_later};
use crate::media::{block_on_runtime, download_file_bytes, with_rpc_timeout};
use crate::media_cache::decompress_tgs_to_lottie_json;
use crate::preview_text::peer_real_name;
use crate::session::LiveSession;
use tg_app_core::dialogs::backend::SearchTagChip;
use tg_app_core::history::backend::{
    AvailableMessageEffect, AvailableReactionItem, HistoryMessage, MessageReactionsPage,
    PollVoterEntry, PollVotesPage, ReactionCounter, ReactionPeerEntry, SavedReactionTagItem,
    SendMessageExtended,
};
use tg_app_core::history::pending_sends::ChatAction;
use tg_app_core::history::sections_model::{
    LinkPreviewAnswer, SendAsPeer, SlowModeState, ThreadKey, effect_name_and_accent,
};
use tg_app_core::stand_in::types::{MsgId, PeerId};

/// Reactions a menu shows before its button for more.
const SHOWN_REACTIONS: usize = 8;

/// Default timeout for compose-extras RPC invocations.
const COMPOSE_EXTRAS_RPC_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the tags of Saved Messages are shown before they are read again.
const TAGS_FRESH: Duration = Duration::from_secs(10);

/// Cache TTL for `channels.getSendAs` matching tdesktop `kRequestEach = 30s` (`send_as_peers.cpp:20`).
const SEND_AS_CACHE_TTL_SECS: i64 = 30;

/// Maximum simultaneous reactions per message for standard vs Telegram Premium users.
const MAX_REACTIONS_STANDARD: usize = 1;
const MAX_REACTIONS_PREMIUM: usize = 3;

/// Per-`LiveSession` cache for compose extras state (kept out of `LiveSession`'s struct definition
/// so parallel work packages touching `live/session.rs` merge cleanly).
#[derive(Debug)]
struct ComposeExtrasLiveState {
    // Send-as (`channels.getSendAs`, `messages.saveDefaultSendAs`)
    send_as_cache: HashMap<PeerId, (i64, Vec<SendAsPeer>)>,
    default_send_as: HashMap<PeerId, PeerId>,
    /// What the server has while a choice is on its way.
    confirmed_send_as: crate::box_work::Confirmed<Option<PeerId>>,

    // Slow mode & full-channel metadata (`channels.getFullChannel`)
    channel_full_loaded: HashSet<PeerId>,
    slow_mode: HashMap<PeerId, SlowModeState>,

    // Link previews (`messages.getWebPagePreview`)
    link_pages: HashMap<String, KnownLink>,

    // Translation (`messages.translateText`, `messages.togglePeerTranslations`)
    translated_messages: HashMap<(PeerId, MsgId), (String, String)>,
    do_not_translate_languages: Vec<String>,
    target_translation_language: String,
    // Platform translation (`CoreSettings::use_platform_translation` + `Platform::CreateTranslateProvider`)
    use_platform_translation: bool,
    platform_translator: crate::wp40_polish::PlatformTranslatorSlot,

    // Reactions (`messages.getAvailableReactions`, `messages.getTopReactions`, `setDefaultReaction`, `getSavedReactionTags`)
    available_reactions_hash: i32,
    available_reactions_loaded: bool,
    available_reactions: Vec<AvailableReactionItem>,
    reactions_sync: tg_api::cached_lists::ReactionsSync,
    top_reactions_loaded: bool,
    default_reaction: String,
    saved_tags_cache: HashMap<Option<PeerId>, (i64, Vec<SavedReactionTagItem>)>,

    // Message effects (`messages.getAvailableEffects`)
    available_effects_hash: i32,
    available_effects_loaded: bool,
    available_effects: Vec<AvailableMessageEffect>,
    effect_documents: HashMap<i64, tl_types::Document>,
    effect_lottie_cache: HashMap<u64, Option<String>>,
}

/// What the server said about a typed link (`WebpageResolver::_cache`).
#[derive(Debug, Clone, Copy)]
enum KnownLink {
    /// The session has the page, or it is being made.
    Page(WebPageId),
    /// There was no preview then.
    Nothing(Instant),
}

#[derive(Default)]
struct KnownLinkPage {
    answer: Option<LinkPreviewAnswer>,
    is_being_made: bool,
}

/// How long "there is no preview" counts. Telegram Desktop forgets it with the chat.
const NO_PREVIEW_FOR: Duration = Duration::from_secs(60);

/// Links kept with their pages.
const KEPT_LINKS: usize = 256;

impl Default for ComposeExtrasLiveState {
    fn default() -> Self {
        Self {
            send_as_cache: HashMap::new(),
            default_send_as: HashMap::new(),
            confirmed_send_as: crate::box_work::Confirmed::default(),
            channel_full_loaded: HashSet::new(),
            slow_mode: HashMap::new(),
            link_pages: HashMap::new(),
            translated_messages: HashMap::new(),
            do_not_translate_languages: vec!["en".to_owned()],
            target_translation_language: "en".to_owned(),
            use_platform_translation: false,
            platform_translator: crate::wp40_polish::PlatformTranslatorSlot::system(),
            available_reactions_hash: 0,
            available_reactions_loaded: false,
            available_reactions: Vec::new(),
            reactions_sync: tg_api::cached_lists::ReactionsSync::default(),
            top_reactions_loaded: false,
            default_reaction: "👍".to_owned(),
            saved_tags_cache: HashMap::new(),
            available_effects_hash: 0,
            available_effects_loaded: false,
            available_effects: Vec::new(),
            effect_documents: HashMap::new(),
            effect_lottie_cache: HashMap::new(),
        }
    }
}

struct ComposeExtrasStateEntry {
    owner: Weak<LiveBridgeState>,
    state: ComposeExtrasLiveState,
}

fn compose_extras_registry() -> &'static Mutex<HashMap<usize, ComposeExtrasStateEntry>> {
    static REGISTRY: OnceLock<Mutex<HashMap<usize, ComposeExtrasStateEntry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_compose_extras<R>(
    live: &LiveSession,
    f: impl FnOnce(&mut ComposeExtrasLiveState) -> R,
) -> R {
    with_extras_of(live.bridge_state(), f)
}

/// The quick reaction of the account (`reactions_default` of the server's config,
/// `Reactions::applyFavorite`).
pub(crate) fn take_default_reaction(
    session: &Arc<LiveBridgeState>,
    reaction: Option<&tl_enums::Reaction>,
) {
    let key = reaction.map(tl_reaction_to_display).unwrap_or_default();
    if !key.is_empty() {
        with_extras_of(session, |state| state.default_reaction = key);
        session.notify_ui();
    }
}

fn with_extras_of<R>(
    session: &Arc<LiveBridgeState>,
    f: impl FnOnce(&mut ComposeExtrasLiveState) -> R,
) -> R {
    let key = Arc::as_ptr(session) as usize;
    let mut map = compose_extras_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.retain(|_, entry| entry.owner.strong_count() > 0);
    let entry = map.entry(key).or_insert_with(|| ComposeExtrasStateEntry {
        owner: Arc::downgrade(session),
        state: ComposeExtrasLiveState::default(),
    });
    f(&mut entry.state)
}

// ---------------------------------------------------------------------------
// Internal RPC / Session helpers
// ---------------------------------------------------------------------------

fn read_session<R>(live: &LiveSession, f: impl FnOnce(&Session) -> R + Send) -> R
where
    R: Send,
{
    let lock = live.runtime().session();
    if let Ok(guard) = lock.try_read() {
        return f(&guard);
    }
    let arc = Arc::clone(lock);
    block_on_runtime(live.runtime().tokio_handle(), async move {
        let guard = arc.read().await;
        f(&guard)
    })
}

fn write_session<R>(live: &LiveSession, f: impl FnOnce(&mut Session) -> R + Send) -> R
where
    R: Send,
{
    let lock = live.runtime().session();
    if let Ok(mut guard) = lock.try_write() {
        return f(&mut guard);
    }
    let arc = Arc::clone(lock);
    block_on_runtime(live.runtime().tokio_handle(), async move {
        let mut guard = arc.write().await;
        f(&mut guard)
    })
}

fn invoke_rpc<R>(live: &LiveSession, req: R) -> Result<R::Return, String>
where
    R: RemoteCall + Send + Sync + 'static,
    R::Return: Send + 'static,
{
    let rpc = live.runtime().rpc().clone();
    block_on_runtime(live.runtime().tokio_handle(), async move {
        with_rpc_timeout(
            COMPOSE_EXTRAS_RPC_TIMEOUT,
            async move { rpc.invoke(&req).await },
        )
        .await
    })
}

fn input_peer(live: &LiveSession, peer_id: PeerId) -> Option<tl_enums::InputPeer> {
    let data_peer = to_data_peer(peer_id);
    let peer = read_session(live, |s| input_peer_for(s, data_peer));
    if matches!(peer, tl_enums::InputPeer::Empty) {
        None
    } else {
        Some(peer)
    }
}

fn input_channel(live: &LiveSession, peer_id: PeerId) -> Option<tl_enums::InputChannel> {
    let data_peer = to_data_peer(peer_id);
    read_session(live, |s| {
        let cid = data_peer.to_channel()?;
        let ch = input_channel_for(s, cid);
        if matches!(ch, tl_enums::InputChannel::Empty) {
            None
        } else {
            Some(ch)
        }
    })
}

/// Parses `SLOWMODE_WAIT_X` or `SendMessageErrorKind::SlowmodeWait` (`"Slowmode enabled; wait X seconds."`)
/// out of an RPC error string, returning `Some(seconds)`.
#[must_use]
pub fn parse_slowmode_wait_error(err: &str) -> Option<u32> {
    if let Some(idx) = err.find("SLOWMODE_WAIT_") {
        let rest = &err[idx + "SLOWMODE_WAIT_".len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(secs) = digits.parse::<u32>() {
            return Some(secs);
        }
    }
    let lower = err.to_ascii_lowercase();
    if let Some(idx) = lower.find("slowmode") {
        let after = &lower[idx + "slowmode".len()..];
        let digits: String = after
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(secs) = digits.parse::<u32>() {
            return Some(secs);
        }
    }
    None
}

/// Converts a UI reaction key (`"👍"`, `"custom:<doc_id>"`, `"⭐"`) into a TL [`tl_enums::Reaction`].
#[must_use]
pub fn reaction_str_to_tl(emoji: &str) -> tl_enums::Reaction {
    if let Some(id_str) = emoji.strip_prefix("custom:")
        && let Ok(doc_id) = id_str.parse::<i64>()
    {
        return tl_enums::Reaction::CustomEmoji(tl_types::ReactionCustomEmoji {
            document_id: doc_id,
        });
    }
    if emoji == "⭐" {
        return tl_enums::Reaction::Paid;
    }
    tl_enums::Reaction::Emoji(tl_types::ReactionEmoji {
        emoticon: emoji.to_owned(),
    })
}

/// Converts a UI reaction key into `tg_data::ReactionId`.
#[must_use]
pub fn reaction_str_to_data(emoji: &str) -> ReactionId {
    if let Some(id_str) = emoji.strip_prefix("custom:")
        && let Ok(doc_id) = id_str.parse::<u64>()
    {
        return ReactionId::Custom(DocumentId(doc_id));
    }
    if emoji == "⭐" {
        return ReactionId::Paid;
    }
    ReactionId::Emoji(emoji.to_owned())
}

/// Converts a `tg_data::ReactionId` into a TL [`tl_enums::Reaction`].
#[must_use]
pub(crate) fn reaction_data_to_tl(id: &ReactionId) -> tl_enums::Reaction {
    match id {
        ReactionId::Emoji(e) => tl_enums::Reaction::Emoji(tl_types::ReactionEmoji {
            emoticon: e.clone(),
        }),
        ReactionId::Custom(doc) => tl_enums::Reaction::CustomEmoji(tl_types::ReactionCustomEmoji {
            document_id: doc.0 as i64,
        }),
        ReactionId::Paid => tl_enums::Reaction::Paid,
    }
}

/// Formats a TL [`tl_enums::Reaction`] as a UI display string.
#[must_use]
fn tl_reaction_to_display(r: &tl_enums::Reaction) -> String {
    match r {
        tl_enums::Reaction::Emoji(e) => e.emoticon.clone(),
        tl_enums::Reaction::CustomEmoji(c) => format!("custom:{}", c.document_id),
        tl_enums::Reaction::Paid => "⭐".to_owned(),
        tl_enums::Reaction::Empty => String::new(),
    }
}

fn peer_color_index(session: &Session, peer_id: DataPeerId) -> u8 {
    match session.peer(peer_id) {
        Some(Peer::User(u)) => u.common.color_index,
        Some(Peer::Chat(c)) => c.common.color_index,
        Some(Peer::Channel(c)) => c.common.color_index,
        None => (peer_id.bare() % 7) as u8,
    }
}

// ---------------------------------------------------------------------------
// LiveSession Compose Extras implementation
// ---------------------------------------------------------------------------

impl LiveSession {
    // =========================================================================
    // 1. ChannelFull + Slow Mode (`channels.getFullChannel`)
    // =========================================================================

    /// Lazily loads `channels.getFullChannel` once per channel peer to populate
    /// `slowmode_seconds`, `slowmode_next_send_date`, `default_send_as`, and
    /// `translations_disabled`. The window does not wait for it: until the answer is there it shows
    /// what is known.
    pub(crate) fn ensure_channel_full_loaded(&self, peer_id: PeerId) {
        let data_peer = to_data_peer(peer_id);
        if !data_peer.is_channel() {
            return;
        }
        let already_loaded =
            with_compose_extras(self, |st| st.channel_full_loaded.contains(&peer_id));
        if already_loaded {
            return;
        }
        let Some(channel) = input_channel(self, peer_id) else {
            return;
        };
        self.load_list(Wanted::FullChannel(peer_id), move |live| {
            match invoke_rpc(live, tl_fns::channels::GetFullChannel { channel }) {
                Ok(tl_enums::messages::ChatFull::ChatFull(full)) => {
                    live.apply_channel_full_response(peer_id, &full);
                    Ok(())
                }
                Err(err) if may_come_later(&err) => Err(err),
                Err(err) => {
                    debug!(peer = peer_id.0, error = %err, "channels.getFullChannel refused");
                    with_compose_extras(live, |st| {
                        st.channel_full_loaded.insert(peer_id);
                    });
                    Ok(())
                }
            }
        });
    }

    /// Applies a `messages.ChatFull` response into `Session` and compose-extras state
    /// (`slowmode_seconds`, `slowmode_next_send_date`, `default_send_as`, `translations_disabled`).
    pub fn apply_channel_full_response(
        &self,
        peer_id: PeerId,
        full: &tl_types::messages::ChatFull,
    ) {
        // What was clicked while the answer was on its way stays.
        let clicked = self.translation_flag(peer_id);
        write_session(self, |session| {
            apply_tl_users_and_chats(session, &full.users, &full.chats);
            apply_tl_chat_full(session, &full.full_chat);
            if clicked != TranslationFlag::Unknown
                && let Some(peer) = session.peer_mut(to_data_peer(peer_id))
            {
                peer.common_mut().translations = clicked;
            }
        });
        if let tl_enums::ChatFull::ChannelFull(cf) = &full.full_chat {
            let slow_secs = cf.slowmode_seconds.unwrap_or(0).max(0) as u32;
            let next_send = cf.slowmode_next_send_date.map_or(0, i64::from);
            let default_sa = cf
                .default_send_as
                .as_ref()
                .map(|p| from_data_peer(peer_id_from_tl(p)));

            with_compose_extras(self, |st| {
                st.channel_full_loaded.insert(peer_id);
                let state = st.slow_mode.entry(peer_id).or_default();
                state.seconds = slow_secs;
                // A message was sent or refused while this was asked: its wait is newer.
                state.next_send_unix = match slow_secs {
                    0 => next_send,
                    _ => next_send.max(state.next_send_unix),
                };
                if let Some(sa) = default_sa {
                    st.default_send_as.entry(peer_id).or_insert(sa);
                }
            });
            // `ChannelData::setAllowedReactions`: known before the first click on the star.
            let takes_stars = read_session(self, |s| {
                matches!(s.peer(to_data_peer(peer_id)),
                    Some(Peer::Channel(ch)) if ch.allowed_reactions.paid_enabled)
            });
            if takes_stars {
                self.ask_paid_reaction_privacy();
            }
            self.bridge_state().notify_ui();
        }
    }

    /// Returns slow mode configuration and active cooldown for `peer_id`.
    ///
    /// Mirrors tdesktop `PeerData::slowmodeApplied()` / `slowmodeSecondsLeft()`:
    /// channel creators and admins bypass slow mode unless the server explicitly returned a
    /// future `slowmode_next_send_date`.
    pub(crate) fn slow_mode_state_live(&self, peer_id: PeerId) -> SlowModeState {
        let data_peer = to_data_peer(peer_id);
        if !data_peer.is_channel() {
            return SlowModeState::default();
        }
        self.ensure_channel_full_loaded(peer_id);

        let now = now_unix_i32();
        let (is_privileged, data_secs, data_left) = read_session(self, |s| {
            let Some(Peer::Channel(ch)) = s.peer(data_peer) else {
                return (false, 0u32, 0i32);
            };
            let privileged = ch.am_creator() || ch.has_admin_rights();
            let secs = ch.slowmode_seconds().max(0) as u32;
            let left = ch.slowmode_seconds_left(now);
            (privileged, secs, left)
        });

        let cached = with_compose_extras(self, |st| st.slow_mode.get(&peer_id).copied());
        let mut state = cached.unwrap_or_else(|| SlowModeState {
            seconds: data_secs,
            next_send_unix: if data_left > 0 {
                i64::from(now) + i64::from(data_left)
            } else {
                0
            },
        });
        if state.seconds == 0 && data_secs > 0 {
            state.seconds = data_secs;
        }
        if is_privileged {
            // Admins/creators are exempt from slow mode per `Channel::slowmode_applied()`.
            return SlowModeState::default();
        }
        state
    }

    /// Records a sent message timestamp against `peer_id`'s slow mode timer.
    pub(crate) fn record_slow_mode_send_live(&self, peer_id: PeerId, now_unix: i64) {
        let state = self.slow_mode_state_live(peer_id);
        if state.seconds == 0 {
            return;
        }
        let next = now_unix.saturating_add(i64::from(state.seconds));
        with_compose_extras(self, |st| {
            let entry = st.slow_mode.entry(peer_id).or_insert(state);
            entry.seconds = state.seconds;
            if entry.next_send_unix < next {
                entry.next_send_unix = next;
            }
        });
        let data_peer = to_data_peer(peer_id);
        write_session(self, |s| {
            if let Some(cid) = data_peer.to_channel()
                && let Some(mut ch) = s.channel(cid).cloned()
            {
                ch.grow_slowmode_last_message(now_unix as i32);
                s.upsert_channel(ch, tg_data::PeerUpdateFlags::SLOWMODE);
            }
        });
        self.bridge_state().notify_ui();
    }

    pub(crate) fn apply_slowmode_wait_from_error(&self, peer_id: PeerId, err: &str) {
        if let Some(wait_secs) = parse_slowmode_wait_error(err) {
            let now = now_unix_i64();
            let next = now.saturating_add(i64::from(wait_secs));
            with_compose_extras(self, |st| {
                let entry = st.slow_mode.entry(peer_id).or_default();
                if entry.seconds == 0 {
                    entry.seconds = wait_secs;
                }
                entry.next_send_unix = next;
            });
            self.bridge_state().notify_ui();
        }
    }

    // =========================================================================
    // 2. Send-As (`channels.getSendAs`, `messages.saveDefaultSendAs`)
    // =========================================================================

    /// The "Send As" peers known for `peer_id`. They are asked for again in the background when
    /// they are older than 30 s (`channels.getSendAs`).
    pub(crate) fn send_as_peers_live(&self, peer_id: PeerId) -> Vec<SendAsPeer> {
        let data_peer = to_data_peer(peer_id);
        if !data_peer.is_channel() {
            return Vec::new();
        }
        self.ensure_channel_full_loaded(peer_id);

        let known = with_compose_extras(self, |st| st.send_as_cache.get(&peer_id).cloned());
        let fresh = known
            .as_ref()
            .is_some_and(|(at, _)| now_unix_i64().saturating_sub(*at) < SEND_AS_CACHE_TTL_SECS);
        if !fresh {
            self.load_list(Wanted::SendAs(peer_id), move |live| {
                live.load_send_as(peer_id)
            });
        }
        known.map(|(_, list)| list).unwrap_or_default()
    }

    fn load_send_as(&self, peer_id: PeerId) -> Result<(), String> {
        let peer = input_peer(self, peer_id).ok_or_else(|| "The chat is not known.".to_owned())?;
        let req = tl_fns::channels::GetSendAs {
            for_paid_reactions: false,
            for_live_stories: false,
            peer,
        };
        let list = match invoke_rpc(self, req) {
            Ok(tl_enums::channels::SendAsPeers::SendAsPeers(resp)) => {
                write_session(self, |session| {
                    apply_tl_users_and_chats(session, &resp.users, &resp.chats);
                });
                read_session(self, |session| {
                    resp.peers
                        .iter()
                        .map(|sp| {
                            let tl_enums::SendAsPeer::SendAsPeer(item) = sp;
                            let pid = peer_id_from_tl(&item.peer);
                            let title = peer_real_name(session, pid);
                            let is_channel = pid.is_channel();
                            let subtitle = match session.peer(pid) {
                                Some(Peer::Channel(ch)) => {
                                    let count = ch.members_count.max(0);
                                    if item.premium_required {
                                        format!("Channel · {count} subscribers · Premium")
                                    } else if count > 0 {
                                        format!("Channel · {count} subscribers")
                                    } else {
                                        "Channel".to_owned()
                                    }
                                }
                                Some(Peer::User(_)) => {
                                    if item.premium_required {
                                        "Personal account · Premium".to_owned()
                                    } else {
                                        "Personal account".to_owned()
                                    }
                                }
                                _ => "Group".to_owned(),
                            };
                            let color_idx = peer_color_index(session, pid);
                            SendAsPeer {
                                peer_id: from_data_peer(pid),
                                title,
                                subtitle,
                                is_channel,
                                avatar_rgb: avatar_rgb_for_color_index(color_idx),
                            }
                        })
                        .collect::<Vec<_>>()
                })
            }
            Err(err) if may_come_later(&err) => return Err(err),
            Err(err) => {
                debug!(peer = peer_id.0, error = %err, "channels.getSendAs refused");
                Vec::new()
            }
        };

        with_compose_extras(self, |st| {
            st.send_as_cache.insert(peer_id, (now_unix_i64(), list));
        });
        Ok(())
    }

    /// Returns the persisted default "Send As" peer for `peer_id`.
    pub(crate) fn default_send_as_peer_live(&self, peer_id: PeerId) -> Option<PeerId> {
        self.ensure_channel_full_loaded(peer_id);
        with_compose_extras(self, |st| st.default_send_as.get(&peer_id).copied())
    }

    /// Writes as `send_as` from now on; it goes back with a note when the server did not agree,
    /// to what the server has, unless someone else was chosen since.
    pub(crate) fn change_send_as(&self, peer_id: PeerId, send_as: PeerId) {
        with_compose_extras(self, |st| {
            let shown = st.default_send_as.insert(peer_id, send_as);
            st.confirmed_send_as.clicked(peer_id, shown);
        });
        self.bridge_state().notify_ui();
        self.do_later(peer_id, ChatAction::SendAs, move |live| {
            let answer = live.send_default_send_as(peer_id, send_as);
            let took = answer.is_ok().then_some(Some(send_as));
            with_compose_extras(live, |st| {
                match st.confirmed_send_as.answered(peer_id, took) {
                    Some(Some(before)) => drop(st.default_send_as.insert(peer_id, before)),
                    Some(None) => drop(st.default_send_as.remove(&peer_id)),
                    None => (),
                }
            });
            answer
        });
    }

    /// Saves the default "Send As" peer via `messages.saveDefaultSendAs`.
    pub(crate) fn save_default_send_as_live(
        &self,
        peer_id: PeerId,
        send_as: PeerId,
    ) -> Result<(), String> {
        self.send_default_send_as(peer_id, send_as)?;
        with_compose_extras(self, |st| {
            st.default_send_as.insert(peer_id, send_as);
        });
        self.bridge_state().notify_ui();
        Ok(())
    }

    fn send_default_send_as(&self, peer_id: PeerId, send_as: PeerId) -> Result<(), String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Chat peer not found in session.".to_owned());
        };
        let Some(send_as_input) = input_peer(self, send_as) else {
            return Err("Send-as peer not found in session.".to_owned());
        };
        let _ = invoke_rpc(
            self,
            tl_fns::messages::SaveDefaultSendAs {
                peer,
                send_as: send_as_input,
            },
        )?;
        Ok(())
    }

    // =========================================================================
    // 3. Link Preview (`messages.getWebPagePreview`) & Extended Send
    // =========================================================================

    /// How far the preview of `url` is (`WebpageResolver::lookup`, `request`). A page that is being
    /// made is asked for again after its time; `updateWebPage` can bring it before.
    pub(crate) fn link_page_live(&self, url: &str) -> LinkPreviewAnswer {
        let link = url.trim();
        if link.is_empty() {
            return LinkPreviewAnswer::None;
        }
        let known = |live: &Self| with_compose_extras(live, |st| st.link_pages.get(link).copied());
        let before = self.known_link_page(known(self));
        if let Some(answer) = before.answer {
            return answer;
        }
        let asked = link.to_owned();
        self.load_named(link_preview_name(link), move |live| {
            live.load_link_preview(&asked)
        });
        match self.known_link_page(known(self)).answer {
            Some(answer) => answer,
            None if before.is_being_made => LinkPreviewAnswer::BeingMade { ask_in: 1 },
            None => LinkPreviewAnswer::Asked,
        }
    }

    /// What is known about a link; no answer: the server is to be asked.
    fn known_link_page(&self, known: Option<KnownLink>) -> KnownLinkPage {
        let answer = |answer| KnownLinkPage {
            answer: Some(answer),
            is_being_made: false,
        };
        let id = match known {
            Some(KnownLink::Page(id)) => id,
            Some(KnownLink::Nothing(since)) if since.elapsed() < NO_PREVIEW_FOR => {
                return answer(LinkPreviewAnswer::None);
            }
            _ => return KnownLinkPage::default(),
        };
        let Some(page) = self.read_session(|session| session.web_page(id).cloned()) else {
            return KnownLinkPage::default();
        };
        if page.is_failed() {
            return answer(LinkPreviewAnswer::None);
        }
        if !page.is_pending() {
            let page = Box::new(crate::web_page_view::link_page(&page));
            return answer(LinkPreviewAnswer::Page(page));
        }
        let left = i64::from(page.pending_till) - self.server_unix_now();
        KnownLinkPage {
            answer: u32::try_from(left)
                .ok()
                .filter(|left| *left > 0)
                .map(|ask_in| LinkPreviewAnswer::BeingMade { ask_in }),
            is_being_made: true,
        }
    }

    /// The time of the server (`base::unixtime::now`): the clock of the computer may be wrong, and
    /// times of the server are compared with it.
    pub(crate) fn server_unix_now(&self) -> i64 {
        now_unix_i64() + self.runtime().rpc().server_time_shift()
    }

    /// Every "there is no preview" is from long ago.
    #[cfg(test)]
    pub(crate) fn age_links_without_page(&self) {
        with_compose_extras(self, |st| {
            for known in st.link_pages.values_mut() {
                if let KnownLink::Nothing(since) = known {
                    *since = since.checked_sub(NO_PREVIEW_FOR).unwrap_or(*since);
                }
            }
        });
    }

    /// The picture of a page that is above the message field.
    pub(crate) fn link_page_picture_live(
        &self,
        url: &str,
    ) -> tg_app_core::info::backend::SharedMediaThumb {
        let known = with_compose_extras(self, |st| st.link_pages.get(url.trim()).copied());
        let image = match known {
            Some(KnownLink::Page(id)) => self.read_session(|session| {
                let page = session.web_page(id)?;
                crate::reply_preview::web_page_image(page)
            }),
            _ => None,
        };
        crate::reply_targets::thumb_of(self, image)
    }

    fn load_link_preview(&self, link: &str) -> Result<(), String> {
        let req = tl_fns::messages::GetWebPagePreview {
            message: link.to_owned(),
            entities: None,
        };
        let nothing = || KnownLink::Nothing(Instant::now());
        let known = match invoke_rpc(self, req) {
            Ok(tl_enums::messages::WebPagePreview::WebPagePreview(preview)) => {
                write_session(self, |session| {
                    apply_tl_users_and_chats(session, &preview.users, &preview.chats);
                    let tl_enums::MessageMedia::WebPage(media) = &preview.media else {
                        return nothing();
                    };
                    apply_tl_web_page(session, &media.webpage);
                    let id = match &media.webpage {
                        tl_enums::WebPage::WebPage(page) => page.id,
                        tl_enums::WebPage::Pending(page) => page.id,
                        _ => return nothing(),
                    };
                    let id = WebPageId::from_tl(id);
                    let now = self.server_unix_now();
                    let is_late = |page: &tg_data::WebPageData| {
                        page.is_pending() && i64::from(page.pending_till) <= now
                    };
                    // Still being made after its time: the server has nothing for this link.
                    if session.web_page(id).is_none_or(is_late) {
                        session.give_up_web_page(id);
                        return nothing();
                    }
                    KnownLink::Page(id)
                })
            }
            Err(err) => {
                if may_come_later(&err) {
                    return Err(err);
                }
                debug!(url = link, error = %err, "messages.getWebPagePreview failed");
                nothing()
            }
        };
        with_compose_extras(self, |st| {
            if st.link_pages.len() >= KEPT_LINKS {
                st.link_pages.clear();
            }
            st.link_pages.insert(link.to_owned(), known);
        });
        Ok(())
    }

    /// Extended message send supporting slow mode blocking, `send_as`, `effect_id`,
    /// `no_webpage`, `invert_media` (above/below text), and `InputMediaWebPage`
    /// (`force_large_media` / `force_small_media`).
    pub(crate) fn send_message_extended_live(
        &mut self,
        peer_id: PeerId,
        request: SendMessageExtended,
    ) -> Result<HistoryMessage, String> {
        if request.media.is_some() {
            return crate::upload::send_history_media_extended(self, peer_id, request);
        }

        // Slow mode send blocking (tdesktop `history_widget.cpp:6083`).
        let now = now_unix_i64();
        let sm = self.slow_mode_state_live(peer_id);
        let remaining = sm.remaining_secs(now);
        if remaining > 0 {
            return Err(format!(
                "Slow mode is enabled. Wait {} before sending another message.",
                SlowModeState::format_countdown(remaining)
            ));
        }

        let data_peer = to_data_peer(peer_id);
        let entities = read_session(self, |s| ui_text_to_tl_entities(&request.text, s));
        let reply_to = read_session(self, |s| {
            let (answered, quote) = (request.reply_to?, request.reply_quote.as_ref());
            Some(make_reply_to_message(answered.0, None, quote, s))
        });
        let mut options = self.text_send_options(&request);
        // The draft on the server is an Article then, and not this text.
        options.clear_draft &= !self.has_article_draft(ThreadKey::Main(peer_id));
        // Shown at once, sent in the background (TGB-2931).
        let extras = crate::optimistic_send::QueuedSendExtras {
            reply_to_msg_id: request.reply_to.map(crate::convert::to_data_msg),
            reply_quote: request.reply_quote.clone(),
            effect_id: request.effect_id,
            send_as: request.send_as.map(to_data_peer),
            ..Default::default()
        };
        let sent = self.send_text_optimistic(
            data_peer,
            &request.text.text,
            &entities,
            reply_to,
            options,
            &extras,
        )?;
        // The slow-mode wait starts with the send (`HistoryWidget::showSlowmodeError` also
        // refuses while a message is still sending).
        self.record_slow_mode_send_live(peer_id, now);
        Ok(sent)
    }

    /// The options `request` puts into `messages.sendMessage`.
    pub(crate) fn text_send_options(&self, request: &SendMessageExtended) -> SendOptions {
        let send_as_tl = request.send_as.and_then(|sa| input_peer(self, sa));
        let invert_media = !request.no_webpage
            && request
                .link_preview
                .as_ref()
                .is_some_and(|lp| lp.above_text);

        // A link preview the user sees (large or small media, above or below the text) goes as
        // `InputMediaWebPage`, in the same ordered queue as a text.
        let web_page = request
            .link_preview
            .as_ref()
            .filter(|_| !request.no_webpage)
            .map(|lp| tl_types::InputMediaWebPage {
                force_large_media: lp.size_to_send() == Some(true),
                force_small_media: lp.size_to_send() == Some(false),
                optional: true,
                url: lp.url.clone(),
            });

        SendOptions {
            silent: request.silent,
            no_webpage: request.no_webpage,
            invert_media,
            schedule_date: request.schedule_date,
            send_as: send_as_tl,
            effect_id: request.effect_id.map(|id| id as i64),
            clear_draft: request.clear_draft,
            web_page,
            ..SendOptions::default()
        }
    }

    // =========================================================================
    // 4. Translation (`messages.translateText`, `messages.togglePeerTranslations`)
    // =========================================================================

    /// Translates a single message via `messages.translateText`.
    pub(crate) fn translate_message_live(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        target_lang: &str,
    ) -> Result<String, String> {
        if self.is_restricted_message(peer_id, msg_id) {
            return Err("The message is restricted.".to_owned());
        }
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let lang = target_lang.trim();
        if lang.is_empty() {
            return Err("Target language must not be empty.".to_owned());
        }
        if let Some(translated) = self.platform_translate_message(peer_id, msg_id, lang) {
            with_compose_extras(self, |st| {
                st.translated_messages
                    .insert((peer_id, msg_id), (lang.to_owned(), translated.clone()));
            });
            self.bridge_state().notify_ui();
            return Ok(translated);
        }
        let req = tl_fns::messages::TranslateText {
            peer: Some(peer),
            id: Some(vec![msg_id.0]),
            text: None,
            to_lang: lang.to_owned(),
            tone: None,
        };
        let tl_enums::messages::TranslatedText::TranslateResult(res) = invoke_rpc(self, req)?;
        let translated = res
            .result
            .into_iter()
            .next()
            .map(|tl_enums::TextWithEntities::TextWithEntities(t)| t.text)
            .ok_or_else(|| "Server returned an empty translation result.".to_owned())?;
        with_compose_extras(self, |st| {
            st.translated_messages
                .insert((peer_id, msg_id), (lang.to_owned(), translated.clone()));
        });
        self.bridge_state().notify_ui();
        Ok(translated)
    }

    /// Batch-translates multiple messages in `peer_id` via a single `messages.translateText` RPC.
    pub(crate) fn translate_messages_batch_live(
        &self,
        peer_id: PeerId,
        msg_ids: &[MsgId],
        target_lang: &str,
    ) -> Result<Vec<(MsgId, String)>, String> {
        if msg_ids.is_empty() {
            return Ok(Vec::new());
        }
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let lang = target_lang.trim();
        if lang.is_empty() {
            return Err("Target language must not be empty.".to_owned());
        }
        let mut pairs = Vec::with_capacity(msg_ids.len());
        let mut remote_ids = Vec::with_capacity(msg_ids.len());
        for &mid in msg_ids {
            // The server would translate the text the restriction hides
            // (`TranslateTracker::add`).
            if self.is_restricted_message(peer_id, mid) {
                continue;
            }
            match self.platform_translate_message(peer_id, mid, lang) {
                Some(text) => pairs.push((mid, text)),
                None => remote_ids.push(mid),
            }
        }
        if !remote_ids.is_empty() {
            let req = tl_fns::messages::TranslateText {
                peer: Some(peer),
                id: Some(remote_ids.iter().map(|m| m.0).collect()),
                text: None,
                to_lang: lang.to_owned(),
                tone: None,
            };
            let tl_enums::messages::TranslatedText::TranslateResult(res) = invoke_rpc(self, req)?;
            for (&mid, entry) in remote_ids.iter().zip(res.result) {
                let tl_enums::TextWithEntities::TextWithEntities(t) = entry;
                pairs.push((mid, t.text));
            }
        }
        with_compose_extras(self, |st| {
            for (mid, text) in &pairs {
                st.translated_messages
                    .insert((peer_id, *mid), (lang.to_owned(), text.clone()));
            }
        });
        self.bridge_state().notify_ui();
        Ok(pairs)
    }

    fn is_restricted_message(&self, peer_id: PeerId, msg_id: MsgId) -> bool {
        let id = DataFullMsgId::new(to_data_peer(peer_id), DataMsgId(i64::from(msg_id.0)));
        read_session(self, |s| {
            s.message(id).is_some_and(tg_data::Message::is_restricted)
        })
    }

    /// Enables or disables the platform translation provider
    /// (`CoreSettings::use_platform_translation`, pushed by the live host).
    pub fn set_platform_translation_live(&self, enabled: bool) {
        with_compose_extras(self, |st| st.use_platform_translation = enabled);
    }

    /// Replaces the platform translation provider (`None` = no provider on this host).
    pub fn set_platform_translator_live(
        &self,
        provider: Option<Arc<dyn tg_platform::translate_win::TranslateProvider>>,
    ) {
        with_compose_extras(self, |st| {
            st.platform_translator = crate::wp40_polish::PlatformTranslatorSlot::new(provider);
        });
    }

    /// Translates one cached message with the platform provider when it is enabled and supports
    /// `lang` (`Ui::CreateTranslateProvider` in `translate_provider.cpp`); `None` means the caller
    /// should use `messages.translateText`.
    fn platform_translate_message(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        lang: &str,
    ) -> Option<String> {
        let (enabled, provider) = with_compose_extras(self, |st| {
            (st.use_platform_translation, st.platform_translator.get())
        });
        let provider = provider.filter(|_| enabled)?;
        let data_peer = to_data_peer(peer_id);
        let text = read_session(self, |s| {
            s.message(DataFullMsgId::new(
                data_peer,
                DataMsgId(i64::from(msg_id.0)),
            ))
            .and_then(|m| m.text().map(|t| t.text.clone()))
        })?;
        crate::wp40_polish::translate_with_platform_only(provider.as_ref(), &text, lang)
    }

    /// Clears a cached message translation ("Show Original").
    pub(crate) fn clear_message_translation_live(&self, peer_id: PeerId, msg_id: MsgId) {
        with_compose_extras(self, |st| {
            st.translated_messages.remove(&(peer_id, msg_id));
        });
        self.bridge_state().notify_ui();
    }

    /// Decorates a slice of [`HistoryMessage`] items with any cached translations.
    pub(crate) fn decorate_cached_translations(
        &self,
        peer_id: PeerId,
        messages: &mut [HistoryMessage],
    ) {
        with_compose_extras(self, |st| {
            if st.translated_messages.is_empty() {
                return;
            }
            for msg in messages.iter_mut().filter(|msg| !msg.extra.restricted) {
                if let Some(tr) = st.translated_messages.get(&(peer_id, msg.id)) {
                    msg.extra.translated_text = Some(tr.clone());
                }
            }
        });
    }

    /// Returns `true` if peer translations are disabled/hidden for `peer_id`.
    pub(crate) fn peer_translations_disabled_live(&self, peer_id: PeerId) -> bool {
        if to_data_peer(peer_id).is_channel() {
            self.ensure_channel_full_loaded(peer_id);
        }
        self.translation_flag(peer_id) == TranslationFlag::Disabled
    }

    /// The full info of the chat came, which says it (`PeerData::translationFlag`). That of the
    /// own chat and of Telegram's is not asked for: nothing is hidden there. When it was asked for
    /// and did not come, or is not asked for in a group that was left, the bar is there.
    pub(crate) fn peer_translations_known_live(&self, peer_id: PeerId) -> bool {
        self.translation_flag(peer_id) != TranslationFlag::Unknown
            || crate::open_chat_prefetch::has_failed(self, to_data_peer(peer_id))
            || read_session(self, |s| {
                let user = to_data_peer(peer_id).to_user().and_then(|id| s.user(id));
                user.is_some_and(|user| user.is_self() || user.is_service_user())
            })
    }

    fn translation_flag(&self, peer_id: PeerId) -> TranslationFlag {
        read_session(self, |s| {
            let peer = s.peer(to_data_peer(peer_id));
            peer.map_or(TranslationFlag::Unknown, |peer| peer.common().translations)
        })
    }

    /// Calls `messages.togglePeerTranslations` and updates cached state.
    pub(crate) fn toggle_peer_translations_live(
        &self,
        peer_id: PeerId,
        disabled: bool,
    ) -> Result<(), String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let show = move |live: &Self, disabled: bool| {
            write_session(live, |s| {
                if let Some(peer) = s.peer_mut(to_data_peer(peer_id)) {
                    peer.common_mut().translations = TranslationFlag::from_disabled(disabled);
                }
            });
        };
        let _click = self.chat_actions.click();
        let shown = move |live: &Self| live.translation_flag(peer_id) == TranslationFlag::Disabled;
        let before = shown(self);
        let data_peer = to_data_peer(peer_id);
        let change = Change::new(
            Lane::Chat(data_peer),
            ChatAction::HideTranslation,
            move |live| show(live, disabled),
            move |live| {
                if shown(live) == disabled {
                    show(live, before);
                }
            },
            move |live| async move {
                let rpc = live.runtime().rpc().clone();
                let request = tl_fns::messages::TogglePeerTranslations { disabled, peer };
                let answer = rpc.invoke(&request).await;
                answer.map(|_| Answer::Done).map_err(|e| e.to_string())
            },
        );
        self.act(change.of(Thing::TranslationHidden(data_peer)));
        Ok(())
    }

    /// Returns the user's "Do not translate" language list.
    pub(crate) fn do_not_translate_languages_live(&self) -> Vec<String> {
        with_compose_extras(self, |st| st.do_not_translate_languages.clone())
    }

    /// Replaces the user's "Do not translate" language list (deduplicated lowercase codes).
    pub(crate) fn set_do_not_translate_languages_live(&self, langs: Vec<String>) {
        let mut unique = Vec::new();
        for l in langs {
            let norm = l.trim().to_ascii_lowercase();
            if !norm.is_empty() && !unique.contains(&norm) {
                unique.push(norm);
            }
        }
        with_compose_extras(self, |st| {
            st.do_not_translate_languages = unique;
        });
    }

    /// Returns the preferred target translation language code.
    pub(crate) fn target_translation_language_live(&self) -> String {
        with_compose_extras(self, |st| st.target_translation_language.clone())
    }

    /// Sets the preferred target translation language code.
    pub(crate) fn set_target_translation_language_live(&self, lang: String) {
        let norm = lang.trim().to_ascii_lowercase();
        if !norm.is_empty() {
            with_compose_extras(self, |st| {
                st.target_translation_language = norm;
            });
        }
    }

    // =========================================================================
    // 5. Reactions (available catalog, multi-reaction, who-reacted, default, saved tags)
    // =========================================================================

    /// Fetches available reactions via `messages.getAvailableReactions`, cached by hash.
    pub(crate) fn available_reactions_live(&self) -> Vec<AvailableReactionItem> {
        let already = with_compose_extras(self, |st| {
            st.available_reactions_loaded
                .then(|| st.available_reactions.clone())
        });
        if let Some(list) = already {
            return list;
        }
        self.load_named("available reactions", |live| {
            live.load_available_reactions().map(drop)
        });
        with_compose_extras(self, |st| st.available_reactions.clone())
    }

    /// Explicitly refreshes available reactions sending the cached `hash` (`NotModified` preserves cache).
    pub fn refresh_available_reactions_live(&self) -> Vec<AvailableReactionItem> {
        self.load_available_reactions().unwrap_or_else(|err| {
            debug!(error = %err, "messages.getAvailableReactions failed");
            with_compose_extras(self, |st| st.available_reactions.clone())
        })
    }

    fn load_available_reactions(&self) -> Result<Vec<AvailableReactionItem>, String> {
        let current_hash = with_compose_extras(self, |st| st.available_reactions_hash);
        let request = tl_fns::messages::GetAvailableReactions { hash: current_hash };
        match invoke_rpc(self, request)? {
            tl_enums::messages::AvailableReactions::NotModified => {
                Ok(with_compose_extras(self, |st| {
                    st.available_reactions_loaded = true;
                    st.available_reactions.clone()
                }))
            }
            tl_enums::messages::AvailableReactions::AvailableReactions(data) => {
                let items: Vec<AvailableReactionItem> = data
                    .reactions
                    .into_iter()
                    .map(|tl_enums::AvailableReaction::AvailableReaction(r)| {
                        AvailableReactionItem {
                            emoji: r.reaction,
                            title: r.title,
                            is_premium: r.premium,
                            inactive: r.inactive,
                        }
                    })
                    .filter(|r| !r.inactive)
                    .collect();
                with_compose_extras(self, |st| {
                    st.available_reactions_hash = data.hash;
                    st.available_reactions_loaded = true;
                    st.available_reactions = items.clone();
                });
                Ok(items)
            }
        }
    }

    /// Returns cached top reaction emojis from `messages.getTopReactions` (fetching once on first
    /// call via `tg_api::cached_lists::ReactionsSync::refresh_top`, matching `Data::Reactions`).
    pub(crate) fn top_reactions_live(&self) -> Vec<String> {
        let already = with_compose_extras(self, |st| {
            st.top_reactions_loaded
                .then(|| top_reaction_strings(&st.reactions_sync.top, true))
        });
        if let Some(list) = already {
            return list;
        }
        self.load_named("top reactions", |live| live.load_top_reactions(true));
        with_compose_extras(self, |st| {
            top_reaction_strings(&st.reactions_sync.top, true)
        })
    }

    /// Explicitly refreshes top reactions via `tg_api::cached_lists::ReactionsSync::refresh_top`
    /// (`messages.getTopReactions(limit = 14, hash)`), preserving cache on `NotModified` and
    /// resetting `top_hash = 0` on RPC error (`data_message_reactions.cpp:972-991`).
    pub fn refresh_top_reactions_live(&self, force: bool) -> Vec<String> {
        if let Err(err) = self.load_top_reactions(force) {
            debug!(error = %err, "messages.getTopReactions failed");
        }
        with_compose_extras(self, |st| {
            top_reaction_strings(&st.reactions_sync.top, true)
        })
    }

    fn load_top_reactions(&self, force: bool) -> Result<(), String> {
        let mut sync = with_compose_extras(self, |st| st.reactions_sync.clone());
        let now_ms = (now_unix_i32().max(0) as u64).saturating_mul(1_000);
        let rpc = self.runtime().rpc().clone();
        let (sync, outcome) = block_on_runtime(self.runtime().tokio_handle(), async move {
            let asked = sync.refresh_top(&rpc, now_ms, force);
            let outcome = with_rpc_timeout(COMPOSE_EXTRAS_RPC_TIMEOUT, asked).await;
            (sync, outcome)
        });
        with_compose_extras(self, |st| {
            // The other lists may have been read meanwhile. A refusal has reset the hash.
            st.reactions_sync.top_hash = sync.top_hash;
            if outcome.is_ok() {
                st.reactions_sync.top = sync.top;
                st.reactions_sync.last_top_ms = sync.last_top_ms;
                st.top_reactions_loaded = true;
            }
        });
        outcome.map(drop)
    }

    /// Asks for the custom emoji among the first `reactions`, the ones a menu has room for.
    fn load_shown_reactions(&self, reactions: &[String]) {
        let shown = reactions.iter().take(SHOWN_REACTIONS);
        let ids: Vec<u64> = shown
            .filter_map(|key| key.strip_prefix("custom:")?.parse().ok())
            .collect();
        if !ids.is_empty() {
            crate::custom_emoji_loader::request(self, &ids);
        }
    }

    /// Returns the ordered emoji list for the message context-menu reaction strip following
    /// tdesktop's `Data::LookupPossibleReactions` (`data_message_reactions.cpp:180-351`):
    /// user's favorite/default reaction rotated to front, followed by `messages.getTopReactions`,
    /// followed by remaining active `messages.getAvailableReactions`, filtered by `peer_id`'s
    /// allowed reactions policy and account Premium status.
    pub(crate) fn reaction_strip_emojis_live(&self, peer_id: Option<PeerId>) -> Vec<String> {
        let top = self.top_reactions_live();
        let available = self.available_reactions_live();
        let fav = self.default_reaction_live();

        let (is_premium, peer_allowed) = read_session(self, |s| {
            let premium = s
                .peer(s.self_peer_id())
                .and_then(|p| p.as_user())
                .is_some_and(|u| u.is_premium());
            let allowed = peer_id.and_then(|pid| {
                let dp = to_data_peer(pid);
                match s.peer(dp)? {
                    tg_data::Peer::Chat(c)
                        if c.common.loaded_status >= tg_data::LoadedStatus::Full =>
                    {
                        Some(c.allowed_reactions.clone())
                    }
                    tg_data::Peer::Channel(ch)
                        if ch.common.loaded_status >= tg_data::LoadedStatus::Full =>
                    {
                        Some(ch.allowed_reactions.clone())
                    }
                    _ => None,
                }
            });
            (premium, allowed)
        });

        let allowed_filter = |emoji: &str| -> bool {
            let is_custom = emoji.starts_with("custom:");
            if is_custom && !is_premium {
                return false;
            }
            match &peer_allowed {
                None => !is_custom,
                Some(allowed) => match allowed.kind {
                    tg_data::AllowedReactionsType::All => true,
                    tg_data::AllowedReactionsType::Default => !is_custom,
                    tg_data::AllowedReactionsType::Some => {
                        let target = reaction_str_to_data(emoji);
                        allowed.some.contains(&target)
                    }
                },
            }
        };

        // `Data::LookupPossibleReactions`: the star is the first.
        let star = || crate::inline_reactions::reaction_key(&ReactionId::Paid);
        let paid = peer_allowed.as_ref().is_some_and(|a| a.paid_enabled);
        if let Some(ref allowed) = peer_allowed
            && allowed.kind == tg_data::AllowedReactionsType::Some
            && allowed.some.is_empty()
        {
            return paid.then(star).into_iter().collect();
        }

        let mut ordered = Vec::new();
        let mut push_unique = |emoji: String| {
            if !emoji.is_empty() && allowed_filter(&emoji) && !ordered.contains(&emoji) {
                ordered.push(emoji);
            }
        };

        for emoji in top {
            // Skip premium-only standard reactions for non-premium accounts when known in `available`.
            let blocked_by_premium = !is_premium
                && available
                    .iter()
                    .find(|a| a.emoji == emoji)
                    .is_some_and(|a| a.is_premium);
            if !blocked_by_premium {
                push_unique(emoji);
            }
        }
        for item in &available {
            if !item.inactive && (is_premium || !item.is_premium) {
                push_unique(item.emoji.clone());
            }
        }
        if let Some(ref allowed) = peer_allowed
            && allowed.kind == tg_data::AllowedReactionsType::Some
        {
            for id in &allowed.some {
                if let Some(emoji) = data_reaction_to_strip_string(id, is_premium) {
                    push_unique(emoji);
                }
            }
        }

        // Rotate favorite/default reaction to the front if present (`data_message_reactions.cpp:317`).
        if let Some(pos) = ordered.iter().position(|e| e == &fav)
            && pos > 0
        {
            let item = ordered.remove(pos);
            ordered.insert(0, item);
        }
        self.load_shown_reactions(&ordered);
        if paid {
            ordered.retain(|key| *key != star());
            ordered.insert(0, star());
        }
        ordered
    }

    /// Toggles `emoji` reaction on `msg_id` while supporting multiple reactions per message
    /// (up to 3 simultaneous reactions for Telegram Premium accounts, 1 for standard accounts).
    pub(crate) fn toggle_reaction_live(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        emoji: &str,
    ) -> Result<Vec<ReactionCounter>, String> {
        self.toggle_own_reaction(peer_id, msg_id, reaction_str_to_data(emoji), |s| {
            let own = s.peer(s.self_peer_id()).and_then(|p| p.as_user());
            if own.is_some_and(|u| u.is_premium()) {
                MAX_REACTIONS_PREMIUM
            } else {
                MAX_REACTIONS_STANDARD
            }
        })?;
        let id = DataFullMsgId::new(to_data_peer(peer_id), to_data_msg(msg_id));
        Ok(read_session(self, |s| {
            s.message(id)
                .map(|m| message_to_history_message(s, m).reactions)
                .unwrap_or_default()
        }))
    }

    /// Loads who reacted to `msg_id` via `messages.getMessageReactionsList`.
    pub(crate) fn message_reactions_list_live(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        reaction_filter: Option<&str>,
        offset: Option<&str>,
        limit: usize,
    ) -> Result<MessageReactionsPage, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let req = tl_fns::messages::GetMessageReactionsList {
            peer,
            id: msg_id.0,
            reaction: reaction_filter.map(reaction_str_to_tl),
            offset: offset.map(str::to_owned),
            limit: limit.clamp(1, 100) as i32,
        };
        let tl_enums::messages::MessageReactionsList::MessageReactionsList(list) =
            invoke_rpc(self, req)?;
        write_session(self, |session| {
            apply_tl_users_and_chats(session, &list.users, &list.chats);
        });
        let entries = read_session(self, |session| {
            list.reactions
                .iter()
                .map(|tl_enums::MessagePeerReaction::MessagePeerReaction(r)| {
                    let pid = peer_id_from_tl(&r.peer_id);
                    ReactionPeerEntry {
                        peer_id: from_data_peer(pid),
                        name: peer_real_name(session, pid),
                        username: session.peer(pid).and_then(peer_primary_username),
                        emoji: tl_reaction_to_display(&r.reaction),
                        date_unix: r.date,
                        is_my: r.my,
                        color_index: peer_color_index(session, pid),
                    }
                })
                .collect()
        });
        Ok(MessageReactionsPage {
            total_count: list.count.max(0) as u32,
            entries,
            next_offset: list.next_offset,
        })
    }

    /// Returns the cached default quick reaction emoji.
    pub(crate) fn default_reaction_live(&self) -> String {
        let reaction = with_compose_extras(self, |st| st.default_reaction.clone());
        self.load_shown_reactions(std::slice::from_ref(&reaction));
        reaction
    }

    /// Sets the user's default quick reaction via `messages.setDefaultReaction`.
    pub(crate) fn set_default_reaction_live(&self, emoji: &str) -> Result<(), String> {
        let trimmed = emoji.trim();
        if trimmed.is_empty() {
            return Err("Default reaction cannot be empty.".to_owned());
        }
        let _ = invoke_rpc(
            self,
            tl_fns::messages::SetDefaultReaction {
                reaction: reaction_str_to_tl(trimmed),
            },
        )?;
        with_compose_extras(self, |st| {
            st.default_reaction = trimmed.to_owned();
        });
        self.bridge_state().notify_ui();
        Ok(())
    }

    /// Fetches Saved Messages reaction tags via `messages.getSavedReactionTags` (cached by hash).
    pub(crate) fn saved_reaction_tags_live(
        &self,
        peer_id: Option<PeerId>,
    ) -> Vec<SavedReactionTagItem> {
        let shown = self.read_shown(format!("saved tags {peer_id:?}"), TAGS_FRESH, move |live| {
            live.load_saved_reaction_tags(peer_id)
        });
        shown.unwrap_or_else(|| {
            with_compose_extras(self, |st| {
                let cached = st.saved_tags_cache.get(&peer_id);
                cached.map(|(_, tags)| tags.clone()).unwrap_or_default()
            })
        })
    }

    /// `Reactions::requestMyTags` (`data/data_message_reactions.cpp:1053-1077`). The session is
    /// free while the server thinks: the window reads it in every frame.
    fn load_saved_reaction_tags(
        &self,
        peer_id: Option<PeerId>,
    ) -> Result<Vec<SavedReactionTagItem>, String> {
        let sublist = peer_id.map(to_data_peer);
        let request = read_session(self, |s| tl_fns::messages::GetSavedReactionTags {
            peer: sublist.map(|peer| input_peer_for(s, peer)),
            hash: s.saved_reaction_tags().hash_for(sublist),
        });
        let answer = invoke_rpc(self, request);
        let (hash, items) = write_session(self, |s| {
            let store = s.saved_reaction_tags_mut();
            match answer {
                Ok(answer) => tg_api::saved::apply_saved_reaction_tags(store, sublist, answer),
                Err(error) => {
                    // `data_message_reactions.cpp:1075`: the next request does not use the hash.
                    store.reset_hash_on_error(sublist);
                    return Err(error);
                }
            }
            let item = |t: &tg_data::SavedReactionTagData| SavedReactionTagItem {
                emoji: match &t.reaction {
                    ReactionId::Emoji(e) => e.clone(),
                    ReactionId::Custom(doc) => format!("custom:{}", doc.0),
                    ReactionId::Paid => "⭐".to_owned(),
                },
                title: t.title.clone(),
                count: t.count.max(0) as u32,
            };
            let items: Vec<_> = store.tags_for(sublist).iter().map(item).collect();
            Ok((store.hash_for(sublist), items))
        })?;
        with_compose_extras(self, |st| {
            let cached = (hash, items.clone());
            st.saved_tags_cache.insert(peer_id, cached);
        });
        Ok(items)
    }

    /// Converts `messages.getSavedReactionTags` into [`SearchTagChip`]s for `DialogsBackend::search_tags`.
    pub(crate) fn search_tags_live(&self) -> Vec<SearchTagChip> {
        self.saved_reaction_tags_live(None)
            .into_iter()
            .map(|tag| {
                let label = match tag.title {
                    Some(ref title) if !title.is_empty() => format!("{} {}", tag.emoji, title),
                    _ => tag.emoji.clone(),
                };
                SearchTagChip {
                    id: tag.emoji,
                    label,
                    count: tag.count,
                }
            })
            .collect()
    }

    // =========================================================================
    // 6. Polls (`messages.getPollVotes`, retract vote, stop poll)
    // =========================================================================

    /// Fetches voters for a non-anonymous poll via `messages.getPollVotes`.
    pub(crate) fn poll_votes_live(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        option_index: Option<usize>,
        offset: Option<&str>,
        limit: usize,
    ) -> Result<PollVotesPage, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let data_peer = to_data_peer(peer_id);
        let data_msg = to_data_msg(msg_id);
        let answer_options: Vec<Vec<u8>> = read_session(self, |s| {
            s.message(DataFullMsgId::new(data_peer, data_msg))
                .and_then(|m| match m.media() {
                    Some(MessageMedia::Poll(p)) => {
                        Some(p.answers.iter().map(|a| a.option.clone()).collect())
                    }
                    _ => None,
                })
                .unwrap_or_default()
        });
        let requested_option = match option_index {
            Some(idx) => Some(
                answer_options
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| format!("Poll option index {idx} out of range."))?,
            ),
            None => None,
        };
        let req = tl_fns::messages::GetPollVotes {
            peer,
            id: msg_id.0,
            option: requested_option.clone(),
            offset: offset.map(str::to_owned),
            limit: limit.clamp(1, 100) as i32,
        };
        let tl_enums::messages::VotesList::VotesList(list) = invoke_rpc(self, req)?;
        write_session(self, |session| {
            apply_tl_users_and_chats(session, &list.users, &list.chats);
        });
        let voters = read_session(self, |session| {
            list.votes
                .iter()
                .map(|vote| {
                    let (pid, chosen_bytes, date) = match vote {
                        tl_enums::MessagePeerVote::MessagePeerVote(v) => {
                            (peer_id_from_tl(&v.peer), vec![v.option.clone()], v.date)
                        }
                        tl_enums::MessagePeerVote::InputOption(v) => (
                            peer_id_from_tl(&v.peer),
                            requested_option.clone().into_iter().collect(),
                            v.date,
                        ),
                        tl_enums::MessagePeerVote::Multiple(v) => {
                            (peer_id_from_tl(&v.peer), v.options.clone(), v.date)
                        }
                    };
                    let option_indices: Vec<usize> = chosen_bytes
                        .iter()
                        .filter_map(|opt| answer_options.iter().position(|a| a == opt))
                        .collect();
                    PollVoterEntry {
                        peer_id: from_data_peer(pid),
                        name: peer_real_name(session, pid),
                        username: session.peer(pid).and_then(peer_primary_username),
                        option_indices,
                        date_unix: date,
                        color_index: peer_color_index(session, pid),
                    }
                })
                .collect()
        });
        Ok(PollVotesPage {
            total_count: list.count.max(0) as u32,
            voters,
            next_offset: list.next_offset,
        })
    }

    /// Stops/closes a poll via `messages.editMessage` with `InputMediaPoll { poll.closed = true }`.
    ///
    /// Direct port of `Api::Polls::close` (`api/api_polls.cpp:430-459`).
    pub(crate) fn stop_poll_live(&self, peer_id: PeerId, msg_id: MsgId) -> Result<(), String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let data_peer = to_data_peer(peer_id);
        let data_msg = to_data_msg(msg_id);
        let poll_data = read_session(self, |s| {
            s.message(DataFullMsgId::new(data_peer, data_msg))
                .and_then(|m| match m.media() {
                    Some(MessageMedia::Poll(p)) => Some(p.clone()),
                    _ => None,
                })
        })
        .ok_or_else(|| "Poll message not found in session.".to_owned())?;

        if poll_data.closed {
            return Ok(());
        }

        let answers: Vec<tl_enums::PollAnswer> = poll_data
            .answers
            .iter()
            .map(|ans| {
                tl_enums::PollAnswer::PollAnswer(tl_types::PollAnswer {
                    text: tl_enums::TextWithEntities::TextWithEntities(
                        tl_types::TextWithEntities {
                            text: ans.text.text.clone(),
                            entities: Vec::new(),
                        },
                    ),
                    option: ans.option.clone(),
                    media: None,
                    added_by: None,
                    date: None,
                })
            })
            .collect();

        let closed_poll = tl_enums::Poll::Poll(tl_types::Poll {
            id: poll_data.id.0 as i64,
            closed: true,
            public_voters: poll_data.public_voters,
            multiple_choice: poll_data.multiple_choice,
            quiz: poll_data.quiz,
            open_answers: false,
            revoting_disabled: false,
            shuffle_answers: false,
            hide_results_until_close: false,
            creator: true,
            subscribers_only: false,
            question: tl_enums::TextWithEntities::TextWithEntities(tl_types::TextWithEntities {
                text: poll_data.question.text.clone(),
                entities: Vec::new(),
            }),
            answers,
            close_period: poll_data.close_period,
            close_date: poll_data.close_date,
            countries_iso2: None,
            hash: 0,
        });

        let req = tl_fns::messages::EditMessage {
            no_webpage: false,
            invert_media: false,
            peer,
            id: msg_id.0,
            message: None,
            media: Some(tl_enums::InputMedia::Poll(tl_types::InputMediaPoll {
                poll: closed_poll,
                correct_answers: None,
                attached_media: None,
                solution: None,
                solution_entities: None,
                solution_media: None,
            })),
            reply_markup: None,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            quick_reply_shortcut_id: None,
            rich_message: None,
        };
        self.close_poll(DataFullMsgId::new(data_peer, data_msg), req);
        Ok(())
    }

    // =========================================================================
    // 7. Live Message Effects (`messages.getAvailableEffects`)
    // =========================================================================

    /// Fetches (and hash-caches) the available message effects catalog via
    /// `messages.getAvailableEffects`, mirroring `Data::Reactions::requestEffects`
    /// (`data_message_reactions.cpp:1099-1241`).
    pub fn refresh_available_effects(&self) -> Result<Vec<AvailableMessageEffect>, String> {
        let hash = with_compose_extras(self, |st| st.available_effects_hash);
        let resp = invoke_rpc(self, tl_fns::messages::GetAvailableEffects { hash })?;
        match resp {
            tl_enums::messages::AvailableEffects::NotModified => {
                Ok(with_compose_extras(self, |st| {
                    st.available_effects_loaded = true;
                    st.available_effects.clone()
                }))
            }
            tl_enums::messages::AvailableEffects::AvailableEffects(data) => {
                let mut docs = HashMap::new();
                for doc_enum in data.documents {
                    if let tl_enums::Document::Document(doc) = doc_enum {
                        docs.insert(doc.id, doc);
                    }
                }
                let items: Vec<AvailableMessageEffect> = data
                    .effects
                    .into_iter()
                    .map(|tl_enums::AvailableEffect::AvailableEffect(eff)| {
                        let id = eff.id as u64;
                        let (name, accent_rgb) = effect_name_and_accent(id, &eff.emoticon);
                        AvailableMessageEffect {
                            id,
                            emoji: eff.emoticon,
                            name,
                            premium_required: eff.premium_required,
                            static_icon_id: eff.static_icon_id,
                            effect_sticker_id: eff.effect_sticker_id,
                            effect_animation_id: eff.effect_animation_id,
                            lottie_json: None,
                            accent_rgb,
                        }
                    })
                    .collect();
                with_compose_extras(self, |st| {
                    st.available_effects_hash = data.hash;
                    st.available_effects_loaded = true;
                    st.available_effects = items.clone();
                    st.effect_documents = docs;
                    st.effect_lottie_cache.clear();
                });
                self.bridge_state().notify_ui();
                Ok(items)
            }
        }
    }

    /// Returns cached available message effects, querying `messages.getAvailableEffects` on
    /// first access.
    pub(crate) fn available_effects_live(&self) -> Vec<AvailableMessageEffect> {
        let cached = with_compose_extras(self, |st| {
            st.available_effects_loaded
                .then(|| st.available_effects.clone())
        });
        if let Some(list) = cached {
            return list;
        }
        self.load_named("effects", |live| live.refresh_available_effects().map(drop));
        with_compose_extras(self, |st| st.available_effects.clone())
    }

    /// Downloads and decompresses the `.tgs` / Lottie JSON animation attached to `effect_id`
    /// (`effect_animation_id` or `effect_sticker_id` from `messages.getAvailableEffects`).
    pub(crate) fn effect_lottie_json_live(&self, effect_id: u64) -> Option<String> {
        let shown =
            || with_compose_extras(self, |st| st.effect_lottie_cache.get(&effect_id).cloned());
        if let Some(cached) = shown() {
            return cached;
        }
        let name = effect_name(effect_id);
        self.load_named(name, move |live| live.load_effect(effect_id));
        shown().flatten()
    }

    fn load_effect(&self, effect_id: u64) -> Result<(), String> {
        if !with_compose_extras(self, |st| st.available_effects_loaded) {
            self.refresh_available_effects()?;
        }
        let doc = with_compose_extras(self, |st| {
            let eff = st.available_effects.iter().find(|e| e.id == effect_id)?;
            eff.effect_animation_id
                .and_then(|id| st.effect_documents.get(&id).cloned())
                .or_else(|| st.effect_documents.get(&eff.effect_sticker_id).cloned())
        });
        let Some(doc) = doc else {
            // There is no such effect.
            with_compose_extras(self, |st| st.effect_lottie_cache.insert(effect_id, None));
            return Ok(());
        };

        let location = tl_enums::InputFileLocation::InputDocumentFileLocation(
            tl_types::InputDocumentFileLocation {
                id: doc.id,
                access_hash: doc.access_hash,
                file_reference: doc.file_reference.clone(),
                thumb_size: String::new(),
            },
        );
        let downloaded = download_file_bytes(
            self.runtime().rpc(),
            self.runtime().tokio_handle(),
            doc.dc_id,
            location,
            (doc.size > 0).then_some(doc.size as u64),
        );
        let bytes = downloaded.map_err(|err| err.to_string())?;
        let parsed = decompress_tgs_to_lottie_json(&bytes).ok().or_else(|| {
            String::from_utf8(bytes)
                .ok()
                .filter(|s| s.trim_start().starts_with('{'))
        });
        with_compose_extras(self, |st| {
            st.effect_lottie_cache.insert(effect_id, parsed);
        });
        Ok(())
    }
}

/// The name of the preview of a link for [`LiveSession::load_named`].
pub(crate) fn link_preview_name(url: &str) -> String {
    format!("link {}", url.trim())
}

/// The name of the animation of an effect for [`LiveSession::load_named`].
pub(crate) fn effect_name(effect_id: u64) -> String {
    format!("effect {effect_id}")
}

fn data_reaction_to_strip_string(id: &ReactionId, allow_custom: bool) -> Option<String> {
    match id {
        ReactionId::Emoji(e) if !e.is_empty() => Some(e.clone()),
        ReactionId::Custom(doc_id) if allow_custom && !doc_id.is_zero() => {
            Some(format!("custom:{}", doc_id.0))
        }
        ReactionId::Paid | ReactionId::Emoji(_) | ReactionId::Custom(_) => None,
    }
}

fn top_reaction_strings(list: &[ReactionId], allow_custom: bool) -> Vec<String> {
    list.iter()
        .filter_map(|id| data_reaction_to_strip_string(id, allow_custom))
        .collect()
}
