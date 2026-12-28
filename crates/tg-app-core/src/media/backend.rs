//! `MediaBackend` trait and domain descriptors for the media viewer, PiP, audio player,
//! round-video float, and inline playback subsystems.
//!
//! Port origin: data/document/photo access seams in
//! `Telegram/SourceFiles/media/view/media_view_overlay_widget.cpp` and
//! `Telegram/SourceFiles/media/player/media_player_widget.cpp`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tg_audio::{AudioDataSource, AudioMsgId, PlaylistProvider};
use tg_text::TextWithEntities;
use tg_video::RangeLoader;

use crate::core_types::dto::sponsored::SponsoredMessageItem;

use super::transfers::{FileTarget, FinishedTransfer, Transfer, TransferError, TransferKind};

/// Unique identifier for a viewable media item (photo, video, GIF, round video, or document).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MediaItemId(pub u64);

/// Media payload classification for viewer & inline playback routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaItemKind {
    /// Still photo (PNG/JPEG/WebP).
    Photo,
    /// Regular video file with audio and playback controls.
    Video,
    /// Silent looping animation (GIF / H.264 GIFv).
    Gif,
    /// Circular round video message (`isVideoMessage`).
    RoundVideo,
    /// Live RTMP/HLS video stream (`MessageMedia::VideoStream` / live story).
    VideoStream,
    /// Telegram Desktop theme / palette file (`.tdesktop-theme` / `.tdesktop-palette`).
    Theme,
    /// Generic non-previewable document attachment.
    Document,
}

impl MediaItemKind {
    /// Returns `true` for items decoded through `tg-video` streaming/clip playback.
    #[must_use]
    pub const fn is_video_like(self) -> bool {
        matches!(self, Self::Video | Self::Gif | Self::RoundVideo)
    }

    /// Returns `true` when video playback controls bar should be shown in the overlay.
    #[must_use]
    pub const fn shows_playback_controls(self) -> bool {
        matches!(self, Self::Video)
    }

    /// Returns `true` when playback loops automatically (GIFs).
    #[must_use]
    pub const fn loops_by_default(self) -> bool {
        matches!(self, Self::Gif)
    }
}

/// Metadata for a single media item opened in the viewer or played inline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItem {
    /// Unique media identifier.
    pub id: MediaItemId,
    /// Owning chat/peer identifier (matches `PeerId` encoding).
    pub peer_id: i64,
    /// Owning message identifier inside `peer_id`.
    pub msg_id: i32,
    /// Media classification.
    pub kind: MediaItemKind,
    /// Natural media width in pixels.
    pub width: u32,
    /// Natural media height in pixels.
    pub height: u32,
    /// Duration in milliseconds (`0` for still photos).
    pub duration_ms: i64,
    /// Encoded file size in bytes.
    pub file_size: u64,
    /// Suggested filename for saving/display (e.g. `"alpine_sunset.png"`).
    pub file_name: String,
    /// MIME type (e.g. `"image/png"`, `"video/mp4"`).
    pub mime_type: String,
    /// Sender display name shown in the viewer header.
    pub sender_name: String,
    /// Formatted send date/time string shown in the viewer header.
    pub date_text: String,
    /// Formatted caption with rich text entities (`tg-text`).
    pub caption: TextWithEntities,
    /// Initial clockwise rotation in degrees (`0`, `90`, `180`, `270`).
    pub rotation_degrees: i32,
    /// Whether this item has an alpha channel (e.g. transparent PNG).
    pub has_alpha: bool,
    /// Whether this item allows forwarding (`!forbidsForward`).
    pub allows_forward: bool,
    /// Whether the current user can delete this item (`canDelete`).
    pub allows_delete: bool,
    /// Whether saving/copying is permitted (`!forbidsSaving`).
    pub allows_save: bool,
    /// Optional local file path if already cached on disk.
    pub local_path: Option<PathBuf>,
    /// Real media reference for `messages.getAttachedStickers` when this photo or video has
    /// attached stickers or masks (`Photo::has_stickers` / `DocumentAttribute::HasStickers`).
    pub attached_stickers_media: Option<crate::chat_helpers::backend::AttachedStickersMedia>,
    /// Album grouping identifier when this media item belongs to a multi-item media album
    /// (`Message::grouped_id`, `media_view_overlay_widget.cpp` `_groupThumbs`).
    pub grouped_id: Option<i64>,
}

/// One media item of one message. The same photo or file can be in many messages (every forward has
/// it), so whatever acts on the message, or depends on what its chat allows, names both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MediaRef {
    /// Chat of the message.
    pub peer_id: i64,
    /// The message.
    pub msg_id: i32,
    /// Its media.
    pub id: MediaItemId,
}

impl MediaRef {
    /// The media `id` of message `msg_id` in chat `peer_id`.
    #[must_use]
    pub const fn new(peer_id: i64, msg_id: i32, id: MediaItemId) -> Self {
        Self {
            peer_id,
            msg_id,
            id,
        }
    }
}

impl MediaItem {
    /// The message and the media this item shows.
    #[must_use]
    pub const fn media_ref(&self) -> MediaRef {
        MediaRef::new(self.peer_id, self.msg_id, self.id)
    }
}

/// Self-destruct state of a "view once" or timed photo or video (`Data::Media::ttlSeconds`,
/// `HistoryItem::isTtlCoveredMedia`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisappearingMedia {
    /// Seconds it can be viewed for; `i32::MAX` for media that can be viewed once.
    pub ttl_seconds: i32,
    /// It was received, so viewing it uses it up. The sender may look at it again.
    pub incoming: bool,
    /// Milliseconds left when its countdown already runs (`HistoryItem::mediaDestroyAt`).
    pub destroy_in_ms: Option<i64>,
}

impl DisappearingMedia {
    /// Whether it can be viewed once (`Data::Media::ttlSecondsSingleView`).
    #[must_use]
    pub const fn is_single_view(&self) -> bool {
        self.ttl_seconds == i32::MAX
    }
}

/// Display metadata for a track managed by [`tg_audio::PlayerInstance`] in the top audio player bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrackMetadata {
    /// Audio message / document ID matching `PlayerInstance`.
    pub id: AudioMsgId,
    /// Primary title (song title or voice sender name).
    pub title: String,
    /// Secondary subtitle (performer/artist or voice timestamp).
    pub subtitle: String,
    /// Duration in milliseconds.
    pub duration_ms: i64,
}

/// Abstraction seam decoupling all `tg-app::media` UI components from network/storage crates.
///
/// Implemented by [`crate::media::mock::MockMediaBackend`] for standalone previews and tests,
/// and later wired to `tg-api` + `tg-storage` during integration.
pub trait MediaBackend: Send + Sync {
    /// A handle that reads files on another thread. A backend that needs the disk or the network
    /// has one; without it the caller reads right away.
    fn shared(&self) -> Option<Arc<dyn MediaBackend>> {
        None
    }

    /// The ads that belong to a video of a channel (`messages.getSponsoredMessages`). Asks the
    /// server and waits.
    fn video_ads(&self, _peer_id: i64, _msg_id: i32) -> Vec<SponsoredMessageItem> {
        Vec::new()
    }

    /// A small picture of a photo or video, for the album strip of the viewer.
    fn load_thumb(&self, id: MediaItemId) -> anyhow::Result<Vec<u8>> {
        self.load_bytes(id)
    }

    /// Looks up the media of one message.
    fn get_item(&self, item: MediaRef) -> Option<MediaItem>;

    /// Returns the ordered sibling gallery items in `peer_id`'s shared media containing `item_id`
    /// (oldest to newest, matching tdesktop's `SharedMediaWithLastSlice` order).
    fn siblings_in_chat(&self, peer_id: i64, item_id: MediaItemId) -> Vec<MediaItem>;

    /// Self-destruct state of `item`; `None` for ordinary media. Such media is shown alone,
    /// never as a neighbour in [`Self::siblings_in_chat`].
    fn disappearing_media(&self, _item: MediaRef) -> Option<DisappearingMedia> {
        None
    }

    /// Loads the complete raw file bytes for `item_id` (photos, small GIFs, save-as). The bytes are
    /// the same whichever message has the file.
    fn load_bytes(&self, id: MediaItemId) -> anyhow::Result<Vec<u8>>;

    /// Opens a file that was downloaded before in the program the system has for it. The person
    /// was asked already when it can be a program.
    fn open_downloaded_file(&self, _path: &Path) -> anyhow::Result<()> {
        anyhow::bail!("the files are not available")
    }

    /// Opens a [`RangeLoader`] for progressive video streaming via `tg-video::StreamingPlayer`.
    fn open_range_loader(&self, id: MediaItemId) -> anyhow::Result<Arc<dyn RangeLoader>>;

    /// Saves `id` to `destination` on disk and returns the final written path.
    fn save_to_disk(&self, item: MediaRef, destination: &Path) -> anyhow::Result<PathBuf>;

    /// Downloads the file of `item` for `target` without waiting for it. `Some` when it is done
    /// already; otherwise [`Self::take_finished_transfers`] tells the end.
    fn start_file_transfer(&self, item: MediaRef, target: FileTarget) -> Option<FinishedTransfer> {
        let saved = match &target {
            FileTarget::Save(path) => self.save_to_disk(item, path),
            FileTarget::Replace(path) => self.save_to_disk(item, path).and_then(|saved| {
                std::fs::rename(&saved, path)?;
                Ok(path.clone())
            }),
            FileTarget::Open { confirmed: true } => self.open_in_external_app_confirmed(item),
            FileTarget::Open { confirmed: false } => self.open_in_external_app(item),
        };
        Some(FinishedTransfer {
            kind: TransferKind::File { item, target },
            result: saved
                .map(Some)
                .map_err(|err| TransferError::Broken(format!("{err:#}"))),
        })
    }

    /// Transfers that run.
    fn transfers(&self) -> Vec<Transfer> {
        Vec::new()
    }

    /// Stops a transfer and removes what it wrote.
    fn cancel_transfer(&self, _id: u64) {}

    /// Transfers that ended since the last call.
    fn take_finished_transfers(&self) -> Vec<FinishedTransfer> {
        Vec::new()
    }

    /// Hook triggered when the user chooses "Copy" / "Copy Frame" on `id`.
    fn copy_item(&self, item: MediaRef) -> anyhow::Result<()>;

    /// Copies the picture the viewer shows: the photo, or the present frame of a video.
    fn copy_picture(&self, item: MediaRef, _picture: &image::RgbaImage) -> anyhow::Result<()> {
        self.copy_item(item)
    }

    /// Hook triggered when the user chooses "Forward" on `id`.
    fn forward_item(&self, item: MediaRef) -> anyhow::Result<()>;

    /// Hook triggered when the user chooses a specific destination peer for forwarding `id`.
    fn forward_item_to(&self, item: MediaRef, _to_peer: i64) -> anyhow::Result<()> {
        self.forward_item(item)
    }

    /// Hook triggered when the user chooses "Show in Chat" on `id`.
    fn show_in_chat(&self, peer_id: i64, msg_id: i32);

    /// Who the name under `item` is: the person it was forwarded from, or its sender. `None` when
    /// that person is hidden or not known.
    fn item_sender(&self, item: &MediaItem) -> Option<i64> {
        let _ = item;
        None
    }

    /// Hook triggered when the user chooses "Open in External App" on `id`.
    fn open_in_external_app(&self, item: MediaRef) -> anyhow::Result<PathBuf>;

    /// Hook triggered after the user explicitly confirmed launching `id` in an external app
    /// (for executable, unknown-extension, extensionless, or IP-revealing files).
    fn open_in_external_app_confirmed(&self, item: MediaRef) -> anyhow::Result<PathBuf> {
        self.open_in_external_app(item)
    }

    /// Looks up display metadata for an audio track in the top audio player bar.
    fn audio_track_metadata(&self, id: AudioMsgId) -> Option<AudioTrackMetadata>;

    /// Optional encoded cover art bytes (PNG or JPEG) for OS media controls (Windows SMTC).
    fn audio_track_cover(&self, _id: AudioMsgId) -> Option<Vec<u8>> {
        None
    }

    /// Reports accumulated music listen duration (`>= 3s`) to Telegram via
    /// `messages.reportMusicListen` (`Media::Player::MusicListenTracker`). Returns `Ok(true)` when
    /// a report was sent or queued; live sessions send it in the background.
    fn report_music_listen(
        &self,
        _track_id: AudioMsgId,
        _duration_secs: i32,
    ) -> Result<bool, String> {
        Ok(false)
    }

    /// Returns the [`AudioDataSource`] used by [`tg_audio::PlayerInstance`].
    fn audio_data_source(&self) -> Arc<dyn AudioDataSource>;

    /// Returns the [`PlaylistProvider`] used by [`tg_audio::PlayerInstance`].
    fn playlist_provider(&self) -> Arc<dyn PlaylistProvider>;
}
