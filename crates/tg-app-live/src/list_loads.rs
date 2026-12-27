//! Lists the window shows are loaded in the background: the topics of a group, the chats in Saved
//! Messages, who wrote to a channel, pinned and scheduled messages.
//!
//! Reading a list that is not here starts its request and returns what is known. A list that did
//! not come is asked for again when it is read, after a pause that gets longer with every failure
//! ([`retry_after`]). [`HistoryBackend::list_state`] tells the page what to say meanwhile.
//!
//! [`HistoryBackend::list_state`]: tg_app_core::history::backend::HistoryBackend::list_state

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tg_app_core::history::backend::{ListState, ServerList};
use tg_app_core::info::backend::SharedMediaTab;
use tg_app_core::stand_in::types::PeerId;
use tracing::debug;

use crate::session::LiveSession;

/// A failed request is sent again only after this time (the window asks every frame), twice as
/// long after every further failure: some things never come.
const RETRY_AFTER: Duration = Duration::from_secs(2);
/// The longest pause is [`RETRY_AFTER`] doubled this many times.
const MAX_DOUBLED: u32 = 5;

/// The pause after so many failures in a row.
pub(crate) fn retry_after(times: u32) -> Duration {
    RETRY_AFTER * 2_u32.pow(times.saturating_sub(1).min(MAX_DOUBLED))
}

/// What is loaded once in the background.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Wanted {
    /// The first page of a list, or the next one.
    List(ServerList),
    /// Topics of a group that are talked about before their page came.
    TopicsById(PeerId),
    /// People who wrote to a channel after the list of them was loaded.
    PeopleById(PeerId),
    /// The topics of a group whose names fit a query, page by page.
    TopicSearch(PeerId, String),
    /// Shared media of a chat, page by page.
    Media(PeerId, SharedMediaTab, String),
    /// `channels.getFullChannel` of an open chat: slow mode, whom one writes as.
    FullChannel(PeerId),
    /// As whom one can write in a chat.
    SendAs(PeerId),
    /// Who is in a chat, for the suggestions after `@`.
    Members(PeerId),
}

impl From<ServerList> for Wanted {
    fn from(list: ServerList) -> Self {
        Self::List(list)
    }
}

/// Whether asking again may help: the server did not refuse, it was not there or had a fault of
/// its own.
pub(crate) fn may_come_later(error: &str) -> bool {
    tg_api::RpcError::find_in_text(error).is_none_or(|e| e.code >= 500 || e.is_flood_error())
}

#[derive(Debug, Clone, Copy)]
enum Load {
    /// On its way, after so many failures.
    InFlight(u32),
    /// Refused at that moment, so many times in a row.
    Failed(Instant, u32),
}

/// The lists that are asked for or did not come.
#[derive(Clone, Default)]
pub(crate) struct ListLoads(Arc<Mutex<HashMap<Wanted, Load>>>);

impl ListLoads {
    fn lock(&self) -> MutexGuard<'_, HashMap<Wanted, Load>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the server is to be asked for `list` now.
    fn begin(&self, list: Wanted) -> bool {
        let mut loads = self.lock();
        let failed = match loads.get(&list) {
            Some(Load::InFlight(_)) => return false,
            Some(Load::Failed(when, times)) if when.elapsed() < retry_after(*times) => {
                return false;
            }
            Some(Load::Failed(_, times)) => *times,
            None => 0,
        };
        loads.insert(list, Load::InFlight(failed));
        true
    }

    /// The answer is there. Returns the pause before the next request when it was a failure.
    fn end(&self, list: Wanted, came: bool) -> Option<Duration> {
        let mut loads = self.lock();
        let failed = match loads.remove(&list) {
            Some(Load::InFlight(times) | Load::Failed(_, times)) => times + 1,
            None => 1,
        };
        if came {
            return None;
        }
        loads.insert(list, Load::Failed(Instant::now(), failed));
        Some(retry_after(failed))
    }

    pub(crate) fn state(&self, list: impl Into<Wanted>) -> ListState {
        match self.lock().get(&list.into()) {
            None => ListState::Ready,
            Some(Load::InFlight(0)) => ListState::Loading,
            // The note stays while the list is asked for again: a try takes far longer than the pause.
            Some(Load::InFlight(_) | Load::Failed(..)) => ListState::Failed,
        }
    }

    /// The next read asks at once.
    #[cfg(test)]
    pub(crate) fn retry_now(&self, list: impl Into<Wanted>) {
        if let Some(Load::Failed(when, _)) = self.lock().get_mut(&list.into())
            && let Some(long_ago) = when.checked_sub(Duration::from_secs(3600))
        {
            *when = long_ago;
        }
    }
}

/// Ends a load when its loader returns or unwinds, so a list never loads for ever.
struct EndOnDrop {
    live: LiveSession,
    list: Wanted,
    came: bool,
}

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        let pause = self.live.list_loads.end(self.list.clone(), self.came);
        let bridge = Arc::clone(self.live.bridge_state());
        bridge.mark_views_changed();
        bridge.notify_ui();
        // The window is drawn again when the next request is due, and reads the list.
        if let Some(pause) = pause {
            self.live.runtime().tokio_handle().spawn(async move {
                tokio::time::sleep(pause).await;
                bridge.mark_views_changed();
                bridge.notify_ui();
            });
        }
    }
}

impl LiveSession {
    /// Runs `load` off the thread of the window, unless `list` is on its way or was refused a
    /// moment ago.
    pub(crate) fn load_list(
        &self,
        list: impl Into<Wanted>,
        load: impl FnOnce(&Self) -> Result<(), String> + Send + 'static,
    ) {
        let list = list.into();
        if !self.list_loads.begin(list.clone()) {
            return;
        }
        let live = self.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            let mut end = EndOnDrop {
                live,
                list,
                came: false,
            };
            match load(&end.live) {
                Ok(()) => end.came = true,
                Err(error) => debug!(list = ?end.list, %error, "a list was not loaded"),
            }
        });
    }

    /// Waits until no list is on its way (tests only).
    #[doc(hidden)]
    pub fn wait_for_lists(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let busy = || {
            let loads = self.list_loads.lock();
            loads.values().any(|load| matches!(load, Load::InFlight(_)))
        };
        while busy() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_that_keeps_failing_is_asked_for_less_and_less() {
        let waits: Vec<u64> = (1..=8).map(|times| retry_after(times).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 32, 64, 64, 64]);
        let loads = ListLoads::default();
        let list = ServerList::Topics(PeerId(-7));
        assert_eq!(loads.state(list), ListState::Ready);
        assert!(loads.begin(list.into()));
        assert!(!loads.begin(list.into()), "once at a time");
        assert_eq!(loads.state(list), ListState::Loading);
        assert_eq!(loads.end(list.into(), false), Some(Duration::from_secs(2)));
        assert_eq!(loads.state(list), ListState::Failed);
        assert!(!loads.begin(list.into()), "not at once");
        loads.retry_now(list);
        assert!(loads.begin(list.into()));
        assert_eq!(loads.state(list), ListState::Failed, "the note stays");
        assert_eq!(loads.end(list.into(), false), Some(Duration::from_secs(4)));
        loads.retry_now(list);
        assert!(loads.begin(list.into()));
        assert_eq!(loads.end(list.into(), true), None);
        assert_eq!(loads.state(list), ListState::Ready);
    }

    #[test]
    fn a_refusal_is_final_and_a_fault_of_the_server_is_not() {
        let error = |code, name: &str| {
            tg_api::ApiError::Invocation(tg_api::RpcError::new(code, name).into()).to_string()
        };
        assert!(may_come_later(&error(500, "RPC_CALL_FAIL")));
        assert!(may_come_later(&error(420, "FLOOD_WAIT_5")));
        assert!(may_come_later("request timed out after 10s"));
        assert!(!may_come_later(&error(400, "CHANNEL_PRIVATE")));
    }
}
