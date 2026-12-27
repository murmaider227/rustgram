//! Videos in the send files box go out as videos: with the length, size and sound of the file, alone and in an
//! album, each with its own edits and cover.

use std::path::Path;
use std::time::{Duration, Instant};

use tg_app_core::history::backend::{AlbumItem, HistoryMedia, SendMessageExtended};
use tg_app_info::boxes::self_destruct::MediaTtlPreset;
use tg_editor::video::VideoModifications;

use super::HistoryWidget;
use super::compose_boxes::AttachFilesBoxState;
use super::compose_stash::StashedFile;
use super::tests_user_errors::backend;

/// The box with the files `names` of `dir`, in this order.
fn box_with(dir: &Path, names: &[&str]) -> AttachFilesBoxState {
    let files: Vec<StashedFile> = names
        .iter()
        .map(|name| StashedFile {
            name: (*name).to_owned(),
            path: Some(path_of(dir, name)),
            size_bytes: size_on_disk(dir, name),
            mime_type: if name.ends_with(".jpg") {
                "image/jpeg".to_owned()
            } else {
                "video/mp4".to_owned()
            },
        })
        .collect();
    AttachFilesBoxState::from_stashed_files(&files, "", false, false)
}

/// The size of the file; a photo that is not there yet is made.
fn size_on_disk(dir: &Path, name: &str) -> u64 {
    let path = dir.join(name);
    if name.ends_with(".jpg") && !path.exists() {
        image::RgbImage::from_pixel(640, 480, image::Rgb([90, 140, 60]))
            .save(&path)
            .expect("photo");
    }
    std::fs::metadata(path).expect("file").len()
}

fn path_of(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

pub(super) fn clip(dir: &Path, name: &str, size: (u32, u32), length_ms: u32, sound: bool) {
    tg_video::generate_test_clip(&dir.join(name), size.0, size.1, 10, length_ms, sound)
        .expect("test clip");
}

/// Presses "Send" in the box and returns what reached the backend. The box may still be reading
/// the files when it is pressed.
fn send(files: AttachFilesBoxState) -> (HistoryWidget, Vec<SendMessageExtended>) {
    let (mut backend, peer, _) = backend();
    let ctx = egui::Context::default();
    let mut widget = HistoryWidget::new();
    let mut frame = |widget: &mut HistoryWidget, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 900.0),
            )),
            events,
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let _ = widget.show_with_backend(
                ui,
                peer,
                &mut backend,
                false,
                false,
                true,
                &tg_app_core::stand_in::theme::Palette::day(),
                &tg_app_core::stand_in::strings::EnglishStrings,
            );
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "Send" => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                _ => None,
            })
            .next_back()
    };
    frame(&mut widget, Vec::new());
    widget.attach_box = Some(files);
    for _ in 0..3 {
        frame(&mut widget, Vec::new());
    }
    let mut button = frame(&mut widget, Vec::new());
    // The box waits a moment for the first look at its files before it is there to be clicked.
    for _ in 0..60 {
        if button.is_some() {
            break;
        }
        button = frame(&mut widget, Vec::new());
    }
    // Move, press and release are one frame: egui tests them against the frame the position is
    // from. A file that is read changes the height of the box, and a click spread over several
    // frames could then land on a preview and open the editor.
    if let Some(pos) = button {
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let events = vec![egui::Event::PointerMoved(pos), click(true), click(false)];
        frame(&mut widget, events);
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while widget.is_attach_box_open()
        && widget.active_toast().is_none()
        && Instant::now() < deadline
    {
        frame(&mut widget, Vec::new());
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(frame);
    (widget, backend.requests)
}

#[test]
fn an_album_sends_a_video_as_a_video() {
    let dir = tempfile::tempdir().expect("dir");
    clip(dir.path(), "clip.mp4", (640, 360), 3_000, true);
    let (_, requests) = send(box_with(dir.path(), &["a.jpg", "clip.mp4"]));
    assert_eq!(requests.len(), 1, "one album");
    let Some(HistoryMedia::Album(items)) = &requests[0].media else {
        panic!("not an album: {:?}", requests[0].media);
    };
    assert_eq!(items[0].video_duration_secs, None, "the photo");
    assert_eq!(items[1].video_duration_secs, Some(3), "the video");
    assert_eq!((items[1].width, items[1].height), (640, 360));
}

#[test]
fn a_video_that_was_not_trimmed_has_the_length_and_size_of_the_file() {
    let dir = tempfile::tempdir().expect("dir");
    clip(dir.path(), "clip.mp4", (200, 100), 3_000, true);
    let (_, requests) = send(box_with(dir.path(), &["clip.mp4"]));
    let Some(HistoryMedia::Video(video)) = &requests[0].media else {
        panic!("not a video: {:?}", requests[0].media);
    };
    assert_eq!(video.duration_secs, 3);
    assert_eq!((video.width, video.height), (200, 100));
    assert!(!video.is_gif);
}

fn album(request: &SendMessageExtended) -> &[AlbumItem] {
    match &request.media {
        Some(HistoryMedia::Album(items)) => items,
        other => panic!("not an album: {other:?}"),
    }
}

#[test]
fn every_video_of_an_album_keeps_its_edits_and_its_cover() {
    let dir = tempfile::tempdir().expect("dir");
    clip(dir.path(), "first.mp4", (640, 360), 3_000, true);
    clip(dir.path(), "second.mp4", (320, 240), 2_000, true);
    let mut files = box_with(dir.path(), &["first.mp4", "a.jpg", "second.mp4"]);
    files.caption = "Holiday".to_owned();
    files.spoiler = true;
    let first = path_of(dir.path(), "first.mp4");
    let second = path_of(dir.path(), "second.mp4");
    files.edited_videos.insert(
        first.clone(),
        VideoModifications {
            from_ms: 1_000,
            till_ms: 2_000,
            cover_ms: 1_500,
            muted: true,
            ..VideoModifications::default()
        },
    );
    files.video_covers.insert(second.clone(), b"cover".to_vec());
    let (_, requests) = send(files);
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.text.text, "Holiday");
    assert!(request.spoiler);
    let lengths: Vec<_> = album(request)
        .iter()
        .map(|item| item.video_duration_secs)
        .collect();
    assert_eq!(lengths, [Some(1), None, Some(2)], "the order of the box");

    let [one, two] = request.videos.as_slice() else {
        panic!("two videos: {:?}", request.videos);
    };
    assert_eq!((&one.path, &two.path), (&first, &second));
    let edit = one.edit.expect("the trim and the mute");
    assert_eq!((edit.from_ms, edit.till_ms), (1_000, 2_000));
    assert!(edit.remove_audio);
    assert_eq!((one.cover_ms, one.as_gif), (1_500, Some(false)));
    assert_eq!(two.edit, None, "nothing was changed");
    assert_eq!(two.cover_jpeg.as_deref(), Some(b"cover".as_slice()));
}

#[test]
fn a_video_turned_into_a_gif_leaves_the_album() {
    let dir = tempfile::tempdir().expect("dir");
    clip(dir.path(), "clip.mp4", (320, 240), 1_000, true);
    let mut files = box_with(dir.path(), &["clip.mp4", "a.jpg", "b.jpg"]);
    files.edited_videos.insert(
        path_of(dir.path(), "clip.mp4"),
        VideoModifications {
            gif: true,
            muted: true,
            ..VideoModifications::default()
        },
    );
    let (_, requests) = send(files);
    assert_eq!(requests.len(), 2);
    let Some(HistoryMedia::Video(video)) = &requests[0].media else {
        panic!("not a video: {:?}", requests[0].media);
    };
    assert!(video.is_gif);
    assert_eq!(requests[0].videos[0].as_gif, Some(true));
    assert_eq!(album(&requests[1]).len(), 2);
}

#[test]
fn a_video_without_sound_is_a_gif_alone_and_a_video_in_an_album() {
    let dir = tempfile::tempdir().expect("dir");
    clip(dir.path(), "silent.mp4", (320, 240), 1_000, false);
    let (_, alone) = send(box_with(dir.path(), &["silent.mp4"]));
    assert!(
        matches!(&alone[0].media, Some(HistoryMedia::Video(v)) if v.is_gif),
        "{:?}",
        alone[0].media
    );
    let (_, grouped) = send(box_with(dir.path(), &["a.jpg", "silent.mp4"]));
    assert_eq!(album(&grouped[0])[1].video_duration_secs, Some(1));
}

#[test]
fn a_file_that_is_no_video_goes_out_as_a_file() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("broken.mp4"), b"only the name is a video").expect("write");
    let (_, requests) = send(box_with(dir.path(), &["a.jpg", "broken.mp4"]));
    assert_eq!(requests.len(), 2);
    assert!(matches!(requests[0].media, Some(HistoryMedia::Photo(_))));
    assert!(matches!(requests[1].media, Some(HistoryMedia::Document(_))));

    let mut timed = box_with(dir.path(), &["broken.mp4"]);
    timed.ttl_preset = MediaTtlPreset::ViewOnce;
    let (widget, requests) = send(timed);
    assert!(requests.is_empty(), "never without the timer");
    assert!(widget.is_attach_box_open());
}

#[test]
fn with_a_timer_each_video_is_a_message_with_its_own_edits() {
    let dir = tempfile::tempdir().expect("dir");
    clip(dir.path(), "clip.mp4", (640, 360), 3_000, true);
    let mut files = box_with(dir.path(), &["a.jpg", "clip.mp4"]);
    files.caption = "Once".to_owned();
    files.ttl_preset = MediaTtlPreset::Seconds(10);
    files.edited_videos.insert(
        path_of(dir.path(), "clip.mp4"),
        VideoModifications {
            till_ms: 1_000,
            ..VideoModifications::default()
        },
    );
    let (_, requests) = send(files);
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r.ttl_seconds == Some(10)));
    assert_eq!(requests[0].text.text, "Once");
    assert_eq!(requests[1].text.text, "");
    assert!(
        matches!(&requests[1].media, Some(HistoryMedia::Video(v)) if v.duration_secs == 1),
        "{:?}",
        requests[1].media
    );
    assert_eq!(requests[1].videos[0].edit.expect("the trim").till_ms, 1_000);
}

#[test]
fn the_window_does_not_ask_the_disk_for_the_files_of_the_box() {
    let dir = tempfile::tempdir().expect("dir");
    let there = path_of(dir.path(), "a.jpg");
    size_on_disk(dir.path(), "a.jpg");
    let gone = path_of(dir.path(), "gone.jpg");
    let files = [&there, &gone].map(|path| StashedFile {
        name: path.clone(),
        path: Some(path.clone()),
        size_bytes: 1,
        mime_type: "image/jpeg".to_owned(),
    });
    let mut files = AttachFilesBoxState::from_stashed_files(&files, "", false, false);
    let ctx = egui::Context::default();
    let frame = |files: &mut AttachFilesBoxState| {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let colors = super::theme::HistoryColors::from_palette(
                &tg_app_core::stand_in::theme::Palette::day(),
            );
            let _ = files.show(ui, &colors);
        });
        out.textures_delta.clear();
    };
    frame(&mut files);
    // A drive that does not answer would hold the window here: another thread finds out.
    assert!(files.checks.reads(&gone), "not looked at yet");
    let deadline = Instant::now() + Duration::from_secs(20);
    while files.checks.is_reading() && Instant::now() < deadline {
        frame(&mut files);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(files.checks.picture(&there).is_some());
    assert!(!files.checks.is_real(&gone), "nothing there");
}
