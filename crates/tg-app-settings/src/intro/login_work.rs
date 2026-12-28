//! The requests of the login. The window sends them from a thread of their own and goes on
//! drawing: the answer is applied by [`IntroWidget::poll_login_work`] in a later frame, like the
//! `done`/`fail` handlers of `Intro::details::Step::api()`.
//!
//! The state machine works on a copy, which takes the place of the shown one with the answer.
//! Going back drops what is on its way (`Step::cancelled`), so a late answer changes nothing.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::task::Poll;
use std::time::{Duration, Instant};

use tg_api::error::{ApiError, LoginErrorKind};
use tg_api::login::{CallStatus, LoginStateMachine, LoginStep, NewCloudPassword};
use tg_api::rpc::DcId;
use tg_api::types::ApiCredentials;
use tg_data::TimeId;
use tg_lang::tr;
use tg_platform::webauthn::{LoginData, LoginResult, WebAuthnErrorKind, WebAuthnProvider};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tokio::sync::oneshot;

use super::{IntroInvokerHandle, IntroStep, IntroWidget, current_unix_time, passkey_rpc};

/// The options of a login with a passkey and the main DC they were asked from.
type PasskeyOptions = (LoginData, DcId);

/// One request of the login, with what the person typed.
pub(super) enum LoginRequest {
    /// The first QR code; the step opens with the answer.
    StartQr,
    /// A new code in place of the one that expired.
    RefreshQr,
    /// The code may have been scanned.
    QrUpdates(Vec<tl_enums::Updates>),
    Phone(String),
    Code(String),
    Resend,
    /// The time until the call is over.
    CallTimer,
    Password(String),
    AskRecovery,
    RecoveryCode(String),
    /// The new password, or none from now on.
    CompleteRecovery(Option<NewCloudPassword>),
    ResetAccount,
    Email(String),
    SignUp(String, String),
    /// A login with a passkey of this device: the options, the dialog of the system, the answer.
    Passkey {
        options: Option<PasskeyOptions>,
        provider: Arc<dyn WebAuthnProvider>,
        window: usize,
    },
    /// The options for a passkey of another device.
    OtherDevice(Option<PasskeyOptions>),
    /// The other device agreed.
    OtherDeviceAgreed(DcId, Box<LoginResult>),
}

impl LoginRequest {
    /// Sent by itself: nobody waits for it, and it does not take away a click.
    const fn is_quiet(&self) -> bool {
        matches!(
            self,
            Self::RefreshQr | Self::QrUpdates(_) | Self::CallTimer | Self::OtherDeviceAgreed(..)
        )
    }
}

/// What came of a login with a passkey.
pub(super) enum PasskeyEnd {
    /// Only the options were asked.
    Options,
    /// The dialog was closed.
    Cancelled,
    User(Box<tl_types::User>),
    Password(Box<tl_types::account::Password>),
    /// It ended with this text.
    Told(String),
}

/// What the server answered; the state machine has the rest.
pub(super) enum Answer {
    Done,
    /// The masked address of the letter.
    Letter(String),
    Call(CallStatus),
    /// Whether the QR code changed.
    Token(bool),
    Passkey(Option<PasskeyOptions>, Result<PasskeyEnd, ApiError>),
}

type Outcome = Result<Answer, ApiError>;

/// A request that is on its way.
pub(super) struct LoginWork {
    request: Arc<LoginRequest>,
    rx: Receiver<(LoginStateMachine, Outcome)>,
    /// Gone with this: nothing more is sent (`Step::cancelled`).
    _wanted: oneshot::Sender<()>,
}

/// The request that runs, and what waits for it.
#[derive(Default)]
pub(super) struct LoginQueue {
    running: Option<LoginWork>,
    /// Clicked while a quiet request was on its way.
    next: Option<LoginRequest>,
    /// Came while another request was on its way.
    updates: Vec<tl_enums::Updates>,
}

impl LoginQueue {
    pub(super) const fn is_free(&self) -> bool {
        self.running.is_none()
    }

    /// Whether the password of the account is being replaced or removed right now.
    pub(super) fn changes_password(&self) -> bool {
        let running = self.running.as_ref();
        running.is_some_and(|work| matches!(*work.request, LoginRequest::CompleteRecovery(_)))
    }
}

fn told(text: &str) -> PasskeyEnd {
    PasskeyEnd::Told(text.to_owned())
}

/// `auth.finishPasskeyLogin`, and the question for the password when the account has one.
async fn finish_passkey(
    rpc: &IntroInvokerHandle,
    dc: DcId,
    assertion: &LoginResult,
) -> Result<PasskeyEnd, ApiError> {
    match passkey_rpc::finish_passkey_login_async(&*rpc.0, dc, assertion).await {
        Ok(tl_enums::auth::Authorization::Authorization(auth)) => Ok(match auth.user {
            tl_enums::User::User(user) => PasskeyEnd::User(Box::new(user)),
            tl_enums::User::Empty(_) => told("PASSKEY_USER_EMPTY"),
        }),
        Ok(tl_enums::auth::Authorization::SignUpRequired(_)) => Ok(told("PASSKEY_SIGNUP_REQUIRED")),
        Err(ApiError::Login(LoginErrorKind::SessionPasswordNeeded)) => {
            let password = rpc.0.account_get_password().await;
            let password = password.map_err(ApiError::Invocation)?;
            Ok(PasskeyEnd::Password(Box::new(password)))
        }
        Err(err) => Err(err),
    }
}

async fn passkey_options(
    rpc: &IntroInvokerHandle,
    credentials: &ApiCredentials,
    known: &Option<PasskeyOptions>,
) -> Result<PasskeyOptions, ApiError> {
    match known {
        Some(known) => Ok(known.clone()),
        None => passkey_rpc::init_passkey_login_async(&*rpc.0, credentials).await,
    }
}

/// Sends `request` and waits for the server.
async fn perform(
    request: &LoginRequest,
    login: &mut LoginStateMachine,
    rpc: &IntroInvokerHandle,
    credentials: &ApiCredentials,
    now: Instant,
) -> Outcome {
    let unix: TimeId = current_unix_time();
    match request {
        LoginRequest::StartQr => drop(login.start_qr_login(rpc, unix, Vec::new()).await?),
        LoginRequest::RefreshQr => {
            login.refresh_qr_token(rpc, unix).await?;
            return Ok(Answer::Token(true));
        }
        LoginRequest::QrUpdates(updates) => {
            let mut answer = Ok(Answer::Token(false));
            for update in updates {
                match login.on_qr_updates(rpc, update, unix).await {
                    Ok(true) => answer = Ok(Answer::Token(true)),
                    Ok(false) => {}
                    Err(err) => answer = Err(err),
                }
                if !matches!(login.step(), LoginStep::QrLogin(_)) {
                    break;
                }
            }
            return answer;
        }
        LoginRequest::Phone(phone) => drop(login.submit_phone(rpc, phone).await?),
        LoginRequest::Code(code) => drop(login.submit_code(rpc, code).await?),
        LoginRequest::Resend => drop(login.resend_code(rpc).await?),
        LoginRequest::CallTimer => {
            return login.tick_call_countdown(rpc).await.map(Answer::Call);
        }
        LoginRequest::Password(password) => {
            login.submit_password(rpc, password, now).await?;
        }
        LoginRequest::AskRecovery => {
            return login
                .request_password_recovery(rpc)
                .await
                .map(Answer::Letter);
        }
        LoginRequest::RecoveryCode(code) => {
            login.check_recovery_code(rpc, code).await?;
        }
        LoginRequest::CompleteRecovery(new) => {
            login.complete_password_recovery(rpc, new.as_ref()).await?;
        }
        LoginRequest::ResetAccount => drop(login.reset_account(rpc).await?),
        LoginRequest::Email(email) => drop(login.submit_email_setup(rpc, email).await?),
        LoginRequest::SignUp(first, last) => drop(login.submit_sign_up(rpc, first, last).await?),
        LoginRequest::Passkey {
            options,
            provider,
            window,
        } => {
            let options = passkey_options(rpc, credentials, options).await?;
            let agreed = provider.get_assertion(*window, &options.0);
            // The dialog is open for long: the person may have left the page.
            tokio::task::yield_now().await;
            let end = match agreed {
                Ok(assertion) => finish_passkey(rpc, options.1, &assertion).await,
                Err(WebAuthnErrorKind::Cancelled) => Ok(PasskeyEnd::Cancelled),
                Err(WebAuthnErrorKind::UnsignedBuild) => {
                    Ok(PasskeyEnd::Told(tr::lng_settings_passkeys_unsigned_error()))
                }
                Err(err) => Ok(PasskeyEnd::Told(err.to_string())),
            };
            return Ok(Answer::Passkey(Some(options), end));
        }
        LoginRequest::OtherDevice(options) => {
            let options = passkey_options(rpc, credentials, options).await?;
            return Ok(Answer::Passkey(Some(options), Ok(PasskeyEnd::Options)));
        }
        LoginRequest::OtherDeviceAgreed(dc, assertion) => {
            let end = finish_passkey(rpc, *dc, assertion).await;
            return Ok(Answer::Passkey(None, end));
        }
    }
    Ok(Answer::Done)
}

/// `work`, or nothing as soon as the other end of `wanted` is gone. What was clicked goes out, but a
/// request that was left must not go on: it would move the program to another data center, or send
/// one more code.
async fn while_wanted<F: Future>(work: F, mut wanted: oneshot::Receiver<()>) -> Option<F::Output> {
    let mut work = std::pin::pin!(work);
    let mut is_sent = false;
    std::future::poll_fn(move |cx| {
        if Pin::new(&mut wanted).poll(cx).is_ready() && is_sent {
            return Poll::Ready(None);
        }
        is_sent = true;
        work.as_mut().poll(cx).map(Some)
    })
    .await
}

/// Runs `work` on a thread with a runtime of its own.
fn on_a_thread<F: Future<Output = ()>>(work: impl FnOnce() -> F + Send + 'static) -> bool {
    let thread = std::thread::Builder::new().name("intro-login".to_owned());
    let spawned = thread.spawn(move || {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        if let Ok(runtime) = runtime.enable_all().build() {
            runtime.block_on(work());
        }
    });
    spawned.is_ok()
}

impl IntroWidget {
    /// Sends `request` and waits for its answer: for the offline client and for tests.
    pub(super) fn ask(&mut self, request: LoginRequest, now: Instant) -> Outcome {
        self.before_asking(&request);
        let step = self.current_step();
        let answer = self.runtime.block_on(perform(
            &request,
            &mut self.login,
            &self.invoker,
            &self.credentials,
            now,
        ));
        self.answered(&request, step, answer, now)
    }

    fn before_asking(&mut self, request: &LoginRequest) {
        if !request.is_quiet() {
            self.error.clear();
        }
        if matches!(request, LoginRequest::StartQr) {
            self.qr.reset();
        }
    }

    /// Sends `request` while the window goes on drawing. One request is on its way at a time,
    /// as with `_sentRequest` of the steps in Telegram Desktop: a click waits for a request that
    /// was not clicked, and is dropped while another click is answered.
    pub(super) fn send(&mut self, request: LoginRequest, now: Instant, ctx: &egui::Context) {
        if self.fake_rpc.is_some() {
            let _ = self.ask(request, now);
            return;
        }
        if let Some(running) = &self.work.running {
            match request {
                LoginRequest::RefreshQr => self.qr.schedule_refresh(1, now),
                LoginRequest::QrUpdates(updates) => self.work.updates.extend(updates),
                LoginRequest::CallTimer => {}
                _ if running.request.is_quiet() => self.work.next = Some(request),
                _ => {}
            }
            return;
        }
        // No request until the time is over.
        if matches!(request, LoginRequest::CallTimer)
            && matches!(self.login.step(), LoginStep::CodeInput(code) if code.call_timeout_secs > 1)
        {
            let _ = self.ask(request, now);
            return;
        }
        self.before_asking(&request);
        let (tx, rx) = channel();
        let (keep, wanted) = oneshot::channel();
        let request = Arc::new(request);
        let sent = Arc::clone(&request);
        let mut login = self.login.clone();
        let rpc = IntroInvokerHandle(Arc::clone(&self.invoker.0));
        let credentials = self.credentials.clone();
        let ctx = ctx.clone();
        let started = on_a_thread(move || async move {
            let work = perform(&sent, &mut login, &rpc, &credentials, now);
            let Some(answer) = while_wanted(work, wanted).await else {
                return;
            };
            let _ = tx.send((login, answer));
            ctx.request_repaint();
        });
        if started {
            self.work.running = Some(LoginWork {
                request,
                rx,
                _wanted: keep,
            });
        }
    }

    /// Applies the answer that came since the last frame and sends what waited for it.
    pub(super) fn poll_login_work(&mut self, now: Instant, ctx: &egui::Context) {
        let Some(running) = &self.work.running else {
            return;
        };
        let came = match running.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(came) => Some(came),
            Err(TryRecvError::Disconnected) => None,
        };
        let step = self.current_step();
        let Some(done) = self.work.running.take() else {
            return;
        };
        if let Some((login, answer)) = came {
            self.login = login;
            let _ = self.answered(&done.request, step, answer, now);
        }
        let next = self.work.next.take();
        if let Some(next) = next
            && self.current_step() == step
        {
            self.send(next, now, ctx);
        }
        // The code was scanned while something else was asked (`checkForTokenUpdate`).
        if self.work.is_free()
            && !self.work.updates.is_empty()
            && self.current_step() == IntroStep::Qr
        {
            let updates = std::mem::take(&mut self.work.updates);
            self.send(LoginRequest::QrUpdates(updates), now, ctx);
        }
    }

    /// Whether the person waits for an answer.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        let running = self.work.running.as_ref();
        running.is_some_and(|work| !work.request.is_quiet()) || self.work.next.is_some()
    }

    /// Forgets what is on its way.
    pub(super) fn drop_login_work(&mut self, now: Instant) {
        let dropped = std::mem::take(&mut self.work).running;
        let quiet = dropped.is_some_and(|work| work.request.is_quiet());
        if quiet && self.current_step() == IntroStep::Qr {
            // The code that was asked for never comes: the next one is asked at once.
            self.qr.next_refresh_at = Some(now);
        }
    }

    /// Tells the server that the code is not needed; nobody waits for the answer.
    pub(super) fn cancel_code(&self, request: tl_fns::auth::CancelCode) {
        let rpc = Arc::clone(&self.invoker.0);
        if self.fake_rpc.is_some() {
            let _ = self.runtime.block_on(rpc.auth_cancel_code(request));
            return;
        }
        on_a_thread(move || async move {
            let answer = rpc.auth_cancel_code(request);
            let _ = tokio::time::timeout(Duration::from_secs(20), answer).await;
        });
    }

    /// Shows what the server answered to `request`, which was sent from `before`.
    fn answered(
        &mut self,
        request: &LoginRequest,
        before: IntroStep,
        answer: Outcome,
        now: Instant,
    ) -> Outcome {
        use super::Animate::{Back, Forward};

        match answer {
            Ok(Answer::Token(changed)) => {
                if let LoginStep::QrLogin(qr) = self.login.step() {
                    if changed {
                        self.qr.schedule_refresh(qr.refresh_after_secs, now);
                    }
                } else {
                    self.sync_after_transition(before, Forward, now);
                }
                Ok(Answer::Token(changed))
            }
            Ok(Answer::Letter(address)) => {
                self.password.request_focus = true;
                Ok(Answer::Letter(address))
            }
            Ok(Answer::Call(status)) => Ok(Answer::Call(status)),
            Ok(Answer::Passkey(options, end)) => {
                let other = !matches!(request, LoginRequest::Passkey { .. });
                self.passkey_answered(options, end, other, now)
            }
            Ok(Answer::Done) => {
                if let LoginRequest::CompleteRecovery(new) = request {
                    self.password_news = Some(match new {
                        Some(_) => tr::lng_cloud_password_updated(),
                        None => tr::lng_cloud_password_removed(),
                    });
                }
                if matches!(request, LoginRequest::Resend) {
                    if let LoginStep::CodeInput(state) = self.login.step() {
                        self.code.prepare(state.code_length, now);
                    }
                } else {
                    self.sync_after_transition(before, Forward, now);
                }
                Ok(Answer::Done)
            }
            // Nobody asked for the call (`CodeWidget::sendCall` has no `fail`): what is typed stays.
            Err(err) if matches!(request, LoginRequest::CallTimer) => Err(err),
            Err(err) => {
                let moved = self.current_step() != before;
                match (request, &err) {
                    // The step of the QR code is open; the code did not come.
                    (LoginRequest::StartQr, _) => self.sync_after_transition(before, Forward, now),
                    (LoginRequest::ResetAccount, ApiError::Login(kind)) => {
                        if let Some(text) = self.reset_refused(kind) {
                            self.password.modal = Some(super::PasswordModal::ResetNotice(text));
                            return Err(err);
                        }
                    }
                    // The code is not good any more: another one is needed, nothing changed.
                    (
                        LoginRequest::CompleteRecovery(_),
                        ApiError::Login(
                            LoginErrorKind::RecoveryCodeInvalid
                            | LoginErrorKind::PasswordRecoveryExpired,
                        ),
                    ) => {
                        self.login.leave_new_password();
                        self.password.reset();
                    }
                    (
                        LoginRequest::RecoveryCode(_),
                        ApiError::Login(LoginErrorKind::PasswordRecoveryExpired),
                    ) => {
                        // `codeSubmitFail` calls `toPassword`.
                        self.password.reset();
                        self.password.modal = Some(super::PasswordModal::CantEmailForgot);
                        return Err(err);
                    }
                    _ if moved => self.sync_after_transition(before, Back, now),
                    _ => {}
                }
                self.handle_api_error(&err, now);
                Err(err)
            }
        }
    }

    /// Why the account is not deleted now.
    fn reset_refused(&self, kind: &LoginErrorKind) -> Option<String> {
        let phone = match self.login.step() {
            LoginStep::PasswordCheck { phone, .. } => self.phone.format_phone_display(phone),
            _ => String::new(),
        };
        match kind {
            LoginErrorKind::TwoFaConfirmWait { seconds } => {
                Some(super::format_reset_confirm_wait(&phone, *seconds))
            }
            LoginErrorKind::TwoFaRecentConfirm => Some(tr::lng_signin_reset_cancelled()),
            _ => None,
        }
    }

    /// The options of a passkey, while the server takes them.
    pub(super) fn known_passkey_options(&mut self, now: Instant) -> Option<PasskeyOptions> {
        let (options, at, dc) = self.passkey_login_cache.as_ref()?;
        let good_for = Duration::from_millis(u64::from(options.timeout_ms));
        if now.duration_since(*at) < good_for {
            return Some((options.clone(), *dc));
        }
        self.passkey_login_cache = None;
        None
    }

    fn passkey_answered(
        &mut self,
        options: Option<PasskeyOptions>,
        end: Result<PasskeyEnd, ApiError>,
        other_device: bool,
        now: Instant,
    ) -> Outcome {
        if let Some((data, dc)) = &options
            && self.known_passkey_options(now).is_none()
        {
            self.passkey_login_cache = Some((data.clone(), now, *dc));
        }
        let failed = match end {
            Ok(PasskeyEnd::Cancelled) => return Ok(Answer::Done),
            Ok(PasskeyEnd::Options) => {
                let Some((data, _)) = options else {
                    return Ok(Answer::Done);
                };
                return self.begin_other_device(&data).map(|()| Answer::Done);
            }
            Ok(PasskeyEnd::User(user)) => {
                self.passkey_user = Some(user);
                None
            }
            Ok(PasskeyEnd::Password(password)) => {
                // The same step as after a code: "Forgot password?" and "Reset account" work.
                let before = self.current_step();
                self.login.enter_password_after_passkey(&password);
                self.sync_after_transition(before, super::Animate::Forward, now);
                self.after_passkey = true;
                None
            }
            Ok(PasskeyEnd::Told(text)) => {
                self.error.clone_from(&text);
                Some(ApiError::ServerError(text))
            }
            Err(err) => {
                self.handle_api_error(&err, now);
                Some(err)
            }
        };
        self.passkey_login_cache = None;
        if other_device {
            self.other_device_answered(failed.is_none());
        }
        failed.map_or(Ok(Answer::Done), Err)
    }
}
