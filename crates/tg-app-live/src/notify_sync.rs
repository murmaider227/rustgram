//! Keeps the notification system's mute view of a live account current (TGB-2969).
//!
//! tdesktop reads `Data::NotifySettings` directly when it decides whether to notify
//! (`Window::Notifications::System::computeSkipState`). Rustgram's notification system keeps its
//! own [`NotifySettingsStore`] per account instead, so this module provides:
//! - a version that moves whenever any notification setting of the account changes (dialog
//!   pages, `updateNotifySettings`, per-type defaults, local edits), so the store is re-synced
//!   right before queued notifications are evaluated;
//! - the lazy load of the three per-type defaults (`account.getNotifySettings` for users, groups
//!   and channels), which tdesktop requests from `NotifySettings::request(peer)` the first time a
//!   notification needs them. Until they arrive, notifications wait (`SkipState::Unknown`);
//! - the load of the own settings (`account.getNotifySettings`) of the chat of a new message, of
//!   its topic and of the author of a message that mentions the user in a group or channel, when
//!   those settings were never received (TGB-2980). `System::computeSkipState` calls
//!   `NotifySettings::request` for them and answers `SkipState::Unknown` until they arrive; here
//!   they are marked unknown in the store for as long as the request runs. A request the server
//!   refuses leaves the per-type default, so a notification is never held for ever; one that does
//!   not get through is made again.
//! - the files of uploaded sounds: they are loaded when some setting names them
//!   (`NotifySettings::cacheSound`), so that they are here when a notification plays one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tg_api::RpcClient;
use tg_api::account::default_notify_scope_to_tl;
use tg_api::convert::peer_notify_settings_from_tl;
use tg_app_core::notifications::settings::NotifySettingsStore;
use tg_data::{
    DefaultNotifyScope, Message, MsgId as DataMsgId, PeerId as DataPeerId, PeerNotifySettings,
    Session,
};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tracing::debug;

use crate::bridge::LiveBridgeState;
use crate::convert::now_unix_i32;
use crate::session::LiveSession;

/// Time limit of one `account.getNotifySettings` request.
const DEFAULTS_RPC_TIMEOUT: Duration = Duration::from_secs(10);

/// Delay before a failed defaults load is tried again.
const DEFAULTS_RETRY_DELAY: Duration = Duration::from_secs(30);

/// State of the per-type defaults load.
#[derive(Debug, Default)]
pub(crate) struct NotifyDefaultsLoad {
    in_flight: bool,
    loaded: bool,
    retry_at: Option<Instant>,
}

impl NotifyDefaultsLoad {
    /// Claims the next load attempt, if one is due.
    fn try_start(&mut self, now: Instant) -> bool {
        if self.loaded || self.in_flight || self.retry_at.is_some_and(|at| now < at) {
            return false;
        }
        self.in_flight = true;
        true
    }

    fn finish(&mut self, all_loaded: bool, now: Instant) {
        self.in_flight = false;
        self.loaded = all_loaded;
        self.retry_at = (!all_loaded).then(|| now + DEFAULTS_RETRY_DELAY);
    }
}

/// Version of every notification setting of the account: local edits (the session cache
/// counter) plus server-side changes seen on the change stream (the bridge counter). Both only
/// grow, so their sum moves whenever either does.
pub(crate) fn notify_settings_epoch(live: &LiveSession) -> u64 {
    let local = live
        .cache
        .lock()
        .map(|c| c.notify_settings_version)
        .unwrap_or(0);
    local.wrapping_add(live.bridge_state().notify_settings_generation())
}

/// Starts loading the per-type defaults in the background once the session is ready, unless
/// they are loaded, loading, or waiting for a retry (`NotifySettings::request(DefaultNotify)`).
pub(crate) fn request_notify_defaults(live: &LiveSession) {
    if !live.runtime().is_ready() {
        return;
    }
    let start = live
        .cache
        .lock()
        .is_ok_and(|mut c| c.notify_defaults_load.try_start(Instant::now()));
    if !start {
        return;
    }
    let rpc = live.runtime().rpc().clone();
    let session = Arc::clone(live.runtime().session());
    let cache = Arc::clone(&live.cache);
    let bridge = Arc::clone(live.bridge_state());
    live.runtime().tokio_handle().spawn(async move {
        let mut all_loaded = true;
        for scope in DefaultNotifyScope::ALL {
            if session.read().await.notify_default(scope).is_some() {
                continue;
            }
            let req = tl_fns::account::GetNotifySettings {
                peer: default_notify_scope_to_tl(scope),
            };
            match tokio::time::timeout(DEFAULTS_RPC_TIMEOUT, rpc.invoke(&req)).await {
                Ok(Ok(settings)) => {
                    let data = peer_notify_settings_from_tl(&settings);
                    session
                        .write()
                        .await
                        .set_notify_default(scope, Some(data), now_unix_i32());
                }
                Ok(Err(err)) => {
                    debug!(?scope, error = %err, "account.getNotifySettings (default) failed");
                    all_loaded = false;
                }
                Err(_) => {
                    debug!(?scope, "account.getNotifySettings (default) timed out");
                    all_loaded = false;
                }
            }
        }
        if let Ok(mut c) = cache.lock() {
            c.notify_defaults_load.finish(all_loaded, Instant::now());
        }
        bridge.notify_ui();
    });
}

/// Peers whose own notification settings are being loaded for a waiting notification.
pub(crate) type PeerSettingsRequests = SettingsRequests<DataPeerId>;

/// A topic: its group and its first message.
type TopicKey = (DataPeerId, DataMsgId);

/// The same for topics that are not loaded, with the settings the server sent.
#[derive(Debug, Default)]
pub(crate) struct TopicSettingsRequests {
    pub(crate) requests: SettingsRequests<TopicKey>,
    pub(crate) answers: BTreeMap<TopicKey, PeerNotifySettings>,
}

/// Whose settings are asked for.
#[derive(Debug)]
pub(crate) struct SettingsRequests<K> {
    /// Asked for by the change stream, not requested yet.
    wanted: BTreeSet<K>,
    in_flight: BTreeSet<K>,
    /// Requests that are over, answered or failed. The store marked these peers unknown while
    /// it waited, so it must be given their settings again even when they are the defaults.
    finished: BTreeSet<K>,
}

impl<K> Default for SettingsRequests<K> {
    fn default() -> Self {
        Self {
            wanted: BTreeSet::new(),
            in_flight: BTreeSet::new(),
            finished: BTreeSet::new(),
        }
    }
}

impl<K: Copy + Ord> SettingsRequests<K> {
    /// Notes that `peer`'s settings are needed. `false` when they are already asked for.
    fn want(&mut self, peer: K) -> bool {
        !self.in_flight.contains(&peer) && self.wanted.insert(peer)
    }

    fn start_wanted(&mut self) -> Vec<K> {
        let wanted = std::mem::take(&mut self.wanted);
        self.in_flight.extend(wanted.iter().copied());
        wanted.into_iter().collect()
    }

    fn finish(&mut self, peer: K) {
        self.in_flight.remove(&peer);
        self.finished.insert(peer);
    }

    /// Peers whose request is over; see the field.
    pub(crate) fn finished(&self) -> impl Iterator<Item = K> + '_ {
        self.finished.iter().copied()
    }

    /// Peers whose settings are not here yet: the notification system must wait for them.
    pub(crate) fn awaiting(&self) -> impl Iterator<Item = K> + '_ {
        self.wanted.iter().chain(&self.in_flight).copied()
    }
}

/// Called for a new message that may notify: asks for the settings that decide about it and were
/// never received (`NotifySettings::request(thread)` and `request(notifyBy)`): those of the chat,
/// of the topic and of its special notification peer (`HistoryItem::specialNotificationPeer`, the
/// author of a mention outside private chats).
pub(crate) fn want_settings_of(session: &Session, msg: &Message, state: &LiveBridgeState) {
    let chat = msg.peer_id;
    let author = msg
        .from_id
        .filter(|&author| msg.mentions_me() && !chat.is_user() && author != chat);
    let mut added = false;
    if chat != session.self_peer_id()
        && let Ok(mut requests) = state.notify_peer_requests.lock()
    {
        for peer in [Some(chat), author].into_iter().flatten() {
            if session.peer(peer).is_some() && !session.peer_notify_known(peer) {
                added |= requests.want(peer);
            }
        }
    }
    if let Some(root) = crate::convert::notification_topic(session, msg)
        && session.forum_topic(chat, root).is_none()
        && let Ok(mut topics) = state.notify_topic_requests.lock()
        && !topics.answers.contains_key(&(chat, root))
    {
        added |= topics.requests.want((chat, root));
    }
    if added {
        // The store marks them unknown before the message is judged.
        state.bump_notify_settings();
    }
}

/// The same for who reacted or voted: only their own settings decide (`reactionOrVoteSender`).
pub(crate) fn want_settings_of_sender(
    session: &Session,
    sender: DataPeerId,
    state: &LiveBridgeState,
) {
    if session.peer(sender).is_none() || session.peer_notify_known(sender) {
        return;
    }
    let requests = state.notify_peer_requests.lock();
    if requests.is_ok_and(|mut requests| requests.want(sender)) {
        state.bump_notify_settings();
    }
}

/// The settings of a topic were changed on another device. One that is not loaded is known here by
/// the answer to an earlier question only, which is old now.
pub(crate) fn topic_settings_changed(
    state: &LiveBridgeState,
    peer: &tl_enums::NotifyPeer,
    settings: &tl_enums::PeerNotifySettings,
) {
    let tl_enums::NotifyPeer::NotifyForumTopic(topic) = peer else {
        return;
    };
    let key = (
        tg_api::convert::peer_id_from_tl(&topic.peer),
        DataMsgId(i64::from(topic.top_msg_id)),
    );
    if let Ok(mut topics) = state.notify_topic_requests.lock()
        && let Some(known) = topics.answers.get_mut(&key)
    {
        *known = peer_notify_settings_from_tl(settings);
        state.bump_notify_settings();
    }
}

/// Asks until the server answers: a lost connection or a flood wait must not let a muted chat
/// through. `None`: the server refused, the default for that kind of chat holds.
async fn ask_settings<C: RpcClient>(
    rpc: &C,
    request: &tl_fns::account::GetNotifySettings,
) -> Option<PeerNotifySettings> {
    let mut wait = Duration::from_secs(1);
    loop {
        let error: tg_api::InvocationError = match rpc.invoke(request).await {
            Ok(settings) => return Some(peer_notify_settings_from_tl(&settings)),
            Err(error) => error.into(),
        };
        debug!(%error, "account.getNotifySettings failed");
        match &error {
            tg_api::InvocationError::Rpc(error) if error.is_flood_error() => {
                let asked_for = u64::from(error.flood_wait_seconds().unwrap_or(0));
                wait = wait.max(Duration::from_secs(asked_for));
            }
            tg_api::InvocationError::Transport(_) => {}
            _ => return None,
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(DEFAULTS_RETRY_DELAY);
    }
}

/// Sends `account.getNotifySettings` for everything asked for since the last call.
pub(crate) fn request_wanted_peer_settings(live: &LiveSession) {
    if !live.runtime().is_ready() {
        return;
    }
    let bridge = live.bridge_state();
    let peers = bridge
        .notify_peer_requests
        .lock()
        .map(|mut requests| requests.start_wanted())
        .unwrap_or_default();
    let topics = bridge
        .notify_topic_requests
        .lock()
        .map(|mut topics| topics.requests.start_wanted())
        .unwrap_or_default();
    let wanted = peers.into_iter().map(|peer| (peer, None));
    let wanted = wanted.chain(topics.into_iter().map(|(peer, root)| (peer, Some(root))));
    for (peer, root) in wanted {
        let rpc = live.runtime().rpc().clone();
        let session = Arc::clone(live.runtime().session());
        let bridge = Arc::clone(live.bridge_state());
        live.runtime().tokio_handle().spawn(async move {
            let input = tg_api::convert::input_peer_for(&*session.read().await, peer);
            let req = tl_fns::account::GetNotifySettings {
                peer: match root.and_then(DataMsgId::as_i32) {
                    None => tl_enums::InputNotifyPeer::InputNotifyPeer(tl_types::InputNotifyPeer {
                        peer: input,
                    }),
                    Some(top_msg_id) => tl_enums::InputNotifyPeer::InputNotifyForumTopic(
                        tl_types::InputNotifyForumTopic {
                            peer: input,
                            top_msg_id,
                        },
                    ),
                },
            };
            let answer = ask_settings(&rpc, &req).await;
            match root {
                None => {
                    if let Some(data) = answer {
                        let mut session = session.write().await;
                        session.set_peer_notify(peer, data, now_unix_i32());
                    }
                    if let Ok(mut requests) = bridge.notify_peer_requests.lock() {
                        requests.finish(peer);
                    }
                }
                Some(root) => {
                    if let Ok(mut topics) = bridge.notify_topic_requests.lock() {
                        topics.requests.finish((peer, root));
                        topics
                            .answers
                            .extend(answer.map(|data| ((peer, root), data)));
                    }
                }
            }
            // Settings equal to what was stored announce nothing; the waiting notification
            // must still be judged again.
            bridge.bump_notify_settings();
            bridge.notify_ui();
        });
    }
}

/// Applies `account.resetNotifySettings` locally: every per-type default back to "notify with
/// the default sound and previews", every chat and author exception removed.
pub(crate) fn reset_session_notify_settings(session: &mut Session) {
    let now = now_unix_i32();
    for scope in DefaultNotifyScope::ALL {
        let unmuted = PeerNotifySettings {
            mute_until: Some(0),
            show_previews: Some(true),
            sound: Some("default".to_owned()),
            ..PeerNotifySettings::default()
        };
        session.set_notify_default(scope, Some(unmuted), now);
    }
    let overridden: Vec<_> = session.peers_with_notify_settings().collect();
    for peer_id in overridden {
        session.set_peer_notify(peer_id, PeerNotifySettings::default(), now);
    }
}

/// Syncs `store` with the live account and makes sure the per-type defaults get loaded.
pub(crate) fn sync_store(live: &LiveSession, store: &mut NotifySettingsStore, now_unix: i64) {
    request_notify_defaults(live);
    crate::settings_sync::sync_notify_settings_store_live(live, store, now_unix);
    crate::notify_sounds::load(live, &store.ringtones());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_settings_are_wanted_once_and_awaited_until_the_request_finishes() {
        let peer = DataPeerId::from_user(tg_data::UserId(7));
        let mut requests = PeerSettingsRequests::default();
        assert!(requests.want(peer));
        assert!(!requests.want(peer), "asked for once");
        assert_eq!(requests.awaiting().collect::<Vec<_>>(), [peer]);
        assert_eq!(requests.start_wanted(), [peer]);
        assert!(requests.start_wanted().is_empty());
        assert!(!requests.want(peer), "not asked again while in flight");
        assert_eq!(requests.awaiting().collect::<Vec<_>>(), [peer]);
        requests.finish(peer);
        assert_eq!(requests.awaiting().count(), 0);
        assert_eq!(requests.finished().collect::<Vec<_>>(), [peer]);
    }

    #[test]
    fn defaults_load_retries_after_failure_and_stops_once_loaded() {
        let t0 = Instant::now();
        let mut load = NotifyDefaultsLoad::default();
        assert!(load.try_start(t0));
        assert!(!load.try_start(t0), "one request at a time");
        load.finish(false, t0);
        assert!(!load.try_start(t0 + Duration::from_secs(1)));
        assert!(load.try_start(t0 + DEFAULTS_RETRY_DELAY));
        load.finish(true, t0 + DEFAULTS_RETRY_DELAY);
        assert!(!load.try_start(t0 + DEFAULTS_RETRY_DELAY * 10));
    }
}
