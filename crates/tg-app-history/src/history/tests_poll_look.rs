//! A poll with a picture above the question, its last voters and the time to its end.

use egui::{Pos2, Vec2};
use egui_kittest::Harness;
use image::{Rgba, RgbaImage};

use crate::history::backend::{HistoryMedia, HistoryMessage, PollAttachment, PollOption};
use crate::history::inline_media::{InlineMediaDescriptor, PhotoLoadState};
use crate::history::inner::InnerEvent;
use crate::history::tests_photo_snap::{build_photo_harness, photo_message, settle};
use crate::history::tests_w4_text_snap::{InnerState, group_peer, inner_harness};
use tg_app_core::stand_in::types::{MsgId, PeerId};

const NOW: i64 = 1_795_340_300;

fn picture() -> RgbaImage {
    RgbaImage::from_fn(640, 360, |x, y| {
        let line = (x + y) % 80 < 40;
        Rgba([0x3B, if line { 0x8E } else { 0x6E }, 0xC4, 255])
    })
}

fn poll(id: i32, with_picture: bool, change: impl FnOnce(&mut PollAttachment)) -> HistoryMessage {
    let option = |text: &str, votes| PollOption {
        text: text.to_owned(),
        votes,
        chosen: false,
        correct: false,
    };
    let mut message = photo_message(group_peer(), id, (640, 360), &picture(), "");
    let photo = message.media.take().map(Box::new);
    let voter = |id, name: &str| (PeerId::from_user(id), name.to_owned());
    let mut poll = PollAttachment {
        question: "Which day suits everybody best?".to_owned(),
        options: vec![option("Saturday", 2), option("Sunday", 1)],
        total_voters: 3,
        recent_voters: vec![
            voter(1002, "Ivo Marten"),
            voter(1003, "Lena Orlik"),
            voter(1004, "Tomas Grau"),
        ],
        media: photo.filter(|_| with_picture),
        ..PollAttachment::default()
    };
    change(&mut poll);
    message.media = Some(HistoryMedia::Poll(poll));
    message
}

fn click(view: &mut Harness<'static, InnerState>, at: Pos2) {
    view.input_mut().events.push(egui::Event::PointerMoved(at));
    view.run_steps(1);
    for pressed in [true, false] {
        view.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        view.run_steps(1);
    }
}

fn bubble(view: &Harness<'static, InnerState>, id: i32) -> egui::Rect {
    let inner = &view.state().inner;
    inner.last_painted_bubble_rect(MsgId(id)).expect("painted")
}

#[test]
fn the_picture_takes_its_room_and_a_click_opens_it() {
    let size = Vec2::new(620.0, 900.0);
    let list = vec![poll(1, false, |_| {}), poll(2, true, |_| {})];
    let mut view = inner_harness(list, size);
    view.run_steps(4);
    let (plain, pictured) = (bubble(&view, 1), bubble(&view, 2));
    assert_eq!(plain.width(), pictured.width());
    let picture = ((plain.width() - 2.0) * 360.0 / 640.0).floor();
    // The skips around it, instead of the one above the question.
    let room = pictured.height() - plain.height();
    assert!((room - picture).abs() <= 45.0, "{room} for {picture}");

    click(&mut view, pictured.center_top() + Vec2::new(0.0, 60.0));
    let opened =
        view.state().events.iter().any(
            |event| matches!(event, InnerEvent::OpenMedia { msg_id, .. } if *msg_id == MsgId(2)),
        );
    assert!(opened, "{:?}", view.state().events);
}

#[test]
fn the_time_to_the_end_adds_a_line_only_below_a_button() {
    tg_app_core::dates::set_test_now(Some(NOW));
    let ends = Some(NOW + 5 * 60 + 9);
    let several = |poll: &mut PollAttachment| poll.multiple_choice = true;
    let list = vec![
        poll(1, false, |poll| poll.is_anonymous = true),
        poll(2, false, |poll| {
            (poll.is_anonymous, poll.closes_at) = (true, ends);
        }),
        poll(3, false, several),
        poll(4, false, |poll| {
            several(poll);
            poll.closes_at = ends;
        }),
    ];
    let mut view = inner_harness(list, Vec2::new(620.0, 1100.0));
    view.run_steps(4);
    let height = |id| bubble(&view, id).height();
    assert_eq!(height(4) - height(3), 18.0);
    assert!(height(2) - height(1) <= 18.0);
    tg_app_core::dates::set_test_now(None);
}

/// Writes the picture of the three into `POLL_SNAP_DIR` for a look at it.
#[test]
fn polls_snapshot() {
    let dir = std::env::var_os("POLL_SNAP_DIR").map(std::path::PathBuf::from);
    tg_app_core::dates::set_test_now(Some(NOW));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(picture())
        .to_rgb8()
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("png");
    let descriptor = InlineMediaDescriptor {
        photo_load: Some(PhotoLoadState::Ready { bytes: png.into() }),
        ..InlineMediaDescriptor::default()
    };
    let list = vec![
        poll(1, true, |poll| poll.closes_at = Some(NOW + 3 * 86400)),
        poll(2, false, |poll| {
            poll.multiple_choice = true;
            poll.closes_at = Some(NOW + 309);
        }),
        poll(3, false, |poll| {
            poll.is_anonymous = true;
            poll.hides_results = true;
            poll.closes_at = Some(NOW + 4000);
            poll.recent_voters.clear();
        }),
    ];
    let peer = group_peer();
    let size = Vec2::new(620.0, 940.0);
    let shown = vec![(MsgId(1), descriptor)];
    let mut view = build_photo_harness(peer, list, shown, size, dir.is_some());
    settle(&mut view);
    if let Some(dir) = dir {
        let picture = view.render().expect("render");
        picture.save(dir.join("polls.png")).expect("save");
    }
    tg_app_core::dates::set_test_now(None);
}
