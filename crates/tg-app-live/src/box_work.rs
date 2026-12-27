//! What boxes and profiles ask the server for, away from the thread that draws
//! ([`tg_app_core::info::later`]).
//!
//! The work runs the same functions the window called before, on threads that may wait. Works about
//! one chat run one after another in the order of the clicks; everything else runs side by side.

use std::any::Any;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tg_app_core::history::pending_sends::{BackgroundFailure, ChatAction};
use tg_app_core::info::later::LaterJob;
use tg_app_core::stand_in::types::PeerId;

use crate::session::LiveSession;

/// No two sessions have the same number, also not one after the other.
static LAST_NUMBER: AtomicU64 = AtomicU64::new(0);

/// How long a read that failed is not tried again by a view that asks in every frame.
const RETRY_AFTER: Duration = Duration::from_secs(15);

#[derive(Default)]
struct Queues {
    /// What waits behind the job that is running for the chat; no entry: none is running.
    chats: HashMap<PeerId, VecDeque<LaterJob>>,
    /// Jobs without a queue that are running.
    single: usize,
    /// Reads under way, by name.
    reads: HashSet<String>,
    /// Reads that failed, and when.
    failed: HashMap<String, Instant>,
    /// What the views show, until it is read again.
    shown: HashMap<String, Shown>,
    /// Works that are done: a list asked for before the last one can be from before it.
    done: u64,
}

struct Shown {
    /// When it was read; `None`: something was changed since.
    read_at: Option<Instant>,
    value: Arc<dyn Any + Send + Sync>,
}

/// The works of one session.
#[derive(Clone)]
pub(crate) struct BoxWork {
    number: u64,
    queues: Arc<Mutex<Queues>>,
}

impl Default for BoxWork {
    fn default() -> Self {
        Self {
            number: LAST_NUMBER.fetch_add(1, Ordering::Relaxed) + 1,
            queues: Arc::default(),
        }
    }
}

impl BoxWork {
    /// Tells this session from all others.
    pub(crate) const fn number(&self) -> u64 {
        self.number
    }

    fn lock(&self) -> MutexGuard<'_, Queues> {
        self.queues.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_idle(&self) -> bool {
        let queues = self.lock();
        queues.chats.is_empty() && queues.single == 0 && queues.reads.is_empty()
    }
}

/// Whether this thread belongs to the runtime: it may wait for the server.
pub(crate) fn may_wait() -> bool {
    #[cfg(test)]
    if crate::window_waits::is_background() {
        return true;
    }
    tokio::runtime::Handle::try_current().is_ok()
}

/// Runs `job`; a panic in it ends the job, not its queue.
fn run(live: &mut LiveSession, job: LaterJob) {
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(live)));
    if ran.is_err() {
        tracing::error!("work for a box panicked");
    }
    // The lists may be other ones now. They stay on screen until they are read again.
    let mut queues = live.box_work.lock();
    queues.done += 1;
    for shown in queues.shown.values_mut() {
        shown.read_at = None;
    }
    drop(queues);
    live.bridge_state().notify_ui();
}

impl LiveSession {
    /// Runs `job` in the background, after the earlier ones about `chat`.
    pub(crate) fn run_box_work(&self, chat: Option<PeerId>, job: LaterJob) {
        {
            let mut queues = self.box_work.lock();
            match chat {
                Some(chat) => {
                    if let Some(queue) = queues.chats.get_mut(&chat) {
                        queue.push_back(job);
                        return;
                    }
                    queues.chats.insert(chat, VecDeque::new());
                }
                None => queues.single += 1,
            }
        }
        let mut live = self.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            run(&mut live, job);
            loop {
                let mut queues = live.box_work.lock();
                let Some(chat) = chat else {
                    queues.single -= 1;
                    return;
                };
                let next = queues.chats.get_mut(&chat).and_then(VecDeque::pop_front);
                let Some(job) = next else {
                    queues.chats.remove(&chat);
                    return;
                };
                drop(queues);
                run(&mut live, job);
            }
        });
    }

    /// Does `work` in the background, after the earlier works about `chat`. The window says at once
    /// that it is done; when it was not, a note says so.
    pub(crate) fn do_later(
        &self,
        chat: PeerId,
        action: ChatAction,
        work: impl FnOnce(&mut Self) -> Result<(), String> + Send + 'static,
    ) {
        let mut live = self.clone();
        self.run_box_work(
            Some(chat),
            Box::new(move |_| {
                if let Err(error) = work(&mut live) {
                    let failure = BackgroundFailure::Action { action, error };
                    live.background_failures.add(failure);
                }
            }),
        );
    }

    /// Reads something a view shows, once at a time for each `name`; the view asks in every frame
    /// and shows what is known. A read that failed is tried again after [`RETRY_AFTER`].
    pub(crate) fn load_later(
        &self,
        name: String,
        load: impl FnOnce(&Self) -> Result<(), String> + Send + 'static,
    ) {
        {
            let mut queues = self.box_work.lock();
            if queues.reads.contains(&name)
                || queues
                    .failed
                    .get(&name)
                    .is_some_and(|since| since.elapsed() < RETRY_AFTER)
            {
                return;
            }
            queues.failed.remove(&name);
            queues.reads.insert(name.clone());
        }
        let live = self.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load(&live)));
            let mut queues = live.box_work.lock();
            queues.reads.remove(&name);
            if !matches!(loaded, Ok(Ok(()))) {
                tracing::debug!(?loaded, name, "a list did not load");
                queues.failed.insert(name, Instant::now());
            }
            drop(queues);
            live.bridge_state().notify_ui();
        });
    }

    /// The answer to `load` for a view that draws: what was read last, or `None` when nothing was
    /// read yet. It is read in the background, again after `fresh` and after every change made in a
    /// box. A thread that may wait gets the answer of the server.
    pub(crate) fn read_shown<T: Clone + Send + Sync + 'static>(
        &self,
        name: String,
        fresh: Duration,
        load: impl FnOnce(&Self) -> Result<T, String> + Send + 'static,
    ) -> Option<T> {
        if may_wait() {
            return load(self).ok();
        }
        let (value, is_fresh, done) = {
            let queues = self.box_work.lock();
            let shown = queues.shown.get(&name);
            let is_fresh = shown
                .and_then(|s| s.read_at)
                .is_some_and(|at| at.elapsed() < fresh);
            (
                shown.and_then(|s| s.value.downcast_ref().cloned()),
                is_fresh,
                queues.done,
            )
        };
        if !is_fresh {
            let key = name.clone();
            self.load_later(name, move |live| {
                let value = load(live)?;
                live.keep_shown(key.clone(), value);
                let mut queues = live.box_work.lock();
                if queues.done != done
                    && let Some(shown) = queues.shown.get_mut(&key)
                {
                    // Something was changed meanwhile: it is read again.
                    shown.read_at = None;
                }
                Ok(())
            });
        }
        value
    }

    /// Keeps `value` for the views that ask for `name`.
    pub(crate) fn keep_shown<T: Send + Sync + 'static>(&self, name: String, value: T) {
        let shown = Shown {
            read_at: Some(Instant::now()),
            value: Arc::new(value),
        };
        self.box_work.lock().shown.insert(name, shown);
    }

    /// Takes what [`Self::keep_shown`] kept: each answer counts once.
    pub(crate) fn take_shown<T: Clone + 'static>(&self, name: &str) -> Option<T> {
        let shown = self.box_work.lock().shown.remove(name)?;
        shown.value.downcast_ref().cloned()
    }

    /// Whether a view shows something for `name`.
    pub(crate) fn has_shown(&self, name: &str) -> bool {
        self.box_work.lock().shown.contains_key(name)
    }

    /// Whether `name` is being read for the first time.
    pub(crate) fn is_reading(&self, name: &str) -> bool {
        let queues = self.box_work.lock();
        queues.reads.contains(name) && !queues.shown.contains_key(name)
    }

    /// Waits until the server has answered every box. For tests and the end of the program.
    #[doc(hidden)]
    pub fn wait_box_work(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while !self.box_work.is_idle() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }
}
