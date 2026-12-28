//! Work for the server that a box or a profile starts and does not wait for.
//!
//! The view keeps a [`Later`] and asks it in every frame. A live session runs the work on another
//! thread, one after another for one chat; a session without a server runs it at once, so the
//! answer is there in the same frame. An answer belongs to the account that asked: while the view
//! shows another account it stays where it is.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::calls::backend::{CallsBackend, CallsJob};
use crate::history::backend::{HistoryBackend, ListState};
use crate::info::backend::InfoBackend;
use crate::session_api::AppSession;
use crate::settings::backend::{SettingsBackend, SettingsJob, SettingsQueue};
use crate::stand_in::types::PeerId;

/// Work a session is asked to run in the background.
pub type LaterJob = Box<dyn FnOnce(&mut dyn InfoBackend) + Send>;

/// The same for a chat view.
pub type ChatJob = Box<dyn FnOnce(&mut dyn HistoryBackend) + Send>;

/// The same for the window.
pub type SessionJob = Box<dyn FnOnce(&mut dyn AppSession) + Send>;

/// The answer to work that may still be running.
#[derive(Debug)]
pub struct Later<T> {
    account: u64,
    answer: Arc<Mutex<Option<T>>>,
}

/// How far a [`Later`] is.
#[derive(Debug, PartialEq, Eq)]
pub enum Progress<T> {
    /// No answer yet, or another account is shown.
    Waiting,
    /// The answer; it is given out once.
    Done(T),
    /// The work ended without an answer: the session was closed.
    Lost,
}

fn put<T>(slot: &Mutex<Option<T>>, value: T) {
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
}

fn take<T>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl<T: Send + 'static> Later<T> {
    /// Starts `work` that changes something. Works about the same `chat` run one after another, in
    /// the order they were asked for; without a chat it does not wait for others.
    pub fn ask(
        backend: &mut dyn InfoBackend,
        chat: Option<PeerId>,
        work: impl FnOnce(&mut dyn InfoBackend) -> T + Send + 'static,
    ) -> Self {
        let later = Self {
            account: backend.account_number(),
            answer: Arc::default(),
        };
        let answer = Arc::clone(&later.answer);
        let job: LaterJob = Box::new(move |backend| put(&answer, work(backend)));
        if let Some(job) = backend.run_later(chat, job) {
            job(backend);
        }
        later
    }

    /// Starts `work` that only asks. It does not wait for other work.
    pub fn read(
        backend: &dyn InfoBackend,
        work: impl FnOnce(&dyn InfoBackend) -> T + Send + 'static,
    ) -> Self {
        let later = Self {
            account: backend.account_number(),
            answer: Arc::default(),
        };
        let answer = Arc::clone(&later.answer);
        let work = Arc::new(Mutex::new(Some(work)));
        let given = Arc::clone(&work);
        let job: LaterJob = Box::new(move |backend| {
            if let Some(work) = take(&given) {
                put(&answer, work(&*backend));
            }
        });
        if backend.run_later(None, job).is_some()
            && let Some(work) = take(&work)
        {
            put(&later.answer, work(backend));
        }
        later
    }

    /// Starts `work` a page of the settings asks for. Works of one `queue` run one after another.
    pub fn ask_settings(
        backend: &mut dyn SettingsBackend,
        queue: SettingsQueue,
        work: impl FnOnce(&mut dyn SettingsBackend) -> T + Send + 'static,
    ) -> Self {
        let later = Self {
            account: backend.settings_account(),
            answer: Arc::default(),
        };
        let answer = Arc::clone(&later.answer);
        let job: SettingsJob = Box::new(move |backend| put(&answer, work(backend)));
        if let Some(job) = backend.run_settings_work(queue, job) {
            job(backend);
        }
        later
    }

    /// Starts `work` a call window asks for. These works run one after another.
    pub fn ask_calls(
        backend: &mut dyn CallsBackend,
        work: impl FnOnce(&mut dyn CallsBackend) -> T + Send + 'static,
    ) -> Self {
        let later = Self {
            account: backend.calls_account(),
            answer: Arc::default(),
        };
        let answer = Arc::clone(&later.answer);
        let job: CallsJob = Box::new(move |backend| put(&answer, work(backend)));
        if let Some(job) = backend.run_calls_work(job) {
            job(backend);
        }
        later
    }

    /// Starts `work` that only asks, for a page of the settings. It does not wait for other work.
    pub fn read_settings(
        backend: &dyn SettingsBackend,
        work: impl FnOnce(&dyn SettingsBackend) -> T + Send + 'static,
    ) -> Self {
        let later = Self {
            account: backend.settings_account(),
            answer: Arc::default(),
        };
        let answer = Arc::clone(&later.answer);
        let work = Arc::new(Mutex::new(Some(work)));
        let given = Arc::clone(&work);
        let job: SettingsJob = Box::new(move |backend| {
            if let Some(work) = take(&given) {
                put(&answer, work(&*backend));
            }
        });
        if backend
            .run_settings_work(SettingsQueue::Alone, job)
            .is_some()
            && let Some(work) = take(&work)
        {
            put(&later.answer, work(backend));
        }
        later
    }

    /// [`Self::ask`] for a chat view.
    pub fn ask_in_chat(
        backend: &mut dyn HistoryBackend,
        chat: Option<PeerId>,
        work: impl FnOnce(&mut dyn HistoryBackend) -> T + Send + 'static,
    ) -> Self {
        let later = Self {
            account: backend.chat_account(),
            answer: Arc::default(),
        };
        let answer = Arc::clone(&later.answer);
        let job: ChatJob = Box::new(move |backend| put(&answer, work(backend)));
        if let Some(job) = backend.run_in_chat(chat, job) {
            job(backend);
        }
        later
    }

    /// [`Self::ask`] for the window.
    pub fn ask_session(
        backend: &mut dyn AppSession,
        chat: Option<PeerId>,
        work: impl FnOnce(&mut dyn AppSession) -> T + Send + 'static,
    ) -> Self {
        let later = Self {
            account: InfoBackend::account_number(backend),
            answer: Arc::default(),
        };
        let answer = Arc::clone(&later.answer);
        let job: SessionJob = Box::new(move |backend| put(&answer, work(backend)));
        if let Some(job) = backend.run_in_session(chat, job) {
            job(backend);
        }
        later
    }

    /// [`Self::poll`] for the window.
    pub fn poll_in_session(&self, backend: &dyn AppSession) -> Progress<T> {
        self.poll_account(InfoBackend::account_number(backend))
    }

    /// [`Self::read`] for a chat view.
    pub fn read_in_chat(
        backend: &dyn HistoryBackend,
        work: impl FnOnce(&dyn HistoryBackend) -> T + Send + 'static,
    ) -> Self {
        let later = Self {
            account: backend.chat_account(),
            answer: Arc::default(),
        };
        let answer = Arc::clone(&later.answer);
        let work = Arc::new(Mutex::new(Some(work)));
        let given = Arc::clone(&work);
        let job: ChatJob = Box::new(move |backend| {
            if let Some(work) = take(&given) {
                put(&answer, work(&*backend));
            }
        });
        if backend.run_in_chat(None, job).is_some()
            && let Some(work) = take(&work)
        {
            put(&later.answer, work(backend));
        }
        later
    }

    /// Looks for the answer.
    pub fn poll(&self, backend: &dyn InfoBackend) -> Progress<T> {
        self.poll_account(backend.account_number())
    }

    /// [`Self::poll`] for a chat view.
    pub fn poll_in_chat(&self, backend: &dyn HistoryBackend) -> Progress<T> {
        self.poll_account(backend.chat_account())
    }

    /// Looks for the answer while the view shows the account with this number.
    pub fn poll_account(&self, account: u64) -> Progress<T> {
        if account != self.account {
            return Progress::Waiting;
        }
        // The work holds the other handle until it has put the answer in: count first.
        let ended = Arc::strong_count(&self.answer) == 1;
        match take(&self.answer) {
            Some(answer) => Progress::Done(answer),
            None if ended => Progress::Lost,
            None => Progress::Waiting,
        }
    }
}

/// Something a view reads from the server and shows when it is there. Asking again drops the
/// answer that is still on its way.
#[derive(Debug)]
pub struct Loading<T>(Option<Later<T>>);

impl<T> Default for Loading<T> {
    fn default() -> Self {
        Self(None)
    }
}

/// A copy of a view does not wait for what the view waits for.
impl<T> Clone for Loading<T> {
    fn clone(&self) -> Self {
        Self(None)
    }
}

impl<T: Send + 'static> Loading<T> {
    /// Nothing is asked.
    #[must_use]
    pub const fn new() -> Self {
        Self(None)
    }

    /// Asks with `work`.
    pub fn start(
        &mut self,
        backend: &dyn InfoBackend,
        work: impl FnOnce(&dyn InfoBackend) -> T + Send + 'static,
    ) {
        self.0 = Some(Later::read(backend, work));
    }

    /// Asks with `work`, for a page of the settings.
    pub fn start_settings(
        &mut self,
        backend: &dyn SettingsBackend,
        work: impl FnOnce(&dyn SettingsBackend) -> T + Send + 'static,
    ) {
        self.0 = Some(Later::read_settings(backend, work));
    }

    /// Asks with `work`, for a call window. Nothing happens while an answer is on its way.
    pub fn ask_calls(
        &mut self,
        backend: &mut dyn CallsBackend,
        work: impl FnOnce(&mut dyn CallsBackend) -> T + Send + 'static,
    ) {
        if self.0.is_none() {
            self.0 = Some(Later::ask_calls(backend, work));
        }
    }

    /// The answer for a call window, once.
    pub fn take_calls(&mut self, backend: &dyn CallsBackend) -> Option<T> {
        self.take_account(backend.calls_account())
    }

    /// Whether an answer is on its way.
    #[must_use]
    pub const fn is_waiting(&self) -> bool {
        self.0.is_some()
    }

    /// Forgets what was asked.
    pub fn stop(&mut self) {
        self.0 = None;
    }

    /// The answer, once.
    pub fn take(&mut self, backend: &dyn InfoBackend) -> Option<T> {
        self.take_account(backend.account_number())
    }

    /// The answer for a page of the settings, once.
    pub fn take_settings(&mut self, backend: &dyn SettingsBackend) -> Option<T> {
        self.take_account(backend.settings_account())
    }

    fn take_account(&mut self, account: u64) -> Option<T> {
        match self.0.as_ref()?.poll_account(account) {
            Progress::Waiting => None,
            Progress::Done(answer) => {
                self.0 = None;
                Some(answer)
            }
            Progress::Lost => {
                self.0 = None;
                None
            }
        }
    }
}

/// Reads something a session loads in the background, and whether it is still on its way. The answer
/// can come between the two questions: it is read then, and not taken for one that never comes.
pub fn read_or_wait<T>(
    mut read: impl FnMut() -> T,
    is_missing: impl Fn(&T) -> bool,
    is_waiting: impl Fn() -> bool,
) -> (T, bool) {
    let value = read();
    if !is_missing(&value) {
        return (value, false);
    }
    if is_waiting() {
        return (value, true);
    }
    let value = read();
    let waits = is_missing(&value) && is_waiting();
    (value, waits)
}

/// [`read_or_wait`] for a list whose `state` the session tells.
pub fn read_list<T>(
    read: impl FnMut() -> T,
    is_missing: impl Fn(&T) -> bool,
    state: impl Fn() -> ListState,
) -> (T, ListState) {
    let last = std::cell::Cell::new(ListState::Ready);
    let is_waiting = || {
        last.set(state());
        last.get() != ListState::Ready
    };
    let (value, waits) = read_or_wait(read, is_missing, is_waiting);
    let state = if waits { last.get() } else { ListState::Ready };
    (value, state)
}

/// The pause before something that failed so many times in a row is asked for again: 2 seconds,
/// twice as long every time, up to 64.
#[must_use]
pub fn pause_after(failures: u32) -> Duration {
    Duration::from_secs(2 << failures.saturating_sub(1).min(5))
}

/// How the loading of a list in a box goes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageLoad {
    waiting: bool,
    failures: u32,
    again_at: Option<f64>,
}

impl PageLoad {
    /// It is on its way.
    #[must_use]
    pub fn on_its_way() -> Self {
        Self {
            waiting: true,
            ..Self::default()
        }
    }

    /// It was asked for.
    pub const fn asked(&mut self) {
        self.waiting = true;
        self.again_at = None;
    }

    /// It is here.
    pub fn came(&mut self) {
        *self = Self::default();
    }

    /// It did not come at the time `now`. After a refusal, for which there is no `later`, it is
    /// not asked for again.
    pub fn failed(&mut self, later: bool, now: f64) {
        self.waiting = false;
        self.failures += 1;
        self.again_at = later.then(|| now + pause_after(self.failures).as_secs_f64());
    }

    /// Whether it is on its way.
    #[must_use]
    pub const fn is_waiting(&self) -> bool {
        self.waiting
    }

    /// Whether it is to be asked for again at the time `now`; else the seconds until then.
    pub fn is_due(&self, now: f64) -> Result<bool, Duration> {
        match self.again_at {
            Some(at) if at > now => Err(Duration::from_secs_f64(at - now)),
            again_at => Ok(again_at.is_some()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_between_the_two_questions_is_read() {
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            // It came after the first look.
            (reads.get() > 1).then_some("here")
        };
        let found = read_or_wait(read, Option::is_none, || false);
        assert_eq!(found, (Some("here"), false));
        let on_its_way = read_or_wait(|| None::<u8>, Option::is_none, || true);
        assert_eq!(on_its_way, (None, true));
        let never = read_or_wait(|| None::<u8>, Option::is_none, || false);
        assert_eq!(never, (None, false));
    }

    #[test]
    fn a_page_that_fails_is_asked_for_less_and_less() {
        let pauses: Vec<u64> = (1..=8).map(|n| pause_after(n).as_secs()).collect();
        assert_eq!(pauses, [2, 4, 8, 16, 32, 64, 64, 64]);
        let mut page = PageLoad::on_its_way();
        page.failed(true, 10.0);
        assert!(!page.is_waiting());
        assert_eq!(page.is_due(11.0), Err(Duration::from_secs(1)));
        assert_eq!(page.is_due(12.0), Ok(true));
        page.asked();
        assert_eq!(page.is_due(12.0), Ok(false));
        page.failed(true, 12.0);
        assert_eq!(page.is_due(12.0), Err(Duration::from_secs(4)));
        page.failed(false, 16.0);
        assert_eq!(page.is_due(99.0), Ok(false), "refused");
        page.came();
        assert_eq!(page, PageLoad::default());
    }
}
