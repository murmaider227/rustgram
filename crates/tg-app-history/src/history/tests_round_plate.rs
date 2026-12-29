//! What a round video message answers and where it is from, beside the circle, and the floating
//! circle over the chat (`Gif::draw`, `Media::Player::Float`).
//!
//! `round_pictures` writes `round_*.png` into `$ROUND_SNAP_DIR` when that variable is set.

use egui::{Pos2, Rect, Vec2};

use crate::history::backend::{ForwardHeader, HistoryMedia, HistoryMessage, ReplyHeader};
use crate::history::sections_model::RoundVideoAttachment;
use crate::history::tests_w4_text_snap::{click_at, group_peer, inner_harness, message};
use tg_app_core::core_types::dto::inline_media::InlineMediaDescriptor;
use tg_app_core::core_types::misc::InlineDocumentData;
use tg_app_core::stand_in::types::MsgId;
use tg_app_media::media::{FollowedRound, RoundVideoFloat, single_section_layout};

fn round(id: i32, outgoing: bool) -> HistoryMessage {
    let mut msg = message(group_peer(), id, 1001, "Mira Vance", "");
    msg.outgoing = outgoing;
    msg.media = Some(HistoryMedia::RoundVideo(RoundVideoAttachment {
        duration_secs: 3,
        diameter_px: 200,
        accent_rgb: ([0xE8, 0x7E, 0xB0], [0x9C, 0x3D, 0x6E]),
        is_unread: !outgoing,
    }));
    msg
}

fn reply_to(id: i32) -> ReplyHeader {
    ReplyHeader {
        reply_to_msg_id: MsgId(id),
        author_name: "Ivo Marten".to_owned(),
        author_color_id: 1002,
        author_accent: None,
        preview_text: "Can you show me the new desk?".to_owned(),
        preview_thumb_rgb: None,
        preview_thumb: None,
        preview_colored_len: 0,
        preview_spoilers: Vec::new(),
        preview_italic: false,
        quote_text: None,
    }
}

fn messages() -> Vec<HistoryMessage> {
    let mut answer = round(2, false);
    answer.reply = Some(reply_to(1));
    let mut passed_on = round(3, true);
    passed_on.forward = Some(ForwardHeader {
        from_name: "Noor Ilves".to_owned(),
        from_peer: None,
        original_date: String::new(),
    });
    vec![
        message(
            group_peer(),
            1,
            1002,
            "Ivo Marten",
            "Can you show me the new desk?",
        ),
        answer,
        passed_on,
    ]
}

#[test]
fn a_click_on_the_plate_goes_to_the_answered_message() {
    let mut view = inner_harness(messages(), Vec2::new(620.0, 640.0));
    let circle = {
        let inner = &view.state().inner;
        let layout = inner.cached_message_layout(MsgId(2)).expect("laid out");
        assert!(!layout.has_bubble);
        let bubble = inner.last_painted_bubble_rect(MsgId(2)).expect("painted");
        let side = layout.media_rect.width.min(layout.media_rect.height) as f32;
        Rect::from_min_size(bubble.min, Vec2::splat(side))
    };
    // Beside the circle and not over it.
    let on_plate = Pos2::new(circle.right() + 30.0, circle.top() + 24.0);
    click_at(&mut view, on_plate);
    view.run_steps(2);
    let highlighted = view.state().inner.highlighter().latest_highlighted_msg_id();
    assert_eq!(highlighted.0, 1, "the answered message lights up");
}

#[test]
fn round_pictures() {
    let Some(dir) = std::env::var_os("ROUND_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let tag = std::env::var("ROUND_SNAP_TAG").unwrap_or_else(|_| "after".to_owned());
    let video = crate::history::tests_round_video_snap::generated_round_mp4("plate");
    let descriptor = InlineMediaDescriptor {
        video_data: video.clone().map(InlineDocumentData::Bytes),
        audio_bytes: video,
        audio_ext: Some("mp4".to_owned()),
        ..InlineMediaDescriptor::default()
    };
    let mut view = inner_harness(messages(), Vec2::new(620.0, 640.0));
    for id in [2, 3] {
        let inner = &mut view.state_mut().inner;
        inner
            .media_runtime_mut()
            .register_descriptor(MsgId(id), descriptor.clone());
    }
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(30));
        view.step();
    }
    let image = view.render().expect("render");
    image
        .save(dir.join(format!("round_beside_{tag}.png")))
        .expect("save");

    // The video plays with sound, and the chat is scrolled away from it.
    let mut list = messages();
    let words =
        "The plan for the week, one line after the other, so that there is something to read.";
    list.extend((10..40).map(|id| message(group_peer(), id, 1002, "Ivo Marten", words)));
    let mut view = inner_harness(list, Vec2::new(620.0, 640.0));
    {
        let runtime = view.state_mut().inner.media_runtime_mut();
        runtime.register_descriptor(MsgId(2), descriptor);
        runtime.click_round_video(group_peer(), MsgId(2), "Mira Vance", 3, 0);
        runtime.advance_audio_ms(900);
    }
    view.step();
    let ctx = view.ctx.clone();
    let mut float = RoundVideoFloat::new(620, 640);
    float.set_layout(620, 640, single_section_layout(620, 640));
    let mut now_ms = 1_000;
    for _ in 0..12 {
        now_ms += 20;
        let round = view.state_mut().inner.floating_round(&ctx, 200, now_ms);
        float.follow(round.map(|round| FollowedRound {
            item: tg_audio::FullMsgId::new(tg_audio::PeerId(1), tg_audio::MsgId(2)),
            texture: round.texture,
            progress: round.progress,
            paused: round.paused,
            on_screen: round.on_screen,
        }));
        std::thread::sleep(std::time::Duration::from_millis(30));
        view.step();
    }
    assert!(float.is_visible(), "the circle floats");
    view.state_mut().float = Some(float);
    view.run_steps(4);
    let image = view.render().expect("render");
    image
        .save(dir.join(format!("round_float_{tag}.png")))
        .expect("save");
}
