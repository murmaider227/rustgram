//! A chat the server marks as restricted is never shown: its reason is (`MainWidget::showHistory`,
//! `HistoryWidget` on `PeerUpdateFlag::UnavailableReason`).

use egui::{Pos2, Rect, Vec2};

use super::*;
use crate::mock_session::session_peers;
use tg_app_history::history::backend::{
    HistoryBackend, HistoryMedia, HistoryMessage, VideoAttachment, VoiceAttachment,
};

const REASON: &str = "This channel can't be displayed.";

fn controller(session: MockSession) -> WindowController {
    WindowController::with_session(
        session,
        ShellSettings::default(),
        std::env::temp_dir().join("rustgram_restricted_controller_test.json"),
    )
}

fn frame(ctrl: &mut WindowController, ctx: &egui::Context) {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| ctrl.show(ui));
    out.textures_delta.clear();
}

fn open(ctrl: &mut WindowController, peer: PeerId) {
    ctrl.session_mut().expect("signed in").show_peer_history(
        peer,
        SectionShow::clear_stack(),
        MsgId::SHOW_AT_UNREAD,
    );
}

fn active_peer(ctrl: &mut WindowController) -> PeerId {
    ctrl.session_mut().expect("signed in").active_peer()
}

#[test]
fn opening_a_restricted_chat_shows_its_reason_and_stays_in_the_open_chat() {
    let ctx = egui::Context::default();
    let session = MockSession::new(true);
    let unavailable = session.unavailable_peers();
    let mut ctrl = controller(session);
    open(&mut ctrl, session_peers::USER_MIRA);
    frame(&mut ctrl, &ctx);

    unavailable
        .lock()
        .expect("reasons")
        .insert(session_peers::GROUP_CORE, REASON.to_owned());
    open(&mut ctrl, session_peers::GROUP_CORE);
    frame(&mut ctrl, &ctx);

    assert_eq!(active_peer(&mut ctrl), session_peers::USER_MIRA);
    assert_ne!(
        ctrl.main_widget.history().active_peer(),
        session_peers::GROUP_CORE,
        "nothing of the restricted chat was loaded into the pane"
    );
    assert!(ctrl.layer_stack.is_layer_shown(), "the reason is in a box");
}

#[test]
fn an_open_chat_that_becomes_restricted_closes() {
    let ctx = egui::Context::default();
    let session = MockSession::new(true);
    let unavailable = session.unavailable_peers();
    let mut ctrl = controller(session);
    open(&mut ctrl, session_peers::GROUP_CORE);
    frame(&mut ctrl, &ctx);
    assert_eq!(active_peer(&mut ctrl), session_peers::GROUP_CORE);

    unavailable
        .lock()
        .expect("reasons")
        .insert(session_peers::GROUP_CORE, REASON.to_owned());
    frame(&mut ctrl, &ctx);
    assert_eq!(active_peer(&mut ctrl), PeerId::ZERO);
    assert_eq!(ctrl.layer_stack.toast_text(), Some(REASON));
}

/// Text painted in one frame and whether the window is hidden from screen capture after it.
fn painted(ctrl: &mut WindowController, ctx: &egui::Context, events: Vec<egui::Event>) -> String {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| ctrl.show(ui));
    out.textures_delta.clear();
    let mut all = String::new();
    for clipped in &out.shapes {
        if let egui::Shape::Text(text) = &clipped.shape {
            all.push_str(text.galley.text());
            all.push('\n');
        }
    }
    all
}

fn view_once(id: i32, media: HistoryMedia) -> HistoryMessage {
    let mut msg = HistoryBackend::load_slice_around(
        &MockSession::new(true),
        session_peers::USER_MIRA,
        MsgId::SHOW_AT_END,
        50,
        0,
    )
    .messages
    .pop()
    .expect("a message");
    msg.id = MsgId(id);
    msg.peer_id = session_peers::USER_MIRA;
    msg.outgoing = false;
    msg.text = Default::default();
    msg.media = Some(media);
    msg.extra = Default::default();
    msg.extra.ttl_seconds = Some(i32::MAX);
    msg
}

#[test]
fn the_window_can_be_captured_again_when_the_chat_closes_under_a_view_once_message() {
    let ctx = egui::Context::default();
    let mut session = MockSession::new(true);
    let unavailable = session.unavailable_peers();
    // A message of the demo chat whose file is never there: the layer stays open, loading.
    let id = HistoryBackend::load_slice_around(
        &session,
        session_peers::USER_MIRA,
        MsgId::SHOW_AT_END,
        100,
        0,
    )
    .messages
    .iter()
    .map(|m| m.id)
    .find(|&id| {
        session
            .inline_media_descriptor(session_peers::USER_MIRA, id)
            .is_some_and(|d| d.audio_bytes.is_none() && d.video_data.is_none())
    })
    .expect("a photo");
    HistoryBackend::delete_messages(&mut session, session_peers::USER_MIRA, &[id], true)
        .expect("deleted");
    let voice = VoiceAttachment {
        duration_secs: 5,
        waveform_5bit: Vec::new(),
        size_bytes: 1_000,
        is_unread: true,
        transcription: None,
    };
    session.handle().push_history_message(
        session_peers::USER_MIRA,
        view_once(id.0, HistoryMedia::Voice(voice)),
    );
    let mut ctrl = controller(session);
    ctrl.set_native_hwnd(77);
    open(&mut ctrl, session_peers::USER_MIRA);
    for _ in 0..5 {
        frame(&mut ctrl, &ctx);
    }
    let plate = ctx
        .read_response(egui::Id::unique(("tg_view_once_plate", id.0)))
        .expect("the cover")
        .rect
        .center();
    painted(&mut ctrl, &ctx, vec![egui::Event::PointerMoved(plate)]);
    for pressed in [true, false] {
        let click = egui::Event::PointerButton {
            pos: plate,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        painted(&mut ctrl, &ctx, vec![click]);
    }
    frame(&mut ctrl, &ctx);
    assert!(ctrl.main_widget.history().is_view_once_open());
    assert!(ctrl.media_overlay.is_screenshot_protected(77));

    unavailable
        .lock()
        .expect("reasons")
        .insert(session_peers::USER_MIRA, REASON.to_owned());
    for _ in 0..5 {
        frame(&mut ctrl, &ctx);
    }
    assert_eq!(active_peer(&mut ctrl), PeerId::ZERO, "the chat is closed");
    assert!(!ctrl.main_widget.history().is_view_once_open());
    assert!(!ctrl.media_overlay.is_screenshot_protected(77));
}

#[test]
fn a_view_once_gif_is_covered_in_the_chat() {
    let ctx = egui::Context::default();
    let session = MockSession::new(true);
    session.handle().push_history_message(
        session_peers::USER_MIRA,
        view_once(
            9_002,
            HistoryMedia::Video(VideoAttachment {
                width: 320,
                height: 240,
                duration_secs: 3,
                size_bytes: 1_000,
                is_gif: true,
                stripped_thumb: None,
                fallback_rgb: ([1, 2, 3], [4, 5, 6]),
                file_name: "clip.mp4".to_owned(),
            }),
        ),
    );
    let mut ctrl = controller(session);
    open(&mut ctrl, session_peers::USER_MIRA);
    for _ in 0..5 {
        frame(&mut ctrl, &ctx);
    }
    let cover = ctx.read_response(egui::Id::unique(("tg_view_once_plate", 9_002)));
    let text = painted(&mut ctrl, &ctx, Vec::new());
    assert!(cover.is_some(), "no cover; painted:\n{text}");
}

#[test]
fn a_restricted_chat_has_no_window_of_its_own() {
    let ctx = egui::Context::default();
    let session = MockSession::new(true);
    let unavailable = session.unavailable_peers();
    let mut ctrl = controller(session);
    frame(&mut ctrl, &ctx);
    let own = |peer| MainWidgetAction::OpenInNewWindow(peer);
    ctrl.handle_main_widget_action(own(session_peers::USER_MIRA), &ctx);
    assert_eq!(ctrl.shell_extras.saved_windows.open_windows().len(), 1);

    let reasons = |peer| {
        unavailable
            .lock()
            .expect("reasons")
            .insert(peer, REASON.to_owned())
    };
    reasons(session_peers::GROUP_CORE);
    ctrl.handle_main_widget_action(own(session_peers::GROUP_CORE), &ctx);
    assert_eq!(ctrl.shell_extras.saved_windows.open_windows().len(), 1);
    assert!(ctrl.layer_stack.is_layer_shown(), "the reason is in a box");

    // A window that is open closes.
    reasons(session_peers::USER_MIRA);
    frame(&mut ctrl, &ctx);
    assert!(ctrl.shell_extras.saved_windows.open_windows().is_empty());
}

/// The menu of a topic asks the window for its own window, the time to mute it for and its tone.
#[test]
fn the_menu_of_a_topic_reaches_that_topic() {
    use tg_app_core::history::sections_model::TopicCommand;
    let ctx = egui::Context::default();
    let group = session_peers::GROUP_CORE;
    let mut ctrl = controller(MockSession::new(true));
    frame(&mut ctrl, &ctx);
    let topics = HistoryBackend::forum_topics(&*ctrl.session_backend, group);
    let (first, second) = (topics[1].clone(), topics[2].clone());
    let ask = |ctrl: &mut WindowController, topic_root_id, command| {
        let action = MainWidgetAction::TopicCommand {
            peer_id: group,
            topic_root_id,
            command,
        };
        ctrl.handle_main_widget_action(action, &ctx);
    };
    // A window of its own; the chat has one, which goes over to the other topic.
    for topic in [&first, &second] {
        ask(&mut ctrl, topic.root_id, TopicCommand::NewWindow);
        let open = ctrl.shell_extras.saved_windows.open_windows();
        let shown: Vec<_> = open.iter().map(|w| (w.topic_root_id, &w.title)).collect();
        assert_eq!(shown, [(topic.root_id.0, &topic.title)]);
        frame(&mut ctrl, &ctx);
    }

    ask(&mut ctrl, first.root_id, TopicCommand::MuteFor);
    let Some(BoxKind::MuteFor(asked)) = ctrl.box_host.top_kind() else {
        panic!("no box asks how long");
    };
    let event = BoxEvent::MuteDialogFor {
        peer_id: asked.peer_id,
        topic: asked.topic,
        seconds: asked.seconds(),
    };
    ctrl.handle_box_event(event, &ctx);
    let silent = topic_menu(&ctrl, group, first.root_id).silent;
    ask(
        &mut ctrl,
        first.root_id,
        TopicCommand::SelectTone { silent },
    );
    let Some(BoxKind::SelectTone(asked)) = ctrl.box_host.top_kind() else {
        panic!("no box asks for the tone");
    };
    assert_eq!((asked.topic, asked.silent), (Some(first.root_id), false));
    let event = BoxEvent::DialogToneChosen {
        peer_id: asked.peer_id,
        topic: asked.topic,
        silent: true,
    };
    ctrl.handle_box_event(event, &ctx);
    let changed = topic_menu(&ctrl, group, first.root_id);
    assert!(changed.mute_until.is_some() && changed.silent);
    let other = topic_menu(&ctrl, group, second.root_id);
    assert!(!other.silent, "only that topic");
    let dialogs: &dyn tg_app_core::dialogs::backend::DialogsBackend = &*ctrl.session_backend;
    assert!(!dialogs.dialog_notify_sound(group).none, "not the group");
}

fn topic_menu(
    ctrl: &WindowController,
    group: PeerId,
    topic: MsgId,
) -> tg_app_core::history::sections_model::TopicMenu {
    HistoryBackend::topic_menu(&*ctrl.session_backend, group, topic).expect("the topic")
}

#[test]
fn media_for_adults_is_shown_after_the_question() {
    let ctx = egui::Context::default();
    let mut ctrl = controller(MockSession::new(true));
    open(&mut ctrl, session_peers::GROUP_CORE);
    frame(&mut ctrl, &ctx);
    let id = MsgId(7_001);
    let runtime = ctrl.main_widget.history_mut().media_runtime_mut();
    runtime.set_spoiler(id, true);
    let ask = MainWidgetAction::AskSensitive {
        peer_id: session_peers::GROUP_CORE,
        msg_id: id,
    };
    ctrl.handle_main_widget_action(ask, &ctx);
    assert!(!ctrl.box_host.is_empty(), "the question");
    let hidden = |ctrl: &mut WindowController| {
        let runtime = ctrl.main_widget.history_mut().media_runtime_mut();
        runtime.is_spoiler_hidden(id)
    };
    assert!(hidden(&mut ctrl));
    let of = (session_peers::GROUP_CORE, id);
    // The answer to a question about another chat uncovers nothing here.
    ctrl.sensitive_agreed(&ctx, (session_peers::USER_MIRA, id), None, false);
    assert!(hidden(&mut ctrl));
    ctrl.sensitive_agreed(&ctx, of, None, false);
    assert!(!hidden(&mut ctrl));
}

#[test]
fn the_window_stays_protected_until_the_picture_of_a_story_is_gone() {
    let ctx = egui::Context::default();
    let mut ctrl = controller(MockSession::new(true));
    ctrl.set_native_hwnd(78);
    frame(&mut ctrl, &ctx);
    ctrl.set_story_protected(&ctx, true);
    assert!(ctrl.media_overlay.is_screenshot_protected(78));
    frame(&mut ctrl, &ctx);
    assert!(ctrl.media_overlay.is_screenshot_protected(78));
    // The next story may be captured, but this one is still on the screen.
    ctrl.set_story_protected(&ctx, false);
    assert!(ctrl.media_overlay.is_screenshot_protected(78));
    frame(&mut ctrl, &ctx);
    ctrl.set_story_protected(&ctx, false);
    assert!(!ctrl.media_overlay.is_screenshot_protected(78));
}
