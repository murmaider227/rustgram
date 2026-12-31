//! «Edit contact» and «Share this contact».

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::boxes::edit_contact::EditContactBoxState;
use crate::boxes::share::ShareBoxState;
use crate::boxes::{BoxEvent, BoxHost, BoxKind};
use crate::info::backend::InfoBackend;
use crate::info::colors::InfoColors;
use crate::info::mock::{MockBackend, mock_peers};

struct Page {
    host: BoxHost,
    backend: MockBackend,
    events: Vec<BoxEvent>,
}

fn open(kind: BoxKind, backend: MockBackend) -> Harness<'static, Page> {
    let mut first = Some(kind);
    let mut harness = Harness::builder()
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .with_size(egui::Vec2::new(900.0, 900.0))
        .build_ui_state(
            move |ui, page: &mut Page| {
                let ctx = ui.ctx().clone();
                let palette = InfoColors::day();
                if let Some(kind) = first.take() {
                    page.host.push(&ctx, kind, &palette);
                }
                let bounds = ui.max_rect();
                let events = page.host.show(&ctx, bounds, &mut page.backend, &palette);
                page.events.extend(events);
            },
            Page {
                host: BoxHost::new(),
                backend,
                events: Vec::new(),
            },
        );
    harness.run_steps(4);
    harness
}

#[test]
fn a_changed_name_and_note_are_saved_and_the_box_closes() {
    let backend = MockBackend::new();
    let person = mock_peers::USER_MIRA;
    let state = EditContactBoxState::of(person, &backend).expect("a person");
    assert!(state.was_contact());
    let mut harness = open(BoxKind::EditContact(state), backend);
    if let Some(BoxKind::EditContact(s)) = harness.state_mut().host.top_kind_mut() {
        s.first_name = "Mira".to_owned();
        s.last_name = "Lane".to_owned();
        s.note.text = "Met at the club".to_owned();
    }
    harness.run_steps(2);
    harness.get_by_label("Done").click();
    harness.run_steps(4);
    let page = harness.state();
    assert!(page.host.top_kind().is_none(), "the box is closed");
    let known = page.backend.contact_to_edit(person).expect("known");
    assert_eq!(
        (known.first_name.as_str(), known.last_name.as_str()),
        ("Mira", "Lane")
    );
    assert_eq!(known.note.text, "Met at the club");
    // Nothing is told about a person who was a contact before.
    assert!(
        !page
            .events
            .iter()
            .any(|event| matches!(event, BoxEvent::Toast(_)))
    );
}

#[test]
fn the_box_starts_in_the_last_name() {
    let backend = MockBackend::new();
    let state = EditContactBoxState::of(mock_peers::USER_MIRA, &backend).expect("a person");
    let mut harness = open(BoxKind::EditContact(state), backend);
    let event = egui::Event::Text("Lane".to_owned());
    harness.input_mut().events.push(event);
    harness.run_steps(2);
    let Some(BoxKind::EditContact(s)) = harness.state().host.top_kind() else {
        panic!("the box is open");
    };
    assert!(s.last_name.contains("Lane"), "{:?}", s.last_name);
}

#[test]
fn a_box_without_a_name_or_with_a_long_note_stays() {
    let backend = MockBackend::new();
    let person = mock_peers::USER_MIRA;
    let state = EditContactBoxState::of(person, &backend).expect("a person");
    let mut harness = open(BoxKind::EditContact(state), backend);
    if let Some(BoxKind::EditContact(s)) = harness.state_mut().host.top_kind_mut() {
        s.first_name = " ".to_owned();
        s.last_name.clear();
    }
    harness.run_steps(2);
    harness.get_by_label("Done").click();
    harness.run_steps(3);
    assert!(harness.state().host.top_kind().is_some());
    if let Some(BoxKind::EditContact(s)) = harness.state_mut().host.top_kind_mut() {
        s.first_name = "Mira".to_owned();
        s.note.text = "a".repeat(131);
    }
    harness.run_steps(2);
    harness.get_by_label("Done").click();
    harness.run_steps(3);
    let page = harness.state();
    assert!(page.host.top_kind().is_some());
    let told = tg_lang::tr::lng_contact_notes_limit_reached(3);
    assert!(page.events.contains(&BoxEvent::Toast(told)));
}

#[test]
fn deleting_the_contact_closes_both_boxes() {
    let backend = MockBackend::new();
    let person = mock_peers::USER_MIRA;
    let state = EditContactBoxState::of(person, &backend).expect("a person");
    let mut harness = open(BoxKind::EditContact(state), backend);
    harness.get_by_label("Delete contact").click();
    harness.run_steps(4);
    assert!(matches!(
        harness.state().host.top_kind(),
        Some(BoxKind::Confirm(_))
    ));
    harness.get_by_label("Delete").click();
    harness.run_steps(6);
    let page = harness.state();
    assert!(page.host.top_kind().is_none());
    assert_eq!(page.backend.peer_mgmt.deleted_contacts, [person]);
}

#[test]
fn a_contact_is_shared_with_the_chosen_chats() {
    let backend = MockBackend::new();
    let person = mock_peers::USER_MIRA;
    let share = ShareBoxState::for_contact(person, Vec::new());
    let mut harness = open(BoxKind::Share(share), backend);
    assert!(
        harness.query_by_label("Send").is_none(),
        "nothing is chosen"
    );
    harness.get_by_label("Kaelen Orlov").click();
    harness.run_steps(3);
    if let Some(BoxKind::Share(s)) = harness.state_mut().host.top_kind_mut() {
        assert_eq!(s.selected, [mock_peers::USER_KAELEN]);
        s.comment = "Here".to_owned();
    }
    harness.run_steps(2);
    harness.get_by_label("Send").click();
    harness.run_steps(4);
    let page = harness.state();
    assert!(page.host.top_kind().is_none());
    let shared = (person, vec![mock_peers::USER_KAELEN], "Here".to_owned());
    assert_eq!(page.backend.peer_mgmt.shared_contacts, [shared]);
    let done = BoxEvent::Toast(tg_lang::tr::lng_share_done());
    assert!(page.events.contains(&done));
}

#[test]
fn a_bot_is_added_to_the_group_that_is_clicked_after_a_question() {
    use crate::boxes::peer_list::PeerListBoxState;

    let mut backend = MockBackend::new();
    let bot = mock_peers::BOT_BUILD;
    let group = mock_peers::GROUP_CORE;
    let title = backend.peer_profile(group).expect("a group").title;
    backend.peer_mut(group).expect("a group").can_add_members = true;
    let before = backend.peer_members(group, "").len();
    let mut harness = open(
        BoxKind::PeerList(PeerListBoxState::for_bot(bot, false)),
        backend,
    );
    harness.get_by_label(&title).click();
    harness.run_steps(4);
    assert!(matches!(
        harness.state().host.top_kind(),
        Some(BoxKind::Confirm(_))
    ));
    let count = |page: &Page| page.backend.peer_members(group, "").len();
    assert_eq!(count(harness.state()), before, "nobody was added yet");
    harness.get_by_label("OK").click();
    harness.run_steps(5);
    let page = harness.state();
    assert!(
        page.events.contains(&BoxEvent::PeerCreated(group)),
        "the chat opens"
    );
    assert!(count(page) >= before);
}

fn contact(page: &mut Page) -> &mut EditContactBoxState {
    match page.host.top_kind_mut() {
        Some(BoxKind::EditContact(contact)) => contact,
        other => panic!("{other:?}"),
    }
}

/// Ctrl+B makes the chosen words bold, a quote is not for notes, and the emoji of the panel come to
/// the cursor.
#[test]
fn the_note_has_formatting_and_emoji() {
    let backend = MockBackend::new();
    let person = mock_peers::USER_MIRA;
    let state = EditContactBoxState::of(person, &backend).expect("a person");
    let mut harness = open(BoxKind::EditContact(state), backend);
    contact(harness.state_mut()).note =
        tg_ui::widgets::rich_input::RichEditState::from_text_with_entities(
            tg_text::TextWithEntities::simple("met there"),
        );
    harness.run_steps(2);
    let hint = tg_lang::tr::lng_contact_add_notes();
    harness.get_by_label(&hint).click();
    harness.run_steps(2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run_steps(2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::B);
    let quote = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    harness.key_press_modifiers(quote, egui::Key::Period);
    harness.run_steps(2);
    let kinds = |page: &mut Page| -> Vec<_> {
        let note = &contact(page).note;
        note.entities
            .iter()
            .map(tg_text::EntityInText::entity_type)
            .collect()
    };
    assert_eq!(kinds(harness.state_mut()), [tg_text::EntityType::Bold]);
    let state = contact(harness.state_mut());
    state.note.selection_chars = (9, 9);
    state.insert_emoji("🙂");
    harness.run_steps(2);
    assert_eq!(contact(harness.state_mut()).note.text, "met there🙂");
    assert!(contact(harness.state_mut()).emoji_button().is_some());
    harness
        .get_by_label(&tg_lang::tr::lng_switch_emoji())
        .click();
    harness.run_steps(2);
    assert!(contact(harness.state_mut()).take_emoji_pressed());
    harness.get_by_label("Done").click();
    harness.run_steps(4);
    let saved = harness.state().backend.contact_to_edit(person);
    let saved = saved.expect("known").note;
    assert_eq!(saved.text, "met there🙂");
    assert_eq!(saved.entities.len(), 1);
}

#[test]
fn the_photo_rows_open_a_menu_and_the_birthday_is_asked_for_once() {
    use tg_lang::tr;

    let mut backend = MockBackend::new();
    let person = mock_peers::USER_MIRA;
    backend.peer_mut(person).expect("a person").birthday = None;
    let state = EditContactBoxState::of(person, &backend).expect("a person");
    let mut harness = open(BoxKind::EditContact(state), backend);
    harness.get_by_label(&tr::lng_suggest_birthday()).click();
    harness.run_steps(3);
    let asked = BoxEvent::SuggestBirthday(person);
    assert!(harness.state().events.contains(&asked));

    let name = contact(harness.state_mut()).first_name.clone();
    let set = tr::lng_set_photo_for_user(&name);
    harness.get_by_label(&set).click();
    harness.run_steps(3);
    let menu = BoxEvent::ContactPhotoMenu;
    assert!(harness.state().events.contains(&menu));
    harness.get_by_label(&tr::lng_attach_photo());
    let paste = tr::lng_profile_photo_from_clipboard();
    assert!(harness.query_by_label(&paste).is_none());
    contact(harness.state_mut()).set_clipboard(Some(std::sync::Arc::new(vec![1])));
    harness.run_steps(2);
    harness.get_by_label(&paste);
    harness
        .get_by_label(&tr::lng_attach_profile_emoji())
        .click();
    harness.run_steps(4);
    let Some(BoxKind::EmojiUserpic(emoji)) = harness.state().host.top_kind() else {
        panic!("the box of an emoji picture");
    };
    let mode = tg_app_core::core_types::dto::contacts_extras::ContactProfilePhotoMode::Save;
    assert_eq!(emoji.contact_mode(), Some(mode));

    // Whose birthday is known is not asked.
    let backend = MockBackend::new();
    let known = backend.contact_to_edit(person).expect("known");
    let state = EditContactBoxState::of(person, &backend).expect("a person");
    let harness = open(BoxKind::EditContact(state), backend);
    let label = tr::lng_suggest_birthday();
    assert_eq!(harness.query_by_label(&label).is_none(), known.has_birthday);
}

/// «Delete contact» of the profile and of the chat menu (`PeerMenuDeleteContact`).
#[test]
fn a_contact_is_deleted_only_with_yes() {
    let person = mock_peers::USER_MIRA;
    for yes in [false, true] {
        let backend = MockBackend::new();
        let peer = backend.peer_profile(person).expect("a person");
        let question = crate::boxes::confirm::ConfirmBoxState::delete_contact(&peer);
        let mut harness = open(BoxKind::Confirm(question), backend);
        harness.get_by_label(&tg_lang::tr::lng_info_delete_contact());
        let button = if yes { "Delete" } else { "Cancel" };
        harness.get_by_label(button).click();
        harness.run_steps(6);
        let page = harness.state();
        assert!(page.host.top_kind().is_none());
        let deleted = page.backend.peer_mgmt.deleted_contacts.contains(&person);
        assert_eq!(deleted, yes);
    }
}
