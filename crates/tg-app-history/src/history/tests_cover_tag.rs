//! The tag on covered media: "18+" asks, a price pays, a plain spoiler opens at once.
//!
//! Writes `cover_tags.png` into `$COVER_SNAP_DIR` when that variable is set.

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use image::{Rgba, RgbaImage};
use tg_app_core::history::backend::{AlbumItem, PaidMediaPrice};
use tg_app_core::stand_in::theme::ThemeMode;
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::history::backend::{HistoryMedia, HistoryMessage};
use crate::history::inline_media::{CoverTag, InlineMediaDescriptor};
use crate::history::inner::InnerEvent;
use crate::history::tests_photo_snap::photo_message;
use crate::history::tests_spoiler_snap::{SnapState, build_with, click};

const ADULT: MsgId = MsgId(1);
const PAID: MsgId = MsgId(2);
const PLAIN: MsgId = MsgId(3);

fn picture() -> RgbaImage {
    RgbaImage::from_fn(320, 200, |x, y| {
        Rgba([(x / 2) as u8 + 60, y as u8 + 40, 170, 255])
    })
}

fn covered(tag: Option<CoverTag>) -> InlineMediaDescriptor {
    InlineMediaDescriptor {
        has_spoiler: true,
        cover_tag: tag,
        ..InlineMediaDescriptor::default()
    }
}

fn paid(mut message: HistoryMessage, locked: bool) -> HistoryMessage {
    message.extra.paid = Some(PaidMediaPrice {
        stars: 1_500,
        locked,
    });
    message
}

type Harness = egui_kittest::Harness<'static, SnapState>;

fn chat(messages: Vec<(HistoryMessage, InlineMediaDescriptor)>) -> Harness {
    let peer = PeerId::from_chat(88_032);
    let (messages, media): (Vec<_>, Vec<_>) = messages.into_iter().unzip();
    let ids: Vec<_> = messages.iter().map(|m| m.id).collect();
    let mut harness = build_with(ThemeMode::Day, Vec2::new(520.0, 760.0), peer, messages);
    let runtime = harness.state_mut().inner.media_runtime_mut();
    for (id, media) in ids.into_iter().zip(media) {
        runtime.register_descriptor(id, media);
    }
    harness.step();
    harness.step();
    harness.state_mut().events.clear();
    harness
}

fn photo(id: MsgId) -> HistoryMessage {
    let peer = PeerId::from_chat(88_032);
    photo_message(peer, id.0, (320, 200), &picture(), "")
}

fn hidden(harness: &mut Harness, id: MsgId) -> bool {
    let runtime = harness.state_mut().inner.media_runtime_mut();
    runtime.is_spoiler_hidden(id)
}

fn click_media(harness: &mut Harness, id: MsgId, from_center: Vec2) {
    let bubble = harness.state().inner.last_painted_bubble_rect(id);
    let center = bubble.expect("painted").center();
    click(harness, center + from_center);
}

#[test]
fn the_tag_decides_what_a_click_on_covered_media_does() {
    let mut harness = chat(vec![
        (photo(ADULT), covered(Some(CoverTag::Sensitive))),
        (
            paid(photo(PAID), true),
            covered(Some(CoverTag::Price(1_500))),
        ),
        (photo(PLAIN), covered(None)),
    ]);
    if let Some(dir) = std::env::var_os("COVER_SNAP_DIR") {
        let image = harness.render().expect("rendered");
        let path = std::path::Path::new(&dir).join("cover_tags.png");
        image.save(path).expect("saved");
    }
    assert!(harness.query_by_label("18+").is_some());
    assert!(harness.query_by_label("Unlock for 1500 Stars").is_some());

    // The tag and the picture around it do the same.
    for place in [Vec2::ZERO, Vec2::new(100.0, 40.0)] {
        click_media(&mut harness, ADULT, place);
        let events = std::mem::take(&mut harness.state_mut().events);
        assert!(
            events.contains(&InnerEvent::AskSensitive(ADULT)),
            "{events:?}"
        );
        assert!(hidden(&mut harness, ADULT), "it waits for the answer");

        click_media(&mut harness, PAID, place);
        let events = std::mem::take(&mut harness.state_mut().events);
        let pays = |event: &InnerEvent| {
            matches!(
                event,
                InnerEvent::UnlockPaidMedia {
                    msg_id: PAID,
                    stars_amount: 1_500,
                    ..
                }
            )
        };
        assert!(events.iter().any(pays), "{events:?}");
        assert!(hidden(&mut harness, PAID), "only paying uncovers it");
    }

    click_media(&mut harness, PLAIN, Vec2::ZERO);
    assert!(!hidden(&mut harness, PLAIN));
    // "View Anyway": the picture opens like any other from now on.
    let runtime = harness.state_mut().inner.media_runtime_mut();
    runtime.reveal_spoiler(ADULT, 0.0);
    harness.step();
    assert!(harness.query_by_label("18+").is_none());
    harness.state_mut().events.clear();
    click_media(&mut harness, ADULT, Vec2::ZERO);
    let opens = |event: &InnerEvent| matches!(event, InnerEvent::OpenMedia { msg_id: ADULT, .. });
    assert!(harness.state().events.iter().any(opens));
}

#[test]
fn an_album_has_one_tag_for_all_of_its_tiles() {
    let tile = |label: &str| AlbumItem {
        msg_id: PAID,
        width: 320,
        height: 320,
        stripped_thumb: None,
        fallback_rgb: ([90, 120, 160], [40, 60, 90]),
        video_duration_secs: None,
        is_gif: false,
        label: label.to_owned(),
    };
    let mut album = paid(photo(PAID), true);
    album.media = Some(HistoryMedia::Album(vec![tile("one"), tile("two")]));
    let mut harness = chat(vec![(album, covered(Some(CoverTag::Price(1_500))))]);
    // `get_by_label` fails when there are two.
    let _ = harness.get_by_label("Unlock for 1500 Stars");
    click_media(&mut harness, PAID, Vec2::new(-60.0, 0.0));
    let pays = |event: &InnerEvent| matches!(event, InnerEvent::UnlockPaidMedia { .. });
    assert!(harness.state().events.iter().any(pays));
}
