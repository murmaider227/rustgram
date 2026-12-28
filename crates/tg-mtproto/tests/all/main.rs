//! All integration tests of `tg-mtproto` in one program, so the crate is linked once and not once per file.
//!
//! A new test file goes into this folder and gets a `mod` line here. A file directly in `tests/` still works
//! but is linked into a program of its own; use that only for a test that needs its own process.

mod idle_sessions;
mod mtproto_conformance;
mod mtproto_tests;
mod receive_budget;
mod wave11_destroy_answers;
mod wave6_session;
mod wave6_timing;
mod wave7_session;
mod wave7_web_proxy_frames;
mod wave8_auth_transfer;
mod wave9_net_watchdog;
mod wave9_reinit_lang;
