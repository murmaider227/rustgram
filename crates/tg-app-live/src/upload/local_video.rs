//! Turns a video on the disk into what is uploaded, in the background: the edits of the send files box, the
//! conversion to MP4, the thumbnail and the attributes.
//!
//! Port of the video part of `FileLoadTask::process` (`storage/localimageloader.cpp`) and of
//! `Uploader::finishTranscode` (`storage/file_upload.cpp`).

use std::path::PathBuf;

use tg_app_core::history::backend::OutgoingVideo;
use tg_video::{
    PreparedVideo, VideoEncodeConfig, is_mime_sent_as_video, is_video_file, prepare_video,
    transcode_video_file, video_thumb_at,
};

use super::*;

/// Files from this size on are never converted (`kMaxSourceSize` in `media_video_encode.cpp`).
const MAX_CONVERT_SOURCE_SIZE: u64 = 1000 * 1024 * 1024;

/// A video file on its way out ([`OutgoingMedia::LocalVideo`]).
#[derive(Debug, Clone)]
pub struct LocalVideo {
    /// The file with its edits.
    pub video: OutgoingVideo,
    /// File size in bytes.
    pub size: u64,
    /// Part of an album: there a video without sound is no GIF.
    pub in_album: bool,
    /// It goes out as a file, with its edits.
    pub as_file: bool,
    /// Whether to mark the video with a spoiler veil.
    pub spoiler: bool,
    /// Optional self-destruct TTL in seconds.
    pub ttl_seconds: Option<i32>,
    /// Where a converted copy may be written (the folder of the account, never `%TEMP%`).
    pub temp_dir: Option<PathBuf>,
}

impl LocalVideo {
    pub(super) fn file_name(&self) -> String {
        file_basename(&self.video.path, "video.mp4")
    }
}

/// What the file turned out to be.
pub(super) enum LocalMedia {
    Video(Box<VideoUpload>),
    /// It cannot be read as a video.
    File(OutgoingMedia),
}

/// Reads and converts `video`. The work goes on after a cancel, but its result is thrown away.
pub(super) async fn resolve(
    video: LocalVideo,
    cancel: &CancelToken,
) -> Result<LocalMedia, UploadError> {
    let mut work = tokio::task::spawn_blocking(move || resolve_blocking(video));
    loop {
        if cancel.is_cancelled() {
            return Err(UploadError::Cancelled);
        }
        if let Ok(done) = tokio::time::timeout(Duration::from_millis(100), &mut work).await {
            return done
                .map_err(|err| UploadError::InvalidFile(err.to_string()))?
                .map_err(UploadError::InvalidFile);
        }
    }
}

fn resolve_blocking(local: LocalVideo) -> Result<LocalMedia, String> {
    let path = PathBuf::from(&local.video.path);
    let prepared = match &local.video.prepared {
        Some(prepared) => PreparedVideo::clone(prepared),
        None => match read(&path) {
            Some(prepared) => prepared,
            None => return as_file(&local),
        },
    };
    let mime = mime_of(&local.video.path);
    let gif = local.video.as_gif.unwrap_or(!prepared.has_audio);
    let foreign = !is_mime_sent_as_video(mime) || (gif && mime != "video/mp4");
    let convert = foreign && !prepared.is_webm_sticker && local.size < MAX_CONVERT_SOURCE_SIZE;
    let edited = local.video.edit.is_some() || (gif && prepared.has_audio);
    let mut upload = if edited || convert {
        let mut config = local.video.edit.unwrap_or_default();
        config.remove_audio |= gif;
        match converted(&local, &prepared, &config) {
            Ok(done) if local.as_file => {
                return Ok(LocalMedia::File(OutgoingMedia::Document {
                    bytes: done.source,
                    file_name: done.file_name,
                    mime_type: done.mime_type,
                    thumb_bytes: done.thumb_bytes,
                    force_file: true,
                    spoiler: false,
                }));
            }
            Ok(done) => done,
            // Nobody asked for the conversion: the file is still good as a file.
            Err(err) if !edited => {
                warn!(error = %err, "a video of another format is sent as a file");
                return as_file(&local);
            }
            Err(err) => {
                warn!(error = %err, "an edited video was not converted");
                return Err("The video could not be converted.".to_owned());
            }
        }
    } else {
        let start_ms = local.video.cover_ms.clamp(0, prepared.duration_ms);
        let thumb = if start_ms > 0 {
            video_thumb_at(&path, start_ms).unwrap_or(prepared.thumb)
        } else {
            prepared.thumb
        };
        let source =
            FileSource::file(&path).map_err(|err| format!("the file could not be read: {err}"))?;
        VideoUpload {
            mime_type: mime.to_owned(),
            width: prepared.width as i32,
            height: prepared.height as i32,
            duration_secs: prepared.duration_ms as f64 / 1000.0,
            supports_streaming: prepared.supports_streaming,
            start_secs: start_ms as f64 / 1000.0,
            thumb_bytes: Some(thumb.jpeg),
            nosound: !prepared.has_audio,
            ..described(&local, source)
        }
    };
    upload.nosound |= gif;
    upload.animated = gif && !local.in_album && upload.mime_type == "video/mp4";
    // `PrepareUploadedDocument`: without this flag the server makes a GIF of a silent video.
    upload.nosound_video = !upload.animated && (local.in_album || upload.nosound);
    Ok(LocalMedia::Video(Box::new(upload)))
}

/// The file as a video, if it is one that can be sent as such (`CheckForVideo`).
fn read(path: &Path) -> Option<PreparedVideo> {
    let name = path.to_string_lossy();
    if !is_video_file(&name, guess_mime_from_filename(&name)) {
        return None;
    }
    prepare_video(path).ok().filter(|video| {
        tg_chat::media_prepare::valid_video_for_album(video.width as i32, video.height as i32)
    })
}

fn mime_of(path: &str) -> &'static str {
    match guess_mime_from_filename(path) {
        mime if mime.starts_with("video/") => mime,
        _ => "video/mp4",
    }
}

fn as_file(local: &LocalVideo) -> Result<LocalMedia, String> {
    if local.ttl_seconds.is_some_and(|ttl| ttl > 0) {
        // It would stay for ever, and the person chose that it does not.
        return Err("Only a photo or a video can be sent with a timer.".to_owned());
    }
    let source = FileSource::file(Path::new(&local.video.path))
        .map_err(|err| format!("the file could not be read: {err}"))?;
    Ok(LocalMedia::File(OutgoingMedia::Document {
        bytes: source,
        file_name: local.file_name(),
        mime_type: guess_mime_from_filename(&local.video.path).to_owned(),
        thumb_bytes: None,
        force_file: true,
        spoiler: false,
    }))
}

/// What does not depend on the bytes: they are filled in by the callers.
fn described(local: &LocalVideo, source: FileSource) -> VideoUpload {
    VideoUpload {
        source,
        file_name: local.file_name(),
        mime_type: String::new(),
        width: 0,
        height: 0,
        duration_secs: 0.0,
        start_secs: 0.0,
        supports_streaming: false,
        nosound: false,
        nosound_video: false,
        animated: false,
        round_message: false,
        thumb_bytes: None,
        cover_bytes: local.video.cover_jpeg.clone(),
        spoiler: local.spoiler,
        ttl_seconds: local.ttl_seconds,
    }
}

/// Writes the video with its edits as a new MP4 file and describes that one.
fn converted(
    local: &LocalVideo,
    prepared: &PreparedVideo,
    config: &VideoEncodeConfig,
) -> Result<VideoUpload, String> {
    let dir = local
        .temp_dir
        .as_deref()
        .ok_or("the account has no folder for temporary files")?;
    std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let path = dir.join(format!("video_send_{:016x}.mp4", generate_random_file_id()));
    let done = match transcode_video_file(Path::new(&local.video.path), &path, config) {
        Ok(done) if done.file_size > 0 => done,
        other => {
            let _ = std::fs::remove_file(&path);
            return Err(other.map_or_else(|err| err.to_string(), |_| "it is empty".to_owned()));
        }
    };
    let source = FileSource::temporary_file(&path).map_err(|err| err.to_string())?;
    let start_ms = (local.video.cover_ms - config.from_ms).clamp(0, done.duration_ms);
    let thumb = video_thumb_at(&path, start_ms).unwrap_or_else(|_| prepared.thumb.clone());
    Ok(VideoUpload {
        file_name: Path::new(&local.file_name())
            .with_extension("mp4")
            .to_string_lossy()
            .into_owned(),
        mime_type: "video/mp4".to_owned(),
        width: done.output_width as i32,
        height: done.output_height as i32,
        duration_secs: done.duration_ms as f64 / 1000.0,
        supports_streaming: true,
        start_secs: start_ms as f64 / 1000.0,
        thumb_bytes: Some(thumb.jpeg),
        nosound: !done.has_audio,
        ..described(local, source)
    })
}
