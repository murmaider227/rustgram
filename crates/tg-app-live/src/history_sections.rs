//! Live extended history sections, polls, forwarding options, rich drafts, and real-time
//! section updates for [`LiveSession`].
//!
//! Port origin:
//! - `Telegram/SourceFiles/data/data_forum.cpp`, `data/data_forum_topic.cpp`
//! - `Telegram/SourceFiles/data/components/scheduled_messages.cpp`
//! - `Telegram/SourceFiles/data/data_replies_list.cpp`
//! - `Telegram/SourceFiles/history/admin_log/history_admin_log_inner.cpp`
//! - `Telegram/SourceFiles/data/data_saved_messages.cpp`, `data/data_saved_sublist.cpp`
//! - `Telegram/SourceFiles/api/api_polls.cpp`, `data/data_poll.cpp`
//! - `Telegram/SourceFiles/api/api_editing.cpp` (rescheduling)
//! - `Telegram/SourceFiles/data/data_drafts.cpp` (rich per-thread drafts)

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tg_api::RpcClient;
use tg_api::SendOptions;
use tg_api::convert::{
    apply_tl_users_and_chats, entities_from_tl_for_text, input_peer_for, input_user_for,
    message_from_tl, peer_id_from_tl, text_with_entities_from_tl,
};
use tg_data::{
    ChannelFlags, ChannelId, Draft, DraftKey, FullMsgId as DataFullMsgId, MessageContent,
    MessageMedia, MsgId as DataMsgId, PeerId as DataPeerId, PeerUpdateFlags, PollAnswer,
    PollAnswerVoters, PollData, PollId, PollResults, ReplyInfo, Session, UserId as DataUserId,
    WebPageDraft, scheduled_local_to_remote_id,
};
use tg_tl::{RemoteCall, enums as tl_enums, functions as tl_fns, types as tl_types};
use tokio::sync::{RwLock, broadcast};
use tracing::debug;

use crate::background_edits::Edit;
use crate::background_sends::{MediaSend, MediaSource, action_place};
use crate::bridge::LiveBridgeState;
use crate::chat_actions::{Answer, Change, Lane, Thing, ask_updates};
use crate::chat_list_actions::changed;
use crate::convert::{
    avatar_rgb_for_color_index, data_text_to_ui_text, from_data_msg, from_data_peer,
    history_messages_ordered, initials_from_name, known_peer_ids, message_to_history_message,
    now_unix_i32, peer_display_title, to_data_msg, to_data_peer, ui_text_to_data_text,
    ui_text_to_tl_entities,
};
use crate::list_loads::Wanted;
use crate::media::{block_on_runtime, with_rpc_timeout};
use crate::preview_text::peer_real_name;
use crate::section_sends::{SectionText, SentContent, SentInSection};
use crate::session::LiveSession;
use crate::upload::SendMediaOptions;
use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::{
    HistoryMedia, HistoryMessage, ListState, PollAttachment, PollOption, SendMessageExtended,
    ServerList,
};
use tg_app_core::history::pending_sends::{ChatAction, SendAction, SendPlace, SubmitKind};
use tg_app_core::history::sections_model::{
    AdminLogAdmin, AdminLogEntry, AdminLogFilter, AdminLogFilterFlags, CreatePollRequest,
    DraftPage, FORUM_GENERAL_TOPIC_ID, FORUM_TOPIC_ICON_COLORS, ForumTopic, ForumTopicIconEntry,
    ForwardOptions, POLL_MAX_OPTIONS, ReplyQuote, SavedSublist, ScheduleTarget, ThreadKey,
    TopicMenu, default_forum_topic_icons, validate_create_poll,
};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_session::LaneRequest;

/// Default timeout for synchronous history-section RPCs.
const SECTIONS_RPC_TIMEOUT: Duration = Duration::from_secs(10);
const CREATE_RPC_TIMEOUT: Duration = Duration::from_secs(120);

/// Default page limit for `messages.getReplies`, `messages.getSavedHistory`, etc.
const SECTION_HISTORY_LIMIT: i32 = 50;

/// Default page limit for `messages.getForumTopics`, `channels.getAdminLog`, and `messages.getSavedDialogs`.
const SECTION_LIST_LIMIT: i32 = 100;

/// Edit parameters for `messages.editForumTopic` (rename / icon / close / hide).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForumTopicEdit {
    /// New topic title, if renaming.
    pub title: Option<String>,
    /// New custom emoji document ID (`Some(0)` clears custom icon), if changing icon.
    pub icon_emoji_id: Option<i64>,
    /// New closed/locked state, if toggling.
    pub closed: Option<bool>,
    /// New hidden state (for the General topic), if toggling.
    pub hidden: Option<bool>,
}

/// Extended options for `messages.forwardMessages` (drop author, drop captions, silent, schedule, topic, send-as).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveForwardOptions {
    /// Hide original author (`drop_author`).
    pub drop_author: bool,
    /// Strip captions from forwarded media (`drop_media_captions`).
    pub drop_media_captions: bool,
    /// Send silently without notification sound (`silent`).
    pub silent: bool,
    /// Optional scheduled Unix timestamp (or `SCHEDULED_UNTIL_ONLINE_TIMESTAMP`).
    pub schedule_date: Option<i32>,
    /// Optional forum topic / thread root ID in the destination chat (`top_msg_id`).
    pub top_msg_id: Option<MsgId>,
    /// Optional peer identity to forward as (`send_as`).
    pub send_as: Option<PeerId>,
}

impl From<ForwardOptions> for LiveForwardOptions {
    fn from(opts: ForwardOptions) -> Self {
        Self {
            drop_author: opts.drop_author,
            drop_media_captions: opts.drop_media_captions,
            ..Self::default()
        }
    }
}

/// Additional poll timing parameters supported by `inputMediaPoll` / `poll`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LivePollOptions {
    /// Optional countdown duration in seconds (`poll.close_period`).
    pub close_period: Option<i32>,
    /// Optional explicit Unix timestamp when the poll closes (`poll.close_date`).
    pub close_date: Option<i32>,
}

/// Read-state snapshot for a channel discussion / replies thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscussionReadState {
    /// Linked discussion supergroup peer ID hosting the comments.
    pub discussion_peer_id: PeerId,
    /// Root forwarded post message ID inside the discussion supergroup.
    pub discussion_root_msg_id: MsgId,
    /// Newest comment message ID, if known.
    pub max_id: Option<MsgId>,
    /// Highest read incoming comment ID (`read_inbox_max_id`).
    pub read_inbox_max_id: Option<MsgId>,
    /// Highest read outgoing comment ID (`read_outbox_max_id`).
    pub read_outbox_max_id: Option<MsgId>,
    /// Unread comment count reported by server or updated by `updateReadChannelDiscussionInbox`.
    pub unread_count: i32,
}

#[derive(Debug, Clone)]
struct DiscussionThreadMeta {
    discussion_peer_id: PeerId,
    discussion_root_msg_id: MsgId,
    root_post: Option<HistoryMessage>,
    max_id: Option<MsgId>,
    read_inbox_max_id: Option<MsgId>,
    read_outbox_max_id: Option<MsgId>,
    unread_count: i32,
    comments_loaded: bool,
    comments: Vec<HistoryMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AdminLogCacheKey {
    flags_bits: Option<u32>,
    admin_ids: Option<Vec<i64>>,
    query: String,
}

impl AdminLogCacheKey {
    fn from_filter(filter: &AdminLogFilter) -> Self {
        let flags_bits = filter.flags.and_then(|f| (!f.is_all()).then_some(f.0));
        let admin_ids = filter.admin_ids.as_ref().map(|ids| {
            let mut v: Vec<i64> = ids.iter().map(|p| p.0).collect();
            v.sort_unstable();
            v.dedup();
            v
        });
        Self {
            flags_bits,
            admin_ids,
            query: filter.search_query.trim().to_owned(),
        }
    }
}

/// The name of a part of the admin log for [`LiveSession::load_named`].
fn admin_log_name((peer_id, key): &(PeerId, AdminLogCacheKey)) -> String {
    format!("admin log {} {key:?}", peer_id.0)
}

#[path = "list_pages.rs"]
mod list_pages;
#[path = "place_pages.rs"]
mod place_pages;
pub(crate) use list_pages::{group_muted, lists_skipped, message_edited, topic_changed};
pub(crate) use place_pages::{message_added, message_deleted, message_unheard, messages_skipped};
use tg_app_core::history::places::PageAt;

/// Per-session mutable state for extended history sections, synchronized across clones of [`LiveSession`].
struct LiveHistorySectionsState {
    updates_listener_started: bool,
    next_random_id: u64,
    // Forum topics
    forum_topics_loaded: HashSet<PeerId>,
    forum_topics: HashMap<PeerId, Vec<ForumTopic>>,
    forum_pinned_order: HashMap<PeerId, Vec<MsgId>>,
    forum_hidden_topics: HashSet<(PeerId, MsgId)>,
    forum_topic_icons_loaded: bool,
    forum_topic_icons: Vec<ForumTopicIconEntry>,
    topic_messages_loaded: HashSet<(PeerId, MsgId)>,
    topic_messages: HashMap<(PeerId, MsgId), Vec<HistoryMessage>>,
    // Peer member custom ranks / tags (`messages.editChatParticipantRank`)
    member_ranks: HashMap<(PeerId, PeerId), String>,
    // Scheduled messages
    /// The chats whose scheduled messages are known.
    scheduled_loaded: HashSet<PeerId>,
    scheduled_messages: HashMap<PeerId, Vec<HistoryMessage>>,
    // Channel discussion / replies threads keyed by (channel_peer_id, channel_post_msg_id)
    discussion_threads: HashMap<(PeerId, MsgId), DiscussionThreadMeta>,
    // Admin log
    admin_log_cache: HashMap<(PeerId, AdminLogCacheKey), Vec<AdminLogEntry>>,
    /// Counts [`LiveSession::invalidate_admin_log_cache`].
    admin_log_changes: u64,
    admin_log_admins: HashMap<PeerId, Vec<AdminLogAdmin>>,
    // Saved messages sublists
    saved_sublists_loaded: HashSet<PeerId>,
    saved_sublists: HashMap<PeerId, Vec<SavedSublist>>,
    saved_pinned_order: HashMap<PeerId, Vec<PeerId>>,
    saved_sublist_messages_loaded: HashSet<(PeerId, PeerId)>,
    saved_sublist_messages: HashMap<(PeerId, PeerId), Vec<HistoryMessage>>,
    // Polls index & live voter tracking
    poll_message_index: HashMap<i64, Vec<(DataPeerId, DataMsgId)>>,
    poll_voters_by_option: HashMap<i64, BTreeMap<Vec<u8>, Vec<PeerId>>>,
    // Rich per-thread drafts
    rich_thread_drafts: HashMap<ThreadKey, RichThreadDraft>,
    // Pages of topics, comments, saved chats and direct messages (`place_pages.rs`)
    pages: place_pages::PlacePages,
    // Further pages of the lists of topics and saved chats (`list_pages.rs`)
    lists: list_pages::ListPages,
}

impl LiveHistorySectionsState {
    fn new() -> Self {
        Self {
            updates_listener_started: false,
            next_random_id: 1,
            forum_topics_loaded: HashSet::new(),
            forum_topics: HashMap::new(),
            forum_pinned_order: HashMap::new(),
            forum_hidden_topics: HashSet::new(),
            forum_topic_icons_loaded: false,
            forum_topic_icons: Vec::new(),
            topic_messages_loaded: HashSet::new(),
            topic_messages: HashMap::new(),
            member_ranks: HashMap::new(),
            scheduled_loaded: HashSet::new(),
            scheduled_messages: HashMap::new(),
            discussion_threads: HashMap::new(),
            admin_log_cache: HashMap::new(),
            admin_log_changes: 0,
            admin_log_admins: HashMap::new(),
            saved_sublists_loaded: HashSet::new(),
            saved_sublists: HashMap::new(),
            saved_pinned_order: HashMap::new(),
            saved_sublist_messages_loaded: HashSet::new(),
            saved_sublist_messages: HashMap::new(),
            poll_message_index: HashMap::new(),
            poll_voters_by_option: HashMap::new(),
            rich_thread_drafts: HashMap::new(),
            pages: place_pages::PlacePages::default(),
            lists: list_pages::ListPages::default(),
        }
    }

    fn next_random_id(&mut self) -> i64 {
        let now = now_unix_i32() as u64;
        self.next_random_id = self.next_random_id.wrapping_add(1);
        ((now << 24) ^ self.next_random_id ^ 0x5EC7_10A5_1234) as i64
    }
}

struct RegistryEntry {
    session_weak: Weak<RwLock<Session>>,
    state: Arc<Mutex<LiveHistorySectionsState>>,
}

fn sections_registry() -> &'static Mutex<HashMap<usize, RegistryEntry>> {
    static REGISTRY: OnceLock<Mutex<HashMap<usize, RegistryEntry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Follows the updates of polls, topics and scheduled messages from now on.
pub(crate) fn hear_updates(live: &LiveSession) {
    let _ = sections_state_for(live);
}

fn sections_state_for(live: &LiveSession) -> Arc<Mutex<LiveHistorySectionsState>> {
    let session_arc = live.runtime().session();
    let key = Arc::as_ptr(session_arc) as usize;
    let session_weak = Arc::downgrade(session_arc);

    let state = {
        let mut map = sections_registry()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.retain(|_, entry| entry.session_weak.strong_count() > 0);
        if let Some(entry) = map.get(&key)
            && entry.session_weak.ptr_eq(&session_weak)
        {
            Arc::clone(&entry.state)
        } else {
            let created = Arc::new(Mutex::new(LiveHistorySectionsState::new()));
            map.insert(
                key,
                RegistryEntry {
                    session_weak: session_weak.clone(),
                    state: Arc::clone(&created),
                },
            );
            created
        }
    };

    ensure_updates_listener(live, &state, session_weak);
    state
}

/// The state of `session`, if anything asked for it already.
fn known_sections_state(
    session: &Arc<RwLock<Session>>,
) -> Option<Arc<Mutex<LiveHistorySectionsState>>> {
    let map = sections_registry()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = map.get(&(Arc::as_ptr(session) as usize))?;
    let same = entry.session_weak.ptr_eq(&Arc::downgrade(session));
    same.then(|| Arc::clone(&entry.state))
}

/// Attaches the background updates listener for history sections (scheduled messages, polls,
/// forum topics, discussion read state, saved dialogs) when a [`LiveSession`] is constructed.
pub(crate) fn attach_history_sections_listener(live: &LiveSession) {
    let _ = sections_state_for(live);
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Applies section-specific updates from an RPC-returned `tl_enums::Updates` synchronously.
pub(crate) fn apply_updates_for_live_session(live: &LiveSession, updates: &tl_enums::Updates) {
    let state = sections_state_for(live);
    write_session(live, |session| {
        if let Ok(mut guard) = state.lock() {
            apply_tl_updates_container(session, &mut guard, updates);
        }
    });
    live.bridge_state().notify_ui();
}

fn ensure_updates_listener(
    live: &LiveSession,
    state: &Arc<Mutex<LiveHistorySectionsState>>,
    session_weak: Weak<RwLock<Session>>,
) {
    let should_spawn = {
        let Ok(mut guard) = state.lock() else {
            return;
        };
        if guard.updates_listener_started {
            false
        } else {
            guard.updates_listener_started = true;
            true
        }
    };
    if !should_spawn {
        return;
    }

    let handle = live.runtime().tokio_handle();
    let updates_rx = {
        let _guard = handle.enter();
        live.runtime().rpc().subscribe_updates()
    };
    let Some(mut rx) = updates_rx else {
        return;
    };

    let state_weak = Arc::downgrade(state);
    let bridge_weak: Weak<LiveBridgeState> = Arc::downgrade(live.bridge_state());

    handle.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(updates) => {
                    let Some(state_arc) = state_weak.upgrade() else {
                        break;
                    };
                    let Some(session_arc) = session_weak.upgrade() else {
                        break;
                    };
                    let changed = {
                        let mut session = session_arc.write().await;
                        let Ok(mut guard) = state_arc.lock() else {
                            continue;
                        };
                        apply_tl_updates_container(&mut session, &mut guard, &updates)
                    };
                    if let Some(bridge) = bridge_weak.upgrade() {
                        for (channel, person) in direct_messages_in(&updates) {
                            crate::layer233_extras::direct_message_came(&bridge, channel, person);
                        }
                    }
                    if changed && let Some(bridge) = bridge_weak.upgrade() {
                        bridge.notify_ui();
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    debug!(skipped, "live history sections updates listener lagged");
                    if let Some(session) = session_weak.upgrade() {
                        messages_skipped(&session, None);
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

// =============================================================================
// Internal RPC & Session helpers
// =============================================================================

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

/// Whether a topic is shown as closed.
fn topic_is_closed(live: &LiveSession, peer_id: PeerId, id: MsgId) -> Option<bool> {
    let state = sections_state_for(live);
    let state = state.lock().ok()?;
    let topics = state.forum_topics.get(&peer_id)?;
    let topic = topics.iter().find(|t| t.root_id == id)?;
    Some(topic.is_closed)
}

fn show_topic_closed(live: &LiveSession, peer_id: PeerId, id: MsgId, closed: bool) {
    let (peer, topic_id) = (to_data_peer(peer_id), to_data_msg(id));
    write_session(live, |session| {
        if let Some(topic) = session.ensure_forum(peer).topics.get_mut(&topic_id) {
            topic.closed = closed;
        }
    });
    if let Ok(mut state) = sections_state_for(live).lock()
        && let Some(topics) = state.forum_topics.get_mut(&peer_id)
        && let Some(topic) = topics.iter_mut().find(|t| t.root_id == id)
    {
        topic.is_closed = closed;
    }
}

fn invoke_rpc<R>(live: &LiveSession, req: R) -> Result<R::Return, String>
where
    R: RemoteCall + Send + Sync + 'static,
    R::Return: Send + 'static,
{
    let rpc = live.runtime().rpc().clone();
    block_on_runtime(live.runtime().tokio_handle(), async move {
        with_rpc_timeout(SECTIONS_RPC_TIMEOUT, async move { rpc.invoke(&req).await }).await
    })
}

fn input_peer(live: &LiveSession, peer_id: PeerId) -> Option<tl_enums::InputPeer> {
    let data_peer = to_data_peer(peer_id);
    let ip = read_session(live, |s| input_peer_for(s, data_peer));
    (!matches!(ip, tl_enums::InputPeer::Empty)).then_some(ip)
}

fn input_channel(live: &LiveSession, peer_id: PeerId) -> Option<tl_enums::InputChannel> {
    let data_peer = to_data_peer(peer_id);
    read_session(live, |s| {
        let ch = s.peer(data_peer)?.as_channel()?;
        Some(tl_enums::InputChannel::InputChannel(
            tl_types::InputChannel {
                channel_id: ch.channel_id().0 as i64,
                access_hash: ch.access_hash as i64,
            },
        ))
    })
}

fn extract_messages_payload(
    resp: tl_enums::messages::Messages,
) -> (
    Vec<tl_enums::Message>,
    Vec<tl_enums::Chat>,
    Vec<tl_enums::User>,
    Option<i32>,
) {
    match resp {
        tl_enums::messages::Messages::Messages(m) => (m.messages, m.chats, m.users, None),
        tl_enums::messages::Messages::Slice(s) => (s.messages, s.chats, s.users, None),
        tl_enums::messages::Messages::ChannelMessages(c) => {
            (c.messages, c.chats, c.users, (c.pts > 0).then_some(c.pts))
        }
        tl_enums::messages::Messages::NotModified(_) => (Vec::new(), Vec::new(), Vec::new(), None),
    }
}

fn parse_icon_emoji_id(raw: Option<&str>) -> Option<i64> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let digits = trimmed.strip_prefix("custom:").unwrap_or(trimmed);
    digits.parse::<i64>().ok()
}

pub(crate) fn make_reply_to_message(
    reply_to_msg_id: i32,
    top_msg_id: Option<i32>,
    quote: Option<&ReplyQuote>,
    session: &Session,
) -> tl_enums::InputReplyTo {
    let (quote_text, quote_entities, quote_offset) = match quote {
        Some(q) if !q.text.is_empty() => {
            let ui = tg_text::TextWithEntities {
                text: q.text.clone(),
                entities: q.entities.clone(),
            };
            let ents = ui_text_to_tl_entities(&ui, session);
            (
                Some(q.text.clone()),
                (!ents.is_empty()).then_some(ents),
                Some(q.offset_utf16),
            )
        }
        _ => (None, None, None),
    };
    tl_enums::InputReplyTo::Message(tl_types::InputReplyToMessage {
        reply_to_msg_id,
        top_msg_id,
        reply_to_peer_id: None,
        quote_text,
        quote_entities,
        quote_offset,
        monoforum_peer_id: None,
        todo_item_id: None,
        poll_option: None,
        quote_rich: None,
    })
}

// =============================================================================
// Public live methods on LiveSession
// =============================================================================

impl LiveSession {
    /// Returns the tracked channel PTS recorded by `SessionActor`'s single updates handler
    /// (populated by `messages.getForumTopics`, `messages.deleteTopicHistory`,
    /// `messages.search` `ChannelMessages`, dialogs, history, and pushed channel updates).
    #[must_use]
    pub fn updates_channel_pts(&self, channel_id: ChannelId) -> Option<i32> {
        let runtime = Arc::clone(self.runtime());
        block_on_runtime(self.runtime().tokio_handle(), async move {
            runtime
                .persisted_updates_state()
                .await
                .ok()
                .and_then(|s| s.channel_pts.get(&channel_id).copied())
        })
    }

    /// Returns the tracked common (non-channel) PTS recorded by `SessionActor`'s single updates
    /// handler (updated by `messages.deleteSavedHistory`, pushed updates, etc.).
    #[must_use]
    pub fn updates_common_pts(&self) -> i32 {
        let runtime = Arc::clone(self.runtime());
        block_on_runtime(self.runtime().tokio_handle(), async move {
            runtime.persisted_updates_state().await.map_or(0, |s| s.pts)
        })
    }

    /// Seeds initial common and/or channel PTS watermarks on `SessionActor`'s single updates
    /// handler.
    pub fn seed_updates_pts(&self, common_pts: i32, channel_pts: Option<(ChannelId, i32)>) {
        let runtime = Arc::clone(self.runtime());
        let mut persisted = tg_api::PersistedUpdatesState {
            pts: common_pts,
            ..tg_api::PersistedUpdatesState::default()
        };
        if let Some((ch_id, ch_pts)) = channel_pts {
            persisted.channel_pts.insert(ch_id, ch_pts);
        }
        block_on_runtime(self.runtime().tokio_handle(), async move {
            let _ = runtime.restore_updates_state(persisted).await;
        });
    }

    /// Applies a `messages.affectedHistory` `(pts, pts_count)` increment through `SessionActor`'s
    /// single updates handler (`ApiWrap::applyAffectedHistory`, `apiwrap.cpp:2338-2348`).
    pub fn apply_affected_history(
        &self,
        peer_id: Option<PeerId>,
        pts: i32,
        pts_count: i32,
    ) -> Result<(), String> {
        let runtime = Arc::clone(self.runtime());
        let data_peer = peer_id.map(to_data_peer);
        block_on_runtime(self.runtime().tokio_handle(), async move {
            runtime
                .apply_affected_history(data_peer, pts, pts_count)
                .await
                .map_err(|e| e.to_string())
        })
    }

    /// Initializes the PTS watermark for `channel_id` on `SessionActor`'s single updates handler
    /// (`ChannelData::ptsInit`, `data/data_channel.h:480-482`).
    pub fn init_channel_pts(&self, channel_id: ChannelId, pts: i32) -> Result<(), String> {
        let runtime = Arc::clone(self.runtime());
        block_on_runtime(self.runtime().tokio_handle(), async move {
            runtime
                .init_channel_pts(channel_id, pts)
                .await
                .map_err(|e| e.to_string())
        })
    }

    /// Feeds a channel `(pts, pts_count)` into `SessionActor`'s single updates handler
    /// (`ChannelData::ptsReceived` when `pts_count == 0`, `ChannelData::ptsUpdateAndApply`
    /// otherwise; `data/data_channel.h:483-488`).
    pub fn apply_channel_pts(
        &self,
        channel_id: ChannelId,
        pts: i32,
        pts_count: i32,
    ) -> Result<(), String> {
        let runtime = Arc::clone(self.runtime());
        block_on_runtime(self.runtime().tokio_handle(), async move {
            runtime
                .apply_channel_pts(channel_id, pts, pts_count)
                .await
                .map_err(|e| e.to_string())
        })
    }

    // -------------------------------------------------------------------------
    // 1. Forum Topics
    // -------------------------------------------------------------------------

    /// Loads forum topics for `peer_id` via `messages.getForumTopics` (cached after first fetch).
    #[must_use]
    pub fn get_forum_topics_live(&self, peer_id: PeerId) -> Vec<ForumTopic> {
        if self.topics_wanted(peer_id)
            && let Err(err) = self.load_more_forum_topics(peer_id)
        {
            debug!(peer = peer_id.0, error = %err, "messages.getForumTopics failed");
        }
        self.known_topics(peer_id)
    }

    /// The topics of `peer_id` that are known now; the first question asks the server in the
    /// background, see [`LiveSession::load_list`].
    pub(crate) fn forum_topics_now(&self, peer_id: PeerId) -> Vec<ForumTopic> {
        if self.topics_wanted(peer_id) && !self.show_preloaded_topics(peer_id) {
            self.load_list(ServerList::Topics(peer_id), move |live| {
                live.load_more_forum_topics(peer_id).map(drop)
            });
        } else {
            self.load_unknown_topics(peer_id);
        }
        let topics = self.known_topics(peer_id);
        self.load_topic_icons(&topics);
        topics
    }

    /// Asks for the custom emoji of `topics` that cannot be painted yet. Never waits.
    fn load_topic_icons(&self, topics: &[ForumTopic]) {
        let icons = topics.iter().filter_map(|t| t.custom_emoji.as_deref());
        let missing: Vec<u64> = icons
            .filter(|icon| !tg_ui::custom_emoji::has_registered_custom_emoji(icon))
            .filter_map(|icon| icon.parse().ok())
            .collect();
        if !missing.is_empty() {
            crate::custom_emoji_loader::request(self, &missing);
        }
    }

    /// Whether `peer_id` may have topics that were not loaded.
    fn topics_wanted(&self, peer_id: PeerId) -> bool {
        let loaded = sections_state_for(self)
            .lock()
            .is_ok_and(|g| g.forum_topics_loaded.contains(&peer_id));
        !loaded
            && !read_session(self, |s| {
                s.peer(to_data_peer(peer_id))
                    .is_some_and(|p| !p.as_channel().is_some_and(tg_data::Channel::is_forum))
            })
    }

    /// Shows the topics the session asked for to count them in the chat list, instead of asking
    /// again. `false`: there are none, or the list starts again from its top.
    fn show_preloaded_topics(&self, peer_id: PeerId) -> bool {
        let list = ServerList::Topics(peer_id);
        if list_pages::waits_for_restart(&sections_state_for(self), list) {
            return false;
        }
        let pages = read_session(self, |s| {
            s.forum(to_data_peer(peer_id))
                .filter(|f| f.all_loaded || f.offset != tg_data::ForumOffsets::default())
                .filter(|f| !f.topics.is_empty())
                .map(|f| (!f.all_loaded).then_some(f.total_count))
        });
        let Some(rest) = pages else {
            return false;
        };
        self.note_page(list, rest);
        self.sync_forum_topics_cache(peer_id, now_unix_i32());
        true
    }

    pub(crate) fn known_topics(&self, peer_id: PeerId) -> Vec<ForumTopic> {
        let state = sections_state_for(self);
        let known = state.lock().ok();
        known
            .and_then(|g| g.forum_topics.get(&peer_id).cloned())
            .unwrap_or_default()
    }

    /// See [`tg_app_core::history::backend::HistoryBackend::list_state`]. What fails or loads for
    /// one topic alone is not told.
    pub(crate) fn list_state_live(&self, list: ServerList) -> ListState {
        if let ServerList::Pinned(peer_id, topic) = list {
            return crate::search_and_info::pinned_state(self, peer_id, topic);
        }
        self.list_loads.state(list)
    }

    /// Loads the next paginated page of forum topics via `messages.getForumTopics`
    /// (`Forum::requestTopics` in `data/data_forum.cpp:175-217`), advancing
    /// `(offset_date, offset_id, offset_topic)`, feeding `resp.pts` into the updates handler,
    /// handling `forumTopicDeleted`, and clearing `ChannelFlags::FORUM` on
    /// `CHANNEL_FORUM_MISSING`.
    ///
    /// Returns `Ok(true)` if more pages remain, or `Ok(false)` when all topics are loaded.
    pub fn load_more_forum_topics(&self, peer_id: PeerId) -> Result<bool, String> {
        if input_peer(self, peer_id).is_none() {
            return Err("Forum peer not found in session.".to_owned());
        }
        let data_peer = to_data_peer(peer_id);
        let now = now_unix_i32();
        let rpc = self.runtime().rpc().clone();
        let session_arc = Arc::clone(self.runtime().session());
        let runtime = Arc::clone(self.runtime());
        let (sections, list) = (sections_state_for(self), ServerList::Topics(peer_id));

        let result = block_on_runtime(self.runtime().tokio_handle(), async move {
            let fut = async move {
                use tg_api::forum::{
                    apply_forum_topics_page, forum_topics_failed, forum_topics_request,
                };
                // The session is free while the server thinks: the window reads it in every frame.
                let page_opt = loop {
                    let mut session = session_arc.write().await;
                    if list_pages::take_restart(&sections, list) {
                        session.ensure_forum(data_peer).begin_reload();
                    }
                    let Some(request) = forum_topics_request(&mut session, data_peer, None) else {
                        break None;
                    };
                    let asked_for = session.ensure_forum(data_peer).next_page();
                    drop(session);
                    let answer = rpc.invoke(&request).await;
                    let mut session = session_arc.write().await;
                    // The list starts again from its top: this page is not the next one any more.
                    if session.ensure_forum(data_peer).next_page() != asked_for
                        || list_pages::waits_for_restart(&sections, list)
                    {
                        continue;
                    }
                    break match answer {
                        Ok(tl_enums::messages::ForumTopics::ForumTopics(resp)) => {
                            Some(apply_forum_topics_page(
                                &mut session,
                                None,
                                data_peer,
                                None,
                                &resp,
                                now,
                            ))
                        }
                        Err(error) => {
                            forum_topics_failed(&mut session, data_peer, &error);
                            return Err(tg_api::ApiError::Invocation(error));
                        }
                    };
                };
                // Ported from `Forum::applyReceivedTopics` (`data/data_forum.cpp:390-392`):
                // feed `resp.pts` (`channel->ptsReceived(pts)`) into `SessionActor`'s single
                // `UpdatesHandler`.
                if let Some(ref page) = page_opt
                    && let Some(ch_id) = data_peer.to_channel()
                    && page.pts > 0
                {
                    let _ = runtime.apply_channel_pts(ch_id, page.pts, 0).await;
                }
                Ok(page_opt)
            };
            match tokio::time::timeout(SECTIONS_RPC_TIMEOUT, fut).await {
                Ok(res) => res,
                Err(_) => Err(tg_api::ApiError::Invocation(
                    tg_api::InvocationError::Dropped,
                )),
            }
        });

        match result {
            Ok(Some(page)) => {
                let total = usize::try_from(page.total_count).unwrap_or(0);
                self.note_page(list, (!page.all_loaded).then_some(total));
                self.sync_forum_topics_cache(peer_id, now);
                Ok(!page.all_loaded)
            }
            Ok(None) => {
                self.note_page(list, None);
                self.sync_forum_topics_cache(peer_id, now);
                Ok(false)
            }
            Err(err) => {
                if matches!(
                    err,
                    tg_api::ApiError::Invocation(tg_api::InvocationError::Rpc(ref rpc_err))
                        if rpc_err.name == "CHANNEL_FORUM_MISSING"
                ) {
                    let state = sections_state_for(self);
                    if let Ok(mut g) = state.lock() {
                        g.forum_topics.remove(&peer_id);
                        g.forum_pinned_order.remove(&peer_id);
                        g.forum_topics_loaded.insert(peer_id);
                    }
                    self.note_page(list, None);
                    self.bridge_state().notify_ui();
                }
                Err(err.to_string())
            }
        }
    }

    /// Fetches specific forum topics by root message ID via `messages.getForumTopicsByID`
    /// (`Forum::requestSomeStale` in `data/data_forum.cpp:454-503`).
    pub fn load_forum_topics_by_id(
        &self,
        peer_id: PeerId,
        topic_ids: &[MsgId],
    ) -> Result<Vec<ForumTopic>, String> {
        if topic_ids.is_empty() {
            return Ok(Vec::new());
        }
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Forum peer not found in session.".to_owned());
        };
        let data_peer = to_data_peer(peer_id);
        let data_ids: Vec<DataMsgId> = topic_ids.iter().copied().map(to_data_msg).collect();
        let now = now_unix_i32();
        let rpc = self.runtime().rpc().clone();
        let session_arc = Arc::clone(self.runtime().session());
        let runtime = Arc::clone(self.runtime());

        let (applied_ids, _deleted_ids) =
            block_on_runtime(self.runtime().tokio_handle(), async move {
                let fut = async move {
                    let mut all_applied = Vec::new();
                    let mut all_deleted = Vec::new();
                    for chunk in data_ids.chunks(tg_data::TOPICS_STALE_PER_REQUEST) {
                        let topics: Vec<i32> = chunk.iter().filter_map(|id| id.as_i32()).collect();
                        if topics.is_empty() {
                            continue;
                        }
                        let tl_enums::messages::ForumTopics::ForumTopics(resp) = rpc
                            .invoke(&tl_fns::messages::GetForumTopicsByID {
                                peer: peer.clone(),
                                topics,
                            })
                            .await
                            .map_err(tg_api::ApiError::from)?;
                        {
                            let mut session = session_arc.write().await;
                            let (applied, deleted, _) =
                                tg_api::forum::apply_tl_forum_topics_response(
                                    &mut session,
                                    None,
                                    data_peer,
                                    &resp,
                                    now,
                                );
                            all_applied.extend(applied);
                            all_deleted.extend(deleted);
                        }
                        // Ported from `Forum::applyReceivedTopics` (`data/data_forum.cpp:390-392`):
                        // feed `resp.pts` (`channel->ptsReceived(pts)`) into `SessionActor`'s
                        // single `UpdatesHandler`.
                        if let Some(ch_id) = data_peer.to_channel()
                            && resp.pts > 0
                        {
                            let _ = runtime.apply_channel_pts(ch_id, resp.pts, 0).await;
                        }
                    }
                    Ok::<_, tg_api::ApiError>((all_applied, all_deleted))
                };
                match tokio::time::timeout(SECTIONS_RPC_TIMEOUT, fut).await {
                    Ok(Ok(res)) => Ok(res),
                    Ok(Err(err)) => Err(err.to_string()),
                    Err(_) => Err("RPC timed out".to_owned()),
                }
            })?;

        self.sync_forum_topics_cache(peer_id, now);
        let topics = read_session(self, |session| {
            applied_ids
                .iter()
                .filter_map(|&root_id| {
                    session
                        .forum_topic(data_peer, root_id)
                        .map(|t| forum_topic_from_data(session, peer_id, t, now))
                })
                .collect()
        });
        Ok(topics)
    }

    /// Queries forum topics with an explicit search query / pagination offsets via `messages.getForumTopics`.
    pub fn search_forum_topics(
        &self,
        peer_id: PeerId,
        query: Option<&str>,
        offset_date: i32,
        offset_id: i32,
        offset_topic: i32,
        limit: i32,
    ) -> Result<Vec<ForumTopic>, String> {
        let q = query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let cache_full = q.is_none() && offset_date == 0 && offset_id == 0 && offset_topic == 0;
        self.fetch_forum_topics_inner(
            peer_id,
            q,
            offset_date,
            offset_id,
            offset_topic,
            limit.clamp(1, SECTION_LIST_LIMIT),
            cache_full,
        )
    }

    /// Invalidates cached forum topics for `peer_id` so the next call re-fetches from Telegram.
    pub fn reload_forum_topics(&self, peer_id: PeerId) {
        let state = sections_state_for(self);
        if let Ok(mut g) = state.lock() {
            g.forum_topics_loaded.remove(&peer_id);
        }
        write_session(self, |session| {
            session.ensure_forum(to_data_peer(peer_id)).begin_reload();
        });
    }

    /// Shows the topics of a group again after something about them changed here.
    pub(crate) fn topics_changed(&self, peer_id: PeerId) {
        if !self.known_topics(peer_id).is_empty() {
            self.sync_forum_topics_cache(peer_id, now_unix_i32());
        }
    }

    /// What the menu of a topic offers (`ForumTopic::canEdit` and its neighbours in
    /// `data/data_forum_topic.cpp`).
    pub(crate) fn topic_menu_live(&self, peer_id: PeerId, topic: MsgId) -> Option<TopicMenu> {
        let limit = self.cache.lock().map_or(0, |c| c.topics_pinned_limit);
        let own_only = self.has_own_messages_only(peer_id, topic);
        let now = now_unix_i32();
        read_session(self, |session| {
            let data_peer = to_data_peer(peer_id);
            let data = session.forum_topic(data_peer, to_data_msg(topic))?;
            let peer = session.peer(data_peer)?;
            let manages = peer.can_manage_topics();
            let is_bot = matches!(peer, tg_data::Peer::User(_));
            let can_edit = data.my || manages;
            let is_general = topic == FORUM_GENERAL_TOPIC_ID;
            let deletes = is_bot
                || matches!(peer, tg_data::Peer::Channel(c) if c.can_delete_messages())
                || (data.my && own_only);
            let username = crate::convert::peer_primary_username(peer);
            let own = data.notify.mute_until;
            let group = || {
                let until = peer.common().notify.mute_until.filter(|&until| until > now);
                let muted = session.history(data_peer).is_some_and(|h| h.muted);
                until.or(muted.then_some(i32::MAX))
            };
            Some(TopicMenu {
                can_edit,
                can_close: can_edit && !is_bot,
                can_pin: manages,
                can_delete: !is_general && deletes,
                pinned_limit: if limit == 0 {
                    crate::app_config::TOPICS_PINNED_LIMIT
                } else {
                    limit
                },
                link: (!is_bot).then(|| match &username {
                    Some(name) => format!("https://t.me/{name}/{}", topic.0),
                    None => format!("https://t.me/c/{}/{}", peer_id.bare(), topic.0),
                }),
                is_public: username.is_some(),
                mute_until: own.map_or_else(group, |until| (until > now).then_some(until)),
                silent: {
                    let own = data.notify.sound.as_deref();
                    let sound = own.or(peer.common().notify.sound.as_deref());
                    crate::dialogs_actions::data_sound_to_ui(sound).none
                },
                last_message: from_data_msg(data.last_known_server_msg_id),
            })
        })
    }

    #[cfg(test)]
    pub(crate) fn topics_from_session(&self, peer_id: PeerId) -> Vec<ForumTopic> {
        self.note_page(ServerList::Topics(peer_id), None);
        self.sync_forum_topics_cache(peer_id, now_unix_i32())
    }

    fn sync_forum_topics_cache(&self, peer_id: PeerId, now: i32) -> Vec<ForumTopic> {
        let (mut topics, hidden_ids, pinned_ids) = read_session(self, |session| {
            rebuild_forum_topics_from_session(session, peer_id, now)
        });
        let state = sections_state_for(self);
        if let Ok(mut guard) = state.lock() {
            guard.forum_hidden_topics.retain(|&(p, _)| p != peer_id);
            for hid in hidden_ids {
                guard.forum_hidden_topics.insert((peer_id, hid));
            }
            if !pinned_ids.is_empty() {
                guard.forum_pinned_order.insert(peer_id, pinned_ids);
            } else {
                guard.forum_pinned_order.remove(&peer_id);
            }
            let order = guard.forum_pinned_order.get(&peer_id).cloned();
            sort_forum_topics(&mut topics, order.as_deref());
            guard.forum_topics.insert(peer_id, topics.clone());
        }
        topics
    }

    /// Returns `true` if `topic_root_id` (e.g. the General topic) is currently marked hidden.
    #[must_use]
    pub fn is_forum_topic_hidden(&self, peer_id: PeerId, topic_root_id: MsgId) -> bool {
        let state = sections_state_for(self);
        state
            .lock()
            .map(|g| g.forum_hidden_topics.contains(&(peer_id, topic_root_id)))
            .unwrap_or(false)
    }

    /// Loads default forum topic custom emoji icons (`Data::ForumIcons` in `data/data_forum_icons.cpp`)
    /// via `messages.getStickerSet(inputStickerSetEmojiDefaultTopicIcons, hash: 0)`.
    pub fn get_forum_topic_icons(&self) -> Result<Vec<ForumTopicIconEntry>, String> {
        let state = sections_state_for(self);
        if let Ok(guard) = state.lock()
            && guard.forum_topic_icons_loaded
            && !guard.forum_topic_icons.is_empty()
        {
            return Ok(guard.forum_topic_icons.clone());
        }
        self.refresh_forum_topic_icons()
    }

    /// Forces a fresh `messages.getStickerSet(inputStickerSetEmojiDefaultTopicIcons)` fetch
    /// and updates the per-session forum topic icon cache.
    pub fn refresh_forum_topic_icons(&self) -> Result<Vec<ForumTopicIconEntry>, String> {
        let resp = invoke_rpc(
            self,
            tl_fns::messages::GetStickerSet {
                stickerset: tl_enums::InputStickerSet::EmojiDefaultTopicIcons,
                hash: 0,
            },
        )?;
        let icons = match resp {
            tl_enums::messages::StickerSet::StickerSet(set) => {
                let tl_enums::StickerSet::StickerSet(meta) = &set.set;
                let set_title = meta.title.clone();
                set.documents
                    .into_iter()
                    .filter_map(|doc_enum| match doc_enum {
                        tl_enums::Document::Document(doc) => {
                            let alt = doc
                                .attributes
                                .iter()
                                .find_map(|attr| match attr {
                                    tl_enums::DocumentAttribute::CustomEmoji(c)
                                        if !c.alt.is_empty() =>
                                    {
                                        Some(c.alt.clone())
                                    }
                                    tl_enums::DocumentAttribute::Sticker(s)
                                        if !s.alt.is_empty() =>
                                    {
                                        Some(s.alt.clone())
                                    }
                                    _ => None,
                                })
                                .unwrap_or_else(|| "💬".to_owned());
                            let is_animated = doc.mime_type == "application/x-tgsticker"
                                || doc.mime_type == "video/webm";
                            Some(ForumTopicIconEntry {
                                document_id: doc.id,
                                alt_emoji: alt,
                                is_animated,
                                title: set_title.clone(),
                            })
                        }
                        tl_enums::Document::Empty(_) => None,
                    })
                    .collect()
            }
            tl_enums::messages::StickerSet::NotModified => {
                let state = sections_state_for(self);
                state
                    .lock()
                    .map(|g| g.forum_topic_icons.clone())
                    .unwrap_or_default()
            }
        };
        let state = sections_state_for(self);
        if let Ok(mut guard) = state.lock() {
            guard.forum_topic_icons_loaded = true;
            guard.forum_topic_icons = icons.clone();
        }
        self.bridge_state().notify_ui();
        Ok(icons)
    }

    /// Returns cached forum topic icons, fetching lazily once if not loaded yet (falling back
    /// to [`default_forum_topic_icons`] on RPC failure so the picker always remains usable).
    #[must_use]
    pub fn forum_topic_icons_live(&self) -> Vec<ForumTopicIconEntry> {
        let state = sections_state_for(self);
        let already_loaded = state
            .lock()
            .map(|g| g.forum_topic_icons_loaded)
            .unwrap_or(true);
        if !already_loaded {
            self.load_named("icons of topics", |live| {
                live.refresh_forum_topic_icons().map(drop)
            });
        }
        let cached = state
            .lock()
            .map(|g| g.forum_topic_icons.clone())
            .unwrap_or_default();
        if cached.is_empty() {
            default_forum_topic_icons()
        } else {
            cached
        }
    }

    /// Updates or clears the custom label of a Saved Messages reaction tag
    /// (`messages.updateSavedReactionTag`).
    pub fn update_saved_reaction_tag(
        &self,
        emoji: &str,
        title: Option<&str>,
    ) -> Result<bool, String> {
        let reaction = if let Some(custom_id) = emoji.trim().strip_prefix("custom:") {
            let doc_id = custom_id
                .parse::<i64>()
                .map_err(|_| "Invalid custom emoji reaction ID.".to_owned())?;
            tl_enums::Reaction::CustomEmoji(tl_types::ReactionCustomEmoji {
                document_id: doc_id,
            })
        } else {
            let trimmed = emoji.trim();
            if trimmed.is_empty() {
                return Err("Reaction emoji cannot be empty.".to_owned());
            }
            tl_enums::Reaction::Emoji(tl_types::ReactionEmoji {
                emoticon: trimmed.to_owned(),
            })
        };
        let clean_title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(12).collect::<String>());
        let ok = invoke_rpc(
            self,
            tl_fns::messages::UpdateSavedReactionTag {
                reaction,
                title: clean_title,
            },
        )?;
        self.bridge_state().notify_ui();
        Ok(ok)
    }

    /// Tags one or more messages forwarded to Saved Messages (`history_view_self_forwards_tagger.cpp`)
    /// by invoking `messages.sendReaction` on each saved message ID.
    pub fn tag_self_forwarded_messages(
        &self,
        saved_peer_id: PeerId,
        msg_ids: &[MsgId],
        emoji: &str,
    ) -> Result<usize, String> {
        if msg_ids.is_empty() {
            return Ok(0);
        }
        let Some(peer) = input_peer(self, saved_peer_id) else {
            return Err("Saved Messages peer not found in session.".to_owned());
        };
        let reaction = if let Some(custom_id) = emoji.trim().strip_prefix("custom:") {
            let doc_id = custom_id
                .parse::<i64>()
                .map_err(|_| "Invalid custom emoji reaction ID.".to_owned())?;
            tl_enums::Reaction::CustomEmoji(tl_types::ReactionCustomEmoji {
                document_id: doc_id,
            })
        } else {
            let trimmed = emoji.trim();
            if trimmed.is_empty() {
                return Err("Reaction emoji cannot be empty.".to_owned());
            }
            tl_enums::Reaction::Emoji(tl_types::ReactionEmoji {
                emoticon: trimmed.to_owned(),
            })
        };

        let mut tagged = 0usize;
        for &msg_id in msg_ids {
            let updates = invoke_rpc(
                self,
                tl_fns::messages::SendReaction {
                    big: false,
                    add_to_recent: true,
                    peer: peer.clone(),
                    msg_id: msg_id.0,
                    reaction: Some(vec![reaction.clone()]),
                },
            )?;
            let _ = self.apply_updates_to_session(&updates);
            tagged += 1;
        }
        self.bridge_state().notify_ui();
        Ok(tagged)
    }

    /// Edits a group or supergroup participant's custom rank/tag
    /// (`messages.editChatParticipantRank` / `SaveMemberRank` in `edit_participants_box.cpp`).
    pub fn edit_chat_participant_rank(
        &self,
        peer_id: PeerId,
        user_id: PeerId,
        rank: &str,
    ) -> Result<String, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Chat peer not found in session.".to_owned());
        };
        let Some(participant) = input_peer(self, user_id) else {
            return Err("Participant peer not found in session.".to_owned());
        };
        let clean_rank = tg_app_core::info::backend::sanitize_peer_tag_rank(rank);
        let updates = invoke_rpc(
            self,
            tl_fns::messages::EditChatParticipantRank {
                peer,
                participant,
                rank: clean_rank.clone(),
            },
        )?;
        let _ = self.apply_updates_to_session(&updates);
        self.cache_member_rank(
            peer_id,
            user_id,
            (!clean_rank.is_empty()).then(|| clean_rank.clone()),
        );
        self.bridge_state().notify_ui();
        Ok(clean_rank)
    }

    /// Updates the cached custom member rank/tag for `(peer_id, user_id)` in both the local
    /// sections cache and `tg_data::Channel::mg_info.member_ranks`.
    pub(crate) fn cache_member_rank(&self, peer_id: PeerId, user_id: PeerId, rank: Option<String>) {
        let clean = rank
            .map(|r| tg_app_core::info::backend::sanitize_peer_tag_rank(&r))
            .filter(|r| !r.is_empty());
        let state = sections_state_for(self);
        if let Ok(mut guard) = state.lock() {
            match &clean {
                Some(r) => {
                    guard.member_ranks.insert((peer_id, user_id), r.clone());
                }
                None => {
                    guard.member_ranks.remove(&(peer_id, user_id));
                }
            }
        }
        let data_peer = to_data_peer(peer_id);
        let data_user = to_data_peer(user_id);
        if let (Some(cid), Some(uid)) = (data_peer.to_channel(), data_user.to_user()) {
            write_session(self, |session| {
                if let Some(ch) = session.channel_mut(cid)
                    && let Some(mg) = ch.mg_info.as_mut()
                {
                    match &clean {
                        Some(r) => {
                            mg.member_ranks.insert(uid, r.clone());
                        }
                        None => {
                            mg.member_ranks.remove(&uid);
                        }
                    }
                }
            });
        }
    }

    /// Returns the cached custom member rank/tag for `(peer_id, user_id)`, if any.
    #[must_use]
    pub fn cached_member_rank(&self, peer_id: PeerId, user_id: PeerId) -> Option<String> {
        let state = sections_state_for(self);
        if let Some(rank) = state
            .lock()
            .ok()
            .and_then(|g| g.member_ranks.get(&(peer_id, user_id)).cloned())
        {
            return Some(rank);
        }
        let data_peer = to_data_peer(peer_id);
        let data_user = to_data_peer(user_id);
        let (Some(cid), Some(uid)) = (data_peer.to_channel(), data_user.to_user()) else {
            return None;
        };
        read_session(self, |session| {
            session
                .channel(cid)
                .and_then(|ch| ch.mg_info.as_ref())
                .and_then(|mg| mg.member_ranks.get(&uid).cloned())
                .filter(|r| !r.is_empty())
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_forum_topics_inner(
        &self,
        peer_id: PeerId,
        q: Option<String>,
        offset_date: i32,
        offset_id: i32,
        offset_topic: i32,
        limit: i32,
        store_in_cache: bool,
    ) -> Result<Vec<ForumTopic>, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Forum peer not found in session.".to_owned());
        };
        let data_peer = to_data_peer(peer_id);
        let req = tl_fns::messages::GetForumTopics {
            icon_emoji_id: None,
            closed: None,
            peer,
            q,
            offset_date,
            offset_id,
            offset_topic,
            limit,
        };
        let rpc = self.runtime().rpc().clone();
        let resp_res = block_on_runtime(self.runtime().tokio_handle(), async move {
            match tokio::time::timeout(SECTIONS_RPC_TIMEOUT, rpc.invoke(&req)).await {
                Ok(r) => r,
                Err(_) => Err(tg_api::InvocationError::Dropped),
            }
        });
        let tl_enums::messages::ForumTopics::ForumTopics(resp) = match resp_res {
            Ok(r) => r,
            Err(err) => {
                // Match `Forum::requestTopics` (`data/data_forum.cpp:210-212`):
                // clear `ChannelFlags::FORUM` on `CHANNEL_FORUM_MISSING`.
                if let tg_api::InvocationError::Rpc(ref rpc_err) = err
                    && rpc_err.name == "CHANNEL_FORUM_MISSING"
                {
                    write_session(self, |session| {
                        if let Some(ch_id) = data_peer.to_channel()
                            && let Some(ch) = session.channel_mut(ch_id)
                        {
                            ch.flags.remove(ChannelFlags::FORUM);
                            session
                                .changes()
                                .peer_updated(data_peer, PeerUpdateFlags::FULL_INFO);
                        }
                        session.ensure_forum(data_peer).all_loaded = true;
                    });
                    let state = sections_state_for(self);
                    if let Ok(mut g) = state.lock() {
                        g.forum_topics.remove(&peer_id);
                        g.forum_pinned_order.remove(&peer_id);
                        g.forum_topics_loaded.insert(peer_id);
                    }
                    self.bridge_state().notify_ui();
                }
                return Err(err.to_string());
            }
        };

        let now = now_unix_i32();
        let runtime = Arc::clone(self.runtime());
        let session_arc = Arc::clone(self.runtime().session());
        let (applied_ids, _deleted_ids, rest) =
            block_on_runtime(self.runtime().tokio_handle(), async move {
                let mut rest = None;
                let (applied, deleted) = {
                    let mut session = session_arc.write().await;
                    let (applied, deleted, next_offset) =
                        tg_api::forum::apply_tl_forum_topics_response(
                            &mut session,
                            None,
                            data_peer,
                            &resp,
                            now,
                        );
                    if store_in_cache {
                        let list_len = resp.topics.len() as i32;
                        let forum = session.ensure_forum(data_peer);
                        let prev_offset = forum.offset;
                        forum.offset = next_offset;
                        if resp.topics.is_empty()
                            || list_len == resp.count
                            || next_offset == prev_offset
                        {
                            forum.all_loaded = true;
                        }
                        let total = usize::try_from(resp.count).unwrap_or(0);
                        rest = (!forum.all_loaded).then_some(total);
                    }
                    (applied, deleted)
                };
                // Ported from `Forum::applyReceivedTopics` (`data/data_forum.cpp:390-392`):
                // feed `resp.pts` (`channel->ptsReceived(pts)`) into `SessionActor`'s single
                // `UpdatesHandler`.
                if let Some(ch_id) = data_peer.to_channel()
                    && resp.pts > 0
                {
                    let _ = runtime.apply_channel_pts(ch_id, resp.pts, 0).await;
                }
                (applied, deleted, rest)
            });

        if store_in_cache {
            self.note_page(ServerList::Topics(peer_id), rest);
            Ok(self.sync_forum_topics_cache(peer_id, now))
        } else {
            let topics = read_session(self, |session| {
                applied_ids
                    .iter()
                    .filter_map(|&root_id| {
                        session
                            .forum_topic(data_peer, root_id)
                            .map(|t| forum_topic_from_data(session, peer_id, t, now))
                    })
                    .collect()
            });
            Ok(topics)
        }
    }

    /// Creates a new forum topic via `messages.createForumTopic`.
    pub fn create_forum_topic_live(
        &mut self,
        peer_id: PeerId,
        title: String,
        icon_color: u32,
        custom_emoji: Option<String>,
    ) -> Result<ForumTopic, String> {
        let trimmed = title.trim().to_owned();
        if trimmed.is_empty() {
            return Err("Topic title cannot be empty.".to_owned());
        }
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Forum peer not found in session.".to_owned());
        };
        let state = sections_state_for(self);
        let random_id = state
            .lock()
            .map_err(|_| "history sections state lock poisoned".to_owned())?
            .next_random_id();
        let icon_emoji_id = parse_icon_emoji_id(custom_emoji.as_deref());
        let color = if icon_color == 0 {
            FORUM_TOPIC_ICON_COLORS[0].0
        } else {
            icon_color
        };

        let req = tl_fns::messages::CreateForumTopic {
            title_missing: false,
            peer,
            title: trimmed.clone(),
            icon_color: Some(color as i32),
            icon_emoji_id,
            random_id,
            send_as: None,
        };
        // A second try after no answer would make a second topic: this one waits longer.
        let rpc = self.runtime().rpc().clone();
        let updates = block_on_runtime(self.runtime().tokio_handle(), async move {
            with_rpc_timeout(CREATE_RPC_TIMEOUT, async move { rpc.invoke(&req).await }).await
        })?;
        let created_id = extract_created_topic_id(&updates).unwrap_or(MsgId(0));

        write_session(self, |session| {
            if let Ok(mut guard) = state.lock() {
                apply_tl_updates_container(session, &mut guard, &updates);
            }
        });

        let created = tg_lang::tr::lng_action_topic_created(&trimmed);
        let mut topic = ForumTopic {
            root_id: created_id,
            peer_id,
            title: trimmed,
            icon_color: color,
            custom_emoji: icon_emoji_id.map(|id| id.to_string()).or(custom_emoji),
            is_general: created_id == FORUM_GENERAL_TOPIC_ID,
            is_pinned: false,
            is_closed: false,
            muted: false,
            unread_count: 0,
            unread_mentions: 0,
            last_sender: String::new(),
            last_preview: created,
            last_date_unix: now_unix_i32(),
            draft_preview: None,
        };

        if let Ok(mut guard) = state.lock() {
            let order = guard.forum_pinned_order.get(&peer_id).cloned();
            let list = guard.forum_topics.entry(peer_id).or_default();
            if let Some(existing) = list.iter().find(|t| t.root_id == created_id).cloned() {
                topic = existing;
            } else {
                list.push(topic.clone());
                sort_forum_topics(list, order.as_deref());
            }
        }
        self.bridge_state().notify_ui();
        Ok(topic)
    }

    /// Edits a forum topic's title, custom emoji icon, closed state, or hidden state via
    /// `messages.editForumTopic` (`boxes/peers/edit_forum_topic_box.cpp:561-587`,
    /// `data/data_forum_topic.cpp:475-491`).
    ///
    /// Omits `icon_emoji_id` when editing the General topic (`id == 1`) and treats
    /// `TOPIC_NOT_MODIFIED` as a benign no-op.
    pub fn edit_forum_topic(
        &mut self,
        peer_id: PeerId,
        topic_root_id: MsgId,
        edit: ForumTopicEdit,
    ) -> Result<ForumTopic, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Forum peer not found in session.".to_owned());
        };
        let is_general = topic_root_id == FORUM_GENERAL_TOPIC_ID;
        let effective_icon_emoji_id = if is_general { None } else { edit.icon_emoji_id };
        let data_peer = to_data_peer(peer_id);
        let data_topic_id = to_data_msg(topic_root_id);
        let request = tl_fns::messages::EditForumTopic {
            peer,
            topic_id: topic_root_id.0,
            title: edit.title.clone(),
            icon_emoji_id: effective_icon_emoji_id,
            closed: edit.closed,
            hidden: edit.hidden,
        };
        let updates_opt = match invoke_rpc(self, request) {
            Ok(updates) => Some(updates),
            Err(error) if error.contains("TOPIC_NOT_MODIFIED") => None,
            Err(error) => return Err(error),
        };

        let state = sections_state_for(self);
        write_session(self, |session| {
            if let Some(ref updates) = updates_opt
                && let Ok(mut guard) = state.lock()
            {
                apply_tl_updates_container(session, &mut guard, updates);
            }
            if let Some(topic) = session
                .ensure_forum(data_peer)
                .topics
                .get_mut(&data_topic_id)
            {
                if let Some(ref title) = edit.title {
                    topic.title = title.clone();
                }
                if let Some(icon_id) = effective_icon_emoji_id {
                    topic.icon_emoji_id =
                        (icon_id != 0).then_some(tg_data::DocumentId(icon_id as u64));
                }
                if let Some(closed) = edit.closed {
                    topic.closed = closed;
                }
                if let Some(hidden) = edit.hidden {
                    topic.hidden = hidden;
                }
            }
        });

        let updated = if let Ok(mut guard) = state.lock() {
            if let Some(hidden) = edit.hidden {
                if hidden {
                    guard.forum_hidden_topics.insert((peer_id, topic_root_id));
                } else {
                    guard.forum_hidden_topics.remove(&(peer_id, topic_root_id));
                }
            }
            let list = guard.forum_topics.entry(peer_id).or_default();
            if let Some(topic) = list.iter_mut().find(|t| t.root_id == topic_root_id) {
                if let Some(ref title) = edit.title {
                    topic.title = title.clone();
                }
                if let Some(icon_id) = effective_icon_emoji_id {
                    topic.custom_emoji = (icon_id != 0).then(|| icon_id.to_string());
                }
                if let Some(closed) = edit.closed {
                    topic.is_closed = closed;
                }
                topic.clone()
            } else {
                let topic = ForumTopic {
                    root_id: topic_root_id,
                    peer_id,
                    title: edit
                        .title
                        .unwrap_or_else(|| format!("Topic #{}", topic_root_id.0)),
                    icon_color: FORUM_TOPIC_ICON_COLORS[0].0,
                    custom_emoji: effective_icon_emoji_id
                        .filter(|&id| id != 0)
                        .map(|id| id.to_string()),
                    is_general,
                    is_pinned: false,
                    is_closed: edit.closed.unwrap_or(false),
                    muted: false,
                    unread_count: 0,
                    unread_mentions: 0,
                    last_sender: String::new(),
                    last_preview: String::new(),
                    last_date_unix: now_unix_i32(),
                    draft_preview: None,
                };
                list.push(topic.clone());
                topic
            }
        } else {
            return Err("history sections state lock poisoned".to_owned());
        };

        self.bridge_state().notify_ui();
        Ok(updated)
    }

    /// Toggles closed/locked state of a forum topic via `messages.editForumTopic`.
    pub fn toggle_forum_topic_closed_live(
        &mut self,
        peer_id: PeerId,
        topic_root_id: MsgId,
    ) -> Result<bool, String> {
        let current = topic_is_closed(self, peer_id, topic_root_id).unwrap_or(false);
        let next = !current;
        let Some(input) = input_peer(self, peer_id) else {
            return Err("Forum peer not found in session.".to_owned());
        };
        let peer = to_data_peer(peer_id);
        let _click = self.chat_actions.click();
        let show = move |live: &Self, closed: bool| {
            show_topic_closed(live, peer_id, topic_root_id, closed);
        };
        let request = tl_fns::messages::EditForumTopic {
            peer: input,
            topic_id: topic_root_id.0,
            title: None,
            icon_emoji_id: None,
            closed: Some(next),
            hidden: None,
        };
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::CloseTopic,
            move |live| show(live, next),
            move |live| {
                if topic_is_closed(live, peer_id, topic_root_id) == Some(next) {
                    show(live, current);
                }
            },
            move |live| async move {
                match ask_updates(live, request).await {
                    // It is so already.
                    Err(error) if error.contains("TOPIC_NOT_MODIFIED") => Ok(Answer::Done),
                    answer => answer,
                }
            },
        );
        self.act(change.of(Thing::TopicClosed(peer, topic_root_id)));
        Ok(next)
    }

    /// Explicitly pins or unpins a forum topic via `messages.updatePinnedForumTopic`.
    pub fn set_forum_topic_pinned(
        &mut self,
        peer_id: PeerId,
        topic_root_id: MsgId,
        pinned: bool,
    ) -> Result<bool, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Forum peer not found in session.".to_owned());
        };
        let req = tl_fns::messages::UpdatePinnedForumTopic {
            peer,
            topic_id: topic_root_id.0,
            pinned,
        };
        let peer = to_data_peer(peer_id);
        let _click = self.chat_actions.click();
        let place = topic_pins(self, peer_id)
            .iter()
            .position(|&id| id == topic_root_id);
        let show = move |live: &Self, place: Option<usize>| {
            let mut order = topic_pins(live, peer_id);
            order.retain(|&id| id != topic_root_id);
            if let Some(place) = place {
                order.insert(place.min(order.len()), topic_root_id);
            }
            show_topic_pins(live, peer_id, order);
        };
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::PinTopic,
            move |live| show(live, pinned.then_some(0)),
            move |live| {
                if topic_pins(live, peer_id).contains(&topic_root_id) == pinned {
                    show(live, place);
                }
            },
            move |live| ask_updates(live, req),
        );
        self.act(change.of(Thing::TopicPinned(peer, topic_root_id)));
        Ok(pinned)
    }

    /// Toggles pin state of a forum topic via `messages.updatePinnedForumTopic`.
    pub fn toggle_forum_topic_pin_live(
        &mut self,
        peer_id: PeerId,
        topic_root_id: MsgId,
    ) -> Result<bool, String> {
        let state = sections_state_for(self);
        let current = state
            .lock()
            .ok()
            .and_then(|g| {
                g.forum_topics
                    .get(&peer_id)?
                    .iter()
                    .find(|t| t.root_id == topic_root_id)
                    .map(|t| t.is_pinned)
            })
            .unwrap_or(false);
        self.set_forum_topic_pinned(peer_id, topic_root_id, !current)
    }

    /// Reorders pinned forum topics via `messages.reorderPinnedForumTopics`.
    pub fn reorder_pinned_forum_topics(
        &mut self,
        peer_id: PeerId,
        order: &[MsgId],
        force: bool,
    ) -> Result<(), String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Forum peer not found in session.".to_owned());
        };
        let input_peer = peer;
        let peer = to_data_peer(peer_id);
        let _click = self.chat_actions.click();
        let before = topic_pins(self, peer_id);
        let after = order.to_vec();
        let back = (after.clone(), before.clone());
        let show = move |live: &Self, from: &[MsgId], to: &[MsgId]| {
            // Topics that were pinned or unpinned meanwhile stay so.
            let order = changed(from, to, &topic_pins(live, peer_id));
            show_topic_pins(live, peer_id, order);
        };
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::OrderPins,
            move |live| show(live, &before, &after),
            move |live| show(live, &back.0, &back.1),
            move |live| {
                let order = topic_pins(&live, peer_id);
                let request = tl_fns::messages::ReorderPinnedForumTopics {
                    force,
                    peer: input_peer,
                    order: order.iter().map(|id| id.0).collect(),
                };
                ask_updates(live, request)
            },
        );
        let change = change.of(Thing::TopicOrder(peer));
        self.act(change.sends_the_screen());
        Ok(())
    }

    /// Deletes a forum topic and all messages in it via `messages.deleteTopicHistory`
    /// (`PeerMenuDeleteTopic` in `window/window_peer_menu.cpp:2325-2341`), feeding each
    /// `messages.affectedHistory` `(pts, pts_count)` page into the updates handler
    /// (`applyAffectedHistory`).
    pub fn delete_topic_history(
        &mut self,
        peer_id: PeerId,
        topic_root_id: MsgId,
    ) -> Result<i32, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Forum peer not found in session.".to_owned());
        };
        let data_peer = to_data_peer(peer_id);
        let data_topic_id = to_data_msg(topic_root_id);
        let rpc = self.runtime().rpc().clone();
        let session_arc = Arc::clone(self.runtime().session());
        let runtime = Arc::clone(self.runtime());

        let pages = block_on_runtime(self.runtime().tokio_handle(), async move {
            let fut = async move {
                let mut pages = Vec::new();
                for _ in 0..tg_api::forum::MAX_DELETE_TOPIC_HISTORY_LOOPS {
                    // The server deletes a part each time: a long topic takes as long as it takes.
                    let request = tl_fns::messages::DeleteTopicHistory {
                        peer: peer.clone(),
                        top_msg_id: data_topic_id.as_i32().unwrap_or(0),
                    };
                    let part = with_rpc_timeout(SECTIONS_RPC_TIMEOUT, rpc.invoke(&request));
                    let tl_enums::messages::AffectedHistory::AffectedHistory(aff) = part.await?;
                    // Ported from `PeerMenuDeleteTopic` (`window/window_peer_menu.cpp:2325-2341`)
                    // and `ApiWrap::applyAffectedHistory` (`apiwrap.cpp:2338-2348`): feed each
                    // page's `(pts, pts_count)` into `SessionActor`'s single `UpdatesHandler`.
                    let _ = runtime
                        .apply_affected_history(Some(data_peer), aff.pts, aff.pts_count)
                        .await;
                    let next_offset = aff.offset;
                    pages.push(aff);
                    if next_offset <= 0 {
                        break;
                    }
                }
                {
                    let mut session = session_arc.write().await;
                    session.delete_forum_topic(data_peer, data_topic_id, false);
                }
                Ok::<_, String>(pages)
            };
            fut.await
        })?;
        let last_pts = pages.last().map_or(0, |a| a.pts);

        let state = sections_state_for(self);
        if let Ok(mut guard) = state.lock() {
            if let Some(list) = guard.forum_topics.get_mut(&peer_id) {
                list.retain(|t| t.root_id != topic_root_id);
            }
            if let Some(order) = guard.forum_pinned_order.get_mut(&peer_id) {
                order.retain(|&id| id != topic_root_id);
            }
            guard.forum_hidden_topics.remove(&(peer_id, topic_root_id));
            guard.topic_messages.remove(&(peer_id, topic_root_id));
            guard
                .topic_messages_loaded
                .remove(&(peer_id, topic_root_id));
        }
        self.bridge_state().notify_ui();
        Ok(last_pts)
    }

    /// Loads messages belonging to a forum topic via `messages.getReplies`.
    #[must_use]
    pub fn load_topic_messages_live(
        &self,
        peer_id: PeerId,
        topic_root_id: MsgId,
    ) -> Vec<HistoryMessage> {
        self.settle_section_sends();
        let state = sections_state_for(self);
        let key = (peer_id, topic_root_id);
        let first_request = state
            .lock()
            .is_ok_and(|mut g| g.topic_messages_loaded.insert(key));
        if first_request {
            let thread = ThreadKey::Topic {
                peer_id,
                topic_root_id,
            };
            if let Err(err) = self.fetch_place_page(thread, PageAt::Around(MsgId::SHOW_AT_END)) {
                debug!(
                    peer = peer_id.0,
                    topic = topic_root_id.0,
                    error = %err,
                    "messages.getReplies for forum topic failed"
                );
            }
        }
        let mut messages = state
            .lock()
            .ok()
            .and_then(|g| g.topic_messages.get(&key).cloned())
            .unwrap_or_default();
        self.append_pending_of_thread(
            ThreadKey::Topic {
                peer_id,
                topic_root_id,
            },
            &mut messages,
        );
        messages
    }

    // -------------------------------------------------------------------------
    // 2. Scheduled Messages
    // -------------------------------------------------------------------------

    /// Refreshes scheduled messages for `peer_id` via `messages.getScheduledHistory`
    /// (`ScheduledMessages::request` / `parse` in `data/components/scheduled_messages.cpp:489-547`),
    /// sending `ScheduledMessagesStore::count_list_hash(peer_id)` and honoring the 60-second
    /// `SCHEDULED_REQUEST_TIME_LIMIT_MS` cooldown unless `force == true`.
    pub fn refresh_scheduled_messages(
        &self,
        peer_id: PeerId,
        now_ms: u64,
        force: bool,
    ) -> Result<tg_api::scheduled::ScheduledHistoryOutcome, String> {
        if input_peer(self, peer_id).is_none() {
            return Err("Peer not found in session.".to_owned());
        }
        let data_peer = to_data_peer(peer_id);
        let rpc = self.runtime().rpc().clone();
        let session_arc = Arc::clone(self.runtime().session());
        let outcome = block_on_runtime(self.runtime().tokio_handle(), async move {
            use tg_api::scheduled::{ScheduledHistoryOutcome, apply_scheduled_history};
            // The session is free while the server thinks: the window reads it in every frame.
            let request = tg_api::scheduled::scheduled_history_request(
                &*session_arc.read().await,
                data_peer,
                now_ms,
                force,
            );
            let Some(request) = request else {
                return Ok(ScheduledHistoryOutcome::Skipped);
            };
            let answer =
                with_rpc_timeout(SECTIONS_RPC_TIMEOUT, async { rpc.invoke(&request).await }).await;
            let mut session = session_arc.write().await;
            match answer {
                Ok(answer) => apply_scheduled_history(&mut session, data_peer, &answer, now_ms)
                    .map_err(|err| err.to_string()),
                Err(err) => {
                    session
                        .scheduled_messages_mut()
                        .clear_request_state(data_peer);
                    Err(err)
                }
            }
        })?;
        self.sync_scheduled_messages_cache(peer_id);
        Ok(outcome)
    }

    fn sync_scheduled_messages_cache(&self, peer_id: PeerId) -> Vec<HistoryMessage> {
        let data_peer = to_data_peer(peer_id);
        let mut converted = read_session(self, |session| {
            session
                .scheduled_messages()
                .list(data_peer)
                .iter()
                .map(|dm| scheduled_history_message_from_data(session, dm))
                .collect::<Vec<_>>()
        });
        sort_scheduled_messages(&mut converted);
        let state = sections_state_for(self);
        if let Ok(mut g) = state.lock() {
            g.scheduled_loaded.insert(peer_id);
            g.scheduled_messages.insert(peer_id, converted.clone());
        }
        converted
    }

    /// Loads scheduled messages for `peer_id` (optionally filtered to `topic_root_id`) via
    /// `messages.getScheduledHistory` (`ScheduledMessages::request`,
    /// `data/components/scheduled_messages.cpp:489-547`).
    #[must_use]
    pub fn scheduled_messages_live(
        &self,
        peer_id: PeerId,
        topic_root_id: Option<MsgId>,
    ) -> Vec<HistoryMessage> {
        let state = sections_state_for(self);
        let first_request = state
            .lock()
            .is_ok_and(|g| !g.scheduled_loaded.contains(&peer_id));
        if first_request
            && let Err(err) = self.refresh_scheduled_messages(peer_id, now_unix_ms(), false)
        {
            debug!(peer = peer_id.0, error = %err, "messages.getScheduledHistory failed");
        }
        self.scheduled_messages_now(peer_id, topic_root_id)
    }

    /// Asks for the scheduled messages of `peer_id` in the background when they are not here.
    pub(crate) fn ask_for_scheduled(&self, peer_id: PeerId) {
        let loaded = sections_state_for(self)
            .lock()
            .is_ok_and(|g| g.scheduled_loaded.contains(&peer_id));
        if !loaded {
            self.load_list(ServerList::Scheduled(peer_id), move |live| {
                live.refresh_scheduled_messages(peer_id, now_unix_ms(), true)
                    .map(drop)
            });
        }
    }

    /// The scheduled messages of `peer_id` that are known now.
    pub(crate) fn scheduled_messages_now(
        &self,
        peer_id: PeerId,
        topic_root_id: Option<MsgId>,
    ) -> Vec<HistoryMessage> {
        self.settle_section_sends();
        self.settle_edits();
        let state = sections_state_for(self);
        let mut all = state
            .lock()
            .ok()
            .and_then(|g| g.scheduled_messages.get(&peer_id).cloned())
            .unwrap_or_default();
        all.retain(|m| !self.submits.is_scheduled_deleted(peer_id, m.id));
        for message in &mut all {
            message.is_sending |= self.submits.is_scheduled_in_work(peer_id, message.id);
        }
        crate::reply_targets::attach_scheduled_reply_targets(self, &mut all);
        let pending = self.pending_scheduled(peer_id);
        if !pending.is_empty() {
            all.extend(pending);
            sort_scheduled_messages(&mut all);
        }
        match topic_root_id {
            Some(tid) => all
                .into_iter()
                .filter(|m| m.extra.thread_id == Some(tid))
                .collect(),
            None => all,
        }
    }

    /// How many messages are scheduled for `peer_id`, for the button in the chat
    /// (`ScheduledMessages::count`). The first question asks the server in the background.
    pub(crate) fn scheduled_count_live(&self, peer_id: PeerId) -> usize {
        self.ask_for_scheduled(peer_id);
        let known = sections_state_for(self).lock().map_or(0, |g| {
            g.scheduled_messages.get(&peer_id).map_or(0, Vec::len)
        });
        known + self.pending_scheduled(peer_id).len()
    }

    fn cached_scheduled(&self, peer_id: PeerId, msg_id: MsgId) -> Option<HistoryMessage> {
        let state = sections_state_for(self);
        let guard = state.lock().ok()?;
        let list = guard.scheduled_messages.get(&peer_id)?;
        list.iter().find(|m| m.id == msg_id).cloned()
    }

    /// Sends a scheduled message, or all parts of a scheduled album in one request, now via
    /// `messages.sendScheduledMessages`, in the background. Returns the first one as it stays in its list until the server answered. Its place among the messages
    /// of the chat is that of the click.
    pub fn send_scheduled_now_live(
        &self,
        peer_id: PeerId,
        msg_ids: &[MsgId],
    ) -> Result<HistoryMessage, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let Some((msg_id, mut message)) = msg_ids
            .first()
            .and_then(|&id| Some((id, self.cached_scheduled(peer_id, id)?)))
        else {
            return Err("Scheduled message not found.".to_owned());
        };
        self.queue_scheduled_work(
            peer_id,
            msg_id,
            Edit::SendNow(msg_ids.to_vec()),
            |live, edit| {
                let request = tl_fns::messages::SendScheduledMessages {
                    peer,
                    id: msg_ids.iter().map(|id| id.0).collect(),
                };
                let request = LaneRequest::SendScheduled(Box::new(request));
                let turns = &live.submits.turns;
                let (turn, answer) = turns.enter(|| live.runtime().queue_request(request));
                live.note_edit(peer_id, msg_id, edit, async move {
                    (turn, answer.await.map(Some).map_err(|e| e.to_string()))
                });
            },
        );
        message.is_sending = true;
        Ok(message)
    }

    /// The scheduled messages went out or were deleted: takes them out of their list.
    pub(crate) fn forget_scheduled(&self, peer_id: PeerId, msg_ids: &[MsgId]) {
        let state = sections_state_for(self);
        let ids: Vec<_> = msg_ids.iter().map(|id| to_data_msg(*id)).collect();
        write_session(self, |session| {
            session.scheduled_messages_mut().apply_delete_scheduled(
                to_data_peer(peer_id),
                &ids,
                None,
            );
            if let Ok(mut guard) = state.lock()
                && let Some(list) = guard.scheduled_messages.get_mut(&peer_id)
            {
                list.retain(|m| !msg_ids.contains(&m.id));
            }
        });
        self.bridge_state().notify_ui();
    }

    /// Moves a scheduled message to another time via `messages.editMessage` (`schedule_date`), in
    /// the background. Returns it as it stays in its list, with the old time, until the server
    /// answered (`Api::RescheduleMessage`, `api/api_editing.cpp`). The server moves an album as a
    /// whole when one part gets the new time: a request for each part could split it.
    pub fn reschedule_message_live(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        target: ScheduleTarget,
    ) -> Result<HistoryMessage, String> {
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let Some(mut message) = self.cached_scheduled(peer_id, msg_id) else {
            return Err("Scheduled message not found.".to_owned());
        };
        let (entities, invert_media, repeat) = read_session(self, |s| {
            let scheduled = s.scheduled_messages();
            let known = scheduled.lookup_remote(to_data_peer(peer_id), to_data_msg(msg_id));
            (
                ui_text_to_tl_entities(&message.text, s),
                known.is_some_and(|m| m.flags.contains(tg_data::MessageFlags::INVERT_MEDIA)),
                known.and_then(|m| m.schedule_repeat_period),
            )
        });
        let date = target.to_time_id();
        let request = tl_fns::messages::EditMessage {
            no_webpage: false,
            invert_media,
            peer,
            id: msg_id.0,
            message: (!message.text.text.is_empty()).then(|| message.text.text.clone()),
            media: None,
            reply_markup: None,
            entities: (!entities.is_empty()).then_some(entities),
            schedule_date: Some(date),
            schedule_repeat_period: repeat,
            quick_reply_shortcut_id: None,
            rich_message: None,
        };
        let ids = self.scheduled_album(peer_id, &message);
        self.queue_scheduled_work(
            peer_id,
            msg_id,
            Edit::Reschedule(date, ids),
            |live, edit| {
                live.queue_edit(peer_id, msg_id, request, edit);
            },
        );
        message.is_sending = true;
        Ok(message)
    }

    /// All parts of the album `message` is in; only itself when it is in none.
    fn scheduled_album(&self, peer_id: PeerId, message: &HistoryMessage) -> Vec<MsgId> {
        let state = sections_state_for(self);
        let guard = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let list = guard.scheduled_messages.get(&peer_id).into_iter().flatten();
        let of_album = |m: &&HistoryMessage| {
            m.id == message.id
                || (message.extra.grouped_id.is_some()
                    && m.extra.grouped_id == message.extra.grouped_id
                    && !m.id.is_local())
        };
        list.filter(of_album).map(|m| m.id).collect()
    }

    /// The server took the new time of a scheduled message and of the album it is in.
    pub(crate) fn show_rescheduled(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        ids: &[MsgId],
        date: i32,
    ) -> Option<HistoryMessage> {
        let data_peer = to_data_peer(peer_id);
        let state = sections_state_for(self);
        write_session(self, |session| {
            for &id in ids {
                let id = to_data_msg(id);
                let scheduled = session.scheduled_messages();
                if let Some(mut existing) = scheduled.lookup_remote(data_peer, id).cloned() {
                    existing.id = id;
                    existing.date = date;
                    let _ = session
                        .scheduled_messages_mut()
                        .upsert_server_message(data_peer, existing);
                }
            }
            if let Ok(mut guard) = state.lock()
                && let Some(list) = guard.scheduled_messages.get_mut(&peer_id)
            {
                for item in list.iter_mut().filter(|m| ids.contains(&m.id)) {
                    item.date_unix = date;
                    item.extra.scheduled_date = Some(date);
                }
                sort_scheduled_messages(list);
            }
        });
        self.bridge_state().notify_ui();
        self.cached_scheduled(peer_id, msg_id)
    }

    /// Deletes one or more scheduled messages via `messages.deleteScheduledMessages`: they go from
    /// the list at once, and come back when the server refuses.
    pub fn delete_scheduled_messages_live(
        &mut self,
        peer_id: PeerId,
        msg_ids: &[MsgId],
    ) -> Result<(), String> {
        let (unsent, msg_ids): (Vec<MsgId>, Vec<MsgId>) =
            msg_ids.iter().copied().partition(|id| id.is_local());
        if !unsent.is_empty() {
            self.discard_section_send(&unsent);
        }
        if msg_ids.is_empty() {
            return Ok(());
        }
        let Some(peer) = input_peer(self, peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let request =
            LaneRequest::DeleteScheduled(Box::new(tl_fns::messages::DeleteScheduledMessages {
                peer,
                id: msg_ids.iter().map(|m| m.0).collect(),
            }));
        self.queue_scheduled_delete(peer_id, msg_ids, request);
        Ok(())
    }

    // -------------------------------------------------------------------------
    // 3. Channel Comments / Replies Threads
    // -------------------------------------------------------------------------

    /// Loads the root channel post and its discussion comments via `messages.getDiscussionMessage`
    /// followed by `messages.getReplies`.
    #[must_use]
    pub fn replies_root_and_comments_live(
        &self,
        peer_id: PeerId,
        root_msg_id: MsgId,
    ) -> Option<(HistoryMessage, Vec<HistoryMessage>)> {
        self.settle_section_sends();
        let state = sections_state_for(self);
        let key = (peer_id, root_msg_id);
        let already_loaded = state
            .lock()
            .ok()
            .and_then(|g| g.discussion_threads.get(&key).map(|m| m.comments_loaded))
            .unwrap_or(false);

        if !already_loaded {
            self.load_discussion_thread_inner(peer_id, root_msg_id);
        }

        let guard = state.lock().ok()?;
        let meta = guard.discussion_threads.get(&key)?;
        let root = meta.root_post.clone()?;
        let mut comments = meta.comments.clone();
        drop(guard);
        self.append_pending_of_thread(
            ThreadKey::Replies {
                peer_id,
                root_msg_id,
            },
            &mut comments,
        );
        crate::reply_targets::attach_reply_targets(self, &mut comments);
        Some((root, comments))
    }

    /// Returns the cached read-state metadata for a channel comments / discussion thread.
    #[must_use]
    pub fn discussion_read_state(
        &self,
        peer_id: PeerId,
        root_msg_id: MsgId,
    ) -> Option<DiscussionReadState> {
        let state = sections_state_for(self);
        let guard = state.lock().ok()?;
        let meta = guard.discussion_threads.get(&(peer_id, root_msg_id))?;
        Some(DiscussionReadState {
            discussion_peer_id: meta.discussion_peer_id,
            discussion_root_msg_id: meta.discussion_root_msg_id,
            max_id: meta.max_id,
            read_inbox_max_id: meta.read_inbox_max_id,
            read_outbox_max_id: meta.read_outbox_max_id,
            unread_count: meta.unread_count,
        })
    }

    /// Updates local cached discussion thread and forum topic read state after
    /// `messages.readDiscussion` succeeds (`WP-53`).
    pub(crate) fn mark_discussion_thread_read_local(
        &self,
        peer_id: PeerId,
        top_msg_id: MsgId,
        read_max_id: MsgId,
        left: Option<i32>,
    ) {
        let state = sections_state_for(self);
        if let Ok(mut guard) = state.lock() {
            let read: Vec<_> = guard
                .discussion_threads
                .iter()
                .filter(|(key, meta)| {
                    **key == (peer_id, top_msg_id)
                        || (meta.discussion_peer_id, meta.discussion_root_msg_id)
                            == (peer_id, top_msg_id)
                })
                .map(|(key, _)| *key)
                .collect();
            for key in read {
                read_comments_till(&mut guard, key, read_max_id);
            }
            if let Some(topics) = guard.forum_topics.get_mut(&peer_id)
                && let Some(topic) = topics.iter_mut().find(|t| t.root_id == top_msg_id)
                && let Some(left) = left
            {
                topic.unread_count = u32::try_from(left).unwrap_or(0);
            }
        }
    }

    fn load_discussion_thread_inner(&self, peer_id: PeerId, root_msg_id: MsgId) {
        let thread = ThreadKey::Replies {
            peer_id,
            root_msg_id,
        };
        let loaded = self
            .load_discussion_meta(peer_id, root_msg_id)
            .and_then(|()| self.fetch_place_page(thread, PageAt::Around(MsgId::SHOW_AT_END)));
        if let Err(err) = loaded {
            debug!(
                peer = peer_id.0,
                msg = root_msg_id.0,
                error = %err,
                "the comments of a post were not loaded"
            );
        }
        if let Ok(mut guard) = sections_state_for(self).lock()
            && let Some(meta) = guard.discussion_threads.get_mut(&(peer_id, root_msg_id))
        {
            meta.comments_loaded = true;
        }
    }

    /// Where the comments of a post are, and how far they are read
    /// (`messages.getDiscussionMessage`).
    fn load_discussion_meta(&self, peer_id: PeerId, root_msg_id: MsgId) -> Result<(), String> {
        let peer = input_peer(self, peer_id).ok_or_else(|| "Peer not found.".to_owned())?;
        let state = sections_state_for(self);
        let key = (peer_id, root_msg_id);

        let tl_enums::messages::DiscussionMessage::DiscussionMessage(dm_resp) = invoke_rpc(
            self,
            tl_fns::messages::GetDiscussionMessage {
                peer,
                msg_id: root_msg_id.0,
            },
        )?;

        let (discussion_peer_id, discussion_root_msg_id, root_post) =
            write_session(self, |session| {
                apply_tl_users_and_chats(session, &dm_resp.users, &dm_resp.chats);
                let self_uid = session.self_user_id();
                let mut disc_peer = peer_id;
                let mut disc_root = root_msg_id;
                let mut fallback_root = None;

                if let Some(first_raw) = dm_resp.messages.first()
                    && let Some(dm) = message_from_tl(first_raw, self_uid)
                {
                    disc_peer = from_data_peer(dm.peer_id);
                    disc_root = from_data_msg(dm.id);
                    let hm = message_to_history_message(session, &dm);
                    session.insert_existing_message(dm);
                    fallback_root = Some(hm);
                }

                let channel_root = session
                    .message(DataFullMsgId::new(
                        to_data_peer(peer_id),
                        to_data_msg(root_msg_id),
                    ))
                    .map(|m| message_to_history_message(session, m));

                (disc_peer, disc_root, channel_root.or(fallback_root))
            });

        if let Ok(mut guard) = state.lock() {
            let comments = guard.discussion_threads.remove(&key);
            guard.discussion_threads.insert(
                key,
                DiscussionThreadMeta {
                    discussion_peer_id,
                    discussion_root_msg_id,
                    root_post,
                    max_id: dm_resp.max_id.map(MsgId),
                    read_inbox_max_id: dm_resp.read_inbox_max_id.map(MsgId),
                    read_outbox_max_id: dm_resp.read_outbox_max_id.map(MsgId),
                    unread_count: dm_resp.unread_count,
                    comments_loaded: false,
                    // What is loaded stays: `pages.loaded` counts on it.
                    comments: comments.map(|meta| meta.comments).unwrap_or_default(),
                },
            );
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // 4. Channel Admin Log / Recent Actions
    // -------------------------------------------------------------------------

    /// Loads filtered channel admin log entries via `channels.getAdminLog`.
    #[must_use]
    pub fn admin_log_entries_live(
        &self,
        peer_id: PeerId,
        filter: &AdminLogFilter,
    ) -> Vec<AdminLogEntry> {
        // Explicit empty admin list means "no admin matches" (matches `AdminLogFilter::matches`).
        if filter.admin_ids.as_deref() == Some(&[]) {
            return Vec::new();
        }
        let key = (peer_id, AdminLogCacheKey::from_filter(filter));
        if self.shown_admin_log(&key).is_none() {
            let filter = filter.clone();
            let name = admin_log_name(&key);
            self.load_named(name, move |live| live.load_admin_log(peer_id, &filter));
        }
        self.shown_admin_log(&key).unwrap_or_default()
    }

    fn shown_admin_log(&self, key: &(PeerId, AdminLogCacheKey)) -> Option<Vec<AdminLogEntry>> {
        let state = sections_state_for(self);
        let state = state.lock().ok()?;
        state.admin_log_cache.get(key).cloned()
    }

    /// Whether the entries for `filter` are on their way.
    pub(crate) fn admin_log_state_live(
        &self,
        peer_id: PeerId,
        filter: &AdminLogFilter,
    ) -> ListState {
        let key = (peer_id, AdminLogCacheKey::from_filter(filter));
        self.list_loads.state(Wanted::Named(admin_log_name(&key)))
    }

    fn load_admin_log(&self, peer_id: PeerId, filter: &AdminLogFilter) -> Result<(), String> {
        let state = sections_state_for(self);
        let count = |state: &Mutex<LiveHistorySectionsState>| {
            state.lock().map_or(0, |state| state.admin_log_changes)
        };
        let changes = count(&state);
        let channel =
            input_channel(self, peer_id).ok_or_else(|| "The channel is not here.".to_owned())?;
        let events_filter = filter
            .flags
            .and_then(|f| (!f.is_all()).then(|| admin_log_flags_to_tl(f)));
        let admins = filter.admin_ids.as_ref().map(|ids| {
            read_session(self, |session| {
                ids.iter()
                    .filter_map(|&pid| {
                        let uid = to_data_peer(pid).to_user()?;
                        let iu = input_user_for(session, uid);
                        (!matches!(iu, tl_enums::InputUser::Empty)).then_some(iu)
                    })
                    .collect::<Vec<_>>()
            })
        });
        let req = tl_fns::channels::GetAdminLog {
            channel,
            q: filter.search_query.trim().to_owned(),
            events_filter,
            admins,
            max_id: 0,
            min_id: 0,
            limit: SECTION_LIST_LIMIT,
        };
        let tl_enums::channels::AdminLogResults::AdminLogResults(res) = invoke_rpc(self, req)?;
        let entries = write_session(self, |session| {
            apply_tl_users_and_chats(session, &res.users, &res.chats);
            let entry = |event| admin_log_event_from_tl(session, event);
            res.events.iter().map(entry).collect::<Vec<_>>()
        });
        // Something was done meanwhile: the next read asks again.
        if count(&state) == changes
            && let Ok(mut state) = state.lock()
        {
            let key = (peer_id, AdminLogCacheKey::from_filter(filter));
            state.admin_log_cache.insert(key, entries);
        }
        Ok(())
    }

    /// Loads channel administrators for the Admin Log Filter box via
    /// `channels.getParticipants(channelParticipantsAdmins)`.
    #[must_use]
    pub fn admin_log_admins_live(&self, peer_id: PeerId) -> Vec<AdminLogAdmin> {
        let state = sections_state_for(self);
        let shown = || {
            let state = state.lock().ok()?;
            state.admin_log_admins.get(&peer_id).cloned()
        };
        if shown().is_none() {
            self.load_named(format!("admins of the log {}", peer_id.0), move |live| {
                live.load_admin_log_admins(peer_id)
            });
        }
        shown().unwrap_or_default()
    }

    fn load_admin_log_admins(&self, peer_id: PeerId) -> Result<(), String> {
        let channel =
            input_channel(self, peer_id).ok_or_else(|| "The channel is not here.".to_owned())?;
        let req = tl_fns::channels::GetParticipants {
            channel,
            filter: tl_enums::ChannelParticipantsFilter::ChannelParticipantsAdmins,
            offset: 0,
            limit: 200,
            hash: 0,
        };
        let admins = match invoke_rpc(self, req)? {
            tl_enums::channels::ChannelParticipants::ChannelParticipants(cp) => {
                write_session(self, |session| {
                    apply_tl_users_and_chats(session, &cp.users, &cp.chats);
                    cp.participants
                        .iter()
                        .filter_map(|p| channel_participant_to_admin(session, p))
                        .collect::<Vec<_>>()
                })
            }
            tl_enums::channels::ChannelParticipants::NotModified => Vec::new(),
        };
        if let Ok(mut state) = sections_state_for(self).lock() {
            state.admin_log_admins.insert(peer_id, admins);
        }
        Ok(())
    }

    /// Invalidates cached admin log entries for `peer_id`.
    pub fn invalidate_admin_log_cache(&self, peer_id: PeerId) {
        let state = sections_state_for(self);
        if let Ok(mut g) = state.lock() {
            g.admin_log_cache.retain(|(p, _), _| *p != peer_id);
            g.admin_log_admins.remove(&peer_id);
            g.admin_log_changes += 1;
        }
    }

    // -------------------------------------------------------------------------
    // 5. Saved Messages Sublists
    // -------------------------------------------------------------------------

    /// Returns `true` if the server previously rejected Saved Messages dialogs with
    /// `SAVED_DIALOGS_UNSUPPORTED` (`SavedMessages::markUnsupported` in
    /// `data/data_saved_messages.cpp:127`).
    #[must_use]
    pub fn is_saved_dialogs_unsupported(&self) -> bool {
        read_session(self, |s| s.saved_messages().unsupported)
    }

    /// Loads the next paginated page of Saved Messages sublists via
    /// `messages.getPinnedSavedDialogs` (on first load) +
    /// `messages.getSavedDialogs(exclude_pinned: true)`
    /// (`SavedMessages::sendLoadMore` / `loadPinned` in `data/data_saved_messages.cpp:298-372`).
    ///
    /// Handles cursor advancement, out-of-order date termination, and
    /// `SAVED_DIALOGS_UNSUPPORTED`. Returns `Ok(true)` if more pages remain.
    pub fn load_more_saved_sublists(&self, peer_id: PeerId) -> Result<bool, String> {
        let rpc = self.runtime().rpc().clone();
        let session_arc = Arc::clone(self.runtime().session());
        let (sections, list) = (sections_state_for(self), ServerList::SavedChats(peer_id));
        let page_opt = block_on_runtime(self.runtime().tokio_handle(), async move {
            use tg_api::saved::{
                apply_saved_dialogs_page, apply_tl_saved_dialogs, saved_dialogs_failed,
                saved_dialogs_request,
            };
            // The session is free while the server thinks: the window reads it in every frame.
            let fut = async move {
                let (unsupported, pinned_known) = {
                    let mut session = session_arc.write().await;
                    let saved = session.saved_messages_mut();
                    if list_pages::take_restart(&sections, list) && !saved.unsupported {
                        saved.all_loaded = false;
                        saved.pinned_loaded = false;
                        saved.offset = tg_data::SavedDialogsOffset::default();
                    }
                    (saved.unsupported, saved.pinned_loaded)
                };
                if unsupported {
                    return Ok(None);
                }
                let mut pinned = None;
                if !pinned_known {
                    let answer = rpc.invoke(&tl_fns::messages::GetPinnedSavedDialogs).await;
                    let mut session = session_arc.write().await;
                    match answer {
                        Ok(resp) => {
                            pinned =
                                Some(apply_tl_saved_dialogs(&mut session, None, &resp, true).0);
                        }
                        // Without them the list would look complete: it is asked for again.
                        Err(error) => {
                            saved_dialogs_failed(&mut session, None, &error);
                            return Err(error.to_string());
                        }
                    }
                }
                let request = saved_dialogs_request(&mut *session_arc.write().await, None);
                let Some(request) = request else {
                    return Ok(None);
                };
                let answer = rpc.invoke(&request).await;
                let mut session = session_arc.write().await;
                match answer {
                    Ok(resp) => {
                        let page = apply_saved_dialogs_page(&mut session, None, pinned, &resp);
                        Ok(Some(page))
                    }
                    Err(error) => {
                        saved_dialogs_failed(&mut session, None, &error);
                        Err(error.to_string())
                    }
                }
            };
            match tokio::time::timeout(SECTIONS_RPC_TIMEOUT, fut).await {
                Ok(answer) => answer,
                Err(_) => Err("RPC timed out".to_owned()),
            }
        })?;
        let rest = page_opt.filter(|page| !page.all_loaded);
        let total = rest.map(|page| page.total_count.unwrap_or(0));
        let more = total.is_some();
        self.note_page(list, total.map(|n| usize::try_from(n).unwrap_or(0)));
        self.sync_saved_sublists_cache(peer_id);
        Ok(more)
    }

    fn sync_saved_sublists_cache(&self, peer_id: PeerId) -> Vec<SavedSublist> {
        let (mut sublists, pinned_ids) = read_session(self, rebuild_saved_sublists_from_session);
        let state = sections_state_for(self);
        if let Ok(mut g) = state.lock() {
            if !pinned_ids.is_empty() {
                g.saved_pinned_order.insert(peer_id, pinned_ids);
            } else {
                g.saved_pinned_order.remove(&peer_id);
            }
            let order = g.saved_pinned_order.get(&peer_id).cloned();
            sort_saved_sublists(&mut sublists, order.as_deref());
            // How many messages a chat has was counted when it was opened.
            for old in g.saved_sublists.get(&peer_id).into_iter().flatten() {
                let same = |s: &&mut SavedSublist| s.sublist_peer_id == old.sublist_peer_id;
                if let Some(sub) = sublists.iter_mut().find(same) {
                    sub.message_count = old.message_count;
                }
            }
            g.saved_sublists.insert(peer_id, sublists.clone());
        }
        sublists
    }

    /// Loads Saved Messages per-chat sublists via `messages.getPinnedSavedDialogs` +
    /// `messages.getSavedDialogs(exclude_pinned: true)`
    /// (`data/data_saved_messages.cpp:298-372`).
    #[must_use]
    pub fn saved_sublists_live(&self, peer_id: PeerId) -> Vec<SavedSublist> {
        if self.saved_chats_wanted(peer_id)
            && let Err(err) = self.load_more_saved_sublists(peer_id)
        {
            debug!(peer = peer_id.0, error = %err, "messages.getSavedDialogs failed");
        }
        self.known_saved_chats(peer_id)
    }

    /// The chats in Saved Messages that are known now; the first question asks the server in the
    /// background, see [`LiveSession::load_list`].
    pub(crate) fn saved_sublists_now(&self, peer_id: PeerId) -> Vec<SavedSublist> {
        if self.saved_chats_wanted(peer_id) && !self.is_saved_dialogs_unsupported() {
            self.load_list(ServerList::SavedChats(peer_id), move |live| {
                live.load_more_saved_sublists(peer_id).map(drop)
            });
        }
        self.known_saved_chats(peer_id)
    }

    fn saved_chats_wanted(&self, peer_id: PeerId) -> bool {
        sections_state_for(self)
            .lock()
            .is_ok_and(|g| !g.saved_sublists_loaded.contains(&peer_id))
    }

    fn known_saved_chats(&self, peer_id: PeerId) -> Vec<SavedSublist> {
        let state = sections_state_for(self);
        let known = state.lock().ok();
        known
            .and_then(|g| g.saved_sublists.get(&peer_id).cloned())
            .unwrap_or_default()
    }

    /// Loads messages belonging to a Saved Messages sublist via `messages.getSavedHistory`.
    #[must_use]
    pub fn load_saved_sublist_messages_live(
        &self,
        peer_id: PeerId,
        sublist_peer_id: PeerId,
    ) -> Vec<HistoryMessage> {
        self.settle_section_sends();
        let state = sections_state_for(self);
        let key = (peer_id, sublist_peer_id);
        let first_request = state
            .lock()
            .is_ok_and(|mut g| g.saved_sublist_messages_loaded.insert(key));
        if first_request {
            let thread = ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            };
            if let Err(err) = self.fetch_place_page(thread, PageAt::Around(MsgId::SHOW_AT_END)) {
                debug!(
                    sublist = sublist_peer_id.0,
                    error = %err,
                    "messages.getSavedHistory failed"
                );
            }
        }
        let mut messages = state
            .lock()
            .ok()
            .and_then(|g| g.saved_sublist_messages.get(&key).cloned())
            .unwrap_or_default();
        self.append_pending_of_thread(
            ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            },
            &mut messages,
        );
        messages
    }

    /// Deletes saved messages for `sublist_peer_id` via `messages.deleteSavedHistory`
    /// (`ApiWrap::deleteSublistHistorySend` in `apiwrap.cpp:1610-1628`), feeding each
    /// `messages.affectedHistory` `(pts, pts_count)` page into the updates handler
    /// (`applyAffectedHistory`).
    pub fn delete_saved_history(
        &mut self,
        peer_id: PeerId,
        sublist_peer_id: PeerId,
        max_id: MsgId,
    ) -> Result<i32, String> {
        let Some(sublist_input) = input_peer(self, sublist_peer_id) else {
            return Err("Saved sublist peer not found in session.".to_owned());
        };
        let data_sublist = to_data_peer(sublist_peer_id);
        let data_max_id = to_data_msg(max_id);
        let rpc = self.runtime().rpc().clone();
        let session_arc = Arc::clone(self.runtime().session());
        let runtime = Arc::clone(self.runtime());

        let pages = block_on_runtime(self.runtime().tokio_handle(), async move {
            let fut = async move {
                let mut pages = Vec::new();
                for _ in 0..tg_api::saved::MAX_DELETE_SAVED_HISTORY_LOOPS {
                    let tl_enums::messages::AffectedHistory::AffectedHistory(aff) = rpc
                        .invoke(&tl_fns::messages::DeleteSavedHistory {
                            parent_peer: None,
                            peer: sublist_input.clone(),
                            max_id: data_max_id.as_i32().unwrap_or(0),
                            min_date: None,
                            max_date: None,
                        })
                        .await
                        .map_err(tg_api::ApiError::from)?;
                    // Ported from `ApiWrap::deleteSublistHistorySend` (`apiwrap.cpp:1610-1628`)
                    // and `ApiWrap::applyAffectedHistory` (`apiwrap.cpp:2338-2348`): feed each
                    // page's `(pts, pts_count)` into `SessionActor`'s single `UpdatesHandler`.
                    let _ = runtime
                        .apply_affected_history(None, aff.pts, aff.pts_count)
                        .await;
                    let next_offset = aff.offset;
                    pages.push(aff);
                    if next_offset <= 0 {
                        break;
                    }
                }
                if data_max_id.is_zero() {
                    let mut session = session_arc.write().await;
                    session
                        .saved_messages_mut()
                        .apply_sublist_deleted(data_sublist);
                }
                Ok::<_, tg_api::ApiError>(pages)
            };
            match tokio::time::timeout(SECTIONS_RPC_TIMEOUT, fut).await {
                Ok(Ok(pages)) => Ok(pages),
                Ok(Err(err)) => Err(err.to_string()),
                Err(_) => Err("RPC timed out".to_owned()),
            }
        })?;
        let last_pts = pages.last().map_or(0, |a| a.pts);

        let state = sections_state_for(self);
        if let Ok(mut g) = state.lock() {
            let key = (peer_id, sublist_peer_id);
            let remaining_len = if let Some(msgs) = g.saved_sublist_messages.get_mut(&key) {
                if max_id.0 <= 0 {
                    msgs.clear();
                } else {
                    msgs.retain(|m| m.id.0 > max_id.0);
                }
                msgs.len()
            } else {
                0
            };
            if max_id.0 <= 0 || remaining_len == 0 {
                g.saved_sublist_messages.remove(&key);
                g.saved_sublist_messages_loaded.remove(&key);
                if let Some(list) = g.saved_sublists.get_mut(&peer_id) {
                    list.retain(|s| s.sublist_peer_id != sublist_peer_id);
                }
            } else if let Some(list) = g.saved_sublists.get_mut(&peer_id)
                && let Some(sub) = list
                    .iter_mut()
                    .find(|s| s.sublist_peer_id == sublist_peer_id)
            {
                sub.message_count = remaining_len as u32;
            }
        }
        self.bridge_state().notify_ui();
        Ok(last_pts)
    }

    /// Pins or unpins a Saved Messages sublist via `messages.toggleSavedDialogPin`.
    pub fn toggle_saved_dialog_pin(
        &mut self,
        peer_id: PeerId,
        sublist_peer_id: PeerId,
        pinned: bool,
    ) -> Result<bool, String> {
        let Some(sub_input) = input_peer(self, sublist_peer_id) else {
            return Err("Saved sublist peer not found in session.".to_owned());
        };
        let req = tl_fns::messages::ToggleSavedDialogPin {
            pinned,
            peer: tl_enums::InputDialogPeer::InputDialogPeer(tl_types::InputDialogPeer {
                peer: sub_input,
            }),
        };
        let ok = invoke_rpc(self, req)?;
        if !ok {
            return Err("Telegram rejected toggleSavedDialogPin.".to_owned());
        }
        write_session(self, |session| {
            let _ = session
                .saved_messages_mut()
                .set_sublist_pinned(to_data_peer(sublist_peer_id), pinned);
        });
        let state = sections_state_for(self);
        if let Ok(mut g) = state.lock() {
            apply_saved_dialog_pin_state(&mut g, peer_id, sublist_peer_id, pinned);
        }
        self.bridge_state().notify_ui();
        Ok(pinned)
    }

    /// Reorders pinned Saved Messages sublists via `messages.reorderPinnedSavedDialogs`.
    pub fn reorder_pinned_saved_dialogs(
        &mut self,
        peer_id: PeerId,
        order: &[PeerId],
        force: bool,
    ) -> Result<(), String> {
        let mut tl_order = Vec::with_capacity(order.len());
        for &sub_pid in order {
            let Some(ip) = input_peer(self, sub_pid) else {
                return Err(format!(
                    "Saved sublist peer {} not found in session.",
                    sub_pid.0
                ));
            };
            tl_order.push(tl_enums::InputDialogPeer::InputDialogPeer(
                tl_types::InputDialogPeer { peer: ip },
            ));
        }
        let ok = invoke_rpc(
            self,
            tl_fns::messages::ReorderPinnedSavedDialogs {
                force,
                order: tl_order,
            },
        )?;
        if !ok {
            return Err("Telegram rejected reorderPinnedSavedDialogs.".to_owned());
        }
        let data_order: Vec<DataPeerId> = order.iter().copied().map(to_data_peer).collect();
        write_session(self, |session| {
            let _ = session
                .saved_messages_mut()
                .apply_pinned_order(Some(&data_order));
        });
        let state = sections_state_for(self);
        if let Ok(mut g) = state.lock() {
            apply_saved_pinned_order(&mut g, peer_id, order.to_vec());
        }
        self.bridge_state().notify_ui();
        Ok(())
    }

    // -------------------------------------------------------------------------
    // 6. Polls (`messages.sendMedia` + `inputMediaPoll`)
    // -------------------------------------------------------------------------

    /// Creates and sends a poll or quiz via `messages.sendMedia(inputMediaPoll)`.
    pub fn send_poll_live(
        &mut self,
        peer_id: PeerId,
        thread_key: Option<ThreadKey>,
        request: CreatePollRequest,
    ) -> Result<HistoryMessage, String> {
        let action = SendAction::to(SendPlace::thread(
            thread_key.unwrap_or(ThreadKey::Main(peer_id)),
        ));
        self.send_poll_as(&action, request, LivePollOptions::default())
    }

    /// Creates and sends a poll or quiz with explicit `close_period` / `close_date` via
    /// `messages.sendMedia(inputMediaPoll)`, in the background; returns the pending message.
    pub fn send_poll_with_options(
        &mut self,
        peer_id: PeerId,
        thread_key: Option<ThreadKey>,
        request: CreatePollRequest,
        poll_options: LivePollOptions,
    ) -> Result<HistoryMessage, String> {
        let action = SendAction::to(SendPlace::thread(
            thread_key.unwrap_or(ThreadKey::Main(peer_id)),
        ));
        self.send_poll_as(&action, request, poll_options)
    }

    /// [`Self::send_poll_with_options`] with everything `action` says.
    pub(crate) fn send_poll_as(
        &mut self,
        action: &SendAction,
        request: CreatePollRequest,
        poll_options: LivePollOptions,
    ) -> Result<HistoryMessage, String> {
        let action = &with_poll_terms(action, &request);
        validate_create_poll(&request, POLL_MAX_OPTIONS).map_err(|e| e.message())?;
        let state = sections_state_for(self);
        let (target_peer, reply_to) = self.send_destination(action)?;
        let random_id = state
            .lock()
            .map_err(|_| "history sections state lock poisoned".to_owned())?
            .next_random_id();

        let trimmed_options: Vec<String> = request
            .options
            .iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let answers: Vec<tl_enums::PollAnswer> = trimmed_options
            .iter()
            .enumerate()
            .map(|(idx, text)| {
                tl_enums::PollAnswer::PollAnswer(tl_types::PollAnswer {
                    text: tl_enums::TextWithEntities::TextWithEntities(
                        tl_types::TextWithEntities {
                            text: text.clone(),
                            entities: Vec::new(),
                        },
                    ),
                    option: vec![idx as u8],
                    media: None,
                    added_by: None,
                    date: None,
                })
            })
            .collect();

        let correct_answers = if request.is_quiz {
            request.correct_option.map(|idx| vec![idx as i32])
        } else {
            None
        };
        let solution = if request.is_quiz {
            request
                .explanation
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        } else {
            None
        };
        let solution_entities = solution.as_ref().map(|_| Vec::new());

        let tl_poll = tl_enums::Poll::Poll(tl_types::Poll {
            id: random_id,
            closed: false,
            public_voters: !request.is_anonymous,
            multiple_choice: request.multiple_choice && !request.is_quiz,
            quiz: request.is_quiz,
            open_answers: false,
            revoting_disabled: false,
            shuffle_answers: false,
            hide_results_until_close: false,
            creator: true,
            subscribers_only: false,
            question: tl_enums::TextWithEntities::TextWithEntities(tl_types::TextWithEntities {
                text: request.question.trim().to_owned(),
                entities: Vec::new(),
            }),
            answers,
            close_period: poll_options.close_period,
            close_date: poll_options.close_date,
            countries_iso2: None,
            hash: 0,
        });

        let media = tl_enums::InputMedia::Poll(tl_types::InputMediaPoll {
            poll: tl_poll,
            correct_answers,
            attached_media: None,
            solution: solution.clone(),
            solution_entities,
            solution_media: None,
        });
        let options = trimmed_options
            .into_iter()
            .enumerate()
            .map(|(i, text)| PollOption {
                text,
                votes: 0,
                chosen: false,
                correct: request.is_quiz && request.correct_option == Some(i),
            })
            .collect();
        self.queue_media(MediaSend {
            kind: SubmitKind::Poll,
            target: target_peer,
            place: action_place(action),
            reply: reply_to,
            media: MediaSource::Ready(Box::new(media)),
            shown: HistoryMedia::Poll(PollAttachment {
                question: request.question.trim().to_owned(),
                is_quiz: request.is_quiz,
                is_anonymous: request.is_anonymous,
                multiple_choice: request.multiple_choice && !request.is_quiz,
                closed: false,
                options,
                total_voters: 0,
                explanation: solution,
                sending: Vec::new(),
                ..Default::default()
            }),
            options: SendMediaOptions::of(action),
            update_stickersets_order: false,
        })
    }

    /// Returns peers observed voting for `option` on `poll_id` via `updateMessagePollVote`.
    #[must_use]
    pub fn poll_recent_voters(&self, poll_id: i64, option: &[u8]) -> Vec<PeerId> {
        let state = sections_state_for(self);
        state
            .lock()
            .ok()
            .and_then(|g| g.poll_voters_by_option.get(&poll_id)?.get(option).cloned())
            .unwrap_or_default()
    }

    // -------------------------------------------------------------------------
    // 7. Forwarding with options (`drop_author`, `drop_media_captions`, `silent`, `schedule_date`)
    // -------------------------------------------------------------------------

    /// Forwards `msg_ids` from `from_peer` into `to_peer` honoring [`ForwardOptions`].
    pub fn forward_messages_with_options_live(
        &self,
        from_peer: PeerId,
        msg_ids: &[MsgId],
        to_peer: PeerId,
        options: ForwardOptions,
    ) -> Result<Vec<HistoryMessage>, String> {
        self.forward_messages_extended(from_peer, msg_ids, to_peer, options.into())
    }

    /// Forwards `msg_ids` from `from_peer` into `to_peer` with full [`LiveForwardOptions`]
    /// (`drop_author`, `drop_media_captions`, `silent`, `schedule_date`, `top_msg_id`, `send_as`),
    /// in the background; returns the pending messages.
    pub fn forward_messages_extended(
        &self,
        from_peer: PeerId,
        msg_ids: &[MsgId],
        to_peer: PeerId,
        options: LiveForwardOptions,
    ) -> Result<Vec<HistoryMessage>, String> {
        self.queue_forwards(from_peer, msg_ids, to_peer, options, None)
    }

    // -------------------------------------------------------------------------
    // 8. Rich per-thread drafts (`messages.saveDraft` preserving entities & quotes)
    // -------------------------------------------------------------------------

    /// The peer, topic and sublist whose draft slot `thread` writes to.
    pub(crate) fn draft_target(
        &self,
        thread: ThreadKey,
    ) -> (PeerId, Option<MsgId>, Option<PeerId>) {
        let state = sections_state_for(self);
        match thread {
            ThreadKey::Main(p) => (p, None, None),
            ThreadKey::Topic {
                peer_id,
                topic_root_id,
            } => (peer_id, Some(topic_root_id), None),
            ThreadKey::Replies {
                peer_id,
                root_msg_id,
            } => {
                let resolved = state.lock().ok().and_then(|g| {
                    let meta = g.discussion_threads.get(&(peer_id, root_msg_id))?;
                    Some((meta.discussion_peer_id, meta.discussion_root_msg_id))
                });
                match resolved {
                    Some((dp, dr)) => (dp, Some(dr), None),
                    None => (peer_id, Some(root_msg_id), None),
                }
            }
            ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            } => (peer_id, None, Some(sublist_peer_id)),
        }
    }

    /// Saves or clears a per-thread compose draft preserving `tg-text` UTF-16 entities,
    /// reply target, quoted text/entities, `no_webpage`, and forum/replies `top_msg_id`.
    pub fn save_rich_draft_live(&mut self, thread: ThreadKey, draft: Option<RichThreadDraft>) {
        self.save_thread_draft_as(thread, draft, false);
    }

    /// Makes an unsent text the draft of `thread` when the application closes. `maybe_sent`: the
    /// server may have the message, so the text stays marked in the file.
    pub(crate) fn save_unsent_draft(
        &mut self,
        thread: ThreadKey,
        draft: RichThreadDraft,
        maybe_sent: bool,
    ) {
        self.save_thread_draft_as(thread, Some(draft), maybe_sent);
    }

    /// See [`tg_app_core::history::backend::HistoryBackend::draft_may_be_sent`].
    pub(crate) fn draft_may_be_sent_live(&self, thread: ThreadKey) -> bool {
        let (peer, top_msg_id, saved_peer) = self.draft_target(thread);
        let peer = to_data_peer(peer);
        if matches!(thread, ThreadKey::Main(_)) && self.article_saves.maybe_sent(peer) {
            return true;
        }
        let top = top_msg_id.map_or(DataMsgId::ZERO, to_data_msg);
        let saved = saved_peer.map_or(DataPeerId::ZERO, to_data_peer);
        read_session(self, |session| {
            let Some(history) = session.history(peer) else {
                return false;
            };
            // A newer draft of another device is another text.
            let replaced = history
                .draft(DraftKey::cloud(top, saved))
                .map(|cloud| (cloud.date, &cloud.text));
            history
                .draft(DraftKey::local(top, saved))
                .is_some_and(|local| {
                    local.maybe_sent
                        && replaced.is_none_or(|(date, text)| {
                            date <= local.date || text.text == local.text.text
                        })
                })
        })
    }

    /// Comments whose discussion group is not known yet: [`Self::draft_target`] is the post.
    fn awaits_group(&self, thread: ThreadKey) -> bool {
        matches!(thread, ThreadKey::Replies { .. }) && self.check_place(Some(thread)).is_err()
    }

    /// Text written before the discussion group was known goes to where the draft of the comments
    /// is, once it is.
    fn bring_early_comment(&self, thread: ThreadKey) {
        let ThreadKey::Replies {
            peer_id,
            root_msg_id,
        } = thread
        else {
            return;
        };
        let early = DraftKey::local(to_data_msg(root_msg_id), DataPeerId::ZERO);
        let post = to_data_peer(peer_id);
        let draft = read_session(self, |session| {
            session
                .history(post)
                .and_then(|h| h.draft(early))
                .map(|d| draft_from_data(session, post, d))
        });
        let Some(draft) =
            draft.filter(|_| self.draft_target(thread).0 != peer_id && !self.awaits_group(thread))
        else {
            return;
        };
        let drafts = self.local_drafts.clone();
        write_session(self, |session| {
            let _ = session.clear_draft(post, early);
            let _ = session.clear_draft(
                post,
                DraftKey::cloud(to_data_msg(root_msg_id), DataPeerId::ZERO),
            );
            drop(drafts.set(session, post, early, None));
        });
        self.save_thread_draft_as(
            thread,
            Some(RichThreadDraft {
                // It answered nothing: the messages were not there.
                reply_to: None,
                reply_quote: None,
                ..draft
            }),
            false,
        );
    }

    fn save_thread_draft_as(
        &self,
        thread: ThreadKey,
        draft: Option<RichThreadDraft>,
        maybe_sent: bool,
    ) {
        let (target_peer, top_msg_id, sublist_peer) = self.draft_target(thread);
        let effective = draft
            .filter(|d| !d.text.text.is_empty() || d.reply_to.is_some() || d.suggest.is_some());
        let saved = self.store_draft(thread, effective.as_ref(), maybe_sent);
        if self.awaits_group(thread) {
            // The server would show the comment as the draft of a post in the channel. It waits on
            // this device until the discussion group is known.
            drop(saved);
            self.bridge_state().notify_ui();
            return;
        }
        if self.has_article_draft(thread) {
            // The server keeps the Article; the text stays in the file.
            drop(saved);
            self.bridge_state().notify_ui();
            return;
        }
        let sublist = sublist_peer.and_then(|p| input_peer(self, p)).map(|peer| {
            tl_enums::InputReplyTo::MonoForum(tl_types::InputReplyToMonoForum {
                monoforum_peer_id: peer,
            })
        });

        if let Some(tl_peer) = input_peer(self, target_peer) {
            let (message, tl_entities, no_webpage, reply_to) =
                read_session(self, |session| match &effective {
                    Some(d) => {
                        let ents = ui_text_to_tl_entities(&d.text, session);
                        let reply = match (d.reply_to, top_msg_id) {
                            (Some(rid), top) => Some(make_reply_to_message(
                                rid.0,
                                top.map(|m| m.0),
                                d.reply_quote.as_ref(),
                                session,
                            )),
                            (None, Some(top)) => Some(make_reply_to_message(
                                top.0,
                                Some(top.0),
                                d.reply_quote.as_ref(),
                                session,
                            )),
                            (None, None) => sublist.clone(),
                        };
                        (
                            d.text.text.clone(),
                            (!ents.is_empty()).then_some(ents),
                            d.no_webpage,
                            reply,
                        )
                    }
                    None => {
                        let reply = top_msg_id
                            .map(|top| make_reply_to_message(top.0, Some(top.0), None, session))
                            .or_else(|| sublist.clone());
                        (String::new(), None, false, reply)
                    }
                });

            let reply_to = self.reply_at_home(to_data_peer(target_peer), reply_to);
            let page = effective.as_ref().filter(|d| !d.no_webpage);
            let page = page.and_then(|d| d.page.as_ref());
            let req = tl_fns::messages::SaveDraft {
                no_webpage,
                invert_media: page.is_some_and(|page| page.above),
                reply_to,
                peer: tl_peer,
                message,
                entities: tl_entities,
                media: page.map(|page| {
                    tl_enums::InputMedia::WebPage(tl_types::InputMediaWebPage {
                        force_large_media: page.large == Some(true),
                        force_small_media: page.large == Some(false),
                        optional: !page.manual,
                        url: page.url.clone(),
                    })
                }),
                effect: None,
                suggested_post: effective
                    .as_ref()
                    .and_then(|d| d.suggest.as_ref())
                    .map(crate::layer233_extras::suggest_options_to_tl),
                rich_message: None,
            };
            // Sent from the session's ordered queue (`ApiWrap::saveDraftToCloudDelayed`): the
            // chat switch that saves the draft does not wait for it, and drafts keep their order.
            self.queue_background_rpc_then(
                req,
                move |taken| {
                    if taken && !maybe_sent {
                        saved.in_cloud();
                    }
                },
                move |err| {
                    debug!(peer = target_peer.0, error = %err, "messages.saveDraft (rich) failed");
                },
            );
        }
        self.bridge_state().notify_ui();
    }

    /// The text of `thread` went out: its draft goes here and on disk. The request that sent it
    /// carries `clear_draft`, which removes the server's copy.
    pub(crate) fn forget_sent_draft_live(&mut self, thread: ThreadKey) {
        if self.local_drafts.on_the_way() > 0 {
            // The text as a draft can reach the server after the message: it is taken back in the
            // same queue (`ApiWrap::saveDraftsToCloud` cancels such a request).
            self.save_thread_draft_as(thread, None, false);
            return;
        }
        drop(self.store_draft(thread, None, false));
        self.bridge_state().notify_ui();
    }

    /// Puts the draft of `thread` into the session, the caches and the drafts file.
    fn store_draft(
        &self,
        thread: ThreadKey,
        draft: Option<&RichThreadDraft>,
        maybe_sent: bool,
    ) -> crate::local_drafts::SavedDraft {
        let state = sections_state_for(self);
        let (target_peer, top_msg_id, saved_peer_id) = self.draft_target(thread);
        if let Ok(mut guard) = state.lock() {
            match draft {
                Some(d) => {
                    if let ThreadKey::Topic {
                        peer_id,
                        topic_root_id,
                    } = thread
                        && let Some(list) = guard.forum_topics.get_mut(&peer_id)
                        && let Some(topic) = list.iter_mut().find(|t| t.root_id == topic_root_id)
                    {
                        topic.draft_preview =
                            (!d.text.text.trim().is_empty()).then(|| d.text.text.clone());
                    }
                    guard.rich_thread_drafts.insert(thread, d.clone());
                }
                None => {
                    guard.rich_thread_drafts.remove(&thread);
                    if let ThreadKey::Topic {
                        peer_id,
                        topic_root_id,
                    } = thread
                        && let Some(list) = guard.forum_topics.get_mut(&peer_id)
                        && let Some(topic) = list.iter_mut().find(|t| t.root_id == topic_root_id)
                    {
                        topic.draft_preview = None;
                    }
                }
            }
        }

        let data_peer = to_data_peer(target_peer);
        let key_top = top_msg_id.map_or(DataMsgId::ZERO, to_data_msg);
        let key_saved = saved_peer_id.map_or(DataPeerId::ZERO, to_data_peer);
        let local_key = DraftKey::local(key_top, key_saved);
        let cloud_key = DraftKey::cloud(key_top, key_saved);

        let local_drafts = self.local_drafts.clone();
        let is_article = self.has_article_draft(thread);
        if local_key == DraftKey::NONE {
            // Direct messages of a channel or group: there is no key for them, so they would all
            // share one draft. The cache above keeps them apart.
            return local_drafts.untracked();
        }
        write_session(self, |session| match draft {
            Some(d) => {
                let data_draft = draft_to_data(session, data_peer, d, top_msg_id, maybe_sent);
                let saved = local_drafts.set(session, data_peer, local_key, Some(&data_draft));
                session.set_draft(data_peer, local_key, data_draft.clone());
                if !is_article {
                    session.set_draft(data_peer, cloud_key, data_draft);
                }
                saved
            }
            None => {
                let _ = session.clear_draft(data_peer, local_key);
                if !is_article {
                    let _ = session.clear_draft(data_peer, cloud_key);
                }
                local_drafts.set(session, data_peer, local_key, None)
            }
        })
    }

    /// Loads a saved per-thread compose draft preserving `tg-text` UTF-16 entities.
    #[must_use]
    pub fn load_rich_draft_live(&self, thread: ThreadKey) -> Option<RichThreadDraft> {
        self.bring_early_comment(thread);
        let state = sections_state_for(self);
        let saved_here = state
            .lock()
            .ok()
            .and_then(|g| g.rich_thread_drafts.get(&thread).cloned());

        let (data_peer, key_top, key_saved) = match thread {
            ThreadKey::Main(p) => (to_data_peer(p), DataMsgId::ZERO, DataPeerId::ZERO),
            ThreadKey::Topic {
                peer_id,
                topic_root_id,
            } => (
                to_data_peer(peer_id),
                to_data_msg(topic_root_id),
                DataPeerId::ZERO,
            ),
            ThreadKey::Replies {
                peer_id,
                root_msg_id,
            } => {
                let resolved = state.lock().ok().and_then(|g| {
                    let meta = g.discussion_threads.get(&(peer_id, root_msg_id))?;
                    Some((meta.discussion_peer_id, meta.discussion_root_msg_id))
                });
                match resolved {
                    Some((dp, dr)) => (to_data_peer(dp), to_data_msg(dr), DataPeerId::ZERO),
                    None => (
                        to_data_peer(peer_id),
                        to_data_msg(root_msg_id),
                        DataPeerId::ZERO,
                    ),
                }
            }
            ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            } => (
                to_data_peer(peer_id),
                DataMsgId::ZERO,
                to_data_peer(sublist_peer_id),
            ),
        };

        if DraftKey::local(key_top, key_saved) == DraftKey::NONE {
            return saved_here;
        }
        read_session(self, |session| {
            let h = session.history(data_peer)?;
            // Both drafts get one date when this device saves them, so a newer cloud draft was
            // written on another device (`History::applyCloudDraft`).
            let local = h.draft(DraftKey::local(key_top, key_saved));
            // An Article is no text for the field: that one is on this device only.
            let cloud = h
                .draft(DraftKey::cloud(key_top, key_saved))
                .filter(|d| d.article.is_none());
            let d = match (local, cloud) {
                (Some(local), Some(cloud)) if cloud.date > local.date => cloud,
                (Some(local), _) => local,
                (None, cloud) => cloud?,
            };
            if d.is_empty() {
                return None;
            }
            let draft = draft_from_data(session, data_peer, d);
            if let Some(saved) = saved_here
                && saved.text.text == draft.text.text
                && saved.reply_to == draft.reply_to
                && saved.suggest == draft.suggest
                && saved.no_webpage == draft.no_webpage
                && chosen_page(&saved) == chosen_page(&draft)
            {
                return Some(saved);
            }
            Some(draft)
        })
    }

    // -------------------------------------------------------------------------
    // 9. Thread-scoped & scheduled extended send helper
    // -------------------------------------------------------------------------

    /// Sends a thread-scoped (forum topic / channel comments / saved sublist) or scheduled
    /// message via `messages.sendMessage` so topic `top_msg_id`, discussion group routing,
    /// `send_as`, `effect`, and `Update::NewScheduledMessage` are handled cleanly.
    pub fn send_thread_or_scheduled_extended(
        &mut self,
        peer_id: PeerId,
        request: SendMessageExtended,
    ) -> Result<HistoryMessage, String> {
        if request.text.text.trim().is_empty() {
            return Err("Cannot send an empty message.".to_owned());
        }
        let (target_peer, reply_to) = self.resolve_thread_send_target(
            peer_id,
            request.thread_key,
            request.reply_to,
            request.reply_quote.as_ref(),
        );
        if input_peer(self, target_peer).is_none() {
            return Err("Peer not found in session.".to_owned());
        }
        self.check_place(request.thread_key)?;
        let place = SendPlace {
            thread: request.thread_key.unwrap_or(ThreadKey::Main(peer_id)),
            scheduled: request.schedule_date.is_some(),
        };
        let options = SendOptions {
            // The field of a topic or a thread is its draft; a scheduled message says itself
            // whether it came from the field.
            clear_draft: (request.clear_draft || !place.scheduled)
                && !self.has_article_draft(place.thread),
            suggested_post: request
                .suggest
                .as_ref()
                .map(crate::layer233_extras::suggest_options_to_tl),
            ..self.text_send_options(&request)
        };
        let suggest = request.suggest.clone();
        let message = self.queue_section_send(SectionText {
            place,
            target: target_peer,
            content: SentContent {
                text: request.text,
                reply_to: request.reply_to,
                reply_quote: request.reply_quote,
                no_webpage: request.no_webpage,
                suggest: request.suggest,
                ..SentContent::default()
            },
            reply: reply_to,
            send_as: request.send_as,
            options,
        })?;
        if let Some(offer) = &suggest {
            crate::layer233_extras::show_pending_offer(self, target_peer, message.id, offer);
        }
        Ok(message)
    }

    /// Whether a message to `thread` would arrive there. Direct messages must name the person:
    /// without, the message would reach the wrong list. The comments of a post are in the
    /// discussion group: before that is known, a comment would be a post of the channel.
    pub(crate) fn check_place(&self, thread: Option<ThreadKey>) -> Result<(), String> {
        if let Some(ThreadKey::Replies {
            peer_id,
            root_msg_id,
        }) = thread
        {
            let state = sections_state_for(self);
            let known = state
                .lock()
                .is_ok_and(|g| g.discussion_threads.contains_key(&(peer_id, root_msg_id)));
            let of_channel = read_session(self, |s| {
                s.peer(to_data_peer(peer_id))
                    .is_some_and(|peer| peer.is_broadcast())
            });
            if of_channel && !known {
                return Err("The comments are not loaded yet.".to_owned());
            }
        }
        match self.direct_messages_of(thread) {
            Some(person)
                if read_session(self, |s| s.peer(to_data_peer(person)).is_none())
                    || input_peer(self, person).is_none() =>
            {
                Err("Sublist peer not found.".to_owned())
            }
            _ => Ok(()),
        }
    }

    /// The person whose direct messages to a channel `thread` is.
    fn direct_messages_of(&self, thread: Option<ThreadKey>) -> Option<PeerId> {
        let Some(ThreadKey::SavedSublist {
            peer_id,
            sublist_peer_id,
        }) = thread
        else {
            return None;
        };
        let own = read_session(self, |s| from_data_peer(s.self_peer_id()));
        (peer_id != own).then_some(sublist_peer_id)
    }

    /// The chat a message of `action` goes to, and the `reply_to` that puts it into its place.
    pub(crate) fn send_destination(
        &self,
        action: &SendAction,
    ) -> Result<(PeerId, Option<tl_enums::InputReplyTo>), String> {
        let thread = Some(action.place.thread);
        self.check_place(thread)?;
        let quote = action.reply_quote.as_ref();
        Ok(self.resolve_thread_send_target(action.peer_id(), thread, action.reply_to, quote))
    }

    /// Forwards into a place in the background; returns the pending messages.
    pub(crate) fn forward_messages_into(
        &self,
        from_peer: PeerId,
        msg_ids: &[MsgId],
        options: ForwardOptions,
        action: &SendAction,
    ) -> Result<Vec<HistoryMessage>, String> {
        let without_answer = SendAction {
            reply_to: None,
            reply_quote: None,
            ..action.clone()
        };
        let (target, reply) = self.send_destination(&without_answer)?;
        let top_msg_id = match &reply {
            Some(tl_enums::InputReplyTo::Message(message)) => message.top_msg_id.map(MsgId),
            _ => None,
        };
        let options = LiveForwardOptions {
            silent: action.silent,
            schedule_date: action.schedule_date,
            top_msg_id,
            send_as: action.send_as,
            ..options.into()
        };
        let into = crate::background_sends::ForwardInto {
            place: action.place,
            person: reply.filter(|_| top_msg_id.is_none()),
        };
        self.queue_forwards(from_peer, msg_ids, target, options, Some(into))
    }

    pub(crate) fn resolve_thread_send_target(
        &self,
        peer_id: PeerId,
        thread_key: Option<ThreadKey>,
        reply_to: Option<MsgId>,
        reply_quote: Option<&ReplyQuote>,
    ) -> (PeerId, Option<tl_enums::InputReplyTo>) {
        let state = sections_state_for(self);
        let (target_peer, top_msg_id) = match thread_key {
            Some(ThreadKey::Topic {
                peer_id: fp,
                topic_root_id,
            }) => (fp, Some(topic_root_id)),
            Some(ThreadKey::Replies {
                peer_id: cp,
                root_msg_id,
            }) => {
                let resolved = state.lock().ok().and_then(|g| {
                    let meta = g.discussion_threads.get(&(cp, root_msg_id))?;
                    Some((meta.discussion_peer_id, meta.discussion_root_msg_id))
                });
                match resolved {
                    Some((dp, dr)) => (dp, Some(dr)),
                    None => (cp, Some(root_msg_id)),
                }
            }
            Some(ThreadKey::SavedSublist { peer_id: sp, .. }) => (sp, None),
            Some(ThreadKey::Main(p)) => (p, None),
            None => (peer_id, None),
        };

        let tl_reply = read_session(self, |session| match (reply_to, top_msg_id) {
            (Some(rid), top) => Some(make_reply_to_message(
                rid.0,
                top.map(|m| m.0),
                reply_quote,
                session,
            )),
            (None, Some(top)) => Some(make_reply_to_message(
                top.0,
                Some(top.0),
                reply_quote,
                session,
            )),
            (None, None) => None,
        });
        let tl_reply = self.reply_at_home(to_data_peer(target_peer), tl_reply);
        // `ReplyToForMTP`: an answer names the person too.
        let person = self
            .direct_messages_of(thread_key)
            .and_then(|person| input_peer(self, person));
        let tl_reply = match (tl_reply, person) {
            (reply, None) => reply,
            (Some(tl_enums::InputReplyTo::Message(mut message)), person) => {
                message.monoforum_peer_id = person;
                Some(tl_enums::InputReplyTo::Message(message))
            }
            (_, Some(monoforum_peer_id)) => Some(tl_enums::InputReplyTo::MonoForum(
                tl_types::InputReplyToMonoForum { monoforum_peer_id },
            )),
        };

        (target_peer, tl_reply)
    }
}

/// Puts a message that was just sent into the cache of its list, so the list shows it without
/// asking the server again.
pub(crate) fn show_sent_in_section(live: &LiveSession, sent: SentInSection<'_>) {
    let SentInSection {
        place,
        target,
        pending,
        sent_id,
        updates,
        suggest,
    } = sent;
    let state = sections_state_for(live);
    if place.scheduled {
        let ids: Vec<MsgId> = updates.iter().flat_map(new_scheduled_ids).collect();
        let id = sent_id.map(from_data_msg).or_else(|| ids.first().copied());
        let went_out = updates
            .iter()
            .any(|u| !crate::session::extract_message_ids_from_updates(u).is_empty());
        let (Some(id), Ok(mut guard)) = (id, state.lock()) else {
            return;
        };
        let stored = guard
            .scheduled_messages
            .get(&target)
            .and_then(|list| list.iter().find(|m| m.id == id).cloned());
        // Without its own update a message the server sent right away is not scheduled any more.
        let Some(mut message) = stored.or_else(|| (!went_out).then(|| sent_copy(&pending, id)))
        else {
            return;
        };
        message.extra.scheduled_date = message
            .extra
            .scheduled_date
            .or(pending.extra.scheduled_date);
        message.extra.thread_id = pending.extra.thread_id.or(message.extra.thread_id);
        upsert_scheduled_message(&mut guard, target, message);
        return;
    }
    let Some(sent_id) = sent_id else {
        // The update stream brings it.
        return;
    };
    let stored = read_session(live, |s| {
        s.message(DataFullMsgId::new(to_data_peer(target), sent_id))
            .map(|m| message_to_history_message(s, m))
    });
    let mut message = stored.unwrap_or_else(|| sent_copy(&pending, from_data_msg(sent_id)));
    message.extra.effect_id = message.extra.effect_id.or(pending.extra.effect_id);
    message.extra.thread_id = pending.extra.thread_id.or(message.extra.thread_id);
    if let ThreadKey::SavedSublist {
        peer_id,
        sublist_peer_id,
    } = place.thread
    {
        let own = read_session(live, |s| from_data_peer(s.self_peer_id()));
        if peer_id != own {
            crate::layer233_extras::show_sent_direct_message(
                live,
                peer_id,
                sublist_peer_id,
                pending.id,
                message.clone(),
                suggest,
            );
            message.extra.saved_from_peer = Some(sublist_peer_id);
            if let Ok(mut guard) = state.lock()
                && let Some(list) = guard.pages.direct.get_mut(&(peer_id, sublist_peer_id))
            {
                upsert_ordered_message(list, message);
            }
            return;
        }
        message.extra.saved_from_peer = Some(sublist_peer_id);
    }
    let Ok(mut guard) = state.lock() else {
        return;
    };
    match place.thread {
        ThreadKey::Topic {
            peer_id,
            topic_root_id,
        } => upsert_topic_message(&mut guard, peer_id, topic_root_id, message),
        ThreadKey::Replies {
            peer_id,
            root_msg_id,
        } => {
            if let Some(meta) = guard.discussion_threads.get_mut(&(peer_id, root_msg_id)) {
                upsert_ordered_message(&mut meta.comments, message);
            }
        }
        ThreadKey::SavedSublist {
            peer_id,
            sublist_peer_id,
        } => {
            let list = guard
                .saved_sublist_messages
                .entry((peer_id, sublist_peer_id))
                .or_default();
            upsert_ordered_message(list, message);
        }
        ThreadKey::Main(_) => {}
    }
}

/// The pending message as the sent one, when the server did not return the message itself.
fn sent_copy(pending: &HistoryMessage, id: MsgId) -> HistoryMessage {
    HistoryMessage {
        id,
        is_sending: false,
        ..pending.clone()
    }
}

pub(crate) fn new_scheduled_ids(updates: &tl_enums::Updates) -> Vec<MsgId> {
    let list: &[tl_enums::Update] = match updates {
        tl_enums::Updates::Updates(u) => &u.updates,
        tl_enums::Updates::Combined(c) => &c.updates,
        tl_enums::Updates::UpdateShort(s) => std::slice::from_ref(&s.update),
        _ => &[],
    };
    list.iter()
        .filter_map(|update| match update {
            tl_enums::Update::NewScheduledMessage(u) => tl_message_id(&u.message).map(MsgId),
            _ => None,
        })
        .collect()
}

// =============================================================================
// Real-time TL updates handling
// =============================================================================

fn extract_created_topic_id(updates: &tl_enums::Updates) -> Option<MsgId> {
    let list: &[tl_enums::Update] = match updates {
        tl_enums::Updates::Updates(u) => &u.updates,
        tl_enums::Updates::Combined(c) => &c.updates,
        tl_enums::Updates::UpdateShort(s) => std::slice::from_ref(&s.update),
        tl_enums::Updates::UpdateShortSentMessage(short) => return Some(MsgId(short.id)),
        _ => return None,
    };
    for upd in list {
        match upd {
            tl_enums::Update::NewChannelMessage(u) => {
                if let Some(id) = tl_message_id(&u.message) {
                    return Some(MsgId(id));
                }
            }
            tl_enums::Update::NewMessage(u) => {
                if let Some(id) = tl_message_id(&u.message) {
                    return Some(MsgId(id));
                }
            }
            tl_enums::Update::MessageID(m) => return Some(MsgId(m.id)),
            _ => {}
        }
    }
    None
}

fn tl_message_id(msg: &tl_enums::Message) -> Option<i32> {
    match msg {
        tl_enums::Message::Message(m) => Some(m.id),
        tl_enums::Message::Service(s) => Some(s.id),
        tl_enums::Message::Empty(e) => Some(e.id),
    }
}

fn apply_tl_updates_container(
    session: &mut Session,
    state: &mut LiveHistorySectionsState,
    updates: &tl_enums::Updates,
) -> bool {
    let mut changed = false;
    // The runtime takes the same update at the same time. A row made before it has them would keep
    // a chat without a name.
    match updates {
        tl_enums::Updates::Updates(u) => apply_tl_users_and_chats(session, &u.users, &u.chats),
        tl_enums::Updates::Combined(c) => apply_tl_users_and_chats(session, &c.users, &c.chats),
        _ => {}
    }
    match updates {
        tl_enums::Updates::Updates(u) => {
            for upd in &u.updates {
                if apply_single_section_update(session, state, upd) {
                    changed = true;
                }
            }
        }
        tl_enums::Updates::Combined(c) => {
            for upd in &c.updates {
                if apply_single_section_update(session, state, upd) {
                    changed = true;
                }
            }
        }
        tl_enums::Updates::UpdateShort(s) => {
            changed = apply_single_section_update(session, state, &s.update);
        }
        _ => {}
    }
    changed
}

fn apply_single_section_update(
    session: &mut Session,
    state: &mut LiveHistorySectionsState,
    update: &tl_enums::Update,
) -> bool {
    match update {
        tl_enums::Update::NewScheduledMessage(u) => {
            let self_uid = session.self_user_id();
            let Some(dm) = message_from_tl(&u.message, self_uid) else {
                return false;
            };
            let peer_id = from_data_peer(dm.peer_id);
            let mut hm = message_to_history_message(session, &dm);
            hm.extra.scheduled_date = Some(hm.date_unix);
            upsert_scheduled_message(state, peer_id, hm);
            true
        }
        tl_enums::Update::DeleteScheduledMessages(u) => {
            let peer_id = from_data_peer(peer_id_from_tl(&u.peer));
            let del_set: HashSet<i32> = u.messages.iter().copied().collect();
            if let Some(list) = state.scheduled_messages.get_mut(&peer_id) {
                let before = list.len();
                list.retain(|m| !del_set.contains(&m.id.0));
                return list.len() != before;
            }
            false
        }
        tl_enums::Update::MessagePoll(u) => apply_update_message_poll(session, state, u),
        tl_enums::Update::MessagePollVote(u) => apply_update_message_poll_vote(session, state, u),
        tl_enums::Update::PinnedForumTopic(u) => {
            let peer_id = from_data_peer(peer_id_from_tl(&u.peer));
            let topic_id = MsgId(u.topic_id);
            state
                .lists
                .ask_unless_known(&state.forum_topics, peer_id, topic_id);
            apply_forum_topic_pin_state(state, peer_id, topic_id, u.pinned);
            true
        }
        tl_enums::Update::PinnedForumTopics(u) => {
            let peer_id = from_data_peer(peer_id_from_tl(&u.peer));
            let order: Option<Vec<MsgId>> = u
                .order
                .as_ref()
                .map(|ids| ids.iter().copied().map(MsgId).collect());
            let known = state.forum_topics.get(&peer_id);
            let is_known = |id| known.is_some_and(|list| list.iter().any(|t| t.root_id == id));
            match order.filter(|order| order.iter().all(|&id| is_known(id))) {
                Some(order) => apply_forum_pinned_order(state, peer_id, order),
                // The order is not told, or names a topic that is not here
                // (`mtpc_updatePinnedForumTopics`: `Forum::reloadTopics`).
                None => list_pages::restart(state, ServerList::Topics(peer_id)),
            }
            true
        }
        tl_enums::Update::EditForumTopic(u) => {
            let peer_id = from_data_peer(peer_id_from_tl(&u.peer));
            let topic_id = MsgId(u.topic_id);
            let mut changed = false;
            if let Some(hidden) = u.hidden {
                if hidden {
                    state.forum_hidden_topics.insert((peer_id, topic_id));
                } else {
                    state.forum_hidden_topics.remove(&(peer_id, topic_id));
                }
                changed = true;
            }
            if let Some(list) = state.forum_topics.get_mut(&peer_id)
                && let Some(topic) = list.iter_mut().find(|t| t.root_id == topic_id)
            {
                if let Some(ref title) = u.title {
                    topic.title = title.clone();
                }
                if let Some(icon_id) = u.icon_emoji_id {
                    topic.custom_emoji = (icon_id != 0).then(|| icon_id.to_string());
                }
                if let Some(closed) = u.closed {
                    topic.is_closed = closed;
                }
                changed = true;
            }
            changed
        }
        tl_enums::Update::DraftMessage(u) => apply_draft_update_to_section_caches(state, u),
        tl_enums::Update::ReadChannelDiscussionInbox(u) => {
            apply_read_channel_discussion_inbox(session, state, u)
        }
        tl_enums::Update::ReadChannelDiscussionOutbox(u) => {
            apply_read_channel_discussion_outbox(state, u)
        }
        tl_enums::Update::SavedDialogPinned(u) => {
            if let tl_enums::DialogPeer::DialogPeer(dp) = &u.peer {
                let self_peer = from_data_peer(session.self_peer_id());
                let sub_peer = from_data_peer(peer_id_from_tl(&dp.peer));
                apply_saved_dialog_pin_state(state, self_peer, sub_peer, u.pinned);
                return true;
            }
            false
        }
        tl_enums::Update::PinnedSavedDialogs(u) => {
            let self_peer = from_data_peer(session.self_peer_id());
            let order: Option<Vec<PeerId>> = u.order.as_ref().map(|order| {
                let peers = order.iter().filter_map(|dp| match dp {
                    tl_enums::DialogPeer::DialogPeer(p) => {
                        Some(from_data_peer(peer_id_from_tl(&p.peer)))
                    }
                    _ => None,
                });
                peers.collect()
            });
            let known = state.saved_sublists.get(&self_peer);
            let is_known =
                |id| known.is_some_and(|list| list.iter().any(|s| s.sublist_peer_id == id));
            match order.filter(|order| order.iter().all(|&id| is_known(id))) {
                Some(order) => apply_saved_pinned_order(state, self_peer, order),
                // `SavedMessages::apply`: `loadPinned`.
                None => list_pages::restart(state, ServerList::SavedChats(self_peer)),
            }
            true
        }
        tl_enums::Update::NewChannelMessage(u) => {
            apply_message_to_section_caches(session, state, &u.message)
        }
        tl_enums::Update::EditChannelMessage(u) => {
            apply_message_to_section_caches(session, state, &u.message)
        }
        tl_enums::Update::NewMessage(u) => {
            apply_message_to_section_caches(session, state, &u.message)
        }
        tl_enums::Update::EditMessage(u) => {
            apply_message_to_section_caches(session, state, &u.message)
        }
        tl_enums::Update::DeleteMessages(u) => {
            let del_set: HashSet<i32> = u.messages.iter().copied().collect();
            let own = from_data_peer(session.self_peer_id());
            let taken = place_pages::forget_deleted(state, own, &del_set);
            let changed = !taken.is_empty();
            let updated_counts: Vec<(PeerId, PeerId, usize)> = state
                .saved_sublist_messages
                .iter()
                .filter(|_| changed)
                .map(|(&(owner_peer, sub_peer), msgs)| (owner_peer, sub_peer, msgs.len()))
                .collect();
            for (owner_peer, sub_peer, remaining) in updated_counts {
                if let Some(list) = state.saved_sublists.get_mut(&owner_peer)
                    && let Some(sub) = list.iter_mut().find(|s| s.sublist_peer_id == sub_peer)
                {
                    sub.message_count = remaining as u32;
                }
            }
            changed
        }
        tl_enums::Update::DeleteChannelMessages(u) => {
            let peer_id =
                from_data_peer(DataPeerId::from_channel(ChannelId::from_tl(u.channel_id)));
            let del_set: HashSet<i32> = u.messages.iter().copied().collect();
            !place_pages::forget_deleted(state, peer_id, &del_set).is_empty()
        }
        _ => false,
    }
}

/// The chat inside Saved Messages, or the person in the direct messages of a channel, that a
/// message belongs to (`HistoryItem::sublistPeerId`).
fn raw_saved_peer(raw: &tl_enums::Message) -> Option<PeerId> {
    let peer = match raw {
        tl_enums::Message::Message(m) => m.saved_peer_id.as_ref(),
        tl_enums::Message::Service(m) => m.saved_peer_id.as_ref(),
        tl_enums::Message::Empty(_) => None,
    };
    peer.map(|peer| from_data_peer(peer_id_from_tl(peer)))
}

/// Channels and people whose direct messages `updates` bring.
fn direct_messages_in(updates: &tl_enums::Updates) -> Vec<(PeerId, PeerId)> {
    let one;
    let all: &[tl_enums::Update] = match updates {
        tl_enums::Updates::Updates(u) => &u.updates,
        tl_enums::Updates::Combined(u) => &u.updates,
        tl_enums::Updates::UpdateShort(u) => {
            one = [u.update.clone()];
            &one
        }
        _ => &[],
    };
    let person_of = |channel_id, person: &tl_enums::Peer| {
        let channel = DataPeerId::from_channel(ChannelId::from_tl(channel_id));
        let person = from_data_peer(peer_id_from_tl(person));
        Some((from_data_peer(channel), person))
    };
    let of = |raw: &tl_enums::Message| {
        let chat = match raw {
            tl_enums::Message::Message(m) => &m.peer_id,
            tl_enums::Message::Service(m) => &m.peer_id,
            tl_enums::Message::Empty(_) => return None,
        };
        Some((from_data_peer(peer_id_from_tl(chat)), raw_saved_peer(raw)?))
    };
    let people = all.iter().filter_map(|update| match update {
        tl_enums::Update::NewChannelMessage(u) => of(&u.message),
        // Read on another device, or by the other side.
        tl_enums::Update::ReadMonoForumInbox(u) => person_of(u.channel_id, &u.saved_peer_id),
        tl_enums::Update::ReadMonoForumOutbox(u) => person_of(u.channel_id, &u.saved_peer_id),
        _ => None,
    });
    people.collect()
}

fn apply_message_to_section_caches(
    session: &mut Session,
    state: &mut LiveHistorySectionsState,
    raw_msg: &tl_enums::Message,
) -> bool {
    let mut changed = false;
    // 1. Handle topic create/edit service messages directly.
    if let tl_enums::Message::Service(svc) = raw_msg {
        let peer_id = from_data_peer(peer_id_from_tl(&svc.peer_id));
        let reply_top_id = svc.reply_to.as_ref().and_then(|r| match r {
            tl_enums::MessageReplyHeader::MessageReplyHeader(h) => {
                h.reply_to_top_id.or(h.reply_to_msg_id)
            }
            _ => None,
        });
        match &svc.action {
            tl_enums::MessageAction::TopicCreate(tc) => {
                let root_id = MsgId(svc.id);
                // The next page builds the list from the session: without the topic there it
                // would be gone.
                list_pages::topic_created(session, svc, tc);
                let list = state.forum_topics.entry(peer_id).or_default();
                if let Some(existing) = list.iter_mut().find(|t| t.root_id == root_id) {
                    existing.title = tc.title.clone();
                    existing.icon_color = tc.icon_color as u32;
                    existing.custom_emoji = tc
                        .icon_emoji_id
                        .filter(|&id| id != 0)
                        .map(|id| id.to_string());
                } else {
                    list.push(ForumTopic {
                        root_id,
                        peer_id,
                        title: tc.title.clone(),
                        icon_color: tc.icon_color as u32,
                        custom_emoji: tc
                            .icon_emoji_id
                            .filter(|&id| id != 0)
                            .map(|id| id.to_string()),
                        is_general: root_id == FORUM_GENERAL_TOPIC_ID,
                        is_pinned: false,
                        is_closed: false,
                        muted: false,
                        unread_count: 0,
                        unread_mentions: 0,
                        last_sender: String::new(),
                        last_preview: tg_lang::tr::lng_action_topic_created(&tc.title),
                        last_date_unix: svc.date,
                        draft_preview: None,
                    });
                    state.lists.count(ServerList::Topics(peer_id), 1);
                    let order = state.forum_pinned_order.get(&peer_id).cloned();
                    sort_forum_topics(list, order.as_deref());
                }
                changed = true;
            }
            tl_enums::MessageAction::TopicEdit(te) => {
                let topic_id = MsgId(reply_top_id.unwrap_or(FORUM_GENERAL_TOPIC_ID.0));
                if let Some(hidden) = te.hidden {
                    if hidden {
                        state.forum_hidden_topics.insert((peer_id, topic_id));
                    } else {
                        state.forum_hidden_topics.remove(&(peer_id, topic_id));
                    }
                    changed = true;
                }
                if let Some(list) = state.forum_topics.get_mut(&peer_id)
                    && let Some(topic) = list.iter_mut().find(|t| t.root_id == topic_id)
                {
                    if let Some(ref title) = te.title {
                        topic.title = title.clone();
                    }
                    if let Some(icon_id) = te.icon_emoji_id {
                        topic.custom_emoji = (icon_id != 0).then(|| icon_id.to_string());
                    }
                    if let Some(closed) = te.closed {
                        topic.is_closed = closed;
                    }
                    changed = true;
                }
            }
            _ => {}
        }
    }

    // 2. Route incoming/edited regular messages into cached topic/discussion feeds & poll index.
    let self_uid = session.self_user_id();
    let Some(dm) = message_from_tl(raw_msg, self_uid) else {
        return changed;
    };
    if let Some(MessageMedia::Poll(poll)) = dm.media() {
        index_poll_message(state, poll.id.0 as i64, dm.peer_id, dm.id);
    }
    let peer_id = from_data_peer(dm.peer_id);
    state.pages.hear(peer_id, from_data_msg(dm.id));
    let top_msg_id = place_pages::thread_root_of(session, &dm);

    if let Some(tid) = top_msg_id {
        if state.topic_messages.contains_key(&(peer_id, tid)) {
            let mut hm = message_to_history_message(session, &dm);
            hm.extra.thread_id = Some(tid);
            upsert_topic_message(state, peer_id, tid, hm);
            changed = true;
        } else {
            let hm = message_to_history_message(session, &dm);
            changed |= last_message_of_topic(state, peer_id, tid, &hm);
        }

        for ((_, root_msg_id), meta) in &mut state.discussion_threads {
            if meta.discussion_peer_id == peer_id && meta.discussion_root_msg_id == tid {
                let mut hm = message_to_history_message(session, &dm);
                hm.extra.thread_id = Some(*root_msg_id);
                upsert_ordered_message(&mut meta.comments, hm);
                if meta.max_id.is_none_or(|cur| from_data_msg(dm.id).0 > cur.0) {
                    meta.max_id = Some(from_data_msg(dm.id));
                }
                changed = true;
            }
        }
    }

    // Direct messages of a channel that were opened.
    if let Some(person) = raw_saved_peer(raw_msg)
        && let Some(list) = state.pages.direct.get_mut(&(peer_id, person))
    {
        let mut hm = message_to_history_message(session, &dm);
        hm.extra.saved_from_peer = Some(person);
        upsert_ordered_message(list, hm);
        changed = true;
    }

    // Mirror new/edited messages in Saved Messages into cached saved sublists.
    if dm.peer_id == session.self_peer_id() {
        let sub_peer = raw_saved_peer(raw_msg).unwrap_or_else(|| {
            dm.forward_from
                .as_ref()
                .and_then(|f| f.saved_from_peer)
                .map_or(peer_id, from_data_peer)
        });
        changed |= list_pages::saved_message(session, state, sub_peer, &dm);
        if state
            .saved_sublist_messages
            .contains_key(&(peer_id, sub_peer))
        {
            let mut hm = message_to_history_message(session, &dm);
            hm.extra.saved_from_peer = Some(sub_peer);
            let preview = hm.preview_snippet();
            let date_unix = hm.date_unix;
            let list = state
                .saved_sublist_messages
                .entry((peer_id, sub_peer))
                .or_default();
            upsert_ordered_message(list, hm);
            let count = list.len() as u32;
            if let Some(subs) = state.saved_sublists.get_mut(&peer_id)
                && let Some(sub) = subs.iter_mut().find(|s| s.sublist_peer_id == sub_peer)
            {
                sub.message_count = count;
                if date_unix >= sub.last_date_unix {
                    sub.last_preview = preview;
                    sub.last_date_unix = date_unix;
                }
            }
            changed = true;
        }
    }

    changed
}

fn apply_draft_update_to_section_caches(
    state: &mut LiveHistorySectionsState,
    u: &tl_types::UpdateDraftMessage,
) -> bool {
    let peer_id = from_data_peer(peer_id_from_tl(&u.peer));
    let rich_draft = match &u.draft {
        // The text typed here stays next to an Article written on another device.
        tl_enums::DraftMessage::DraftMessage(dm) if dm.rich_message.is_some() => return false,
        tl_enums::DraftMessage::DraftMessage(dm) => {
            let data_ents = dm
                .entities
                .as_deref()
                .map(|e| entities_from_tl_for_text(&dm.message, e, tg_data::UserId::ZERO))
                .unwrap_or_default();
            let data_text = tg_data::TextWithEntities::new(dm.message.clone(), data_ents);
            let ui_text = data_text_to_ui_text(&data_text);
            let (reply_to, reply_quote) = match dm.reply_to.as_ref() {
                Some(tl_enums::InputReplyTo::Message(r)) => {
                    let quote = r.quote_text.as_ref().filter(|s| !s.is_empty()).map(|qt| {
                        let q_ents = r
                            .quote_entities
                            .as_deref()
                            .map(|e| entities_from_tl_for_text(qt, e, tg_data::UserId::ZERO))
                            .unwrap_or_default();
                        let ui_qt = data_text_to_ui_text(&tg_data::TextWithEntities::new(
                            qt.clone(),
                            q_ents,
                        ));
                        ReplyQuote {
                            text: ui_qt.text,
                            entities: ui_qt.entities,
                            offset_utf16: r.quote_offset.unwrap_or(0),
                        }
                    });
                    let rid = (r.reply_to_msg_id > 0).then_some(MsgId(r.reply_to_msg_id));
                    (rid, quote)
                }
                _ => (None, None),
            };
            if ui_text.text.is_empty() && reply_to.is_none() && dm.suggested_post.is_none() {
                None
            } else {
                Some(RichThreadDraft {
                    text: ui_text,
                    reply_to,
                    reply_quote,
                    no_webpage: dm.no_webpage,
                    page: match &dm.media {
                        Some(tl_enums::InputMedia::WebPage(page)) => draft_page(&WebPageDraft {
                            url: page.url.clone(),
                            force_large_media: page.force_large_media,
                            force_small_media: page.force_small_media,
                            invert: dm.invert_media,
                            manual: !page.optional,
                            removed: dm.no_webpage,
                            ..WebPageDraft::default()
                        }),
                        _ => None,
                    },
                    suggest: dm
                        .suggested_post
                        .as_ref()
                        .map(crate::layer233_extras::suggest_options_from_tl),
                })
            }
        }
        tl_enums::DraftMessage::Empty(_) => None,
    };

    let mut keys = Vec::new();
    if let Some(ref sp) = u.saved_peer_id {
        keys.push(ThreadKey::SavedSublist {
            peer_id,
            sublist_peer_id: from_data_peer(peer_id_from_tl(sp)),
        });
    } else if let Some(top) = u.top_msg_id {
        let top_id = MsgId(top);
        keys.push(ThreadKey::Topic {
            peer_id,
            topic_root_id: top_id,
        });
        for (&(chan_peer, root_msg_id), meta) in &state.discussion_threads {
            if meta.discussion_peer_id == peer_id && meta.discussion_root_msg_id == top_id {
                keys.push(ThreadKey::Replies {
                    peer_id: chan_peer,
                    root_msg_id,
                });
            }
        }
        if let Some(list) = state.forum_topics.get_mut(&peer_id)
            && let Some(topic) = list.iter_mut().find(|t| t.root_id == top_id)
        {
            topic.draft_preview = rich_draft
                .as_ref()
                .filter(|d| !d.text.text.trim().is_empty())
                .map(|d| d.text.text.clone());
        }
    } else {
        keys.push(ThreadKey::Main(peer_id));
    }

    for key in keys {
        match &rich_draft {
            Some(d) => {
                state.rich_thread_drafts.insert(key, d.clone());
            }
            None => {
                state.rich_thread_drafts.remove(&key);
            }
        }
    }
    true
}

fn apply_update_message_poll(
    session: &mut Session,
    state: &mut LiveHistorySectionsState,
    u: &tl_types::UpdateMessagePoll,
) -> bool {
    let poll_id_u64 = u.poll_id as u64;
    let mut targets: Vec<(DataPeerId, DataMsgId)> = Vec::new();

    if let (Some(peer), Some(msg_id)) = (&u.peer, u.msg_id) {
        let pair = (peer_id_from_tl(peer), DataMsgId(i64::from(msg_id)));
        targets.push(pair);
        index_poll_message(state, u.poll_id, pair.0, pair.1);
    }
    if let Some(indexed) = state.poll_message_index.get(&u.poll_id) {
        for &pair in indexed {
            if !targets.contains(&pair) {
                targets.push(pair);
            }
        }
    }
    // Fallback scan across loaded histories in `Session` if poll was loaded before index saw it.
    if targets.is_empty() {
        for pid in known_peer_ids(session) {
            for msg in history_messages_ordered(session, pid) {
                if let Some(MessageMedia::Poll(p)) = msg.media()
                    && p.id.0 == poll_id_u64
                {
                    let pair = (pid, msg.id);
                    if !targets.contains(&pair) {
                        targets.push(pair);
                    }
                }
            }
        }
        for &(pid, mid) in &targets {
            index_poll_message(state, u.poll_id, pid, mid);
        }
    }

    let mut updated_any = false;
    let mut updated_attachments: Vec<(DataPeerId, DataMsgId, HistoryMessage)> = Vec::new();
    let own = session.self_peer_id();
    // The poll is told of once, in the message that is named (`findItemForPoll`).
    let mut may_tell = true;
    for (pid, mid) in targets {
        let full_id = DataFullMsgId::new(pid, mid);
        if let Some(msg) = session.message_mut(full_id)
            && let MessageContent::Regular {
                media: MessageMedia::Poll(ref mut poll_data),
                ..
            } = msg.content
        {
            let before = poll_data.known_voters();
            apply_poll_update_to_data(poll_data, u.poll.as_ref(), &u.results);
            let new = poll_data.new_voters(&before, own);
            if std::mem::take(&mut may_tell) {
                session.changes().new_poll_votes(full_id, new);
            }
            updated_any = true;
            session
                .changes()
                .message_updated(full_id, tg_data::MessageUpdateFlags::EDITED);
        }
        if updated_any && let Some(msg) = session.message(full_id) {
            updated_attachments.push((pid, mid, message_to_history_message(session, msg)));
        }
    }

    // Propagate refreshed HistoryMessage into any section caches holding this message.
    for (dpid, dmid, hm) in updated_attachments {
        let pid = from_data_peer(dpid);
        let mid = from_data_msg(dmid);
        for ((p, _), msgs) in &mut state.topic_messages {
            if *p == pid
                && let Some(slot) = msgs.iter_mut().find(|m| m.id == mid)
            {
                slot.media = hm.media.clone();
            }
        }
        for meta in state.discussion_threads.values_mut() {
            if meta.discussion_peer_id == pid
                && let Some(slot) = meta.comments.iter_mut().find(|m| m.id == mid)
            {
                slot.media = hm.media.clone();
            }
        }
    }

    updated_any
}

fn apply_poll_update_to_data(
    poll_data: &mut PollData,
    tl_poll_opt: Option<&tl_enums::Poll>,
    tl_results: &tl_enums::PollResults,
) {
    if let Some(tl_enums::Poll::Poll(p)) = tl_poll_opt {
        poll_data.id = PollId::from_tl(p.id);
        poll_data.question = text_with_entities_from_tl(&p.question);
        poll_data.closed = p.closed;
        poll_data.public_voters = p.public_voters;
        poll_data.multiple_choice = p.multiple_choice;
        poll_data.quiz = p.quiz;
        poll_data.creator = p.creator;
        poll_data.close_period = p.close_period;
        poll_data.close_date = p.close_date;
        poll_data.answers = p
            .answers
            .iter()
            .map(|a| match a {
                tl_enums::PollAnswer::PollAnswer(ans) => PollAnswer {
                    text: text_with_entities_from_tl(&ans.text),
                    option: ans.option.clone(),
                },
                tl_enums::PollAnswer::InputPollAnswer(ans) => PollAnswer {
                    text: text_with_entities_from_tl(&ans.text),
                    option: Vec::new(),
                },
            })
            .collect();
    }

    let tl_enums::PollResults::PollResults(res) = tl_results;
    let is_min = res.min;
    if let Some(total) = res.total_voters {
        poll_data.results.total_voters = Some(total);
    }
    if let Some(ref voters) = res.recent_voters {
        poll_data.results.recent_voters = voters.iter().map(peer_id_from_tl).collect();
    }
    if let Some(ref sol) = res.solution {
        let ents = res
            .solution_entities
            .as_deref()
            .map(|e| entities_from_tl_for_text(sol, e, tg_data::UserId::ZERO))
            .unwrap_or_default();
        poll_data.results.solution = Some(tg_data::TextWithEntities::new(sol.clone(), ents));
    }
    if let Some(ref incoming_results) = res.results {
        let mut next_results: Vec<PollAnswerVoters> = Vec::with_capacity(incoming_results.len());
        for raw_av in incoming_results {
            let tl_enums::PollAnswerVoters::PollAnswerVoters(av) = raw_av;
            let prev = poll_data
                .results
                .results
                .iter()
                .find(|r| r.option == av.option);
            // Matches tdesktop `PollData::applyResultToAnswers`: when `min == true`, preserve `chosen`.
            let chosen = if is_min {
                prev.is_some_and(|p| p.chosen)
            } else {
                av.chosen
            };
            let correct = av.correct || prev.is_some_and(|p| p.correct);
            let voters = av.voters.unwrap_or_else(|| prev.map_or(0, |p| p.voters));
            next_results.push(PollAnswerVoters {
                option: av.option.clone(),
                voters,
                chosen,
                correct,
                recent_voters: tg_api::convert::poll_voters_from_tl(av)
                    .or_else(|| prev.map(|p| p.recent_voters.clone()))
                    .unwrap_or_default(),
            });
        }
        poll_data.results.results = next_results;
    } else if !is_min && poll_data.results.results.is_empty() {
        poll_data.results = PollResults {
            total_voters: res.total_voters,
            ..PollResults::default()
        };
    }
}

fn apply_update_message_poll_vote(
    session: &mut Session,
    state: &mut LiveHistorySectionsState,
    u: &tl_types::UpdateMessagePollVote,
) -> bool {
    let voter_data_peer = peer_id_from_tl(&u.peer);
    let voter_peer = from_data_peer(voter_data_peer);

    // Update voter-by-option map: first remove previous choices of this voter, then add new ones.
    let by_option = state.poll_voters_by_option.entry(u.poll_id).or_default();
    for voters in by_option.values_mut() {
        voters.retain(|&p| p != voter_peer);
    }
    for opt in &u.options {
        let entry = by_option.entry(opt.clone()).or_default();
        if !entry.contains(&voter_peer) {
            entry.push(voter_peer);
        }
    }

    // Mirror recent_voters on any matching loaded PollData in `Session`.
    let poll_id_u64 = u.poll_id as u64;
    let mut targets = state
        .poll_message_index
        .get(&u.poll_id)
        .cloned()
        .unwrap_or_default();
    if targets.is_empty() {
        for pid in known_peer_ids(session) {
            for msg in history_messages_ordered(session, pid) {
                if let Some(MessageMedia::Poll(p)) = msg.media()
                    && p.id.0 == poll_id_u64
                {
                    targets.push((pid, msg.id));
                }
            }
        }
    }
    for (pid, mid) in targets {
        let full_id = DataFullMsgId::new(pid, mid);
        if let Some(msg) = session.message_mut(full_id)
            && let MessageContent::Regular {
                media: MessageMedia::Poll(ref mut poll_data),
                ..
            } = msg.content
        {
            if u.options.is_empty() {
                poll_data
                    .results
                    .recent_voters
                    .retain(|&p| p != voter_data_peer);
            } else if !poll_data.results.recent_voters.contains(&voter_data_peer) {
                poll_data.results.recent_voters.push(voter_data_peer);
            }
            session
                .changes()
                .message_updated(full_id, tg_data::MessageUpdateFlags::EDITED);
        }
    }
    true
}

/// Comments were read up to `till`, here or on another device.
fn read_comments_till(state: &mut LiveHistorySectionsState, key: (PeerId, MsgId), till: MsgId) {
    let Some(meta) = state.discussion_threads.get(&key) else {
        return;
    };
    let was = meta.read_inbox_max_id.unwrap_or(MsgId(0));
    let till = MsgId(till.0.max(was.0));
    let all = meta.max_id.is_some_and(|newest| till.0 >= newest.0);
    let thread = ThreadKey::Replies {
        peer_id: key.0,
        root_msg_id: key.1,
    };
    let left = if all {
        Some(0)
    } else {
        place_pages::unread_after(state, thread, Some((was, meta.unread_count)), till)
    };
    if let Some(meta) = state.discussion_threads.get_mut(&key) {
        meta.read_inbox_max_id = Some(till);
        let unknown = if meta.max_id.is_none() {
            0
        } else {
            meta.unread_count
        };
        meta.unread_count = left.unwrap_or(unknown);
    }
}

fn apply_read_channel_discussion_inbox(
    session: &Session,
    state: &mut LiveHistorySectionsState,
    u: &tl_types::UpdateReadChannelDiscussionInbox,
) -> bool {
    let channel_peer = from_data_peer(DataPeerId::from_channel(ChannelId::from_tl(u.channel_id)));
    let top_msg_id = MsgId(u.top_msg_id);
    let read_max = MsgId(u.read_max_id);
    let mut changed = false;

    let post = u.broadcast_id.zip(u.broadcast_post).map(|(channel, post)| {
        let channel = DataPeerId::from_channel(ChannelId::from_tl(channel));
        (from_data_peer(channel), MsgId(post))
    });
    let read: Vec<_> = state
        .discussion_threads
        .iter()
        .filter(|(key, meta)| {
            Some(**key) == post
                || (meta.discussion_peer_id, meta.discussion_root_msg_id)
                    == (channel_peer, top_msg_id)
        })
        .map(|(key, _)| *key)
        .collect();
    for key in read {
        read_comments_till(state, key, read_max);
        changed = true;
    }

    // Also update forum topic unread counter if `channel_peer` is a forum.
    let thread = ThreadKey::Topic {
        peer_id: channel_peer,
        topic_root_id: top_msg_id,
    };
    let left = place_pages::unread_after(state, thread, None, read_max);
    if let Some(list) = state.forum_topics.get_mut(&channel_peer)
        && let Some(topic) = list.iter_mut().find(|t| t.root_id == top_msg_id)
    {
        let known = session.forum_topic(to_data_peer(channel_peer), to_data_msg(top_msg_id));
        let till = to_data_msg(read_max);
        let all = known.is_some_and(|t| till >= t.last_known_server_msg_id);
        match left.and_then(|left| u32::try_from(left).ok()) {
            _ if all => topic.unread_count = 0,
            Some(left) => topic.unread_count = left,
            // How many are left nobody knows here: the server says it
            // (`RepliesList::reloadUnreadCountIfNeeded`).
            None if topic.unread_count > 0 => {
                state.lists.ask(channel_peer, top_msg_id);
            }
            None => {}
        }
        changed = true;
    }

    changed
}

fn apply_read_channel_discussion_outbox(
    state: &mut LiveHistorySectionsState,
    u: &tl_types::UpdateReadChannelDiscussionOutbox,
) -> bool {
    let channel_peer = from_data_peer(DataPeerId::from_channel(ChannelId::from_tl(u.channel_id)));
    let top_msg_id = MsgId(u.top_msg_id);
    let read_max = MsgId(u.read_max_id);
    let mut changed = false;

    for meta in state.discussion_threads.values_mut() {
        if meta.discussion_peer_id == channel_peer && meta.discussion_root_msg_id == top_msg_id {
            meta.read_outbox_max_id = Some(read_max);
            for msg in &mut meta.comments {
                if msg.outgoing && msg.id.0 <= read_max.0 {
                    msg.is_read = true;
                }
            }
            changed = true;
        }
    }

    if let Some(msgs) = state.topic_messages.get_mut(&(channel_peer, top_msg_id)) {
        for msg in msgs {
            if msg.outgoing && msg.id.0 <= read_max.0 {
                msg.is_read = true;
                changed = true;
            }
        }
    }

    changed
}

// =============================================================================
// Cache maintenance & sorting helpers
// =============================================================================

fn index_poll_message(
    state: &mut LiveHistorySectionsState,
    poll_id: i64,
    peer_id: DataPeerId,
    msg_id: DataMsgId,
) {
    let list = state.poll_message_index.entry(poll_id).or_default();
    let pair = (peer_id, msg_id);
    if !list.contains(&pair) {
        list.push(pair);
    }
}

/// The pinned topics of a forum in their order.
fn topic_pins(live: &LiveSession, peer_id: PeerId) -> Vec<MsgId> {
    let state = sections_state_for(live);
    let guard = state.lock().ok();
    let order = guard.and_then(|g| g.forum_pinned_order.get(&peer_id).cloned());
    order.unwrap_or_default()
}

fn show_topic_pins(live: &LiveSession, peer_id: PeerId, order: Vec<MsgId>) {
    if let Ok(mut guard) = sections_state_for(live).lock() {
        apply_forum_pinned_order(&mut guard, peer_id, order);
    }
}

fn apply_forum_topic_pin_state(
    state: &mut LiveHistorySectionsState,
    peer_id: PeerId,
    topic_root_id: MsgId,
    pinned: bool,
) {
    let order = state.forum_pinned_order.entry(peer_id).or_default();
    order.retain(|&id| id != topic_root_id);
    if pinned {
        order.insert(0, topic_root_id);
    }
    let order_clone = order.clone();
    if let Some(list) = state.forum_topics.get_mut(&peer_id) {
        if let Some(topic) = list.iter_mut().find(|t| t.root_id == topic_root_id) {
            topic.is_pinned = pinned;
        }
        sort_forum_topics(list, Some(&order_clone));
    }
}

fn apply_forum_pinned_order(
    state: &mut LiveHistorySectionsState,
    peer_id: PeerId,
    order: Vec<MsgId>,
) {
    let pinned_set: HashSet<MsgId> = order.iter().copied().collect();
    state.forum_pinned_order.insert(peer_id, order.clone());
    if let Some(list) = state.forum_topics.get_mut(&peer_id) {
        for topic in list.iter_mut() {
            topic.is_pinned = pinned_set.contains(&topic.root_id);
        }
        sort_forum_topics(list, Some(&order));
    }
}

fn sort_forum_topics(topics: &mut [ForumTopic], pinned_order: Option<&[MsgId]>) {
    topics.sort_by(|a, b| {
        b.is_pinned
            .cmp(&a.is_pinned)
            .then_with(|| {
                if a.is_pinned
                    && b.is_pinned
                    && let Some(order) = pinned_order
                {
                    let ia = order
                        .iter()
                        .position(|&id| id == a.root_id)
                        .unwrap_or(usize::MAX);
                    let ib = order
                        .iter()
                        .position(|&id| id == b.root_id)
                        .unwrap_or(usize::MAX);
                    return ia.cmp(&ib);
                }
                std::cmp::Ordering::Equal
            })
            .then_with(|| b.last_date_unix.cmp(&a.last_date_unix))
            .then_with(|| b.root_id.0.cmp(&a.root_id.0))
    });
}

fn apply_saved_dialog_pin_state(
    state: &mut LiveHistorySectionsState,
    peer_id: PeerId,
    sublist_peer_id: PeerId,
    pinned: bool,
) {
    let order = state.saved_pinned_order.entry(peer_id).or_default();
    order.retain(|&p| p != sublist_peer_id);
    if pinned {
        order.insert(0, sublist_peer_id);
    }
    let order_clone = order.clone();
    if let Some(list) = state.saved_sublists.get_mut(&peer_id) {
        if let Some(sub) = list
            .iter_mut()
            .find(|s| s.sublist_peer_id == sublist_peer_id)
        {
            sub.is_pinned = pinned;
        }
        sort_saved_sublists(list, Some(&order_clone));
    }
}

fn apply_saved_pinned_order(
    state: &mut LiveHistorySectionsState,
    peer_id: PeerId,
    order: Vec<PeerId>,
) {
    let pinned_set: HashSet<PeerId> = order.iter().copied().collect();
    state.saved_pinned_order.insert(peer_id, order.clone());
    if let Some(list) = state.saved_sublists.get_mut(&peer_id) {
        for sub in list.iter_mut() {
            sub.is_pinned = pinned_set.contains(&sub.sublist_peer_id);
        }
        sort_saved_sublists(list, Some(&order));
    }
}

fn sort_saved_sublists(sublists: &mut [SavedSublist], pinned_order: Option<&[PeerId]>) {
    sublists.sort_by(|a, b| {
        b.is_pinned
            .cmp(&a.is_pinned)
            .then_with(|| {
                if a.is_pinned
                    && b.is_pinned
                    && let Some(order) = pinned_order
                {
                    let ia = order
                        .iter()
                        .position(|&p| p == a.sublist_peer_id)
                        .unwrap_or(usize::MAX);
                    let ib = order
                        .iter()
                        .position(|&p| p == b.sublist_peer_id)
                        .unwrap_or(usize::MAX);
                    return ia.cmp(&ib);
                }
                std::cmp::Ordering::Equal
            })
            .then_with(|| b.last_date_unix.cmp(&a.last_date_unix))
    });
}

/// A page came later than its messages: topics, comments, saved chats, direct messages and
/// scheduled messages take the card, and the answers to them the picture.
pub(crate) async fn web_page_changed(session: &Arc<RwLock<Session>>, page_id: tg_data::WebPageId) {
    let Some(state) = known_sections_state(session) else {
        return;
    };
    let session = session.read().await;
    let holders = session.messages_with_web_page(page_id);
    let answers = session.answers_to(&holders);
    let take = |shown: &mut HistoryMessage| {
        let id = DataFullMsgId::new(to_data_peer(shown.peer_id), to_data_msg(shown.id));
        let (holds, answers) = (holders.contains(&id), answers.contains(&id));
        if !holds && !answers {
            return;
        }
        let Some(now) = session.message(id) else {
            return;
        };
        let now = message_to_history_message(&session, now);
        if holds {
            shown.extra.link_preview = now.extra.link_preview;
        }
        if answers {
            shown.reply = now.reply;
        }
    };
    let Ok(mut guard) = state.lock() else {
        return;
    };
    let state = &mut *guard;
    let comments = state.discussion_threads.values_mut();
    let comments = comments.flat_map(|meta| meta.root_post.iter_mut().chain(&mut meta.comments));
    let topics = state.topic_messages.values_mut().flatten();
    let saved = state.saved_sublist_messages.values_mut().flatten();
    let direct = state.pages.direct.values_mut().flatten();
    let everywhere = topics.chain(comments).chain(saved).chain(direct);
    everywhere.for_each(take);
    for (&peer, list) in &mut state.scheduled_messages {
        for message in session.scheduled_messages().list(to_data_peer(peer)) {
            if message.web_page().is_some_and(|page| page.id == page_id) {
                let now = scheduled_history_message_from_data(&session, message);
                if let Some(shown) = list.iter_mut().find(|shown| shown.id == now.id) {
                    shown.extra.link_preview = now.extra.link_preview;
                }
            }
        }
    }
}

fn scheduled_history_message_from_data(session: &Session, dm: &tg_data::Message) -> HistoryMessage {
    let mut hm = message_to_history_message(session, dm);
    let remote_id = scheduled_local_to_remote_id(dm.id).unwrap_or(dm.id);
    hm.id = from_data_msg(remote_id);
    hm.extra.scheduled_date = Some(hm.date_unix);
    hm
}

fn forum_topic_from_data(
    session: &Session,
    peer_id: PeerId,
    topic: &tg_data::ForumTopicData,
    now: i32,
) -> ForumTopic {
    let data_peer = to_data_peer(peer_id);
    let root_id = from_data_msg(topic.root_id);
    let (last_sender, last_preview, last_date_unix) = topic
        .top_message_id
        .and_then(|top_id| session.message(DataFullMsgId::new(data_peer, top_id)))
        .map(|msg| {
            let hm = message_to_history_message(session, msg);
            // A service message names who did it in its text, and says nothing else.
            if hm.is_service() {
                let text = crate::preview_text::message_preview_text(session, msg);
                return (String::new(), text, hm.date_unix);
            }
            (hm.sender_name.clone(), hm.preview_snippet(), hm.date_unix)
        })
        .unwrap_or_else(|| {
            let sender = if topic.creator_id.is_zero() {
                String::new()
            } else {
                peer_real_name(session, topic.creator_id)
            };
            let date = if topic.last_message_date > 0 {
                topic.last_message_date
            } else {
                topic.creation_date
            };
            (sender, String::new(), date)
        });
    let draft_preview = topic
        .draft
        .as_ref()
        .filter(|d| !d.text.text.is_empty())
        .map(|d| d.text.text.clone());
    ForumTopic {
        root_id,
        peer_id,
        title: topic.title.clone(),
        icon_color: topic.icon_color as u32,
        custom_emoji: topic
            .icon_emoji_id
            .filter(|id| id.0 != 0)
            .map(|id| id.0.to_string()),
        is_general: root_id == FORUM_GENERAL_TOPIC_ID,
        is_pinned: topic.pinned,
        is_closed: topic.closed,
        muted: match topic.notify.mute_until {
            Some(until) => until > now,
            None => session.history(data_peer).is_some_and(|h| h.muted),
        },
        unread_count: topic.unread_count.unwrap_or(0).max(0) as u32,
        unread_mentions: topic.unread_mentions_count.max(0) as u32,
        last_sender,
        last_preview,
        last_date_unix,
        draft_preview,
    }
}

fn rebuild_forum_topics_from_session(
    session: &Session,
    peer_id: PeerId,
    now: i32,
) -> (Vec<ForumTopic>, Vec<MsgId>, Vec<MsgId>) {
    let Some(forum) = session.forum(to_data_peer(peer_id)) else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let mut topics = Vec::with_capacity(forum.topics.len());
    let mut hidden = Vec::new();
    for topic in forum.topics.values() {
        let ui = forum_topic_from_data(session, peer_id, topic, now);
        if topic.hidden {
            hidden.push(ui.root_id);
        }
        topics.push(ui);
    }
    let pinned: Vec<MsgId> = forum
        .pinned_order
        .iter()
        .copied()
        .map(from_data_msg)
        .collect();
    (topics, hidden, pinned)
}

fn rebuild_saved_sublists_from_session(session: &Session) -> (Vec<SavedSublist>, Vec<PeerId>) {
    let saved = session.saved_messages();
    let mut sublists = Vec::with_capacity(saved.sublists.len());
    for sub in saved.sublists.values() {
        sublists.push(saved_sublist_from_data(session, sub));
    }
    let pinned: Vec<PeerId> = saved
        .pinned_order
        .iter()
        .copied()
        .map(from_data_peer)
        .collect();
    (sublists, pinned)
}

fn saved_sublist_from_data(session: &Session, sub: &tg_data::SavedSublistData) -> SavedSublist {
    let self_data_peer = session.self_peer_id();
    {
        let sub_data_peer = sub.peer_id;
        let sub_peer = from_data_peer(sub_data_peer);
        let is_my_notes = sub_peer == from_data_peer(self_data_peer);
        let title = if is_my_notes {
            "My Notes".to_owned()
        } else {
            peer_display_title(session, sub_data_peer)
        };
        let color_idx = session.peer(sub_data_peer).map_or_else(
            || tg_data::decide_color_index(sub_data_peer),
            |p| p.common().color_index,
        );
        let (last_preview, last_date_unix) = sub
            .top_message_id
            .and_then(|top_id| session.message(DataFullMsgId::new(self_data_peer, top_id)))
            .map(|m| {
                let hm = message_to_history_message(session, m);
                (hm.preview_snippet(), hm.date_unix)
            })
            .unwrap_or_else(|| (String::new(), sub.last_message_date));
        SavedSublist {
            sublist_peer_id: sub_peer,
            initials: initials_from_name(&title),
            title,
            avatar_rgb: avatar_rgb_for_color_index(color_idx),
            is_my_notes,
            is_pinned: sub.pinned,
            message_count: 0,
            last_preview,
            last_date_unix,
        }
    }
}

fn sort_scheduled_messages(msgs: &mut [HistoryMessage]) {
    msgs.sort_by_key(|m| {
        let date = m.extra.scheduled_date.unwrap_or(m.date_unix);
        // Local ids are negative, but what is still being sent comes last.
        (date, m.id.is_local(), m.id.0)
    });
}

fn upsert_scheduled_message(
    state: &mut LiveHistorySectionsState,
    peer_id: PeerId,
    msg: HistoryMessage,
) {
    let list = state.scheduled_messages.entry(peer_id).or_default();
    if let Some(existing) = list.iter_mut().find(|m| m.id == msg.id) {
        *existing = msg;
    } else {
        list.push(msg);
    }
    sort_scheduled_messages(list);
}

/// Shows `msg` as the last one of its topic, unless an older one was edited. Returns whether the
/// list changed.
fn last_message_of_topic(
    state: &mut LiveHistorySectionsState,
    peer_id: PeerId,
    topic_root_id: MsgId,
    msg: &HistoryMessage,
) -> bool {
    let Some(list) = state.forum_topics.get_mut(&peer_id) else {
        return false;
    };
    let topic = list.iter_mut().find(|t| t.root_id == topic_root_id);
    let Some(topic) = topic.filter(|t| msg.date_unix >= t.last_date_unix) else {
        return false;
    };
    // A service message names who did it in its text; the session says it when it has it.
    if !msg.is_service() {
        topic.last_sender = msg.sender_name.clone();
        topic.last_preview = msg.preview_snippet();
    }
    topic.last_date_unix = msg.date_unix;
    let order = state.forum_pinned_order.get(&peer_id);
    sort_forum_topics(list, order.map(Vec::as_slice));
    true
}

fn upsert_topic_message(
    state: &mut LiveHistorySectionsState,
    peer_id: PeerId,
    topic_root_id: MsgId,
    msg: HistoryMessage,
) {
    last_message_of_topic(state, peer_id, topic_root_id, &msg);
    let list = state
        .topic_messages
        .entry((peer_id, topic_root_id))
        .or_default();
    upsert_ordered_message(list, msg);
}

fn upsert_ordered_message(list: &mut Vec<HistoryMessage>, msg: HistoryMessage) {
    if let Some(existing) = list.iter_mut().find(|m| m.id == msg.id) {
        *existing = msg;
    } else {
        list.push(msg);
    }
    list.sort_by_key(|m| m.id.0);
}

// =============================================================================
// Admin log TL conversion helpers
// =============================================================================

fn admin_log_flags_to_tl(flags: AdminLogFilterFlags) -> tl_enums::ChannelAdminLogEventsFilter {
    tl_enums::ChannelAdminLogEventsFilter::ChannelAdminLogEventsFilter(
        tl_types::ChannelAdminLogEventsFilter {
            join: flags.contains(AdminLogFilterFlags::JOIN),
            leave: flags.contains(AdminLogFilterFlags::LEAVE),
            invite: flags.contains(AdminLogFilterFlags::INVITE),
            ban: flags.contains(AdminLogFilterFlags::BAN),
            unban: flags.contains(AdminLogFilterFlags::UNBAN),
            kick: flags.contains(AdminLogFilterFlags::KICK),
            unkick: flags.contains(AdminLogFilterFlags::UNKICK),
            promote: flags.contains(AdminLogFilterFlags::PROMOTE),
            demote: flags.contains(AdminLogFilterFlags::DEMOTE),
            info: flags.contains(AdminLogFilterFlags::INFO),
            settings: flags.contains(AdminLogFilterFlags::SETTINGS),
            pinned: flags.contains(AdminLogFilterFlags::PINNED),
            edit: flags.contains(AdminLogFilterFlags::EDIT),
            delete: flags.contains(AdminLogFilterFlags::DELETE),
            group_call: flags.contains(AdminLogFilterFlags::GROUP_CALL),
            invites: flags.contains(AdminLogFilterFlags::INVITES),
            send: false,
            forums: flags.contains(AdminLogFilterFlags::TOPICS),
            sub_extend: flags.contains(AdminLogFilterFlags::SUB_EXTEND),
            edit_rank: flags.contains(AdminLogFilterFlags::EDIT_RANK),
        },
    )
}

fn channel_participant_to_admin(
    session: &Session,
    participant: &tl_enums::ChannelParticipant,
) -> Option<AdminLogAdmin> {
    let (uid, role) = match participant {
        tl_enums::ChannelParticipant::Creator(c) => (
            DataUserId::from_tl(c.user_id),
            c.rank
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("Owner")
                .to_owned(),
        ),
        tl_enums::ChannelParticipant::Admin(a) => (
            DataUserId::from_tl(a.user_id),
            a.rank
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("Admin")
                .to_owned(),
        ),
        tl_enums::ChannelParticipant::ChannelParticipant(p) => (
            DataUserId::from_tl(p.user_id),
            p.rank
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("Admin")
                .to_owned(),
        ),
        tl_enums::ChannelParticipant::Self_(p) => (
            DataUserId::from_tl(p.user_id),
            p.rank
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("Admin")
                .to_owned(),
        ),
        _ => return None,
    };
    let dpid = DataPeerId::from_user(uid);
    Some(AdminLogAdmin {
        peer_id: from_data_peer(dpid),
        name: peer_real_name(session, dpid),
        role,
    })
}

fn tl_message_text_preview(session: &Session, msg: &tl_enums::Message) -> Option<String> {
    match msg {
        tl_enums::Message::Message(m) => {
            // `PrepareLogMessage` takes the restriction off: who runs the group sees what was
            // written.
            if m.message.is_empty() {
                message_from_tl(msg, session.self_user_id())
                    .map(|dm| message_to_history_message(session, &dm.as_sent()).preview_snippet())
            } else {
                Some(m.message.clone())
            }
        }
        tl_enums::Message::Service(_) => message_from_tl(msg, session.self_user_id())
            .map(|dm| crate::preview_text::message_preview_text(session, &dm)),
        tl_enums::Message::Empty(_) => None,
    }
}

fn tl_topic_title(topic: &tl_enums::ForumTopic) -> String {
    match topic {
        tl_enums::ForumTopic::ForumTopic(t) => t.title.clone(),
        tl_enums::ForumTopic::Deleted(d) => format!("Topic #{}", d.id),
    }
}

fn tl_participant_peer_name(session: &Session, p: &tl_enums::ChannelParticipant) -> String {
    match p {
        tl_enums::ChannelParticipant::ChannelParticipant(x) => peer_real_name(
            session,
            DataPeerId::from_user(DataUserId::from_tl(x.user_id)),
        ),
        tl_enums::ChannelParticipant::Self_(x) => peer_real_name(
            session,
            DataPeerId::from_user(DataUserId::from_tl(x.user_id)),
        ),
        tl_enums::ChannelParticipant::Creator(x) => peer_real_name(
            session,
            DataPeerId::from_user(DataUserId::from_tl(x.user_id)),
        ),
        tl_enums::ChannelParticipant::Admin(x) => peer_real_name(
            session,
            DataPeerId::from_user(DataUserId::from_tl(x.user_id)),
        ),
        tl_enums::ChannelParticipant::Banned(x) => {
            peer_real_name(session, peer_id_from_tl(&x.peer))
        }
        tl_enums::ChannelParticipant::Left(x) => peer_real_name(session, peer_id_from_tl(&x.peer)),
    }
}

fn tl_invite_link(invite: &tl_enums::ExportedChatInvite) -> String {
    match invite {
        tl_enums::ExportedChatInvite::ChatInviteExported(i) => i.link.clone(),
        tl_enums::ExportedChatInvite::ChatInvitePublicJoinRequests => {
            "Public join requests".to_owned()
        }
    }
}

fn admin_log_event_from_tl(
    session: &Session,
    event: &tl_enums::ChannelAdminLogEvent,
) -> AdminLogEntry {
    let tl_enums::ChannelAdminLogEvent::ChannelAdminLogEvent(ev) = event;
    let actor_data_peer = DataPeerId::from_user(DataUserId::from_tl(ev.user_id));
    let actor_id = from_data_peer(actor_data_peer);
    let actor_name = peer_real_name(session, actor_data_peer);

    use tl_enums::ChannelAdminLogEventAction as A;
    let (flag, summary, before_text, after_text) = match &ev.action {
        A::ChangeTitle(a) => (
            AdminLogFilterFlags::INFO,
            "Changed group/channel title".to_owned(),
            Some(a.prev_value.clone()),
            Some(a.new_value.clone()),
        ),
        A::ChangeAbout(a) => (
            AdminLogFilterFlags::INFO,
            "Changed description".to_owned(),
            (!a.prev_value.is_empty()).then(|| a.prev_value.clone()),
            (!a.new_value.is_empty()).then(|| a.new_value.clone()),
        ),
        A::ChangeUsername(a) => (
            AdminLogFilterFlags::INFO,
            "Changed username".to_owned(),
            (!a.prev_value.is_empty()).then(|| format!("@{}", a.prev_value)),
            (!a.new_value.is_empty()).then(|| format!("@{}", a.new_value)),
        ),
        A::ChangeUsernames(a) => (
            AdminLogFilterFlags::INFO,
            "Updated usernames".to_owned(),
            (!a.prev_value.is_empty()).then(|| a.prev_value.join(", ")),
            (!a.new_value.is_empty()).then(|| a.new_value.join(", ")),
        ),
        A::ChangePhoto(_) => (
            AdminLogFilterFlags::INFO,
            "Changed group/channel photo".to_owned(),
            None,
            None,
        ),
        A::ToggleInvites(a) => (
            AdminLogFilterFlags::SETTINGS,
            if a.new_value {
                "Enabled member invitations".to_owned()
            } else {
                "Disabled member invitations".to_owned()
            },
            None,
            None,
        ),
        A::ToggleSignatures(a) => (
            AdminLogFilterFlags::SETTINGS,
            if a.new_value {
                "Enabled post signatures".to_owned()
            } else {
                "Disabled post signatures".to_owned()
            },
            None,
            None,
        ),
        A::ToggleSignatureProfiles(a) => (
            AdminLogFilterFlags::SETTINGS,
            if a.new_value {
                "Enabled author profiles on signatures".to_owned()
            } else {
                "Disabled author profiles on signatures".to_owned()
            },
            None,
            None,
        ),
        A::UpdatePinned(a) => (
            AdminLogFilterFlags::PINNED,
            "Updated pinned message".to_owned(),
            None,
            tl_message_text_preview(session, &a.message),
        ),
        A::EditMessage(a) => (
            AdminLogFilterFlags::EDIT,
            "Edited a message".to_owned(),
            tl_message_text_preview(session, &a.prev_message),
            tl_message_text_preview(session, &a.new_message),
        ),
        A::DeleteMessage(a) => (
            AdminLogFilterFlags::DELETE,
            "Deleted a message".to_owned(),
            tl_message_text_preview(session, &a.message),
            None,
        ),
        A::ParticipantJoin => (
            AdminLogFilterFlags::JOIN,
            "Joined the group/channel".to_owned(),
            None,
            None,
        ),
        A::ParticipantLeave => (
            AdminLogFilterFlags::LEAVE,
            "Left the group/channel".to_owned(),
            None,
            None,
        ),
        A::ParticipantInvite(a) => (
            AdminLogFilterFlags::INVITE,
            format!(
                "Invited {}",
                tl_participant_peer_name(session, &a.participant)
            ),
            None,
            None,
        ),
        A::ParticipantToggleBan(a) => {
            let target = tl_participant_peer_name(session, &a.new_participant);
            let is_banned = matches!(a.new_participant, tl_enums::ChannelParticipant::Banned(_));
            (
                if is_banned {
                    AdminLogFilterFlags::BAN
                } else {
                    AdminLogFilterFlags::UNBAN
                },
                if is_banned {
                    format!("Restricted/banned {target}")
                } else {
                    format!("Unbanned {target}")
                },
                None,
                None,
            )
        }
        A::ParticipantToggleAdmin(a) => {
            let target = tl_participant_peer_name(session, &a.new_participant);
            let promoted = matches!(
                a.new_participant,
                tl_enums::ChannelParticipant::Admin(_) | tl_enums::ChannelParticipant::Creator(_)
            );
            (
                if promoted {
                    AdminLogFilterFlags::PROMOTE
                } else {
                    AdminLogFilterFlags::DEMOTE
                },
                if promoted {
                    format!("Updated admin rights for {target}")
                } else {
                    format!("Removed admin rights from {target}")
                },
                None,
                None,
            )
        }
        A::ToggleSlowMode(a) => (
            AdminLogFilterFlags::SETTINGS,
            "Changed Slow Mode interval".to_owned(),
            Some(format!("{}s", a.prev_value)),
            Some(format!("{}s", a.new_value)),
        ),
        A::ChangeHistoryTTL(a) => (
            AdminLogFilterFlags::SETTINGS,
            "Changed auto-delete timer".to_owned(),
            Some(format!("{}s", a.prev_value)),
            Some(format!("{}s", a.new_value)),
        ),
        A::TogglePreHistoryHidden(a) => (
            AdminLogFilterFlags::SETTINGS,
            if a.new_value {
                "Hid chat history for new members".to_owned()
            } else {
                "Made chat history visible for new members".to_owned()
            },
            None,
            None,
        ),
        A::ToggleNoForwards(a) => (
            AdminLogFilterFlags::SETTINGS,
            if a.new_value {
                "Enabled content protection (no forwards)".to_owned()
            } else {
                "Disabled content protection".to_owned()
            },
            None,
            None,
        ),
        A::DefaultBannedRights(_) => (
            AdminLogFilterFlags::SETTINGS,
            "Updated default member permissions".to_owned(),
            None,
            None,
        ),
        A::StopPoll(a) => (
            AdminLogFilterFlags::EDIT,
            "Stopped a poll".to_owned(),
            tl_message_text_preview(session, &a.message),
            None,
        ),
        A::ChangeLinkedChat(a) => (
            AdminLogFilterFlags::SETTINGS,
            "Changed linked discussion chat".to_owned(),
            (a.prev_value != 0).then(|| a.prev_value.to_string()),
            (a.new_value != 0).then(|| a.new_value.to_string()),
        ),
        A::StartGroupCall(_) => (
            AdminLogFilterFlags::GROUP_CALL,
            "Started a video chat".to_owned(),
            None,
            None,
        ),
        A::DiscardGroupCall(_) => (
            AdminLogFilterFlags::GROUP_CALL,
            "Ended a video chat".to_owned(),
            None,
            None,
        ),
        A::ParticipantMute(_) => (
            AdminLogFilterFlags::GROUP_CALL,
            "Muted a video chat participant".to_owned(),
            None,
            None,
        ),
        A::ParticipantUnmute(_) => (
            AdminLogFilterFlags::GROUP_CALL,
            "Unmuted a video chat participant".to_owned(),
            None,
            None,
        ),
        A::ToggleGroupCallSetting(a) => (
            AdminLogFilterFlags::GROUP_CALL,
            if a.join_muted {
                "Set video chat participants to join muted".to_owned()
            } else {
                "Allowed video chat participants to speak on join".to_owned()
            },
            None,
            None,
        ),
        A::ParticipantVolume(_) => (
            AdminLogFilterFlags::GROUP_CALL,
            "Adjusted a video chat participant's volume".to_owned(),
            None,
            None,
        ),
        A::ParticipantJoinByInvite(a) => (
            AdminLogFilterFlags::JOIN,
            "Joined via invite link".to_owned(),
            None,
            Some(tl_invite_link(&a.invite)),
        ),
        A::ParticipantJoinByRequest(a) => (
            AdminLogFilterFlags::JOIN,
            format!(
                "Joined via request (approved by {})",
                peer_real_name(
                    session,
                    DataPeerId::from_user(DataUserId::from_tl(a.approved_by))
                )
            ),
            None,
            Some(tl_invite_link(&a.invite)),
        ),
        A::ExportedInviteDelete(a) => (
            AdminLogFilterFlags::INVITES,
            "Deleted invite link".to_owned(),
            Some(tl_invite_link(&a.invite)),
            None,
        ),
        A::ExportedInviteRevoke(a) => (
            AdminLogFilterFlags::INVITES,
            "Revoked invite link".to_owned(),
            Some(tl_invite_link(&a.invite)),
            None,
        ),
        A::ExportedInviteEdit(a) => (
            AdminLogFilterFlags::INVITES,
            "Edited invite link".to_owned(),
            Some(tl_invite_link(&a.prev_invite)),
            Some(tl_invite_link(&a.new_invite)),
        ),
        A::ToggleForum(a) => (
            AdminLogFilterFlags::TOPICS,
            if a.new_value {
                "Enabled forum topics".to_owned()
            } else {
                "Disabled forum topics".to_owned()
            },
            None,
            None,
        ),
        A::CreateTopic(a) => (
            AdminLogFilterFlags::TOPICS,
            format!("Created forum topic \"{}\"", tl_topic_title(&a.topic)),
            None,
            None,
        ),
        A::EditTopic(a) => (
            AdminLogFilterFlags::TOPICS,
            format!("Edited forum topic \"{}\"", tl_topic_title(&a.new_topic)),
            Some(tl_topic_title(&a.prev_topic)),
            Some(tl_topic_title(&a.new_topic)),
        ),
        A::DeleteTopic(a) => (
            AdminLogFilterFlags::TOPICS,
            format!("Deleted forum topic \"{}\"", tl_topic_title(&a.topic)),
            Some(tl_topic_title(&a.topic)),
            None,
        ),
        A::PinTopic(a) => (
            AdminLogFilterFlags::TOPICS,
            match (&a.prev_topic, &a.new_topic) {
                (_, Some(nt)) => format!("Pinned forum topic \"{}\"", tl_topic_title(nt)),
                (Some(pt), None) => format!("Unpinned forum topic \"{}\"", tl_topic_title(pt)),
                (None, None) => "Updated pinned forum topic".to_owned(),
            },
            a.prev_topic.as_ref().map(tl_topic_title),
            a.new_topic.as_ref().map(tl_topic_title),
        ),
        A::ParticipantSubExtend(a) => (
            AdminLogFilterFlags::SUB_EXTEND,
            format!(
                "Extended subscription for {}",
                tl_participant_peer_name(session, &a.new_participant)
            ),
            None,
            None,
        ),
        A::ParticipantEditRank(a) => (
            AdminLogFilterFlags::EDIT_RANK,
            format!(
                "Edited rank for {}",
                peer_real_name(
                    session,
                    DataPeerId::from_user(DataUserId::from_tl(a.user_id))
                )
            ),
            (!a.prev_rank.is_empty()).then(|| a.prev_rank.clone()),
            (!a.new_rank.is_empty()).then(|| a.new_rank.clone()),
        ),
        A::SendMessage(a) => (
            AdminLogFilterFlags::INFO,
            "Sent a message".to_owned(),
            None,
            tl_message_text_preview(session, &a.message),
        ),
        A::ChangeStickerSet(_)
        | A::ChangeEmojiStickerSet(_)
        | A::ChangeLocation(_)
        | A::ChangeAvailableReactions(_)
        | A::ToggleAntiSpam(_)
        | A::ChangePeerColor(_)
        | A::ChangeProfilePeerColor(_)
        | A::ChangeWallpaper(_)
        | A::ChangeEmojiStatus(_)
        | A::ToggleAutotranslation(_) => (
            AdminLogFilterFlags::SETTINGS,
            "Updated group/channel settings".to_owned(),
            None,
            None,
        ),
    };

    AdminLogEntry {
        id: ev.id as u64,
        date_unix: ev.date,
        actor_id,
        actor_name,
        flag,
        summary,
        before_text,
        after_text,
    }
}

/// The silence and the time a poll was made with are those of its message.
pub(crate) fn with_poll_terms(action: &SendAction, request: &CreatePollRequest) -> SendAction {
    let schedule_date = action.schedule_date.or(request.schedule_date);
    SendAction {
        silent: action.silent || request.silent,
        schedule_date,
        ..action.clone()
    }
}

/// A draft as the session and the drafts file have it.
pub(crate) fn draft_to_data(
    session: &Session,
    peer: DataPeerId,
    d: &RichThreadDraft,
    top_msg_id: Option<MsgId>,
    maybe_sent: bool,
) -> Draft {
    let quote_data = d.reply_quote.as_ref().map(|q| {
        ui_text_to_data_text(&tg_text::TextWithEntities {
            text: q.text.clone(),
            entities: q.entities.clone(),
        })
    });
    let answers = d.reply_to.is_some() || top_msg_id.is_some();
    let target = d
        .reply_to
        .map(|id| crate::old_part::reply_target(session, peer, to_data_msg(id)));
    Draft {
        date: now_unix_i32(),
        text: ui_text_to_data_text(&d.text),
        reply: answers.then(|| ReplyInfo {
            reply_to_msg_id: target.map(|(_, id)| id),
            reply_to_peer_id: target.and_then(|(other, _)| other),
            top_msg_id: top_msg_id.map(to_data_msg),
            quote_text: quote_data,
            quote_offset: d.reply_quote.as_ref().map(|q| q.offset_utf16),
            ..ReplyInfo::default()
        }),
        webpage: match d.page.clone().filter(|_| !d.no_webpage) {
            Some(page) => WebPageDraft {
                url: page.url,
                force_large_media: page.large == Some(true),
                force_small_media: page.large == Some(false),
                invert: page.above,
                manual: page.manual,
                ..WebPageDraft::default()
            },
            None => WebPageDraft {
                removed: d.no_webpage,
                ..WebPageDraft::default()
            },
        },
        suggest: d
            .suggest
            .as_ref()
            .map(crate::convert::draft_suggest_from_ui),
        maybe_sent,
        ..Draft::default()
    }
}

fn draft_page(page: &WebPageDraft) -> Option<DraftPage> {
    let large = match (page.force_large_media, page.force_small_media) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    };
    (!page.removed && !page.url.is_empty()).then(|| DraftPage {
        url: page.url.clone(),
        large,
        above: page.invert,
        manual: page.manual,
    })
}

/// The page somebody chose for `draft`; one that came by itself is no difference.
fn chosen_page(draft: &RichThreadDraft) -> Option<&DraftPage> {
    draft.page.as_ref().filter(|page| page.manual)
}

/// The other way round.
pub(crate) fn draft_from_data(session: &Session, peer: DataPeerId, d: &Draft) -> RichThreadDraft {
    let reply = d.reply.as_ref();
    RichThreadDraft {
        text: data_text_to_ui_text(&d.text),
        reply_to: reply.and_then(|r| crate::old_part::answered_in_view(session, peer, r)),
        reply_quote: reply.and_then(|r| {
            let quote = data_text_to_ui_text(r.quote_text.as_ref()?);
            Some(ReplyQuote {
                text: quote.text,
                entities: quote.entities,
                offset_utf16: r.quote_offset.unwrap_or(0),
            })
        }),
        no_webpage: d.webpage.removed,
        page: draft_page(&d.webpage),
        suggest: d.suggest.as_ref().map(crate::convert::draft_suggest_to_ui),
    }
}
