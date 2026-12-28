//! What a screen of its own (payments, stories, statistics, Mini Apps) asks the server without
//! waiting for it.
//!
//! The view keeps a [`ViewWork`]. A question has two halves: the first one asks on another thread,
//! the second one runs on the view with the answer. While a change is on its way no other one
//! starts, so a second click does nothing; a list that is asked for again forgets the older
//! question. The view that asked is the only one that gets the answer: a view that was closed or
//! replaced stays aside until its answers are there ([`ViewWork::is_idle`]).
//!
//! [`crate::asks_server`] makes the function a view calls for one backend trait.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub use crate::info::later::pause_after as retry_after;
use crate::user_error;
pub use crate::user_error::may_come_later;

/// A list whose work ended without an answer.
const NO_ANSWER: &str = "the question was dropped";

/// The second half of a question: what the view does with the answer. Returns a note to show.
pub type End<V> = Box<dyn FnOnce(&mut V) -> Option<String> + Send>;

/// What a question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asks {
    /// Something to show. The last question counts.
    List,
    /// A change. One at a time.
    Change,
    /// A change that does not hold up others; the same `key` runs once at a time.
    Beside,
    /// A change that costs money: without an answer nobody knows whether it was paid.
    Payment,
}

struct Running<V> {
    key: String,
    asks: Asks,
    answer: Arc<Mutex<Option<End<V>>>>,
}

#[derive(Debug, Clone, Copy)]
struct Failed {
    times: u32,
    at: Instant,
    for_good: bool,
    /// The server says how long nobody may ask.
    at_least: Duration,
}

impl Failed {
    fn pause(self) -> Duration {
        retry_after(self.times).max(self.at_least)
    }
}

/// The questions of one view.
pub struct ViewWork<V> {
    running: Vec<Running<V>>,
    failed: HashMap<String, Failed>,
}

/// Where the answer to one question goes.
pub struct Slot<V>(Arc<Mutex<Option<End<V>>>>);

impl<V> Slot<V> {
    /// Hands the answer over.
    pub fn put(self, end: End<V>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(end);
    }
}

impl<V> Default for ViewWork<V> {
    fn default() -> Self {
        Self {
            running: Vec::new(),
            failed: HashMap::new(),
        }
    }
}

/// A copy of a view does not wait for what the view waits for.
impl<V> Clone for ViewWork<V> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl<V> fmt::Debug for ViewWork<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys = self.running.iter().map(|r| &r.key);
        f.debug_list().entries(keys).finish()
    }
}

impl<V> ViewWork<V> {
    /// Registers a question; `None` when the view has to wait for an earlier change first.
    pub fn begin(&mut self, asks: Asks, key: &str) -> Option<Slot<V>> {
        if asks == Asks::List {
            self.running
                .retain(|r| r.asks != Asks::List || r.key != key);
        } else if self.is_running(key) || (asks != Asks::Beside && self.is_busy()) {
            return None;
        }
        let answer = Arc::default();
        self.running.push(Running {
            key: key.to_owned(),
            asks,
            answer: Arc::clone(&answer),
        });
        Some(Slot(answer))
    }

    /// Whether a change is on its way.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        let holds_up = |r: &Running<V>| matches!(r.asks, Asks::Change | Asks::Payment);
        self.running.iter().any(holds_up)
    }

    /// Whether `key` is on its way: its button turns, its list loads.
    #[must_use]
    pub fn is_running(&self, key: &str) -> bool {
        self.running.iter().any(|r| r.key == key)
    }

    /// Whether nothing is on its way.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.running.is_empty()
    }

    /// How many questions are on their way.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.running.len()
    }

    /// Forgets the answer to `key` that is still to come, when it is a list.
    pub fn forget_list(&mut self, key: &str) {
        self.running
            .retain(|r| r.asks != Asks::List || r.key != key);
        self.failed.remove(key);
    }

    /// The answers that are there. A question that ended without one is told as such.
    pub fn take_ends(&mut self) -> Vec<End<V>> {
        let mut ends: Vec<End<V>> = Vec::new();
        let mut lost = Vec::new();
        self.running.retain(|running| {
            // The work holds the other handle until it has put the answer in: count first.
            let ended = Arc::strong_count(&running.answer) == 1;
            let mut answer = running
                .answer
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(end) = answer.take() {
                ends.push(end);
                return false;
            }
            if ended && running.asks != Asks::List {
                let payment = running.asks == Asks::Payment;
                ends.push(Box::new(move |_| {
                    Some(if payment {
                        user_error::payment_unknown_text()
                    } else {
                        user_error::no_answer_text()
                    })
                }));
            }
            if ended && running.asks == Asks::List {
                lost.push(running.key.clone());
            }
            !ended
        });
        // Its work ended in a panic: the next try waits, or it would be asked for in every frame.
        for key in lost {
            self.loaded(&key, Some(NO_ANSWER));
        }
        ends
    }

    /// Whether the list `key` is to be asked for now: it is not on its way, and it did not fail a
    /// moment ago.
    #[must_use]
    pub fn may_load(&self, key: &str) -> bool {
        !self.is_running(key)
            && self
                .failed
                .get(key)
                .is_none_or(|f| !f.for_good && f.at.elapsed() >= f.pause())
    }

    /// Notes how loading `key` ended. A list that failed is tried again, more and more seldom, and
    /// not at all when the server refused it.
    pub fn loaded(&mut self, key: &str, error: Option<&str>) {
        let Some(error) = error else {
            self.failed.remove(key);
            return;
        };
        let times = self.failed.get(key).map_or(0, |f| f.times) + 1;
        let failed = Failed {
            times,
            at: Instant::now(),
            for_good: !may_come_later(error),
            at_least: user_error::flood_wait(error),
        };
        self.failed.insert(key.to_owned(), failed);
    }

    /// When `key` is due again: the window has to be drawn then.
    #[must_use]
    pub fn due_in(&self, key: &str) -> Option<Duration> {
        let failed = self.failed.get(key).filter(|f| !f.for_good)?;
        Some(failed.pause().saturating_sub(failed.at.elapsed()))
    }

    /// The next look at `key` asks again, also after a refusal.
    pub fn retry_now(&mut self, key: &str) {
        self.failed.remove(key);
    }
}

/// A view with questions of its own.
pub trait HasWork: Sized + 'static {
    /// Its questions.
    fn work(&mut self) -> &mut ViewWork<Self>;

    /// Gives the view the answers that are there; returns the notes to show.
    fn settle(&mut self) -> Vec<String> {
        let ends = self.work().take_ends();
        ends.into_iter().filter_map(|end| end(self)).collect()
    }
}

/// Makes `$name(view, backend, asks, key, work, end)`: `work` asks the server in the background,
/// `end` gets the view and the answer. A backend without a server answers at once, and the note
/// of `end` is returned.
#[macro_export]
macro_rules! asks_server {
    ($(#[$meta:meta])* $vis:vis fn $name:ident, $backend:ty, $run:ident) => {
        $(#[$meta])*
        $vis fn $name<V, T>(
            view: &mut V,
            backend: $backend,
            asks: $crate::view_work::Asks,
            key: &str,
            work: impl FnOnce($backend) -> T + Send + 'static,
            end: impl FnOnce(&mut V, T) -> Option<String> + Send + 'static,
        ) -> Option<String>
        where
            V: $crate::view_work::HasWork,
            T: Send + 'static,
        {
            let slot = view.work().begin(asks, key)?;
            let job: Box<dyn FnOnce($backend) + Send> = Box::new(move |backend| {
                let answer = work(backend);
                slot.put(Box::new(move |view| end(view, answer)));
            });
            let job = backend.$run(job)?;
            job(backend);
            view.settle().pop()
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct View {
        shown: i32,
        work: ViewWork<Self>,
    }

    impl HasWork for View {
        fn work(&mut self) -> &mut ViewWork<Self> {
            &mut self.work
        }
    }

    fn shows(number: i32) -> End<View> {
        Box::new(move |view| {
            view.shown = number;
            None
        })
    }

    #[test]
    fn a_second_click_waits_for_the_first_one() {
        let mut view = View::default();
        let first = view.work.begin(Asks::Payment, "pay").expect("free");
        assert!(view.work.begin(Asks::Payment, "pay").is_none());
        assert!(view.work.begin(Asks::Change, "other").is_none());
        assert!(view.settle().is_empty());
        first.put(shows(1));
        view.settle();
        assert_eq!(view.shown, 1);
        assert!(view.work.begin(Asks::Change, "other").is_some());
    }

    #[test]
    fn the_last_question_for_a_list_counts() {
        let mut view = View::default();
        let old = view.work.begin(Asks::List, "gifts").expect("free");
        let new = view.work.begin(Asks::List, "gifts").expect("a list");
        new.put(shows(2));
        view.settle();
        old.put(shows(1));
        view.settle();
        assert_eq!(view.shown, 2);
        assert!(view.work.is_idle());
    }

    #[test]
    fn a_payment_that_ends_without_an_answer_is_not_known() {
        let mut view = View::default();
        drop(view.work.begin(Asks::Payment, "pay"));
        assert_eq!(view.settle(), [user_error::payment_unknown_text()]);
        assert!(view.work.is_idle());
    }

    #[test]
    fn a_list_whose_work_ended_without_an_answer_is_not_asked_for_at_once() {
        let mut view = View::default();
        drop(view.work.begin(Asks::List, "list"));
        assert!(view.settle().is_empty());
        assert!(!view.work.may_load("list"));
        assert!(view.work.due_in("list").is_some(), "but later");
    }

    #[test]
    fn a_flood_wait_is_waited_for() {
        let mut work = ViewWork::<View>::default();
        let flood =
            tg_api::ApiError::Invocation(tg_api::RpcError::new(420, "FLOOD_WAIT_300").into());
        work.loaded("list", Some(&flood.to_string()));
        assert!(work.due_in("list").expect("later") > Duration::from_secs(290));
    }

    #[test]
    fn a_list_that_fails_is_asked_for_less_and_less_and_a_refused_one_not_again() {
        let mut work = ViewWork::<View>::default();
        assert!(work.may_load("list"));
        work.loaded("list", Some("request timed out after 10s"));
        assert!(!work.may_load("list"));
        let first = work.due_in("list").expect("tried again");
        work.loaded("list", Some("request timed out after 10s"));
        assert!(work.due_in("list").expect("tried again") > first);
        let refusal =
            tg_api::ApiError::Invocation(tg_api::RpcError::new(400, "PEER_ID_INVALID").into());
        work.loaded("list", Some(&refusal.to_string()));
        assert!(!work.may_load("list") && work.due_in("list").is_none());
        work.retry_now("list");
        assert!(work.may_load("list"));
        let waits: Vec<u64> = (1..=8).map(|times| retry_after(times).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 32, 64, 64, 64]);
    }
}
