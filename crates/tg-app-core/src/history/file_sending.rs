//! Files on their way into a chat: what the chat allows, and bytes that are not a file on the disk.
//!
//! Port origin: `Data::RestrictionError`, `Data::AnyFileRestrictionError`, `Data::FileRestrictionError`
//! (`data/data_chat_participant_status.cpp`).

use std::sync::Arc;

use tg_chat::media_prepare::{PreparedFile, PreparedFileType, PreparedList};

/// Bytes a message sends under the name of one of its files: an edited photo, or a picture from the
/// clipboard, which has no file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingContent {
    /// `PhotoAttachment::file_name`, `DocumentAttachment::file_name` or `AlbumItem::label` it stands for.
    pub path: String,
    /// The bytes to send.
    pub bytes: Arc<Vec<u8>>,
}

/// Why files of a kind cannot go into a chat; `None` where they can.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileSendRights {
    /// Photos.
    pub photos: Option<String>,
    /// Videos.
    pub videos: Option<String>,
    /// GIFs, which are videos without sound too.
    pub gifs: Option<String>,
    /// Stickers.
    pub stickers: Option<String>,
    /// Music.
    pub music: Option<String>,
    /// Other files.
    pub files: Option<String>,
    /// Voice messages, which are recorded here.
    pub voice: Option<String>,
    /// Round video messages, the same.
    pub round: Option<String>,
    /// Nothing can be written here at all (a channel of others, a closed topic): no way in is offered.
    pub read_only: bool,
}

impl FileSendRights {
    /// The note when no kind of file is allowed (`AnyFileRestrictionError`).
    #[must_use]
    pub fn nothing_allowed(&self) -> Option<&str> {
        let kinds = [
            &self.photos,
            &self.videos,
            &self.gifs,
            &self.stickers,
            &self.music,
            &self.files,
        ];
        if kinds.iter().all(|kind| kind.is_some()) {
            self.files.as_deref()
        } else {
            None
        }
    }

    /// The note for the first file of `list` that is not allowed (`FileRestrictionError`). `compress`
    /// is unknown before the person has chosen: then a photo passes if it can go either way.
    #[must_use]
    pub fn refusal(&self, list: &PreparedList, compress: Option<bool>) -> Option<&str> {
        list.files
            .iter()
            .find_map(|file| self.file_refusal(file, compress))
    }

    fn file_refusal(&self, file: &PreparedFile, compress: Option<bool>) -> Option<&str> {
        let photos = self.photos.as_deref();
        match file.file_type {
            PreparedFileType::Photo => {
                if compress == Some(true) && photos.is_some() {
                    return photos;
                }
                let sticker = file.is_sticker();
                let other = if sticker { &self.stickers } else { &self.files }.as_deref()?;
                if compress != Some(false) && photos.is_none() {
                    return None;
                }
                Some(if sticker {
                    other
                } else {
                    photos.unwrap_or(other)
                })
            }
            PreparedFileType::Video if compress == Some(false) => self.files.as_deref(),
            PreparedFileType::Video => {
                let gif = file.is_gifv || file.sends_video_as_gif();
                if gif { &self.gifs } else { &self.videos }.as_deref()
            }
            PreparedFileType::Music => self.music.as_deref(),
            PreparedFileType::File => self.files.as_deref(),
            PreparedFileType::None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_chat::media_prepare::ProbedMedia;

    fn list(probe: ProbedMedia, mime: &str) -> PreparedList {
        PreparedList {
            files: vec![PreparedFile::from_probe("a", 1, mime, probe, 1280)],
            ..PreparedList::default()
        }
    }

    fn photo() -> PreparedList {
        let dimensions = tg_chat::Size::new(100, 100);
        let probe = ProbedMedia::Image {
            dimensions,
            animated: false,
        };
        list(probe, "image/jpeg")
    }

    #[test]
    fn a_photo_may_still_go_as_a_file_until_the_way_is_chosen() {
        let no_photos = FileSendRights {
            photos: Some("no photos".to_owned()),
            ..FileSendRights::default()
        };
        assert_eq!(no_photos.refusal(&photo(), None), None);
        assert_eq!(no_photos.refusal(&photo(), Some(true)), Some("no photos"));
        assert_eq!(no_photos.refusal(&photo(), Some(false)), None);
        assert_eq!(no_photos.nothing_allowed(), None);

        let no_files = FileSendRights {
            files: Some("no files".to_owned()),
            ..FileSendRights::default()
        };
        assert_eq!(no_files.refusal(&photo(), Some(true)), None);
        assert_eq!(no_files.refusal(&photo(), Some(false)), Some("no files"));
        let pdf = list(ProbedMedia::Other, "application/pdf");
        assert_eq!(no_files.refusal(&pdf, None), Some("no files"));
    }
}
