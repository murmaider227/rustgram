//! Photos and music on the way to the server, in the background: a photo is scaled down and encoded as
//! Telegram Desktop does it, music gets its length and its names.
//!
//! Port of the photo and song parts of `FileLoadTask::process` and of `ComputePhotoJpegBytes`
//! (`storage/localimageloader.cpp`).

use image::RgbaImage;
use image::codecs::jpeg::JpegEncoder;
use tg_media::image::{READ_BYTES_LIMIT, ReadArgs, ReadResult, read_image};

use super::*;

/// JPEG quality of photos and thumbnails (`setQuality(87)`).
const JPEG_QUALITY: u8 = 87;

/// A JPEG with more bits per pixel than this is encoded again (`kRecompressAfterBpp`).
const RECOMPRESS_AFTER_BPP: u64 = 4;

/// Longest side of an uploaded thumbnail (`kThumbnailSize`).
const THUMBNAIL_SIDE: u32 = 320;

/// What a [`LocalFile`] is sent as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalFileKind {
    /// A photo, not larger than `side_limit` pixels on the longer side.
    Photo {
        /// `PhotoSideLimit`.
        side_limit: u32,
        /// Optional self-destruct TTL in seconds.
        ttl_seconds: Option<i32>,
        /// Whether to mark the photo with a spoiler veil.
        spoiler: bool,
    },
    /// Music.
    Song,
}

/// A photo or a song that is read before it is uploaded ([`OutgoingMedia::LocalFile`]).
#[derive(Debug, Clone)]
pub struct LocalFile {
    /// The bytes.
    pub source: FileSource,
    /// File name without its folder.
    pub file_name: String,
    /// MIME type.
    pub mime_type: String,
    /// What it is sent as.
    pub kind: LocalFileKind,
}

/// Reads `file`. One that is not what it seemed goes out as a file.
pub(super) async fn resolve(file: LocalFile) -> Result<OutgoingMedia, UploadError> {
    tokio::task::spawn_blocking(move || match file.kind {
        LocalFileKind::Photo {
            side_limit,
            ttl_seconds,
            spoiler,
        } => match photo_bytes(&file.source, side_limit) {
            Some(bytes) => Ok(OutgoingMedia::Photo {
                bytes: bytes.into(),
                file_name: Path::new(&file.file_name)
                    .with_extension("jpg")
                    .to_string_lossy()
                    .into_owned(),
                spoiler,
                ttl_seconds,
            }),
            // It would stay for ever, and the person chose that it does not.
            None if ttl_seconds.is_some_and(|ttl| ttl > 0) => Err(UploadError::InvalidFile(
                "Only a photo or a video can be sent with a timer.".to_owned(),
            )),
            None => Ok(as_file(file)),
        },
        LocalFileKind::Song => Ok(song(file)),
    })
    .await
    .map_err(|err| UploadError::InvalidFile(err.to_string()))?
}

fn as_file(file: LocalFile) -> OutgoingMedia {
    OutgoingMedia::Document {
        bytes: file.source,
        file_name: file.file_name,
        mime_type: file.mime_type,
        thumb_bytes: None,
        force_file: true,
        spoiler: false,
    }
}

/// The JPEG to upload, `None` if the file cannot go as a photo.
fn photo_bytes(source: &FileSource, side_limit: u32) -> Option<Vec<u8>> {
    if source.size() > READ_BYTES_LIMIT as u64 {
        return None;
    }
    let content = source.read_blocking(0, source.size() as usize).ok()?;
    let turned = tg_media::image::jpeg::read_jpeg_exif_orientation(&content)
        != tg_media::image::jpeg::ExifOrientation::Normal;
    let ReadResult {
        image,
        content,
        format,
        scale,
        animated,
    } = read_image(ReadArgs {
        content,
        max_size: Some((side_limit, side_limit)),
        force_opaque: true,
        return_content: true,
        ..ReadArgs::default()
    })
    .ok()?;
    let (width, height) = image.dimensions();
    let shape = tg_chat::media_prepare::valid_photo_for_album(
        width as i32,
        height as i32,
        animated,
        "image/jpeg",
    );
    if !shape {
        return None;
    }
    let small =
        content.len() as u64 <= u64::from(width) * u64::from(height) * RECOMPRESS_AFTER_BPP / 8;
    #[allow(clippy::float_cmp)]
    let untouched = format == "jpeg" && !turned && scale == 1.0;
    // Unlike tdesktop, whose progressive JPEGs keep the place they were taken at.
    if small
        && untouched
        && let Some(picture) = tg_media::image::jpeg::without_metadata(&content)
    {
        return Some(picture);
    }
    encode_jpeg(image)
}

fn encode_jpeg(image: RgbaImage) -> Option<Vec<u8>> {
    let rgb = image::DynamicImage::ImageRgba8(image).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&rgb)
        .ok()?;
    Some(out)
}

fn song(file: LocalFile) -> OutgoingMedia {
    let Some(tags) = file.source.tags() else {
        return as_file(file);
    };
    let cover = tags.cover_bytes.and_then(|content| {
        let args = ReadArgs {
            content,
            max_size: Some((THUMBNAIL_SIDE, THUMBNAIL_SIDE)),
            force_opaque: true,
            ..ReadArgs::default()
        };
        encode_jpeg(read_image(args).ok()?.image)
    });
    OutgoingMedia::Audio {
        bytes: file.source,
        file_name: file.file_name,
        mime_type: file.mime_type,
        duration_secs: (tags.duration_ms / 1000) as i32,
        title: tags.title,
        performer: tags.performer,
        thumb_bytes: cover,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> FileSource {
        let mut out = std::io::Cursor::new(Vec::new());
        let image = RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]));
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("png");
        out.into_inner().into()
    }

    fn size_of(jpeg: &[u8]) -> (u32, u32) {
        let image = image::load_from_memory(jpeg).expect("a picture");
        (image.width(), image.height())
    }

    #[test]
    fn a_photo_is_a_jpeg_of_the_chosen_size() {
        let small = photo_bytes(&png(300, 200), 1280).expect("a photo");
        assert!(small.starts_with(&[0xFF, 0xD8]));
        assert_eq!(size_of(&small), (300, 200));
        let source = png(3000, 1500);
        assert_eq!(
            size_of(&photo_bytes(&source, 1280).expect("a photo")),
            (1280, 640)
        );
        assert_eq!(
            size_of(&photo_bytes(&source, 2560).expect("a photo")),
            (2560, 1280)
        );
        // Sent as it is the second time: the first one was compressed enough.
        let again = photo_bytes(&small.clone().into(), 1280).expect("a photo");
        assert_eq!(again, small);
    }

    #[test]
    fn a_picture_of_odd_shape_or_a_broken_one_is_no_photo() {
        assert_eq!(photo_bytes(&png(2100, 100), 1280), None);
        assert_eq!(photo_bytes(&b"no picture".to_vec().into(), 1280), None);
    }
}
