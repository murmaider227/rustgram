//! Downloads the user starts or cancels with a click on a message's media.
//!
//! Port origin: `PhotoSaveClickHandler` / `PhotoCancelClickHandler`
//! (`data/data_photo.cpp`, wired as `Photo::_savel` / `_cancell` in
//! `history/view/media/history_view_photo.cpp`) and the first play of a voice message, which
//! tdesktop never downloads automatically (`Data::AutoDownload::Should`).
//!
//! Internal design differs from tdesktop: the cancelled mark lives in the media cache by file
//! key (`LiveMediaCache::cancel_download`) instead of a `CancelledFileLoader` object on the
//! `PhotoData`, so every message that shows the same photo sees one state and a lookup is a
//! set probe.

use std::sync::Arc;

use tg_app_core::history::backend::MessageDownload;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_data::FullMsgId;
use tg_media::transfer::FileOrigin;
use tg_video::RangeLoader;

use crate::convert::{to_data_msg, to_data_peer};
use crate::media::{TelegramRangeLoader, message_media_to_location};
use crate::media_cache::{LiveMediaCache, MAX_INLINE_AUTO_DOWNLOAD_BYTES};
use crate::session::LiveSession;
use crate::stream_fill::{CachedLoader, FillingLoader};

fn message(live: &LiveSession, peer_id: PeerId, msg_id: MsgId) -> Option<tg_data::Message> {
    let id = FullMsgId::new(to_data_peer(peer_id), to_data_msg(msg_id));
    live.read_session(|s| s.message(id).cloned())
}

/// Starts, or restarts after a cancel, the download of the photo or voice file of `msg_id`.
pub fn start(live: &LiveSession, peer_id: PeerId, msg_id: MsgId) {
    let Some(msg) = message(live, peer_id, msg_id) else {
        return;
    };
    live.media_cache().start_media_download_for_message(
        &msg,
        Some(live.runtime().session()),
        live.runtime().rpc(),
        live.runtime().tokio_handle(),
        live.bridge_state(),
    );
}

/// A part-by-part loader of `msg_id`'s media file, for playing a voice message while it
/// downloads (TGB-3000). Parts go to the media cache's `streamed` directory like the media
/// viewer's, so a second play reads them from disk.
pub fn stream(live: &LiveSession, peer_id: PeerId, msg_id: MsgId) -> Option<Arc<dyn RangeLoader>> {
    let msg = message(live, peer_id, msg_id)?;
    let resolved = message_media_to_location(msg.media()?)?;
    if resolved.size == 0 {
        return None;
    }
    let resolved_size = resolved.size;
    let origin = FileOrigin {
        peer_id: Some(to_data_peer(peer_id).0),
        msg_id: Some(msg_id.0),
        sticker_set_id: None,
    };
    let runtime = live.runtime();
    let mut loader = TelegramRangeLoader::new(
        runtime.rpc().clone(),
        runtime.tokio_handle().clone(),
        resolved,
    )
    .with_refresh_origin(Arc::clone(runtime.session()), origin);
    let cache = live.media_cache();
    cache.keep_ttl_media_off_disk(msg.media()?);
    // `KeepsOnDisk` (`data/data_streaming.cpp`): without a folder the loader uses a temporary
    // file whose key exists only in its memory, and removes it when it is dropped.
    if cache.is_persistent() && msg.ttl_media_seconds().is_none() {
        loader = loader.with_storage_dir(cache.root_dir().join("streamed"));
    }
    let size = resolved_size;
    let loader: Arc<dyn RangeLoader> = Arc::new(loader);
    let cache = cache.clone();
    if let Some((key, ..)) = LiveMediaCache::download_target(msg.media()?)
        && cache.has_file(&key)
    {
        return Some(Arc::new(CachedLoader::new(loader, cache, key)));
    }
    // TGB-3115: once the stream has read the whole file it is kept in the media cache, so the
    // message counts as loaded (no size in its status line) and the next play reads the file.
    let Some((key, tag, _)) = LiveMediaCache::download_target(msg.media()?) else {
        return Some(loader);
    };
    if size > MAX_INLINE_AUTO_DOWNLOAD_BYTES {
        // Too large for the cache: the parts stay in the streamed store.
        return Some(Arc::new(FillingLoader::counting(loader)));
    }
    let bridge = Arc::clone(live.bridge_state());
    Some(Arc::new(FillingLoader::new(
        loader,
        move |bytes| match cache.put_blob(&key, tag, &bytes) {
            Ok(()) => bridge.notify_ui(),
            Err(err) => tracing::warn!("streamed file not cached: {err}"),
        },
    )))
}

/// The downloads of the files of `shown` that run: into the media cache, or on the disk of the
/// person. A photo tells its state with its picture.
pub fn running(live: &LiveSession, peer_id: PeerId, shown: &[MsgId]) -> Vec<MessageDownload> {
    let files = live.transfers.of_messages();
    let caching = live.media_cache().has_downloads();
    if files.is_empty() && !caching {
        return Vec::new();
    }
    let mut running = Vec::new();
    for &msg_id in shown {
        let home = live.home(peer_id, msg_id);
        let file = files
            .iter()
            .find(|(_, item, ..)| (item.peer_id, item.msg_id) == (home.0.0, home.1.0))
            .map(|&(.., done, total)| (done, total));
        let progress = file.or_else(|| {
            let msg = caching.then(|| message(live, home.0, home.1)).flatten()?;
            let document = matches!(msg.media()?, tg_data::MessageMedia::Document(_));
            let (key, ..) = document
                .then(|| LiveMediaCache::download_target(msg.media()?))
                .flatten()?;
            live.media_cache().download_progress(&key)
        });
        if let Some((done, total)) = progress {
            running.push(MessageDownload {
                msg_id,
                done,
                total,
            });
        }
    }
    running
}

/// Cancels the running download of the file of `msg_id`.
pub fn cancel(live: &LiveSession, peer_id: PeerId, msg_id: MsgId) {
    for (id, item, ..) in live.transfers.of_messages() {
        if (item.peer_id, item.msg_id) == (peer_id.0, msg_id.0) {
            live.cancel_transfer_live(id);
            live.bridge_state().notify_ui();
        }
    }
    if let Some(msg) = message(live, peer_id, msg_id)
        && live.media_cache().cancel_media_download_for_message(&msg)
    {
        live.bridge_state().notify_ui();
    }
}
