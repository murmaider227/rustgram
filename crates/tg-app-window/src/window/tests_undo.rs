//! The note with "Undo" after chats were deleted, cleared or archived.

use std::time::Duration;

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::clock;
use tg_app_core::dialogs::backend::{DialogListQuery, DialogsBackend, SpecialRowKind};
use tg_app_core::dialogs::removal::{ArchivedChats, ChatToRemove, ChatsRemoval};
use tg_app_core::stand_in::types::{FilterId, PeerId};
use tg_lang::tr;
use tg_ui::theme::DayPalette;

use super::undo_toast::{Places, UndoToast};
use crate::mock_session::MockSession;

const MAIN: DialogListQuery = DialogListQuery::Filter(FilterId::ALL);

struct Shown {
    toast: UndoToast,
    session: MockSession,
    active: PeerId,
    back: Vec<PeerId>,
}

fn window(size: Vec2) -> Harness<'static, Shown> {
    clock::init_test_clock();
    let state = Shown {
        toast: UndoToast::default(),
        session: MockSession::new(true),
        active: PeerId::ZERO,
        back: Vec::new(),
    };
    Harness::builder()
        .with_size(size)
        .with_accessibility_check(false)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, state: &mut Shown| {
                let body = ui.max_rect();
                let (list, chat) = body.split_left_right_at_fraction(0.4);
                let places = Places {
                    body,
                    list: (body.width() > 700.0).then_some(list),
                    chat: Some(chat),
                    layer: false,
                    active: state.active,
                };
                let colors = DayPalette::new();
                let session = &mut state.session;
                let back = state.toast.show(ui.ctx(), places, session, &colors);
                state.back.extend(back);
            },
            state,
        )
}

/// Two chats, a pinned one first.
fn chats(session: &MockSession) -> Vec<PeerId> {
    let rows = session.dialog_slice(MAIN, 0, usize::MAX).entries;
    let mut rows: Vec<_> = rows
        .iter()
        .filter(|row| row.special == SpecialRowKind::None)
        .collect();
    rows.sort_by_key(|row| !row.pinned);
    rows.iter().map(|row| row.peer_id).take(2).collect()
}

fn list(session: &MockSession) -> Vec<(PeerId, bool, String)> {
    let rows = session.dialog_slice(MAIN, 0, usize::MAX).entries;
    let rows = rows.into_iter();
    rows.map(|row| (row.peer_id, row.pinned, row.last_message))
        .collect()
}

fn remove(h: &mut Harness<'static, Shown>, just_clear: bool, count: usize) {
    let state = h.state_mut();
    let chats = chats(&state.session).into_iter().take(count);
    let chats = chats.map(|peer_id| ChatToRemove {
        peer_id,
        revoke: false,
        stop_bot: false,
        remove_from_folders: false,
    });
    let removal = ChatsRemoval {
        chats: chats.collect(),
        just_clear,
    };
    let session = &mut state.session;
    let removed = state.toast.remove(removal, state.active, session);
    removed.expect("removed");
    wait(h, Duration::from_millis(400));
}

fn wait(h: &mut Harness<'static, Shown>, time: Duration) {
    h.run_steps(2);
    clock::advance_test_now(time);
    h.run_steps(2);
}

#[test]
fn undo_brings_back_deleted_and_cleared_chats() {
    for size in [Vec2::new(1000.0, 600.0), Vec2::new(380.0, 600.0)] {
        for (just_clear, count, text) in [
            (false, 2, tr::lng_undo_chats_deleted(2)),
            (true, 1, tr::lng_undo_history_cleared()),
            (true, 2, tr::lng_undo_histories_cleared(2)),
        ] {
            let mut h = window(size);
            let before = list(&h.state().session);
            remove(&mut h, just_clear, count);
            assert_ne!(list(&h.state().session), before);
            assert_eq!(h.state().toast.text(), Some(text.as_str()));
            h.get_by_label(&tr::lng_undo_action()).click();
            wait(&mut h, Duration::from_secs(1));
            assert_eq!(list(&h.state().session), before, "{text}");
            assert_eq!(h.state().back.len(), count);
            assert_eq!(h.state().toast.text(), None);
            assert!(h.query_by_label(&tr::lng_undo_action()).is_none());
        }
    }
}

#[test]
fn the_note_goes_after_five_seconds() {
    let mut h = window(Vec2::new(1000.0, 600.0));
    remove(&mut h, false, 1);
    wait(&mut h, Duration::from_millis(4_400));
    assert!(h.query_by_label(&tr::lng_undo_action()).is_some());
    wait(&mut h, Duration::from_millis(300));
    assert_eq!(h.state().toast.text(), None);
    wait(&mut h, Duration::from_millis(300));
    assert!(h.query_by_label(&tr::lng_undo_action()).is_none());
    assert!(h.state().back.is_empty());
}

#[test]
fn ctrl_z_is_an_undo_when_nobody_writes() {
    let mut h = window(Vec2::new(1000.0, 600.0));
    let before = list(&h.state().session);
    remove(&mut h, false, 1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    wait(&mut h, Duration::from_secs(1));
    assert_eq!(list(&h.state().session), before);
}

#[test]
fn archived_chats_come_back_to_their_pins() {
    let mut h = window(Vec2::new(1000.0, 600.0));
    let before = list(&h.state().session);
    let state = h.state_mut();
    let both = chats(&state.session);
    let archived = ArchivedChats::archive(&mut state.session, &both).expect("archived");
    let session = &mut state.session;
    state.toast.archived(archived, state.active, session);
    wait(&mut h, Duration::from_millis(400));
    assert_eq!(list(&h.state().session).len(), before.len() - 2);
    let text = tr::lng_undo_archived_many(2);
    assert_eq!(h.state().toast.text(), Some(text.as_str()));
    h.get_by_label(&tr::lng_undo_action()).click();
    wait(&mut h, Duration::from_secs(1));
    assert_eq!(list(&h.state().session), before);
}

/// The note of a cleared chat lies over that chat, and goes with it.
#[test]
fn another_chat_takes_the_note_of_a_cleared_one_away() {
    let mut h = window(Vec2::new(1000.0, 600.0));
    let first = chats(&h.state().session)[0];
    h.state_mut().active = first;
    remove(&mut h, true, 1);
    let undo = h.get_by_label(&tr::lng_undo_action()).rect();
    assert!(undo.left() > 400.0, "{undo}");
    h.state_mut().active = PeerId::ZERO;
    wait(&mut h, Duration::from_secs(1));
    assert_eq!(h.state().toast.text(), None);
}
