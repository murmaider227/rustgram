//! What the viewer shows is read and decoded on threads of its own.
//!
//! `OverlayWidget` never waits: `Data::DocumentMedia` / `PhotoMedia` load in the background, and
//! `GroupThumbs` takes the small pictures as they arrive (`Thumb::validateImage`). Here a backend
//! that needs the disk or the network hands out a shared handle
//! ([`MediaBackend::shared`]), and the reading happens with it on a thread.

use std::collections::HashSet;
use std::sync::{Arc, mpsc};

use image::DynamicImage;
use tg_app_core::core_types::misc::{is_theme_file, transform_dynamic_image};
use tg_video::{
    FfmpegStreamDecoder, OutputPixelFormat, PlaybackMode, PlaybackOptions, SliceConfig,
    StreamingPlayer,
};

use crate::media::ThemeFilePreview;
use crate::media::backend::{MediaBackend, MediaItem, MediaItemId, MediaItemKind};
use crate::media::video_playback::{ViewerPlayer, viewer_decoder};

/// How a video starts.
#[derive(Debug, Clone, Copy)]
pub(super) struct VideoStart {
    pub position_ms: i64,
    pub paused: bool,
    pub volume: f64,
    pub speed: f64,
}

/// Content that was read and decoded.
pub(super) enum LoadedContent {
    Photo(DynamicImage),
    Video(Box<ViewerPlayer>, VideoStart),
    Theme(Box<ThemeFilePreview>),
    Failed(String),
}

fn decode_photo(bytes: Vec<u8>) -> Result<DynamicImage, String> {
    tg_media::image::read_image(tg_media::image::ReadArgs {
        content: bytes,
        ..tg_media::image::ReadArgs::default()
    })
    .map(|read| DynamicImage::ImageRgba8(read.image))
    .map_err(|err| format!("Failed to decode photo: {err}"))
}

fn open_video(
    backend: &dyn MediaBackend,
    item: &MediaItem,
    start: VideoStart,
) -> Result<ViewerPlayer, String> {
    let loader = backend
        .open_range_loader(item.id)
        .map_err(|err| format!("Failed to open video: {err}"))?;
    let options = PlaybackOptions {
        mode: if item.kind == MediaItemKind::Gif {
            PlaybackMode::Video
        } else {
            PlaybackMode::Both
        },
        position_ms: start.position_ms.max(0),
        speed: start.speed,
        volume: start.volume,
        loop_playback: item.kind.loops_by_default(),
        output_format: OutputPixelFormat::Rgba,
        apply_rotation: true,
        ..PlaybackOptions::default()
    };
    FfmpegStreamDecoder::from_range_loader(loader, None, SliceConfig::default(), options.clone())
        .and_then(viewer_decoder)
        .and_then(|decoder| StreamingPlayer::new(decoder, options))
        .map_err(|err| format!("Video playback unavailable: {err}"))
}

/// Reads and decodes `item`. Live streams are not read here.
pub(super) fn read_content(
    backend: &dyn MediaBackend,
    item: &MediaItem,
    start: VideoStart,
) -> LoadedContent {
    let theme = || {
        backend
            .load_bytes(item.id)
            .map_err(|err| format!("Failed to load theme file: {err}"))
            .and_then(|bytes| ThemeFilePreview::from_bytes(item.id, &item.file_name, bytes))
            .map(|preview| LoadedContent::Theme(Box::new(preview)))
    };
    let loaded = match item.kind {
        MediaItemKind::Photo => backend
            .load_bytes(item.id)
            .map_err(|err| format!("Failed to load photo: {err}"))
            .and_then(decode_photo)
            .map(LoadedContent::Photo),
        MediaItemKind::Video | MediaItemKind::Gif | MediaItemKind::RoundVideo => {
            open_video(backend, item, start)
                .map(|player| LoadedContent::Video(Box::new(player), start))
        }
        MediaItemKind::Theme => theme(),
        MediaItemKind::Document if is_theme_file(&item.file_name, &item.mime_type) => theme(),
        MediaItemKind::Document | MediaItemKind::VideoStream => Err(format!(
            "Document preview: {} ({} bytes)",
            item.file_name, item.file_size
        )),
    };
    loaded.unwrap_or_else(LoadedContent::Failed)
}

/// Starts [`read_content`] on a thread; `None` when the system gives no thread.
pub(super) fn start_reading(
    backend: Arc<dyn MediaBackend>,
    item: MediaItem,
    start: VideoStart,
) -> Option<mpsc::Receiver<LoadedContent>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("tg-viewer-read".to_owned())
        .spawn(move || {
            let _ = tx.send(read_content(backend.as_ref(), &item, start));
        })
        .ok()
        .map(|_| rx)
}

/// A picture as Qt's `transformedShownContent` gives it.
pub(super) fn transformed(image: &DynamicImage, rotation: i32) -> image::RgbaImage {
    if rotation.rem_euclid(360) == 0 {
        image.to_rgba8()
    } else {
        transform_dynamic_image(image, rotation, false, false).to_rgba8()
    }
}

/// Loads the small pictures of the album strip.
#[derive(Default)]
pub(super) struct ThumbLoader {
    asked: HashSet<MediaItemId>,
    loading: Vec<mpsc::Receiver<(MediaItemId, DynamicImage)>>,
}

impl ThumbLoader {
    /// Loads the pictures of `items` that were not asked for yet, one after another.
    pub fn request(&mut self, backend: &dyn MediaBackend, items: Vec<MediaItemId>) {
        let missing: Vec<_> = items
            .into_iter()
            .filter(|id| self.asked.insert(*id))
            .collect();
        if missing.is_empty() {
            return;
        }
        let Some(backend) = backend.shared() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("tg-viewer-thumbs".to_owned())
            .spawn(move || {
                for id in missing {
                    let picture = backend
                        .load_thumb(id)
                        .map_err(|err| err.to_string())
                        .and_then(decode_photo);
                    match picture {
                        Ok(picture) => {
                            if tx.send((id, picture)).is_err() {
                                return;
                            }
                        }
                        Err(err) => tracing::debug!(%err, "a thumbnail of the album strip"),
                    }
                }
            });
        if spawned.is_ok() {
            self.loading.push(rx);
        }
    }

    /// Pictures that arrived since the last call.
    pub fn take_ready(&mut self) -> Vec<(MediaItemId, DynamicImage)> {
        let mut ready = Vec::new();
        self.loading.retain(|rx| {
            loop {
                match rx.try_recv() {
                    Ok(picture) => ready.push(picture),
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(mpsc::TryRecvError::Disconnected) => return false,
                }
            }
        });
        ready
    }

    /// Whether pictures are on their way.
    pub fn is_loading(&self) -> bool {
        !self.loading.is_empty()
    }
}
