//! View-once and timed media: downloaded only when opened, never written to disk, forgotten when
//! it expires (tdesktop 121899bf).

use std::sync::atomic::Ordering;

use tempfile::TempDir;
use tg_app_core::core_types::dto::inline_media::{PhotoLoadState, VoiceLoadState};
use tg_data::{DocumentId, MsgId, PeerId, TextWithEntities, UserId};
use tokio::runtime::Runtime;

use super::super::tests_actor::{CountingRpc, keyed_cache, photo_key, sample_photo, wait_for};
use super::*;

const TAG: MediaCacheTag = MediaCacheTag::Photo;

fn ttl_photo(id: u64) -> PhotoData {
    PhotoData {
        ttl_seconds: Some(i32::MAX),
        ..sample_photo(id, 4)
    }
}

fn round_video(id: u64) -> DocumentData {
    DocumentData {
        id: DocumentId(id),
        dc_id: 2,
        size: 4,
        kind: DocumentKind::RoundVideo,
        ttl_seconds: Some(i32::MAX),
        ..DocumentData::default()
    }
}

fn message(media: MessageMedia) -> Message {
    let peer = PeerId::from_user(UserId(5));
    let text = TextWithEntities::plain(String::new());
    let mut msg = Message::new_text(peer, MsgId(1), None, 1_760_000_000, text.clone());
    msg.content = MessageContent::Regular { text, media };
    msg
}

/// What a new process finds on disk under `key`.
fn on_disk(cache: LiveMediaCache, dir: &TempDir, key: &str) -> Option<Vec<u8>> {
    // The queued writes and removals are done once the thread answers.
    let _ = cache.stats();
    drop(cache);
    keyed_cache(dir.path()).get_blob(key)
}

#[test]
fn a_view_once_photo_downloads_on_request_and_stays_in_memory() {
    let dir = TempDir::new().expect("tempdir");
    let cache = keyed_cache(dir.path());
    let rt = Runtime::new().expect("runtime");
    let rpc = CountingRpc::new(b"PIC!".to_vec());
    let bridge = Arc::new(LiveBridgeState::default());
    let photo = ttl_photo(41);
    let key = photo_key(&photo);
    let msg = message(MessageMedia::Photo(Box::new(photo)));
    let load = || {
        cache
            .inline_media_descriptor_for_message(&msg, &rpc, rt.handle(), &bridge)
            .and_then(|desc| desc.photo_load)
    };

    assert!(matches!(load(), Some(PhotoLoadState::NotLoaded)));
    assert_eq!(
        rpc.get_file_calls.load(Ordering::SeqCst),
        0,
        "not by itself"
    );

    cache.start_media_download_for_message(&msg, None, &rpc, rt.handle(), &bridge);
    assert!(wait_for(|| matches!(
        load(),
        Some(PhotoLoadState::Ready { .. })
    )));
    assert_eq!(on_disk(cache, &dir, &key), None);
}

#[test]
fn a_view_once_round_video_does_not_autoplay_or_load_a_thumbnail() {
    let dir = TempDir::new().expect("tempdir");
    let cache = keyed_cache(dir.path());
    let rt = Runtime::new().expect("runtime");
    let rpc = CountingRpc::new(b"CLIP".to_vec());
    let bridge = Arc::new(LiveBridgeState::default());
    let mut doc = round_video(42);
    doc.thumbs = sample_photo(1, 4).sizes;
    let msg = message(MessageMedia::Document(Box::new(doc)));
    let desc = cache
        .inline_media_descriptor_for_message(&msg, &rpc, rt.handle(), &bridge)
        .expect("descriptor");
    assert_eq!(desc.voice_load, Some(VoiceLoadState::NotLoaded));
    assert!(desc.photo_load.is_none());
    assert_eq!(rpc.get_file_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn copies_of_an_older_version_are_deleted() {
    let dir = TempDir::new().expect("tempdir");
    let doc = round_video(43);
    let key = document_cache_key(2, 43);
    let cache = keyed_cache(dir.path());
    cache.put_blob(&key, TAG, b"CLIP").expect("old copy");

    let streamed = dir.path().join("streamed");
    fs::create_dir_all(&streamed).expect("streamed folder");
    let account_key = lookup_cache_key_for_path(&streamed).expect("account key");
    let location = document_to_location(&doc).cache_key;
    let stem = keyed_stream_file_stem(&account_key, location.high, location.low);
    let part = streamed.join(format!("{stem}.bin.part"));
    fs::write(&part, b"x").expect("old part");
    let other = streamed.join("s_other.bin");
    fs::write(&other, b"x").expect("other file");

    cache.keep_ttl_document_off_disk(&doc);
    cache.put_blob(&key, TAG, b"CLIP").expect("kept in memory");
    assert!(cache.get_blob(&key).is_some(), "still played from memory");
    assert_eq!(on_disk(cache, &dir, &key), None);
    assert!(!part.exists());
    assert!(other.exists(), "files of other media stay");
}

#[test]
fn an_expired_photo_leaves_memory_too() {
    let dir = TempDir::new().expect("tempdir");
    let cache = keyed_cache(dir.path());
    let photo = ttl_photo(44);
    let key = photo_key(&photo);
    cache.keep_ttl_photo_off_disk(&photo);
    cache.put_blob(&key, TAG, b"PIC!").expect("in memory");
    cache.forget_expired_media(&MessageMedia::Photo(Box::new(photo)));
    assert_eq!(cache.get_blob(&key), None);
}

#[test]
fn ordinary_photos_are_still_cached_on_disk() {
    let dir = TempDir::new().expect("tempdir");
    let cache = keyed_cache(dir.path());
    let photo = sample_photo(45, 4);
    let key = photo_key(&photo);
    cache.keep_ttl_photo_off_disk(&photo);
    cache.put_blob(&key, TAG, b"PIC!").expect("stored");
    assert_eq!(on_disk(cache, &dir, &key).as_deref(), Some(&b"PIC!"[..]));
}

#[test]
fn a_view_once_gif_does_not_download_by_itself() {
    let dir = TempDir::new().expect("tempdir");
    let cache = keyed_cache(dir.path());
    let rt = Runtime::new().expect("runtime");
    let rpc = CountingRpc::new(b"CLIP".to_vec());
    let bridge = Arc::new(LiveBridgeState::default());
    let doc = DocumentData {
        kind: DocumentKind::Gif,
        ..round_video(46)
    };
    let msg = message(MessageMedia::Document(Box::new(doc)));
    let _ = cache.inline_media_descriptor_for_message(&msg, &rpc, rt.handle(), &bridge);
    let loaded = wait_for(|| {
        cache
            .inline_media_descriptor_for_message(&msg, &rpc, rt.handle(), &bridge)
            .is_some_and(|desc| desc.video_data.is_some())
    });
    assert!(!loaded, "the clip came without a click");
}
