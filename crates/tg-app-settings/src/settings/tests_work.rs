//! The settings and a slow server: a card stays until it is saved, a switch shows its new state at
//! once, a second click asks nothing, and the result is told also when the card is closed.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_lang::tr;

use super::backend::{
    ChatFolder, PrivacyKey, PrivacyOption, PrivacyRule, SettingsBackend, SettingsRead,
    UsernameStatus,
};
use super::blocked::{BlockedState, render_blocked_section};
use super::cloud_password::{
    CloudPasswordStep, CloudPasswordWizard, render_cloud_password_section,
};
use super::folders::{FoldersState, render_folders_section};
use super::information::{InfoEditor, InformationState, render_information_section};
use super::language::{LanguageState, render_language_section};
use super::mock::MockSettingsBackend;
use super::privacy::{PrivacyEditor, PrivacyState, render_privacy_section};
use super::strings;
use super::theme_bridge::LiveThemeColors;
use super::websites::{WebsitesState, render_websites_section};

const SIZE: Vec2 = Vec2::new(520.0, 2600.0);
const REFUSED: &str = "FROZEN_METHOD_INVALID";

/// What a person reads instead of it.
fn refused() -> String {
    tg_app_core::user_error::server_refusal(REFUSED)
}

type Draw<S> =
    fn(&mut egui::Ui, &mut S, &mut MockSettingsBackend, &LiveThemeColors) -> Option<String>;

struct Page<S> {
    state: S,
    backend: MockSettingsBackend,
    notes: Vec<String>,
}

fn page<S: 'static>(
    state: S,
    backend: MockSettingsBackend,
    draw: Draw<S>,
) -> Harness<'static, Page<S>> {
    let colors = LiveThemeColors::default();
    let mut h = Harness::builder()
        .with_size(SIZE)
        .with_accessibility_check(false)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            move |ui, page: &mut Page<S>| {
                let note = draw(ui, &mut page.state, &mut page.backend, &colors);
                page.notes.extend(note);
            },
            Page {
                state,
                backend,
                notes: Vec::new(),
            },
        );
    h.run_steps(3);
    h
}

fn slow() -> MockSettingsBackend {
    let mut backend = MockSettingsBackend::new();
    backend.server.hold();
    backend
}

fn information(
    editor: InfoEditor,
    backend: MockSettingsBackend,
) -> Harness<'static, Page<InformationState>> {
    let mut state = InformationState::default();
    state.editor = editor;
    page(state, backend, |ui, state, backend, colors| {
        render_information_section(ui, state, backend, colors).toast
    })
}

fn privacy(
    editor: PrivacyEditor,
    backend: MockSettingsBackend,
) -> Harness<'static, Page<PrivacyState>> {
    let mut state = PrivacyState::default();
    state.editor = editor;
    page(state, backend, |ui, state, backend, colors| {
        render_privacy_section(ui, state, false, backend, colors).toast
    })
}

fn password(
    wizard: CloudPasswordWizard,
    backend: MockSettingsBackend,
) -> Harness<'static, Page<CloudPasswordWizard>> {
    page(wizard, backend, |ui, state, backend, colors| {
        render_cloud_password_section(ui, state, backend, colors)
    })
}

fn click<S>(h: &mut Harness<'static, Page<S>>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn answer<S>(h: &mut Harness<'static, Page<S>>) {
    assert!(h.state_mut().backend.answer_next(), "something was asked");
    h.run_steps(3);
}

fn waiting<S>(h: &Harness<'static, Page<S>>) -> usize {
    h.state().backend.server.waiting()
}

fn name(first: &str) -> InfoEditor {
    InfoEditor::Name {
        first_name: first.to_owned(),
        last_name: String::new(),
        error: None,
    }
}

#[test]
fn a_name_is_asked_once_and_its_card_closes_when_the_server_agreed() {
    let mut h = information(name("Ann"), slow());
    let save = tr::lng_settings_save();
    click(&mut h, &save);
    assert_eq!(waiting(&h), 1);
    // The button turns; a second click does nothing.
    click(&mut h, &save);
    assert_eq!(waiting(&h), 1);
    assert_eq!(h.state().state.editor, name("Ann"));
    assert!(h.state().notes.is_empty());
    answer(&mut h);
    assert_eq!(h.state().state.editor, InfoEditor::None);
    assert_eq!(h.state().notes, [strings::NAME_UPDATED_TOAST]);
    assert_eq!(h.state().backend.profile().first_name, "Ann");
}

#[test]
fn a_refused_name_stays_in_its_card_with_the_error() {
    let mut h = information(name("Ann"), slow());
    click(&mut h, &tr::lng_settings_save());
    h.state_mut().backend.server.refusal = Some(format!("RPC error 400: {REFUSED}"));
    answer(&mut h);
    let InfoEditor::Name {
        first_name, error, ..
    } = &h.state().state.editor
    else {
        panic!("the card is closed");
    };
    assert_eq!(first_name, "Ann");
    assert_eq!(error.as_deref(), Some(refused().as_str()));
    // It can be tried again.
    h.state_mut().backend.server.refusal = None;
    click(&mut h, &tr::lng_settings_save());
    answer(&mut h);
    assert_eq!(h.state().state.editor, InfoEditor::None);
}

#[test]
fn a_card_closed_too_early_still_counts_and_leaves_the_next_one_alone() {
    let mut h = information(name("Ann"), slow());
    click(&mut h, &tr::lng_settings_save());
    click(&mut h, &tr::lng_cancel());
    assert_eq!(h.state().state.editor, InfoEditor::None);
    let birthday = InfoEditor::Birthday {
        day: "3".to_owned(),
        month: "4".to_owned(),
        year: String::new(),
        error: None,
    };
    h.state_mut().state.editor = birthday.clone();
    h.run_steps(2);
    answer(&mut h);
    assert_eq!(h.state().notes, [strings::NAME_UPDATED_TOAST]);
    assert_eq!(
        h.state().state.editor,
        birthday,
        "what is typed there stays"
    );

    // The same for a failure.
    click(&mut h, &tr::lng_settings_save());
    click(&mut h, &tr::lng_cancel());
    h.state_mut().state.editor = name("Bob");
    h.state_mut().backend.server.refusal = Some("request timed out after 10s".to_owned());
    answer(&mut h);
    let last = h.state().notes.last().cloned();
    assert_eq!(last, Some(tg_app_core::user_error::no_answer_text()));
    assert_eq!(h.state().state.editor, name("Bob"));
}

#[test]
fn another_account_does_not_get_the_answer_of_a_card() {
    let mut h = information(name("Ann"), slow());
    click(&mut h, &tr::lng_settings_save());
    h.state_mut().backend.server.account = 2;
    answer(&mut h);
    assert_eq!(h.state().state.editor, name("Ann"));
    assert!(h.state().notes.is_empty());
    h.state_mut().backend.server.account = 0;
    h.run_steps(2);
    assert_eq!(h.state().state.editor, InfoEditor::None);
}

/// The bio of the account comes after the page was opened. "Save" would put an empty one over it.
#[test]
fn a_bio_that_comes_later_is_shown_unless_something_was_typed() {
    let mut backend = MockSettingsBackend::new();
    backend.update_bio("").expect("saved");
    let mut h = information(InfoEditor::None, backend);
    assert_eq!(h.state().state.bio_draft, "");
    h.state_mut()
        .backend
        .update_bio("Likes tea")
        .expect("saved");
    h.run_steps(2);
    assert_eq!(h.state().state.bio_draft, "Likes tea");
    assert!(h.query_by_label(&tr::lng_settings_save()).is_none());

    h.state_mut().state.bio_draft = "Likes coffee".to_owned();
    h.run_steps(2);
    h.state_mut()
        .backend
        .update_bio("Likes milk")
        .expect("saved");
    h.run_steps(2);
    assert_eq!(
        h.state().state.bio_draft,
        "Likes coffee",
        "typed text stays"
    );
}

#[test]
fn only_the_last_name_of_someone_who_types_fast_is_checked() {
    let card = |input: &str| InfoEditor::Username {
        input: input.to_owned(),
        error: None,
    };
    let mut h = information(card("ann_lee"), slow());
    for typed in ["ann_lee_", "ann_lee_1", "ann_lee_12"] {
        h.state_mut().state.editor = card(typed);
        h.run_steps(2);
    }
    assert_eq!(waiting(&h), 1, "one question at a time");
    assert!(h.query_by_label(&tr::lng_username_available()).is_none());
    answer(&mut h);
    assert_eq!(waiting(&h), 1, "the last name");
    assert!(h.query_by_label(&tr::lng_username_available()).is_none());
    answer(&mut h);
    assert_eq!(waiting(&h), 0);
    assert!(h.query_by_label(&tr::lng_username_available()).is_some());
    let free = h.state().backend.check_username("ann_lee_12");
    assert_eq!(free, UsernameStatus::Available);
}

fn rule_card() -> PrivacyEditor {
    PrivacyEditor::EditRule {
        key: PrivacyKey::LastSeen,
        draft: PrivacyRule {
            option: PrivacyOption::Nobody,
            always_allow: vec![1001],
            ..PrivacyRule::default()
        },
        editing_exceptions: None,
    }
}

#[test]
fn a_privacy_rule_stays_in_its_card_until_the_server_agreed() {
    let mut h = privacy(rule_card(), slow());
    let before = h.state().backend.privacy_rule(PrivacyKey::LastSeen);
    let save = tr::lng_settings_save();
    click(&mut h, &save);
    click(&mut h, &save);
    assert_eq!(waiting(&h), 1);
    h.state_mut().backend.server.refusal = Some(format!("RPC error 400: {REFUSED}"));
    answer(&mut h);
    assert_eq!(h.state().state.editor, rule_card());
    assert_eq!(h.state().state.error.as_deref(), Some(refused().as_str()));
    let now = h.state().backend.privacy_rule(PrivacyKey::LastSeen);
    assert_eq!(now, before);

    h.state_mut().backend.server.refusal = None;
    click(&mut h, &save);
    assert_eq!(h.state().state.error, None);
    answer(&mut h);
    assert_eq!(h.state().state.editor, PrivacyEditor::None);
    let now = h.state().backend.privacy_rule(PrivacyKey::LastSeen);
    assert_eq!(now.option, PrivacyOption::Nobody);
}

/// Clicks the switch of the row `title`; its rightmost part is the switch.
fn toggle(h: &mut Harness<'static, Page<PrivacyState>>, title: &str) {
    let row = h.get_by_label_contains(title).rect();
    let pos = egui::Pos2::new(row.right() - 24.0, row.center().y);
    h.input_mut().events.push(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(3);
}

fn is_on(h: &Harness<'static, Page<PrivacyState>>, title: &str) -> bool {
    use egui_kittest::kittest::NodeT;
    let row = h.get_by_label_contains(title);
    row.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

#[test]
fn a_privacy_switch_shows_its_state_at_once_and_goes_back_with_a_note() {
    let title = &tr::lng_settings_auto_archive();
    let mut h = privacy(PrivacyEditor::None, slow());
    assert!(!is_on(&h, title));
    toggle(&mut h, title);
    assert!(is_on(&h, title), "at once");
    assert!(!h.state().backend.global_privacy().archive_and_mute_new);
    h.state_mut().backend.server.refusal = Some(format!("RPC error 400: {REFUSED}"));
    answer(&mut h);
    assert!(!is_on(&h, title), "back");
    assert_eq!(h.state().notes, [refused()]);

    // On, off, on: the last state counts, and nothing else of the settings is touched.
    h.state_mut().backend.server.refusal = None;
    for _ in 0..3 {
        toggle(&mut h, title);
    }
    assert!(is_on(&h, title));
    let mut settings = h.state().backend.global_privacy();
    settings.hide_read_time = true;
    let backend = &mut h.state_mut().backend;
    backend
        .set_global_privacy(settings)
        .expect("changed by another device");
    while waiting(&h) > 0 {
        assert!(is_on(&h, title), "it does not blink");
        answer(&mut h);
    }
    assert!(is_on(&h, title));
    let now = h.state().backend.global_privacy();
    assert!(now.hide_read_time && now.archive_and_mute_new);
}

#[test]
fn privacy_that_is_not_known_cannot_be_changed() {
    let mut backend = slow();
    backend.set_read_failed(SettingsRead::GlobalPrivacy);
    backend.set_read_failed(SettingsRead::Privacy(PrivacyKey::LastSeen));
    backend.set_read_failed(SettingsRead::CloudPassword);
    let mut h = privacy(PrivacyEditor::None, backend);
    toggle(&mut h, &tr::lng_settings_auto_archive());
    assert!(!is_on(&h, &tr::lng_settings_auto_archive()));
    let last_seen = format!("{}, {}", tr::lng_settings_last_seen(), strings::READ_FAILED);
    click(&mut h, &last_seen);
    assert_eq!(h.state().state.editor, PrivacyEditor::None);
    let password = tr::lng_settings_cloud_password_start_title();
    assert!(
        h.query_by_label(&format!("{password}, {}", strings::READ_FAILED))
            .is_some()
    );
    assert_eq!(waiting(&h), 0);
}

fn blocked(backend: MockSettingsBackend) -> Harness<'static, Page<BlockedState>> {
    let state = BlockedState::default();
    page(state, backend, |ui, state, backend, colors| {
        render_blocked_section(ui, state, backend, colors).toast
    })
}

#[test]
fn a_second_click_on_unblock_asks_nothing() {
    let mut h = blocked(slow());
    assert_eq!(h.state().backend.blocked_users().len(), 1);
    let unblock = tr::lng_blocked_list_unblock();
    click(&mut h, &unblock);
    click(&mut h, &unblock);
    assert_eq!(waiting(&h), 1);
    answer(&mut h);
    assert!(h.state().backend.blocked_users().is_empty());
    // As in Telegram Desktop nothing is told: the row is gone.
    assert!(h.state().notes.is_empty());
}

fn with_password() -> MockSettingsBackend {
    let mut backend = MockSettingsBackend::new();
    backend
        .set_cloud_password(None, "old one", "", None)
        .expect("set");
    backend.server.hold();
    backend
}

#[test]
fn a_password_goes_out_once() {
    let wizard = CloudPasswordWizard {
        current_input: "wrong".to_owned(),
        ..CloudPasswordWizard::default()
    };
    let mut h = password(wizard, with_password());
    assert_eq!(h.state().state.step, CloudPasswordStep::EnterCurrent);
    let go_on = tr::lng_continue();
    click(&mut h, &go_on);
    click(&mut h, &go_on);
    assert_eq!(waiting(&h), 1);
    answer(&mut h);
    assert_eq!(h.state().state.step, CloudPasswordStep::EnterCurrent);
    assert!(h.state().state.error.is_some());
    assert_eq!(h.state().state.current_input, "wrong");

    h.state_mut().state.current_input = "old one".to_owned();
    click(&mut h, &go_on);
    answer(&mut h);
    assert_eq!(h.state().state.step, CloudPasswordStep::Manage);
    assert!(h.state().state.current_input.is_empty());
}

/// "Cancel" while the password is turned off: it is off all the same, so nothing goes on with it.
#[test]
fn a_password_turned_off_after_cancel_is_forgotten() {
    let wizard = CloudPasswordWizard {
        step: CloudPasswordStep::DisableConfirm,
        verified_current: "old one".to_owned(),
        ..CloudPasswordWizard::default()
    };
    let mut h = password(wizard, with_password());
    click(&mut h, &tr::lng_settings_auto_night_disable());
    click(&mut h, &tr::lng_cancel());
    assert_eq!(h.state().state.step, CloudPasswordStep::Manage);
    answer(&mut h);
    assert_eq!(h.state().state.step, CloudPasswordStep::Start);
    assert!(h.state().state.verified_current.is_empty());
    assert_eq!(h.state().notes, [tr::lng_cloud_password_removed()]);
}

/// A password changed after "Cancel" is the one the next question needs.
#[test]
fn a_password_changed_after_cancel_is_the_current_one() {
    let wizard = CloudPasswordWizard {
        step: CloudPasswordStep::Email,
        is_changing: true,
        email_only: true,
        verified_current: "old one".to_owned(),
        new_password: "new one".to_owned(),
        email: "user@example.test".to_owned(),
        ..CloudPasswordWizard::default()
    };
    let mut h = password(wizard, with_password());
    click(&mut h, &tr::lng_settings_cloud_password_save());
    click(&mut h, &tr::lng_cancel());
    answer(&mut h);
    assert_eq!(h.state().state.verified_current, "new one");
}

#[test]
fn no_password_can_be_set_while_nobody_knows_whether_there_is_one() {
    let mut backend = with_password();
    backend.set_read_failed(SettingsRead::CloudPassword);
    let h = password(CloudPasswordWizard::default(), backend);
    assert_eq!(h.state().state.step, CloudPasswordStep::Start);
    assert!(
        h.query_by_label(&tr::lng_settings_cloud_password_password_subtitle())
            .is_none()
    );
    assert!(h.query_by_label(strings::READ_FAILED).is_some());
}

#[test]
fn a_website_leaves_the_list_when_the_server_agreed() {
    let backend = slow();
    let sites = backend.web_authorizations();
    let mut state = WebsitesState::default();
    state.confirm_disconnect_all = true;
    let mut h = page(state, backend, |ui, state, backend, colors| {
        render_websites_section(ui, state, backend, colors)
    });
    click(&mut h, &tr::lng_settings_disconnect());
    assert_eq!(waiting(&h), 1);
    assert_eq!(h.state().backend.web_authorizations().len(), sites.len());
    h.state_mut().backend.server.refusal = Some("request timed out after 15s".to_owned());
    answer(&mut h);
    assert!(
        h.state().state.confirm_disconnect_all,
        "it can be tried again"
    );
    let note = tg_app_core::user_error::no_answer_text();
    assert_eq!(h.state().notes, [note]);
    h.state_mut().backend.server.refusal = None;
    click(&mut h, &tr::lng_settings_disconnect());
    answer(&mut h);
    assert!(h.state().backend.web_authorizations().is_empty());
}

/// The settings are closed and opened again, perhaps by somebody else: the password is asked for
/// again, also when it was found right after the page was gone.
#[test]
fn a_password_is_forgotten_when_its_page_is_left() {
    use super::{SettingsController, SettingsSection};
    for leaves_section in [false, true] {
        for in_time in [false, true] {
            let backend = with_password();
            let mut ctrl = SettingsController::new(Box::new(backend.clone()));
            ctrl.push_section(SettingsSection::CloudPassword);
            ctrl.cloud_password.step = CloudPasswordStep::EnterCurrent;
            ctrl.cloud_password.current_input = "old one".to_owned();
            let h = Harness::builder()
                .with_size(SIZE)
                .with_accessibility_check(false)
                .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
                .build_ui_state(
                    |ui, (ctrl, is_open): &mut (SettingsController, bool)| {
                        if *is_open {
                            let status = tg_app_core::stand_in::types::ConnectionStatus::Connected;
                            let layout = super::tests_dead_ends::ONE_COLUMN;
                            ctrl.show(ui, status, layout);
                        }
                        ctrl.settle();
                    },
                    (ctrl, true),
                );
            let mut h = h;
            h.run_steps(2);
            h.get_by_label(&tr::lng_continue()).click();
            h.run_steps(3);
            // The jobs of the server are shared with the copy of the backend.
            let mut server = backend;
            if in_time {
                assert!(server.answer_next());
                h.run_steps(2);
                assert_eq!(h.state().0.cloud_password.step, CloudPasswordStep::Manage);
            }
            if leaves_section {
                h.state_mut().0.pop_section();
            } else {
                h.state_mut().1 = false;
            }
            h.run_steps(3);
            if !in_time {
                assert!(server.answer_next());
                h.run_steps(2);
            }
            let wizard = &h.state().0.cloud_password;
            assert!(wizard.verified_current.is_empty());
            assert!(wizard.current_input.is_empty());
            assert_ne!(wizard.step, CloudPasswordStep::Manage);
        }
    }
}

#[test]
fn a_typed_password_is_not_in_a_debug_text() {
    let wizard = CloudPasswordWizard {
        current_input: "old one".to_owned(),
        new_password: "new one".to_owned(),
        ..CloudPasswordWizard::default()
    };
    let text = format!("{wizard:?}");
    assert!(
        !text.contains("old one") && !text.contains("new one"),
        "{text}"
    );
}

/// A new password waits for the code of its email. Who gives the email up has the old password, or
/// none: the page must not go on with the new one.
#[test]
fn a_password_whose_email_was_given_up_is_not_the_current_one() {
    let wizard = CloudPasswordWizard {
        step: CloudPasswordStep::Email,
        is_changing: true,
        verified_current: "old one".to_owned(),
        new_password: "new one".to_owned(),
        email: "user@example.test".to_owned(),
        ..CloudPasswordWizard::default()
    };
    let mut h = password(wizard, with_password());
    click(&mut h, &tr::lng_settings_cloud_password_save());
    answer(&mut h);
    assert_eq!(h.state().state.step, CloudPasswordStep::EmailConfirm);
    click(&mut h, strings::CLOUD_PWD_ABORT_EMAIL_BTN);
    answer(&mut h);
    assert_eq!(h.state().state.step, CloudPasswordStep::EnterCurrent);
    assert!(h.state().state.verified_current.is_empty());
}

/// The card of a rule is open while another device adds exceptions, or an earlier "Save" is still on
/// its way: only what was changed here is changed.
#[test]
fn a_rule_is_saved_on_top_of_what_the_account_has_by_then() {
    const KEY: PrivacyKey = PrivacyKey::LastSeen;
    let mut backend = slow();
    let rule = |always: &[i64], never: &[i64]| PrivacyRule {
        option: PrivacyOption::Contacts,
        always_allow: always.to_vec(),
        never_allow: never.to_vec(),
        ..PrivacyRule::default()
    };
    backend
        .set_privacy_rule(KEY, rule(&[1], &[2]))
        .expect("saved");
    let mut h = privacy(PrivacyEditor::None, backend);
    let label = format!("{}, {}", tr::lng_settings_last_seen(), {
        let contacts = PrivacyOption::Contacts.localized_label_for(KEY);
        format!("{contacts} (-1, +1)")
    });
    click(&mut h, &label);
    let PrivacyEditor::EditRule { draft, .. } = &mut h.state_mut().state.editor else {
        panic!("the card is closed");
    };
    draft.never_allow.push(3);
    draft.always_allow.clear();
    // Another device, meanwhile.
    let backend = &mut h.state_mut().backend;
    backend
        .set_privacy_rule(KEY, rule(&[1, 4], &[2, 5]))
        .expect("saved");
    h.run_steps(2);
    click(&mut h, &tr::lng_settings_save());
    answer(&mut h);
    let now = h.state().backend.privacy_rule(KEY);
    assert_eq!(now, rule(&[4], &[2, 3, 5]));
}

#[test]
fn a_rule_nobody_touched_follows_the_account() {
    const KEY: PrivacyKey = PrivacyKey::LastSeen;
    let mut h = privacy(PrivacyEditor::None, slow());
    let title = tr::lng_settings_last_seen();
    let row = h.query_all_by_label_contains(&title).next();
    row.expect("a row").click();
    h.run_steps(3);
    let nobody = PrivacyRule {
        option: PrivacyOption::Nobody,
        ..PrivacyRule::default()
    };
    let backend = &mut h.state_mut().backend;
    backend
        .set_privacy_rule(KEY, nobody.clone())
        .expect("saved");
    h.run_steps(2);
    let PrivacyEditor::EditRule { draft, .. } = &h.state().state.editor else {
        panic!("the card is closed");
    };
    assert_eq!(*draft, nobody);
}

/// The devices were looked at in the morning; a stranger logs in at noon.
#[test]
fn a_page_asks_the_server_every_time_it_is_opened() {
    use super::{SettingsController, SettingsSection};
    let backend = MockSettingsBackend::new();
    let asked = std::sync::Arc::clone(&backend.asked_again);
    let sessions = move || {
        let asked = asked.lock().expect("asked");
        asked
            .iter()
            .filter(|read| **read == SettingsRead::ActiveSessions)
            .count()
    };
    let mut h = Harness::builder()
        .with_size(SIZE)
        .with_accessibility_check(false)
        .with_step_dt(1.0)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, (ctrl, is_open): &mut (SettingsController, bool)| {
                if *is_open {
                    let status = tg_app_core::stand_in::types::ConnectionStatus::Connected;
                    ctrl.show(ui, status, super::tests_dead_ends::ONE_COLUMN);
                }
                ctrl.settle();
            },
            (SettingsController::new(Box::new(backend)), true),
        );
    let open = |h: &mut Harness<'static, (SettingsController, bool)>| {
        h.state_mut()
            .0
            .push_section(SettingsSection::ActiveSessions);
        h.run_steps(3);
    };
    open(&mut h);
    assert_eq!(sessions(), 1, "not in every frame");
    h.state_mut().0.pop_section();
    h.run_steps(2);
    open(&mut h);
    assert_eq!(sessions(), 2);
    h.state_mut().1 = false;
    h.run_steps(3);
    h.state_mut().1 = true;
    h.run_steps(3);
    assert_eq!(sessions(), 3);
    h.run_steps(62);
    assert_eq!(sessions(), 4, "again after a minute");
}

#[test]
fn a_bio_and_a_birthday_that_are_not_known_cannot_be_changed() {
    let mut backend = slow();
    backend.set_read_pending(SettingsRead::OwnProfile, true);
    let mut h = information(InfoEditor::None, backend);
    h.state_mut().state.bio_draft = "Likes tea".to_owned();
    h.run_steps(2);
    let save = tr::lng_settings_save();
    assert!(h.query_by_label(&save).is_none());
    let loading = tr::lng_profile_loading();
    click(
        &mut h,
        &format!("{}, {loading}", tr::lng_settings_birthday_label()),
    );
    assert_eq!(h.state().state.editor, InfoEditor::None);
    let backend = &mut h.state_mut().backend;
    backend.set_read_pending(SettingsRead::OwnProfile, false);
    h.run_steps(2);
    assert!(h.query_by_label(&save).is_some());
}

/// The name was free when it was checked and is not any more.
#[test]
fn a_name_that_was_taken_meanwhile_is_told_in_words() {
    let card = InfoEditor::Username {
        input: "ann_lee_1".to_owned(),
        error: None,
    };
    let mut h = information(card, slow());
    answer(&mut h);
    click(&mut h, &tr::lng_settings_save());
    h.state_mut().backend.server.refusal = Some("RPC error 400: USERNAME_OCCUPIED".to_owned());
    answer(&mut h);
    let InfoEditor::Username { input, error } = &h.state().state.editor else {
        panic!("the card is closed");
    };
    assert_eq!(input, "ann_lee_1");
    assert_eq!(*error, Some(tr::lng_username_occupied()));
}

#[test]
fn a_sound_of_the_account_is_chosen_by_its_number() {
    use super::backend::NotifyScope;
    use super::notifications::NotificationsState;
    use super::notifications_type::render_notifications_type_section;
    let mut h = page(
        NotificationsState::default(),
        MockSettingsBackend::new(),
        |ui, state, backend, colors| {
            render_notifications_type_section(ui, NotifyScope::PrivateChats, state, backend, colors)
        },
    );
    let row = tr::lng_notification_tone();
    let row = h.query_all_by_label_contains(&row).next();
    row.expect("the row of the sound").click();
    h.run_steps(3);
    let tone = h.state().backend.saved_ringtones()[0].clone();
    let name = tone.display_name();
    h.get_all_by_label(&name).next().expect("the sound").click();
    h.run_steps(3);
    click(&mut h, &tr::lng_settings_save());
    let scope = NotifyScope::PrivateChats;
    let sound = h.state().backend.scope_notifications(scope).sound;
    assert_eq!(sound, format!("Ringtone {}", tone.id));
}

fn folders(backend: MockSettingsBackend) -> Harness<'static, Page<FoldersState>> {
    page(
        FoldersState::default(),
        backend,
        |ui, state, backend, colors| {
            let mut core = tg_core::CoreSettings::default();
            render_folders_section(ui, state, &mut core, backend, colors).toast
        },
    )
}

fn draft(title: &str) -> ChatFolder {
    ChatFolder {
        title: title.to_owned(),
        include_groups: true,
        ..ChatFolder::default()
    }
}

#[test]
fn a_folder_is_made_once_and_stays_in_its_card_when_it_was_refused() {
    let mut h = folders(slow());
    let before = h.state().backend.folders().len();
    h.state_mut().state.editing = Some(draft("Trips"));
    h.run_steps(2);
    let create = tr::lng_filters_create_button();
    h.state_mut().backend.server.refusal = Some(REFUSED.to_owned());
    click(&mut h, &create);
    click(&mut h, &create);
    assert_eq!(waiting(&h), 1, "asked once");
    answer(&mut h);
    assert_eq!(h.state().state.editing, Some(draft("Trips")));
    assert!(h.state().state.editor_error.is_some());

    h.state_mut().backend.server.refusal = None;
    click(&mut h, &create);
    // Another card was opened meanwhile: it stays.
    h.state_mut().state.close_editor();
    h.state_mut().state.editing = Some(draft("Next"));
    answer(&mut h);
    assert_eq!(h.state().state.editing, Some(draft("Next")));
    assert_eq!(h.state().backend.folders().len(), before + 1);
    assert_eq!(h.state().notes.len(), 1, "{:?}", h.state().notes);
}

#[test]
fn a_folder_that_was_not_deleted_stays_and_is_told() {
    let mut h = folders(slow());
    let first = h.state().backend.folders()[0].clone();
    let count = h.state().backend.folders().len();
    let delete = |h: &mut Harness<'static, Page<FoldersState>>| {
        let page = h.state_mut();
        page.state.delete(&mut page.backend, first.clone());
        page.state.delete(&mut page.backend, first.clone());
        h.run_steps(2);
        assert_eq!(waiting(h), 1, "asked once");
    };
    h.state_mut().backend.server.refusal = Some(REFUSED.to_owned());
    delete(&mut h);
    answer(&mut h);
    assert_eq!(h.state().backend.folders().len(), count);
    assert_eq!(h.state().notes.len(), 1);
    assert!(h.state().state.last_deleted.is_none());
    h.state_mut().backend.server.refusal = None;
    delete(&mut h);
    answer(&mut h);
    assert_eq!(h.state().backend.folders().len(), count - 1);
    assert_eq!(h.state().state.last_deleted, Some(first.clone()));
}

#[test]
fn folders_that_are_not_known_are_not_called_none() {
    let mut backend = slow();
    let all: Vec<i32> = backend.folders().iter().map(|f| f.id).collect();
    backend.server.refusal = None;
    for id in all {
        backend.delete_folder(id).expect("deleted");
    }
    backend.set_read_pending(SettingsRead::Folders, true);
    let mut h = folders(backend);
    assert!(h.query_by_label(&tr::lng_profile_loading()).is_some());
    h.state_mut()
        .backend
        .set_read_pending(SettingsRead::Folders, false);
    h.run_steps(2);
    assert!(h.query_by_label(&tr::lng_profile_loading()).is_none());
    let new_folder = tr::lng_filters_create();
    assert!(h.query_by_label(&new_folder).is_some());
}

#[test]
fn a_link_of_a_folder_that_comes_late_is_not_copied() {
    let mut controller = super::SettingsController::new(Box::new(slow()));
    controller.folders.to_copy = Some("https://t.me/addlist/late".to_owned());
    // The settings are closed.
    controller.settle();
    controller.settle();
    assert_eq!(controller.folders.to_copy, None);
}

#[test]
fn a_language_that_did_not_come_leaves_the_old_one_and_can_be_chosen_again() {
    let mut state = LanguageState::new("en");
    let backend = slow();
    let other = backend
        .languages()
        .into_iter()
        .find(|l| l.lang_code != "en");
    let other = other.expect("another language").lang_code;
    state.selected_lang_code.clone_from(&other);
    // The names of the languages need fonts that are not here.
    state.search_query = "no such language".to_owned();
    let mut h = page(state, backend, |ui, state, backend, colors| {
        let mut core = tg_core::CoreSettings::default();
        let mut strings = tg_lang::Instance::new();
        render_language_section(ui, state, &mut core, &mut strings, backend, colors)
    });
    h.state_mut().backend.server.refusal = Some(REFUSED.to_owned());
    let apply = tr::lng_language_switch_apply();
    click(&mut h, &apply);
    assert_eq!(h.state().state.active_lang_code, "en", "not yet");
    click(&mut h, &apply);
    assert_eq!(waiting(&h), 1, "asked once");
    answer(&mut h);
    assert_eq!(h.state().state.active_lang_code, "en");
    assert_eq!(h.state().state.selected_lang_code, other);
    assert_eq!(h.state().notes.len(), 1);
}

/// The code came after "Cancel": the search for the phone must not go on behind a closed card.
#[test]
fn a_qr_code_nobody_waits_for_is_taken_back() {
    use super::backend::PasskeyHybridQrStatus;
    use super::passkeys::{PasskeysModal, PasskeysState, render_passkeys_section};
    let mut state = PasskeysState::default();
    state.modal = PasskeysModal::CreateInfo;
    let mut h = page(state, slow(), render_passkeys_section_note);
    fn render_passkeys_section_note(
        ui: &mut egui::Ui,
        state: &mut PasskeysState,
        backend: &mut MockSettingsBackend,
        colors: &LiveThemeColors,
    ) -> Option<String> {
        render_passkeys_section(ui, state, backend, colors)
    }
    click(&mut h, &tr::lng_passkey_cable_register_title());
    assert_eq!(waiting(&h), 1);
    click(&mut h, &tr::lng_cancel());
    answer(&mut h);
    assert_eq!(h.state().state.modal, PasskeysModal::None);
    assert!(h.state_mut().state.take_unwanted_qr());
    let status = h.state().backend.passkey_hybrid_qr_status();
    assert_ne!(status, PasskeyHybridQrStatus::Idle, "it was started");
}
