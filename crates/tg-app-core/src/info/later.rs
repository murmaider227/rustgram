//! Work for the server that a box or a profile starts and does not wait for.
//!
//! The view keeps a [`Later`] and asks it in every frame. A live session runs the work on another
//! thread, one after another for one chat; a session without a server runs it at once, so the
//! answer is there in the same frame. An answer belongs to the account that asked: while the view
//! shows another account it stays where it is.

use std::sync::{Arc, Mutex, PoisonError};

use crate::info::backend::InfoBackend;
use crate::stand_in::types::PeerId;

/// Work a session is asked to run in the background.
pub type LaterJob = Box<dyn FnOnce(&mut dyn InfoBackend) + Send>;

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

    /// Looks for the answer.
    pub fn poll(&self, backend: &dyn InfoBackend) -> Progress<T> {
        if backend.account_number() != self.account {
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
        match self.0.as_ref()?.poll(backend) {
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
