//! What a click in the list of downloads and in the saved music of a profile does.
//!
//! Port origin: `info/downloads/info_downloads_provider.cpp` (a finished file is opened by the
//! click handler of its document, `Data::ResolveDocument`) and
//! `info/saved/info_saved_music_provider.cpp` (a track is played as a message).

use std::path::PathBuf;

use tg_app_core::info::backend::InfoBackend;
use tg_app_core::media::backend::{MediaItemId, MediaRef};
use tg_app_core::stand_in::types::PeerId;
use tg_audio::AudioType;

use super::WindowController;

const FILE_GONE: &str = "The file was moved or deleted.";

impl WindowController {
    /// The file of a finished download, or a note that it is gone.
    fn downloaded_file(&mut self, id: u64) -> Option<(MediaRef, String, PathBuf)> {
        let list = InfoBackend::downloads_list(&*self.session_backend, "");
        let entry = list.into_iter().find(|entry| entry.id == id)?;
        let path = PathBuf::from(entry.local_path?);
        if !path.is_file() {
            self.layer_stack.show_toast(FILE_GONE);
            return None;
        }
        let item = MediaRef::new(entry.peer_id.0, entry.msg_id, MediaItemId(0));
        // The name on the disk decides whether it is a program, not the one in the message.
        let name = path.file_name()?.to_string_lossy().into_owned();
        Some((item, name, path))
    }

    /// Opens a finished download, with the question before a program.
    pub(super) fn open_download(&mut self, id: u64) {
        if let Some((item, name, path)) = self.downloaded_file(id)
            && !self.ask_before_launch(item, &name, Some(path.clone()))
        {
            self.open_downloaded_file(&path);
        }
    }

    pub(super) fn open_downloaded_file(&mut self, path: &std::path::Path) {
        if let Err(err) = self.session_backend.open_downloaded_file(path) {
            tracing::warn!("a downloaded file is not opened: {err:#}");
            self.layer_stack
                .show_toast("This file could not be opened.");
        }
    }

    pub(super) fn show_download_in_folder(&mut self, id: u64) {
        if let Some((_, _, path)) = self.downloaded_file(id)
            && let Err(err) = tg_platform::system_info::show_in_folder(&path)
        {
            tracing::warn!(%err, "the folder of a download is not shown");
        }
    }

    /// Plays a track of the saved music, or pauses the one that plays.
    pub(super) fn toggle_saved_music(&mut self, peer_id: PeerId, document_id: i64) {
        let player = self.main_widget.audio_player_bar_mut().player_mut();
        let current = player.current(AudioType::Song).document_id;
        let result = if current.0 == document_id as u64 && current.0 != 0 {
            player
                .play_pause(AudioType::Song)
                .map_err(anyhow::Error::from)
        } else {
            let Some(track) = self
                .session_backend
                .resolve_saved_music(peer_id, document_id)
                .or_else(|| self.session_backend.sample_audio_id())
            else {
                return;
            };
            self.main_widget
                .play_audio_track(&*self.session_backend, track, false)
        };
        if let Err(err) = result {
            tracing::warn!("a track of the saved music does not play: {err:#}");
        }
    }
}
