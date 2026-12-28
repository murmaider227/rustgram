//! All integration tests of `tg-data` in one program, so the crate is linked once and not once per file.
//!
//! A new test file goes into this folder and gets a `mod` line here. A file directly in `tests/` still works
//! but is linked into a program of its own; use that only for a test that needs its own process.

mod dialog_list_order;
mod dialogs_and_filters;
mod existing_pages;
mod ids;
mod peers_and_messages;
mod service_changes;
mod unread_counts;
mod unread_overflow;
mod updates_fsm;
mod updates_resilience;
mod web_pages;
