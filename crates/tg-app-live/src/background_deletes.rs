//! Deletions that do not hold up the window: the messages go from the screen at once and the
//! request enters the runtime's send / edit / delete lane. Messages the server refuses to delete
//! come back, and the user is told (tdesktop's `Data::Histories::deleteMessages` has no failure
//! handler).

use std::sync::{Arc, Mutex, PoisonError};

use tg_data::{FullMsgId as DataFullMsgId, MsgId as DataMsgId};
use tg_session::LaneRequest;

use tg_app_core::history::pending_sends::BackgroundFailure;
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::convert::{from_data_msg, to_data_peer};
use crate::media::block_on_runtime;
use crate::session::LiveSession;

/// Failures the view has not shown yet.
#[derive(Clone, Default)]
pub(crate) struct BackgroundFailures(Arc<Mutex<Vec<BackgroundFailure>>>);

impl BackgroundFailures {
    pub(crate) fn add(&self, failure: BackgroundFailure) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(failure);
    }

    pub(crate) fn take(&self) -> Vec<BackgroundFailure> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl LiveSession {
    /// Deletes messages the server has, here at once and there in the background.
    pub(crate) fn queue_delete(&self, peer_id: PeerId, ids: Vec<DataMsgId>, revoke: bool) {
        let peer = to_data_peer(peer_id);
        let count = ids.len();
        // Before the session tells of it: what is hidden here can come back.
        let shown: Vec<MsgId> = ids.iter().copied().map(from_data_msg).collect();
        let hidden = self.hide_in_places(peer_id, &shown);
        let deleted = self.write_session(|s| {
            let deleted: Vec<_> = ids
                .iter()
                .filter_map(|&id| s.message(DataFullMsgId::new(peer, id)).cloned())
                .collect();
            s.delete_messages(peer, &ids);
            deleted
        });
        let turns = &self.submits.turns;
        let (mut turn, answer) = turns.enter(|| self.runtime().queue_delete(peer, ids, revoke));
        let session = Arc::clone(self.runtime().session());
        let bridge = Arc::clone(self.bridge_state());
        let failures = self.background_failures.clone();
        self.runtime().tokio_handle().spawn(async move {
            let answer = answer.await;
            turn.come().await;
            let Err(error) = answer else {
                return;
            };
            session.write().await.restore_messages(deleted);
            hidden.bring_back();
            bridge.record_reload(peer);
            failures.add(BackgroundFailure::Delete {
                scheduled: false,
                count,
                error: error.to_string(),
            });
            bridge.mark_views_changed();
            bridge.notify_ui();
        });
        self.bridge_state().notify_ui();
    }

    /// Deletes scheduled messages. They stay hidden until the server answered.
    pub(crate) fn queue_scheduled_delete(
        &self,
        peer_id: PeerId,
        msg_ids: Vec<MsgId>,
        request: LaneRequest,
    ) {
        self.submits.hide_scheduled(peer_id, &msg_ids, true);
        let turns = &self.submits.turns;
        let (mut turn, answer) = turns.enter(|| self.runtime().queue_request(request));
        let live = self.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            let handle = live.runtime().tokio_handle().clone();
            let answer = block_on_runtime(&handle, async {
                let answer = answer.await;
                turn.come().await;
                answer
            });
            match answer {
                Ok(updates) => {
                    live.apply_updates_side_caches(&updates);
                    live.forget_scheduled(peer_id, &msg_ids);
                }
                Err(error) => live.background_failures.add(BackgroundFailure::Delete {
                    scheduled: true,
                    count: msg_ids.len(),
                    error: error.to_string(),
                }),
            }
            live.submits.hide_scheduled(peer_id, &msg_ids, false);
            live.bridge_state().mark_views_changed();
            live.bridge_state().notify_ui();
        });
        self.bridge_state().notify_ui();
    }
}
