//! View-once and timed media of the live session.
//!
//! Port of `ApiWrap::markContentsRead` (`apiwrap.cpp`) for self-destructing media,
//! `HistoryItem::clearMediaAsExpired` (`history/history_item.cpp`) and the self-destruct timer
//! of `Data::Session` (`data/data_session.cpp`, `checkSelfDestructItems`).

use std::sync::Arc;
use std::time::Duration;

use tg_api::RpcClient;
use tg_api::convert::input_channel_for;
use tg_app_core::media::backend::DisappearingMedia;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_data::{FullMsgId, MessageFlags, MessageMedia};
use tg_session::SessionRuntime;
use tg_tl::enums as tl_enums;
use tracing::warn;

use crate::ErasedRpcClient;
use crate::bridge::LiveBridgeState;
use crate::convert::{now_unix_i32, to_data_msg, to_data_peer};
use crate::media::{MEDIA_RPC_TIMEOUT, with_rpc_timeout};
use crate::media_cache::LiveMediaCache;
use crate::session::LiveSession;

fn full_id(peer_id: PeerId, msg_id: MsgId) -> FullMsgId {
    FullMsgId::new(to_data_peer(peer_id), to_data_msg(msg_id))
}

/// Reports the contents of `id` as read: `channels.readMessageContents` in a channel, else
/// `messages.readMessageContents` with its pts.
pub(crate) async fn send_contents_read(
    runtime: &SessionRuntime<ErasedRpcClient>,
    id: FullMsgId,
) -> Result<(), String> {
    let rpc = runtime.rpc().clone();
    if let Some(channel) = id.peer.to_channel() {
        let channel = input_channel_for(&*runtime.session().read().await, channel);
        if matches!(channel, tl_enums::InputChannel::Empty) {
            return Err("the channel is not loaded".to_owned());
        }
        let req = tg_api::channels::build_read_channel_message_contents(channel, &[id.msg]);
        return with_rpc_timeout(MEDIA_RPC_TIMEOUT, rpc.invoke(&req))
            .await
            .map(|_| ());
    }
    let req = tg_api::channels::build_read_common_message_contents(&[id.msg]);
    let tl_enums::messages::AffectedMessages::AffectedMessages(aff) =
        with_rpc_timeout(MEDIA_RPC_TIMEOUT, rpc.invoke(&req)).await?;
    if let Err(err) = runtime
        .apply_affected_history(None, aff.pts, aff.pts_count)
        .await
    {
        warn!(msg = id.msg.0, "pts of read contents not applied: {err}");
    }
    Ok(())
}

/// The first frame or sound of received self-destructing media is out: marks it viewed, starts
/// the countdown of timed media and tells the server without the UI waiting for it.
pub(crate) fn opened(live: &LiveSession, peer_id: PeerId, msg_id: MsgId) {
    let id = full_id(peer_id, msg_id);
    let now = now_unix_i32();
    let (viewed, destroy_at) = live.write_session(|s| {
        let viewed = s.ttl_media_opened(id, now);
        (viewed, s.ttl_media_destroy_at(id))
    });
    if !viewed {
        return;
    }
    live.bridge_state().notify_ui();

    live.report_view(id);

    if let Some(at) = destroy_at {
        let left = u64::try_from(at.saturating_sub(now)).unwrap_or(0);
        let session = Arc::downgrade(live.runtime().session());
        let bridge = Arc::clone(live.bridge_state());
        let cache = live.media_cache().clone();
        live.runtime().tokio_handle().spawn(async move {
            tokio::time::sleep(Duration::from_secs(left)).await;
            if let Some(session) = session.upgrade() {
                let removed = session.write().await.expire_due_ttl_media(now_unix_i32());
                forget(&cache, &bridge, &removed);
            }
        });
    }
}

/// Received view-once media that was viewed is closed: its file goes away here too.
pub(crate) fn closed(live: &LiveSession, peer_id: PeerId, msg_id: MsgId) {
    let id = full_id(peer_id, msg_id);
    let removed = live.write_session(|s| {
        let viewed = s.message(id).is_some_and(|msg| {
            !msg.is_outgoing() && !msg.flags.contains(MessageFlags::MEDIA_IS_UNREAD)
        });
        viewed.then(|| s.expire_ttl_media(id)).flatten()
    });
    forget(live.media_cache(), live.bridge_state(), removed.as_slice());
}

/// Expires timed media whose countdown ended, also when it was started by another device.
pub(crate) fn expire_due(live: &LiveSession) {
    let now = now_unix_i32();
    if !live.read_session(|s| s.has_due_ttl_media(now)) {
        return;
    }
    let removed = live.write_session(|s| s.expire_due_ttl_media(now));
    forget(live.media_cache(), live.bridge_state(), &removed);
}

pub(crate) fn forget(cache: &LiveMediaCache, bridge: &LiveBridgeState, removed: &[MessageMedia]) {
    for media in removed {
        cache.forget_expired_media(media);
    }
    if !removed.is_empty() {
        bridge.notify_ui();
    }
}

impl LiveSession {
    /// Whether one of these messages has media with a self-destruct timer. It is not forwarded,
    /// saved or copied (`MediaPhoto::allowsForward`): a copy would outlive it.
    pub(crate) fn has_timed_media(&self, peer_id: PeerId, msg_ids: &[MsgId]) -> bool {
        self.read_session(|s| {
            msg_ids
                .iter()
                .filter_map(|&id| s.message(full_id(peer_id, id)))
                .any(|msg| msg.ttl_media_seconds().is_some())
        })
    }
}

/// Self-destruct state of `msg_id`'s photo or video for the media viewer.
pub(crate) fn disappearing(
    session: &tg_data::Session,
    msg: &tg_data::Message,
) -> Option<DisappearingMedia> {
    let ttl_seconds = msg.ttl_media_seconds()?;
    let destroy_in_ms = session
        .ttl_media_destroy_at(msg.full_id())
        .map(|at| i64::from(at.saturating_sub(now_unix_i32()).max(0)) * 1000);
    Some(DisappearingMedia {
        ttl_seconds,
        incoming: !msg.is_outgoing(),
        destroy_in_ms,
    })
}
