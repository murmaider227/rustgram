//! Finds requests the thread that draws the window waits for: with a slow server the whole window
//! would stand still until the answer or the time limit.
//!
//! A thread is marked with [`mark`]; [`waits_for`] is called where a request is polled, so it runs
//! on the marked thread only when that thread itself waits for the answer. Requests sent in the
//! background are polled by the threads of the runtime. Nobody watches outside of tests.

use std::cell::Cell;
use std::sync::OnceLock;

thread_local! {
    static DRAWS: Cell<bool> = const { Cell::new(false) };
}

static WATCH: OnceLock<fn(&'static str)> = OnceLock::new();

/// Marks this thread as one that draws, or takes the mark away; returns what it was before.
pub fn mark(draws: bool) -> bool {
    DRAWS.replace(draws)
}

/// Whether this thread is marked as one that draws.
#[must_use]
pub fn is_marked() -> bool {
    DRAWS.get()
}

/// Calls `watch` with the name of each request a marked thread waits for. The first call counts.
pub fn watch(watch: fn(&'static str)) {
    let _ = WATCH.set(watch);
}

/// This thread is about to wait for the answer to `request`.
pub fn waits_for(request: &'static str) {
    if let Some(watch) = WATCH.get()
        && is_marked()
    {
        watch(request);
    }
}
