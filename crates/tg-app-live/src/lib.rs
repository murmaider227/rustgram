//! `tg-app-live`: Layer-1 live MTProto/RPC session backend crate (depends ONLY on `tg-app-core`).

pub mod admin;
mod animated_emoji;
mod answer_order;
pub mod app_config;
mod article_drafts;
mod article_saves;
pub mod auto_download_gate;
mod background_deletes;
mod background_edits;
mod background_sends;
mod bot_answers;
pub mod bots;
mod box_work;
pub mod bridge;
pub mod business;
pub mod calls;
pub mod channel_mgmt;
mod chat_actions;
pub mod chat_helpers;
pub mod chat_import;
pub mod chat_l233;
mod chat_list_actions;
pub mod chat_search;
pub mod chatlists;
pub mod clipboard_files;
pub mod cloud_blob_source;
pub mod communities;
pub mod compose_ai;
pub mod compose_extras;
pub mod contacts_extras;
pub mod convert;
mod custom_emoji_loader;
pub mod deep_links;
pub mod dialogs_actions;
mod dialogs_delete;
mod dialogs_loading;
pub mod dice_pack;
mod emoji_memory;
pub mod emoji_pack;
pub mod engagement;
mod exit_drafts;
pub mod export;
pub mod geo_map;
mod gift_facts;
mod gift_stickers;
pub mod history_sections;
pub mod inline_bot_query;
pub mod inline_reactions;
mod joined_line;
mod kept_sends;
pub mod langpack;
pub mod layer233_extras;
mod link_answers;
mod list_loads;
pub mod live_extras;
mod local_drafts;
mod local_fields;
pub mod media;
pub mod media_cache;
pub mod media_download;
mod message_actions;
mod money;
pub mod music_send;
mod notify_sounds;
mod notify_sync;
mod old_part;
mod open_at_unread;
mod open_chat_prefetch;
mod optimistic_send;
mod own_profile;
pub mod paid_messages;
mod paid_reactions;
mod parallel_rpc;
pub mod passkeys;
pub mod passport_upload;
pub mod payments;
pub mod peer_accent;
pub mod peer_emoji_status;
mod peer_gifts;
pub mod peer_menu_caps;
mod poll_attachment;
pub mod polls_stats;
pub mod preview_text;
pub mod profile_extras;
pub mod profile_info_extras;
mod profile_offers;
mod profile_photos;
pub mod proxy;
mod reaction_notices;
pub mod read_metrics;
mod removal_hold;
pub mod reply_preview;
pub mod reply_targets;
pub mod rich_message;
mod saved_downloads;
mod saved_music;
pub mod search_and_info;
mod section_sends;
mod send_rights;
pub mod sender_badge;
mod sent_media_cache;
pub mod service_texts;
pub mod session;
pub mod settings_extra;
mod settings_reads;
pub mod settings_sync;
pub mod star_gifts;
pub mod stats;
pub mod sticker_owner;
mod sticker_searches;
pub mod sticker_set_thumbs;
pub mod stickers_reactions_extras;
pub mod stories;
mod stream_fill;
pub mod suggestions;
pub mod summary;
pub mod themes;
pub mod toggling_media;
pub mod transcribe;
mod transfers;
mod ttl_media;
mod typing_expiry;
mod ui_reads;
mod ui_rpc_queue;
pub mod upload;
pub mod userpic_images;
pub mod video_userpic;
mod view_reports;
pub mod wallet;
mod web_download;
pub mod web_page_view;
mod web_page_waits;
pub mod web_proxy_carrier;
pub mod web_thumb;
pub mod webview;
pub mod widgets;
#[cfg(test)]
mod window_waits;
pub mod wp40_polish;
pub mod wp52_ux_extras;

#[cfg(test)]
mod tests_account_conformance;
#[cfg(test)]
mod tests_alpha2_photo_size;
#[cfg(test)]
mod tests_animated_emoji;
#[cfg(test)]
mod tests_background_sends;
#[cfg(test)]
mod tests_bots_miniapps;
#[cfg(test)]
mod tests_box_questions;
#[cfg(test)]
mod tests_box_work;
#[cfg(test)]
mod tests_business_themes_conformance;
#[cfg(test)]
mod tests_calls_polls_extras;
#[cfg(test)]
mod tests_channel_mgmt;
#[cfg(test)]
mod tests_chat_actions;
#[cfg(test)]
mod tests_chat_helpers;
#[cfg(test)]
mod tests_chat_waits;
#[cfg(test)]
mod tests_communities;
#[cfg(test)]
mod tests_connection_status;
#[cfg(test)]
mod tests_contacts_extras;
#[cfg(test)]
mod tests_custom_emoji_loader;
#[cfg(test)]
mod tests_dialogs_paging;
#[cfg(test)]
mod tests_dropped_rpc_errors;
#[cfg(test)]
mod tests_engagement;
#[cfg(test)]
mod tests_existing_pages;
#[cfg(test)]
mod tests_first_open;
#[cfg(test)]
mod tests_fu7a_pts_pagination;
#[cfg(test)]
mod tests_history_clear_ticks;
#[cfg(test)]
mod tests_history_gaps;
#[cfg(test)]
mod tests_history_live_diag;
#[cfg(test)]
mod tests_history_sections;
#[cfg(test)]
mod tests_later_answers;
#[cfg(test)]
mod tests_layer233_extras;
#[cfg(test)]
mod tests_list_pages;
#[cfg(test)]
mod tests_lists_review;
#[cfg(test)]
mod tests_live_wiring_gaps;
#[cfg(test)]
mod tests_local_drafts;
#[cfg(test)]
mod tests_lock_order;
#[cfg(test)]
mod tests_media_cache;
#[cfg(test)]
mod tests_money;
#[cfg(test)]
mod tests_music_attach;
#[cfg(test)]
mod tests_nonblocking;
#[cfg(test)]
mod tests_old_part;
#[cfg(test)]
mod tests_optimistic_send;
#[cfg(test)]
mod tests_own_profile;
#[cfg(test)]
mod tests_paid_reactions;
#[cfg(test)]
mod tests_payment_pictures;
#[cfg(test)]
mod tests_payments_passport;
#[cfg(test)]
mod tests_peer_gifts;
#[cfg(test)]
mod tests_peer_management;
#[cfg(test)]
mod tests_peer_menu_caps;
#[cfg(test)]
mod tests_people;
#[cfg(test)]
mod tests_place_pages;
#[cfg(test)]
mod tests_poll_attachment;
#[cfg(test)]
mod tests_preview_spoilers;
#[cfg(test)]
mod tests_privacy_rules;
#[cfg(test)]
mod tests_profile_extras;
#[cfg(test)]
mod tests_profile_info_extras;
#[cfg(test)]
mod tests_pts_feed_remaining;
#[cfg(test)]
mod tests_public_groups;
#[cfg(test)]
mod tests_react_older;
#[cfg(test)]
mod tests_removal_hold;
#[cfg(test)]
mod tests_reply_preview;
#[cfg(test)]
mod tests_reply_preview_wave4;
#[cfg(test)]
mod tests_reply_targets;
#[cfg(test)]
mod tests_restricted;
#[cfg(test)]
mod tests_rich_ai_paid_msgs;
#[cfg(test)]
mod tests_rich_message;
#[cfg(test)]
mod tests_rpc_updates_routing;
#[cfg(test)]
mod tests_saved_messages_side;
#[cfg(test)]
mod tests_search_and_info;
#[cfg(test)]
mod tests_search_topics_conformance;
#[cfg(test)]
mod tests_seca;
#[cfg(test)]
mod tests_section_sends;
#[cfg(test)]
mod tests_service_texts;
#[cfg(test)]
mod tests_settings_extra;
#[cfg(test)]
mod tests_settings_reads;
#[cfg(test)]
mod tests_settings_work;
#[cfg(test)]
mod tests_settings_writes;
#[cfg(test)]
mod tests_spoiler_entities;
#[cfg(test)]
mod tests_sticker_owner;
#[cfg(test)]
mod tests_sticker_set_click;
#[cfg(test)]
mod tests_stickers_reactions_extras;
#[cfg(test)]
mod tests_storage_wiring;
#[cfg(test)]
mod tests_stories_channels_conformance;
#[cfg(test)]
mod tests_story_waits;
#[cfg(test)]
mod tests_tgb3136_row_spoilers;
#[cfg(test)]
mod tests_todo_service_updates;
#[cfg(test)]
mod tests_topic_icons;
#[cfg(test)]
mod tests_transcribe;
#[cfg(test)]
mod tests_ttl_media;
#[cfg(test)]
mod tests_ui_reads;
#[cfg(test)]
mod tests_uip4_f;
#[cfg(test)]
mod tests_uip_f;
#[cfg(test)]
mod tests_unified_pts;
#[cfg(test)]
mod tests_unread_badges;
#[cfg(test)]
mod tests_upload;
#[cfg(test)]
mod tests_wallet_mtproto;
#[cfg(test)]
mod tests_web_pages;
#[cfg(test)]
mod tests_wp52_ux_extras;
#[cfg(test)]
mod tests_wp71_live_wiring;
#[cfg(test)]
mod tests_wp74_async_and_models;
#[cfg(test)]
mod tests_wp77_data_live;

pub use bridge::{LiveBridgeState, LiveRuntimeBridge, RuntimeBridgedRpc};
pub use calls::TelegramBroadcastChunkLoader;
pub use cloud_blob_source::TelegramCloudBlobSource;
pub use history_sections::{
    DiscussionReadState, ForumTopicEdit, LiveForwardOptions, LivePollOptions,
};
pub use langpack::{LiveLangPackHandle, SetLanguageLinkOutcome};
pub use media::{
    LiveAudioDataSource, LivePlaylistProvider, ResolvedMediaLocation, TelegramMediaInvoker,
    TelegramRangeLoader, TelegramStreamChunkProvider, UpdatedFileReferences,
    document_thumb_location, download_file_bytes, download_file_bytes_async,
    download_file_bytes_with_progress_async, download_file_bytes_with_refresh_async,
    is_file_reference_error, refresh_file_reference_async,
};
pub use media_cache::LiveMediaCache;
pub use proxy::{
    LiveProxyController, ProxyIndicatorState, format_proxy_connection_status,
    map_mtproto_connection_state, proxy_indicator_state,
};
pub use session::{LiveSession, LiveSessionHandle, start_mtproto_erased_on};
pub use tg_app_core::core_types::erased_rpc::{ErasedRpcClient, RawRpcClient};
pub use tg_wallet::reqwest_proxies;
pub use webview::{ProlongWebViewHandle, tl_page_to_iv_page, tl_webpage_to_iv_page};
