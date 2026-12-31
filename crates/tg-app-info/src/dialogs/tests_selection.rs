//! "Select chats", the menu of the archive and the question about the recent searches.

use egui::{Modifiers, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{FilterId, PeerId};
use tg_lang::tr;

use crate::dialogs::backend::{DialogListQuery, DialogsBackend};
use crate::dialogs::inner::{ArchiveRequest, archive_menu_rows, run_archive_action};
use crate::dialogs::mock::MockDialogsStore;
use crate::dialogs::selection::{SelectionOperation, SelectionQuestion};
use crate::dialogs::widget::{DialogsPanel, DialogsPanelAction, DialogsQuestion, DialogsShortcut};

const ALL: DialogListQuery = DialogListQuery::Filter(FilterId::ALL);
const SAM: PeerId = PeerId::from_user(1003);
const MIRA: PeerId = PeerId::from_user(1002);
const NOBODY: PeerId = PeerId::from_user(1);

struct Column {
    panel: DialogsPanel,
    backend: MockDialogsStore,
    actions: Vec<DialogsPanelAction>,
}

type List = Harness<'static, Column>;

fn list(width: f32) -> List {
    list_of(Vec2::new(width, 900.0))
}

fn list_of(size: Vec2) -> List {
    let column = Column {
        panel: DialogsPanel::new(),
        backend: MockDialogsStore::default(),
        actions: Vec::new(),
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            tg_ui::fonts::register_tdesktop_fonts(ctx);
            tg_ui::over::install(ctx);
        })
        .build_ui_state(
            |ui, column: &mut Column| {
                let action = column.panel.show_column(
                    ui,
                    &mut column.backend,
                    NOBODY,
                    false,
                    false,
                    true,
                    true,
                    &Palette::day(),
                    &EnglishStrings,
                );
                column.actions.extend(action);
            },
            column,
        );
    h.run_steps(3);
    h
}

/// The middle of the row of `peer`.
fn row(h: &List, peer: PeerId) -> Pos2 {
    let title = h.state().backend.dialog_by_peer(peer).expect("chat").title;
    // The row alone, or with its unread messages.
    let more = format!("{title} (");
    let fits = |label: &str| label == title || label.starts_with(&more);
    let nodes = h.query_all_by(|node| {
        let label = node.label().unwrap_or_default();
        node.role() == egui::accesskit::Role::Button && fits(&label)
    });
    nodes
        .map(|node| node.rect())
        .max_by(|a, b| a.width().total_cmp(&b.width()))
        .expect("row")
        .center()
}

fn press(h: &mut List, at: Pos2, button: egui::PointerButton, modifiers: Modifiers) {
    h.hover_at(at);
    h.run_steps(1);
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.run_steps(1);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers,
        });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(20);
}

fn click(h: &mut List, peer: PeerId) {
    let at = row(h, peer);
    press(h, at, egui::PointerButton::Primary, Modifiers::NONE);
}

fn menu(h: &mut List, peer: PeerId) {
    let at = row(h, peer);
    press(h, at, egui::PointerButton::Secondary, Modifiers::NONE);
}

fn choose(h: &mut List, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(20);
}

fn chosen(h: &List) -> usize {
    h.state().panel.inner.selection.count()
}

fn select(h: &mut List, peers: &[PeerId]) {
    menu(h, peers[0]);
    choose(h, &tr::lng_dialogs_select());
    for &peer in &peers[1..] {
        click(h, peer);
    }
    assert_eq!(chosen(h), peers.len());
}

#[test]
fn a_click_chooses_more_chats_and_opens_none() {
    let mut h = list(420.0);
    select(&mut h, &[SAM, MIRA]);
    assert!(h.state().actions.is_empty(), "{:?}", h.state().actions);
    h.get_by_label(&tr::lng_dialogs_selected(2));
    click(&mut h, MIRA);
    assert_eq!(chosen(&h), 1);
    choose(&mut h, &tr::lng_cancel());
    assert_eq!(chosen(&h), 0);
    assert!(
        h.query_by_label(&tr::lng_cancel()).is_none(),
        "the bar is gone"
    );
    click(&mut h, SAM);
    assert_eq!(h.state().actions, [DialogsPanelAction::SelectPeer(SAM)]);
}

#[test]
fn shift_begins_and_ends_a_range_and_escape_takes_it_back() {
    let mut h = list(420.0);
    let rows = h.state().backend.dialog_slice(ALL, 0, 6).entries;
    let shift = Modifiers::SHIFT;
    for place in [1, 4] {
        let at = row(&h, rows[place].peer_id);
        press(&mut h, at, egui::PointerButton::Primary, shift);
    }
    assert_eq!(chosen(&h), 4);
    assert!(h.state().actions.is_empty());
    let column = h.state_mut();
    let key = DialogsShortcut::Escape;
    column
        .panel
        .apply_shortcut(key, &mut column.backend, NOBODY);
    assert_eq!(chosen(&h), 0);
}

#[test]
fn a_press_that_moves_chooses_all_rows_under_it() {
    let mut h = list(420.0);
    let rows = h.state().backend.dialog_slice(ALL, 0, 6).entries;
    select(&mut h, &[rows[5].peer_id]);
    let (from, till) = (row(&h, rows[1].peer_id), row(&h, rows[3].peer_id));
    h.drag_at(from);
    h.run_steps(1);
    for part in [0.3, 0.6, 1.0] {
        h.hover_at(from.lerp(till, part));
        h.run_steps(2);
    }
    assert_eq!(chosen(&h), 4);
    h.hover_at(from.lerp(till, 0.5));
    h.run_steps(2);
    assert_eq!(chosen(&h), 3, "back by one row");
    h.drop_at(from.lerp(till, 0.5));
    h.run_steps(3);
    assert_eq!(chosen(&h), 3);
    assert!(h.state().actions.is_empty());
}

/// `visibleTopBottomUpdated`: the row of the press is out of the list by then.
#[test]
fn the_wheel_chooses_more_rows_while_the_button_is_down() {
    let mut h = list_of(Vec2::new(420.0, 330.0));
    let rows = h.state().backend.dialog_slice(ALL, 0, 20).entries;
    let (from, next) = (row(&h, rows[0].peer_id), row(&h, rows[1].peer_id));
    select(&mut h, &[rows[2].peer_id]);
    press(&mut h, from, egui::PointerButton::Primary, Modifiers::NONE);
    press(&mut h, from, egui::PointerButton::Primary, Modifiers::NONE);
    h.drag_at(from);
    h.run_steps(1);
    h.hover_at(next);
    h.run_steps(2);
    assert_eq!(chosen(&h), 3);
    for _ in 0..40 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -60.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        });
        h.run_steps(2);
    }
    let after = chosen(&h);
    assert!(after > 5, "{after} are chosen");
    h.drop_at(next);
    h.run_steps(3);
    assert_eq!(chosen(&h), after);
    assert!(h.state().panel.inner.scroll_offset_y() > 0.0);
}

#[test]
fn the_buttons_of_the_bar_do_it_for_all_chosen_chats() {
    let state = |h: &List, peer| h.state().backend.dialog_by_peer(peer).expect("chat");
    let mut h = list(420.0);
    let unread = |h: &List| [SAM, MIRA].map(|peer| state(h, peer).badges.unread);
    assert!(unread(&h).contains(&true));
    select(&mut h, &[SAM, MIRA]);
    choose(&mut h, &tr::lng_context_mark_read());
    assert_eq!(unread(&h), [false, false]);
    assert_eq!(chosen(&h), 0);
    select(&mut h, &[SAM, MIRA]);
    choose(&mut h, &tr::lng_context_mark_unread());
    assert_eq!(unread(&h), [true, true]);

    let muted = |h: &List| [SAM, MIRA].map(|peer| state(h, peer).muted);
    select(&mut h, &[SAM, MIRA]);
    choose(&mut h, &tr::lng_mute_menu_mute());
    assert_eq!(muted(&h), [true, true]);

    // The order of the list stays among those that were pinned.
    let order = |h: &List| -> Vec<PeerId> {
        let slice = h.state().backend.dialog_slice(ALL, 0, 20);
        let pinned = slice.entries.iter().take(slice.pinned_count);
        pinned
            .map(|row| row.peer_id)
            .filter(|p| [SAM, MIRA].contains(p))
            .collect()
    };
    let rows = h.state().backend.dialog_slice(ALL, 0, 20).entries;
    let place = |peer| rows.iter().position(|row| row.peer_id == peer);
    let mut both = [SAM, MIRA];
    both.sort_by_key(|&peer| place(peer));
    let free: Vec<PeerId> = both
        .into_iter()
        .filter(|p| !order(&h).contains(p))
        .collect();
    if !free.is_empty() {
        select(&mut h, &[SAM, MIRA]);
        choose(&mut h, &tr::lng_context_pin_to_top());
        assert_eq!(order(&h).len(), 2);
    }
    select(&mut h, &[SAM, MIRA]);
    choose(&mut h, &tr::lng_context_unpin_from_top());
    assert!(order(&h).is_empty());

    select(&mut h, &[SAM, MIRA]);
    choose(&mut h, &tr::lng_archived_add());
    assert!(state(&h, SAM).archived && state(&h, MIRA).archived);
    let actions = h.state().actions.clone();
    let [DialogsPanelAction::Archived(chats)] = &actions[..] else {
        panic!("{actions:?}");
    };
    assert_eq!(chats.chats.len(), 2);
}

/// The buttons that have no room are in the menu.
#[test]
fn a_right_click_opens_the_menu_of_the_chosen_chats() {
    let mut h = list(220.0);
    select(&mut h, &[SAM, MIRA]);
    let pin = [
        tr::lng_context_pin_to_top(),
        tr::lng_context_unpin_from_top(),
    ];
    let has_pin = |h: &List| pin.iter().any(|label| h.query_by_label(label).is_some());
    assert!(!has_pin(&h), "no room");
    menu(&mut h, SAM);
    assert!(has_pin(&h));
    h.get_by_label(&tr::lng_dialogs_block());
    choose(&mut h, &tr::lng_context_delete_selected());
    let asked = h.state().actions.clone();
    let [DialogsPanelAction::Ask(DialogsQuestion::Chats(question))] = &asked[..] else {
        panic!("{asked:?}");
    };
    assert_eq!(question.operation, SelectionOperation::Delete);
    assert_eq!(question.text, tr::lng_dialogs_delete_sure(2));
    assert_eq!(question.revoke, Some(false));
    assert_eq!(question.stop_bots, None);
    assert_eq!(chosen(&h), 2, "until the answer");

    let mut question = question.clone();
    question.revoke = Some(true);
    question.chats.sort_by_key(|peer| peer.bare());
    let backend = &mut h.state_mut().backend;
    agree(&question, backend).expect("deleted");
    assert_eq!(backend.asked, ["delete 1002 true", "delete 1003 true"]);
    h.run_steps(3);
    assert_eq!(chosen(&h), 0, "they are not in the list any more");
}

/// Does what was asked about, as the window does it.
fn agree(question: &SelectionQuestion, backend: &mut MockDialogsStore) -> Result<(), String> {
    match question.removal(&*backend) {
        Some(removal) => removal.now(backend),
        None => question.block(backend),
    }
}

/// One chat has the boxes of its own menu.
#[test]
fn one_chosen_chat_is_asked_about_in_its_own_box() {
    let mut h = list(420.0);
    for (label, action) in [
        (
            tr::lng_context_delete_selected(),
            DialogsPanelAction::ConfirmDelete {
                peer_id: SAM,
                just_clear: false,
            },
        ),
        (
            tr::lng_profile_clear_history(),
            DialogsPanelAction::ConfirmDelete {
                peer_id: SAM,
                just_clear: true,
            },
        ),
        (
            tr::lng_profile_block_user(),
            DialogsPanelAction::ToggleBlock(SAM),
        ),
    ] {
        select(&mut h, &[SAM]);
        menu(&mut h, SAM);
        choose(&mut h, &label);
        assert_eq!(h.state_mut().actions.split_off(0), [action]);
        assert_eq!(chosen(&h), 0);
    }
}

#[test]
fn the_stop_of_bots_and_the_blocking_reach_the_server() {
    let mut backend = MockDialogsStore::default();
    let rows = backend.dialog_slice(ALL, 0, usize::MAX).entries;
    let bot = rows
        .iter()
        .find(|row| row.kind == crate::dialogs::backend::DialogPeerKind::Bot);
    let bot = bot.expect("bot").peer_id;
    let ask = |operation, stop_bots| SelectionQuestion {
        operation,
        chats: vec![bot, SAM],
        text: String::new(),
        revoke: None,
        stop_bots,
    };
    let block = ask(SelectionOperation::Block, None);
    agree(&block, &mut backend).expect("blocked");
    let clear = ask(SelectionOperation::Clear, None);
    agree(&clear, &mut backend).expect("cleared");
    let delete = ask(SelectionOperation::Delete, Some(true));
    agree(&delete, &mut backend).expect("deleted");
    let bot = bot.bare();
    let expected = [
        format!("block {bot}"),
        "block 1003".to_owned(),
        format!("clear {bot} false"),
        "clear 1003 false".to_owned(),
        format!("block {bot}"),
        format!("delete {bot} false"),
        "delete 1003 false".to_owned(),
    ];
    assert_eq!(backend.asked, expected);
}

#[test]
fn the_archive_moves_to_the_main_menu_and_back() {
    let mut h = list(420.0);
    let archive = tr::lng_archived_name();
    let is_shown = |h: &List| h.query_by_label_contains(&archive).is_some();
    assert!(is_shown(&h));
    let at = h.get_by_label_contains(&archive).rect().center();
    press(&mut h, at, egui::PointerButton::Secondary, Modifiers::NONE);
    choose(&mut h, &tr::lng_context_archive_to_menu());
    assert!(!is_shown(&h));
    let info = tr::lng_context_archive_to_menu_info();
    assert_eq!(h.state().actions, [DialogsPanelAction::Toast(info)]);

    // Its menu in the main menu brings it back.
    let backend = &mut h.state_mut().backend;
    let rows = archive_menu_rows(backend);
    let labels: Vec<_> = rows.iter().filter_map(|row| row.label()).collect();
    assert!(!labels.contains(&tr::lng_context_archive_collapse().as_str()));
    let back = tr::lng_context_archive_to_list();
    let row = rows.iter().find(|row| row.label() == Some(&back));
    let id = row.and_then(|row| row.id()).expect("row");
    assert_eq!(run_archive_action(id, backend), None);
    h.run_steps(3);
    assert!(is_shown(&h));
}

#[test]
fn the_boxes_of_the_archive_are_asked_for() {
    let mut h = list(420.0);
    let archive = tr::lng_archived_name();
    for (label, request) in [
        (tr::lng_context_archive_settings(), ArchiveRequest::Settings),
        (
            tr::lng_context_archive_how_does_it_work(),
            ArchiveRequest::Hint,
        ),
    ] {
        let at = h.get_by_label_contains(&archive).rect().center();
        press(&mut h, at, egui::PointerButton::Secondary, Modifiers::NONE);
        choose(&mut h, &label);
        let ask = DialogsPanelAction::Ask(DialogsQuestion::Archive(request));
        assert_eq!(h.state_mut().actions.split_off(0), [ask]);
    }
}

#[test]
fn the_recent_searches_are_not_cleared_without_a_question() {
    let mut h = list(420.0);
    h.state_mut().panel.search_active = true;
    h.run_steps(3);
    let clear = tr::lng_recent_clear();
    let title = h.get_by_label(&clear);
    title.click();
    h.run_steps(3);
    let ask = DialogsPanelAction::Ask(DialogsQuestion::ClearRecent);
    assert_eq!(h.state().actions, [ask]);
    assert!(!h.state().backend.recent_search_peers().is_empty());
}
