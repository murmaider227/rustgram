//! All integration tests of `tg-session` in one program, so the crate is linked once and not once per file.
//!
//! A new test file goes into this folder and gets a `mod` line here. A file directly in `tests/` still works
//! but is linked into a program of its own; use that only for a test that needs its own process.

mod account_security_conformance;
mod actor_concurrency;
mod bots_miniapps_conformance;
mod calls_conformance;
mod channel_mgmt_conformance;
mod channels_admin_conformance;
mod dialogs_peers_conformance;
mod file_transfer_conformance;
mod login_session_conformance;
mod messages_updates_conformance;
mod multi_account;
mod payments_passport_conformance;
mod proxy_integration;
mod search_topics_conformance;
mod sec3_self_user;
mod session_integration;
mod startup_auth_logout;
mod stickers_sync_conformance;
mod stories_conformance;
mod test_dc_smoke_live;
mod test_dc_smoke_regressions;
mod unified_update_state_conformance;
mod updates_lifecycle;
