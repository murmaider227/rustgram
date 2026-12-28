//! Calls and a slow server: the windows go on, a click is asked once, and an answer that comes
//! after the call was left does nothing to the next one.

use egui::{Pos2, Rect, Vec2};
use tg_app_core::info::later::Loading;
use tg_app_core::stand_in::types::PeerId;
use tg_app_core::user_error;

use super::group_panel::GroupInviteDialog;
use crate::calls::AppCallsHost;
use crate::calls::group_settings::GroupRtmpDialog;
use crate::calls::mock::{MockCallsBackend, MockCallsServer};

const GROUP: PeerId = MockCallsBackend::PEER_CORE_SYNC;
const ME: PeerId = MockCallsBackend::PEER_SELF;
const NO_ANSWER: &str = "request timed out after 10s";

fn slow() -> (AppCallsHost, MockCallsServer) {
    let backend = MockCallsBackend::new();
    let server = backend.server.clone();
    server.hold();
    (AppCallsHost::with_backend(Box::new(backend), false), server)
}

fn frame(host: &mut AppCallsHost) {
    let ctx = egui::Context::default();
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| host.update_and_render(ui));
    out.textures_delta.clear();
}

fn answer(host: &mut AppCallsHost, server: &MockCallsServer) {
    assert!(
        server.answer_next(host.backend_mut()),
        "something was asked"
    );
    frame(host);
}

fn note(host: &AppCallsHost) -> Option<&str> {
    host.last_toast.as_ref().map(|(text, _)| text.as_str())
}

#[test]
fn joining_waits_for_the_answer_without_holding_up_the_window() {
    let (mut host, server) = slow();
    host.handle_join_call_deep_link(Some(GROUP), None);
    frame(&mut host);
    assert!(!host.join_as_box.open && host.backend().active_group_call().is_none());
    assert!(note(&host).is_some(), "it says that it connects");
    // The last click counts.
    host.handle_join_call_deep_link(Some(GROUP), None);
    assert_eq!(server.waiting(), 2);
    answer(&mut host, &server);
    assert!(!host.join_as_box.open);
    answer(&mut host, &server);
    assert!(host.join_as_box.open || host.backend().active_group_call().is_some());
}

#[test]
fn nobody_joins_in_another_account_or_behind_the_lock() {
    let (mut host, server) = slow();
    host.handle_join_call_deep_link(Some(GROUP), None);
    server.set_account(2);
    answer(&mut host, &server);
    assert!(!host.join_as_box.open && host.backend().active_group_call().is_none());

    let (mut host, server) = slow();
    host.handle_join_call_deep_link(Some(GROUP), None);
    host.set_passcode_locked(true);
    answer(&mut host, &server);
    host.set_passcode_locked(false);
    frame(&mut host);
    assert!(!host.join_as_box.open && host.backend().active_group_call().is_none());
}

fn invite(host: &mut AppCallsHost, people: &[PeerId]) {
    let people = people.to_vec();
    let dialog: &mut GroupInviteDialog = &mut host.group_panel.invite_dialog;
    dialog.open();
    dialog.selected_peers.clone_from(&people);
    let asks: &mut Loading<_> = &mut dialog.inviting;
    asks.ask_calls(host.backend.as_mut(), move |backend| {
        let invited = backend.invite_to_group_call(&people);
        (GROUP, invited.map(|invited| invited.len()))
    });
}

#[test]
fn an_invitation_that_failed_keeps_the_people_who_were_chosen() {
    let (mut host, server) = slow();
    host.backend_mut().join_group_call(GROUP, ME, 0);
    host.group_panel.visible = true;
    let people = [MockCallsBackend::PEER_QA_BOT];
    invite(&mut host, &people);
    // A second click asks nothing.
    let dialog = &mut host.group_panel.invite_dialog;
    dialog
        .inviting
        .ask_calls(host.backend.as_mut(), |_| (GROUP, Ok(0)));
    assert_eq!(server.waiting(), 1);
    server.refuse_with(Some(NO_ANSWER));
    answer(&mut host, &server);
    let dialog = &host.group_panel.invite_dialog;
    assert!(dialog.open);
    assert_eq!(dialog.selected_peers, people);
    assert_eq!(dialog.error, Some(user_error::no_answer_text()));

    // Closed before the answer: it is told all the same.
    invite(&mut host, &people);
    host.group_panel.invite_dialog.open = false;
    answer(&mut host, &server);
    assert_eq!(note(&host), Some(user_error::no_answer_text().as_str()));
}

#[test]
fn a_list_of_calls_that_was_not_cleared_is_told_in_plain_words() {
    let (mut host, server) = slow();
    let clear = |host: &mut AppCallsHost| {
        host.clearing.ask_calls(host.backend.as_mut(), |backend| {
            backend.delete_phone_call_history(true)
        });
    };
    clear(&mut host);
    clear(&mut host);
    assert_eq!(server.waiting(), 1, "asked once");
    server.refuse_with(Some(NO_ANSWER));
    answer(&mut host, &server);
    assert_eq!(note(&host), Some(user_error::no_answer_text().as_str()));
    assert!(!host.backend().recent_calls().is_empty());
}

/// The key of a stream belongs to the chat that asked for it.
#[test]
fn the_key_of_one_chat_is_not_shown_in_another() {
    let mut backend = MockCallsBackend::new();
    let server = backend.server.clone();
    let mut dialog = GroupRtmpDialog::default();
    dialog.open_for(GROUP, &mut backend);
    assert!(dialog.info.is_some());
    server.hold();
    let other = MockCallsBackend::PEER_DESIGN_STUDIO;
    dialog.open_for(other, &mut backend);
    assert!(dialog.info.is_none(), "not known yet");
    server.refuse_with(Some(NO_ANSWER));
    assert!(server.answer_next(&mut backend));
    dialog.settle(&backend);
    assert!(dialog.info.is_none());
    assert_eq!(dialog.error, Some(user_error::no_answer_text()));
}

/// The answer to an earlier click does not leave the call that was begun meanwhile.
#[test]
fn a_late_answer_does_not_pull_anyone_out_of_another_call() {
    let person = MockCallsBackend::PEER_DESIGN_STUDIO;
    let (mut host, server) = slow();
    host.handle_join_call_deep_link(Some(GROUP), None);
    host.start_outgoing_call(person, false);
    answer(&mut host, &server);
    assert!(!host.join_as_box.open && host.backend().active_group_call().is_none());
    assert!(host.backend().active_call().is_some());

    // A call that began without a click here, as one that was accepted.
    let (mut host, server) = slow();
    host.handle_join_call_deep_link(Some(GROUP), None);
    host.backend_mut().start_outgoing_call(person, false, 0);
    answer(&mut host, &server);
    assert!(!host.join_as_box.open && host.backend().active_group_call().is_none());
    assert!(host.backend().active_call().is_some());
}

/// Exports the link of the open call as the button does; `then` happens before the answer.
fn export(host: &mut AppCallsHost, server: &MockCallsServer, then: impl Fn(&mut AppCallsHost)) {
    host.group_panel.visible = true;
    host.group_panel.settings_dialog.open();
    let speaker = host.group_panel.settings_dialog.share_speaker_link;
    host.group_panel
        .settings_dialog
        .ask_for_link(host.backend.as_mut(), GROUP, speaker);
    then(host);
    answer(host, server);
}

#[test]
fn a_link_that_is_not_wanted_any_more_is_not_taken() {
    let in_call = || {
        let (mut host, server) = slow();
        host.backend_mut().join_group_call(GROUP, ME, 0);
        (host, server)
    };
    let (mut host, server) = in_call();
    export(&mut host, &server, |_| ());
    let link = host.group_panel.settings_dialog.exported_link.clone();
    assert!(link.is_some());
    // The next call is another one.
    host.group_panel.settings_dialog.open();
    assert_eq!(host.group_panel.settings_dialog.exported_link, None);

    // The box of the speakers was unticked, or the window closed.
    let (mut host, server) = in_call();
    export(&mut host, &server, |host| {
        host.group_panel.settings_dialog.share_speaker_link = false;
    });
    let dialog = &host.group_panel.settings_dialog;
    assert!(dialog.exported_link.is_none() && dialog.copied_feedback.is_none());
    let (mut host, server) = in_call();
    export(&mut host, &server, |host| {
        host.group_panel.settings_dialog.open = false;
    });
    let dialog = &host.group_panel.settings_dialog;
    assert!(dialog.exported_link.is_none() && dialog.copied_feedback.is_none());
}
