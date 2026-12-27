//! What a video file is before it is sent: length, size, sound and the first frame, read from the file.
//!
//! Port of `Media::Clip::PrepareForSending` (`media/clip/media_clip_reader.cpp`), the video part of
//! `FileLoadTask` (`IsVideoFile`, `CheckForVideo`, `PrepareFileThumbnail` in
//! `storage/localimageloader.cpp`) and `IsMimeSentAsVideo` (`core/mime_type.cpp`).
//!
//! FFmpeg reads the file piece by piece, but the first frame has to be decoded: call this off the
//! UI thread.

use std::path::Path;

use image::RgbaImage;

use crate::clip::{ClipMode, ClipReader, check_streaming_support_file};
use crate::error::{Result, VideoError};
use crate::thumbnail::{ThumbnailEncoding, encode_thumbnail, flatten_alpha_over_white};
use crate::types::{DURATION_UNAVAILABLE, FrameData, Size, VideoFrame};

/// Longest side of an uploaded thumbnail (`kThumbnailSize`).
const THUMBNAIL_SIDE: u32 = 320;

/// Longest side of the blurred preview in the pending bubble, as the server makes them.
const STRIPPED_SIDE: u32 = 40;

/// Thumbnail of a video: the JPEG that is uploaded and the tiny preview for the pending bubble.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VideoThumb {
    /// JPEG, at most 320 px on the longer side.
    pub jpeg: Vec<u8>,
    /// Telegram stripped thumbnail bytes (`photoStrippedSize`).
    pub stripped: Vec<u8>,
}

/// A video file as `PreparedFileInformation::Video` describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedVideo {
    /// File size in bytes.
    pub file_size: u64,
    /// Width as shown, after the rotation stored in the file.
    pub width: u32,
    /// Height as shown, after the rotation stored in the file.
    pub height: u32,
    /// Length in milliseconds, more than zero.
    pub duration_ms: i64,
    /// Frames per second.
    pub fps: f64,
    /// The file has a sound track.
    pub has_audio: bool,
    /// Small H.264 file without sound (`isGifv`).
    pub is_gifv: bool,
    /// Small VP9 file without sound (`isWebmSticker`).
    pub is_webm_sticker: bool,
    /// The index is at the start, so it plays while it loads (`supportsStreaming`).
    pub supports_streaming: bool,
    /// The first frame.
    pub thumb: VideoThumb,
}

/// Whether tdesktop tries to read a file with this name and type as a video
/// (`FileLoadTask::IsVideoFile`). Any other file goes out as a file.
#[must_use]
pub fn is_video_file(path: &str, mime: &str) -> bool {
    is_mime_sent_as_video(mime)
        || Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                ["mp4", "mov", "m4v", "webm"]
                    .iter()
                    .any(|known| ext.eq_ignore_ascii_case(known))
            })
}

/// Whether the server takes a file of this type as a video as it is (`Core::IsMimeSentAsVideo`).
#[must_use]
pub fn is_mime_sent_as_video(mime: &str) -> bool {
    mime == "video/mp4" || mime == "video/quicktime"
}

/// Reads `path` as a video. An error means that it goes out as a file.
pub fn prepare_video(path: &Path) -> Result<PreparedVideo> {
    let file_size = std::fs::metadata(path)?.len();
    let mut reader = ClipReader::from_file(path, ClipMode::Inspecting)?;
    let info = reader.info().clone();
    let duration_ms = [info.video_duration_ms, info.format_duration_ms]
        .into_iter()
        .find(|&known| known != DURATION_UNAVAILABLE)
        // The stream information is rounded up by one millisecond for the player.
        .map_or(0, |known| known - 1);
    if duration_ms <= 0 {
        return Err(VideoError::InvalidArgument(
            "the video has no length".to_owned(),
        ));
    }
    let shown = info
        .video_rotation
        .transpose_size(Size::new(info.video_width, info.video_height));
    let thumb = read_thumb(&mut reader, shown, 0)?;
    Ok(PreparedVideo {
        file_size,
        width: shown.width,
        height: shown.height,
        duration_ms,
        fps: info.video_fps,
        has_audio: reader.has_audio(),
        is_gifv: reader.is_gifv(),
        is_webm_sticker: reader.is_webm_sticker(),
        supports_streaming: check_streaming_support_file(path).unwrap_or(false),
        thumb,
    })
}

/// The frame of `path` at `position_ms` as a thumbnail (`0` is the first frame).
pub fn video_thumb_at(path: &Path, position_ms: i64) -> Result<VideoThumb> {
    let mut reader = ClipReader::from_file(path, ClipMode::Inspecting)?;
    let info = reader.info();
    let shown = info
        .video_rotation
        .transpose_size(Size::new(info.video_width, info.video_height));
    read_thumb(&mut reader, shown, position_ms)
}

fn read_thumb(reader: &mut ClipReader, shown: Size, position_ms: i64) -> Result<VideoThumb> {
    reader.set_resize(Some(fit(shown, THUMBNAIL_SIDE)));
    let mut frame = if position_ms > 0 {
        reader.inspect_at(position_ms)?
    } else {
        reader.next_frame()?
    };
    if frame.has_alpha
        && let FrameData::Rgba(ref mut pixels) = frame.data
    {
        flatten_alpha_over_white(pixels);
        frame.has_alpha = false;
    }
    Ok(VideoThumb {
        jpeg: encode_thumbnail(&frame, ThumbnailEncoding::Jpeg)?,
        stripped: stripped(&frame)?,
    })
}

fn stripped(frame: &VideoFrame) -> Result<Vec<u8>> {
    let image = frame
        .data
        .as_rgba()
        .and_then(|px| RgbaImage::from_raw(frame.width, frame.height, px.to_vec()))
        .ok_or_else(|| VideoError::InvalidArgument("unexpected frame data".to_owned()))?;
    let size = fit(Size::new(frame.width, frame.height), STRIPPED_SIDE);
    let small = image::imageops::thumbnail(&image, size.width, size.height);
    Ok(tg_media::image::inline::encode_stripped_thumb(&small))
}

/// `size` scaled down until its longer side is `side`, never up.
fn fit(size: Size, side: u32) -> Size {
    if size.width <= side && size.height <= side {
        size
    } else {
        size.scaled_keep_aspect(Size::new(side, side))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::generate_test_clip;

    /// Stores a quarter turn clockwise in the track header, as phones do.
    fn turn_clockwise(path: &Path) {
        let mut bytes = std::fs::read(path).expect("read clip");
        let tkhd = bytes
            .windows(4)
            .position(|w| w == b"tkhd")
            .expect("track header");
        let matrix = tkhd + 4 + 40;
        let turned: [i32; 9] = [0, 1 << 16, 0, -(1 << 16), 0, 0, 0, 0, 1 << 30];
        for (i, value) in turned.iter().enumerate() {
            bytes[matrix + i * 4..matrix + i * 4 + 4].copy_from_slice(&value.to_be_bytes());
        }
        std::fs::write(path, bytes).expect("write clip");
    }

    #[test]
    fn the_file_says_how_long_and_large_the_video_is() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("clip.mp4");
        generate_test_clip(&path, 640, 360, 10, 3_000, true).expect("clip");
        let video = prepare_video(&path).expect("a video");
        assert_eq!((video.width, video.height), (640, 360));
        assert!((2_900..=3_100).contains(&video.duration_ms), "{video:?}");
        assert!(video.has_audio && !video.is_gifv);
        assert_eq!(
            video.file_size,
            std::fs::metadata(&path).expect("size").len()
        );
        let thumb = image::load_from_memory(&video.thumb.jpeg).expect("a JPEG");
        assert_eq!((thumb.width(), thumb.height()), (320, 180));
        assert_eq!(video.thumb.stripped[0], 0x01);
    }

    #[test]
    fn a_turned_video_is_as_large_as_it_is_shown() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("phone.mp4");
        generate_test_clip(&path, 640, 360, 10, 1_000, false).expect("clip");
        turn_clockwise(&path);
        let video = prepare_video(&path).expect("a video");
        assert_eq!((video.width, video.height), (360, 640));
        assert!(!video.has_audio && video.is_gifv);
        let thumb = image::load_from_memory(&video.thumb.jpeg).expect("a JPEG");
        assert_eq!((thumb.width(), thumb.height()), (180, 320));
    }

    #[test]
    fn a_file_that_is_no_video_is_refused() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("broken.mp4");
        std::fs::write(&path, b"this is text, not a video").expect("write");
        assert!(prepare_video(&path).is_err());
    }

    #[test]
    fn only_the_formats_of_tdesktop_are_tried() {
        assert!(is_video_file("a.MOV", ""));
        assert!(is_video_file("noext", "video/mp4"));
        assert!(!is_video_file("a.mkv", "video/x-matroska"));
        assert!(!is_video_file("a.jpg", "image/jpeg"));
    }
}
