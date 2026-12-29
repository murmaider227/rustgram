//! Files of the send files box: they are read in the background when they are added, and go out as what
//! they are.
//!
//! Port origin: `Storage::PrepareMediaList`, `Storage::PrepareDetails` (`storage/storage_media_prepare.cpp`),
//! `SendFilesBox::enqueueNextPrepare` / `_whenReadySend` (`boxes/send_files_box.cpp`) and
//! `ApiWrap::sendFiles` (`apiwrap.cpp`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use image::RgbaImage;
use tg_app_core::history::file_sending::OutgoingContent;
use tg_app_core::stand_in::types::MsgId;
use tg_chat::media_prepare::{
    AlbumType, CandidateFile, PreparedFile, PreparedFileType, PreparedGroup, PreparedListError,
    ProbedMedia,
};
use tg_editor::Size;
use tg_editor::video::{
    MAX_GIF_SIZE_BYTES, VideoEditorData, VideoModifications, transcoded_duration_ms,
    transcoded_size, video_edited, video_encode_config,
};
use tg_media::image::{ReadArgs, read_image};
use tg_video::PreparedVideo;

use crate::history::backend::{
    AlbumItem, DocumentAttachment, HistoryMedia, OutgoingVideo, PhotoAttachment,
    SendMessageExtended, VideoAttachment,
};
use crate::history::compose_boxes::AttachFilesSubmission;

/// The previews of the box are this wide on a screen of density 1 (`sendMediaPreviewSize`).
const PREVIEW_WIDTH: f32 = 308.0;

/// Longest side of the blurred preview in the pending bubble, as the server makes them.
const STRIPPED_SIDE: u32 = 40;

/// Largest file without and with Premium (`kFileSizeLimit`, `kFileSizePremiumLimit`).
pub(crate) const fn size_limit(is_premium: bool) -> i64 {
    if is_premium {
        tg_chat::media_prepare::FILE_SIZE_PREMIUM_LIMIT
    } else {
        tg_chat::media_prepare::FILE_SIZE_LIMIT
    }
}

/// The name of a file without its folder.
pub(crate) fn name_of(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

/// A chosen file that cannot be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedFile {
    /// Its name, without the folder.
    pub name: String,
    /// What is wrong with it.
    pub error: PreparedListError,
}

/// Chosen files after the first look at them ([`list_files`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListedFiles {
    /// The ones that can be sent, in the order they were chosen.
    pub files: Vec<CandidateFile>,
    /// The others.
    pub refused: Vec<RefusedFile>,
}

/// Looks at size and type of the chosen files (`PrepareMediaList`). Asks the disk: call it off the
/// UI thread. What a picture or a video really is, [`FileChecks`] finds out.
#[must_use]
pub fn list_files(paths: Vec<PathBuf>, is_premium: bool) -> ListedFiles {
    let mut listed = ListedFiles::default();
    for path in paths {
        let shown = path.to_string_lossy().into_owned();
        let found = std::fs::metadata(&path);
        let size = found
            .as_ref()
            .map_or(0, |m| i64::try_from(m.len()).unwrap_or(i64::MAX));
        let error = match &found {
            Ok(m) if m.is_dir() => PreparedListError::Directory,
            Ok(m) if !m.is_file() || size == 0 => PreparedListError::EmptyFile,
            Err(_) => PreparedListError::EmptyFile,
            Ok(_) if size > size_limit(is_premium) => PreparedListError::TooLargeFile,
            // A path that is no text cannot be passed on to FFmpeg and the upload.
            Ok(_) if path.to_str().is_none() => PreparedListError::NonLocalUrl,
            Ok(_) if std::fs::File::open(&path).is_err() => PreparedListError::Unreadable,
            Ok(_) => PreparedListError::None,
        };
        if error != PreparedListError::None {
            let name = name_of(&shown).to_owned();
            listed.refused.push(RefusedFile { name, error });
            continue;
        }
        let mime = mime_of(&path);
        listed.files.push(CandidateFile {
            path: shown,
            is_local: true,
            is_dir: false,
            is_readable_file: true,
            size,
            probe: guess(&mime),
            mime,
        });
    }
    listed
}

/// By the name, else by the first bytes (`Core::MimeTypeForFile`).
fn mime_of(path: &Path) -> String {
    use std::io::Read;
    if let Some(known) = tg_media::document::mime_type_for_filename(&path.to_string_lossy()) {
        return known.name.to_owned();
    }
    let mut start = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(64).read_to_end(&mut start));
    read.ok()
        .and_then(|_| tg_media::document::mime_type_for_data(&start))
        .map_or("application/octet-stream", |known| known.name)
        .to_owned()
}

/// What a file of this type probably is, until it is read.
fn guess(mime: &str) -> ProbedMedia {
    if mime.starts_with("image/") {
        ProbedMedia::Image {
            dimensions: tg_chat::Size::new(320, 240),
            animated: mime == "image/gif",
        }
    } else if tg_video::is_mime_sent_as_video(mime) || mime == "video/webm" {
        ProbedMedia::Video {
            thumbnail_dimensions: tg_chat::Size::new(320, 180),
            has_audio: true,
            is_gifv: false,
            is_webm_sticker: false,
            modified_as_gif: false,
        }
    } else if mime.starts_with("audio/") {
        ProbedMedia::Song
    } else {
        ProbedMedia::Other
    }
}

/// A picture as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedPicture {
    /// Width after the rotation stored in the file.
    pub width: u32,
    /// Height after the rotation stored in the file.
    pub height: u32,
    /// It moves: it is no photo.
    pub animated: bool,
    /// Tiny preview for the pending bubble.
    pub stripped: Vec<u8>,
}

/// What a file turned out to be.
#[derive(Debug)]
enum Content {
    Picture(PreparedPicture),
    Video(Arc<PreparedVideo>),
    Song,
    /// It goes out as a file.
    Other,
}

/// A file that was read, with its picture for the box.
#[derive(Debug)]
struct ReadFile {
    content: Content,
    preview: Option<Arc<RgbaImage>>,
}

#[derive(Debug)]
enum Check {
    Reading,
    /// Nothing at that path (sample data): the candidate stays as it was described.
    NoFile,
    Read(Box<ReadFile>),
}

/// Something to read: the file at that path, or these bytes that stand for it.
type Job = (String, String, Option<Arc<Vec<u8>>>);

/// Files one background thread reads, one after another.
#[derive(Debug)]
struct Batch {
    paths: Vec<String>,
    /// `None`: there is no file at the path.
    results: Receiver<(String, Option<ReadFile>)>,
}

/// What the files of the box are, by path.
#[derive(Debug, Default)]
pub struct FileChecks {
    files: HashMap<String, Check>,
    batches: Vec<Batch>,
    /// The candidates have to look at the results again.
    stale: bool,
    /// How many candidates got their results.
    applied: usize,
}

impl FileChecks {
    /// Whether a file is still being read.
    #[must_use]
    pub fn is_reading(&self) -> bool {
        !self.batches.is_empty()
    }

    fn read(&self, path: &str) -> Option<&ReadFile> {
        match self.files.get(path) {
            Some(Check::Read(file)) => Some(file),
            _ => None,
        }
    }

    /// What the file at `path` is, once it is read as a video.
    #[must_use]
    pub fn video(&self, path: &str) -> Option<&Arc<PreparedVideo>> {
        match &self.read(path)?.content {
            Content::Video(video) => Some(video),
            _ => None,
        }
    }

    /// What the file at `path` is, once it is read as a picture.
    #[must_use]
    pub fn picture(&self, path: &str) -> Option<&PreparedPicture> {
        match &self.read(path)?.content {
            Content::Picture(picture) => Some(picture),
            _ => None,
        }
    }

    /// The picture of the file at `path` for the box.
    pub(crate) fn preview(&self, path: &str) -> Option<&Arc<RgbaImage>> {
        self.read(path)?.preview.as_ref()
    }

    /// Whether the file at `path` is music.
    pub(crate) fn is_song(&self, path: &str) -> bool {
        matches!(self.read(path), Some(file) if matches!(file.content, Content::Song))
    }

    /// Whether the file at `path` is still being read.
    pub(crate) fn reads(&self, path: &str) -> bool {
        matches!(self.files.get(path), Some(Check::Reading))
    }

    /// Whether there is a file at `path`, not just sample data.
    pub(crate) fn is_real(&self, path: &str) -> bool {
        matches!(self.files.get(path), Some(Check::Reading | Check::Read(_)))
    }

    pub(crate) fn videos(&self) -> HashMap<String, Arc<PreparedVideo>> {
        self.files
            .keys()
            .filter_map(|path| Some((path.clone(), Arc::clone(self.video(path)?))))
            .collect()
    }

    pub(crate) fn pictures(&self) -> HashMap<String, PreparedPicture> {
        self.files
            .keys()
            .filter_map(|path| Some((path.clone(), self.picture(path)?.clone())))
            .collect()
    }

    /// The file left the box: when it comes again, it is read again.
    pub(crate) fn forget(&mut self, path: &str) {
        self.files.remove(path);
    }

    /// Reads `bytes`, which are sent for the picture at `path`.
    pub(crate) fn read_bytes(&mut self, path: &str, bytes: Arc<Vec<u8>>, ctx: &egui::Context) {
        self.files.insert(path.to_owned(), Check::Reading);
        self.spawn(vec![(path.to_owned(), String::new(), Some(bytes))], ctx);
    }

    /// Starts reading the files that are new among `candidates`, or the bytes that `instead` has for them,
    /// and puts the results that are there into them. `true` if a candidate changed.
    pub(crate) fn update(
        &mut self,
        candidates: &mut [CandidateFile],
        instead: impl Fn(&str) -> Option<Arc<Vec<u8>>>,
        edits: &HashMap<String, VideoModifications>,
        ctx: &egui::Context,
    ) -> bool {
        self.start(candidates, instead, ctx);
        self.collect();
        if !self.stale && self.applied == candidates.len() {
            return false;
        }
        self.stale = false;
        self.applied = candidates.len();
        let mut changed = false;
        for file in candidates {
            let Some(read) = self.read(&file.path) else {
                continue;
            };
            file.probe = match &read.content {
                Content::Video(video) => {
                    file.size = i64::try_from(video.file_size).unwrap_or(i64::MAX);
                    ProbedMedia::Video {
                        thumbnail_dimensions: tg_chat::Size::new(
                            video.width as i32,
                            video.height as i32,
                        ),
                        has_audio: video.has_audio,
                        is_gifv: video.is_gifv,
                        is_webm_sticker: video.is_webm_sticker,
                        modified_as_gif: edits.get(&file.path).is_some_and(|m| m.gif),
                    }
                }
                Content::Picture(picture) => ProbedMedia::Image {
                    dimensions: tg_chat::Size::new(picture.width as i32, picture.height as i32),
                    animated: picture.animated,
                },
                Content::Song => ProbedMedia::Song,
                Content::Other => ProbedMedia::Other,
            };
            changed = true;
        }
        changed
    }

    fn start(
        &mut self,
        candidates: &[CandidateFile],
        instead: impl Fn(&str) -> Option<Arc<Vec<u8>>>,
        ctx: &egui::Context,
    ) {
        let mut jobs: Vec<Job> = Vec::new();
        for file in candidates {
            if self.files.contains_key(&file.path) {
                continue;
            }
            // Sample data has no folder. Whether there is a file, the thread finds out: a network drive that
            // does not answer would hold the window.
            let check = if let Some(bytes) = instead(&file.path) {
                jobs.push((file.path.clone(), String::new(), Some(bytes)));
                Check::Reading
            } else if Path::new(&file.path).is_absolute() {
                jobs.push((file.path.clone(), file.mime.clone(), None));
                Check::Reading
            } else {
                Check::NoFile
            };
            self.files.insert(file.path.clone(), check);
        }
        if !jobs.is_empty() {
            self.spawn(jobs, ctx);
        }
    }

    fn spawn(&mut self, jobs: Vec<Job>, ctx: &egui::Context) {
        let paths = jobs.iter().map(|(path, ..)| path.clone()).collect();
        let (sender, results) = channel();
        let ctx = ctx.clone();
        let width = (PREVIEW_WIDTH * ctx.pixels_per_point()).ceil().max(1.0) as u32;
        // A thread that does not start drops the sender, `collect` sees that.
        let _ = std::thread::Builder::new()
            .name("attach-files".to_owned())
            .spawn(move || {
                for (path, mime, bytes) in jobs {
                    let there = bytes.is_some() || Path::new(&path).is_file();
                    let file = there.then(|| read_file(&path, &mime, bytes, width));
                    let closed = sender.send((path, file)).is_err();
                    ctx.request_repaint();
                    if closed {
                        return;
                    }
                }
                drop(sender);
                ctx.request_repaint();
            });
        self.batches.push(Batch { paths, results });
    }

    /// Takes the results that are there.
    fn collect(&mut self) {
        let (files, stale) = (&mut self.files, &mut self.stale);
        self.batches.retain(|batch| {
            loop {
                match batch.results.try_recv() {
                    Ok((path, read)) => {
                        *stale = true;
                        // Not there: it was removed from the box meanwhile.
                        if let Some(check) = files.get_mut(&path) {
                            *check = read.map_or(Check::NoFile, |file| Check::Read(Box::new(file)));
                        }
                    }
                    Err(TryRecvError::Empty) => return true,
                    Err(TryRecvError::Disconnected) => {
                        for path in &batch.paths {
                            if let Some(check @ Check::Reading) = files.get_mut(path) {
                                *stale = true;
                                *check = Check::Read(Box::new(ReadFile {
                                    content: Content::Other,
                                    preview: None,
                                }));
                            }
                        }
                        return false;
                    }
                }
            }
        });
    }
}

/// `FileLoadTask::ReadMediaInformation`: music, a video, a picture, or none of them.
/// `width` is the width of the preview in pixels.
fn read_file(path: &str, mime: &str, bytes: Option<Arc<Vec<u8>>>, width: u32) -> ReadFile {
    let from_disk = bytes.is_none();
    if from_disk && mime.starts_with("audio/") {
        let content = if tg_audio::AudioInput::from_path(path)
            .and_then(tg_audio::AudioDecoder::open)
            .is_ok()
        {
            Content::Song
        } else {
            Content::Other
        };
        return ReadFile {
            content,
            preview: None,
        };
    }
    if from_disk
        && tg_video::is_video_file(path, mime)
        && let Ok(video) = tg_video::prepare_video(Path::new(path))
    {
        let first = image::load_from_memory(&video.thumb.jpeg).ok();
        return ReadFile {
            content: Content::Video(Arc::new(video)),
            preview: first.map(|image| preview_of(&image.to_rgba8(), width)),
        };
    }
    let picture = (!from_disk || mime.starts_with("image/"))
        .then(|| {
            read_image(ReadArgs {
                content: bytes.map(|b| b.to_vec()).unwrap_or_default(),
                path: Some(PathBuf::from(path)),
                force_opaque: true,
                ..ReadArgs::default()
            })
            .ok()
        })
        .flatten();
    match picture {
        Some(read) => {
            let small = scaled(&read.image, STRIPPED_SIDE);
            ReadFile {
                preview: Some(preview_of(&read.image, width)),
                content: Content::Picture(PreparedPicture {
                    width: read.image.width(),
                    height: read.image.height(),
                    animated: read.animated,
                    stripped: tg_media::image::inline::encode_stripped_thumb(&small),
                }),
            }
        }
        None => ReadFile {
            content: Content::Other,
            preview: None,
        },
    }
}

fn scaled(image: &RgbaImage, side: u32) -> RgbaImage {
    if image.width() <= side && image.height() <= side {
        return image.clone();
    }
    let (width, height) =
        tg_media::image::prepare::shrink_to_keep_aspect(image.width(), image.height(), side, side);
    image::imageops::thumbnail(image, width.max(1), height.max(1))
}

/// Not wider than `width`; a very high picture is cut to four times that.
pub(crate) fn preview_of(image: &RgbaImage, width: u32) -> Arc<RgbaImage> {
    let small = if image.width() > width {
        let height = u64::from(image.height()) * u64::from(width) / u64::from(image.width());
        let height = u32::try_from(height).unwrap_or(u32::MAX).max(1);
        // `thumbnail` averages all pixels: no jagged lines, and quick for large photos.
        image::imageops::thumbnail(image, width, height)
    } else {
        image.clone()
    };
    let limit = width.saturating_mul(4);
    Arc::new(if small.height() > limit {
        let top = (small.height() - limit) / 2;
        image::imageops::crop_imm(&small, 0, top, small.width(), limit).to_image()
    } else {
        small
    })
}

/// The picture the photo editor works on, not larger than a photo can be sent.
pub(crate) fn picture_to_edit(path: &str, bytes: Option<Arc<Vec<u8>>>) -> Option<RgbaImage> {
    let side = tg_media::image::sizes::PHOTO_SIDE_LIMIT;
    let read = read_image(ReadArgs {
        content: bytes.map(|b| b.to_vec()).unwrap_or_default(),
        path: Some(PathBuf::from(path)),
        max_size: Some((side, side)),
        force_opaque: true,
        ..ReadArgs::default()
    });
    Some(read.ok()?.image)
}

/// Which of `files` (path and size) are not there any more, or are other files now. Asks the disk.
pub(crate) fn gone(files: &[(String, i64)]) -> Vec<String> {
    let mut gone = Vec::new();
    for (path, size) in files {
        let there = std::fs::metadata(path)
            .is_ok_and(|m| m.is_file() && i64::try_from(m.len()).is_ok_and(|now| now == *size))
            && std::fs::File::open(path).is_ok();
        if !there {
            gone.push(path.clone());
        }
    }
    gone
}

/// The edits the video editor starts with: a video without sound is a GIF unless the person says
/// otherwise (`PrepareDetails`: `modifications.gif = !hasAudio`).
pub(crate) fn first_edits(video: Option<&Arc<PreparedVideo>>) -> Option<VideoModifications> {
    video
        .filter(|video| !video.has_audio)
        .map(|_| VideoModifications {
            gif: true,
            ..VideoModifications::default()
        })
}

/// One video as it goes out, and what its bubble shows until the server has it.
struct VideoToSend {
    outgoing: OutgoingVideo,
    width: i32,
    height: i32,
    duration_secs: u32,
    stripped_thumb: Option<Vec<u8>>,
}

fn video_to_send(sub: &AttachFilesSubmission, file: &PreparedFile) -> VideoToSend {
    let prepared = sub.prepared_videos.get(&file.path);
    let mods = sub.edited_videos.get(&file.path);
    let size = prepared.map_or(
        Size::new(
            file.original_dimensions.width,
            file.original_dimensions.height,
        ),
        |v| Size::new(v.width as i32, v.height as i32),
    );
    let duration_ms =
        prepared.map_or_else(|| mods.map_or(0, |m| m.till_ms), |video| video.duration_ms);
    let has_audio = file.video_has_audio;
    let edited = mods.filter(|m| video_edited(m, size, duration_ms, has_audio));
    let shown_size = edited.map_or(size, |m| transcoded_size(size, m));
    let shown_ms = edited.map_or(duration_ms, |m| {
        transcoded_duration_ms(m.from_ms, m.till_ms, duration_ms)
    });
    let as_gif = mods.map_or(!has_audio, |m| {
        // The editor does not offer the choice for a large file.
        m.gif || (!has_audio && file.size.max(0) as u64 > MAX_GIF_SIZE_BYTES)
    });
    VideoToSend {
        outgoing: OutgoingVideo {
            path: file.path.clone(),
            prepared: prepared.cloned(),
            edit: edited.map(|m| {
                let fps = prepared.map_or(0.0, |video| video.fps);
                video_encode_config(size, fps, m, &VideoEditorData::default())
            }),
            as_gif: Some(as_gif),
            cover_ms: mods.map_or(0, |m| m.cover_ms),
            cover_jpeg: sub.video_covers.get(&file.path).cloned(),
        },
        width: shown_size.width,
        height: shown_size.height,
        duration_secs: ((shown_ms + 500) / 1000).max(0) as u32,
        // The first frame of the file is not the one of a cut or turned video.
        stripped_thumb: prepared
            .filter(|_| edited.is_none())
            .map(|video| video.thumb.stripped.clone()),
    }
}

/// The messages that send the files of the box, each with the number of files in it: one for an album,
/// else one for each file. The first one carries the caption.
pub(crate) fn requests_for(sub: &AttachFilesSubmission) -> Vec<(SendMessageExtended, usize)> {
    let mut requests = Vec::new();
    for group in &sub.groups {
        // With a timer every file is a message of its own.
        let album = group.files.len() > 1 && sub.ttl_seconds.is_none();
        match group.album_type {
            AlbumType::PhotoVideo if album => {
                requests.push((album_request(sub, group), group.files.len()));
            }
            AlbumType::File | AlbumType::Music if album => {
                requests.push((files_request(sub, group), group.files.len()));
            }
            _ => requests.extend(group.files.iter().map(|file| (file_request(sub, file), 1))),
        }
    }
    if let Some((first, _)) = requests.first_mut()
        && !sub.caption.is_empty()
    {
        first.caption_above = sub.caption_above;
        first.text = crate::history::text_bridge::parse_compose_markdown(&sub.caption);
    }
    requests
}

/// The bytes that go out for `file` when it is not read from the disk, under the name `path`.
fn content_for(
    sub: &AttachFilesSubmission,
    file: &PreparedFile,
    path: &str,
) -> Option<OutgoingContent> {
    let bytes = match sub.edited_jpegs.get(&file.path) {
        Some(edited) => Arc::new(edited.clone()),
        None => Arc::clone(sub.contents.get(&file.path)?),
    };
    Some(OutgoingContent {
        path: path.to_owned(),
        bytes,
    })
}

/// Size and preview of a photo.
fn photo_shown(sub: &AttachFilesSubmission, file: &PreparedFile) -> (i32, i32, Option<Vec<u8>>) {
    let size = file.shown_dimensions;
    match sub.prepared_pictures.get(&file.path) {
        Some(picture) => (size.width, size.height, Some(picture.stripped.clone())),
        None => (size.width.max(320), size.height.max(240), None),
    }
}

fn album_request(sub: &AttachFilesSubmission, group: &PreparedGroup) -> SendMessageExtended {
    let mut videos = Vec::new();
    let mut contents = Vec::new();
    let items = group
        .files
        .iter()
        .enumerate()
        .map(|(i, file)| {
            let msg_id = MsgId(9800 + i as i32);
            let fallback_rgb = ([0x4A, 0x8F, 0xC4], [0x2A, 0x50, 0x7A]);
            if file.file_type == PreparedFileType::Video {
                let video = video_to_send(sub, file);
                videos.push(video.outgoing);
                AlbumItem {
                    msg_id,
                    width: video.width,
                    height: video.height,
                    stripped_thumb: video.stripped_thumb,
                    fallback_rgb,
                    video_duration_secs: Some(video.duration_secs),
                    is_gif: false,
                    label: file.path.clone(),
                }
            } else {
                contents.extend(content_for(sub, file, &file.path));
                let (width, height, stripped_thumb) = photo_shown(sub, file);
                AlbumItem {
                    msg_id,
                    width,
                    height,
                    stripped_thumb,
                    fallback_rgb,
                    video_duration_secs: None,
                    is_gif: false,
                    label: file.path.clone(),
                }
            }
        })
        .collect();
    SendMessageExtended {
        media: Some(HistoryMedia::Album(items)),
        videos,
        contents,
        large_photos: sub.way.send_large_photos(),
        spoiler: sub.spoiler,
        spoilers: group
            .files
            .iter()
            .filter(|file| sub.spoilers.contains(&file.path))
            .map(|file| file.path.clone())
            .collect(),
        ..SendMessageExtended::default()
    }
}

/// The name of an edited `file`, which is a JPEG now. Its bytes are found by this name, so no other file of
/// the message may have it.
fn jpeg_name(
    sub: &AttachFilesSubmission,
    file: &PreparedFile,
    contents: &[OutgoingContent],
) -> String {
    let path = Path::new(&file.path);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let others = sub.groups.iter().flat_map(|group| &group.files);
    (1..)
        .map(|n| match n {
            1 => path.with_extension("jpg"),
            n => path.with_file_name(format!("{stem}_{n}.jpg")),
        })
        .map(|name| name.to_string_lossy().into_owned())
        .find(|name| {
            !contents.iter().any(|content| content.path == *name)
                && !others
                    .clone()
                    .any(|other| other.path == *name && other.path != file.path)
        })
        .unwrap_or_default()
}

/// `file` as a document. Edited photos are JPEG whatever they were before; an edited video goes with its
/// edits.
fn as_document(
    sub: &AttachFilesSubmission,
    file: &PreparedFile,
    contents: &mut Vec<OutgoingContent>,
    videos: &mut Vec<OutgoingVideo>,
) -> HistoryMedia {
    if file.file_type == PreparedFileType::Video {
        videos.extend(Some(video_to_send(sub, file).outgoing).filter(|v| v.edit.is_some()));
    }
    let edited = sub.edited_jpegs.get(&file.path);
    let path = match edited {
        Some(_) => jpeg_name(sub, file, contents),
        None => file.path.clone(),
    };
    contents.extend(content_for(sub, file, &path));
    HistoryMedia::Document(DocumentAttachment {
        file_name: path,
        size_bytes: edited.map_or(file.size.max(0) as u64, |jpeg| jpeg.len() as u64),
        mime_type: edited.map_or_else(|| file.mime.clone(), |_| "image/jpeg".to_owned()),
        thumb_rgb: None,
    })
}

/// Documents or music, sent together.
fn files_request(sub: &AttachFilesSubmission, group: &PreparedGroup) -> SendMessageExtended {
    let mut contents = Vec::new();
    let mut videos = Vec::new();
    let mut files = group
        .files
        .iter()
        .map(|file| as_document(sub, file, &mut contents, &mut videos));
    let media = files.next();
    let more_files = files.collect();
    SendMessageExtended {
        media,
        more_files,
        contents,
        videos,
        ..SendMessageExtended::default()
    }
}

fn file_request(sub: &AttachFilesSubmission, file: &PreparedFile) -> SendMessageExtended {
    let size_bytes = file.size.max(0) as u64;
    let compress = sub.way.send_images_as_photos();
    let mut videos = Vec::new();
    let mut contents = Vec::new();
    let media = match file.file_type {
        PreparedFileType::Photo if compress => {
            contents.extend(content_for(sub, file, &file.path));
            let (width, height, stripped_thumb) = photo_shown(sub, file);
            HistoryMedia::Photo(PhotoAttachment {
                width,
                height,
                stripped_thumb,
                fallback_rgb: ([0x4E, 0x90, 0xC8], [0x26, 0x4D, 0x73]),
                file_name: file.path.clone(),
                size_bytes,
            })
        }
        PreparedFileType::Video if compress => {
            let video = video_to_send(sub, file);
            let is_gif = video.outgoing.as_gif == Some(true);
            videos.push(video.outgoing);
            HistoryMedia::Video(VideoAttachment {
                width: video.width,
                height: video.height,
                duration_secs: video.duration_secs,
                size_bytes,
                is_gif,
                stripped_thumb: video.stripped_thumb,
                fallback_rgb: ([0x3D, 0x6E, 0x9E], [0x1D, 0x35, 0x52]),
                file_name: file.path.clone(),
            })
        }
        // A GIF picture moves in the chat, also when it is sent as a file (`isAnimation`).
        PreparedFileType::None => HistoryMedia::Video(VideoAttachment {
            width: file.original_dimensions.width.max(1),
            height: file.original_dimensions.height.max(1),
            duration_secs: 0,
            size_bytes,
            is_gif: true,
            stripped_thumb: sub
                .prepared_pictures
                .get(&file.path)
                .map(|picture| picture.stripped.clone()),
            fallback_rgb: ([0x3D, 0x6E, 0x9E], [0x1D, 0x35, 0x52]),
            file_name: file.path.clone(),
        }),
        _ => as_document(sub, file, &mut contents, &mut videos),
    };
    SendMessageExtended {
        media: Some(media),
        videos,
        contents,
        large_photos: sub.way.send_large_photos(),
        ttl_seconds: sub.ttl_seconds,
        spoiler: sub.spoiler || sub.spoilers.contains(&file.path),
        ..SendMessageExtended::default()
    }
}
