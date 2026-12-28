//! Live sending of saved profile music tracks (`MusicAttachBox`) as real audio documents
//! via `messages.sendMedia` (1 track) or `messages.sendMultiMedia` (2+ tracks) with
//! `InputMediaDocument` constructed from [`SavedMusicTrack`].
//!
//! Port origin: `Telegram/SourceFiles/boxes/music_attach_box.cpp` and
//! `Telegram/SourceFiles/api/api_sending.cpp` (`SendExistingDocument`).

use tg_tl::{enums as tl_enums, types as tl_types};

use crate::LiveSession;
use crate::background_sends::section_place;
use crate::upload::SendMediaOptions;
use tg_app_core::history::backend::{DocumentAttachment, HistoryMedia, HistoryMessage};
use tg_app_core::history::pending_sends::{SendAction, SendPlace};
use tg_app_core::info::backend::SavedMusicTrack;
use tg_app_core::stand_in::types::PeerId;

fn input_document_from_track(track: &SavedMusicTrack) -> tl_enums::InputDocument {
    tl_enums::InputDocument::InputDocument(tl_types::InputDocument {
        id: track.document_id,
        access_hash: track.access_hash,
        file_reference: track.file_reference.clone(),
    })
}

fn audio_attachment_from_track(track: &SavedMusicTrack) -> HistoryMedia {
    let base = if track.performer.trim().is_empty() {
        track.title.trim().to_owned()
    } else if track.title.trim().is_empty() {
        track.performer.trim().to_owned()
    } else {
        format!("{} - {}", track.performer.trim(), track.title.trim())
    };
    let file_name = if base.is_empty() {
        format!("track_{}.mp3", track.document_id)
    } else {
        format!("{base}.mp3")
    };
    HistoryMedia::Document(DocumentAttachment {
        file_name,
        size_bytes: track.size_bytes,
        mime_type: "audio/mpeg".to_owned(),
        thumb_rgb: None,
    })
}

/// Sends one or more [`SavedMusicTrack`] audio documents to `peer_id`.
///
/// - 1 track -> `messages.sendMedia` with `InputMediaDocument`
/// - 2+ tracks -> `messages.sendMultiMedia` with `InputSingleMedia` wrapping `InputMediaDocument`
pub fn send_saved_music_live(
    live: &mut LiveSession,
    peer_id: PeerId,
    tracks: &[SavedMusicTrack],
) -> Result<Vec<HistoryMessage>, String> {
    let action = SendAction::to(SendPlace::chat(peer_id));
    send_saved_music_as(live, tracks, &action)
}

/// [`send_saved_music_live`] with everything `action` says.
pub(crate) fn send_saved_music_as(
    live: &mut LiveSession,
    tracks: &[SavedMusicTrack],
    action: &SendAction,
) -> Result<Vec<HistoryMessage>, String> {
    let options = SendMediaOptions::of(action);
    if tracks.is_empty() {
        return Err("Select at least one track to send.".to_owned());
    }

    if tracks.len() == 1 {
        let track = &tracks[0];
        let doc = input_document_from_track(track);
        let shown = audio_attachment_from_track(track);
        let msg = live.send_existing_document(action.peer_id(), doc, shown, false, options)?;
        return Ok(vec![msg]);
    }

    if options.suggest.is_some() {
        return Err("An album can't be a suggested post.".to_owned());
    }
    let target = live.send_destination(action)?;
    let files = tracks
        .iter()
        .map(|track| {
            let media = tl_types::InputMediaDocument {
                spoiler: false,
                id: input_document_from_track(track),
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
                query: None,
            };
            let shown = audio_attachment_from_track(track);
            (tl_enums::InputMedia::Document(media), shown)
        })
        .collect();
    let place = section_place(action.peer_id(), options.thread, options.schedule_date);
    live.queue_ready_album(target, place, files, &options)
}
