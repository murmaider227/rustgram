//! Files that are downloaded or sent show how far they are in their own message, with a cross
//! that stops them (`Document::draw`, `Gif::draw`, `Photo::draw`).
//!
//! `transfer_pictures` writes `transfers_*.png` into `$TRANSFER_SNAP_DIR` when that is set; with
//! `$TRANSFER_SNAP_BEFORE` nothing tells the messages about their files, as before.

use egui::{Rect, Vec2};
use egui_kittest::Harness;

use crate::history::backend::{
    DocumentAttachment, HistoryMedia, HistoryMessage, MediaUploadStatus, MessageDownload,
    PhotoAttachment, VideoAttachment,
};
use crate::history::inline_media::{FileTransfer, InlineMediaDescriptor};
use crate::history::inner::InnerEvent;
use crate::history::mock::synthetic_stripped_thumb;
use crate::history::tests_w4_text_snap::{
    InnerState, click_at, group_peer, inner_harness, message,
};
use tg_app_core::core_types::dto::inline_media::{FileLoadState, VoiceLoadState};
use tg_app_core::stand_in::types::MsgId;

type View = Harness<'static, InnerState>;

const MB: u64 = 1024 * 1024;

fn with(id: i32, media: HistoryMedia) -> HistoryMessage {
    let mut msg = message(group_peer(), id, 1001, "Mira Vance", "");
    msg.outgoing = true;
    msg.media = Some(media);
    msg
}

fn file(id: i32, name: &str, mime: &str) -> HistoryMessage {
    with(
        id,
        HistoryMedia::Document(DocumentAttachment {
            file_name: name.to_owned(),
            size_bytes: 3 * MB,
            mime_type: mime.to_owned(),
            thumb_rgb: None,
        }),
    )
}

fn photo(id: i32) -> HistoryMessage {
    with(
        id,
        HistoryMedia::Photo(PhotoAttachment {
            width: 900,
            height: 500,
            stripped_thumb: Some(synthetic_stripped_thumb(0x21)),
            fallback_rgb: ([0x4E, 0x9A, 0xD4], [0x2A, 0x62, 0x92]),
            file_name: "photo.jpg".to_owned(),
            size_bytes: 3 * MB,
        }),
    )
}

fn video(id: i32, is_gif: bool) -> HistoryMessage {
    with(
        id,
        HistoryMedia::Video(VideoAttachment {
            width: 900,
            height: 500,
            duration_secs: 14,
            size_bytes: 3 * MB,
            is_gif,
            stripped_thumb: Some(synthetic_stripped_thumb(0x63)),
            fallback_rgb: ([0x4E, 0x9A, 0xD4], [0x2A, 0x62, 0x92]),
            file_name: "clip.mp4".to_owned(),
        }),
    )
}

fn view(messages: Vec<HistoryMessage>) -> View {
    inner_harness(messages, Vec2::new(560.0, 640.0))
}

fn sending(msg_id: i32, number: u64) -> MediaUploadStatus {
    MediaUploadStatus {
        upload_id: number,
        peer_id: group_peer(),
        file_name: "a file".to_owned(),
        uploaded_bytes: MB,
        total_bytes: 3 * MB,
        failed: false,
        cancelled: false,
        msg_id: Some(MsgId(msg_id)),
    }
}

const fn loading(msg_id: i32) -> MessageDownload {
    MessageDownload {
        msg_id: MsgId(msg_id),
        done: MB,
        total: 3 * MB,
    }
}

fn bubble(view: &View, id: i32) -> Rect {
    let inner = &view.state().inner;
    inner.last_painted_bubble_rect(MsgId(id)).expect("painted")
}

fn transfer(view: &View, id: i32) -> Option<FileTransfer> {
    view.state().inner.media_runtime().transfer(MsgId(id))
}

fn not_loaded() -> InlineMediaDescriptor {
    InlineMediaDescriptor {
        file_load: Some(FileLoadState::NotLoaded),
        ..InlineMediaDescriptor::default()
    }
}

#[test]
fn a_click_on_what_is_sent_asks_whether_to_stop_it_and_opens_nothing() {
    // `SessionController::cancelUploadLayer`: the message goes with its file.
    let mut view = view(vec![
        photo(1),
        file(2, "route.pdf", "application/pdf"),
        file(3, "Nocturne.mp3", "audio/mpeg"),
    ]);
    view.state_mut().store.uploads = vec![sending(1, 71), sending(2, 72), sending(3, 73)];
    view.run_steps(2);
    let sent = transfer(&view, 1).expect("sent");
    assert_eq!(
        (sent.text().as_str(), sent.upload),
        ("1.0 / 3.0 MB", Some(71))
    );
    for (id, number, at) in [
        (1, 71, bubble(&view, 1).center()),
        (2, 72, bubble(&view, 2).left_center() + Vec2::new(34.0, 0.0)),
        (3, 73, bubble(&view, 3).left_center() + Vec2::new(32.0, 0.0)),
    ] {
        view.state_mut().events.clear();
        click_at(&mut view, at);
        view.run_steps(2);
        assert_eq!(view.state().events, [InnerEvent::StopUpload(number)]);
        assert!(transfer(&view, id).is_some(), "message {id} is still sent");
    }
    assert_eq!(view.state().store.uploads.len(), 3);
    // Sent, the same click opens the photo.
    view.state_mut().store.uploads.clear();
    view.state_mut().events.clear();
    view.run_steps(12);
    let at = bubble(&view, 1).center();
    click_at(&mut view, at);
    assert!(matches!(
        view.state().events.as_slice(),
        [InnerEvent::OpenMedia { .. }]
    ));
}

#[test]
fn the_box_of_an_upload_stops_that_one_after_yes() {
    use crate::history::delete_box::{DeleteConfirmAction, DeleteConfirmBoxState};
    use egui_kittest::kittest::Queryable as _;
    for (label, expected) in [
        ("Yes", DeleteConfirmAction::StopUpload(72)),
        ("No", DeleteConfirmAction::Cancelled),
    ] {
        let colors = crate::history::theme::HistoryColors::from_palette(
            &tg_app_core::stand_in::theme::Palette::day(),
        );
        let state = (DeleteConfirmBoxState::for_upload(72), None);
        let builder = Harness::builder().with_context_setup(tg_ui::fonts::register_tdesktop_fonts);
        let mut harness = builder.build_ui_state(
            move |ui, (asked, answer): &mut (_, Option<DeleteConfirmAction>)| {
                let asked: &mut DeleteConfirmBoxState = asked;
                *answer = answer.take().or(asked.show(ui, &colors));
            },
            state,
        );
        harness.run_steps(2);
        harness.get_by_label(label).click();
        harness.run_steps(2);
        assert_eq!(harness.state().1.as_ref(), Some(&expected));
    }
}

#[test]
fn a_video_downloads_from_its_corner_and_plays_from_its_middle() {
    let mut view = view(vec![video(1, false)]);
    let peer = group_peer();
    view.state_mut()
        .store
        .set_media_descriptor(peer, MsgId(1), not_loaded());
    {
        let InnerState { inner, store, .. } = view.state_mut();
        inner.request_media_descriptor(peer, MsgId(1), store);
    }
    view.run_steps(2);
    let corner = bubble(&view, 1).min + Vec2::splat(24.0);
    click_at(&mut view, corner);
    view.run_steps(2);
    assert_eq!(view.state().store.download_calls(), [(MsgId(1), true)]);
    assert_eq!(view.state().events, []);

    view.state_mut().store.downloads = vec![loading(1)];
    view.run_steps(2);
    let at = bubble(&view, 1).center();
    click_at(&mut view, at);
    assert_eq!(view.state().events.len(), 1, "it plays while it downloads");
    click_at(&mut view, corner);
    view.run_steps(2);
    assert_eq!(
        view.state().store.download_calls(),
        [(MsgId(1), true), (MsgId(1), false)]
    );
}

#[test]
fn a_gif_that_is_not_here_downloads_with_a_click_and_is_read_when_it_came() {
    let mut view = view(vec![video(1, true)]);
    let peer = group_peer();
    view.state_mut()
        .store
        .set_media_descriptor(peer, MsgId(1), not_loaded());
    {
        let InnerState { inner, store, .. } = view.state_mut();
        inner.request_media_descriptor(peer, MsgId(1), store);
    }
    view.run_steps(2);
    let middle = bubble(&view, 1).center();
    click_at(&mut view, middle);
    view.run_steps(2);
    assert_eq!(view.state().store.download_calls(), [(MsgId(1), true)]);
    view.state_mut().store.downloads = vec![loading(1)];
    view.run_steps(2);
    assert_eq!(
        transfer(&view, 1).map(|t| t.text()).as_deref(),
        Some("1.0 / 3.0 MB")
    );

    // It is there: the message asks for it once more.
    let loaded = InlineMediaDescriptor {
        file_load: Some(FileLoadState::Loaded),
        ..InlineMediaDescriptor::default()
    };
    let store = &mut view.state_mut().store;
    store.downloads.clear();
    store.set_media_descriptor(peer, MsgId(1), loaded);
    view.run_steps(2);
    let state = view.state().inner.media_runtime().descriptor(MsgId(1));
    assert_eq!(state.and_then(|d| d.file_load), Some(FileLoadState::Loaded));
}

/// A chat that is higher than the view, with a GIF at its top; shown is its end.
fn gif_above_the_view() -> View {
    let mut messages = vec![video(1, true)];
    messages.extend((2..60).map(|id| message(group_peer(), id, 1001, "Mira Vance", "a line")));
    let mut view = view(messages);
    let peer = group_peer();
    view.state_mut()
        .store
        .set_media_descriptor(peer, MsgId(1), not_loaded());
    let InnerState { inner, store, .. } = view.state_mut();
    inner.request_media_descriptor(peer, MsgId(1), store);
    view
}

fn go_to(view: &mut View, id: i32) {
    let InnerState { inner, store, .. } = view.state_mut();
    let kind = tg_app_core::stand_in::types::PeerKind::Group;
    inner.jump_to_message(MsgId(id), store, kind, 0);
    view.run_steps(4);
}

fn file_came(view: &mut View) {
    let store = &mut view.state_mut().store;
    store.downloads.clear();
    let loaded = InlineMediaDescriptor {
        file_load: Some(FileLoadState::Loaded),
        ..InlineMediaDescriptor::default()
    };
    store.set_media_descriptor(group_peer(), MsgId(1), loaded);
    view.run_steps(2);
}

fn state(view: &View) -> Option<FileLoadState> {
    let runtime = view.state().inner.media_runtime();
    runtime.descriptor(MsgId(1)).and_then(|d| d.file_load)
}

#[test]
fn a_file_that_comes_while_its_message_is_off_the_screen_is_there_after_it() {
    // The person started it and scrolled away.
    let mut view = gif_above_the_view();
    go_to(&mut view, 1);
    view.state_mut().store.downloads = vec![loading(1)];
    view.run_steps(2);
    assert!(transfer(&view, 1).is_some());
    go_to(&mut view, 59);
    file_came(&mut view);
    go_to(&mut view, 1);
    assert_eq!(state(&view), Some(FileLoadState::Loaded));

    // It came by itself and was never on screen before.
    let mut view = gif_above_the_view();
    file_came(&mut view);
    go_to(&mut view, 1);
    assert_eq!(state(&view), Some(FileLoadState::Loaded));
}

#[test]
fn a_song_that_is_too_large_to_keep_offers_no_download() {
    let mut view = view(vec![file(1, "Nocturne.flac", "audio/flac")]);
    let song = InlineMediaDescriptor {
        voice_load: Some(VoiceLoadState::NotLoaded),
        file_load: Some(FileLoadState::StreamOnly),
        music_duration_secs: Some(3_600),
        ..InlineMediaDescriptor::default()
    };
    let runtime = view.state_mut().inner.media_runtime_mut();
    runtime.register_descriptor(MsgId(1), song);
    view.run_steps(2);
    let corner = bubble(&view, 1).left_center() + Vec2::new(48.0, 16.0);
    click_at(&mut view, corner);
    view.run_steps(2);
    let calls = view.state().store.download_calls();
    assert!(
        calls.is_empty(),
        "the click plays or does nothing: {calls:?}"
    );
}

#[test]
fn a_file_that_is_downloaded_stops_with_a_click() {
    let mut view = view(vec![file(1, "route.pdf", "application/pdf")]);
    view.state_mut().store.downloads = vec![loading(1)];
    view.run_steps(2);
    let at = bubble(&view, 1).left_center() + Vec2::new(34.0, 0.0);
    click_at(&mut view, at);
    view.run_steps(2);
    assert_eq!(view.state().store.download_calls(), [(MsgId(1), false)]);
    assert_eq!(view.state().events, []);
}

#[test]
fn transfer_pictures() {
    let Some(dir) = std::env::var_os("TRANSFER_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let before = std::env::var_os("TRANSFER_SNAP_BEFORE").is_some();
    let peer = group_peer();
    let mut view = view(vec![
        photo(1),
        video(2, false),
        file(3, "route.pdf", "application/pdf"),
        file(4, "Synth Ensemble - Nocturne.mp3", "audio/mpeg"),
        file(5, "Synth Ensemble - Lento.mp3", "audio/mpeg"),
    ]);
    if !before {
        let store = &mut view.state_mut().store;
        store.set_media_descriptor(peer, MsgId(2), not_loaded());
        let song = InlineMediaDescriptor {
            voice_load: Some(VoiceLoadState::NotLoaded),
            music_duration_secs: Some(201),
            ..InlineMediaDescriptor::default()
        };
        store.set_media_descriptor(peer, MsgId(4), song.clone());
        store.set_media_descriptor(peer, MsgId(5), song);
        store.uploads = vec![sending(1, 71)];
        store.downloads = vec![loading(2), loading(3), loading(4)];
        for id in [2, 4, 5] {
            let InnerState { inner, store, .. } = view.state_mut();
            inner.request_media_descriptor(peer, MsgId(id), store);
        }
    }
    view.run_steps(12);
    let tag = if before { "before" } else { "after" };
    let image = view.render().expect("render");
    image
        .save(dir.join(format!("transfers_{tag}.png")))
        .expect("save");
}
