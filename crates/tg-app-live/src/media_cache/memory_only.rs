//! Files of view-once and timed media never reach the disk cache.
//!
//! Port of `DocumentData::clearLocalCache`, `PhotoData::clearLocalCache` and `KeepsOnDisk`
//! (`data/data_document.cpp`, `data/data_photo.cpp`, `data/data_streaming.cpp`, tdesktop
//! 121899bf).
//!
//! Internal design differs from tdesktop: the cache knows files only by key, so the keys of a
//! self-destructing photo or document are registered here before anything asks for them, and
//! every path that stores bytes checks the registration. Copies an older version left on disk
//! are deleted when the media is registered.

use std::fs;

use tg_storage::cache::media_cache::{
    keyed_stream_file_stem, lookup_cache_key_for_path, process_ephemeral_cache_key,
};
use tg_video::CacheKey;

use super::*;

/// Endings of the files a streamed document leaves in the `streamed` folder.
const STREAMED_FILE_SUFFIXES: [&str; 3] = [".bin", ".bin.part", ".bin.part.meta"];

fn is_ttl(ttl_seconds: Option<i32>) -> bool {
    ttl_seconds.is_some_and(|ttl| ttl > 0)
}

fn photo_keys(photo: &PhotoData) -> Vec<String> {
    // `"y"` is what a photo without known sizes is asked for.
    photo
        .sizes
        .iter()
        .map(|size| size.kind.as_str())
        .chain(["y"])
        .map(|kind| photo_cache_key(photo.dc_id, photo.id.0, kind))
        .collect()
}

fn document_keys(doc: &DocumentData) -> Vec<String> {
    let mut keys = vec![document_cache_key(doc.dc_id, doc.id.0)];
    keys.extend(
        doc.thumbs
            .iter()
            .map(|size| document_thumb_cache_key(doc.dc_id, doc.id.0, &size.kind)),
    );
    keys.extend(doc.video_cover.as_deref().into_iter().flat_map(photo_keys));
    keys
}

impl LiveMediaCache {
    /// Keeps the files of `photo` in memory only when it destroys itself. Call it before its
    /// bytes are looked up or stored.
    pub(crate) fn keep_ttl_photo_off_disk(&self, photo: &PhotoData) {
        if is_ttl(photo.ttl_seconds) && photo.id.0 != 0 {
            self.keep_off_disk(photo_keys(photo), None);
        }
    }

    /// [`Self::keep_ttl_photo_off_disk`] for a document, its thumbnails and its cover.
    pub(crate) fn keep_ttl_document_off_disk(&self, doc: &DocumentData) {
        if is_ttl(doc.ttl_seconds) && doc.id.0 != 0 {
            self.keep_off_disk(
                document_keys(doc),
                Some(document_to_location(doc).cache_key),
            );
        }
    }

    /// [`Self::keep_ttl_photo_off_disk`] / [`Self::keep_ttl_document_off_disk`] for a message's
    /// media.
    pub(crate) fn keep_ttl_media_off_disk(&self, media: &MessageMedia) {
        match media {
            MessageMedia::Photo(photo) => self.keep_ttl_photo_off_disk(photo),
            MessageMedia::Document(doc) => self.keep_ttl_document_off_disk(doc),
            _ => {}
        }
    }

    /// Drops the copies of expired media kept in memory and stops its download.
    pub(crate) fn forget_expired_media(&self, media: &MessageMedia) {
        self.keep_ttl_media_off_disk(media);
        let keys = match media {
            MessageMedia::Photo(photo) => photo_keys(photo),
            MessageMedia::Document(doc) => document_keys(doc),
            _ => return,
        };
        let mut guard = self.lock();
        for key in keys {
            guard.hot.remove(&key);
            guard.writing.remove(&key);
            if let Some(abort) = guard.in_flight.remove(&key).and_then(|flight| flight.abort) {
                abort.abort();
            }
        }
    }

    fn keep_off_disk(&self, keys: Vec<String>, streamed: Option<CacheKey>) {
        let (store_id, root_dir) = {
            let mut guard = self.lock();
            let new = keys
                .iter()
                .filter(|key| guard.memory_only.insert((*key).clone()))
                .count();
            if new == 0 {
                return;
            }
            for key in &keys {
                guard.writing.remove(key);
            }
            (guard.store_id, guard.root_dir.clone())
        };
        self.actor.post(Priority::Read, move |store| {
            if store.id != store_id {
                return;
            }
            for key in &keys {
                if let Err(err) = store.index.remove_blob(key) {
                    warn!(error = %err, "old copy of self-destructing media not removed");
                }
            }
            let Some(streamed) = streamed.filter(|_| store.is_persistent) else {
                return;
            };
            let dir = root_dir.join("streamed");
            let key = lookup_cache_key_for_path(&dir).unwrap_or_else(process_ephemeral_cache_key);
            let stem = keyed_stream_file_stem(&key, streamed.high, streamed.low);
            for suffix in STREAMED_FILE_SUFFIXES {
                let _ = fs::remove_file(dir.join(format!("{stem}{suffix}")));
            }
        });
    }
}

#[cfg(test)]
#[path = "tests_memory_only.rs"]
#[cfg(test)]
mod tests;
