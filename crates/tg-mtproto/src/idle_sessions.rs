//! Closes connections to other data centers that nobody uses (`DownloadManagerMtproto::
//! killSessionsSchedule` / `killSessions` in `storage/download_manager_mtproto.cpp`,
//! `Instance::Private::killSessionIfIdle` in `mtproto/mtp_instance.cpp`).
//!
//! A file lies in the data center of whoever sent it, so looking through a few chats opened a
//! connection to most of them, and each went on sending pings. A connection is closed when it had
//! no request for [`KILL_SESSION_TIMEOUT`]; a request that waits for a flood limit or a retry
//! counts. The keys stay, so the next file needs no new login.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::Mutex;

use crate::dc_options::ShiftedDcId;

/// `kKillSessionTimeout`.
pub const KILL_SESSION_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Default, Clone, Copy)]
struct Use {
    requests: usize,
    /// Moves with every request: a timer of before does not close the connection.
    turn: u64,
}

/// The requests on their way, by connection.
#[derive(Debug, Default)]
pub(crate) struct IdleSessions {
    used: Mutex<BTreeMap<ShiftedDcId, Use>>,
}

/// Has connections that are closed when idle.
pub(crate) trait HasIdleSessions: Send + Sync {
    fn idle_sessions(&self) -> &IdleSessions;

    /// Closes the connection `id` for now.
    fn close_session(&self, id: ShiftedDcId);
}

/// A request of a connection; dropped when it is over.
pub(crate) struct SessionUse {
    owner: Weak<dyn HasIdleSessions>,
    id: ShiftedDcId,
}

impl SessionUse {
    /// Call it before the connection is looked up, so that it is not closed in between.
    pub(crate) fn new(owner: &Arc<dyn HasIdleSessions>, id: ShiftedDcId) -> Self {
        let mut used = owner.idle_sessions().used.lock();
        let entry = used.entry(id).or_default();
        entry.requests += 1;
        entry.turn += 1;
        Self {
            owner: Arc::downgrade(owner),
            id,
        }
    }
}

impl Drop for SessionUse {
    fn drop(&mut self) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let turn = {
            let mut used = owner.idle_sessions().used.lock();
            let Some(entry) = used.get_mut(&self.id) else {
                return;
            };
            entry.requests = entry.requests.saturating_sub(1);
            if entry.requests > 0 {
                return;
            }
            entry.turn
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (owner, id) = (self.owner.clone(), self.id);
        runtime.spawn(async move {
            tokio::time::sleep(KILL_SESSION_TIMEOUT).await;
            let Some(owner) = owner.upgrade() else {
                return;
            };
            // A new request waits for this lock and then finds no connection: it opens one.
            let mut used = owner.idle_sessions().used.lock();
            if used
                .get(&id)
                .is_some_and(|entry| entry.requests == 0 && entry.turn == turn)
            {
                used.remove(&id);
                owner.close_session(id);
            }
        });
    }
}
