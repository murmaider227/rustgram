//! Local passcode lock screen flow and flood-protection logic.
//!
//! Port origin: `Telegram/SourceFiles/window/window_lock_widgets.h`
//! and `Telegram/SourceFiles/window/window_lock_widgets.cpp`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align, Label, Pos2, Rect, RichText, Ui, UiBuilder, Vec2};
use tg_platform::windows_hello::{
    WindowsHelloAvailability, WindowsHelloResult, WindowsHelloVerifier,
};
use tg_ui::fonts::font_id_from_style;
use tg_ui::style::{InputFieldStyle, LinkButtonStyle, RoundButtonStyle};
use tg_ui::tg_style::st;
use tg_ui::theme::Colors;
use tg_ui::widgets::buttons::{IconButton, LinkButton, RoundButton};
use tg_ui::widgets::input_field::{InputField, select_all, submitted};

use crate::window::platform_call::{
    PLATFORM_CALL_REPAINT_INTERVAL, PlatformCall, PlatformCallState,
};
use tg_app_core::stand_in::strings::Strings;
use tg_app_core::stand_in::theme::Palette;

/// How long the system is not asked again on its own after it said no (`kSystemUnlockDelay`).
const SYSTEM_UNLOCK_DELAY: Duration = Duration::from_secs(1);

/// Result of one Windows Hello prompt as delivered by the worker thread.
type HelloOutcome = Result<WindowsHelloResult, String>;

/// Immediate verdict when submitting a passcode (`Window::PasscodeAttempt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasscodeAttempt {
    /// Input was empty.
    Empty,
    /// Too many failed tries recently; caller must wait.
    Flood,
    /// Another verification attempt is currently in progress.
    Busy,
    /// Verification ran and succeeded.
    Unlocked,
    /// Verification ran and failed.
    Wrong,
}

/// Actions emitted by the passcode lock screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasscodeLockAction {
    /// Passcode verified; unlock the window.
    Unlock,
    /// User clicked Log Out from the lock screen.
    RequestLogout,
}

/// Stateful local passcode lock screen (`Window::PasscodeLockWidget`): over the window of an
/// account, and before the first window when the program starts.
#[derive(Default)]
pub struct PasscodeLockWidget {
    input: String,
    error: String,
    /// The field is red (`MaskedInputField::showError`).
    field_error: bool,
    /// The accounts are not open yet: the system cannot unlock them (`Domain::started`).
    at_start: bool,
    bad_tries: u32,
    last_bad_try: Option<Instant>,
    deriving: bool,
    request_focus: bool,
    system_unlock_enabled: bool,
    window_hwnd: isize,
    windows_hello_verifier: Option<Arc<dyn WindowsHelloVerifier>>,
    /// Windows Hello prompt in flight on a worker thread (`suggestSystemUnlock`).
    hello_pending: Option<PlatformCall<HelloOutcome>>,
    /// Whether the system can say who is there, once it is known (`_systemUnlockAvailable`).
    system_unlock: Option<bool>,
    system_unlock_check: Option<PlatformCall<bool>>,
    /// When the system said no the last time (`_systemUnlockCooldown`).
    system_unlock_refused: Option<Instant>,
    /// The window had the keyboard on the last frame.
    was_active: Option<bool>,
}

impl std::fmt::Debug for PasscodeLockWidget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasscodeLockWidget")
            .field("error", &self.error)
            .field("bad_tries", &self.bad_tries)
            .field("deriving", &self.deriving)
            .field("system_unlock_enabled", &self.system_unlock_enabled)
            .field("has_windows_hello", &self.windows_hello_verifier.is_some())
            .field("hello_pending", &self.hello_pending.is_some())
            .finish()
    }
}

impl PasscodeLockWidget {
    /// Creates a fresh lock widget ready to receive keyboard focus.
    #[must_use]
    pub fn new() -> Self {
        Self {
            request_focus: true,
            ..Self::default()
        }
    }

    /// The page of a program that starts: no account is open before the passcode is typed.
    #[must_use]
    pub fn at_start() -> Self {
        Self {
            at_start: true,
            ..Self::new()
        }
    }

    /// Shows why the passcode did not help although it may be right.
    pub fn show_error(&mut self, error: String) {
        self.error = error;
        self.field_error = true;
    }

    /// Resets transient input/error when locking again.
    pub fn reset_on_lock(&mut self) {
        self.input.clear();
        self.error.clear();
        self.field_error = false;
        self.was_active = None;
        self.system_unlock = None;
        self.system_unlock_check = None;
        self.system_unlock_refused = None;
        self.deriving = false;
        self.request_focus = true;
        // An answer to the question of an earlier lock does not open this one.
        self.hello_pending = None;
    }

    /// Configures whether Windows Hello biometric/PIN unlock is enabled for this lock screen.
    pub fn set_system_unlock_enabled(&mut self, enabled: bool) {
        self.system_unlock_enabled = enabled;
    }

    /// Sets the native Win32 `HWND` anchoring Windows Hello consent dialogs.
    pub fn set_window_hwnd(&mut self, hwnd: isize) {
        self.window_hwnd = hwnd;
    }

    /// Injects the [`WindowsHelloVerifier`] used when the user triggers Windows Hello unlock.
    pub fn set_windows_hello_verifier(&mut self, verifier: Option<Arc<dyn WindowsHelloVerifier>>) {
        self.windows_hello_verifier = verifier;
        // What the one before said, or is still asked, does not count for this one.
        self.system_unlock = None;
        self.system_unlock_check = None;
    }

    /// Starts a Windows Hello prompt (`UserConsentVerifier`) on a worker thread.
    ///
    /// Mirrors `PasscodeLockWidget::suggestSystemUnlock` in `window_lock_widgets.cpp:227-255`:
    /// the window keeps painting while the system dialog is open, and
    /// [`Self::poll_windows_hello_unlock`] delivers the verdict (`systemUnlockDone`).
    /// Returns [`PasscodeAttempt::Busy`] while a prompt is already open and
    /// [`PasscodeAttempt::Empty`] when Windows Hello is disabled or not wired.
    pub fn start_windows_hello_unlock(
        &mut self,
        repaint: Option<egui::Context>,
    ) -> PasscodeAttempt {
        if !self.system_unlock_enabled {
            return PasscodeAttempt::Empty;
        }
        if self.hello_pending.is_some() {
            return PasscodeAttempt::Busy;
        }
        let Some(verifier) = self.windows_hello_verifier.clone() else {
            return PasscodeAttempt::Empty;
        };
        let prompt = tg_lang::tr::lng_passcode_winhello_unlock();
        let hwnd = self.window_hwnd;
        self.error.clear();
        self.hello_pending = Some(PlatformCall::spawn("winhello-unlock", repaint, move || {
            verifier
                .request_verification(hwnd, &prompt)
                .map_err(|e| e.to_string())
        }));
        PasscodeAttempt::Busy
    }

    /// Returns `true` while a Windows Hello prompt is open.
    #[must_use]
    pub const fn is_windows_hello_pending(&self) -> bool {
        self.hello_pending.is_some()
    }

    /// Collects the verdict of the Windows Hello prompt started by
    /// [`Self::start_windows_hello_unlock`] (`systemUnlockDone`), or `None` while it is open.
    pub fn poll_windows_hello_unlock(&mut self, strings: &dyn Strings) -> Option<PasscodeAttempt> {
        let outcome = match self.hello_pending.as_ref()?.poll() {
            PlatformCallState::Pending => return None,
            PlatformCallState::Done(outcome) => outcome,
            PlatformCallState::Lost => Err("the prompt closed unexpectedly".to_owned()),
        };
        self.hello_pending = None;
        Some(self.apply_windows_hello_outcome(outcome, strings))
    }

    /// Blocks up to `timeout` for the open Windows Hello prompt (tests only, never a UI frame).
    #[doc(hidden)]
    pub fn wait_windows_hello_unlock(
        &mut self,
        timeout: Duration,
        strings: &dyn Strings,
    ) -> Option<PasscodeAttempt> {
        let outcome = match self.hello_pending.as_ref()?.wait(timeout) {
            PlatformCallState::Pending => return None,
            PlatformCallState::Done(outcome) => outcome,
            PlatformCallState::Lost => Err("the prompt closed unexpectedly".to_owned()),
        };
        self.hello_pending = None;
        Some(self.apply_windows_hello_outcome(outcome, strings))
    }

    fn apply_windows_hello_outcome(
        &mut self,
        outcome: HelloOutcome,
        strings: &dyn Strings,
    ) -> PasscodeAttempt {
        if !matches!(outcome, Ok(WindowsHelloResult::Verified)) {
            self.system_unlock_refused = Some(tg_app_core::clock::now());
        }
        match outcome {
            Ok(WindowsHelloResult::Verified) => {
                self.input.clear();
                self.error.clear();
                self.field_error = false;
                self.bad_tries = 0;
                self.last_bad_try = None;
                PasscodeAttempt::Unlocked
            }
            Ok(WindowsHelloResult::RetriesExhausted) => {
                self.error = strings.passcode_flood().to_owned();
                PasscodeAttempt::Flood
            }
            // `systemUnlockDone` tells nothing else: the passcode can be typed.
            Ok(_) => PasscodeAttempt::Wrong,
            Err(err) => {
                tracing::warn!(error = %err, "Windows Hello failed");
                PasscodeAttempt::Wrong
            }
        }
    }

    /// Computes required flood cooldown after `bad_tries` failed attempts.
    ///
    /// Matches `tdesktop`'s `passcodeCanTry()` escalation (first 3 tries free,
    /// then 5s / 10s / 15s / 20s / 25s / 30s).
    #[must_use]
    pub const fn flood_cooldown_for_tries(bad_tries: u32) -> Duration {
        if bad_tries < 3 {
            Duration::ZERO
        } else {
            let step = bad_tries - 2;
            let secs = if step >= 6 { 30 } else { (step as u64) * 5 };
            Duration::from_secs(secs)
        }
    }

    /// Returns `true` if a new passcode attempt is allowed at `now`.
    #[must_use]
    pub fn can_try(&self, now: Instant) -> bool {
        let Some(last) = self.last_bad_try else {
            return true;
        };
        let cooldown = Self::flood_cooldown_for_tries(self.bad_tries);
        now.saturating_duration_since(last) >= cooldown
    }

    /// Evaluates a passcode attempt against `expected_passcode`.
    ///
    /// Mirrors `Window::TryPasscode()` in `window_lock_widgets.cpp`.
    pub fn try_passcode(
        &mut self,
        expected_passcode: &str,
        now: Instant,
        strings: &dyn Strings,
    ) -> PasscodeAttempt {
        self.try_passcode_with(|candidate| candidate == expected_passcode, now, strings)
    }

    /// Evaluates a passcode attempt using an arbitrary verification predicate (e.g.
    /// `AccountManager::check_local_passcode` in live mode).
    pub fn try_passcode_with(
        &mut self,
        verify: impl FnOnce(&str) -> bool,
        now: Instant,
        strings: &dyn Strings,
    ) -> PasscodeAttempt {
        if self.deriving {
            return PasscodeAttempt::Busy;
        }
        self.field_error = true;
        if self.input.is_empty() {
            return PasscodeAttempt::Empty;
        }
        if !self.can_try(now) {
            self.error = strings.passcode_flood().to_owned();
            return PasscodeAttempt::Flood;
        }
        if verify(&self.input) {
            self.input.clear();
            self.error.clear();
            self.field_error = false;
            self.bad_tries = 0;
            self.last_bad_try = None;
            PasscodeAttempt::Unlocked
        } else {
            self.bad_tries = self.bad_tries.saturating_add(1);
            self.last_bad_try = Some(now);
            self.error = strings.passcode_wrong().to_owned();
            PasscodeAttempt::Wrong
        }
    }

    /// Renders the full-window passcode lock screen comparing against `expected_passcode`.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        expected_passcode: &str,
        palette: &Palette,
        strings: &dyn Strings,
    ) -> Option<PasscodeLockAction> {
        self.show_with(
            ui,
            |candidate| candidate == expected_passcode,
            palette,
            strings,
        )
    }

    /// Renders the full-window passcode lock screen verifying submissions via `verify`
    /// (`PasscodeLockWidget::resizeEvent`, `paintContent`).
    pub fn show_with(
        &mut self,
        ui: &mut Ui,
        verify: impl FnOnce(&str) -> bool,
        palette: &Palette,
        strings: &dyn Strings,
    ) -> Option<PasscodeLockAction> {
        let mut action = None;
        if self.hello_pending.is_some() {
            match self.poll_windows_hello_unlock(strings) {
                Some(PasscodeAttempt::Unlocked) => action = Some(PasscodeLockAction::Unlock),
                Some(_) => {}
                None => ui
                    .ctx()
                    .request_repaint_after(PLATFORM_CALL_REPAINT_INTERVAL),
            }
        }
        self.follow_system_unlock(ui.ctx());

        tg_ui::fonts::ensure_tdesktop_fonts(ui.ctx());
        let colors = palette;
        let page = ui.max_rect();
        ui.painter()
            .rect_filled(page, 0.0, colors.color("windowBg"));

        let input_style = InputFieldStyle::from_tg(&st::passcode_input, colors);
        let width = st::passcode_input.width.scaled() as f32;
        let left = page.left() + ((page.width() - width) / 2.0).floor();
        let field_rect = Rect::from_min_size(
            Pos2::new(left, page.top() + (page.height() / 3.0).floor()),
            Vec2::new(width, input_style.height_min),
        );

        let header_height = st::passcode_header_height.scaled() as f32;
        let header = RichText::new(strings.passcode_enter())
            .font(font_id_from_style(st::passcode_header_font))
            .color(colors.color("windowFg"));
        ui.put(
            Rect::from_x_y_ranges(
                page.x_range(),
                field_rect.top() - header_height..=field_rect.top(),
            ),
            Label::new(header).selectable(false),
        );

        let unlock_button = !self.at_start && self.system_unlock == Some(true);
        let field = ui
            .scope_builder(UiBuilder::new().max_rect(field_rect), |ui| {
                InputField::single_line(
                    "tg_passcode_lock",
                    &mut self.input,
                    strings.passcode_placeholder(),
                    input_style,
                )
                .password(true)
                .width(width)
                .error(self.field_error)
                .show(ui)
            })
            .inner;
        ui.ctx().accesskit_node_builder(field.id, |node| {
            node.set_label(strings.passcode_placeholder());
        });
        if field.changed() {
            self.error.clear();
            self.field_error = false;
        }
        let entered = submitted(ui, &field);
        // `setInnerFocus`: after Escape or a box it has the keyboard again.
        let nobody = ui.memory(|m| m.focused()).is_none() && !tg_ui::over::has_keys(ui.ctx());
        if self.request_focus || nobody {
            field.request_focus();
            self.request_focus = false;
        }

        let submit_style = RoundButtonStyle::from_tg(&st::passcode_submit, colors);
        let submit_skip = st::passcode_submit_skip.scaled() as f32;
        let submit_rect = Rect::from_min_size(
            Pos2::new(left, field_rect.bottom() + submit_skip),
            Vec2::new(width, submit_style.height),
        );
        let submit = ui
            .scope_builder(UiBuilder::new().max_rect(submit_rect), |ui| {
                RoundButton::new(strings.passcode_submit(), submit_style)
                    .full_width(width)
                    .show(ui)
            })
            .inner;
        if submit.clicked() || entered {
            match self.try_passcode_with(verify, tg_app_core::clock::now(), strings) {
                PasscodeAttempt::Unlocked => action = Some(PasscodeLockAction::Unlock),
                PasscodeAttempt::Wrong => select_all(ui.ctx(), field.id, &self.input),
                PasscodeAttempt::Empty | PasscodeAttempt::Flood | PasscodeAttempt::Busy => {}
            }
            self.request_focus = action.is_none();
        }
        if unlock_button {
            let button = &st::passcode_system_unlock;
            let size = Vec2::new(button.width.scaled() as f32, button.height.scaled() as f32);
            let place = Rect::from_min_size(field_rect.max - size, size);
            let pressed = ui
                .scope_builder(UiBuilder::new().max_rect(place), |ui| {
                    IconButton::from_tg_style(button, colors)
                        .accessible_name(tg_lang::tr::lng_settings_use_winhello())
                        .show(ui)
                })
                .inner;
            if pressed.clicked() {
                let _ = self.start_windows_hello_unlock(Some(ui.ctx().clone()));
            }
        }
        if !self.error.is_empty() {
            let error = RichText::new(&self.error)
                .font(font_id_from_style(st::box_text_font))
                .color(colors.color("boxTextFgError"));
            ui.put(
                Rect::from_x_y_ranges(page.x_range(), field_rect.bottom()..=submit_rect.top()),
                Label::new(error).selectable(false),
            );
        }

        // `st::linkFont->ascent` under the button.
        let log_out = tg_lang::tr::lng_passcode_logout();
        let link_style = LinkButtonStyle::default_link(colors);
        let link_font = font_id_from_style(st::link_font);
        let link_text = ui
            .painter()
            .layout_no_wrap(log_out.clone(), link_font, link_style.color);
        let ascent = link_text.rows.first().map_or(0.0, |row| {
            row.glyphs.first().map_or(0.0, |glyph| glyph.font_ascent)
        });
        let link_rect = Rect::from_min_size(
            Pos2::new(
                page.center().x - link_text.size().x / 2.0,
                submit_rect.bottom() + ascent,
            ),
            link_text.size(),
        );
        let link = ui
            .scope_builder(UiBuilder::new().max_rect(link_rect), |ui| {
                LinkButton::new(&log_out, link_style).show(ui)
            })
            .inner;
        if link.clicked() {
            action = Some(PasscodeLockAction::RequestLogout);
        }

        // `setupSystemUnlockInfo`: before the first unlock the passcode has to be typed.
        if self.at_start && self.system_unlock == Some(true) {
            let about = RichText::new(tg_lang::tr::lng_passcode_winhello())
                .font(font_id_from_style(st::normal_font))
                .color(colors.color("windowSubTextFg"));
            let top = link.rect.bottom() + st::passcode_system_unlock_skip.scaled() as f32;
            let place = Rect::from_x_y_ranges(
                page.x_range()
                    .shrink(st::box_row_padding.left.scaled() as f32),
                top..=page.bottom().max(top),
            );
            ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
                ui.vertical_centered(|ui| {
                    ui.add(Label::new(about).halign(Align::Center).selectable(false));
                });
            });
        }

        action
    }

    /// Learns whether the system can unlock now (`base::SystemUnlockStatus`), and asks it when the
    /// person comes back to the locked window (`setupSystemUnlock`).
    fn follow_system_unlock(&mut self, ctx: &egui::Context) {
        let active = ctx.input(|i| i.focused);
        let came_back = self.was_active == Some(false) && active;
        self.was_active = Some(active);
        if !self.system_unlock_enabled {
            return;
        }
        if let Some(call) = &self.system_unlock_check {
            match call.poll() {
                PlatformCallState::Pending => {
                    ctx.request_repaint_after(PLATFORM_CALL_REPAINT_INTERVAL);
                }
                PlatformCallState::Done(available) => {
                    self.system_unlock = Some(available);
                    self.system_unlock_check = None;
                }
                PlatformCallState::Lost => {
                    self.system_unlock = Some(false);
                    self.system_unlock_check = None;
                }
            }
        } else if (self.system_unlock.is_none() || came_back)
            && let Some(verifier) = self.windows_hello_verifier.clone()
        {
            let label = "winhello-status";
            let check = PlatformCall::spawn(label, Some(ctx.clone()), move || {
                verifier
                    .check_availability()
                    .is_ok_and(WindowsHelloAvailability::is_available)
            });
            self.system_unlock_check = Some(check);
        }
        let now = tg_app_core::clock::now();
        let is_too_soon = self
            .system_unlock_refused
            .is_some_and(|at| now.saturating_duration_since(at) < SYSTEM_UNLOCK_DELAY);
        if came_back && !self.at_start && self.system_unlock == Some(true) && !is_too_soon {
            let _ = self.start_windows_hello_unlock(Some(ctx.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_app_core::stand_in::strings::EnglishStrings;

    #[test]
    fn empty_wrong_flood_and_unlock_flow() {
        let strings = EnglishStrings;
        let mut lock = PasscodeLockWidget::new();
        let t0 = Instant::now();

        assert_eq!(
            lock.try_passcode("4242", t0, &strings),
            PasscodeAttempt::Empty
        );

        lock.input = "0000".to_owned();
        assert_eq!(
            lock.try_passcode("4242", t0, &strings),
            PasscodeAttempt::Wrong
        );
        assert_eq!(
            lock.try_passcode("4242", t0, &strings),
            PasscodeAttempt::Wrong
        );
        assert_eq!(
            lock.try_passcode("4242", t0, &strings),
            PasscodeAttempt::Wrong
        );

        // 4th try immediately after 3 failures triggers flood protection.
        assert_eq!(
            lock.try_passcode("4242", t0, &strings),
            PasscodeAttempt::Flood
        );

        // After cooldown (5s) passes, correct passcode unlocks cleanly.
        lock.input = "4242".to_owned();
        assert_eq!(
            lock.try_passcode("4242", t0 + Duration::from_secs(6), &strings),
            PasscodeAttempt::Unlocked
        );
        assert_eq!(lock.bad_tries, 0);
    }

    /// The question of Windows Hello can stay open while the passcode is typed: its answer does not
    /// open the next lock.
    #[test]
    fn an_answer_of_windows_hello_does_not_open_a_later_lock() {
        use tg_platform::windows_hello::FakeWindowsHelloVerifier;
        let mut lock = PasscodeLockWidget::new();
        lock.set_system_unlock_enabled(true);
        let verifier = FakeWindowsHelloVerifier::available_verified();
        lock.set_windows_hello_verifier(Some(Arc::new(verifier)));
        assert_eq!(lock.start_windows_hello_unlock(None), PasscodeAttempt::Busy);
        lock.input = "4242".to_owned();
        let typed = lock.try_passcode("4242", Instant::now(), &EnglishStrings);
        assert_eq!(typed, PasscodeAttempt::Unlocked);
        lock.reset_on_lock();
        let late = lock.wait_windows_hello_unlock(Duration::from_secs(5), &EnglishStrings);
        assert_eq!(late, None);
    }

    /// The passcode that opened the program does not come back with Ctrl+Z when it is locked again.
    #[test]
    fn the_typed_passcode_cannot_be_brought_back() {
        use tg_app_core::stand_in::theme::ThemeMode;
        let palette = Palette::for_mode(ThemeMode::Day);
        let mut h = egui_kittest::Harness::builder()
            .with_size(Vec2::new(500.0, 600.0))
            .build_ui_state(
                move |ui, (lock, opened): &mut (PasscodeLockWidget, u32)| {
                    if lock.show(ui, "4242", &palette, &EnglishStrings).is_some() {
                        *opened += 1;
                        lock.reset_on_lock();
                    }
                },
                (PasscodeLockWidget::new(), 0),
            );
        h.run_steps(3);
        for digit in ["4", "2", "4", "2"] {
            h.event(egui::Event::Text(digit.to_owned()));
            h.run_steps(20);
        }
        h.run_steps(60);
        h.key_press(egui::Key::Enter);
        h.run_steps(5);
        assert_eq!(h.state().1, 1, "the passcode is right");
        for _ in 0..3 {
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
            h.run_steps(2);
            assert!(h.state().0.input.is_empty(), "nothing comes back");
        }
    }
}
