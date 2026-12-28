//! A message of one emoji is its animated sticker (`Element::refreshMedia`), selected stickers of
//! every kind are tinted (`Images::Colored`), and no reaction to choose from is an empty cell.
//!
//! `single_emoji_pictures` writes `single_emoji_after.png` into `$EMOJI_SNAP_DIR` when that is
//! set.

use egui::{Color32, Pos2, Rect, Vec2};
use egui_kittest::Harness;
use tg_ui::animated_emoji::register_animated_emoji;

use crate::history::backend::{HistoryMedia, HistoryMessage, StickerAttachment};
use crate::history::bubble::hist_rect_to_egui;
use crate::history::inline_media::InlineMediaDescriptor;
use crate::history::inline_media::tests_tgb3138_colored::circle_lottie_json;
use crate::history::tests_w4_text_snap::{
    InnerState, click_at, group_peer, inner_harness, message,
};
use tg_app_core::core_types::dto::inline_media::PhotoLoadState;
use tg_app_core::core_types::misc::InlineDocumentData;
use tg_app_core::stand_in::types::MsgId;

type View = Harness<'static, InnerState>;

fn said(id: i32, text: &str) -> HistoryMessage {
    message(group_peer(), id, 1002, "Ivo Marten", text)
}

/// Where the emoji or sticker of message `id` is.
fn content(view: &View, id: i32) -> Rect {
    let inner = &view.state().inner;
    let bubble = inner.last_painted_bubble_rect(MsgId(id)).expect("painted");
    let layout = inner.cached_message_layout(MsgId(id)).expect("laid out");
    let origin = bubble.min - Vec2::new(layout.geometry.x as f32, layout.geometry.y as f32);
    hist_rect_to_egui(layout.unwrapped_content_rect, origin.x, origin.y)
}

fn pixel(view: &mut View, at: Pos2) -> [u8; 4] {
    let image = view.render().expect("render");
    image.get_pixel(at.x as u32, at.y as u32).0
}

/// Steps until the pixel at the middle of `id` is as `done` wants it.
fn wait_for(view: &mut View, id: i32, done: impl Fn([u8; 4]) -> bool) -> [u8; 4] {
    let mut shown = [0; 4];
    for _ in 0..80 {
        view.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
        let at = content(view, id).center();
        shown = pixel(view, at);
        if done(shown) {
            return shown;
        }
    }
    panic!("message {id} stays {shown:?}");
}

#[test]
fn one_emoji_becomes_its_sticker_when_that_comes_and_plays_once() {
    // An emoji no other test uses: the list of stickers is one for the program.
    let messages = vec![said(1, "🦤"), said(2, "🦤🦤"), said(3, "🦤 hello")];
    let mut view = inner_harness(messages, Vec2::new(620.0, 640.0));
    let height = |view: &View, id| {
        let layout = view.state().inner.cached_message_layout(MsgId(id));
        layout.expect("laid out").media_rect.height
    };
    let before = [1, 2, 3].map(|id| height(&view, id));
    register_animated_emoji("🦤", 500_100, circle_lottie_json());
    view.run_steps(2);
    let after = [1, 2, 3].map(|id| height(&view, id));
    assert!(before[0] < 60 && after[0] == 112, "{before:?} {after:?}");
    assert_eq!(before[1..], after[1..], "only the single one");

    // The yellow disc of the sticker.
    wait_for(&mut view, 1, |p| p[0] > 200 && p[1] > 150 && p[2] < 90);
    // Half a second long: nothing asks for more frames when it is over, until a click.
    view.run_steps(20);
    let playing = |view: &View| {
        let output = view.output();
        let delay = output.viewport_output.values().map(|v| v.repaint_delay);
        delay.min().is_some_and(|d| d.as_millis() <= 40)
    };
    assert!(!playing(&view), "it plays once");
    let at = content(&view, 1).center();
    click_at(&mut view, at);
    assert!(playing(&view), "and again after a click");
}

#[test]
fn an_emoji_with_a_skin_tone_is_the_yellow_one_recoloured() {
    // 0xffd140, one of the yellows that stand for skin.
    let yellow = circle_lottie_json().replace("0.95,0.75,0.2", "1,0.8196,0.251");
    let messages = vec![said(1, "👌"), said(2, "👌🏿")];
    let mut view = inner_harness(messages, Vec2::new(620.0, 640.0));
    register_animated_emoji("👌", 500_103, yellow.clone());
    tg_ui::animated_emoji::register_toned_emoji("👌🏿", 500_103, yellow, 5);
    wait_for(&mut view, 1, |p| p[0] > 240 && p[1] > 190 && p[2] < 90);
    let near = |a: u8, b: u8| a.abs_diff(b) < 6;
    wait_for(&mut view, 2, |p| {
        near(p[0], 0x6C) && near(p[1], 0x4C) && near(p[2], 0x39)
    });
}

#[test]
fn what_played_in_one_chat_plays_in_the_next_one_with_the_same_number() {
    register_animated_emoji("🦫", 500_102, circle_lottie_json());
    let mut view = inner_harness(vec![said(1, "🦫")], Vec2::new(620.0, 640.0));
    wait_for(&mut view, 1, |p| p[0] > 200 && p[1] > 150 && p[2] < 90);
    view.run_steps(20);
    let playing = |view: &View| {
        let output = view.output();
        let delay = output.viewport_output.values().map(|v| v.repaint_delay);
        delay.min().is_some_and(|d| d.as_millis() <= 40)
    };
    assert!(!playing(&view), "it played");
    let other = tg_app_core::stand_in::types::PeerId::from_chat(2003);
    let mut there = said(1, "🦫");
    there.peer_id = other;
    let slice = tg_app_core::history::backend::HistorySlice {
        messages: vec![there],
        loaded_at_top: true,
        loaded_at_bottom: true,
        unread_count: 0,
        first_unread_id: None,
        total_count: 1,
    };
    let kind = tg_app_core::stand_in::types::PeerKind::Group;
    view.state_mut().inner.apply_slice(other, slice, kind, true);
    view.run_steps(3);
    assert!(playing(&view), "another message, another play");
}

fn sticker(id: i32) -> HistoryMessage {
    let mut msg = said(id, "");
    msg.media = Some(HistoryMedia::Sticker(StickerAttachment {
        sticker_id: 7100 + u64::from(id.unsigned_abs()),
        emoji: "\u{1F600}".to_owned(),
        set_title: String::new(),
        width: 512,
        height: 512,
        lottie_json: String::new(),
        set: None,
    }));
    msg
}

fn red_png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(64, 64, image::Rgba([0xE0, 0x20, 0x20, 0xFF]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("encode png");
    out.into_inner()
}

#[test]
fn selected_static_and_video_stickers_are_tinted() {
    let mut view = inner_harness(vec![sticker(1), sticker(2)], Vec2::new(620.0, 640.0));
    let still = InlineMediaDescriptor {
        photo_load: Some(PhotoLoadState::Ready {
            bytes: red_png().into(),
        }),
        ..InlineMediaDescriptor::default()
    };
    let Some(clip) = crate::history::tests_round_video_snap::generated_round_mp4("tint") else {
        return;
    };
    let moving = InlineMediaDescriptor {
        video_data: Some(InlineDocumentData::Bytes(clip)),
        is_video_sticker: true,
        ..InlineMediaDescriptor::default()
    };
    let runtime = view.state_mut().inner.media_runtime_mut();
    runtime.register_descriptor(MsgId(1), still);
    runtime.register_descriptor(MsgId(2), moving);
    // `msgStickerOverlay` is half transparent blue: more blue in what has none.
    let red = |p: [u8; 4]| p[0] > 200 && p[2] < 80;
    let bluish_red = |p: [u8; 4]| p[2] > 100 && p[0] < 180;
    wait_for(&mut view, 1, red);
    view.state_mut().inner.toggle_select_message(MsgId(1));
    wait_for(&mut view, 1, bluish_red);
    view.state_mut().inner.toggle_select_message(MsgId(1));
    wait_for(&mut view, 1, red);

    // The yellow bar of the test picture.
    let yellow = |view: &mut View| {
        view.run_steps(3);
        std::thread::sleep(std::time::Duration::from_millis(60));
        view.step();
        let place = content(view, 2);
        pixel(view, place.min + place.size() * Vec2::new(0.4, 0.25))
    };
    let plain = yellow(&mut view);
    view.state_mut().inner.toggle_select_message(MsgId(2));
    let tinted = yellow(&mut view);
    assert!(
        tinted[2] > plain[2] + 60 && tinted[0] + 60 < plain[0],
        "{plain:?} -> {tinted:?}"
    );
}

#[test]
fn a_reaction_that_loads_is_no_empty_cell() {
    let mut emoji = tg_emoji::egui_ext::EmojiTextureCache::new();
    let ctx = egui::Context::default();
    for key in ["custom:990000777", "custom:0", "👍"] {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let cell = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::splat(30.0));
            crate::history::reaction_buttons::paint_reaction_choice(
                ui.painter(),
                &mut emoji,
                key,
                cell,
                Color32::BLACK,
            );
        });
        let painted = output
            .shapes
            .iter()
            .any(|shape| !matches!(shape.shape, egui::Shape::Noop));
        output.textures_delta.clear();
        assert!(painted, "{key}");
    }
}

#[test]
fn single_emoji_pictures() {
    let Some(dir) = std::env::var_os("EMOJI_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let mut view = inner_harness(
        vec![
            said(1, "🦣"),
            said(2, "🦣🦣"),
            said(3, "And one with words 🦣"),
        ],
        Vec2::new(480.0, 420.0),
    );
    register_animated_emoji("🦣", 500_101, circle_lottie_json());
    wait_for(&mut view, 1, |p| p[0] > 200 && p[2] < 90);
    let image = view.render().expect("render");
    image
        .save(dir.join("single_emoji_after.png"))
        .expect("save");
}
