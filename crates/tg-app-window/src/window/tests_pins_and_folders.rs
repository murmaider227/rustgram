//! The box for too many pinned chats and "Create new folder" of the chat list, in a whole window.

use egui::{Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::dialogs::backend::{DialogItem, DialogListQuery, SpecialRowKind};
use tg_app_core::stand_in::types::FilterId;
use tg_lang::tr;

use super::*;
use crate::mock_session::MockSession;

const MAIN: DialogListQuery = DialogListQuery::Filter(FilterId::ALL);

type Window = Harness<'static, WindowController>;

fn window() -> Window {
    let settings = std::env::temp_dir().join("rustgram_pins_and_folders_test.json");
    let ctrl =
        WindowController::with_session(MockSession::new(true), ShellSettings::default(), settings);
    let mut h = Harness::builder()
        .with_size(Vec2::new(1100.0, 900.0))
        .with_accessibility_check(false)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(|ui, ctrl: &mut WindowController| ctrl.show(ui), ctrl);
    h.run_steps(5);
    h
}

/// The chats of the list that are not pinned.
fn chats(h: &Window) -> Vec<DialogItem> {
    let rows = h.state().session_backend.dialog_slice(MAIN, 0, 20).entries;
    let rows = rows.into_iter();
    rows.filter(|row| !row.pinned && row.special == SpecialRowKind::None)
        .collect()
}

fn row(h: &Window, item: &DialogItem) -> Pos2 {
    let more = format!("{} (", item.title);
    let rows = h.query_all_by(|node| {
        let label = node.label().unwrap_or_default();
        label == item.title || label.starts_with(&more)
    });
    let mut rows = rows.map(|node| node.rect());
    let is_row = |rect: &egui::Rect| rect.left() < 400.0 && rect.height() > 50.0;
    rows.rfind(is_row).expect("row").center()
}

fn press(h: &mut Window, at: Pos2, button: egui::PointerButton) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(1);
    }
    h.run_steps(20);
}

fn choose(h: &mut Window, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(20);
}

fn select(h: &mut Window, count: usize) -> Vec<DialogItem> {
    let chats: Vec<DialogItem> = chats(h).into_iter().take(count).collect();
    let at = row(h, &chats[0]);
    press(h, at, egui::PointerButton::Secondary);
    choose(h, &tr::lng_dialogs_select());
    for chat in &chats[1..] {
        let at = row(h, chat);
        press(h, at, egui::PointerButton::Primary);
    }
    chats
}

#[test]
fn more_chats_than_can_be_pinned_are_not_and_the_box_says_why() {
    let mut h = window();
    let before = h.state().session_backend.pinned_chats();
    let chosen = select(&mut h, 6 - before.len());
    assert!(chosen.len() > 1);
    choose(&mut h, &tr::lng_context_pin_to_top());
    assert_eq!(h.state().session_backend.pinned_chats(), before);
    h.get_by_label(&tr::lng_filter_pin_limit_title());
    h.get_by_label(&tr::lng_limits_increase());
    // Another "Cancel" is in the bar of the chosen chats.
    let cancel = tr::lng_cancel();
    let buttons = h.query_all_by_label(&cancel);
    let of_box = buttons.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    of_box.expect("button").click();
    h.run_steps(20);
    let title = tr::lng_filter_pin_limit_title();
    assert!(h.query_by_label(&title).is_none());
}

#[test]
fn a_new_folder_has_the_chosen_chats() {
    let mut h = window();
    let folders = |h: &Window| h.state().session_backend.chat_folders();
    let before = folders(&h).len();
    let chosen = select(&mut h, 2);
    let at = row(&h, &chosen[0]);
    press(&mut h, at, egui::PointerButton::Secondary);
    choose(&mut h, &tr::lng_filters_title());
    choose(&mut h, &tr::lng_filters_create());
    h.get_by_label(&tr::lng_filters_new());
    h.event(egui::Event::Text("Two chats".to_owned()));
    h.run_steps(2);
    choose(&mut h, &tr::lng_filters_create_button());
    let now = folders(&h);
    assert_eq!(now.len(), before + 1);
    let new = now.iter().find(|folder| folder.title == "Two chats");
    let new = new.expect("the folder").id;
    let list = DialogListQuery::Filter(new);
    let rows = h.state().session_backend.dialog_slice(list, 0, 20).entries;
    let mut now: Vec<_> = rows.iter().map(|row| row.peer_id).collect();
    let mut all: Vec<_> = chosen.iter().map(|chat| chat.peer_id).collect();
    now.sort_unstable_by_key(|peer| peer.0);
    all.sort_unstable_by_key(|peer| peer.0);
    assert_eq!(now, all);
    assert!(h.query_by_label(&tr::lng_filters_new()).is_none());
}
