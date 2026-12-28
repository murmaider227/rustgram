//! Buttons that once showed only a toast (or nothing) follow through to a real screen or request.

use super::*;

fn window() -> WindowController {
    WindowController::with_session(
        MockSession::new(true),
        ShellSettings::default(),
        std::env::temp_dir().join("rustgram_dead_ends.json"),
    )
}

#[test]
fn a_story_tile_in_a_profile_opens_the_story() {
    let mut ctrl = window();
    let peer_id = PeerId::from_user(1002);
    ctrl.handle_info_wrap_event(
        InfoWrapEvent::OpenProfileStory {
            peer_id,
            story_id: 7,
        },
        &egui::Context::default(),
    );
    assert_eq!(
        ctrl.take_deep_link_overlay_requests(),
        vec![DeepLinkOverlayRequest::OpenStory {
            peer_id,
            story_id: Some(7),
        }]
    );
}

#[test]
fn the_balance_pill_opens_stars_for_yourself_and_monetization_for_a_channel() {
    use tg_app_info::info::balance_pill::BalancePillClick;

    let mut ctrl = window();
    let ctx = egui::Context::default();
    let me = tg_app_core::history::backend::HistoryBackend::self_peer(&*ctrl.session_backend).0;
    for kind in [BalancePillClick::Stars, BalancePillClick::Ton] {
        ctrl.handle_info_wrap_event(
            InfoWrapEvent::OpenBalanceDetails { peer_id: me, kind },
            &ctx,
        );
        assert_eq!(
            ctrl.take_deep_link_overlay_requests(),
            vec![DeepLinkOverlayRequest::OpenPayments {
                screen: tg_app_info::payments::PaymentsScreen::Stars,
                slug: None,
            }]
        );
    }

    let channel = PeerId::from_channel(77);
    ctrl.handle_info_wrap_event(
        InfoWrapEvent::OpenBalanceDetails {
            peer_id: channel,
            kind: BalancePillClick::Stars,
        },
        &ctx,
    );
    assert_eq!(
        ctrl.session().and_then(|s| s.main_section()).cloned(),
        Some(crate::window::section::SectionMemento::Statistics {
            peer_id: channel,
            screen: StatisticsScreen::ChannelEarn,
        })
    );
}

#[test]
fn mark_read_and_mute_in_the_chat_preview_reach_the_session() {
    use crate::window::chat_preview::ChatPreviewAction;

    let mut ctrl = window();
    let find = |ctrl: &WindowController, peer: PeerId| {
        ctrl.session_backend
            .dialogs(FilterId::ALL, "")
            .into_iter()
            .find(|d| d.peer.id == peer)
            .expect("dialog")
    };
    let unread = ctrl
        .session_backend
        .dialogs(FilterId::ALL, "")
        .into_iter()
        .find(|d| d.unread_count > 0)
        .expect("an unread chat");
    let peer = unread.peer.id;

    ctrl.shell_extras.preview_request = Some(ChatPreviewAction::MarkRead(peer));
    ctrl.apply_chat_preview_request();
    assert_eq!(find(&ctrl, peer).unread_count, 0);

    ctrl.shell_extras.preview_request = Some(ChatPreviewAction::ToggleMute(peer));
    ctrl.apply_chat_preview_request();
    assert_eq!(find(&ctrl, peer).peer.muted, !unread.peer.muted);
}

#[test]
fn message_field_shortcuts_reach_the_field_of_the_open_chat() {
    use tg_app_history::history::compose::ComposeShortcut;
    use tg_app_settings::settings::shortcuts::ShortcutCommand;

    let mut ctrl = window();
    let ctx = egui::Context::default();
    let run = |ctrl: &mut WindowController, command| {
        crate::window::shortcuts_wiring::execute_workspace_command(ctrl, command, &ctx, 0)
    };
    ctrl.session_mut().expect("session").show_peer_history(
        PeerId::from_user(1002),
        SectionShow::clear_stack(),
        MsgId::SHOW_AT_UNREAD,
    );
    for (command, shortcut) in [
        (ShortcutCommand::JustSendMessage, ComposeShortcut::Send),
        (
            ShortcutCommand::SendSilentMessage,
            ComposeShortcut::SendSilent,
        ),
        (ShortcutCommand::ScheduleMessage, ComposeShortcut::Schedule),
        (ShortcutCommand::ShowRichEditor, ComposeShortcut::RichEditor),
        (
            ShortcutCommand::ToggleWebPagePreview,
            ComposeShortcut::ToggleLinkPreview,
        ),
        (ShortcutCommand::RecordVoice, ComposeShortcut::RecordVoice),
        (ShortcutCommand::RecordRound, ComposeShortcut::RecordRound),
    ] {
        assert!(run(&mut ctrl, command), "{command:?}");
        let compose = ctrl.main_widget_mut().history_mut().compose_mut();
        assert_eq!(compose.pending_shortcut.take(), Some(shortcut));
    }
    assert!(run(&mut ctrl, ShortcutCommand::StashMessage));
    assert!(ctrl.main_widget_mut().history_mut().stash_requested);

    // With text in the field Ctrl+R is left to "Read chat".
    let compose = ctrl.main_widget_mut().history_mut().compose_mut();
    compose.text = "written".to_owned();
    assert!(!run(&mut ctrl, ShortcutCommand::RecordVoice));
}

#[test]
fn save_as_writes_the_file_of_a_message() {
    let mut ctrl = window();
    let dir = tempfile::tempdir().expect("temp dir");
    let (peer, msg) = ctrl
        .session_backend
        .dialogs(FilterId::ALL, "")
        .into_iter()
        .flat_map(|dialog| (1..5_000).map(move |id| (dialog.peer.id, MsgId(id))))
        .find(|&(peer, msg)| {
            ctrl.session_backend
                .resolve_media_item_id(peer, msg, None)
                .is_some()
        })
        .expect("a message with a file");
    ctrl.save_message_file(peer, msg, &dir.path().join("picture.png"));
    let written = std::fs::read_dir(dir.path()).expect("folder").count();
    assert_eq!(written, 1);
}

#[test]
fn save_as_over_a_file_replaces_that_file() {
    let mut ctrl = window();
    let dir = tempfile::tempdir().expect("temp dir");
    let (peer, msg) = message_with_a_file(&ctrl);
    let path = dir.path().join("picture.png");
    // The dialog of the system has asked "replace it?" and got a yes.
    std::fs::write(&path, b"the old one").expect("write");
    ctrl.save_message_file(peer, msg, &path);
    let files: Vec<_> = std::fs::read_dir(dir.path())
        .expect("folder")
        .map(|file| file.expect("file").file_name())
        .collect();
    assert_eq!(files, ["picture.png"]);
    assert_ne!(std::fs::read(&path).expect("read"), b"the old one");
}

fn message_with_a_file(ctrl: &WindowController) -> (PeerId, MsgId) {
    ctrl.session_backend
        .dialogs(FilterId::ALL, "")
        .into_iter()
        .flat_map(|dialog| (1..5_000).map(move |id| (dialog.peer.id, MsgId(id))))
        .find(|&(peer, msg)| {
            ctrl.session_backend
                .resolve_media_item_id(peer, msg, None)
                .is_some()
        })
        .expect("a message with a file")
}

fn window_in(peer: PeerId) -> WindowController {
    let mut ctrl = window();
    go_to(&mut ctrl, peer);
    ctrl
}

fn go_to(ctrl: &mut WindowController, peer: PeerId) {
    let session = ctrl.session_mut().expect("session");
    session.show_peer_history(peer, SectionShow::clear_stack(), MsgId::SHOW_AT_UNREAD);
}

/// The server answers after the person has opened another chat: that one stays.
#[test]
fn the_answer_to_a_link_does_not_replace_a_chat_opened_meanwhile() {
    let (first, second) = (PeerId::from_user(1002), PeerId::from_user(1001));
    let active = |ctrl: &WindowController| ctrl.session().expect("session").active_peer();
    let links = || {
        [
            (
                LinkQuestion::Username("rustgram_core".to_owned(), None),
                WaitingLink::Open {
                    url: "tg://resolve?domain=rustgram_core".to_owned(),
                    is_hidden: false,
                    force_confirm: false,
                    telegram_only: false,
                },
            ),
            (
                LinkQuestion::Join("hash".to_owned()),
                WaitingLink::Join {
                    hash: "hash".to_owned(),
                    is_group: true,
                },
            ),
        ]
    };
    for (question, link) in links() {
        // The person waits for it.
        let mut ctrl = window_in(first);
        ctrl.waiting_link = Some((question, link, first));
        ctrl.take_link_answers();
        assert_eq!(
            active(&ctrl),
            crate::mock_session::session_peers::GROUP_CORE
        );
    }
    for (question, link) in links() {
        let mut ctrl = window_in(first);
        ctrl.waiting_link = Some((question, link, first));
        go_to(&mut ctrl, second);
        ctrl.take_link_answers();
        assert!(ctrl.waiting_link.is_none());
        assert_eq!(active(&ctrl), second);
    }
}

#[test]
fn the_choice_about_deleting_is_remembered_in_every_view() {
    let mut ctrl = window();
    assert!(ctrl.deletes_for_everyone());
    ctrl.remember_delete_choice(false);
    assert!(!ctrl.deletes_for_everyone());
    let settings = ctrl.main_widget.settings().expect("signed in");
    assert!(
        settings
            .core_settings
            .remembered_delete_message_only_for_you
    );
    ctrl.sync_delete_choice();
    // Media deleted in a profile gets the box of the chat, with the choice in it.
    let chat = crate::mock_session::session_peers::USER_MIRA;
    ctrl.ask_delete_messages(chat, vec![MsgId(1)]);
    let (_, state) = ctrl.viewer_delete.as_ref().expect("the box");
    assert!(!state.revoke_for_everyone);
}

/// Ctrl+F looks in the open chat, in the list of chats; again it looks everywhere.
#[test]
fn the_search_of_a_chat_is_in_the_list_of_chats() {
    use crate::mock_session::session_peers::{GROUP_CORE, USER_MIRA};
    use tg_app_settings::settings::shortcuts::ShortcutCommand;
    let ctx = egui::Context::default();
    let mut ctrl = window();
    let frame = |ctrl: &mut WindowController| {
        let size = egui::Vec2::new(1200.0, 800.0);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| ctrl.show(ui));
        out.textures_delta.clear();
    };
    let session = ctrl.session.as_mut().expect("signed in");
    session.show_peer_history(GROUP_CORE, SectionShow::clear_stack(), MsgId::SHOW_AT_END);
    frame(&mut ctrl);
    let search = |ctrl: &mut WindowController| {
        let run = crate::window::shortcuts_wiring::execute_workspace_command;
        assert!(run(ctrl, ShortcutCommand::Search, &ctx, 0));
    };
    search(&mut ctrl);
    frame(&mut ctrl);
    assert!(!ctrl.main_widget.history().is_chat_search_open());
    let dialogs = ctrl.main_widget.dialogs_mut();
    assert!(dialogs.search_active);
    assert_eq!(dialogs.search_state.in_peer, Some(GROUP_CORE));

    // The search stays open while another chat is opened, and begins again there.
    let session = ctrl.session.as_mut().expect("signed in");
    session.show_peer_history(USER_MIRA, SectionShow::clear_stack(), MsgId::SHOW_AT_END);
    frame(&mut ctrl);
    search(&mut ctrl);
    let dialogs = ctrl.main_widget.dialogs_mut();
    assert_eq!(dialogs.search_state.in_peer, Some(USER_MIRA));
    let session = ctrl.session.as_mut().expect("signed in");
    session.show_peer_history(GROUP_CORE, SectionShow::clear_stack(), MsgId::SHOW_AT_END);
    frame(&mut ctrl);
    search(&mut ctrl);
    let dialogs = ctrl.main_widget.dialogs_mut();
    assert_eq!(dialogs.search_state.in_peer, Some(GROUP_CORE));

    // From one person.
    let state = &mut dialogs.search_state;
    state.set_search_from(Some((USER_MIRA, "Mira".to_owned())));
    assert_eq!(state.build_request("").from, Some(USER_MIRA));
    frame(&mut ctrl);

    search(&mut ctrl);
    let dialogs = ctrl.main_widget.dialogs_mut();
    assert!(dialogs.search_active && dialogs.search_state.in_peer.is_none());
    assert_eq!(
        dialogs.search_state.build_request("").from,
        None,
        "the person is of the chat"
    );
}
