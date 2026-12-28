//! Lists the window shows are loaded in the background: the topics of a group, the chats in Saved
//! Messages, who wrote to a channel, pinned and scheduled messages.
//!
//! Reading a list that is not here starts its request and returns what is known. A list that did
//! not come is asked for again when it is read, after a pause that gets longer with every failure
//! ([`retry_after`]). [`HistoryBackend::list_state`] tells the page what to say meanwhile.
//!
//! [`HistoryBackend::list_state`]: tg_app_core::history::backend::HistoryBackend::list_state

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tg_app_core::chat_helpers::backend::DefaultEmojiCatalogKind;
use tg_app_core::history::backend::{ListState, ServerList};
use tg_app_core::info::backend::SharedMediaTab;
use tg_app_core::stand_in::types::PeerId;
pub(crate) use tg_app_core::view_work::{may_come_later, retry_after};
use tracing::debug;

use crate::session::LiveSession;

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
    /// The pictures the server suggests for a photo or a background.
    EmojiCatalog(DefaultEmojiCatalogKind),
    /// Something with a name of its own, see [`LiveSession::load_named`].
    Named(String),
}

impl From<ServerList> for Wanted {
    fn from(list: ServerList) -> Self {
        Self::List(list)
    }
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
pub(crate) struct ListLoads {
    loads: Arc<Mutex<HashMap<Wanted, Load>>>,
    /// What was typed last for each kind of search, and when.
    typed: Arc<Mutex<HashMap<&'static str, (String, Instant)>>>,
    /// Searches that were given up for a later one. Whoever shows them all the same gets them.
    given_up: Arc<Mutex<HashSet<String>>>,
}

impl ListLoads {
    fn lock(&self) -> MutexGuard<'_, HashMap<Wanted, Load>> {
        self.loads.lock().unwrap_or_else(PoisonError::into_inner)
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

    /// The next reads of everything that failed ask at once.
    #[cfg(test)]
    pub(crate) fn retry_all_now(&self) {
        let failed: Vec<Wanted> = {
            let loads = self.lock();
            let failed = loads.iter().filter(|(_, l)| matches!(l, Load::Failed(..)));
            failed.map(|(wanted, _)| wanted.clone()).collect()
        };
        for wanted in failed {
            self.retry_now(wanted);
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

    /// Loads what a view shows under `name`; the view reads it from its own place. A thread that
    /// may wait has it when this returns.
    pub(crate) fn load_named(
        &self,
        name: impl Into<String>,
        load: impl FnOnce(&Self) -> Result<(), String> + Send + 'static,
    ) {
        let name = name.into();
        if crate::box_work::may_wait() {
            if let Err(error) = load(self) {
                debug!(name, %error, "a list was not loaded");
            }
            return;
        }
        self.load_list(Wanted::Named(name), load);
    }

    /// [`Self::load_named`] for a search in what someone types: while they type on, only the last
    /// one of its `kind` goes out.
    pub(crate) fn ask_typed(
        &self,
        kind: &'static str,
        query: String,
        load: impl FnOnce(&Self) -> Result<(), String> + Send + 'static,
    ) {
        let name = format!("{kind} {query}");
        if crate::box_work::may_wait() {
            self.load_named(name, load);
            return;
        }
        let last = Arc::clone(&self.list_loads.typed);
        let lock = |last: &Mutex<HashMap<_, _>>| {
            let last = last.lock().unwrap_or_else(PoisonError::into_inner);
            last.get(kind).cloned()
        };
        let before: Option<(String, Instant)> = lock(&last);
        if before.as_ref().is_none_or(|(typed, _)| *typed != query) {
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            last.insert(kind, (query.clone(), Instant::now()));
        }
        // The first letters are asked for at once, as a query that is pasted.
        let is_typing = before
            .is_some_and(|(typed, at)| typed != query && at.elapsed() < Self::TYPING_PAUSE * 2);
        let given_up = Arc::clone(&self.list_loads.given_up);
        let is_given_up = |name: &String| {
            let mut given_up = given_up.lock().unwrap_or_else(PoisonError::into_inner);
            given_up.remove(name)
        };
        let is_typing = is_typing && !is_given_up(&name);
        let key = name.clone();
        self.load_list(Wanted::Named(name), move |live| {
            if is_typing {
                std::thread::sleep(Self::TYPING_PAUSE);
                let now = live.list_loads.typed.lock();
                let now = now.unwrap_or_else(PoisonError::into_inner);
                if now.get(kind).is_some_and(|(typed, _)| *typed != query) {
                    let given_up = live.list_loads.given_up.lock();
                    let mut given_up = given_up.unwrap_or_else(PoisonError::into_inner);
                    given_up.insert(key);
                    return Ok(());
                }
            }
            load(live)
        });
    }

    /// While someone types, the server is asked after this pause.
    const TYPING_PAUSE: Duration = Duration::from_millis(400);

    /// How far a search of [`Self::ask_typed`] is.
    pub(crate) fn typed_state(&self, kind: &'static str, query: &str) -> ListState {
        self.list_loads
            .state(Wanted::Named(format!("{kind} {query}")))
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
