//! Sends, uploads, downloads and updates fit on the threads of the program. Its tokio workers have the usual
//! 2 MB of stack; the test threads have 16 MB (`RUST_MIN_STACK`), which would hide a frame that is too
//! large. Child module of `tests_upload` for its fake and harness.

use std::path::Path;

use tg_app_core::history::backend::VideoAttachment;
use tg_app_core::history::file_sending::OutgoingContent;

use super::*;
use crate::media::ResolvedMediaLocation;

/// The stack of a thread of the program.
const STACK: usize = 2 * 1024 * 1024;

/// How much of it is watched: the rest is left for the start of the thread.
const WATCHED: usize = STACK - 64 * 1024;

/// A path may use this much, so that the real network client below it has room too.
const LIMIT: usize = 1024 * 1024;

const PATTERN: u8 = 0xA5;

/// Addresses of the watched parts.
type Stacks = Arc<Mutex<Vec<usize>>>;

/// Fills the unused stack of this thread with [`PATTERN`].
#[inline(never)]
fn paint(stacks: &Stacks) {
    let mut area = [PATTERN; WATCHED];
    let area = std::hint::black_box(&mut area);
    stacks.lock().expect("stacks").push(area.as_ptr() as usize);
}

/// The most that was used of one of the stacks.
fn deepest(stacks: &Stacks) -> usize {
    let used = |start: usize| {
        let untouched = (0..WATCHED)
            .take_while(|at| {
                // SAFETY: the threads live as long as the runtime, which the caller holds, and nothing
                // runs on them any more. The bytes are only looked at.
                let byte = unsafe { std::ptr::read_volatile((start + at) as *const u8) };
                byte == PATTERN
            })
            .count();
        WATCHED - untouched
    };
    let stacks = stacks.lock().expect("stacks");
    stacks.iter().map(|&start| used(start)).max().unwrap_or(0)
}

/// Runs `path` on threads like those of the program and tells how much of their stack it took.
fn check(name: &str, path: impl FnOnce(&UploadTestHarness, &Path)) {
    let stacks = Stacks::default();
    let painted = Arc::clone(&stacks);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(STACK)
        // Idle threads end after 10 seconds otherwise, and their stack is not there to look at.
        .thread_keep_alive(Duration::from_secs(3_600))
        .on_thread_start(move || paint(&painted))
        .enable_all()
        .build()
        .expect("runtime");
    let dir = tempfile::tempdir().expect("dir");
    let h = UploadTestHarness::start_on(Some(runtime.handle().clone()));
    h.live.set_account_temp_dir(dir.path().join("temp"));
    serve(&h);
    path(&h, dir.path());
    let used = deepest(&stacks);
    println!("{name}: {} KB", used / 1024);
    h.shutdown();
    runtime.shutdown_timeout(Duration::from_secs(5));
    assert!(used < LIMIT, "{name} takes {} KB of stack", used / 1024);
}

fn received(id: i32, media: tl_enums::MessageMedia) -> tl_enums::Message {
    let mut message = synthetic_tl_message(id, 810_002, 810_002, false, "with a file");
    if let tl_enums::Message::Message(m) = &mut message {
        m.media = Some(media);
    }
    message
}

fn document() -> tl_enums::MessageMedia {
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
            date: NOW_SECS,
            mime_type: "text/plain".to_owned(),
            size: 5,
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
}

/// Answers without reading the requests: that would take stack of its own.
fn serve(h: &UploadTestHarness) {
    let done = true.to_bytes();
    let media = document().to_bytes();
    let sent = make_updates_with_messages(vec![received(900, document())]).to_bytes();
    let part = tl_enums::upload::File::File(tl_types::upload::File {
        r#type: tl_enums::storage::FileType::FilePartial,
        mtime: NOW_SECS,
        bytes: b"bytes".to_vec(),
    })
    .to_bytes();
    let missed = tl_enums::updates::Difference::Difference(tl_types::updates::Difference {
        topics: None,
        new_messages: vec![received(902, document())],
        new_encrypted_messages: Vec::new(),
        other_updates: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        state: tl_enums::updates::State::State(tl_types::updates::State {
            pts: 500,
            qts: 0,
            date: NOW_SECS,
            seq: 9,
            unread_count: 0,
        }),
    })
    .to_bytes();
    h.fake.set_dynamic_handler(Arc::new(move |ctor, _| {
        let answer = match ctor {
            tl_fns::upload::SaveFilePart::CONSTRUCTOR_ID
            | tl_fns::upload::SaveBigFilePart::CONSTRUCTOR_ID => &done,
            tl_fns::messages::UploadMedia::CONSTRUCTOR_ID => &media,
            tl_fns::messages::SendMedia::CONSTRUCTOR_ID
            | tl_fns::messages::SendMultiMedia::CONSTRUCTOR_ID
            | tl_fns::messages::SendMessage::CONSTRUCTOR_ID => &sent,
            tl_fns::upload::GetFile::CONSTRUCTOR_ID => &part,
            tl_fns::updates::GetDifference::CONSTRUCTOR_ID => &missed,
            _ => return None,
        };
        Some(Ok(answer.clone()))
    }));
}

fn send(h: &UploadTestHarness, request: SendMessageExtended) {
    let mut live = h.live.clone();
    HistoryBackend::send_message_extended(&mut live, h.bob_peer, request).expect("accepted");
}

fn sent(h: &UploadTestHarness, ctor: u32, count: usize) {
    let live = h.live.clone();
    assert!(live.wait_media_sends(Duration::from_secs(30)));
    wait(|| h.fake.recorded_calls_of(ctor).len() >= count);
}

fn wait(done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + TEST_TIMEOUT;
    while !done() {
        assert!(std::time::Instant::now() < deadline, "it never came");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn file(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, b"a note").expect("file");
    path.to_string_lossy().into_owned()
}

fn as_document(path: &str, mime: &str) -> HistoryMedia {
    HistoryMedia::Document(DocumentAttachment {
        file_name: path.to_owned(),
        size_bytes: 6,
        mime_type: mime.to_owned(),
        thumb_rgb: None,
    })
}

fn as_video(path: &str) -> HistoryMedia {
    HistoryMedia::Video(VideoAttachment {
        width: 640,
        height: 360,
        duration_secs: 5,
        size_bytes: 1,
        is_gif: false,
        stripped_thumb: None,
        fallback_rgb: ([0; 3], [0; 3]),
        file_name: path.to_owned(),
    })
}

/// What the box makes of a pasted picture, `note.txt` and a clip: three messages.
fn mixed(dir: &Path) -> [SendMessageExtended; 3] {
    let clip = dir.join("clip.mp4");
    tg_video::generate_test_clip(&clip, 640, 360, 10, 5_000, true).expect("clip");
    let picture = HistoryMedia::Photo(PhotoAttachment {
        width: 640,
        height: 480,
        stripped_thumb: None,
        fallback_rgb: ([0; 3], [0; 3]),
        file_name: "image.png".to_owned(),
        size_bytes: 1,
    });
    let of = |media| SendMessageExtended {
        media: Some(media),
        ..SendMessageExtended::default()
    };
    [
        SendMessageExtended {
            contents: vec![OutgoingContent {
                path: "image.png".to_owned(),
                bytes: Arc::new(encode_test_png(640, 480)),
            }],
            ..of(picture)
        },
        of(as_document(&file(dir, "note.txt"), "text/plain")),
        of(as_video(&clip.to_string_lossy())),
    ]
}

#[test]
fn a_picture_a_file_and_a_video_fit_on_the_stack() {
    check("picture, file and video", |h, dir| {
        for request in mixed(dir) {
            send(h, request);
        }
        sent(h, tl_fns::messages::SendMedia::CONSTRUCTOR_ID, 3);
    });
}

#[test]
fn scheduled_files_fit_on_the_stack() {
    check("scheduled files", |h, dir| {
        for request in mixed(dir) {
            send(
                h,
                SendMessageExtended {
                    schedule_date: Some(NOW_SECS + 3_600),
                    ..request
                },
            );
        }
        sent(h, tl_fns::messages::SendMedia::CONSTRUCTOR_ID, 3);
    });
}

#[test]
fn an_album_fits_on_the_stack() {
    check("album of files", |h, folder| {
        // Files of its own for each: one that changes while it is read is refused.
        for (dir, schedule_date) in [("now", None), ("later", Some(NOW_SECS + 3_600))] {
            let dir = &folder.join(dir);
            std::fs::create_dir(dir).expect("folder");
            send(
                h,
                SendMessageExtended {
                    media: Some(as_document(&file(dir, "a.txt"), "text/plain")),
                    more_files: vec![as_document(&file(dir, "b.txt"), "text/plain")],
                    schedule_date,
                    ..SendMessageExtended::default()
                },
            );
        }
        sent(h, tl_fns::messages::SendMultiMedia::CONSTRUCTOR_ID, 2);
    });
}

#[test]
fn a_large_file_fits_on_the_stack() {
    check("large file", |h, dir| {
        let path = dir.join("large.bin");
        std::fs::File::create(&path)
            .and_then(|file| file.set_len(BIG_FILE_THRESHOLD + 1))
            .expect("large file");
        let media = as_document(&path.to_string_lossy(), "application/octet-stream");
        send(
            h,
            SendMessageExtended {
                media: Some(media),
                ..SendMessageExtended::default()
            },
        );
        sent(h, tl_fns::messages::SendMedia::CONSTRUCTOR_ID, 1);
    });
}

#[test]
fn a_text_fits_on_the_stack() {
    check("text", |h, _| {
        send(
            h,
            SendMessageExtended {
                text: TextWithEntities::simple("hello"),
                ..SendMessageExtended::default()
            },
        );
        sent(h, tl_fns::messages::SendMessage::CONSTRUCTOR_ID, 1);
        let live = h.live.clone();
        wait(|| {
            let shown = crate::window_waits::in_background(|| {
                live.load_slice_around(h.bob_peer, MsgId::SHOW_AT_END, 5, 0)
            });
            shown.messages.iter().any(|m| m.id == MsgId(900))
        });
    });
}

#[test]
fn a_download_fits_on_the_stack() {
    check("download", |h, _| {
        let location = tl_enums::InputFileLocation::InputDocumentFileLocation(
            tl_types::InputDocumentFileLocation {
                id: 8_001,
                access_hash: 1,
                file_reference: vec![1],
                thumb_size: String::new(),
            },
        );
        let fetch = || {
            h.live.media_cache().fetch_or_spawn(
                "file".to_owned(),
                tg_storage::cache::media_cache::MediaCacheTag::Document,
                ResolvedMediaLocation {
                    dc_id: 2,
                    location: location.clone(),
                    size: 5,
                    cache_key: Default::default(),
                    ext_hint: None,
                },
                None,
                h.runtime.rpc(),
                h.runtime.tokio_handle(),
                h.live.bridge_state(),
            )
        };
        wait(|| matches!(fetch(), crate::media_cache::CacheFetchState::Ready(_)));
    });
}

#[test]
fn updates_fit_on_the_stack() {
    check("updates", |h, _| {
        let there = |id| {
            let slice = crate::window_waits::in_background(|| {
                h.live
                    .load_slice_around(h.bob_peer, MsgId::SHOW_AT_END, 9, 0)
            });
            slice.messages.iter().any(|m| m.id == MsgId(id))
        };
        let pushed = make_updates_with_messages(vec![received(901, document())]);
        h.fake.updates_tx.send(pushed).expect("pushed");
        wait(|| there(901));
        let _ = h.fake.updates_tx.send(tl_enums::Updates::TooLong);
        wait(|| there(902));
    });
}
