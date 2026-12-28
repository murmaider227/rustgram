//! Local Passcode setup, verification, strength meter, and Auto-Lock timeout settings.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_local_passcode.cpp`,
//! `Telegram/SourceFiles/boxes/auto_lock_box.cpp`, and
//! `Telegram/SourceFiles/ui/widgets/passcode_strength_meter.cpp`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{
    Color32, ColorImage, Context, CornerRadius, Id, Pos2, Rect, Sense, TextureHandle,
    TextureOptions, Ui, Vec2,
};
use tg_core::{CoreSettings, GlobalConfig};
use tg_crypto::{LOCAL_ENCRYPT_SALT_SIZE, const_time_eq, create_local_key, random_bytes};
use tg_lang::tr;
use tg_platform::windows_hello::{
    WinRtWindowsHelloVerifier, WindowsHelloAvailability, WindowsHelloResult, WindowsHelloVerifier,
};
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, InputFieldStyle, RoundButtonStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::buttons::{IconButton, RoundButton};
use tg_ui::widgets::input_field::{InputField, select_all, submitted};

use tg_app_core::core_types::platform_call::{
    PLATFORM_CALL_REPAINT_INTERVAL, PlatformCall, PlatformCallState,
};

use super::backend::AUTO_LOCK_PRESETS_SECS;
use super::boxes::{BoxButton, Pressed, SettingsBox, box_error, box_row, confirm_box};
use super::widgets::{
    SettingsIconKind, settings_divider_text, settings_radio_row, settings_row, settings_toggle_row,
};

/// Grace period after scheduled lock deadline to catch system sleep/wake (`kAutoLockTimeoutLateMs`).
pub const AUTO_LOCK_TIMEOUT_LATE_MS: u64 = 3_000;

/// Callback type verifying a candidate passcode against `tdata` (`AccountManager::check_local_passcode`).
pub type PasscodeVerifierFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Who may change or remove the passcode: somebody who typed it, or whom the system knows
/// (`Storage::PasscodeVerification`).
#[derive(Clone, PartialEq, Eq)]
pub enum PasscodeProof {
    /// There is no passcode yet.
    NotNeeded,
    /// The passcode that is stored now.
    Typed(String),
    /// Windows Hello said who it is. Counts only while "Unlock with Windows Hello" is on.
    System,
}

/// Without the passcode: it does not belong into a log.
impl std::fmt::Debug for PasscodeProof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotNeeded => "NotNeeded",
            Self::Typed(_) => "Typed",
            Self::System => "System",
        })
    }
}

/// Passcode mutation emitted by the Local Passcode Settings UI to be persisted in `tdata`
/// through `AccountManager`.
#[derive(Clone, PartialEq, Eq)]
pub enum LocalPasscodeCommand {
    /// Create a new passcode or change an existing one.
    Set {
        /// Who asks for it.
        proof: PasscodeProof,
        /// New passcode to wrap the local storage key with.
        new_passcode: String,
    },
    /// Remove the configured passcode.
    Remove {
        /// Who asks for it.
        proof: PasscodeProof,
    },
}

/// Without the passcodes.
impl std::fmt::Debug for LocalPasscodeCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (name, proof) = match self {
            Self::Set { proof, .. } => ("Set", proof),
            Self::Remove { proof } => ("Remove", proof),
        };
        f.debug_tuple(name).field(proof).finish()
    }
}

/// Idle auto-lock controller porting `Core::Application::checkAutoLock`
/// (`Telegram/SourceFiles/core/application.cpp:1515-1555`).
#[derive(Debug, Default, Clone)]
pub struct AutoLockController {
    should_lock_at: Option<Instant>,
    last_timeout_secs: i32,
    /// The last input the program saw itself (`Application::_lastNonIdleTime`).
    last_input: Option<Instant>,
}

impl AutoLockController {
    /// Creates a fresh auto-lock controller.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            should_lock_at: None,
            last_timeout_secs: 0,
            last_input: None,
        }
    }

    /// Resets any pending lock deadline (called on unlock, passcode change, or timeout edit).
    pub fn reset(&mut self) {
        self.should_lock_at = None;
    }

    /// How long nobody touched the computer. Where the system does not say (Linux), it is the time
    /// without input in any window of the program (`Application::lastNonIdleTime`).
    pub fn idle(&mut self, ctx: &Context, now: Instant) -> Option<Duration> {
        let windows: Vec<_> = ctx.input(|i| i.raw.viewports.keys().copied().collect());
        let has_input = |id| ctx.input_for(id, |i| !i.events.is_empty());
        if self.last_input.is_none() || windows.into_iter().any(has_input) {
            self.last_input = Some(now);
        }
        let own = self.last_input.map(|at| now.saturating_duration_since(at));
        tg_platform::system_info::idle_time().or(own)
    }

    /// Evaluates whether the application should auto-lock now given an explicit `idle` duration
    /// (deterministic entry point for unit tests and live runtime).
    pub fn check_with_idle(
        &mut self,
        has_passcode: bool,
        is_locked: bool,
        auto_lock_secs: i32,
        idle: Option<Duration>,
        now: Instant,
    ) -> bool {
        if !has_passcode || is_locked || auto_lock_secs <= 0 {
            self.should_lock_at = None;
            self.last_timeout_secs = auto_lock_secs;
            return false;
        }
        if self.last_timeout_secs != auto_lock_secs {
            self.last_timeout_secs = auto_lock_secs;
            self.should_lock_at = None;
        }

        let limit = Duration::from_secs(auto_lock_secs as u64);
        let late_grace = Duration::from_millis(AUTO_LOCK_TIMEOUT_LATE_MS);

        if let Some(deadline) = self.should_lock_at
            && now > deadline + late_grace
        {
            self.should_lock_at = None;
            return true;
        }

        let Some(idle_dur) = idle else {
            return false;
        };
        if idle_dur >= limit {
            self.should_lock_at = None;
            return true;
        }

        let remaining = limit.saturating_sub(idle_dur);
        self.should_lock_at = Some(now + remaining);
        false
    }
}

/// Salted local passcode digest derived via `tg-crypto::create_local_key` (PBKDF2-HMAC-SHA512).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPasscodeHash {
    /// 32-byte random salt (`LOCAL_ENCRYPT_SALT_SIZE`).
    pub salt: [u8; LOCAL_ENCRYPT_SALT_SIZE],
    /// Derived 256-byte local storage key bytes (first 32 bytes compared in constant time).
    pub digest: [u8; 32],
}

impl LocalPasscodeHash {
    /// Derives a salted passcode hash using `tg_crypto::create_local_key`.
    #[must_use]
    pub fn derive(passcode: &str) -> Self {
        let mut salt = [0u8; LOCAL_ENCRYPT_SALT_SIZE];
        random_bytes(&mut salt);
        Self::derive_with_salt(passcode, salt)
    }

    /// Deterministically derives a hash from `passcode` and an explicit 32-byte `salt`.
    #[must_use]
    pub fn derive_with_salt(passcode: &str, salt: [u8; LOCAL_ENCRYPT_SALT_SIZE]) -> Self {
        let key = create_local_key(passcode.as_bytes(), &salt);
        let mut digest = [0u8; 32];
        digest.copy_from_slice(&key.data()[..32]);
        Self { salt, digest }
    }

    /// Verifies `candidate` in constant time using [`tg_crypto::const_time_eq`].
    #[must_use]
    pub fn verify(&self, candidate: &str) -> bool {
        let derived = Self::derive_with_salt(candidate, self.salt);
        const_time_eq(&self.digest, &derived.digest)
    }
}

/// Active screen mode inside Local Passcode settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LocalPasscodeStep {
    /// The rows of a passcode that is set (`LocalPasscodeManage`). Without one it is
    /// [`Self::Create`].
    #[default]
    Overview,
    /// Creating a new passcode (first time).
    Create,
    /// Verifying existing passcode before managing/changing/disabling.
    VerifyCurrent,
    /// Changing passcode after verification.
    Change,
    /// Confirming passcode removal.
    DisableConfirm,
}

/// A field of the pages where a passcode is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasscodeField {
    /// The current or the new passcode.
    First,
    /// The new passcode once more.
    Again,
}

/// Persistent state for Local Passcode settings.
#[derive(Clone, Default)]
pub struct LocalPasscodeState {
    /// Stored salted hash when a local passcode is enabled (mock / in-memory fallback).
    pub stored_hash: Option<LocalPasscodeHash>,
    /// Whether `tdata` reports an active local passcode (live mode).
    pub external_enabled: bool,
    /// Optional verifier backed by `AccountManager::check_local_passcode` in live mode.
    external_verifier: Option<PasscodeVerifierFn>,
    /// The passcode belongs to `tdata`: only its storage says whether a change worked.
    is_stored: bool,
    /// Who opened the page, kept only while it is managed.
    proof: Option<PasscodeProof>,
    /// Whether the user has verified the current passcode in this settings visit.
    pub unlocked_for_manage: bool,
    /// Active workflow step.
    pub step: LocalPasscodeStep,
    /// Current / verify input buffer.
    pub current_input: String,
    /// New passcode input buffer.
    pub new_input: String,
    /// Confirm new passcode input buffer.
    pub confirm_input: String,
    /// Validation error message.
    pub error: Option<String>,
    /// The field that is red (`MaskedInputField::showError`).
    red_field: Option<PasscodeField>,
    /// The passcode was turned off, or nobody was there for a minute: the page closes.
    leaves: bool,
    /// The fields of the page drawn last.
    field_ids: Option<(Id, Option<Id>)>,
    /// When somebody used the open page the last time (`PasscodeCountdown`).
    used_at: Option<f64>,
    /// Whether the box of the auto-lock is open.
    pub editing_auto_lock: bool,
    /// The time typed there is none: its field is red.
    auto_lock_error: bool,
    /// The place of a link that is not opened yet.
    link: Option<String>,
    /// Custom auto-lock `HH:MM` text input (`AutoLockBox`).
    pub custom_auto_lock_hhmm: String,
    /// Monotonic clock milliseconds for backoff simulation/testing.
    pub last_tick_ms: i64,
    /// Injectable Windows Hello verifier (`WinRtWindowsHelloVerifier` in production, fake in tests).
    windows_hello_verifier: Option<Arc<dyn WindowsHelloVerifier>>,
    /// Cached Windows Hello availability once queried.
    pub windows_hello_availability: Option<WindowsHelloAvailability>,
    /// The page was drawn since it was locked.
    was_shown: bool,
    /// Native window handle used to anchor Windows Hello prompts (`0` in headless/tests).
    pub window_hwnd: isize,
    /// Windows Hello prompt in flight on a worker thread.
    hello_pending: Option<PlatformCall<Result<WindowsHelloResult, String>>>,
    /// Asks the system whether it can say who is there (`base::SystemUnlockStatus`).
    hello_check: Option<PlatformCall<WindowsHelloAvailability>>,
}

impl std::fmt::Debug for LocalPasscodeState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalPasscodeState")
            .field("has_stored_hash", &self.stored_hash.is_some())
            .field("external_enabled", &self.external_enabled)
            .field("has_external_verifier", &self.external_verifier.is_some())
            .field("unlocked_for_manage", &self.unlocked_for_manage)
            .field("step", &self.step)
            .field("error", &self.error)
            .field("editing_auto_lock", &self.editing_auto_lock)
            .field("last_tick_ms", &self.last_tick_ms)
            .finish()
    }
}

impl LocalPasscodeState {
    /// Returns `true` if a local passcode is currently configured.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.external_enabled || self.stored_hash.is_some()
    }

    /// Synchronizes passcode status and verifier from live `tdata` (`AccountManager`).
    pub fn sync_from_tdata(&mut self, has_passcode: bool, verifier: Option<PasscodeVerifierFn>) {
        self.is_stored = true;
        self.external_enabled = has_passcode;
        self.external_verifier = verifier;
        if !has_passcode {
            self.stored_hash = None;
            self.proof = None;
            self.unlocked_for_manage = false;
        }
    }

    /// Clears sensitive in-memory verified passcode and locks the management screen.
    pub fn clear_manage_session(&mut self) {
        self.proof = None;
        self.unlocked_for_manage = false;
        // An answer of the system that comes now is not for the next visitor.
        self.hello_pending = None;
        self.current_input.clear();
        self.new_input.clear();
        self.confirm_input.clear();
        self.editing_auto_lock = false;
        self.error = None;
        self.red_field = None;
        self.used_at = None;
        self.auto_lock_error = false;
        self.was_shown = false;
        self.step = LocalPasscodeStep::Overview;
    }

    /// The page is not on screen any more: whoever opens it next is asked for the passcode
    /// (`LocalPasscodeManage`, `LocalPasscodeCheckId`), and nothing typed there is kept.
    pub(super) fn left(&mut self) {
        if self.was_shown {
            self.clear_manage_session();
        }
    }

    /// Goes back inside the page: from the change to the rows. `false` when the page closes.
    pub(super) fn step_back(&mut self) -> bool {
        if self.step != LocalPasscodeStep::Change || !self.unlocked_for_manage {
            return false;
        }
        self.clear_fields();
        self.step = LocalPasscodeStep::Overview;
        true
    }

    /// Whether the page is to be closed, once (`LocalPasscodeManage::leaveArea`).
    pub(super) fn take_leaves(&mut self) -> bool {
        std::mem::take(&mut self.leaves)
    }

    fn clear_fields(&mut self) {
        self.new_input.clear();
        self.confirm_input.clear();
        self.error = None;
        self.red_field = None;
    }

    /// The storage did what `command` asks for: a new passcode leads to its rows, without one the
    /// page closes.
    pub fn change_stored(&mut self, command: &LocalPasscodeCommand) {
        match command {
            LocalPasscodeCommand::Set { new_passcode, .. } => {
                self.clear_fields();
                self.proof = Some(PasscodeProof::Typed(new_passcode.clone()));
                self.unlocked_for_manage = true;
                self.used_at = None;
                self.step = LocalPasscodeStep::Overview;
            }
            LocalPasscodeCommand::Remove { .. } => {
                self.clear_manage_session();
                self.leaves = true;
            }
        }
    }

    /// Whether nobody did anything for a minute on a page that holds the passcode
    /// (`kPasscodeSectionTimeout`): it closes then.
    fn is_left_alone(&mut self, ctx: &Context) -> bool {
        const TIMEOUT: f64 = 60.0;
        let (now, is_used) = ctx.input(|i| {
            let used = i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::PointerButton { pressed: true, .. }
                        | egui::Event::Key { pressed: true, .. }
                )
            });
            (i.time, used)
        });
        let since = *self.used_at.get_or_insert(now);
        if is_used {
            self.used_at = Some(now);
        }
        let left = TIMEOUT - (now - since);
        if left > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(left));
        }
        left <= 0.0
    }

    /// Opens the box of the auto-lock with the time there is.
    fn open_auto_lock(&mut self, seconds: i32) {
        let minutes = seconds / 60;
        self.custom_auto_lock_hhmm = format!("{}:{:02}", minutes / 60, minutes % 60);
        self.auto_lock_error = false;
        self.editing_auto_lock = true;
    }

    /// Opens what a link `tg://settings/privacy/passcode/…` leads to; the passcode is asked first.
    pub fn follow_link(&mut self, place: &str) {
        self.link = Some(place.to_owned());
    }

    fn open_link(&mut self, core: &CoreSettings) {
        let Some(place) = self.link.take() else {
            return;
        };
        self.error = None;
        if place.ends_with("/change") {
            self.step = LocalPasscodeStep::Change;
        } else if place.ends_with("/disable") {
            self.step = LocalPasscodeStep::DisableConfirm;
        } else if place.ends_with("/auto-lock") {
            self.open_auto_lock(core.auto_lock);
        }
    }

    /// The storage refused the change: what was stored before still is, and it is told why.
    /// A proof that `is_wrong` is asked for again (`SetPasscodeResult::NeedsVerification`).
    pub fn change_refused(&mut self, err: &str, is_wrong: bool) {
        if is_wrong {
            self.clear_manage_session();
            // The page is on screen.
            self.was_shown = true;
            self.error = Some(tr::lng_passcode_wrong());
        } else {
            tracing::warn!(error = err, "the local passcode could not be stored");
            self.error = Some(tg_lang::hardcoded::secure_save_error().to_owned());
        }
    }

    /// Verifies a candidate passcode with tdesktop exponential backoff (`GlobalConfig::passcode_can_try`).
    pub fn try_verify(
        &mut self,
        candidate: &str,
        global: &mut GlobalConfig,
        now_ms: i64,
    ) -> Result<(), String> {
        if !global.passcode_can_try(now_ms) {
            return Err(tr::lng_flood_error());
        }
        let ok = if let Some(verifier) = &self.external_verifier {
            verifier(candidate)
        } else if let Some(hash) = &self.stored_hash {
            hash.verify(candidate)
        } else {
            return Ok(());
        };
        if ok {
            global.passcode_bad_tries = 0;
            self.unlocked_for_manage = true;
            self.proof = Some(PasscodeProof::Typed(candidate.to_owned()));
            Ok(())
        } else {
            global.passcode_bad_tries += 1;
            global.passcode_last_try_ms = now_ms;
            Err(tr::lng_passcode_wrong())
        }
    }

    /// What is wrong with a new passcode (`PasscodeBox::save`).
    fn check_new(new_pass: &str, confirm: &str) -> Result<(), String> {
        if new_pass.is_empty() {
            return Err(String::new());
        }
        if new_pass != confirm {
            return Err(tr::lng_passcode_differ());
        }
        Ok(())
    }

    /// Asks for the typed passcode to be stored. A stored one stays until the storage took the
    /// new one ([`Self::sync_from_tdata`]) or refused it ([`Self::change_refused`]): only then is
    /// anything told.
    fn save_new(&mut self, global: &mut GlobalConfig, out: &mut LocalPasscodeOutput) {
        let (new, again) = (self.new_input.clone(), self.confirm_input.clone());
        self.error = None;
        if new.is_empty() {
            self.red_field = Some(PasscodeField::First);
            return;
        }
        if again.is_empty() {
            self.red_field = Some(PasscodeField::Again);
            return;
        }
        if let Err(error) = Self::check_new(&new, &again) {
            self.red_field = Some(PasscodeField::Again);
            self.error = Some(error); // local error: a check of what was typed
            return;
        }
        if matches!(&self.proof, Some(PasscodeProof::Typed(old)) if *old == new) {
            self.red_field = Some(PasscodeField::First);
            self.error = Some(tr::lng_passcode_is_same());
            return;
        }
        let command = LocalPasscodeCommand::Set {
            proof: self.proof(),
            new_passcode: new.clone(),
        };
        out.command = Some(command.clone());
        if self.is_stored {
            return;
        }
        if self.apply_new_passcode(&new, &again, global).is_ok() {
            self.change_stored(&command);
        }
    }

    /// Asks for the passcode to be removed, as [`Self::save_new`].
    fn remove(
        &mut self,
        core: &mut CoreSettings,
        global: &mut GlobalConfig,
        out: &mut LocalPasscodeOutput,
    ) {
        self.error = None;
        self.step = LocalPasscodeStep::Overview;
        let command = LocalPasscodeCommand::Remove {
            proof: self.proof(),
        };
        out.command = Some(command.clone());
        if !self.is_stored {
            self.disable_passcode(core, global);
            self.change_stored(&command);
        }
    }

    fn proof(&self) -> PasscodeProof {
        self.proof.clone().unwrap_or(PasscodeProof::NotNeeded)
    }

    /// Sets or changes the local passcode after validation.
    pub fn apply_new_passcode(
        &mut self,
        new_pass: &str,
        confirm: &str,
        global: &mut GlobalConfig,
    ) -> Result<(), String> {
        Self::check_new(new_pass, confirm)?;
        self.stored_hash = Some(LocalPasscodeHash::derive(new_pass));
        self.unlocked_for_manage = true;
        global.passcode_bad_tries = 0;
        Ok(())
    }

    /// Removes the local passcode and resets system unlock (`RemovePasscode` in `settings_local_passcode.cpp`).
    pub fn disable_passcode(&mut self, core: &mut CoreSettings, global: &mut GlobalConfig) {
        self.stored_hash = None;
        self.external_enabled = false;
        self.proof = None;
        self.unlocked_for_manage = false;
        core.system_unlock_enabled = false;
        global.passcode_bad_tries = 0;
    }

    /// Injects a [`WindowsHelloVerifier`] (production WinRT or fake in tests).
    pub fn set_windows_hello_verifier(&mut self, verifier: Arc<dyn WindowsHelloVerifier>) {
        self.windows_hello_verifier = Some(verifier);
        self.windows_hello_availability = None;
        // What the one before is still asked does not count for this one.
        self.hello_check = None;
    }

    /// Updates the native Win32 HWND used to parent Windows Hello consent dialogs.
    pub fn set_window_hwnd(&mut self, hwnd: isize) {
        self.window_hwnd = hwnd;
    }

    fn active_windows_hello_verifier(&self) -> Arc<dyn WindowsHelloVerifier> {
        self.windows_hello_verifier
            .clone()
            .unwrap_or_else(|| Arc::new(WinRtWindowsHelloVerifier::new()))
    }

    /// Queries and caches Windows Hello availability through the configured verifier.
    pub fn refresh_windows_hello_availability(&mut self) -> WindowsHelloAvailability {
        let verifier = self.active_windows_hello_verifier();
        let avail = verifier
            .check_availability()
            .unwrap_or(WindowsHelloAvailability::Unavailable);
        self.windows_hello_availability = Some(avail);
        avail
    }

    /// Opens a Windows Hello prompt (`UserConsentVerifier`) on a worker thread to unlock the
    /// Local Passcode management screen; [`Self::poll_windows_hello_unlock`] collects the verdict.
    ///
    /// Returns `Ok(false)` when no passcode is set or a prompt is already open.
    pub fn start_windows_hello_unlock(
        &mut self,
        core: &CoreSettings,
        repaint: Option<egui::Context>,
    ) -> Result<bool, String> {
        if !self.is_enabled() || self.hello_pending.is_some() {
            return Ok(false);
        }
        if !core.system_unlock_enabled {
            return Err("the system may not unlock".to_owned());
        }
        let verifier = self.active_windows_hello_verifier();
        let hwnd = self.window_hwnd;
        let prompt = tr::lng_passcode_winhello_unlock();
        self.error = None;
        self.hello_pending = Some(PlatformCall::spawn(
            "winhello-settings",
            repaint,
            move || {
                verifier
                    .request_verification(hwnd, &prompt)
                    .map_err(|e| e.to_string())
            },
        ));
        Ok(true)
    }

    /// Returns `true` while a Windows Hello prompt is open.
    #[must_use]
    pub const fn is_windows_hello_pending(&self) -> bool {
        self.hello_pending.is_some()
    }

    /// Collects the verdict of the prompt opened by [`Self::start_windows_hello_unlock`]:
    /// `None` while it is open, `Some(Ok(()))` once the management screen is unlocked.
    pub fn poll_windows_hello_unlock(
        &mut self,
        global: &mut GlobalConfig,
    ) -> Option<Result<(), String>> {
        let outcome = match self.hello_pending.as_ref()?.poll() {
            PlatformCallState::Pending => return None,
            PlatformCallState::Done(outcome) => outcome,
            PlatformCallState::Lost => Err("the prompt closed unexpectedly".to_owned()),
        };
        self.hello_pending = None;
        Some(self.apply_windows_hello_outcome(outcome, global))
    }

    /// Blocks up to `timeout` for the open Windows Hello prompt (tests only, never a UI frame).
    #[doc(hidden)]
    pub fn wait_windows_hello_unlock(
        &mut self,
        timeout: Duration,
        global: &mut GlobalConfig,
    ) -> Option<Result<(), String>> {
        let outcome = match self.hello_pending.as_ref()?.wait(timeout) {
            PlatformCallState::Pending => return None,
            PlatformCallState::Done(outcome) => outcome,
            PlatformCallState::Lost => Err("the prompt closed unexpectedly".to_owned()),
        };
        self.hello_pending = None;
        Some(self.apply_windows_hello_outcome(outcome, global))
    }

    fn apply_windows_hello_outcome(
        &mut self,
        outcome: Result<WindowsHelloResult, String>,
        global: &mut GlobalConfig,
    ) -> Result<(), String> {
        match outcome {
            Ok(WindowsHelloResult::Verified) => {
                global.passcode_bad_tries = 0;
                self.unlocked_for_manage = true;
                self.proof = Some(PasscodeProof::System);
                self.error = None;
                Ok(())
            }
            Ok(WindowsHelloResult::RetriesExhausted) => {
                self.error = Some(tr::lng_flood_error());
                Err(tr::lng_flood_error())
            }
            // The passcode can be typed: nothing is told (`systemUnlockDone`).
            Ok(other) => Err(format!("{other:?}")),
            Err(err) => {
                tracing::warn!(error = %err, "Windows Hello failed");
                Err(err)
            }
        }
    }

    /// Whether the system can say who is there. It is asked once in the background: the answer can
    /// take a while.
    fn system_unlock_available(&mut self, ctx: &Context) -> bool {
        if let Some(known) = self.windows_hello_availability {
            return known.is_available();
        }
        let Some(check) = &self.hello_check else {
            let verifier = self.active_windows_hello_verifier();
            let repaint = Some(ctx.clone());
            self.hello_check = Some(PlatformCall::spawn("winhello-status", repaint, move || {
                verifier.check_availability().unwrap_or_default()
            }));
            return false;
        };
        let answer = match check.poll() {
            PlatformCallState::Pending => {
                ctx.request_repaint_after(PLATFORM_CALL_REPAINT_INTERVAL);
                return false;
            }
            PlatformCallState::Done(answer) => answer,
            PlatformCallState::Lost => WindowsHelloAvailability::Unavailable,
        };
        self.hello_check = None;
        self.windows_hello_availability = Some(answer);
        answer.is_available()
    }
}

/// Parses a custom auto-lock `"HH:MM"` string into seconds (`AutoLockBox::collect`).
#[must_use]
pub fn parse_auto_lock_hhmm(input: &str) -> Option<i32> {
    let (h_str, m_str) = input.trim().split_once(':')?;
    let hours = h_str.trim().parse::<i32>().ok()?;
    let mins = m_str.trim().parse::<i32>().ok()?;
    if hours < 0 || !(0..60).contains(&mins) {
        return None;
    }
    let total = hours.saturating_mul(3600).saturating_add(mins * 60);
    (total > 0).then_some(total)
}

/// Formats an auto-lock timeout in seconds into a localized string (e.g. `"1 hour"`, `"5 minutes"`, `"0:10"`).
#[must_use]
pub fn format_auto_lock(seconds: i32) -> String {
    match seconds {
        60 => tr::lng_minutes(1),
        300 => tr::lng_minutes(5),
        3600 => tr::lng_hours(1),
        18000 => tr::lng_hours(5),
        s if s <= 0 => tr::lng_settings_cloud_password_off(),
        s => {
            let h = s / 3600;
            let m = (s % 3600) / 60;
            if h > 0 && m == 0 {
                tr::lng_hours(i64::from(h))
            } else if h == 0 {
                tr::lng_minutes(i64::from(m))
            } else {
                tr::lng_passcode_autolock_hours_minutes(&h.to_string(), &m.to_string())
            }
        }
    }
}

/// The name of the row of the auto-lock: whether the whole computer counts, or only the input the
/// program sees (`LastUserInputTimeSupported`).
#[must_use]
pub fn auto_lock_title() -> String {
    if tg_platform::system_info::idle_time().is_some() {
        tr::lng_passcode_autolock_away()
    } else {
        tr::lng_passcode_autolock_inactive()
    }
}

/// Output emitted by [`render_local_passcode_section`].
#[derive(Debug, Clone, Default)]
pub struct LocalPasscodeOutput {
    /// Persistence command to re-encrypt `tdata/key_datas` via `AccountManager`.
    pub command: Option<LocalPasscodeCommand>,
}

/// `LocalPasscodeManage::confirmDisable`.
fn show_disable_box(
    ctx: &Context,
    state: &mut LocalPasscodeState,
    core: &mut CoreSettings,
    global: &mut GlobalConfig,
    colors: &dyn Colors,
    out: &mut LocalPasscodeOutput,
) {
    let pressed = confirm_box(
        ctx,
        "passcode_disable",
        "",
        &tr::lng_settings_passcode_disable_sure(),
        BoxButton::attention(tr::lng_settings_auto_night_disable()),
        |_| {},
        colors,
    );
    if pressed == Pressed::Button(0) {
        state.remove(core, global, out);
    } else if pressed != Pressed::Nothing {
        state.step = LocalPasscodeStep::Overview;
    }
}

/// `AutoLockBox`: a click on a period saves it, a time of one's own is saved with "Save".
fn show_auto_lock_box(
    ctx: &Context,
    state: &mut LocalPasscodeState,
    core: &mut CoreSettings,
    colors: &dyn Colors,
) {
    let mut chosen = core.auto_lock;
    let title = tr::lng_passcode_autolock();
    let pressed = SettingsBox::new("passcode_auto_lock", title)
        .narrow()
        .button(BoxButton::new(tr::lng_box_ok()))
        .show(
            ctx,
            colors,
            |_| {},
            |ui| {
                for &seconds in &AUTO_LOCK_PRESETS_SECS {
                    let label = format_auto_lock(seconds);
                    settings_radio_row(ui, &mut chosen, seconds, &label, true, colors);
                }
                ui.add_space(6.0);
                box_row(ui, |ui| {
                    let style = InputFieldStyle::default_input(colors);
                    let typed = &mut state.custom_auto_lock_hhmm;
                    // `kDefaultCustom`.
                    let field = InputField::single_line("autolock_custom", typed, "10:00", style)
                        .error(state.auto_lock_error)
                        .show(ui);
                    if field.changed() {
                        state.auto_lock_error = false;
                    }
                });
                ui.add_space(8.0);
            },
        );
    if pressed == Pressed::Button(0) {
        let typed = parse_auto_lock_hhmm(&state.custom_auto_lock_hhmm);
        state.auto_lock_error = typed.is_none();
        chosen = typed.unwrap_or(chosen);
    }
    let is_wrong = pressed == Pressed::Button(0) && state.auto_lock_error;
    let is_saved = chosen != core.auto_lock || pressed == Pressed::Button(0);
    if is_saved && !is_wrong {
        core.auto_lock = chosen;
        state.editing_auto_lock = false;
    } else if pressed.closes(1) {
        state.editing_auto_lock = false;
    }
}

/// The lock of the pages where a passcode is typed (`local_passcode_enter.tgs`): it moves once when
/// the page opens (`anim::repeat::once`).
fn paint_lock(ui: &mut Ui) {
    const LOCK_TGS: &[u8] = include_bytes!("../../assets/animations/local_passcode_enter.tgs");
    /// The picture shown now, and since when the page is open.
    #[derive(Clone)]
    struct Shown {
        texture: TextureHandle,
        frame: u32,
        since: f64,
        drawn: u64,
    }
    thread_local! {
        static LOCK: Option<tg_lottie::Instance> =
            tg_lottie::Instance::from_bytes(LOCK_TGS, None).ok();
    }
    let size = st::normal_box_lottie_size;
    let size = Vec2::new(size.width.scaled() as f32, size.height.scaled() as f32);
    let (place, _) = ui.allocate_exact_size(size, Sense::hover());
    let ctx = ui.ctx().clone();
    let key = Id::unique("tg_passcode_lock_icon");
    let side = (size.x * ctx.pixels_per_point()).round().max(1.0) as u32;
    LOCK.with(|lock| {
        let Some(lock) = lock else {
            return;
        };
        let draw = |frame: u32| {
            let mut buffer = tg_lottie::FrameBuffer::new(tg_lottie::Size::new(side, side));
            lock.render_to_prepared(&mut buffer, frame);
            let pixels = [buffer.width as usize, buffer.height as usize];
            ColorImage::from_rgba_premultiplied(pixels, &buffer.data)
        };
        let now = ctx.input(|i| i.time);
        let pass = ctx.cumulative_frame_nr();
        let last = lock.frames_count().saturating_sub(1);
        let mut shown = ctx.data(|d| d.get_temp::<Shown>(key)).unwrap_or_else(|| {
            let texture = ctx.load_texture("tg_passcode_lock", draw(0), TextureOptions::LINEAR);
            Shown {
                texture,
                frame: 0,
                since: now,
                drawn: pass,
            }
        });
        if shown.drawn + 1 < pass {
            shown.since = now;
        }
        shown.drawn = pass;
        let frame = ((now - shown.since) * lock.frame_rate().max(1.0)) as u32;
        let frame = frame.min(last);
        if frame < last {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        if frame != shown.frame || shown.texture.size()[0] != side as usize {
            shown.texture.set(draw(frame), TextureOptions::LINEAR);
            shown.frame = frame;
        }
        let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter()
            .image(shown.texture.id(), place, whole, Color32::WHITE);
        ctx.data_mut(|d| d.insert_temp(key, shown));
    });
}

/// A line of text in the middle of the page.
fn centered_text(ui: &mut Ui, text: &str, font: tg_ui::tg_style::Font, color: Color32, width: f32) {
    let text = egui::RichText::new(text)
        .font(font_id_from_style(font))
        .color(color);
    ui.scope(|ui| {
        ui.set_max_width(width);
        ui.add(egui::Label::new(text).halign(egui::Align::Center));
    });
}

/// What was pressed on a page where a passcode is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entered {
    Nothing,
    Passcode,
    System,
}

/// The page where a passcode is created, typed or changed (`LocalPasscodeEnter::setupContent`).
fn show_enter_page(
    ui: &mut Ui,
    state: &mut LocalPasscodeState,
    step: LocalPasscodeStep,
    has_system: bool,
    colors: &dyn Colors,
) -> Entered {
    let is_check = step == LocalPasscodeStep::VerifyCurrent;
    let (title, first_hint, button) = match step {
        LocalPasscodeStep::Create => (
            tr::lng_passcode_create_title(),
            tr::lng_passcode_enter_first(),
            tr::lng_passcode_create_button(),
        ),
        LocalPasscodeStep::VerifyCurrent => (
            tr::lng_passcode_check_title(),
            tr::lng_passcode_enter(),
            tr::lng_passcode_check_button(),
        ),
        _ => (
            tr::lng_passcode_change_title(),
            tr::lng_passcode_enter(),
            tr::lng_passcode_change_button(),
        ),
    };
    let skip = st::default_vertical_list_skip.scaled() as f32;
    let field_style = InputFieldStyle::from_tg(&st::setting_local_passcode_input_field, colors);
    let width = st::setting_local_passcode_input_field.width.scaled() as f32;
    let sub_text = colors.color("windowSubTextFg");
    let mut entered = Entered::Nothing;
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let icon_padding = st::setting_local_passcode_icon_padding;
        ui.add_space(icon_padding.top.scaled() as f32);
        paint_lock(ui);
        ui.add_space(icon_padding.bottom.scaled() as f32 + skip);

        let padding = st::change_phone_title_padding;
        ui.add_space(padding.top.scaled() as f32);
        let font = st::change_phone_title.style.font;
        centered_text(ui, &title, font, colors.color("boxTitleFg"), 2.0 * width);
        ui.add_space(padding.bottom.scaled() as f32);

        let padding = st::change_phone_description_padding;
        for (skipped, about) in [
            (0.0, tr::lng_passcode_about1()),
            (skip, tr::lng_passcode_about2()),
        ] {
            ui.add_space(skipped + padding.top.scaled() as f32);
            let font = st::setting_local_passcode_description.style.font;
            centered_text(ui, &about, font, sub_text, width);
            ui.add_space(padding.bottom.scaled() as f32);
        }
        ui.add_space(st::setting_local_passcode_description_bottom_skip.scaled() as f32);

        let (salt, typed) = if is_check {
            ("passcode_verify", &mut state.current_input)
        } else {
            ("passcode_new", &mut state.new_input)
        };
        let is_red = |field| state.red_field == Some(field);
        let first = InputField::single_line(salt, typed, &first_hint, field_style)
            .password(true)
            .width(width)
            .error(is_red(PasscodeField::First))
            .main_field()
            .show(ui);
        let again = (!is_check).then(|| {
            let hint = tr::lng_passcode_confirm_new();
            let typed = &mut state.confirm_input;
            InputField::single_line("passcode_confirm", typed, &hint, field_style)
                .password(true)
                .width(width)
                .error(is_red(PasscodeField::Again))
                .show(ui)
        });
        for (field, response) in [
            (PasscodeField::First, Some(&first)),
            (PasscodeField::Again, again.as_ref()),
        ] {
            if response.is_some_and(egui::Response::changed) {
                state.error = None;
                if state.red_field == Some(field) {
                    state.red_field = None;
                }
            }
        }

        ui.add_space(padding.top.scaled() as f32);
        // The line is there without an error too: the button does not jump.
        let error = state.error.as_deref().unwrap_or("\u{a0}");
        let font = st::setting_local_passcode_error.style.font;
        centered_text(ui, error, font, colors.color("boxTextFgError"), width);
        ui.add_space(padding.bottom.scaled() as f32);

        let padding = st::setting_local_passcode_button_padding;
        ui.add_space(padding.top.scaled() as f32);
        let button_style = RoundButtonStyle::from_tg(&st::change_phone_button, colors);
        let mut is_done = RoundButton::new(&button, button_style)
            .full_width(st::change_phone_button.width.scaled() as f32)
            .show(ui)
            .clicked();
        ui.add_space(padding.bottom.scaled() as f32);

        // Enter goes to the second field first.
        if submitted(ui, &first) {
            match &again {
                Some(again) => again.request_focus(),
                None => is_done = true,
            }
        }
        if again.as_ref().is_some_and(|again| submitted(ui, again)) {
            is_done = true;
        }
        if is_done {
            entered = Entered::Passcode;
        }

        if has_system {
            let style = &st::passcode_system_unlock;
            let size = Vec2::new(style.width.scaled() as f32, style.height.scaled() as f32);
            let end = first.rect.right();
            let corner = Pos2::new(end - size.x, first.rect.bottom() - size.y);
            let place = Rect::from_min_size(corner, size);
            let builder = egui::UiBuilder::new().max_rect(place);
            let pressed = ui.scope_builder(builder, |ui| {
                IconButton::from_tg_style(style, colors)
                    .accessible_name(tr::lng_settings_use_winhello())
                    .show(ui)
            });
            if pressed.inner.clicked() {
                entered = Entered::System;
            }
        }
        state.field_ids = Some((first.id, again.map(|again| again.id)));
    });
    entered
}

/// Gives the keyboard to the field that is wrong. What does not fit there is selected.
fn go_to_red_field(ctx: &Context, state: &LocalPasscodeState, is_check: bool) {
    let (Some(red), Some((first, again))) = (state.red_field, state.field_ids) else {
        return;
    };
    let (id, text) = match red {
        PasscodeField::First if is_check => (Some(first), &state.current_input),
        PasscodeField::First => (Some(first), &state.new_input),
        PasscodeField::Again => (again, &state.confirm_input),
    };
    if let Some(id) = id {
        ctx.memory_mut(|m| m.request_focus(id));
        select_all(ctx, id, text);
    }
}

/// Renders the Local Passcode section (`settings_local_passcode.cpp`).
pub fn render_local_passcode_section(
    ui: &mut Ui,
    state: &mut LocalPasscodeState,
    core: &mut CoreSettings,
    global: &mut GlobalConfig,
    colors: &dyn Colors,
) -> LocalPasscodeOutput {
    let mut out = LocalPasscodeOutput::default();
    let now_ms = (ui.ctx().input(|i| i.time) * 1000.0) as i64;
    state.last_tick_ms = now_ms;
    state.was_shown = true;
    let has_system = state.system_unlock_available(ui.ctx());

    if !state.is_enabled() {
        let entered = show_enter_page(ui, state, LocalPasscodeStep::Create, false, colors);
        if entered == Entered::Passcode {
            state.save_new(global, &mut out);
            go_to_red_field(ui.ctx(), state, false);
        }
        return out;
    }

    // Whoever comes to the page types the passcode first (`LocalPasscodeCheck`).
    if !state.unlocked_for_manage {
        match state.poll_windows_hello_unlock(global) {
            Some(Ok(())) => {
                state.current_input.clear();
                state.step = LocalPasscodeStep::Overview;
            }
            Some(Err(_)) => {}
            None if state.is_windows_hello_pending() => {
                ui.ctx()
                    .request_repaint_after(PLATFORM_CALL_REPAINT_INTERVAL);
            }
            None => {}
        }
    }
    if !state.unlocked_for_manage {
        let has_system = has_system && core.system_unlock_enabled;
        let step = LocalPasscodeStep::VerifyCurrent;
        match show_enter_page(ui, state, step, has_system, colors) {
            Entered::Nothing => {}
            Entered::System => {
                let _ = state.start_windows_hello_unlock(core, Some(ui.ctx().clone()));
            }
            Entered::Passcode => {
                let candidate = state.current_input.clone();
                match state.try_verify(&candidate, global, now_ms) {
                    Ok(()) => {
                        state.current_input.clear();
                        state.error = None;
                        state.red_field = None;
                        state.used_at = None;
                        state.step = LocalPasscodeStep::Overview;
                    }
                    Err(error) => {
                        state.error = Some(error); // local error: a check of what was typed
                        state.red_field = Some(PasscodeField::First);
                        go_to_red_field(ui.ctx(), state, true);
                    }
                }
            }
        }
        return out;
    }

    if state.is_left_alone(ui.ctx()) {
        state.clear_manage_session();
        state.leaves = true;
        return out;
    }
    state.open_link(core);
    if state.step == LocalPasscodeStep::Change {
        let entered = show_enter_page(ui, state, LocalPasscodeStep::Change, false, colors);
        if entered == Entered::Passcode {
            state.save_new(global, &mut out);
            go_to_red_field(ui.ctx(), state, false);
        }
        return out;
    }

    // `BuildManageContent`.
    let skip = st::default_vertical_list_skip.scaled() as f32;
    let row = |ui: &mut Ui, title: &str, value: Option<&str>, icon| {
        settings_row(ui, title, None, value, Some(icon), false, false, colors).clicked()
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(skip);
    if row(ui, &tr::lng_passcode_change(), None, SettingsIconKind::Lock) {
        state.clear_fields();
        state.step = LocalPasscodeStep::Change;
    }
    let time = format_auto_lock(core.auto_lock);
    if row(
        ui,
        &auto_lock_title(),
        Some(&time),
        SettingsIconKind::AutoLock,
    ) {
        state.open_auto_lock(core.auto_lock);
    }
    if state.editing_auto_lock {
        show_auto_lock_box(ui.ctx(), state, core, colors);
    }
    // A change that was asked in a box which is closed now.
    box_error(ui, state.error.as_deref(), colors);
    ui.add_space(skip);
    let about = format!(
        "{}\n\n{}",
        tr::lng_passcode_about1(),
        tr::lng_passcode_about3()
    );
    settings_divider_text(ui, &about, colors);
    if has_system {
        ui.add_space(skip);
        settings_toggle_row(
            ui,
            &tr::lng_settings_use_winhello(),
            None,
            Some(SettingsIconKind::WinHello),
            &mut core.system_unlock_enabled,
            true,
            colors,
        );
        ui.add_space(skip);
        settings_divider_text(ui, &tr::lng_settings_use_winhello_about(), colors);
    }

    // `CreateBottomDisableButton`: at the lower end of the page, gray above it.
    let row_height = st::settings_button_no_icon.height.scaled() as f32
        + st::settings_button_no_icon.padding.top.scaled() as f32
        + st::settings_button_no_icon.padding.bottom.scaled() as f32;
    let free = ui.clip_rect().bottom() - ui.cursor().top() - skip - row_height;
    if free >= 1.0 {
        let size = Vec2::new(ui.available_width(), free.floor());
        let (gray, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter()
            .rect_filled(gray, CornerRadius::ZERO, colors.color("boxDividerBg"));
    }
    ui.add_space(skip);
    let disable = tr::lng_settings_passcode_disable();
    if settings_row(ui, &disable, None, None, None, true, false, colors).clicked() {
        state.error = None;
        state.step = LocalPasscodeStep::DisableConfirm;
    }
    if state.step == LocalPasscodeStep::DisableConfirm {
        show_disable_box(ui.ctx(), state, core, global, colors, &mut out);
    }
    out
}
