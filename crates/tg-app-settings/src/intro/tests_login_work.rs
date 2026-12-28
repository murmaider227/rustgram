//! Logging in with a slow server: the window draws on, what was typed stays, and going back does
//! not wait.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Event, Key, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_api::rpc::{DcId, InvocationError, RpcClient};
use tg_api::types::ApiCredentials;
use tg_app_core::stand_in::backend::MockBackend;
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_lang::tr;
use tg_tl::RemoteCall;

use super::fake_invoker::{
    FakeRpcClient, TEST_2FA_RECOVERY_CODE, TEST_2FA_RECOVERY_EMAIL, TEST_CODE_2FA, TEST_PHONE_2FA,
};
use super::{IntroAction, IntroStep, IntroWidget};

const SOON: Duration = Duration::from_secs(10);

/// A server that answers when it is let to.
#[derive(Clone)]
struct Slow {
    server: Arc<FakeRpcClient>,
    held: Arc<(Mutex<bool>, Condvar)>,
}

impl Slow {
    fn hold(&self, held: bool) {
        *self.held.0.lock().expect("lock") = held;
        self.held.1.notify_all();
    }
}

impl RpcClient for Slow {
    type Error = InvocationError;

    fn main_dc_id(&self) -> DcId {
        self.server.main_dc_id()
    }

    fn set_main_dc_id(&self, dc_id: DcId) {
        self.server.set_main_dc_id(dc_id);
    }

    fn auth_key_id(&self, dc_id: DcId) -> Option<i64> {
        self.server.auth_key_id(dc_id)
    }

    async fn invoke<R: RemoteCall + Send + Sync>(
        &self,
        req: &R,
    ) -> Result<R::Return, InvocationError> {
        self.invoke_in_dc(self.main_dc_id(), req).await
    }

    async fn invoke_in_dc<R: RemoteCall + Send + Sync>(
        &self,
        dc_id: DcId,
        req: &R,
    ) -> Result<R::Return, InvocationError> {
        {
            // The thread of the request waits, as nothing else runs on it.
            let held = self.held.0.lock().expect("lock");
            let waited = self.held.1.wait_timeout_while(held, SOON, |held| *held);
            drop(waited.expect("lock"));
        }
        self.server.invoke_in_dc(dc_id, req).await
    }
}

struct Window {
    intro: IntroWidget,
    backend: MockBackend,
    signed_in: bool,
}

type Login = Harness<'static, Window>;

fn credentials() -> ApiCredentials {
    ApiCredentials {
        api_id: 0,
        api_hash: String::new(),
    }
}

fn login() -> (Slow, Login) {
    let slow = Slow {
        server: Arc::new(FakeRpcClient::default()),
        held: Arc::default(),
    };
    let window = Window {
        intro: IntroWidget::with_rpc_client(credentials(), slow.clone()),
        backend: MockBackend::default(),
        signed_in: false,
    };
    let palette = Palette::for_mode(ThemeMode::Day);
    let h = Harness::builder()
        .with_size(Vec2::new(390.0, 700.0))
        .allow_missing_glyphs()
        .build_ui_state(
            move |ui, window: &mut Window| {
                let shown = window
                    .intro
                    .show(ui, &mut window.backend, &palette, &EnglishStrings);
                window.signed_in |= matches!(shown, Some(IntroAction::SignedIn(_)));
            },
            window,
        );
    (slow, h)
}

/// Draws until `there`, or fails.
fn until(h: &mut Login, there: impl Fn(&Login) -> bool) {
    let started = Instant::now();
    while !there(h) {
        assert!(started.elapsed() < SOON, "it did not come");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    h.run_steps(3);
}

fn is_at(step: IntroStep) -> impl Fn(&Login) -> bool {
    move |h| h.state().intro.current_step() == step && !h.state().intro.is_waiting()
}

fn click(h: &mut Login, label: &str) {
    let node = h.query_all_by_label(label).last();
    node.unwrap_or_else(|| panic!("no {label:?}")).click();
    h.step();
}

fn has_spinner(h: &Login) -> bool {
    let mut all = h.query_all_by_role(Role::ProgressIndicator);
    all.next().is_some()
}

/// Opens the step of the phone number.
fn at_phone() -> (Slow, Login) {
    let (slow, mut h) = login();
    h.run_steps(2);
    click(&mut h, &tr::lng_start_msgs());
    until(&mut h, is_at(IntroStep::Qr));
    click(&mut h, &tr::lng_intro_qr_phone());
    until(&mut h, is_at(IntroStep::Phone));
    (slow, h)
}

/// Types the phone number and sends it.
fn send_phone(h: &mut Login) {
    let (code, number) = TEST_PHONE_2FA.split_at(3);
    let phone = &mut h.state_mut().intro.phone;
    phone.on_code_edited(code);
    phone.on_phone_edited(number);
    h.step();
    click(h, &tr::lng_intro_next());
}

#[test]
fn the_window_draws_while_the_first_code_is_asked() {
    let (slow, mut h) = login();
    h.run_steps(2);
    slow.hold(true);
    let started = Instant::now();
    click(&mut h, &tr::lng_start_msgs());
    // A second click asks nothing twice.
    click(&mut h, &tr::lng_start_msgs());
    h.run_steps(5);
    assert!(started.elapsed() < SOON / 2, "the window waited");
    assert_eq!(h.state().intro.current_step(), IntroStep::Start);
    assert!(h.state().intro.is_waiting() && has_spinner(&h));
    slow.hold(false);
    until(&mut h, is_at(IntroStep::Qr));
    assert!(!has_spinner(&h));
    assert_eq!(slow.server.qr_export_count(), 1);
}

#[test]
fn a_person_logs_in_while_every_answer_is_slow() {
    let (slow, mut h) = at_phone();
    slow.hold(true);
    send_phone(&mut h);
    h.run_steps(3);
    assert_eq!(h.state().intro.current_step(), IntroStep::Phone);
    let typed = h.state().intro.phone.full_number();
    let typed = typed.replace(['+', ' '], "");
    assert_eq!(typed, TEST_PHONE_2FA);
    slow.hold(false);
    until(&mut h, is_at(IntroStep::Code));

    // A wrong code is told, and the right one is taken after it.
    for (code, next) in [
        ("11111", IntroStep::Code),
        (TEST_CODE_2FA, IntroStep::Password),
    ] {
        slow.hold(true);
        h.event(Event::Text(code.to_owned()));
        h.run_steps(3);
        assert!(h.state().intro.is_waiting(), "the code goes out by itself");
        slow.hold(false);
        until(&mut h, is_at(next));
        let told = !h.state().intro.error.is_empty();
        assert_eq!(told, next == IntroStep::Code);
    }

    slow.hold(true);
    h.event(Event::Text(
        super::fake_invoker::TEST_2FA_PASSWORD.to_owned(),
    ));
    h.step();
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().intro.is_waiting() && !h.state().signed_in);
    slow.hold(false);
    until(&mut h, |h| h.state().signed_in);
}

/// Types `text` into the field that has the keyboard and presses Enter.
fn enter(h: &mut Login, text: &str) {
    h.event(Event::Text(text.to_owned()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

/// Opens the page of the new password after "Forgot password?".
fn at_new_password() -> (Slow, Login) {
    let (slow, mut h) = at_phone();
    send_phone(&mut h);
    until(&mut h, is_at(IntroStep::Code));
    h.event(Event::Text(TEST_CODE_2FA.to_owned()));
    until(&mut h, is_at(IntroStep::Password));
    click(&mut h, &tr::lng_signin_recover());
    let letter = tr::lng_signin_recover_desc(TEST_2FA_RECOVERY_EMAIL);
    until(&mut h, |h| h.query_by_label(&letter).is_some());
    enter(&mut h, TEST_2FA_RECOVERY_CODE);
    until(&mut h, asks_new_password);
    (slow, h)
}

fn asks_new_password(h: &Login) -> bool {
    let title = tr::lng_cloud_password_change();
    h.query_by_label(&title).is_some() && !h.state().intro.is_waiting()
}

#[test]
fn a_forgotten_password_is_replaced_and_not_removed() {
    let (slow, mut h) = at_new_password();
    let server = Arc::clone(&slow.server);
    assert!(server.recoveries().is_empty(), "nothing changed yet");

    // Two that differ are told, and one like its hint; nothing goes out.
    enter(&mut h, "a new one");
    enter(&mut h, "another one");
    h.key_press(Key::Enter);
    h.run_steps(3);
    let differ = tr::lng_cloud_password_differ();
    assert!(h.query_by_label(&differ).is_some());
    h.state_mut().intro.password.confirm_password = "a new one".to_owned();
    h.state_mut().intro.password.new_hint = "a new one".to_owned();
    click(&mut h, &tr::lng_settings_save());
    h.run_steps(3);
    let bad = tr::lng_cloud_password_bad();
    assert!(h.query_by_label(&bad).is_some());
    assert!(server.recoveries().is_empty());
    let shown = format!("{:?} {:?}", h.state().intro, h.state().intro.password);
    assert!(!shown.contains("a new one") && !shown.contains(TEST_2FA_RECOVERY_CODE));

    h.state_mut().intro.password.new_hint = "what is new?".to_owned();
    click(&mut h, &tr::lng_settings_save());
    until(&mut h, |h| h.state().signed_in);
    assert_eq!(server.recoveries(), [Some("what is new?".to_owned())]);
    let news = h.state_mut().intro.take_password_news();
    assert_eq!(news, Some(tr::lng_cloud_password_updated()));

    // The server really has the new one.
    let mut intro = IntroWidget::with_rpc_client(credentials(), slow);
    let now = Instant::now();
    intro.switch_to_phone();
    intro.submit_phone(TEST_PHONE_2FA, now).expect("the phone");
    intro.submit_code(TEST_CODE_2FA, now).expect("the code");
    let old = intro.submit_password(super::fake_invoker::TEST_2FA_PASSWORD, now);
    assert!(old.is_err());
    intro
        .submit_password("a new one", now)
        .expect("the new one");
}

#[test]
fn going_on_without_a_password_is_asked_first() {
    let (slow, mut h) = at_new_password();
    let sure = tr::lng_settings_cloud_password_manage_disable_sure();
    let disable = tr::lng_settings_auto_night_disable();
    click(&mut h, &disable);
    h.run_steps(3);
    assert!(h.query_by_label(&sure).is_some(), "it says what happens");
    // Escape answers "no" and leaves the page as it is.
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label(&sure).is_none() && asks_new_password(&h));
    assert!(slow.server.recoveries().is_empty());
    click(&mut h, &disable);
    h.run_steps(3);
    click(&mut h, &disable.to_uppercase());
    until(&mut h, |h| h.state().signed_in);
    assert_eq!(slow.server.recoveries(), [None]);
    let news = h.state_mut().intro.take_password_news();
    assert_eq!(news, Some(tr::lng_cloud_password_removed()));
}

#[test]
fn the_new_password_can_be_left_and_is_forgotten() {
    let (slow, mut h) = at_new_password();
    enter(&mut h, "a new one");
    h.key_press(Key::Escape);
    h.run_steps(3);
    let letter = tr::lng_signin_recover_desc(TEST_2FA_RECOVERY_EMAIL);
    assert!(h.query_by_label(&letter).is_some(), "back at the code");
    let password = &h.state().intro.password;
    assert!(password.new_password.is_empty() && password.recovery_code_input.is_empty());
    // Undo does not bring the code back.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert!(h.state().intro.password.recovery_code_input.is_empty());
    assert!(slow.server.recoveries().is_empty());

    // Without access to the letter one comes back to the password, where the account can be reset.
    click(&mut h, &tr::lng_signin_try_password());
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    let hint = tr::lng_signin_hint(super::fake_invoker::TEST_2FA_HINT);
    assert!(h.query_by_label(&hint).is_some(), "back at the password");
    assert!(h.state().intro.password.reset_button_visible);
    enter(&mut h, super::fake_invoker::TEST_2FA_PASSWORD);
    until(&mut h, |h| h.state().signed_in);
}

#[test]
fn going_back_does_not_wait_and_a_late_answer_changes_nothing() {
    let (slow, mut h) = at_phone();
    send_phone(&mut h);
    until(&mut h, is_at(IntroStep::Code));
    slow.hold(true);
    h.event(Event::Text(TEST_CODE_2FA.to_owned()));
    h.run_steps(3);
    assert!(h.state().intro.is_waiting());
    let started = Instant::now();
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(started.elapsed() < SOON / 2, "the window waited");
    assert_eq!(h.state().intro.current_step(), IntroStep::Phone);
    assert!(!h.state().intro.is_waiting());
    slow.hold(false);
    // The server is told, and nothing opens by itself.
    let server = Arc::clone(&slow.server);
    until(&mut h, |_| server.cancel_code_calls() == 1);
    std::thread::sleep(Duration::from_millis(50));
    h.run_steps(5);
    assert_eq!(h.state().intro.current_step(), IntroStep::Phone);
    // The number can be sent again.
    click(&mut h, &tr::lng_intro_next());
    until(&mut h, is_at(IntroStep::Code));
}

#[test]
fn the_phone_opens_while_a_new_qr_code_is_asked() {
    let (slow, mut h) = login();
    h.run_steps(2);
    click(&mut h, &tr::lng_start_msgs());
    until(&mut h, is_at(IntroStep::Qr));
    slow.hold(true);
    h.state_mut().intro.qr.next_refresh_at = Some(tg_app_core::clock::now());
    h.run_steps(2);
    assert!(!h.state().intro.is_waiting(), "nobody clicked");
    click(&mut h, &tr::lng_intro_qr_phone());
    h.run_steps(2);
    assert_eq!(h.state().intro.current_step(), IntroStep::Phone);
    slow.hold(false);
    // The dropped request ends, and nobody waits for its answer.
    until(&mut h, |_| slow.server.qr_export_count() == 2);
    // Back at the code, it is asked for again.
    let before = slow.server.qr_export_count();
    h.key_press(Key::Escape);
    until(&mut h, |_| slow.server.qr_export_count() > before);
    until(&mut h, is_at(IntroStep::Qr));
}

fn offline() -> IntroWidget {
    let credentials = ApiCredentials {
        api_id: 0,
        api_hash: String::new(),
    };
    IntroWidget::with_invoker(credentials, FakeRpcClient::default())
}

/// A code that is still good after a look at the page of the phone number lives no longer for it.
#[test]
fn a_qr_code_gets_no_second_life_on_the_way_back() {
    let mut intro = offline();
    let now = Instant::now();
    intro.start_qr_flow(now).expect("a code");
    let ends = intro.qr.next_refresh_at.expect("it ends");
    intro.switch_to_phone();
    std::thread::sleep(Duration::from_millis(20));
    assert!(intro.go_back());
    assert_eq!(intro.current_step(), IntroStep::Qr);
    assert_eq!(intro.qr.next_refresh_at, Some(ends));
}

/// An account with a password, opened with a passkey: a wrong password is not the end, and "back"
/// leads out.
#[test]
fn the_password_after_a_passkey_can_be_tried_again_and_left() {
    use tg_platform::webauthn::{FakeWebAuthnProvider, WebAuthnProvider};
    let now = Instant::now();
    let asked = || {
        let mut intro = offline();
        intro
            .fake_rpc()
            .expect("offline")
            .set_passkey_require_2fa(true);
        let provider = Arc::new(FakeWebAuthnProvider::new_supported());
        provider.set_default_user_handle(b"2:1000".to_vec());
        intro.set_passkey_provider(provider as Arc<dyn WebAuthnProvider>);
        intro.start_qr_flow(now).expect("a code");
        intro.login_with_passkey(now).expect("the passkey is right");
        assert!(intro.is_passkey_password_check());
        intro
    };
    let mut intro = asked();
    assert!(intro.submit_password("not this one", now).is_err());
    let right = intro.submit_password(super::fake_invoker::TEST_2FA_PASSWORD, now);
    right.expect("the right one after a wrong one");
    assert!(intro.passkey_authorized_user().is_some());

    let mut intro = asked();
    assert!(intro.go_back());
    assert!(!intro.is_passkey_password_check());
    assert_eq!(intro.current_step(), IntroStep::Qr);
}

/// "Forgot password?" and "Reset account" work after a passkey as after a code.
#[test]
fn a_forgotten_password_after_a_passkey_can_be_replaced_or_the_account_reset() {
    use tg_platform::webauthn::{FakeWebAuthnProvider, WebAuthnProvider};
    for resets in [false, true] {
        let (slow, mut h) = login();
        slow.server.set_passkey_require_2fa(true);
        let provider = Arc::new(FakeWebAuthnProvider::new_supported());
        provider.set_default_user_handle(b"4:1000".to_vec());
        let provider = provider as Arc<dyn WebAuthnProvider>;
        h.state_mut().intro.set_passkey_provider(provider);
        h.run_steps(2);
        click(&mut h, &tr::lng_start_msgs());
        until(&mut h, is_at(IntroStep::Qr));
        let began = slow.server.main_dc_id();
        click(&mut h, &tr::lng_intro_qr_passkey());
        until(&mut h, is_at(IntroStep::Password));
        assert!(h.state().intro.is_passkey_password_check());
        // The home of the account hears where the login began, and with which key.
        assert_eq!(slow.server.last_passkey_finish_dc(), Some(4));
        let key = super::fake_invoker::TEST_AUTH_KEY_ID + i64::from(began);
        assert_ne!(began, 4);
        assert_eq!(slow.server.last_passkey_from(), Some((began, key)));

        if resets {
            slow.server.set_has_recovery(false);
            h.state_mut().intro.password.modal = Some(super::PasswordModal::ConfirmReset);
            h.run_steps(3);
            click(&mut h, &tr::lng_signin_reset().to_uppercase());
            until(&mut h, is_at(IntroStep::Phone));
            assert!(!h.state().intro.is_passkey_password_check());
            continue;
        }
        click(&mut h, &tr::lng_signin_recover());
        let letter = tr::lng_signin_recover_desc(TEST_2FA_RECOVERY_EMAIL);
        until(&mut h, |h| h.query_by_label(&letter).is_some());
        enter(&mut h, TEST_2FA_RECOVERY_CODE);
        until(&mut h, asks_new_password);
        enter(&mut h, "a new one");
        enter(&mut h, "a new one");
        h.key_press(Key::Enter);
        until(&mut h, |h| h.state().signed_in);
        assert_eq!(slow.server.recoveries(), [Some(String::new())]);
        assert!(h.state().intro.passkey_authorized_user().is_some());
    }
}

/// The phone agrees while a new code is asked for: the news is looked at after the answer.
#[test]
fn a_scan_during_another_request_is_not_lost() {
    let (slow, mut h) = login();
    h.run_steps(2);
    click(&mut h, &tr::lng_start_msgs());
    until(&mut h, is_at(IntroStep::Qr));
    slow.hold(true);
    h.state_mut().intro.qr.next_refresh_at = Some(tg_app_core::clock::now());
    h.run_steps(2);
    let scanned = tg_tl::enums::Updates::UpdateShort(tg_tl::types::UpdateShort {
        update: tg_tl::enums::Update::LoginToken,
        date: 0,
    });
    let ctx = h.ctx.clone();
    let intro = &mut h.state_mut().intro;
    let news = super::login_work::LoginRequest::QrUpdates(vec![scanned]);
    intro.send(news, Instant::now(), &ctx);
    slow.hold(false);
    // The first code, the new one, and the look after the scan.
    until(&mut h, |_| slow.server.qr_export_count() == 3);
}

/// The call that is asked for by itself does not come: the digits that are typed stay.
#[test]
fn a_call_that_fails_takes_no_digits_away() {
    let mut intro = offline();
    let now = Instant::now();
    intro.start_qr_flow(now).expect("a code");
    intro.switch_to_phone();
    intro.submit_phone(TEST_PHONE_2FA, now).expect("the phone");
    intro.resend_code(now).expect("by SMS");
    for digit in [1, 2] {
        intro.code.input.input_digit(digit);
    }
    let refusal = tg_api::rpc::RpcError::new(400, "SEND_CODE_UNAVAILABLE");
    let server = intro.fake_rpc().expect("offline");
    server.set_next_send_code_error(Some(refusal));
    let failed = (0..61).any(|_| intro.tick_call_countdown(now).is_err());
    assert!(failed, "the time is over");
    assert_eq!(intro.code.input.collect_code(), "12");
    assert!(intro.error.is_empty());
}

/// The dialog of the system for a passkey, which stays open until somebody answers.
struct OpenDialog {
    passkeys: tg_platform::webauthn::FakeWebAuthnProvider,
    answered: Arc<(Mutex<bool>, Condvar)>,
}

impl tg_platform::webauthn::WebAuthnProvider for OpenDialog {
    fn capabilities(&self) -> tg_platform::webauthn::AuthenticatorCapabilities {
        self.passkeys.capabilities()
    }

    fn make_credential(
        &self,
        window: usize,
        data: &tg_platform::webauthn::RegisterData,
    ) -> Result<tg_platform::webauthn::RegisterResult, tg_platform::webauthn::WebAuthnErrorKind>
    {
        self.passkeys.make_credential(window, data)
    }

    fn get_assertion(
        &self,
        window: usize,
        data: &tg_platform::webauthn::LoginData,
    ) -> Result<tg_platform::webauthn::LoginResult, tg_platform::webauthn::WebAuthnErrorKind> {
        let open = self.answered.0.lock().expect("lock");
        let waited = self
            .answered
            .1
            .wait_timeout_while(open, SOON, |done| !*done);
        drop(waited.expect("lock"));
        self.passkeys.get_assertion(window, data)
    }
}

/// The person goes on with the phone number while the dialog of the passkey is open, and answers it
/// after all: nobody logs in behind the page, and the code goes to the data center it is of.
#[test]
fn a_login_that_was_left_goes_no_further() {
    let (slow, mut h) = login();
    let answered = Arc::<(Mutex<bool>, Condvar)>::default();
    let passkeys = tg_platform::webauthn::FakeWebAuthnProvider::new_supported();
    passkeys.set_default_user_handle(b"4:1000".to_vec());
    let dialog = OpenDialog {
        passkeys,
        answered: Arc::clone(&answered),
    };
    h.state_mut().intro.set_passkey_provider(Arc::new(dialog));
    h.run_steps(2);
    click(&mut h, &tr::lng_start_msgs());
    until(&mut h, is_at(IntroStep::Qr));
    let home = slow.server.main_dc_id();
    assert_ne!(home, 4);
    click(&mut h, &tr::lng_intro_qr_passkey());
    until(&mut h, |_| slow.server.passkey_init_calls() == 1);
    click(&mut h, &tr::lng_intro_qr_phone());
    until(&mut h, is_at(IntroStep::Phone));
    *answered.0.lock().expect("lock") = true;
    answered.1.notify_all();
    std::thread::sleep(Duration::from_millis(300));
    h.run_steps(3);
    assert_eq!(slow.server.last_passkey_finish_dc(), None);
    assert_eq!(slow.server.main_dc_id(), home);
}

/// "Disable" is on its way and cannot be taken back: the page stays until the server says what the
/// account has now, or the person would think that the old password is there.
#[test]
fn the_page_of_the_new_password_stays_while_it_is_changed() {
    let (slow, mut h) = at_new_password();
    slow.hold(true);
    let disable = tr::lng_settings_auto_night_disable();
    click(&mut h, &disable);
    h.run_steps(3);
    click(&mut h, &disable.to_uppercase());
    h.run_steps(3);
    assert!(h.state().intro.is_waiting());
    h.key_press(Key::Escape);
    h.run_steps(3);
    click(&mut h, &tr::lng_cancel());
    h.run_steps(3);
    slow.hold(false);
    until(&mut h, |_| !slow.server.recoveries().is_empty());
    until(&mut h, |h| h.state().signed_in);
    let news = h.state_mut().intro.take_password_news();
    assert_eq!(news, Some(tr::lng_cloud_password_removed()));
}

/// The QR code of a passkey was scanned and the page left: the answer of the phone does not log in
/// behind the page of the phone number, and not when the code is shown again.
#[test]
fn a_passkey_of_a_phone_ends_with_the_page_of_its_code() {
    let mut intro = offline();
    let now = Instant::now();
    intro.start_qr_flow(now).expect("a code");
    let provider = tg_platform::webauthn::FakeWebAuthnProvider::new_supported();
    intro.set_passkey_provider(Arc::new(provider));
    intro
        .start_passkey_hybrid_login(now)
        .expect("a second code");
    assert!(intro.active_passkey_cable_eid_key().is_some());
    assert!(intro.go_back());
    assert_eq!(intro.current_step(), IntroStep::Start);
    assert!(intro.active_passkey_cable_eid_key().is_none());
    assert!(intro.qr.hybrid_qr_uri.is_none());
}
