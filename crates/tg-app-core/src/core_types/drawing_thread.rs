//! Finds requests the thread that draws the window waits for: with a slow server the whole window
//! would stand still until the answer or the time limit.
//!
//! A thread is marked with [`mark`]; [`waits_for`] is called where a request is polled, so it runs
//! on the marked thread only when that thread itself waits for the answer. Requests sent in the
//! background are polled by the threads of the runtime. Nobody watches outside of tests.

use std::cell::Cell;
use std::future::Future;
use std::sync::OnceLock;

thread_local! {
    static DRAWS: Cell<bool> = const { Cell::new(false) };
    static NAMED: Cell<u64> = const { Cell::new(0) };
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
        NAMED.set(NAMED.get() + 1);
        watch(request);
    }
}

/// Runs `work`, for which this marked thread is going to wait. When it does not end at once and no
/// request in it called [`waits_for`], as one that a task of the runtime sends, `work` itself is
/// what is waited for: its name says where it was written.
pub async fn watched<F: Future>(work: F) -> F::Output {
    let mut work = std::pin::pin!(work);
    let mut named = false;
    std::future::poll_fn(move |cx| {
        let before = NAMED.get();
        let polled = work.as_mut().poll(cx);
        named |= NAMED.get() != before;
        if polled.is_pending() && !named {
            named = true;
            waits_for(std::any::type_name::<F>());
        }
        polled
    })
    .await
}

/// Waits without a request in the window, by the function they are in.
const HARMLESS: &[(&str, &[&str])] = &[
    (
        "the data of the session is free in a moment",
        &["mark_media_read"],
    ),
    (
        "asked of the session itself",
        &[
            "init_channel_pts",
            "seed_updates_pts",
            "updates_channel_pts",
            "updates_common_pts",
        ],
    ),
    ("the program closes, with a time limit", &["finish_drafts"]),
    (
        "called by the threads that play a file; the tests call them too",
        &["download_all", "read_range"],
    ),
];

/// `messages.sendVote` for `tg_tl::generated::functions::messages::SendVote`.
///
/// A wait without a request of its own ([`watched`]) is named after the function it
/// was written in.
#[must_use]
pub fn short_name(request: &str) -> String {
    let request = &without_types(request);
    let mut parts = request.rsplit("::").filter(|part| !part.is_empty());
    let name = parts.next().unwrap_or_default();
    let mut letters = name.chars();
    let name: String = letters
        .next()
        .map(|first| first.to_ascii_lowercase())
        .into_iter()
        .chain(letters)
        .collect();
    match parts.next() {
        Some("functions") | None => name,
        Some(space) => format!("{space}.{name}"),
    }
}

/// `a::Session::load` for `<a::Session>::load<B, C>::{{closure}}`.
fn without_types(name: &str) -> String {
    let name = name.trim_end_matches("::{{closure}}");
    // The type a method belongs to.
    let (owner, rest) = match name.strip_prefix('<').and_then(|n| n.rsplit_once(">::")) {
        Some((owner, rest)) if !rest.contains('>') => (owner, format!("::{rest}")),
        _ => ("", name.to_owned()),
    };
    let plain = |name: &str| {
        let mut depth = 0_i32;
        let mut plain = String::new();
        for letter in name.chars() {
            match letter {
                '<' => depth += 1,
                '>' => depth -= 1,
                _ if depth == 0 => plain.push(letter),
                _ => {}
            }
        }
        plain
    };
    plain(owner.split(" as ").next().unwrap_or_default()) + &plain(&rest)
}

/// The name of `request`, unless it is one of the waits that end in a moment.
#[must_use]
pub fn harmful(request: &str) -> Option<String> {
    let name = short_name(request);
    let function = name.rsplit('.').next().unwrap_or_default();
    let is_harmless = HARMLESS.iter().any(|(_, names)| names.contains(&function));
    (!is_harmless).then_some(name)
}

/// The mark of [`draws`], taken away when the frame is drawn.
#[derive(Debug)]
pub struct Drawing(bool);

impl Drop for Drawing {
    fn drop(&mut self) {
        mark(self.0);
    }
}

/// This thread draws the window until the value is dropped.
#[must_use]
pub fn draws() -> Drawing {
    Drawing(mark(true))
}

/// From now on a test fails when a frame waits for a request.
pub fn refuse_waits() {
    watch(|request| {
        let name = harmful(request);
        assert!(
            name.is_none(),
            "the thread that draws the window waits for {}: send it in the background",
            name.unwrap_or_default()
        );
    });
}
