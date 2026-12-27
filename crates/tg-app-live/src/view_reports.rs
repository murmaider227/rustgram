//! Viewed view-once and timed media is reported until the server answers, also after a restart.
//!
//! tdesktop's request stays in the MTProto queue and is lost when the program quits; then the sender
//! never hears of the view and the media can be opened again. Only ids are kept on disk.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tg_api::rpc::RpcError;
use tg_data::{FullMsgId, MsgId as DataMsgId, PeerId as DataPeerId};
use tg_storage::{PeerId as StoredPeerId, ViewedMediaStore};
use tracing::warn;

use crate::session::LiveSession;
use crate::ttl_media::{forget, send_contents_read};

/// Waits between the attempts; the last one repeats.
const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

#[derive(Default)]
struct Shared {
    pending: BTreeSet<FullMsgId>,
    store: Option<ViewedMediaStore>,
}

/// Views the server has not confirmed.
#[derive(Clone, Default)]
pub(crate) struct ViewReports(Arc<Mutex<Shared>>);

impl ViewReports {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut BTreeSet<FullMsgId>)) {
        let mut shared = self.lock();
        change(&mut shared.pending);
        shared.save();
    }
}

impl Shared {
    fn save(&self) {
        let Some(store) = &self.store else {
            return;
        };
        let ids: Vec<(StoredPeerId, i64)> = self
            .pending
            .iter()
            .map(|id| (StoredPeerId(id.peer.0 as u64), id.msg.0))
            .collect();
        if let Err(err) = store.write(&ids) {
            warn!(error = %err, "viewed media not noted on disk");
        }
    }
}

/// Whether the server answered with a refusal that repeating does not change.
fn is_final(error: &str) -> bool {
    RpcError::find_in_text(error).is_some_and(|err| matches!(err.code, 400 | 403 | 404 | 406))
}

impl LiveSession {
    /// Tells the server that the media of `id` was viewed, without waiting.
    pub(crate) fn report_view(&self, id: FullMsgId) {
        self.view_reports.change(|pending| {
            pending.insert(id);
        });
        self.repeat_report(id);
    }

    /// Keeps the reports in `store` from now on and goes on with those it holds.
    pub(crate) fn attach_view_reports(&self, store: ViewedMediaStore) {
        let live = self.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            let stored: Vec<FullMsgId> = store
                .read()
                .into_iter()
                .map(|(peer, msg)| FullMsgId::new(DataPeerId(peer.0 as i64), DataMsgId(msg)))
                .collect();
            {
                let mut shared = live.view_reports.lock();
                shared.store = Some(store);
                shared.pending.extend(&stored);
                shared.save();
            }
            if stored.is_empty() {
                return;
            }
            let removed = live
                .runtime()
                .session()
                .blocking_write()
                .restore_viewed_ttl_media(&stored);
            forget(live.media_cache(), live.bridge_state(), &removed);
            live.bridge_state().mark_views_changed();
            for id in stored {
                live.repeat_report(id);
            }
        });
    }

    fn repeat_report(&self, id: FullMsgId) {
        // Only a weak handle while it waits: a report must not keep a closed account running.
        let runtime = Arc::downgrade(self.runtime());
        let reports = self.view_reports.clone();
        self.runtime().tokio_handle().spawn(async move {
            let mut delays = RETRY_DELAYS.into_iter();
            let mut delay = Duration::ZERO;
            while let Some(runtime) = runtime.upgrade() {
                match send_contents_read(&runtime, id).await {
                    Ok(()) => break,
                    Err(err) => {
                        warn!(msg = id.msg.0, "viewed media not reported: {err}");
                        if is_final(&err) {
                            break;
                        }
                    }
                }
                drop(runtime);
                delay = delays.next().unwrap_or(delay);
                tokio::time::sleep(delay).await;
            }
            if runtime.strong_count() > 0 {
                reports.change(|pending| {
                    pending.remove(&id);
                });
            }
        });
    }
}
