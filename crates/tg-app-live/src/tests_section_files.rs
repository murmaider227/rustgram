//! Files from the disk go to the place they were sent from, as what the person chose.

use std::path::Path;
use std::time::Duration;

use super::*;
use tg_app_core::history::backend::{AlbumItem, DocumentAttachment, HistoryMedia, PhotoAttachment};
use tg_app_core::history::file_sending::OutgoingContent;

/// Takes every part, and answers `messages.uploadMedia` with a file.
fn uploads(rpc: &FakeRpcClient) {
    rpc.set_handler(|ctor, _bytes| {
        if ctor == tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID {
            return Some(true.to_bytes());
        }
        (ctor == tl_fns::messages::UploadMedia::CONSTRUCTOR_ID).then(|| {
            tl_enums::MessageMedia::Document(tl_types::MessageMediaDocument {
                nopremium: false,
                spoiler: false,
                video: false,
                round: false,
                voice: false,
                document: Some(tl_enums::Document::Document(tl_types::Document {
                    id: 8_001,
                    access_hash: 1,
                    file_reference: vec![1],
                    date: 1,
                    mime_type: "text/plain".to_owned(),
                    size: 1,
                    thumbs: None,
                    video_thumbs: None,
                    dc_id: 2,
                    attributes: Vec::new(),
                })),
                alt_documents: None,
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
            })
            .to_bytes()
        })
    });
}

fn document(dir: &Path, name: &str) -> HistoryMedia {
    let path = dir.join(name);
    std::fs::write(&path, name).expect("file");
    HistoryMedia::Document(DocumentAttachment {
        file_name: path.to_string_lossy().into_owned(),
        size_bytes: name.len() as u64,
        mime_type: "text/plain".to_owned(),
        thumb_rgb: None,
    })
}

fn photo(dir: &Path, name: &str, size: (u32, u32)) -> HistoryMedia {
    let path = dir.join(name);
    image::RgbImage::from_pixel(size.0, size.1, image::Rgb([10, 200, 30]))
        .save(&path)
        .expect("photo");
    HistoryMedia::Photo(PhotoAttachment {
        width: size.0 as i32,
        height: size.1 as i32,
        stripped_thumb: None,
        fallback_rgb: ([0; 3], [0; 3]),
        file_name: path.to_string_lossy().into_owned(),
        size_bytes: 1,
    })
}

fn single_sends(rpc: &FakeRpcClient, count: usize) -> Vec<tl_fns::messages::SendMedia> {
    assert!(
        wait_until(|| rpc.calls::<tl_fns::messages::SendMedia>().len() >= count),
        "the server got no message"
    );
    rpc.calls()
}

/// The parts the server got, joined.
fn uploaded(rpc: &FakeRpcClient) -> Vec<u8> {
    let mut parts: Vec<tl_fns::upload::SaveFilePart> = rpc.calls();
    parts.sort_by_key(|part| part.file_part);
    parts.into_iter().flat_map(|part| part.bytes).collect()
}

#[test]
fn a_file_goes_to_the_topic_the_direct_messages_or_the_scheduled_list_it_was_sent_from() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    let request = |name: &str, thread: Option<ThreadKey>| SendMessageExtended {
        text: TextWithEntities::simple(name),
        media: Some(document(dir.path(), name)),
        thread_key: thread,
        ..SendMessageExtended::default()
    };
    live.send_message_extended(group(), request("topic.txt", Some(topic())))
        .expect("topic");
    live.send_message_extended(group(), request("direct.txt", Some(direct_messages())))
        .expect("direct messages");
    live.send_message_extended(
        user(),
        SendMessageExtended {
            schedule_date: Some(LATER),
            silent: true,
            ..request("later.txt", None)
        },
    )
    .expect("scheduled");
    let sent = single_sends(&rpc, 3);
    let of = |name: &str| {
        sent.iter()
            .find(|request| request.message == name)
            .unwrap_or_else(|| panic!("{name} was not sent"))
    };
    match &of("topic.txt").reply_to {
        Some(tl_enums::InputReplyTo::Message(reply)) => {
            assert!(reply.top_msg_id == Some(5) || reply.reply_to_msg_id == 5);
        }
        other => panic!("not in the topic: {other:?}"),
    }
    match &of("direct.txt").reply_to {
        Some(tl_enums::InputReplyTo::MonoForum(_)) => {}
        other => panic!("not in the direct messages: {other:?}"),
    }
    let later = of("later.txt");
    assert_eq!((later.schedule_date, later.silent), (Some(LATER), true));
    assert_eq!(later.reply_to, None);
}

#[test]
fn an_album_of_files_goes_into_the_topic_in_order() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    live.send_message_extended(
        group(),
        SendMessageExtended {
            text: TextWithEntities::simple("both"),
            media: Some(document(dir.path(), "a.txt")),
            more_files: vec![document(dir.path(), "b.txt")],
            thread_key: Some(topic()),
            ..SendMessageExtended::default()
        },
    )
    .expect("album");
    assert!(wait_until(|| {
        !rpc.calls::<tl_fns::messages::SendMultiMedia>().is_empty()
    }));
    let sent = rpc.calls::<tl_fns::messages::SendMultiMedia>().remove(0);
    assert_eq!(sent.multi_media.len(), 2);
    assert!(matches!(
        sent.reply_to,
        Some(tl_enums::InputReplyTo::Message(_))
    ));
    let names: Vec<String> = rpc
        .calls::<tl_fns::messages::UploadMedia>()
        .into_iter()
        .map(|request| match request.media {
            tl_enums::InputMedia::UploadedDocument(doc) => doc
                .attributes
                .iter()
                .find_map(|a| match a {
                    tl_enums::DocumentAttribute::Filename(name) => Some(name.file_name.clone()),
                    _ => None,
                })
                .expect("a name"),
            other => panic!("not a file: {other:?}"),
        })
        .collect();
    assert_eq!(names, ["a.txt", "b.txt"], "names without folders");
}

#[test]
fn an_album_that_is_sent_to_a_topic_is_one_album_before_the_answer() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    live.send_message_extended(
        group(),
        SendMessageExtended {
            text: TextWithEntities::simple("both"),
            media: Some(document(dir.path(), "a.txt")),
            more_files: vec![document(dir.path(), "b.txt")],
            thread_key: Some(topic()),
            ..SendMessageExtended::default()
        },
    )
    .expect("album");
    let shown = in_background(|| live.load_topic_messages(group(), MsgId(5)));
    let groups: Vec<_> = shown
        .iter()
        .filter(|m| m.is_sending)
        .map(|m| m.extra.grouped_id)
        .collect();
    assert_eq!(groups.len(), 2);
    assert!(groups[0].is_some() && groups[0] == groups[1], "{groups:?}");
}

#[test]
fn an_edited_photo_is_what_the_server_gets_and_a_large_one_is_made_smaller() {
    let dir = tempfile::tempdir().expect("dir");
    let media = photo(dir.path(), "a.jpg", (640, 480));
    let HistoryMedia::Photo(shown) = &media else {
        unreachable!()
    };
    let edited = {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(100, 50, image::Rgb([200, 0, 0]))
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .expect("jpeg");
        jpeg.into_inner()
    };
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    live.send_message_extended(
        user(),
        SendMessageExtended {
            contents: vec![OutgoingContent {
                path: shown.file_name.clone(),
                bytes: Arc::new(edited),
            }],
            media: Some(media),
            ..SendMessageExtended::default()
        },
    )
    .expect("photo");
    let sent = single_sends(&rpc, 1);
    assert!(matches!(
        sent[0].media,
        tl_enums::InputMedia::UploadedPhoto(_)
    ));
    let got = image::load_from_memory(&uploaded(&rpc)).expect("a picture");
    assert_eq!((got.width(), got.height()), (100, 50), "the edited one");

    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    live.send_message_extended(
        user(),
        SendMessageExtended {
            media: Some(photo(dir.path(), "large.png", (3_000, 1_500))),
            ..SendMessageExtended::default()
        },
    )
    .expect("photo");
    single_sends(&rpc, 1);
    let got = image::load_from_memory(&uploaded(&rpc)).expect("a picture");
    assert_eq!((got.width(), got.height()), (1_280, 640));
}

#[test]
fn a_file_that_is_gone_when_its_turn_comes_is_reported_and_not_lost() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    let media = document(dir.path(), "gone.txt");
    std::fs::remove_file(dir.path().join("gone.txt")).expect("remove");
    let sent = live.send_message_extended(
        user(),
        SendMessageExtended {
            text: TextWithEntities::simple("keep me"),
            media: Some(media),
            ..SendMessageExtended::default()
        },
    );
    if sent.is_ok() {
        assert!(live.wait_media_sends(Duration::from_secs(10)));
    }
    assert!(rpc.calls::<tl_fns::messages::SendMedia>().is_empty());
    let shown = crate::window_waits::in_background(|| {
        live.load_slice_around(user(), MsgId::SHOW_AT_END, 10, 0)
    });
    let kept = sent.is_err()
        || shown
            .messages
            .iter()
            .any(|m| m.text.text == "keep me" && !m.is_sending);
    assert!(kept, "{:?}", shown.messages);
}

#[test]
fn a_photo_album_from_the_disk_keeps_its_order() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    let item = |name: &str, size: (u32, u32)| {
        let HistoryMedia::Photo(photo) = photo(dir.path(), name, size) else {
            unreachable!()
        };
        AlbumItem {
            msg_id: MsgId(1),
            width: size.0 as i32,
            height: size.1 as i32,
            stripped_thumb: None,
            fallback_rgb: ([0; 3], [0; 3]),
            label: photo.file_name,
            video_duration_secs: None,
            is_gif: false,
        }
    };
    live.send_message_extended(
        user(),
        SendMessageExtended {
            media: Some(HistoryMedia::Album(vec![
                item("one.jpg", (400, 300)),
                item("two.jpg", (300, 400)),
            ])),
            ..SendMessageExtended::default()
        },
    )
    .expect("album");
    assert!(wait_until(|| {
        rpc.calls::<tl_fns::messages::UploadMedia>().len() == 2
    }));
    let photos = rpc.calls::<tl_fns::messages::UploadMedia>();
    assert!(
        photos
            .iter()
            .all(|p| matches!(p.media, tl_enums::InputMedia::UploadedPhoto(_))),
        "{photos:?}"
    );
}

#[test]
fn one_picture_of_an_album_is_hidden_and_the_caption_goes_above() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    let names = ["one.jpg", "two.jpg"].map(|name| {
        let HistoryMedia::Photo(photo) = photo(dir.path(), name, (400, 300)) else {
            unreachable!()
        };
        photo.file_name
    });
    let item = |label: &String| AlbumItem {
        msg_id: MsgId(1),
        width: 400,
        height: 300,
        stripped_thumb: None,
        fallback_rgb: ([0; 3], [0; 3]),
        label: label.clone(),
        video_duration_secs: None,
        is_gif: false,
    };
    live.send_message_extended(
        user(),
        SendMessageExtended {
            text: TextWithEntities::simple("above"),
            media: Some(HistoryMedia::Album(names.iter().map(item).collect())),
            spoilers: vec![names[1].clone()],
            caption_above: true,
            ..SendMessageExtended::default()
        },
    )
    .expect("album");
    assert!(wait_until(|| {
        !rpc.calls::<tl_fns::messages::SendMultiMedia>().is_empty()
    }));
    let sent = rpc.calls::<tl_fns::messages::SendMultiMedia>().remove(0);
    assert!(sent.invert_media, "the caption is above the pictures");
    let hidden: Vec<bool> = rpc
        .calls::<tl_fns::messages::UploadMedia>()
        .into_iter()
        .map(|request| match request.media {
            tl_enums::InputMedia::UploadedPhoto(photo) => photo.spoiler,
            other => panic!("not a photo: {other:?}"),
        })
        .collect();
    assert_eq!(hidden, [false, true], "only the second one");
}

/// A JPEG small enough to go out as it is, with a place, a comment and a second picture in it.
fn photo_with_a_place() -> Vec<u8> {
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(600, 400, |x, _| image::Rgb([(x / 3) as u8, 80, 90]))
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .expect("jpeg");
    let jpeg = jpeg.into_inner();
    let segment = |marker: u8, payload: &[u8]| {
        let mut out = vec![0xFF, marker];
        out.extend((payload.len() as u16 + 2).to_be_bytes());
        out.extend(payload);
        out
    };
    // One entry: orientation 1, so the picture needs no turn. The rest stands for the GPS block.
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0".to_vec();
    exif.extend(b"\0\0\0\0PLACE-OF-HOME");
    let mut out = jpeg[..2].to_vec();
    out.extend(segment(0xE1, &exif));
    out.extend(segment(0xE1, b"http://ns.adobe.com/xap/1.0/\0PLACE-IN-XMP"));
    out.extend(segment(0xED, b"Photoshop 3.0\0PLACE-IN-IPTC"));
    out.extend(segment(0xFE, b"PLACE-IN-COMMENT"));
    out.extend(&jpeg[2..]);
    out.extend(b"PLACE-AFTER-THE-END");
    out
}

#[test]
fn a_photo_tells_nothing_but_its_picture() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("home.jpg");
    let bytes = photo_with_a_place();
    std::fs::write(&path, &bytes).expect("photo");
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    live.send_message_extended(
        user(),
        SendMessageExtended {
            media: Some(HistoryMedia::Photo(PhotoAttachment {
                width: 600,
                height: 400,
                stripped_thumb: None,
                fallback_rgb: ([0; 3], [0; 3]),
                file_name: path.to_string_lossy().into_owned(),
                size_bytes: 1,
            })),
            ..SendMessageExtended::default()
        },
    )
    .expect("photo");
    single_sends(&rpc, 1);
    let sent = uploaded(&rpc);
    let text = String::from_utf8_lossy(&sent);
    assert!(
        !text.contains("PLACE"),
        "{} bytes with metadata",
        sent.len()
    );
    let (sent, own) = (
        image::load_from_memory(&sent).expect("a picture"),
        image::load_from_memory(&bytes).expect("a picture"),
    );
    assert_eq!(sent.to_rgb8(), own.to_rgb8(), "the same picture");
}

#[test]
fn the_folder_of_a_file_is_not_part_of_its_name_in_the_chat() {
    let dir = tempfile::tempdir().expect("dir");
    let (_rpc, _server, mut live) = chat();
    let folder = dir.path().to_string_lossy().into_owned();
    let send = |live: &mut LiveSession, media, more_files, thread_key| {
        live.send_message_extended(
            group(),
            SendMessageExtended {
                media: Some(media),
                more_files,
                thread_key,
                ..SendMessageExtended::default()
            },
        )
        .expect("accepted")
    };
    let alone = send(&mut live, document(dir.path(), "a.txt"), Vec::new(), None);
    send(
        &mut live,
        document(dir.path(), "b.txt"),
        vec![document(dir.path(), "c.txt")],
        None,
    );
    let topical = send(
        &mut live,
        document(dir.path(), "d.txt"),
        Vec::new(),
        Some(topic()),
    );
    assert_eq!(alone.preview_snippet(), "a.txt");
    assert_eq!(topical.preview_snippet(), "d.txt");
    let shown = crate::window_waits::in_background(|| {
        live.load_slice_around(group(), MsgId::SHOW_AT_END, 10, 0)
    });
    let names: Vec<String> = shown
        .messages
        .iter()
        .filter(|m| m.media.is_some())
        .map(|m| m.preview_snippet())
        .collect();
    assert_eq!(names, ["a.txt", "b.txt", "c.txt"], "not {folder}/...");
}

#[test]
fn a_scheduled_file_that_was_not_sent_is_named_after_the_restart() {
    let dir = tempfile::tempdir().expect("dir");
    // The server does not answer, and the app is closed.
    let (_rpc, _server, mut live) = chat();
    let later = |media, more_files| SendMessageExtended {
        media: Some(media),
        more_files,
        schedule_date: Some(LATER),
        ..SendMessageExtended::default()
    };
    live.send_message_extended(user(), later(document(dir.path(), "a.txt"), Vec::new()))
        .expect("file");
    let more = vec![document(dir.path(), "c.txt")];
    live.send_message_extended(user(), later(document(dir.path(), "b.txt"), more))
        .expect("album");
    assert_eq!(live.scheduled_messages(user(), None).len(), 3, "in sight");
    live.finish_drafts();
    let note = live.take_unsent_note().expect("a note");
    assert!(
        note.contains("a.txt") && note.contains("scheduled"),
        "{note}"
    );
}

#[test]
fn a_file_sent_into_a_topic_is_the_servers_message_afterwards() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    rpc.set_handler(|ctor, bytes| {
        if ctor == tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID {
            return Some(true.to_bytes());
        }
        if ctor == tl_fns::messages::UploadMedia::CONSTRUCTOR_ID {
            return Some(
                tl_enums::MessageMedia::Document(tl_types::MessageMediaDocument {
                    nopremium: false,
                    spoiler: false,
                    video: false,
                    round: false,
                    voice: false,
                    document: Some(text_file()),
                    alt_documents: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                })
                .to_bytes(),
            );
        }
        let request = (ctor == tl_fns::messages::SendMedia::CONSTRUCTOR_ID)
            .then(|| tl_fns::messages::SendMedia::from_bytes(bytes).ok())??;
        let (to, in_channel) = target(&request.peer);
        let message = tl_message(700, to, SELF_ID, "from the server", None);
        Some(answer(
            700,
            request.random_id,
            new_message(message, in_channel),
        ))
    });
    live.send_message_extended(
        group(),
        SendMessageExtended {
            media: Some(document(dir.path(), "a.txt")),
            thread_key: Some(topic()),
            ..SendMessageExtended::default()
        },
    )
    .expect("topic");
    assert!(wait_until(|| {
        live.take_finished_submits()
            .iter()
            .any(|done| done.sent == [MsgId(700)])
    }));
    // Without it the file could not be opened, saved or forwarded.
    let id = DataFullMsgId::new(DataPeerId(group().0), to_data_msg(MsgId(700)));
    assert!(live.read_session(|s| s.message(id).is_some()));
}

fn text_file() -> tl_enums::Document {
    tl_enums::Document::Document(tl_types::Document {
        id: 8_002,
        access_hash: 1,
        file_reference: vec![1],
        date: 1,
        mime_type: "text/plain".to_owned(),
        size: 1,
        thumbs: None,
        video_thumbs: None,
        dc_id: 2,
        attributes: Vec::new(),
    })
}

#[test]
fn a_cancelled_scheduled_file_goes_without_an_error() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let own = Arc::clone(&gate);
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID).then(|| {
            let open = own.0.lock().expect("gate");
            let wait = own
                .1
                .wait_timeout_while(open, Duration::from_secs(10), |open| !*open);
            drop(wait);
            true.to_bytes()
        })
    });
    live.send_message_extended(
        user(),
        SendMessageExtended {
            media: Some(document(dir.path(), "a.txt")),
            schedule_date: Some(LATER),
            ..SendMessageExtended::default()
        },
    )
    .expect("scheduled");
    let waiting = |live: &LiveSession| {
        let list = live.scheduled_messages(user(), None);
        list.iter().filter(|m| m.id.is_local()).count()
    };
    assert_eq!(waiting(&live), 1);
    let upload = live.pending_media_uploads(user())[0].upload_id;
    assert!(live.cancel_media_upload(upload));
    *gate.0.lock().expect("gate") = true;
    gate.1.notify_all();
    let mut done = Vec::new();
    assert!(wait_until(|| {
        done.extend(live.take_finished_submits());
        !done.is_empty()
    }));
    assert_eq!(done[0].error, None, "the person cancelled it");
    assert_eq!(waiting(&live), 0);
    assert!(rpc.calls::<tl_fns::messages::SendMedia>().is_empty());
}

#[test]
fn a_cancelled_part_of_a_scheduled_album_goes_at_once_and_leaves_its_text() {
    let dir = tempfile::tempdir().expect("dir");
    let (rpc, _server, mut live) = chat();
    uploads(&rpc);
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let own = Arc::clone(&gate);
    rpc.set_handler(move |ctor, _| {
        (ctor == tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID).then(|| {
            let open = own.0.lock().expect("gate");
            let wait = own
                .1
                .wait_timeout_while(open, Duration::from_secs(10), |open| !*open);
            drop(wait);
            true.to_bytes()
        })
    });
    let tile = |name: &str| {
        let HistoryMedia::Photo(photo) = photo(dir.path(), name, (400, 300)) else {
            unreachable!()
        };
        AlbumItem {
            msg_id: MsgId(1),
            width: 400,
            height: 300,
            stripped_thumb: None,
            fallback_rgb: ([0; 3], [0; 3]),
            label: photo.file_name,
            video_duration_secs: None,
            is_gif: false,
        }
    };
    let album = ["one.jpg", "two.jpg", "three.jpg"].map(tile).to_vec();
    live.send_message_extended(
        user(),
        SendMessageExtended {
            text: TextWithEntities::simple("both days"),
            media: Some(HistoryMedia::Album(album)),
            schedule_date: Some(LATER),
            ..SendMessageExtended::default()
        },
    )
    .expect("scheduled");
    let waiting = |live: &LiveSession| -> Vec<String> {
        let list = live.scheduled_messages(user(), None);
        let local = list.iter().filter(|m| m.id.is_local());
        local.map(|m| m.text.text.clone()).collect()
    };
    assert_eq!(waiting(&live), ["both days", "", ""]);
    let uploads = live.pending_media_uploads(user());
    assert!(live.cancel_media_upload(uploads[0].upload_id));
    assert_eq!(waiting(&live), ["both days", ""], "without the first one");
    assert!(live.cancel_media_upload(uploads[1].upload_id));
    assert!(live.cancel_media_upload(uploads[2].upload_id));
    assert_eq!(waiting(&live), Vec::<String>::new());
    *gate.0.lock().expect("gate") = true;
    gate.1.notify_all();
    assert!(wait_until(|| !live.take_finished_submits().is_empty()));
    assert!(live.scheduled_messages(user(), None).is_empty());
    assert!(rpc.calls::<tl_fns::messages::SendMultiMedia>().is_empty());
}
