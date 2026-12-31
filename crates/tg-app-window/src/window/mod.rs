//! Window shell subsystem porting `Telegram/SourceFiles/window/`, `mainwindow.cpp`, and `mainwidget.cpp`.

pub mod adaptive;
mod box_helpers;
pub mod chat_preview;
mod chat_window_drafts;
mod chat_window_files;
mod chat_window_lists;
pub mod connecting_widget;
pub mod controller;
pub mod deep_links;
mod dialogs_questions;
pub mod dialogs_snapshot;
mod field_helpers;
pub mod info_layer;
pub mod interface_scale;
pub mod layer_stack;
pub mod lock_widgets;
pub mod main_menu;
pub mod main_widget;
pub mod media_fullscreen;
mod next_unread;
mod one_player;
pub mod peer_menu_actions;
pub use tg_app_core::core_types::platform_call;
pub mod platform_shell;
pub mod round_corners;
#[cfg(test)]
mod screenshots;
pub mod section;
pub mod security_policy;
pub mod session_controller;
pub mod shortcuts_wiring;
#[cfg(test)]
mod showcase_shots;
#[cfg(test)]
mod tests_info_layer;
#[cfg(test)]
mod tests_notes;
#[cfg(test)]
mod tests_share_topics;
#[cfg(test)]
mod tests_undo;
#[cfg(test)]
mod tests_w8_screens;
mod undo_toast;
