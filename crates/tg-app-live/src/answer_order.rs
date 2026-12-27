//! Answers of the send / edit / delete lane are taken in the order of the clicks.
//!
//! The lane answers one request after another, but each answer has its own task, and the tasks
//! would write to the session in the order they get its lock. A [`Turn`] is taken together with
//! the place in the lane; a task goes on once all turns before its own have ended.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{oneshot, watch};

#[derive(Default)]
struct Lane {
    last: u64,
    /// Ends with the last turn taken.
    tail: Option<oneshot::Receiver<()>>,
}

struct Inner {
    lane: Mutex<Lane>,
    ended: AtomicU64,
    closing: watch::Sender<bool>,
}

/// The turns of one session.
#[derive(Clone)]
pub(crate) struct Turns(Arc<Inner>);

impl Default for Turns {
    fn default() -> Self {
        Self(Arc::new(Inner {
            lane: Mutex::default(),
            ended: AtomicU64::new(0),
            closing: watch::Sender::new(false),
        }))
    }
}

impl Turns {
    /// Runs `queue`, which puts one request into the lane, and takes the turn for its answer.
    pub(crate) fn enter<T>(&self, queue: impl FnOnce() -> T) -> (Turn, T) {
        // Held over `queue`: turns and places in the lane have the same order.
        let mut lane = self.0.lane.lock().unwrap_or_else(PoisonError::into_inner);
        let queued = queue();
        lane.last += 1;
        let (done, tail) = oneshot::channel();
        let turn = Turn {
            number: lane.last,
            previous: lane.tail.replace(tail),
            turns: self.clone(),
            _done: Some(done),
        };
        (turn, queued)
    }

    /// For something that never reached the lane: it waits for nothing.
    pub(crate) fn outside(&self) -> Turn {
        Turn {
            number: 0,
            previous: None,
            turns: self.clone(),
            _done: None,
        }
    }

    /// The last turn that ended; all before it have ended too.
    pub(crate) fn ended(&self) -> u64 {
        self.0.ended.load(Ordering::Acquire)
    }

    /// The application closes: requests that wait are refused while an earlier one has no answer,
    /// so nobody waits for a turn any more.
    pub(crate) fn close(&self) {
        self.0.closing.send_replace(true);
    }
}

/// The turn of one answer; dropping it ends it.
pub(crate) struct Turn {
    number: u64,
    previous: Option<oneshot::Receiver<()>>,
    turns: Turns,
    /// Never sent: dropping it wakes the next turn.
    _done: Option<oneshot::Sender<()>>,
}

impl Turn {
    /// `0` for something outside the lane.
    pub(crate) const fn number(&self) -> u64 {
        self.number
    }

    /// Resolves when all turns before this one have ended.
    pub(crate) async fn come(&mut self) {
        let Some(previous) = self.previous.take() else {
            return;
        };
        let mut closing = self.turns.0.closing.subscribe();
        tokio::select! {
            // The sender is dropped, never sent: either way the turn before is over.
            _ = previous => {}
            _ = closing.wait_for(|closing| *closing) => {}
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.turns.0.ended.fetch_max(self.number, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_turn_comes_when_the_ones_before_have_ended() {
        let turns = Turns::default();
        let (first, ()) = turns.enter(|| ());
        let (mut second, ()) = turns.enter(|| ());
        turns.outside().come().await;
        assert_eq!(turns.ended(), 0);
        {
            let mut early = std::pin::pin!(second.come());
            let soon = std::time::Duration::from_millis(20);
            assert!(tokio::time::timeout(soon, &mut early).await.is_err());
            drop(first);
            early.await;
        }
        assert_eq!(turns.ended(), 1);
        drop(second);
        assert_eq!(turns.ended(), 2);
    }

    #[tokio::test]
    async fn nobody_waits_for_a_turn_when_the_application_closes() {
        let turns = Turns::default();
        let (_first, ()) = turns.enter(|| ());
        let (mut second, ()) = turns.enter(|| ());
        turns.close();
        second.come().await;
    }
}
