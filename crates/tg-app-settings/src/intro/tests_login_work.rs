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

use super::fake_invoker::{FakeRpcClient, TEST_CODE_2FA, TEST_PHONE_2FA};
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

fn login() -> (Slow, Login) {
    let slow = Slow {
        server: Arc::new(FakeRpcClient::default()),
        held: Arc::default(),
    };
    let credentials = ApiCredentials {
        api_id: 0,
        api_hash: String::new(),
    };
    let window = Window {
        intro: IntroWidget::with_rpc_client(credentials, slow.clone()),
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
