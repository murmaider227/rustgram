//! TGB-2998: the bytes of a sent document go to the media cache under the key of the document
//! the server returns, so the app does not download its own file again. tdesktop keeps the
//! local file of a sent document (`DocumentData::setLocation` / `setDataAndCache` after
//! `FileLoadTask`), so a just-sent voice message counts as loaded at once.
//!
//! Photos are left out: the server re-encodes their sizes, so the uploaded bytes are not the
//! bytes of any size the client downloads.

use tg_data::{
    DocumentKind, FullMsgId as DataFullMsgId, MessageMedia, MsgId as DataMsgId,
    PeerId as DataPeerId,
};
use tg_storage::cache::media_cache::MediaCacheTag;

use crate::media::document_to_location;
use crate::media_cache::{MAX_INLINE_AUTO_DOWNLOAD_BYTES, document_cache_key};
use crate::session::LiveSession;
use crate::upload::{FileSource, OutgoingMedia};

/// Whether `media` may be a document, whose bytes are the ones the client downloads later.
pub(crate) const fn seeds(media: &OutgoingMedia) -> bool {
    matches!(
        media,
        OutgoingMedia::Document { .. }
            | OutgoingMedia::Video { .. }
            | OutgoingMedia::LocalFile(_)
            | OutgoingMedia::LocalVideo(_)
            | OutgoingMedia::Voice { .. }
            | OutgoingMedia::Audio { .. }
            | OutgoingMedia::Gif { .. }
    )
}

/// Stores `file` as the file of the document in the sent message `msg_id`, if the server's
/// document has exactly that size (anything else is not the file that was uploaded) and it is
/// small enough for the media cache (a larger one is streamed, never read from the cache whole).
/// Reads the file: call it off the UI thread.
pub(crate) fn seed(live: &LiveSession, peer: DataPeerId, msg_id: DataMsgId, file: &FileSource) {
    let size = file.size();
    if size == 0 || size > MAX_INLINE_AUTO_DOWNLOAD_BYTES {
        return;
    }
    let doc =
        live.read_session(
            |s| match s.message(DataFullMsgId::new(peer, msg_id))?.media()? {
                MessageMedia::Document(doc) => Some(doc.as_ref().clone()),
                _ => None,
            },
        );
    let Some(doc) = doc else {
        return;
    };
    if u64::try_from(doc.size).ok() != Some(size) {
        return;
    }
    let tag = match doc.kind {
        DocumentKind::Voice | DocumentKind::RoundVideo => MediaCacheTag::Voice,
        DocumentKind::Video | DocumentKind::Gif => MediaCacheTag::Video,
        DocumentKind::Audio => MediaCacheTag::Audio,
        DocumentKind::Sticker | DocumentKind::AnimatedSticker | DocumentKind::VideoSticker => {
            return;
        }
        _ => MediaCacheTag::Document,
    };
    live.media_cache().keep_ttl_document_off_disk(&doc);
    let bytes = match file.read_blocking(0, size as usize) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::warn!("sent document not cached: {err}");
            return;
        }
    };
    let key = document_cache_key(document_to_location(&doc).dc_id, doc.id.0);
    if let Err(err) = live.media_cache().put_blob(&key, tag, &bytes) {
        tracing::warn!("sent document not cached: {err}");
    }
}
