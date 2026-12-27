//! All integration tests of `tg-api` in one program, so the crate is linked once and not once per file.
//!
//! A new test file goes into this folder and gets a `mod` line here. A file directly in `tests/` still works
//! but is linked into a program of its own; use that only for a test that needs its own process.

#[path = "../common/mod.rs"]
mod common;

mod chat_look;
mod conversions;
mod draft_flush_failure;
mod entity_bounds;
mod full_notify_settings;
mod lang;
mod login_flows;
mod message_split;
mod messaging_and_sync;
mod msg_id_to_tl;
mod peer_color_index;
mod quick_replies_count;
mod response_topics;
mod rpc_error_text;
mod sticker_owner_actions;
mod updates_resilience;
mod wave4_reply_media;
mod webpage_media;
