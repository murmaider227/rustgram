//! Fails a test when the thread that draws the window waits for a request (tests only).
//!
//! [`crate::LiveSession::new`] marks the thread of the test: it calls the session as the window
//! does. A request sent in the background is polled by a thread of the runtime and never gets here.
//!
//! [`OPEN`] lists the requests that are still waited for, with the reason. Whoever moves one to the
//! background takes it out of the list; a request that is not in it must not be waited for at all.
//! Inside [`while_drawing`] the list does not count: tests of an action that is done use it, so
//! that the action cannot go back to a request that some other action still waits for.

use std::cell::Cell;

use tg_app_core::core_types::drawing_thread;

/// Requests that are still waited for: why, and their names.
const OPEN: &[(&str, &[&str])] = &[(
    "a message a chat is about to show or play, when it is not loaded",
    &["LiveSession.ensure_history_loaded"],
)];

thread_local! {
    static STRICT: Cell<bool> = const { Cell::new(false) };
    /// The test calls the request functions where the app runs them.
    static BACKGROUND: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread of a test stands for one of the background.
pub(crate) fn is_background() -> bool {
    BACKGROUND.get()
}

/// The whole test calls request functions as the background does: they wait for their answers. Put
/// it before the session is made.
pub(crate) fn as_background() -> AsBackground {
    drawing_thread::mark(false);
    AsBackground(BACKGROUND.replace(true))
}

pub(crate) struct AsBackground(bool);

impl Drop for AsBackground {
    fn drop(&mut self) {
        BACKGROUND.set(self.0);
    }
}

/// This thread is one that draws from now on. Threads of a runtime are not: the background work
/// runs on them.
pub(crate) fn watch_this_thread() {
    if is_background() || tokio::runtime::Handle::try_current().is_ok() {
        return;
    }
    drawing_thread::watch(refuse);
    drawing_thread::mark(true);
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
/// A wait without a request of its own ([`drawing_thread::watched`]) is named after the function it
/// was written in.
fn short_name(request: &str) -> String {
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

fn is_open(name: &str) -> bool {
    OPEN.iter().any(|(_, names)| names.contains(&name))
}

fn refuse(request: &'static str) {
    let name = short_name(request);
    let function = name.rsplit('.').next().unwrap_or_default();
    if HARMLESS.iter().any(|(_, names)| names.contains(&function)) {
        return;
    }
    assert!(
        !STRICT.get() && is_open(&name),
        "the thread that draws the window waits for {name}: send it in the background"
    );
}

/// Runs `action` as the window does; a request it waits for fails the test, whatever [`OPEN`] says.
pub(crate) fn while_drawing<T>(action: impl FnOnce() -> T) -> T {
    struct Restore(bool, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            drawing_thread::mark(self.0);
            STRICT.set(self.1);
        }
    }
    drawing_thread::watch(refuse);
    let _restore = Restore(drawing_thread::mark(true), STRICT.replace(true));
    action()
}

/// Runs a request function where the app runs it: not on the thread that draws.
pub(crate) fn in_background<T: Send>(ask: impl FnOnce() -> T + Send) -> T {
    let ask = || {
        let _background = as_background();
        ask()
    };
    std::thread::scope(|scope| scope.spawn(ask).join().expect("background thread"))
}

/// What a list shows once the server has sent it: read as the window does, which starts the
/// request, and once more after the answer.
pub(crate) fn once_loaded<T>(live: &crate::LiveSession, read: impl Fn() -> T) -> T {
    let _ = read();
    let limit = std::time::Duration::from_secs(20);
    assert!(live.wait_for_lists(limit) && live.wait_settings_reads(limit));
    read()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_named_as_telegram_names_it() {
        assert_eq!(
            short_name("tg_tl::generated::functions::messages::SendVote"),
            "messages.sendVote"
        );
    }

    #[test]
    fn a_wait_without_a_request_is_named_after_its_function() {
        for (name, short) in [
            ("a::chatlists::load::{{closure}}", "chatlists.load"),
            (
                "a::chatlists::load<b::C, d::E<f::G>>::{{closure}}",
                "chatlists.load",
            ),
            (
                "<a::session::LiveSession>::load::{{closure}}",
                "LiveSession.load",
            ),
            (
                "<a::Files<b::C> as d::Reads>::read_range::{{closure}}",
                "Files.read_range",
            ),
            (
                "a::upload::<impl a::LiveSession>::send::{{closure}}",
                "upload.send",
            ),
        ] {
            assert_eq!(short_name(name), short);
        }
    }

    /// The request is sent by a task of the runtime: only the wait for the task is seen here.
    #[test]
    #[should_panic(expected = "waits for tests.")]
    fn a_request_that_a_task_sends_is_a_wait_too() {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        while_drawing(|| {
            crate::media::block_on_runtime(runtime.handle(), async {
                let task = tokio::spawn(tokio::time::sleep(std::time::Duration::from_millis(50)));
                task.await
            })
        })
        .expect("the task");
    }

    #[test]
    #[should_panic(expected = "waits for messages.sendVote")]
    fn an_action_that_waits_for_its_request_fails_the_test() {
        while_drawing(|| drawing_thread::waits_for("functions::messages::SendVote"));
    }

    #[test]
    #[should_panic(expected = "waits for messages.thisIsNew")]
    fn a_new_request_that_is_waited_for_fails_every_test() {
        watch_this_thread();
        drawing_thread::waits_for("functions::messages::ThisIsNew");
    }

    #[test]
    fn requests_of_the_background_and_open_ones_are_let_through() {
        watch_this_thread();
        drawing_thread::waits_for("session::LiveSession::ensure_history_loaded");
        let other = std::thread::spawn(|| drawing_thread::waits_for("functions::x::Y"));
        other.join().expect("a thread that does not draw may wait");
    }

    #[test]
    fn every_open_request_has_a_reason_and_is_listed_once() {
        let mut all: Vec<_> = OPEN.iter().flat_map(|(_, names)| *names).collect();
        assert!(
            OPEN.iter()
                .all(|(why, names)| !why.is_empty() && !names.is_empty())
        );
        let listed = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), listed);
    }
}
