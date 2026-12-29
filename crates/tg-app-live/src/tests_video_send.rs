//! Videos from the disk: what goes to the server is what the file is, and nothing is read on the
//! window's thread. Child module of `tests_upload` for its fake and harness.

use std::path::Path;

use tg_app_core::history::backend::{OutgoingVideo, VideoAttachment};

use super::*;

/// Bytes this thread has read from files so far.
#[cfg(target_os = "linux")]
fn read_by_this_thread() -> u64 {
    std::fs::read_to_string("/proc/thread-self/io")
        .expect("thread counters")
        .lines()
        .find_map(|line| line.strip_prefix("rchar: ")?.parse().ok())
        .expect("rchar")
}

#[test]
#[cfg(target_os = "linux")]
fn the_window_does_not_read_a_large_file() {
    const SIZE: u64 = 64 * 1024 * 1024;
    let h = UploadTestHarness::start();
    h.fake.set_dynamic_handler(Arc::new(|ctor, _raw| {
        (ctor == tl_fns::upload::SaveBigFilePart::CONSTRUCTOR_ID).then(|| Ok(true.to_bytes()))
    }));
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("large.bin");
    std::fs::File::create(&path)
        .and_then(|file| file.set_len(SIZE))
        .expect("large file");
    let mut live = h.live.clone();
    let before = read_by_this_thread();
    let _ = HistoryBackend::send_message_extended(
        &mut live,
        h.bob_peer,
        SendMessageExtended {
            media: Some(HistoryMedia::Document(DocumentAttachment {
                file_name: path.to_string_lossy().into_owned(),
                size_bytes: SIZE,
                mime_type: "application/octet-stream".to_owned(),
                thumb_rgb: None,
            })),
            ..SendMessageExtended::default()
        },
    )
    .expect("the send is accepted");
    let read = read_by_this_thread() - before;
    assert!(read < 1024 * 1024, "the window read {read} bytes");
    assert!(live.wait_media_sends(Duration::from_secs(30)));
    let parts = h
        .fake
        .recorded_calls_of(tl_fns::upload::SaveBigFilePart::CONSTRUCTOR_ID);
    assert_eq!(parts.len(), 512, "128 KiB each");
    h.shutdown();
}

/// Every part and media is taken; `messages.uploadMedia` answers with a document or a photo.
fn serve(h: &UploadTestHarness) {
    h.fake.set_dynamic_handler(Arc::new(|ctor, raw| {
        if ctor == tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID {
            return Some(Ok(true.to_bytes()));
        }
        if ctor != tl_fns::messages::UploadMedia::CONSTRUCTOR_ID {
            return None;
        }
        let req = tl_fns::messages::UploadMedia::from_bytes(raw).ok()?;
        let media = match req.media {
            tl_enums::InputMedia::UploadedDocument(doc) => {
                tl_enums::MessageMedia::Document(tl_types::MessageMediaDocument {
                    nopremium: false,
                    spoiler: false,
                    video: true,
                    round: false,
                    voice: false,
                    document: Some(tl_enums::Document::Document(tl_types::Document {
                        id: 8_001,
                        access_hash: 1,
                        file_reference: vec![1],
                        date: NOW_SECS,
                        mime_type: doc.mime_type,
                        size: 1,
                        thumbs: None,
                        video_thumbs: None,
                        dc_id: 2,
                        attributes: doc.attributes,
                    })),
                    alt_documents: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                })
            }
            _ => tl_enums::MessageMedia::Photo(tl_types::MessageMediaPhoto {
                spoiler: false,
                live_photo: false,
                photo: Some(tl_enums::Photo::Photo(tl_types::Photo {
                    has_stickers: false,
                    id: 7_001,
                    access_hash: 1,
                    file_reference: vec![1],
                    date: NOW_SECS,
                    sizes: Vec::new(),
                    video_sizes: None,
                    dc_id: 2,
                })),
                ttl_seconds: None,
                video: None,
            }),
        };
        Some(Ok(media.to_bytes()))
    }));
}

fn clip(path: &Path, length_ms: u32, sound: bool) -> String {
    tg_video::generate_test_clip(path, 640, 360, 10, length_ms, sound).expect("test clip");
    path.to_string_lossy().into_owned()
}

fn video_message(path: &str, video: Option<OutgoingVideo>) -> SendMessageExtended {
    SendMessageExtended {
        media: Some(HistoryMedia::Video(VideoAttachment {
            width: 1,
            height: 1,
            duration_secs: 0,
            size_bytes: 0,
            is_gif: false,
            stripped_thumb: None,
            fallback_rgb: ([0; 3], [0; 3]),
            file_name: path.to_owned(),
        })),
        videos: video.into_iter().collect(),
        ..SendMessageExtended::default()
    }
}

fn album_item(path: &str, video_duration_secs: Option<u32>) -> AlbumItem {
    AlbumItem {
        msg_id: MsgId(1),
        width: 640,
        height: 360,
        stripped_thumb: None,
        fallback_rgb: ([0; 3], [0; 3]),
        video_duration_secs,
        is_gif: false,
        label: path.to_owned(),
    }
}

/// Sends `request` with `dir/temp` as the folder of the account and returns the documents the
/// server got, in order: of `messages.uploadMedia` for an album, else of `messages.sendMedia`.
fn sent_documents(
    dir: &Path,
    request: SendMessageExtended,
) -> Vec<tl_types::InputMediaUploadedDocument> {
    let h = UploadTestHarness::start();
    serve(&h);
    let mut live = h.live.clone();
    live.set_account_temp_dir(dir.join("temp"));
    HistoryBackend::send_message_extended(&mut live, h.bob_peer, request).expect("accepted");
    assert!(live.wait_media_sends(Duration::from_secs(30)));
    let uploaded = h
        .fake
        .recorded_calls_of(tl_fns::messages::UploadMedia::CONSTRUCTOR_ID)
        .into_iter()
        .map(|raw| {
            tl_fns::messages::UploadMedia::from_bytes(&raw)
                .expect("request")
                .media
        });
    let sent = h
        .fake
        .recorded_calls_of(tl_fns::messages::SendMedia::CONSTRUCTOR_ID)
        .into_iter()
        .map(|raw| {
            tl_fns::messages::SendMedia::from_bytes(&raw)
                .expect("request")
                .media
        });
    let documents = uploaded
        .chain(sent)
        .filter_map(|media| match media {
            tl_enums::InputMedia::UploadedDocument(doc) => Some(doc),
            _ => None,
        })
        .collect();
    drop(live);
    h.shutdown();
    let left = std::fs::read_dir(dir.join("temp/video_edit")).map_or(0, Iterator::count);
    assert_eq!(left, 0, "converted copies are deleted");
    documents
}

fn video_of(doc: &tl_types::InputMediaUploadedDocument) -> &tl_types::DocumentAttributeVideo {
    doc.attributes
        .iter()
        .find_map(|a| match a {
            tl_enums::DocumentAttribute::Video(video) => Some(video),
            _ => None,
        })
        .expect("a video")
}

fn is_gif(doc: &tl_types::InputMediaUploadedDocument) -> bool {
    doc.attributes
        .iter()
        .any(|a| matches!(a, tl_enums::DocumentAttribute::Animated))
}

fn name_of(doc: &tl_types::InputMediaUploadedDocument) -> &str {
    doc.attributes
        .iter()
        .find_map(|a| match a {
            tl_enums::DocumentAttribute::Filename(name) => Some(name.file_name.as_str()),
            _ => None,
        })
        .expect("a name")
}

#[test]
fn a_video_is_sent_with_what_its_file_says() {
    let dir = tempfile::tempdir().expect("dir");
    let path = clip(&dir.path().join("clip.mp4"), 3_000, true);
    let docs = sent_documents(dir.path(), video_message(&path, None));
    let video = video_of(&docs[0]);
    // The generated clip ends with the start of its last frame, a tenth of a second early.
    assert!((video.duration - 3.0).abs() < 0.15, "{video:?}");
    assert_eq!((video.w, video.h), (640, 360));
    assert!(!video.nosound && !docs[0].nosound_video && !is_gif(&docs[0]));
    assert!(docs[0].thumb.is_some(), "the first frame");
}

#[test]
fn a_silent_video_is_a_gif_alone_and_a_silent_video_in_an_album() {
    let dir = tempfile::tempdir().expect("dir");
    let path = clip(&dir.path().join("silent.mp4"), 1_000, false);
    let alone = sent_documents(dir.path(), video_message(&path, None));
    assert!(is_gif(&alone[0]) && video_of(&alone[0]).nosound);

    let photo = dir.path().join("a.png");
    std::fs::write(&photo, encode_test_png(4, 4)).expect("photo");
    let album = HistoryMedia::Album(vec![
        album_item(&photo.to_string_lossy(), None),
        album_item(&path, Some(1)),
    ]);
    let grouped = sent_documents(
        dir.path(),
        SendMessageExtended {
            media: Some(album),
            ..SendMessageExtended::default()
        },
    );
    assert_eq!(grouped.len(), 1, "the photo is a photo");
    assert!(!is_gif(&grouped[0]) && grouped[0].nosound_video);
    assert!(video_of(&grouped[0]).nosound);
}

#[test]
fn the_videos_of_an_album_are_cut_muted_and_covered_each_for_itself() {
    let dir = tempfile::tempdir().expect("dir");
    let first = clip(&dir.path().join("first.mp4"), 3_000, true);
    let second = clip(&dir.path().join("second.mp4"), 2_000, true);
    let request = SendMessageExtended {
        media: Some(HistoryMedia::Album(vec![
            album_item(&first, Some(1)),
            album_item(&second, Some(2)),
        ])),
        videos: vec![
            OutgoingVideo {
                path: second,
                cover_jpeg: Some(encode_test_png(4, 4)),
                ..OutgoingVideo::default()
            },
            OutgoingVideo {
                path: first,
                edit: Some(tg_video::VideoEncodeConfig {
                    from_ms: 1_000,
                    till_ms: 2_000,
                    remove_audio: true,
                    ..tg_video::VideoEncodeConfig::default()
                }),
                as_gif: Some(false),
                cover_ms: 1_500,
                ..OutgoingVideo::default()
            },
        ],
        spoiler: true,
        ..SendMessageExtended::default()
    };
    let docs = sent_documents(dir.path(), request);
    assert_eq!(docs.len(), 2);
    assert_eq!(
        (name_of(&docs[0]), name_of(&docs[1])),
        ("first.mp4", "second.mp4")
    );
    assert!(docs.iter().all(|doc| doc.spoiler && doc.thumb.is_some()));

    let cut = video_of(&docs[0]);
    assert!((cut.duration - 1.0).abs() < 0.2, "{cut:?}");
    assert!(cut.nosound);
    assert_eq!(cut.video_start_ts, Some(0.5), "counted from the cut");
    assert!(docs[0].video_cover.is_none());

    let whole = video_of(&docs[1]);
    assert!((whole.duration - 2.0).abs() < 0.15, "{whole:?}");
    assert!(!whole.nosound);
    assert!(docs[1].video_cover.is_some());
}

#[test]
fn a_silent_video_of_another_format_becomes_an_mp4_gif() {
    let dir = tempfile::tempdir().expect("dir");
    let path = clip(&dir.path().join("silent.mov"), 1_000, false);
    let docs = sent_documents(dir.path(), video_message(&path, None));
    assert_eq!(docs[0].mime_type, "video/mp4");
    assert_eq!(name_of(&docs[0]), "silent.mp4");
    assert!(is_gif(&docs[0]));
}

#[test]
fn a_broken_video_is_sent_as_a_file_and_never_without_its_timer() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("broken.mp4");
    std::fs::write(&path, b"only the name is a video").expect("write");
    let path = path.to_string_lossy();
    let docs = sent_documents(dir.path(), video_message(&path, None));
    assert!(docs[0].force_file);
    assert_eq!(docs[0].attributes.len(), 1, "only the name");

    let timed = SendMessageExtended {
        ttl_seconds: Some(10),
        ..video_message(&path, None)
    };
    assert!(sent_documents(dir.path(), timed).is_empty());
}

#[test]
fn a_cut_video_sent_as_a_file_is_the_cut_one() {
    let dir = tempfile::tempdir().expect("dir");
    let path = clip(&dir.path().join("clip.mp4"), 3_000, true);
    let request = SendMessageExtended {
        media: Some(HistoryMedia::Document(DocumentAttachment {
            file_name: path.clone(),
            size_bytes: 1,
            mime_type: "video/mp4".to_owned(),
            thumb_rgb: None,
        })),
        videos: vec![OutgoingVideo {
            path: path.clone(),
            edit: Some(tg_video::VideoEncodeConfig {
                from_ms: 1_000,
                till_ms: 2_000,
                ..tg_video::VideoEncodeConfig::default()
            }),
            ..OutgoingVideo::default()
        }],
        ..SendMessageExtended::default()
    };
    let h = UploadTestHarness::start();
    serve(&h);
    let mut live = h.live.clone();
    live.set_account_temp_dir(dir.path().join("temp"));
    HistoryBackend::send_message_extended(&mut live, h.bob_peer, request).expect("accepted");
    assert!(live.wait_media_sends(Duration::from_secs(30)));
    let sent = h
        .fake
        .recorded_calls_of(tl_fns::messages::SendMedia::CONSTRUCTOR_ID);
    let sent = tl_fns::messages::SendMedia::from_bytes(&sent[0]).expect("request");
    let tl_enums::InputMedia::UploadedDocument(doc) = sent.media else {
        panic!("not a file");
    };
    assert!(doc.force_file, "as a file");
    assert_eq!(name_of(&doc), "clip.mp4");
    let mut parts: Vec<_> = h
        .fake
        .recorded_calls_of(tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID)
        .iter()
        .map(|raw| tl_fns::upload::SaveFilePart::from_bytes(raw).expect("part"))
        .collect();
    let tl_enums::InputFile::InputFile(file) = &doc.file else {
        panic!("not a small file");
    };
    parts.retain(|part| part.file_id == file.id);
    parts.sort_by_key(|part| part.file_part);
    let got = dir.path().join("got.mp4");
    let bytes: Vec<u8> = parts.into_iter().flat_map(|part| part.bytes).collect();
    std::fs::write(&got, bytes).expect("write");
    let length = tg_video::prepare_video(&got).expect("a video").duration_ms;
    assert!((800..1_300).contains(&length), "{length} ms");
    drop(live);
    h.shutdown();
}

#[test]
fn hundreds_of_files_one_by_one_do_not_stop_the_queue() {
    // More than the threads the runtime has for work that waits.
    const COUNT: usize = 600;
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("a.bin");
    std::fs::write(&path, b"small").expect("file");
    let h = UploadTestHarness::start();
    serve(&h);
    let mut live = h.live.clone();
    for _ in 0..COUNT {
        HistoryBackend::send_message_extended(
            &mut live,
            h.bob_peer,
            SendMessageExtended {
                media: Some(HistoryMedia::Document(DocumentAttachment {
                    file_name: path.to_string_lossy().into_owned(),
                    size_bytes: 5,
                    mime_type: "application/octet-stream".to_owned(),
                    thumb_rgb: None,
                })),
                ..SendMessageExtended::default()
            },
        )
        .expect("accepted");
    }
    let done = live.wait_media_sends(Duration::from_secs(60));
    let sent = h
        .fake
        .recorded_calls_of(tl_fns::messages::SendMedia::CONSTRUCTOR_ID)
        .len();
    if !done {
        // The runtime could not stop either.
        std::mem::forget((live, h));
        panic!("the queue stands after {sent} files");
    }
    assert_eq!(sent, COUNT);
    drop(live);
    h.shutdown();
}
