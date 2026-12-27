//! All integration tests of `tg-history` in one program, so the crate is linked once and not once per file.
//!
//! A new test file goes into this folder and gets a `mod` line here. A file directly in `tests/` still works
//! but is linked into a program of its own; use that only for a test that needs its own process.

mod bubble_layout_tests;
mod extreme_media_dims;
mod grouped_hostile_sizes;
mod large_emoji_layout;
mod layout_tests;
mod photo_size_tests;
mod reactions_placement_tests;
mod round_video_layout;
mod short_message_time;
mod sticker_time_layout;
