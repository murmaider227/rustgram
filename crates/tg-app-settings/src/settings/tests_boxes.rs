//! The boxes of the settings, clicked and typed in as a person does.

use egui::{Key, Pos2, Rect, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use tg_app_core::stand_in::types::ConnectionStatus;
use tg_lang::tr;

use super::backend::{
    NotifyScope, PrivacyKey, PrivacyOption, PrivacyRule, RefusedGifts, SettingsBackend,
    SettingsRead,
};
use super::cloud_password::CloudPasswordStep;
use super::information::InfoEditor;
use super::local_passcode::LocalPasscodeStep;
use super::mock::MockSettingsBackend;
use super::privacy::PrivacyEditor;
use super::{SettingsAction, SettingsController, SettingsSection};

/// A window lower than the page "Privacy and Security".
const SMALL: Vec2 = Vec2::new(390.0, 700.0);

struct Window {
    ctrl: SettingsController,
    actions: Vec<SettingsAction>,
}

type Settings = Harness<'static, Window>;

fn settings(section: SettingsSection, backend: MockSettingsBackend) -> Settings {
    settings_in(SMALL, section, backend)
}

fn settings_in(size: Vec2, section: SettingsSection, backend: MockSettingsBackend) -> Settings {
    let mut ctrl = SettingsController::new(Box::new(backend));
    ctrl.push_section(section);
    let mut h = Harness::builder()
        .with_size(size)
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            tg_ui::fonts::register_tdesktop_fonts(ctx);
            tg_ui::over::install(ctx);
        })
        .build_ui_state(
            |ui, window: &mut Window| {
                let status = ConnectionStatus::Connected;
                let layout = super::tests_dead_ends::ONE_COLUMN;
                window.actions.extend(window.ctrl.show(ui, status, layout));
                window.ctrl.settle();
                let ctx = ui.ctx().clone();
                if tg_ui::over::window_back(&ctx) {
                    window.ctrl.pop_section();
                }
            },
            Window {
                ctrl,
                actions: Vec::new(),
            },
        );
    h.run_steps(4);
    h
}

fn has(h: &Settings, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// Where the topmost thing named `label` is on screen.
fn place_of(h: &Settings, label: &str) -> Option<Pos2> {
    let window = h.ctx.content_rect();
    let mut found = h.query_all_by_label_contains(label);
    let on_screen = |node: &egui_kittest::Node<'_>| {
        let name = node.accesskit_node().label().unwrap_or_default();
        // A row has its value after its name.
        let rest = name.strip_prefix(label);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(", "))
            && window.contains(node.rect().center())
    };
    let last = found.rfind(on_screen);
    last.map(|node| node.rect().center())
}

/// Clicks the topmost thing named `label` that is on screen.
fn click(h: &mut Settings, label: &str) {
    let at = place_of(h, label);
    let at = at.unwrap_or_else(|| panic!("nothing on screen is named {label:?}"));
    click_at(h, at);
}

fn click_at(h: &mut Settings, at: Pos2) {
    h.input_mut().events.push(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn press(h: &mut Settings, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn typed(h: &mut Settings, text: &str) {
    h.input_mut()
        .events
        .push(egui::Event::Text(text.to_owned()));
    h.run_steps(4);
}

/// Turns the wheel over the middle of the window.
fn scroll(h: &mut Settings, down: f32) {
    let middle = h.ctx.content_rect().center();
    h.input_mut().events.push(egui::Event::PointerMoved(middle));
    h.input_mut().events.push(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: Vec2::new(0.0, -down),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(30);
}

fn rule(h: &Settings, key: PrivacyKey) -> PrivacyRule {
    h.state().ctrl.backend.privacy_rule(key)
}

fn save() -> String {
    tr::lng_settings_save()
}

const PRIVACY: SettingsSection = SettingsSection::PrivacySecurity;

/// "Last seen & online: nothing seems to happen."
#[test]
fn a_rule_opens_in_the_window_and_not_below_the_page() {
    for size in [SMALL, Vec2::new(1200.0, 640.0), Vec2::new(700.0, 420.0)] {
        for row in [
            tr::lng_settings_phone_number_privacy(),
            tr::lng_settings_last_seen(),
        ] {
            let mut h = settings_in(size, PRIVACY, MockSettingsBackend::new());
            scroll(&mut h, 200.0);
            click(&mut h, &row);
            assert!(matches!(
                h.state().ctrl.privacy.editor,
                PrivacyEditor::EditRule { .. }
            ));
            let window = h.ctx.content_rect();
            for button in [save(), tr::lng_cancel()] {
                let rect = h.get_by_label(&button).rect();
                assert!(window.contains_rect(rect), "{button} at {rect:?} in {size}");
            }
            assert!(window.contains(h.get_by_label(&tr::lng_edit_privacy_contacts()).rect().min));
        }
    }
}

#[test]
fn exceptions_are_searched_and_a_group_is_one_too() {
    let mut h = settings(PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_last_seen());
    click(&mut h, &tr::lng_edit_privacy_contacts());
    click(&mut h, &tr::lng_edit_privacy_lastseen_always_empty());
    // The keyboard is in the search at once.
    typed(&mut h, "atl");
    assert!(has(&h, "Project Atlas") && !has(&h, "Alex Rivera"));
    // Enter takes the only one, and the next name is typed.
    press(&mut h, Key::Enter);
    typed(&mut h, "riley");
    click(&mut h, "Riley Brooks");
    assert!(has(&h, "Project Atlas ×") && has(&h, "Riley Brooks ×"));
    assert!(!has(&h, "Release Bulletin"), "no channels");
    click(&mut h, &save());
    click(&mut h, &save());
    let now = rule(&h, PrivacyKey::LastSeen);
    assert_eq!(now.option, PrivacyOption::Contacts);
    assert_eq!(now.always_allow, [1004, 2001]);
    // Who is always allowed is not among the others any more.
    assert_eq!(now.never_allow, [1005]);
    assert_eq!(h.state().ctrl.privacy.editor, PrivacyEditor::None);
}

#[test]
fn escape_goes_one_step_at_a_time() {
    let mut h = settings(PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_last_seen());
    click(&mut h, &tr::lng_edit_privacy_lastseen_never_empty());
    let is_picking = |h: &Settings| {
        let editor = &h.state().ctrl.privacy.editor;
        matches!(editor, PrivacyEditor::EditRule { editing_exceptions, .. } if editing_exceptions.is_some())
    };
    assert!(is_picking(&h));
    press(&mut h, Key::Escape);
    assert!(!is_picking(&h));
    assert_ne!(h.state().ctrl.privacy.editor, PrivacyEditor::None);
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ctrl.privacy.editor, PrivacyEditor::None);
    assert_eq!(h.state().ctrl.current_section(), PRIVACY);
    press(&mut h, Key::Escape);
    assert_eq!(h.state().ctrl.current_section(), SettingsSection::Main);
}

#[test]
fn a_click_beside_a_box_closes_it_and_one_on_it_does_not() {
    let mut h = settings_in(Vec2::new(900.0, 700.0), PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_last_seen());
    let title = tr::lng_edit_privacy_lastseen_title();
    let on_it = h.get_by_label(&title).rect().center();
    click_at(&mut h, on_it);
    assert!(has(&h, &title));
    click_at(&mut h, Pos2::new(20.0, 350.0));
    assert!(!has(&h, &title));
}

#[test]
fn arrows_and_backspace_choose_people() {
    let mut h = settings(PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_last_seen());
    click(&mut h, &tr::lng_edit_privacy_lastseen_never_empty());
    for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowDown, Key::ArrowUp] {
        press(&mut h, key);
    }
    press(&mut h, Key::Enter);
    assert!(has(&h, "Morgan Chen ×"), "the second row");
    press(&mut h, Key::Backspace);
    assert!(!has(&h, "Morgan Chen ×") && has(&h, "Samira Patel ×"));
}

#[test]
fn who_finds_me_by_my_number_is_asked_when_nobody_sees_it() {
    let mut h = settings(PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_phone_number_privacy());
    let find = tr::lng_edit_privacy_phone_number_find();
    assert!(!has(&h, &find));
    click(&mut h, &tr::lng_edit_privacy_nobody());
    assert!(has(&h, &find));
    // The second of the two groups of choices.
    click(&mut h, &tr::lng_edit_privacy_contacts());
    click(&mut h, &save());
    assert_eq!(
        rule(&h, PrivacyKey::PhoneNumber).option,
        PrivacyOption::Nobody
    );
    assert_eq!(
        rule(&h, PrivacyKey::AddedByPhone).option,
        PrivacyOption::Contacts
    );
}

#[test]
fn hide_read_time_is_saved_with_the_last_seen_time_after_one_warning() {
    let mut backend = MockSettingsBackend::new();
    backend.premium = false;
    let mut h = settings_in(Vec2::new(390.0, 900.0), PRIVACY, backend);
    let hide = tr::lng_edit_lastseen_hide_read_time();
    click(&mut h, &tr::lng_settings_last_seen());
    click(&mut h, &hide);
    click(&mut h, &save());
    let before = h.state().ctrl.backend.global_privacy();
    assert!(!before.hide_read_time, "asked first");
    click(&mut h, &tr::lng_continue());
    assert!(h.state().ctrl.backend.global_privacy().hide_read_time);
    assert!(h.state().ctrl.core_settings.last_seen_warning_seen);
    // Once is enough.
    click(&mut h, &tr::lng_settings_last_seen());
    click(&mut h, &tr::lng_edit_privacy_contacts());
    click(&mut h, &save());
    assert_eq!(
        rule(&h, PrivacyKey::LastSeen).option,
        PrivacyOption::Contacts
    );
}

#[test]
fn premium_users_are_offered_when_not_everybody_may_invite() {
    let mut backend = MockSettingsBackend::new();
    let everybody = PrivacyRule::default();
    let saved = backend.set_privacy_rule(PrivacyKey::GroupsInvite, everybody);
    saved.expect("saved");
    let mut h = settings(PRIVACY, backend);
    scroll(&mut h, 400.0);
    click(&mut h, &tr::lng_settings_groups_invite());
    click(&mut h, &tr::lng_edit_privacy_nobody());
    let always = tr::lng_edit_privacy_groups_always_empty();
    assert!(has(
        &h,
        &format!("{always}, {}", tr::lng_edit_privacy_premium())
    ));
    click(&mut h, &save());
    let now = rule(&h, PrivacyKey::GroupsInvite);
    assert!(now.always_premiums);
    // And they can be taken out again.
    click(&mut h, &tr::lng_settings_groups_invite());
    click(&mut h, &always);
    click(&mut h, &tr::lng_edit_privacy_premium());
    click(&mut h, &save());
    click(&mut h, &save());
    assert!(!rule(&h, PrivacyKey::GroupsInvite).always_premiums);
}

#[test]
fn peer_to_peer_opens_over_the_calls_and_gives_them_back() {
    let mut h = settings(PRIVACY, MockSettingsBackend::new());
    scroll(&mut h, 200.0);
    click(&mut h, &tr::lng_settings_calls());
    click(&mut h, &tr::lng_edit_privacy_nobody());
    click(&mut h, &tr::lng_settings_calls_peer_to_peer_button());
    click(&mut h, &tr::lng_edit_privacy_calls_p2p_everyone());
    click(&mut h, &save());
    let p2p = rule(&h, PrivacyKey::CallsPeer2Peer);
    assert_eq!(p2p.option, PrivacyOption::Everybody);
    // What was chosen for the calls is still there.
    let PrivacyEditor::EditRule { key, draft, .. } = &h.state().ctrl.privacy.editor else {
        panic!("the calls are closed");
    };
    assert_eq!(
        (*key, draft.option),
        (PrivacyKey::Calls, PrivacyOption::Nobody)
    );
    click(&mut h, &save());
    assert_eq!(rule(&h, PrivacyKey::Calls).option, PrivacyOption::Nobody);
}

#[test]
fn messages_cost_stars_except_for_some() {
    let mut h = settings_in(Vec2::new(390.0, 900.0), PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_messages_privacy());
    click(&mut h, &tr::lng_messages_privacy_charge());
    assert!(has(&h, &tr::lng_action_gift_for_stars(10)));
    click(&mut h, &tr::lng_messages_privacy_remove_fee());
    click(&mut h, "Design Guild");
    click(&mut h, &save());
    let free = rule(&h, PrivacyKey::NoPaidMessages);
    assert_eq!(free.always_allow, [2002]);
    click(&mut h, &save());
    let now = h.state().ctrl.backend.global_privacy();
    assert_eq!(now.noncontact_peers_paid_stars, Some(10));
    assert!(!now.new_noncontact_peers_require_premium);
    let row = tr::lng_settings_messages_privacy();
    assert!(has(&h, &format!("{row}, {}", tr::lng_edit_privacy_paid())));
}

#[test]
fn what_needs_premium_is_told_and_not_saved() {
    let mut backend = MockSettingsBackend::new();
    backend.premium = false;
    let mut h = settings_in(Vec2::new(390.0, 900.0), PRIVACY, backend);
    click(&mut h, &tr::lng_settings_voices_privacy());
    click(&mut h, &tr::lng_edit_privacy_nobody());
    let PrivacyEditor::EditRule { draft, .. } = &h.state().ctrl.privacy.editor else {
        panic!("closed");
    };
    assert_eq!(draft.option, PrivacyOption::Everybody);
    click(&mut h, &tr::lng_messages_privacy_premium_button());
    let premium = tg_app_core::core_types::window_types::PaymentsScreen::Premium;
    assert_eq!(h.state().actions, [SettingsAction::OpenPayments(premium)]);
}

#[test]
fn gifts_of_some_kinds_are_not_taken() {
    let mut h = settings_in(Vec2::new(390.0, 900.0), PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_gifts_privacy());
    click(&mut h, &tr::lng_edit_privacy_gifts_show_icon());
    click(&mut h, &tr::lng_edit_privacy_gifts_unique());
    click(&mut h, &save());
    let now = h.state().ctrl.backend.global_privacy();
    let unique = RefusedGifts {
        unique: true,
        ..RefusedGifts::default()
    };
    assert!(now.show_gift_button);
    assert_eq!(now.refused_gifts, unique);
}

#[test]
fn links_open_the_boxes_they_lead_to() {
    let open = |section, link: &str| {
        let mut h = settings(section, MockSettingsBackend::new());
        let ctrl = &mut h.state_mut().ctrl;
        ctrl.set_highlight_control(section, Some(link));
        h.run_steps(4);
        h
    };
    for (link, key) in [
        ("privacy/last-seen", PrivacyKey::LastSeen),
        ("privacy/last-seen/hide-read-time", PrivacyKey::LastSeen),
        ("privacy/phone-number/never", PrivacyKey::PhoneNumber),
        ("privacy/calls/p2p", PrivacyKey::CallsPeer2Peer),
        ("privacy/invites/always", PrivacyKey::GroupsInvite),
        ("privacy/gifts/accepted-types", PrivacyKey::GiftsAutoSave),
    ] {
        let h = open(PRIVACY, link);
        let editor = &h.state().ctrl.privacy.editor;
        let is_it = matches!(editor, PrivacyEditor::EditRule { key: of, .. } if *of == key);
        assert!(is_it, "{link}: {editor:?}");
    }
    let h = open(PRIVACY, "privacy/messages/set-price");
    assert!(has(&h, &tr::lng_messages_privacy_title()));
    let h = open(PRIVACY, "privacy/self-destruct");
    assert!(has(&h, &tr::lng_self_destruct_title()));
    let h = open(SettingsSection::BlockedUsers, "privacy/blocked/block-user");
    assert!(has(&h, &tr::lng_blocked_list_add_title()));
    let h = open(
        SettingsSection::AutoDelete,
        "privacy/auto-delete/set-custom",
    );
    assert!(h.state().ctrl.auto_delete.custom.is_some());
    let h = open(SettingsSection::ActiveSessions, "sessions/terminate-all");
    assert!(h.state().ctrl.sessions.confirm_terminate_all);
    let h = open(SettingsSection::Information, "edit/birthday");
    let editor = &h.state().ctrl.information.editor;
    assert!(matches!(editor, InfoEditor::Birthday { .. }));
}

/// The rule comes a moment after the page: the box of the link opens then.
#[test]
fn a_link_waits_for_the_rule_it_leads_to() {
    let mut backend = MockSettingsBackend::new();
    let read = SettingsRead::Privacy(PrivacyKey::LastSeen);
    backend.set_read_pending(read, true);
    let mut h = settings(PRIVACY, backend);
    let ctrl = &mut h.state_mut().ctrl;
    ctrl.set_highlight_control(PRIVACY, Some("privacy/last-seen"));
    h.run_steps(4);
    assert_eq!(h.state().ctrl.privacy.editor, PrivacyEditor::None);
    h.state_mut().ctrl.backend = Box::new(MockSettingsBackend::new());
    h.run_steps(4);
    assert_ne!(h.state().ctrl.privacy.editor, PrivacyEditor::None);
}

#[test]
fn blocked_people_are_searched_and_one_more_is_blocked() {
    let mut h = settings(SettingsSection::BlockedUsers, MockSettingsBackend::new());
    let blocked = |h: &Settings| {
        let blocked = h.state().ctrl.backend.blocked_users();
        blocked.iter().map(|peer| peer.id).collect::<Vec<_>>()
    };
    let before = blocked(&h);
    click(&mut h, &tr::lng_blocked_list_add());
    typed(&mut h, "alex");
    click(&mut h, "Alex Rivera");
    assert_eq!(blocked(&h).len(), before.len() + 1);
    assert!(
        !has(&h, &tr::lng_blocked_list_add_title()),
        "the box is closed"
    );
    // Whoever is blocked already does nothing.
    click(&mut h, &tr::lng_blocked_list_add());
    typed(&mut h, "alex");
    click(&mut h, "Alex Rivera");
    assert!(has(&h, &tr::lng_blocked_list_add_title()));
    press(&mut h, Key::Escape);
    click(&mut h, "Alex Rivera");
    assert_eq!(h.state().actions, [SettingsAction::OpenChat(1001)]);
}

#[test]
fn a_long_list_of_blocked_people_is_searched() {
    let mut backend = MockSettingsBackend::new();
    let people: Vec<i64> = backend.contacts().iter().map(|peer| peer.id).collect();
    for id in people {
        backend.block_peer(id).expect("blocked");
    }
    let mut h = settings(SettingsSection::BlockedUsers, backend);
    let field = h.query_all_by_role(egui::accesskit::Role::TextInput);
    let field = field.last().expect("the search").rect().center();
    click_at(&mut h, field);
    typed(&mut h, "morgan");
    assert!(has(&h, "Morgan Chen") && !has(&h, "Casey Jordan"));
}

#[test]
fn the_first_timer_is_asked_about() {
    let mut h = settings(SettingsSection::AutoDelete, MockSettingsBackend::new());
    let seconds = |h: &Settings| h.state().ctrl.backend.global_privacy().global_ttl_seconds;
    let after = |period: String| tr::lng_settings_ttl_after(&period);
    click(&mut h, &after(tr::lng_settings_ttl_after_weeks(1)));
    assert_eq!(seconds(&h), 0);
    press(&mut h, Key::Escape);
    assert_eq!(seconds(&h), 0, "it was given up");
    click(&mut h, &after(tr::lng_settings_ttl_after_weeks(1)));
    click(&mut h, &tr::lng_sure_enable());
    assert_eq!(seconds(&h), 604_800);
    // From one timer to another nothing is asked.
    click(&mut h, &tr::lng_settings_ttl_after_custom());
    click(&mut h, &tr::lng_settings_ttl_after_days(3));
    click(&mut h, &save());
    assert_eq!(seconds(&h), 3 * 86_400);
    assert!(has(&h, &after(tr::lng_settings_ttl_after_days(3))));
}

#[test]
fn one_device_is_shown_renamed_and_ended() {
    let mut h = settings(SettingsSection::ActiveSessions, MockSettingsBackend::new());
    click(&mut h, "Pixel 8 Pro");
    let address = format!("{}: 198.51.100.22", tr::lng_sessions_ip());
    assert!(has(&h, &address));
    let count = |h: &Settings| h.state().ctrl.backend.active_sessions().len();
    let before = count(&h);
    // The left button of the box; every other device has a cross with the same name.
    click(&mut h, &tr::lng_sessions_terminate());
    assert_eq!(count(&h), before, "it is asked first");
    press(&mut h, Key::Escape);
    assert!(has(&h, &address), "one step at a time");
    click(&mut h, &tr::lng_sessions_terminate());
    click(&mut h, &tr::lng_settings_reset_button());
    assert_eq!(count(&h), before - 1);
    assert!(!has(&h, &address));

    click(&mut h, &tr::lng_settings_rename_device());
    typed(&mut h, "My  desk");
    press(&mut h, Key::Enter);
    assert_eq!(h.state().ctrl.core_settings.custom_device_model, "My desk");
    click(&mut h, &tr::lng_sessions_terminate_all());
    click(&mut h, &tr::lng_settings_reset_button());
    assert_eq!(count(&h), 1);
}

#[test]
fn one_website_is_shown_and_disconnected() {
    let mut h = settings(
        SettingsSection::ConnectedWebsites,
        MockSettingsBackend::new(),
    );
    let sites = h.state().ctrl.backend.web_authorizations();
    let site = sites.iter().max_by_key(|site| site.date_active);
    let site = site.expect("a website").clone();
    click(&mut h, &site.bot_name);
    assert!(has(&h, &format!("{}: {}", tr::lng_sessions_ip(), site.ip)));
    click(&mut h, &tr::lng_settings_disconnect());
    assert!(has(&h, &tr::lng_settings_disconnect_title()));
    click(&mut h, &tr::lng_settings_disconnect());
    let left = h.state().ctrl.backend.web_authorizations();
    assert!(left.iter().all(|there| there.hash != site.hash));
}

#[test]
fn a_birthday_is_chosen_by_the_names_of_the_months() {
    let mut h = settings(SettingsSection::Information, MockSettingsBackend::new());
    let ctrl = &mut h.state_mut().ctrl;
    ctrl.set_highlight_control(SettingsSection::Information, Some("edit/birthday"));
    h.run_steps(4);
    let InfoEditor::Birthday { month, .. } = &mut h.state_mut().ctrl.information.editor else {
        panic!("closed");
    };
    "11".clone_into(month);
    h.run_steps(2);
    assert!(
        h.query_all_by_value(&tr::lng_month11()).next().is_some() || has(&h, &tr::lng_month11())
    );
    click(&mut h, &save());
    let birthday = h.state().ctrl.backend.profile().birthday;
    assert_eq!(birthday.map(|b| b.month), Some(11));
}

#[test]
fn the_password_page_closes_itself_after_ten_idle_minutes() {
    let mut backend = MockSettingsBackend::new();
    let set = backend.set_cloud_password(None, "old one", "", None);
    set.expect("set");
    let mut h = settings(SettingsSection::CloudPassword, backend);
    typed(&mut h, "old one");
    press(&mut h, Key::Enter);
    assert_eq!(
        h.state().ctrl.cloud_password.step,
        CloudPasswordStep::Manage
    );
    let wait = |h: &mut Settings, seconds: f64| {
        let now = h.ctx.input(|i| i.time);
        h.input_mut().time = Some(now + seconds);
        h.run_steps(1);
        h.input_mut().time = None;
        h.run_steps(1);
    };
    wait(&mut h, 500.0);
    // Somebody is there.
    h.input_mut()
        .events
        .push(egui::Event::PointerMoved(Pos2::new(30.0, 30.0)));
    h.run_steps(1);
    wait(&mut h, 500.0);
    let section = |h: &Settings| h.state().ctrl.current_section();
    assert_eq!(section(&h), SettingsSection::CloudPassword);
    wait(&mut h, 601.0);
    assert_eq!(section(&h), SettingsSection::Main);
    assert!(h.state().ctrl.cloud_password.verified_current.is_empty());
}

#[test]
fn escape_goes_through_the_steps_of_a_new_password() {
    let mut h = settings(SettingsSection::CloudPassword, MockSettingsBackend::new());
    let wizard = &mut h.state_mut().ctrl.cloud_password;
    wizard.new_password = "new one".to_owned();
    wizard.step = CloudPasswordStep::Email;
    let step = |h: &Settings| h.state().ctrl.cloud_password.step;
    h.run_steps(2);
    press(&mut h, Key::Escape);
    assert_eq!(step(&h), CloudPasswordStep::Hint);
    press(&mut h, Key::Escape);
    assert_eq!(step(&h), CloudPasswordStep::InputPassword);
    press(&mut h, Key::Escape);
    assert_eq!(step(&h), CloudPasswordStep::Start);
    let section = h.state().ctrl.current_section();
    assert_eq!(section, SettingsSection::CloudPassword);
    press(&mut h, Key::Escape);
    let section = h.state().ctrl.current_section();
    assert_eq!(section, SettingsSection::Main);
}

#[test]
fn the_passcode_is_changed_on_a_page_and_turned_off_in_a_box() {
    let mut h = settings(SettingsSection::LocalPasscode, MockSettingsBackend::new());
    let ctrl = &mut h.state_mut().ctrl;
    let mut global = std::mem::take(&mut ctrl.global_config);
    let passcode = &mut ctrl.local_passcode;
    let set = passcode.apply_new_passcode("1234", "1234", &mut global);
    set.expect("set");
    passcode.step = LocalPasscodeStep::Overview;
    passcode.unlocked_for_manage = true;
    h.run_steps(4);
    click(&mut h, &tr::lng_passcode_change());
    typed(&mut h, "another");
    press(&mut h, Key::Enter);
    typed(&mut h, "anothre");
    press(&mut h, Key::Enter);
    let passcode = &h.state().ctrl.local_passcode;
    assert!(passcode.error.is_some(), "it is typed twice");
    assert_eq!(passcode.new_input, "another", "and what was typed stays");
    press(&mut h, Key::Escape);
    let section = h.state().ctrl.current_section();
    assert_eq!(section, SettingsSection::LocalPasscode, "back to its rows");
    click(&mut h, &super::local_passcode::auto_lock_title());
    click(&mut h, &super::local_passcode::format_auto_lock(300));
    assert_eq!(h.state().ctrl.core_settings.auto_lock, 300);
    click(&mut h, &tr::lng_settings_passcode_disable());
    click(&mut h, &tr::lng_settings_auto_night_disable());
    assert!(!h.state().ctrl.local_passcode.is_enabled());
    let section = h.state().ctrl.current_section();
    assert_eq!(section, SettingsSection::Main, "nothing is left to manage");
}

#[test]
fn a_chat_gets_its_own_notifications_and_a_kind_of_chats_a_sound() {
    let mut h = settings(
        SettingsSection::NotificationsPrivate,
        MockSettingsBackend::new(),
    );
    let now = |h: &Settings| {
        let backend = &h.state().ctrl.backend;
        backend.scope_notifications(NotifyScope::PrivateChats)
    };
    let before = now(&h).exceptions.len();
    click(&mut h, &tr::lng_notification_exceptions_add());
    typed(&mut h, "casey");
    assert!(!has(&h, "Design Guild"), "only people here");
    click(&mut h, "Casey Jordan");
    assert_eq!(now(&h).exceptions.len(), before + 1);
    click(&mut h, &tr::lng_notification_tone());
    click(&mut h, &tr::lng_ringtones_box_no_sound());
    assert_eq!(now(&h).sound, "Default", "until it is saved");
    click(&mut h, &save());
    assert_eq!(now(&h).sound, "None");
    click(&mut h, &tr::lng_notification_exceptions_clear());
    press(&mut h, Key::Escape);
    assert_eq!(now(&h).exceptions.len(), before + 1);
    click(&mut h, &tr::lng_notification_exceptions_clear());
    click(&mut h, &tr::lng_notification_exceptions_clear_button());
    assert!(now(&h).exceptions.is_empty());
}

#[test]
fn a_folder_gets_its_chats_in_a_picker() {
    let size = Vec2::new(390.0, 1000.0);
    let mut h = settings_in(size, SettingsSection::Folders, MockSettingsBackend::new());
    let count = h.state().ctrl.backend.folders().len();
    click(&mut h, &tr::lng_filters_create());
    typed(&mut h, "Tea");
    click(&mut h, &tr::lng_filters_add_chats());
    typed(&mut h, "bulletin");
    press(&mut h, Key::Enter);
    press(&mut h, Key::Escape);
    let draft = |h: &Settings| h.state().ctrl.folders.editing.clone().expect("the folder");
    assert!(draft(&h).included_peers.is_empty(), "it was given up");
    click(&mut h, &tr::lng_filters_add_chats());
    typed(&mut h, "bulletin");
    press(&mut h, Key::Enter);
    click(&mut h, &save());
    assert_eq!(draft(&h).included_peers, [3001]);
    press(&mut h, Key::Enter);
    let folders = h.state().ctrl.backend.folders();
    assert_eq!(folders.len(), count + 1);
    assert!(
        folders
            .iter()
            .any(|f| f.title == "Tea" && f.included_peers == [3001])
    );
}

#[test]
fn a_title_begins_where_the_rows_begin() {
    let mut h = settings(PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_forwards_privacy());
    let title = h
        .get_by_label(&tr::lng_edit_privacy_forwards_header())
        .rect();
    let row = h.get_by_label(&tr::lng_edit_privacy_everyone()).rect();
    assert_eq!(
        title.left().round(),
        row.left().round(),
        "{title:?} {row:?}"
    );
    assert!(title.left() > 25.0, "at the edge of the box: {title:?}");
    assert!(title.right() < SMALL.x - 15.0, "a long title wraps");
}

#[test]
fn the_emoji_sets_open_in_a_box() {
    let mut h = settings(SettingsSection::Chat, MockSettingsBackend::new());
    h.state_mut().ctrl.chat.emoji_sets_open = true;
    h.run_steps(3);
    let set = h.get_by_label("Android").rect();
    assert!(
        set.top() > 0.0 && set.bottom() < SMALL.y,
        "{set:?} is out of sight"
    );
    press(&mut h, Key::Escape);
    assert!(!h.state().ctrl.chat.emoji_sets_open);
    assert_eq!(h.state().ctrl.current_section(), SettingsSection::Chat);
}

/// At a large interface scale a box is higher than the window: its buttons stay in sight.
#[test]
fn boxes_fit_at_a_large_scale() {
    let mut h = settings_in(Vec2::new(300.0, 400.0), PRIVACY, MockSettingsBackend::new());
    for row in [
        tr::lng_settings_last_seen(),
        tr::lng_settings_messages_privacy(),
        tr::lng_settings_gifts_privacy(),
    ] {
        while place_of(&h, &row).is_none() {
            scroll(&mut h, 100.0);
        }
        click(&mut h, &row);
        let button = h.get_by_label(&save()).rect();
        let window = Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 400.0));
        assert!(window.contains_rect(button), "{row}: {button:?}");
        press(&mut h, Key::Escape);
    }
}

/// Somebody is added to the exceptions on the phone while the list of them is open here: saving the
/// list does not take them out again.
#[test]
fn an_exception_of_another_device_stays_when_the_list_was_open() {
    let mut h = settings(PRIVACY, MockSettingsBackend::new());
    click(&mut h, &tr::lng_settings_last_seen());
    click(&mut h, &tr::lng_edit_privacy_lastseen_never_empty());
    let mut other = rule(&h, PrivacyKey::LastSeen);
    assert_eq!(other.never_allow, [1004, 1005]);
    other.never_allow.push(1003);
    let backend = &mut h.state_mut().ctrl.backend;
    let saved = backend.set_privacy_rule(PrivacyKey::LastSeen, other);
    saved.expect("saved by the phone");
    h.run_steps(4);
    typed(&mut h, "alex");
    press(&mut h, Key::Enter);
    click(&mut h, &save());
    click(&mut h, &save());
    let now = rule(&h, PrivacyKey::LastSeen).never_allow;
    assert_eq!(now, [1001, 1003, 1004, 1005]);
}

/// "Hide read time" is only there while somebody does not see the last seen time. What was clicked
/// and is not shown any more is not saved (`LastSeenPrivacyController::saveAdditional`).
#[test]
fn hide_read_time_is_not_saved_when_the_box_does_not_show_it() {
    let size = Vec2::new(390.0, 900.0);
    let mut h = settings_in(size, PRIVACY, MockSettingsBackend::new());
    let backend = &mut h.state_mut().ctrl.backend;
    let nobody_but = PrivacyRule {
        option: PrivacyOption::Contacts,
        ..PrivacyRule::default()
    };
    let saved = backend.set_privacy_rule(PrivacyKey::LastSeen, nobody_but);
    saved.expect("saved");
    h.run_steps(2);
    let hide = tr::lng_edit_lastseen_hide_read_time();
    click(&mut h, &tr::lng_settings_last_seen());
    click(&mut h, &hide);
    click(&mut h, &tr::lng_edit_privacy_everyone());
    assert!(!has(&h, &hide));
    click(&mut h, &save());
    let now = rule(&h, PrivacyKey::LastSeen);
    assert_eq!(now.option, PrivacyOption::Everybody);
    assert!(!h.state().ctrl.backend.global_privacy().hide_read_time);
}

/// `EditPrivacyBox`: people with Premium are suggested when the account's rule was "Everybody", not
/// whenever "Everybody" was clicked on the way.
#[test]
fn premium_users_are_not_added_to_a_rule_by_clicking_around() {
    let mut backend = MockSettingsBackend::new();
    let contacts = PrivacyRule {
        option: PrivacyOption::Contacts,
        ..PrivacyRule::default()
    };
    let saved = backend.set_privacy_rule(PrivacyKey::GroupsInvite, contacts.clone());
    saved.expect("saved");
    let mut h = settings(PRIVACY, backend);
    scroll(&mut h, 400.0);
    click(&mut h, &tr::lng_settings_groups_invite());
    click(&mut h, &tr::lng_edit_privacy_everyone());
    click(&mut h, &tr::lng_edit_privacy_contacts());
    click(&mut h, &save());
    assert_eq!(rule(&h, PrivacyKey::GroupsInvite), contacts);
}

/// The list gets shorter between the press and the release of the button: nobody else is unblocked.
#[test]
fn a_click_unblocks_nobody_who_moved_under_the_pointer() {
    let mut backend = MockSettingsBackend::new();
    for id in [1001, 1002, 1003] {
        backend.block_peer(id).expect("blocked");
    }
    let mut h = settings(SettingsSection::BlockedUsers, backend);
    let before = h.state().ctrl.backend.blocked_users();
    let name = tr::lng_blocked_list_unblock();
    let first = h.get_all_by_label(&name).next().expect("a link");
    let at = first.rect().center();
    h.input_mut().events.push(egui::Event::PointerMoved(at));
    h.run_steps(1);
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.input_mut().events.push(button(true));
    h.run_steps(1);
    // The first one was unblocked on the phone.
    let backend = &mut h.state_mut().ctrl.backend;
    backend.unblock_peer(before[0].id).expect("unblocked");
    h.run_steps(1);
    h.input_mut().events.push(button(false));
    h.run_steps(4);
    let now = h.state().ctrl.backend.blocked_users();
    assert_eq!(now, before[1..], "only the first one");
}

/// A link opens "Set Custom Time" with the timer the account has, as a click does: "Save" does not
/// change it by the way.
#[test]
fn a_link_to_the_custom_timer_shows_the_timer_of_the_account() {
    const PAGE: SettingsSection = SettingsSection::AutoDelete;
    let mut h = settings(PAGE, MockSettingsBackend::new());
    let backend = &mut h.state_mut().ctrl.backend;
    let mut global = backend.global_privacy();
    global.global_ttl_seconds = 604_800;
    backend.set_global_privacy(global).expect("saved");
    let ctrl = &mut h.state_mut().ctrl;
    ctrl.set_highlight_control(PAGE, Some("privacy/auto-delete/set-custom"));
    h.run_steps(4);
    click(&mut h, &save());
    let now = h.state().ctrl.backend.global_privacy();
    assert_eq!(now.global_ttl_seconds, 604_800);
}

/// The page of the passcode of an account whose storage has one, opened with Windows Hello.
fn opened_by_the_system() -> Settings {
    use tg_platform::windows_hello::FakeWindowsHelloVerifier;
    let mut h = settings(SettingsSection::LocalPasscode, MockSettingsBackend::new());
    let ctrl = &mut h.state_mut().ctrl;
    ctrl.sync_local_passcode_from_tdata(true, Some(std::sync::Arc::new(|typed| typed == "1234")));
    ctrl.core_settings.system_unlock_enabled = true;
    let hello = FakeWindowsHelloVerifier::available_verified();
    let page = &mut ctrl.local_passcode;
    page.set_windows_hello_verifier(std::sync::Arc::new(hello));
    let started = std::time::Instant::now();
    // The system is asked in the background whether it can say who is there.
    while !has(&h, &tr::lng_settings_use_winhello()) {
        assert!(started.elapsed().as_secs() < 10, "it is not offered");
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    click(&mut h, &tr::lng_settings_use_winhello());
    while !h.state().ctrl.local_passcode.unlocked_for_manage {
        assert!(
            started.elapsed().as_secs() < 10,
            "the system did not answer"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    h.run_steps(4);
    h
}

/// The system answers late, when another verifier is asked already: its "no" is not taken for the
/// answer of that one.
#[test]
fn a_late_answer_of_the_verifier_before_does_not_count() {
    use tg_platform::windows_hello as hello;
    struct Slow(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);
    impl hello::WindowsHelloVerifier for Slow {
        fn check_availability(&self) -> tg_platform::Result<hello::WindowsHelloAvailability> {
            let _ = self.0.lock().expect("not poisoned").recv();
            Ok(hello::WindowsHelloAvailability::DeviceNotPresent)
        }
        fn request_verification(
            &self,
            _: isize,
            _: &str,
        ) -> tg_platform::Result<hello::WindowsHelloResult> {
            unreachable!("it is not there")
        }
    }
    let mut h = settings(SettingsSection::LocalPasscode, MockSettingsBackend::new());
    let (answer, waits) = std::sync::mpsc::channel();
    let ctrl = &mut h.state_mut().ctrl;
    ctrl.sync_local_passcode_from_tdata(true, Some(std::sync::Arc::new(|typed| typed == "1234")));
    ctrl.core_settings.system_unlock_enabled = true;
    let page = &mut ctrl.local_passcode;
    page.set_windows_hello_verifier(std::sync::Arc::new(Slow(std::sync::Mutex::new(waits))));
    h.run_steps(2);
    let fake = hello::FakeWindowsHelloVerifier::available_verified();
    let page = &mut h.state_mut().ctrl.local_passcode;
    page.set_windows_hello_verifier(std::sync::Arc::new(fake));
    answer.send(()).expect("it is asked");
    let started = std::time::Instant::now();
    while !has(&h, &tr::lng_settings_use_winhello()) {
        assert!(started.elapsed().as_secs() < 10, "it is not offered");
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
}

/// Types a new passcode twice on the page "Change passcode" and saves it.
fn change_passcode(h: &mut Settings, new: &str) {
    click(h, &tr::lng_passcode_change());
    let page = &mut h.state_mut().ctrl.local_passcode;
    page.new_input = new.to_owned();
    page.confirm_input = new.to_owned();
    h.run_steps(2);
    click(h, &tr::lng_passcode_change_button());
}

/// Whom Windows Hello knows may change the passcode, and nothing is told before it is stored.
#[test]
fn the_system_proves_who_changes_the_passcode() {
    use super::local_passcode::{LocalPasscodeCommand, PasscodeProof};
    // The page goes on to its rows only when the storage took the new passcode.
    let told = |h: &Settings| has(h, &tr::lng_settings_passcode_disable());
    let mut h = opened_by_the_system();
    change_passcode(&mut h, "567890");
    let command = h.state_mut().ctrl.take_passcode_command();
    let asked = LocalPasscodeCommand::Set {
        proof: PasscodeProof::System,
        new_passcode: "567890".to_owned(),
    };
    assert_eq!(command, Some(asked.clone()));
    assert!(!format!("{asked:?}").contains("567890"));
    assert!(!told(&h), "nobody knows yet whether it worked");

    // The disk is full: it is told on the page, and what was typed stays.
    let page = &mut h.state_mut().ctrl.local_passcode;
    page.change_refused("no space left", false);
    h.run_steps(4);
    assert!(has(&h, tg_lang::hardcoded::secure_save_error()));
    assert!(!has(&h, "no space left"));
    assert_eq!(h.state().ctrl.local_passcode.new_input, "567890");

    // The proof does not count any more: the passcode is asked for.
    let page = &mut h.state_mut().ctrl.local_passcode;
    page.change_refused("", true);
    h.run_steps(4);
    assert!(!told(&h) && has(&h, &tr::lng_passcode_wrong()));
    let page = &h.state().ctrl.local_passcode;
    assert!(page.new_input.is_empty() && page.is_enabled());

    // It took it: the page shows its rows, not the question for the passcode that was just typed.
    let mut h = opened_by_the_system();
    let page = &mut h.state_mut().ctrl.local_passcode;
    page.change_stored(&asked);
    h.run_steps(4);
    assert!(told(&h) && !has(&h, &tr::lng_passcode_check_title()));

    let mut h = opened_by_the_system();
    click(&mut h, &tr::lng_settings_passcode_disable());
    click(&mut h, &tr::lng_settings_auto_night_disable());
    let command = h.state_mut().ctrl.take_passcode_command();
    let proof = PasscodeProof::System;
    assert_eq!(command, Some(LocalPasscodeCommand::Remove { proof }));
    let ctrl = &h.state().ctrl;
    assert!(ctrl.local_passcode.is_enabled() && ctrl.core_settings.system_unlock_enabled);

    // The page was left: the system is asked again.
    let page = &mut h.state_mut().ctrl.local_passcode;
    page.clear_manage_session();
    h.run_steps(4);
    assert!(!told(&h));
}

/// Whoever opens the page of the passcode after somebody left it is asked for the passcode.
#[test]
fn the_passcode_is_asked_again_when_its_page_was_left() {
    const PAGE: SettingsSection = SettingsSection::LocalPasscode;
    for closes_settings in [false, true] {
        let mut h = settings(PAGE, MockSettingsBackend::new());
        let ctrl = &mut h.state_mut().ctrl;
        let mut global = std::mem::take(&mut ctrl.global_config);
        let set = ctrl
            .local_passcode
            .apply_new_passcode("1234", "1234", &mut global);
        set.expect("set");
        h.run_steps(4);
        let remove = tr::lng_settings_passcode_disable();
        assert!(has(&h, &remove), "it was just typed");
        h.state_mut().ctrl.local_passcode.current_input = "12".to_owned();
        if closes_settings {
            // The window asks in every frame, also when the settings are not drawn.
            for _ in 0..3 {
                h.state_mut().ctrl.settle();
            }
        } else {
            press(&mut h, Key::Escape);
            h.state_mut().ctrl.push_section(PAGE);
        }
        h.run_steps(4);
        assert!(!has(&h, &remove), "closed: {closes_settings}");
        let state = &h.state().ctrl.local_passcode;
        assert!(!state.unlocked_for_manage && state.current_input.is_empty());
    }
}

/// Somebody has the code and not the password: they are told apart from the devices.
#[test]
fn a_login_without_the_password_is_no_device() {
    let mut backend = MockSettingsBackend::new();
    let before = backend.active_sessions().len();
    backend.set_incomplete_login("Pixel 8 Pro");
    let mut h = settings_in(
        Vec2::new(390.0, 1200.0),
        SettingsSection::ActiveSessions,
        backend,
    );
    let title = h.get_by_label(&tr::lng_sessions_incomplete()).rect();
    let others = h.get_by_label(&tr::lng_sessions_other_header()).rect();
    let row = place_of(&h, "Pixel 8 Pro").expect("a row");
    assert!(title.bottom() < row.y && row.y < others.top());
    h.state_mut().ctrl.push_section(PRIVACY);
    h.run_steps(4);
    let devices = tr::lng_settings_show_sessions();
    assert!(has(&h, &format!("{devices}, {}", before - 1)));
}

/// The links of a shared folder end with it, and "Restore" does not bring them back.
#[test]
fn a_shared_folder_is_deleted_after_a_question() {
    let mut h = settings_in(
        Vec2::new(390.0, 1200.0),
        SettingsSection::Folders,
        MockSettingsBackend::new(),
    );
    let folders = |h: &Settings| h.state().ctrl.backend.folders();
    let shared = folders(&h).into_iter().find(|folder| folder.shareable);
    let shared = shared.expect("a shared folder");
    let row = place_of(&h, &format!("Manage Invite Links: {}", shared.title));
    let bin = row.expect("the row") + Vec2::new(33.0, 0.0);
    let is_there = |h: &Settings| folders(h).iter().any(|folder| folder.id == shared.id);
    click_at(&mut h, bin);
    assert!(is_there(&h) && has(&h, &tr::lng_filters_delete_sure()));
    press(&mut h, Key::Escape);
    assert!(is_there(&h), "it was given up");
    click_at(&mut h, bin);
    click(&mut h, &tr::lng_box_delete());
    assert!(!is_there(&h));
}

/// A folder that came from a link: which of its chats are left with it is asked, and the ones the
/// server suggests are chosen (`ProcessFilterRemove`).
#[test]
fn a_joined_folder_asks_which_chats_to_leave() {
    use std::cell::RefCell;
    let chat = |id: i64, name: &str| super::backend::PeerRef {
        id,
        name: name.to_owned(),
        username: String::new(),
        subtitle: "channel".to_owned(),
        is_group_or_channel: true,
    };
    let opened = |own_links: bool| {
        let mut backend = MockSettingsBackend::new();
        backend.leaves = vec![(chat(71, "News"), false), (chat(72, "Weather"), false)];
        let shared = backend.folders().into_iter().find(|f| f.shareable);
        let mut shared = shared.expect("a shared folder");
        shared.has_own_links = own_links;
        backend.save_folder(shared.clone()).expect("saved");
        let size = Vec2::new(390.0, 1200.0);
        let mut h = settings_in(size, SettingsSection::Folders, backend);
        let row = place_of(&h, &format!("Manage Invite Links: {}", shared.title));
        click_at(&mut h, row.expect("the row") + Vec2::new(33.0, 0.0));
        (RefCell::new(h), shared.id)
    };
    let left = |h: &Settings, id: i32| {
        let backend = &h.state().ctrl.backend;
        let is_there = backend.folders().iter().any(|folder| folder.id == id);
        let left = backend.chats_of_joined_folder(id);
        (is_there, left.len())
    };

    // Without links of its own there is no question before.
    let (h, id) = opened(false);
    let h = &mut *h.borrow_mut();
    assert!(!has(h, &tr::lng_filters_delete_sure()));
    assert!(has(h, "News") && has(h, "Weather") && left(h, id).0);
    // One is chosen: the button counts it. Escape gives the whole thing up.
    let one = tr::lng_filters_by_link_and_quit_button(1);
    assert!(has(h, &one));
    press(h, Key::Escape);
    assert!(!has(h, &one) && left(h, id).0);

    let (h, id) = opened(false);
    let h = &mut *h.borrow_mut();
    click(h, "Weather");
    assert!(has(h, &tr::lng_filters_by_link_and_quit_button(2)));
    click(h, &tr::lng_filters_by_link_deselect());
    let keep = tr::lng_filters_by_link_remove_button();
    assert!(has(h, &keep), "it says that the chats stay");
    click(h, "Weather");
    press(h, Key::Enter);
    assert!(!left(h, id).0, "the folder is gone");
    assert!(!has(h, &one) && !has(h, &keep));

    // With links of its own both are asked.
    let (h, id) = opened(true);
    let h = &mut *h.borrow_mut();
    assert!(has(h, &tr::lng_filters_delete_sure()) && !has(h, "News"));
    click(h, &tr::lng_box_delete());
    assert!(has(h, "News") && left(h, id).0);
}

/// `PeerListContent::submitted`: Enter takes the first one that was found, and nothing without a
/// search.
#[test]
fn enter_in_a_picker_takes_the_first_one_that_was_found() {
    use super::people::PeoplePicker;
    let mut h = settings(SettingsSection::AutoDelete, MockSettingsBackend::new());
    let auto_delete = &mut h.state_mut().ctrl.auto_delete;
    auto_delete.chats = Some(PeoplePicker::default());
    h.run_steps(4);
    let chosen = |h: &Settings| {
        let picker = h.state().ctrl.auto_delete.chats.as_ref();
        picker.expect("the box").chosen.clone()
    };
    press(&mut h, Key::Enter);
    assert!(chosen(&h).is_empty(), "nobody was searched");
    let list = h.state().ctrl.backend.chats_for_timer();
    let found: Vec<i64> = list
        .iter()
        .filter(|peer| super::people::matches(peer, "a"))
        .map(|peer| peer.id)
        .collect();
    assert!(found.len() > 1, "more than one has this letter");
    typed(&mut h, "a");
    press(&mut h, Key::Enter);
    assert_eq!(chosen(&h), found[..1]);
}

/// Only the groups where one may set the timer can be chosen for it.
#[test]
fn a_group_without_the_right_is_not_offered_for_the_timer() {
    use super::people::PeoplePicker;
    let mut backend = MockSettingsBackend::new();
    let all = backend.people_and_groups();
    let (first, second) = (all[0].clone(), all[1].clone());
    backend.no_timer = vec![first.id];
    let mut h = settings(SettingsSection::AutoDelete, backend);
    h.state_mut().ctrl.auto_delete.chats = Some(PeoplePicker::default());
    h.run_steps(4);
    assert!(!has(&h, &first.name) && has(&h, &second.name));
}

#[test]
fn enter_works_on_the_pages_of_the_passcode() {
    use super::local_passcode::LocalPasscodeCommand;
    let mut h = settings(SettingsSection::LocalPasscode, MockSettingsBackend::new());
    h.run_steps(4);
    let page = |h: &Settings| h.state().ctrl.local_passcode.clone();
    // The first Enter goes to the second field, the second one sets the passcode.
    typed(&mut h, "1234");
    press(&mut h, Key::Enter);
    assert!(!page(&h).is_enabled());
    typed(&mut h, "12345");
    press(&mut h, Key::Enter);
    assert!(page(&h).error.is_some() && !page(&h).is_enabled());
    // What does not fit is selected: the next text replaces it.
    typed(&mut h, "1234");
    press(&mut h, Key::Enter);
    assert!(page(&h).is_enabled());
    assert!(has(&h, &tr::lng_settings_passcode_disable()), "its rows");
    let command = h.state_mut().ctrl.take_passcode_command();
    assert!(matches!(command, Some(LocalPasscodeCommand::Set { .. })));

    // A wrong one is told, and the field still has the keyboard for the right one.
    h.state_mut().ctrl.local_passcode.clear_manage_session();
    h.run_steps(4);
    typed(&mut h, "12");
    press(&mut h, Key::Enter);
    assert!(page(&h).error.is_some() && !page(&h).unlocked_for_manage);
    typed(&mut h, "1234");
    press(&mut h, Key::Enter);
    assert!(page(&h).unlocked_for_manage);
    // Nobody is there for a minute: the page closes.
    h.run_steps(4);
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 61.0);
    h.run_steps(2);
    assert_ne!(
        h.state().ctrl.current_section(),
        SettingsSection::LocalPasscode
    );
}

#[test]
fn enter_works_on_the_pages_of_the_two_step_password() {
    let mut h = settings(SettingsSection::CloudPassword, MockSettingsBackend::new());
    let step = |h: &Settings| h.state().ctrl.cloud_password.step;
    let has_password = |h: &Settings| {
        let backend = &h.state().ctrl.backend;
        backend.cloud_password_state().has_password
    };
    assert!(!has_password(&h));
    h.state_mut().ctrl.cloud_password.step = CloudPasswordStep::InputPassword;
    h.run_steps(4);
    for text in ["secret", "secret"] {
        assert_eq!(step(&h), CloudPasswordStep::InputPassword);
        typed(&mut h, text);
        press(&mut h, Key::Enter);
    }
    assert_eq!(step(&h), CloudPasswordStep::Hint);
    typed(&mut h, "a hint");
    press(&mut h, Key::Enter);
    assert_eq!(step(&h), CloudPasswordStep::Email);
    // An empty address is not sent by Enter: "Skip" is a click of its own.
    press(&mut h, Key::Enter);
    assert!(h.state().ctrl.cloud_password.error.is_some() && !has_password(&h));
    typed(&mut h, "me@example.org");
    press(&mut h, Key::Enter);
    assert_eq!(step(&h), CloudPasswordStep::EmailConfirm);

    // The password that is there is asked for, and Enter answers.
    let wizard = &mut h.state_mut().ctrl.cloud_password;
    wizard.close();
    wizard.step = CloudPasswordStep::EnterCurrent;
    h.run_steps(4);
    typed(&mut h, "wrong");
    press(&mut h, Key::Enter);
    assert!(h.state().ctrl.cloud_password.error.is_some());
}

/// The box over the page says why a passkey was not deleted.
#[test]
fn a_passkey_that_was_not_deleted_is_told_in_its_box() {
    let mut backend = MockSettingsBackend::new();
    backend.server.refusal = Some("RPC error 400: FROZEN_METHOD_INVALID".to_owned());
    let name = backend.passkeys()[0].name.clone();
    // The box is in the middle of a high window, far below the page.
    let size = Vec2::new(390.0, 1400.0);
    let mut h = settings_in(size, SettingsSection::Passkeys, backend);
    click(&mut h, &name);
    click(&mut h, &tr::lng_box_delete());
    let error = h.state().ctrl.passkeys.last_error.clone().expect("refused");
    let told = h.get_by_label(&error).rect();
    let title = tr::lng_settings_passkeys_delete_sure_title();
    let title = h.get_by_label(&title).rect();
    let button = place_of(&h, &tr::lng_cancel()).expect("the box is open");
    assert!(title.bottom() < told.top() && told.bottom() < button.y);
}

/// Linux does not say how long nobody touched the computer: the input of the program counts then, or
/// it would never lock by itself.
#[test]
#[cfg(not(windows))]
fn the_auto_lock_counts_the_input_of_the_program_when_the_system_says_nothing() {
    use crate::settings::local_passcode::AutoLockController;
    use std::time::{Duration, Instant};
    let ctx = egui::Context::default();
    let frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |_| {});
        out.textures_delta.clear();
    };
    let mut lock = AutoLockController::new();
    let start = Instant::now();
    let locks_at = |lock: &mut AutoLockController, seconds| {
        let now = start + Duration::from_secs(seconds);
        let idle = lock.idle(&ctx, now);
        lock.check_with_idle(true, false, 60, idle, now)
    };
    frame(Vec::new());
    assert!(!locks_at(&mut lock, 0));
    assert!(!locks_at(&mut lock, 50));
    frame(vec![egui::Event::Text("a".to_owned())]);
    assert!(!locks_at(&mut lock, 55));
    frame(Vec::new());
    assert!(!locks_at(&mut lock, 100));
    assert!(locks_at(&mut lock, 115));
}
