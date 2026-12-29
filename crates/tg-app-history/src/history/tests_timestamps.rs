//! Times in the text of a video, song or voice message are links to that moment
//! (`HistoryItem::withLocalEntities`), and "via @bot" writes the bot into the field.

use egui::{Pos2, Vec2};
use tg_ui::entity_link::EntityLink;

use crate::history::HistoryAction;
use crate::history::backend::{
    ForwardHeader, HistoryMedia, HistoryMessage, ReplyHeader, VideoAttachment, VoiceAttachment,
};
use crate::history::bubble::hist_rect_to_egui;
use crate::history::inner::{HistoryInnerWidget, InnerEvent};
use crate::history::sections_model::LinkPreviewData;
use crate::history::tests_w4_text_snap::{
    chat_harness_with, click_at, group_peer, inner_harness, message, page_preview, via_message,
};
use tg_app_core::stand_in::types::MsgId;

fn said(id: i32, text: &str) -> HistoryMessage {
    let mut msg = message(group_peer(), id, 1001, "Mira Vance", text);
    msg.outgoing = true;
    msg
}

fn video(id: i32, text: &str, is_gif: bool) -> HistoryMessage {
    let mut msg = said(id, text);
    msg.media = Some(HistoryMedia::Video(VideoAttachment {
        width: 320,
        height: 180,
        duration_secs: 90,
        size_bytes: 1024,
        is_gif,
        stripped_thumb: None,
        fallback_rgb: ([0x4E, 0x9A, 0xD4], [0x2A, 0x62, 0x92]),
        file_name: "clip.mp4".to_owned(),
    }));
    msg
}

fn voice(id: i32, text: &str) -> HistoryMessage {
    let mut msg = said(id, text);
    msg.media = Some(HistoryMedia::Voice(VoiceAttachment {
        duration_secs: 10,
        waveform_5bit: vec![0x55; 63],
        size_bytes: 4096,
        is_unread: false,
        transcription: None,
    }));
    msg
}

fn answer(id: i32, to: i32, text: &str) -> HistoryMessage {
    let mut msg = said(id, text);
    msg.reply = Some(ReplyHeader {
        reply_to_msg_id: MsgId(to),
        author_name: "Mira Vance".to_owned(),
        author_color_id: 1001,
        author_accent: None,
        preview_text: "Video".to_owned(),
        preview_thumb_rgb: None,
        preview_thumb: None,
        preview_colored_len: 0,
        preview_spoilers: Vec::new(),
        preview_italic: false,
        quote_text: None,
    });
    msg
}

fn video_page(secs: u32) -> tg_app_core::history::sections_model::PageFacts {
    tg_app_core::history::sections_model::PageFacts {
        video_secs: Some(secs),
        ..Default::default()
    }
}

/// The first letters of the text of message `id`.
fn text_of(inner: &HistoryInnerWidget, id: i32) -> Pos2 {
    let bubble = inner.last_painted_bubble_rect(MsgId(id)).expect("painted");
    let layout = inner.cached_message_layout(MsgId(id)).expect("laid out");
    let origin = bubble.min - Vec2::new(layout.geometry.x as f32, layout.geometry.y as f32);
    hist_rect_to_egui(layout.text_rect, origin.x, origin.y).min + Vec2::new(8.0, 9.0)
}

#[test]
fn a_time_leads_into_the_media_of_its_message_or_of_the_answered_one() {
    let mut page = said(5, "0:20");
    page.extra.link_preview = Some(LinkPreviewData {
        url: "https://www.youtube.com/watch?v=abc&t=3#top".to_owned(),
        facts: video_page(0),
        ..page_preview(Some("YouTube"), Some("A talk"), false)
    });
    let messages = vec![
        video(1, "1:23", false),
        // Past the end, no video with controls, nothing answered.
        video(2, "1:31", false),
        video(3, "0:20", true),
        said(4, "0:20"),
        page,
        answer(6, 1, "0:07"),
    ];
    let mut view = inner_harness(messages, Vec2::new(620.0, 1200.0));
    let moment = |msg_id, seconds| EntityLink::MediaTimestamp { msg_id, seconds };
    let mut click = |id: i32| {
        let at = text_of(&view.state().inner, id);
        view.state_mut().events.clear();
        click_at(&mut view, at);
        view.state().events.iter().find_map(|event| match event {
            InnerEvent::EntityLink { link, .. } => Some(Ok(link.clone())),
            InnerEvent::OpenHiddenLink(url) => Some(Err(url.clone())),
            _ => None,
        })
    };
    assert_eq!(click(1), Some(Ok(moment(1, 83))));
    assert_eq!(click(2), None);
    assert_eq!(click(3), None);
    assert_eq!(click(4), None);
    let with_time = "https://www.youtube.com/watch?v=abc&t=20#top";
    assert_eq!(click(5), Some(Err(with_time.to_owned())));
    assert_eq!(click(6), Some(Ok(moment(1, 7))));
}

#[test]
fn a_time_beside_a_page_asks_first_and_only_a_video_has_moments() {
    let url = "https://evil.example/watch";
    let with_page = |id: i32, facts| {
        let mut msg = said(id, "0:15");
        msg.extra.link_preview = Some(LinkPreviewData {
            url: url.to_owned(),
            facts,
            ..page_preview(Some("YouTube"), Some("A talk"), false)
        });
        msg
    };
    let messages = vec![
        // A page of any site can call itself YouTube.
        with_page(1, video_page(60)),
        // It is shorter than that.
        with_page(2, video_page(10)),
        with_page(3, Default::default()),
    ];
    let mut view = inner_harness(messages, Vec2::new(620.0, 1200.0));
    let mut click = |id: i32| {
        let at = text_of(&view.state().inner, id);
        view.state_mut().events.clear();
        click_at(&mut view, at);
        view.state().events.clone()
    };
    let asked = InnerEvent::OpenHiddenLink(format!("{url}?t=15"));
    assert_eq!(click(1), [asked]);
    assert_eq!(click(2), []);
    assert_eq!(click(3), []);
}

#[test]
fn an_answer_with_a_picture_still_leads_into_the_answered_video() {
    let mut with_photo = answer(2, 1, "0:07");
    with_photo.media = Some(HistoryMedia::Photo(
        crate::history::backend::PhotoAttachment {
            width: 320,
            height: 180,
            stripped_thumb: None,
            fallback_rgb: ([0x4E, 0x9A, 0xD4], [0x2A, 0x62, 0x92]),
            file_name: "p.jpg".to_owned(),
            size_bytes: 1,
        },
    ));
    let mut with_page = answer(3, 1, "0:07");
    with_page.extra.link_preview = Some(page_preview(Some("Notes"), Some("Plan"), false));
    let messages = vec![video(1, "", false), with_photo, with_page];
    let mut view = inner_harness(messages, Vec2::new(620.0, 1200.0));
    for id in [2, 3] {
        let at = text_of(&view.state().inner, id);
        view.state_mut().events.clear();
        click_at(&mut view, at);
        let link = EntityLink::MediaTimestamp {
            msg_id: 1,
            seconds: 7,
        };
        assert!(
            view.state()
                .events
                .iter()
                .any(|e| matches!(e, InnerEvent::EntityLink { link: l, .. } if *l == link)),
            "message {id}"
        );
    }
}

#[test]
fn a_time_leads_into_an_answered_message_that_is_not_loaded() {
    use crate::history::backend::AnsweredMedia;
    use tg_app_core::stand_in::types::PeerId;
    let answers = |id: i32, message: HistoryMessage, secs| {
        let mut msg = answer(id, message.id.0, "0:05");
        msg.extra.answered = Some(AnsweredMedia {
            message: Box::new(message),
            secs,
        });
        msg
    };
    // In this chat, and in another one, where a message has the number of one here.
    let other = PeerId::from_channel(77);
    let mut elsewhere = video(900_053, "", false);
    elsewhere.peer_id = other;
    let mut to_other = answers(900_052, elsewhere, 90);
    to_other.reply.as_mut().expect("a reply").reply_to_msg_id = MsgId(0);
    let messages = vec![
        answers(900_051, video(12, "", false), 90),
        to_other,
        said(900_053, "words"),
        answers(900_054, voice(13, ""), 10),
    ];
    let mut view = chat_harness_with(messages, Vec2::new(720.0, 700.0));
    for (id, peer_id, msg_id) in [(900_051, group_peer(), 12), (900_052, other, 900_053)] {
        let at = text_of(view.state().widget.inner(), id);
        click_at(&mut view, at);
        let shown = HistoryAction::OpenVideoAt {
            peer_id,
            msg_id: MsgId(msg_id),
            position_ms: 5_000,
        };
        assert!(view.state().actions.contains(&shown), "message {id}");
    }
    let at = text_of(view.state().widget.inner(), 900_054);
    click_at(&mut view, at);
    let runtime = view.state().widget.media_runtime();
    let state = runtime
        .audio_player_bar()
        .player()
        .get_state(tg_audio::AudioType::Voice);
    assert!(!state.state.is_stopped_or_stopping(), "it plays");
}

#[test]
fn a_time_shows_the_video_or_plays_the_voice_from_there() {
    let messages = vec![video(900_050, "1:23", false), voice(900_051, "0:05")];
    let mut view = chat_harness_with(messages, Vec2::new(720.0, 700.0));
    let at = text_of(view.state().widget.inner(), 900_050);
    click_at(&mut view, at);
    let shown = HistoryAction::OpenVideoAt {
        peer_id: group_peer(),
        msg_id: MsgId(900_050),
        position_ms: 83_000,
    };
    assert!(view.state().actions.contains(&shown));

    let at = text_of(view.state().widget.inner(), 900_051);
    click_at(&mut view, at);
    let runtime = view.state().widget.media_runtime();
    let state = runtime
        .audio_player_bar()
        .player()
        .get_state(tg_audio::AudioType::Voice);
    assert!(!state.state.is_stopped_or_stopping(), "it plays");
    let position = state.position_ms();
    assert!((5_000..7_000).contains(&position), "from 0:05: {position}");
}

#[test]
fn a_click_on_via_bot_writes_the_bot_into_the_field() {
    let mut passed_on = via_message(group_peer(), 900_061, true);
    passed_on.forward = Some(ForwardHeader {
        from_name: "Noor Ilves".to_owned(),
        from_peer: None,
        original_date: String::new(),
    });
    // On the name line, alone on it, and in the forward header.
    for (msg, x) in [
        (via_message(group_peer(), 900_062, false), 120.0),
        (via_message(group_peer(), 900_063, true), 40.0),
        (passed_on, 190.0),
    ] {
        let id = msg.id;
        let mut view = chat_harness_with(vec![msg], Vec2::new(720.0, 560.0));
        view.state_mut()
            .widget
            .compose_mut()
            .append_text("half a word");
        let bubble = view
            .state()
            .widget
            .inner()
            .last_painted_bubble_rect(id)
            .expect("painted");
        click_at(&mut view, bubble.min + Vec2::new(x, 14.0));
        assert_eq!(view.state_mut().widget.compose_mut().text, "@pic_finder ");
    }
}

#[test]
fn via_a_bot_without_inline_mode_opens_it_and_ctrl_its_profile() {
    use crate::history::backend::ViaBotPeer;
    use tg_app_core::stand_in::types::PeerId;
    let bot = PeerId::from_user(6_001);
    for (is_inline, ctrl, expected) in [
        (
            false,
            false,
            HistoryAction::OpenLink("tg://resolve?domain=pic_finder".to_owned()),
        ),
        (false, true, HistoryAction::OpenPeerProfile(bot)),
        (true, true, HistoryAction::OpenPeerProfile(bot)),
    ] {
        let mut msg = via_message(group_peer(), 900_064, true);
        msg.extra.via_bot_peer = Some(ViaBotPeer { id: bot, is_inline });
        let mut view = chat_harness_with(vec![msg], Vec2::new(720.0, 560.0));
        view.state_mut()
            .widget
            .compose_mut()
            .append_text("half a word");
        let inner = view.state().widget.inner();
        let bubble = inner.last_painted_bubble_rect(MsgId(900_064));
        let at = bubble.expect("painted").min + Vec2::new(40.0, 14.0);
        if ctrl {
            let held = egui::Event::ModifiersChanged(egui::Modifiers::COMMAND);
            view.input_mut().events.push(held);
        }
        click_at(&mut view, at);
        let actions = &view.state().actions;
        assert!(actions.contains(&expected), "{expected:?}: {actions:?}");
        assert_eq!(view.state_mut().widget.compose_mut().text, "half a word");
    }
}

#[test]
fn a_tag_with_a_channel_is_searched_there() {
    use tg_text::{EntityInText, EntityType};
    let mut msg = said(900_070, "#news@studio");
    msg.text.entities = vec![EntityInText::new(EntityType::Hashtag, 0, 12)];
    let mut view = chat_harness_with(vec![msg], Vec2::new(720.0, 560.0));
    let at = text_of(view.state().widget.inner(), 900_070);
    click_at(&mut view, at);
    let there = HistoryAction::SearchTag("#news@studio".to_owned());
    assert!(view.state().actions.contains(&there));
    assert!(
        !view.state().widget.is_chat_search_open(),
        "not in this chat"
    );

    // The search opens with the chat it is for, not before.
    let widget = &mut view.state_mut().widget;
    let other = tg_app_core::stand_in::types::PeerId::from_channel(77);
    widget.search_on_open(other, "#news".to_owned());
    view.step();
    assert!(!view.state().widget.is_chat_search_open());
    let here = view.state().peer;
    let widget = &mut view.state_mut().widget;
    widget.search_on_open(here, "#news".to_owned());
    view.step();
    assert_eq!(view.state().widget.chat_search().query, "#news");
}
