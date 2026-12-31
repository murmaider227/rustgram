//! Verification code step, segmented digit input, delivery texts, and call countdown.
//!
//! Port origin: `Telegram/SourceFiles/intro/intro_code.cpp` and
//! `Telegram/SourceFiles/intro/intro_code_input.cpp`.

use std::time::{Duration, Instant};

use egui::{CornerRadius, Event, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use tg_api::login::{CallStatus, CodeInputState};
use tg_lang::tr;
use tg_tl::enums::auth::SentCodeType;

use crate::intro::style::{
    LabelSide, ShakeAnimation, StepPlace, rich_step_text, show_step_head, step_button, step_error,
    step_label, step_link,
};
use tg_app_core::stand_in::theme::Palette;
use tg_ui::style::{FontSpec, px};
use tg_ui::tg_style::st;
use tg_ui::theme::Colors as _;

/// Maximum digit slots supported (`kMaxDigitsCount` in `intro_code_input.cpp`).
const MAX_DIGITS_COUNT: usize = 32;
/// The width of a digit is this part of its height (`kWidthRatio`).
const DIGIT_WIDTH_RATIO: f32 = 0.8;

/// Visual classification of how the verification code was delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeDeliveryKind {
    /// Sent to another active Telegram app session (`SentCodeType::App`).
    App,
    /// Sent via SMS (`SentCodeType::Sms`).
    Sms,
    /// Delivered via automated phone call (`SentCodeType::Call`).
    Call,
    /// Flash call with phone pattern (`SentCodeType::FlashCall`).
    FlashCall {
        /// Phone pattern of incoming flash call.
        pattern: String,
    },
    /// Missed call with prefix (`SentCodeType::MissedCall`).
    MissedCall {
        /// Calling number prefix.
        prefix: String,
    },
    /// Anonymous number code retrieved via Fragment (`SentCodeType::FragmentSms`).
    Fragment {
        /// Fragment verification URL.
        url: String,
    },
    /// Login code sent to configured login email (`SentCodeType::EmailCode`).
    EmailLogin {
        /// Masked email pattern.
        email_pattern: String,
    },
    /// Email verification code during initial login email setup (`LoginStep::EmailVerify`).
    EmailSetup {
        /// Masked email pattern.
        email_pattern: String,
    },
}

impl CodeDeliveryKind {
    /// Derives [`CodeDeliveryKind`] from `tg-api`'s [`CodeInputState`].
    #[must_use]
    pub fn from_code_state(state: &CodeInputState) -> Self {
        if let Some(email) = &state.email_pattern_login {
            Self::EmailLogin {
                email_pattern: email.clone(),
            }
        } else if let Some(url) = &state.fragment_url {
            Self::Fragment { url: url.clone() }
        } else if state.code_by_telegram {
            Self::App
        } else if state.call_status == CallStatus::Called {
            Self::Call
        } else {
            Self::Sms
        }
    }

    /// Derives [`CodeDeliveryKind`] directly from a generated `tg_tl` [`SentCodeType`].
    #[must_use]
    pub fn from_sent_code_type(code_type: &SentCodeType) -> Self {
        match code_type {
            SentCodeType::App(_) => Self::App,
            SentCodeType::Sms(_)
            | SentCodeType::FirebaseSms(_)
            | SentCodeType::SmsWord(_)
            | SentCodeType::SmsPhrase(_)
            | SentCodeType::SetUpEmailRequired(_) => Self::Sms,
            SentCodeType::Call(_) => Self::Call,
            SentCodeType::FlashCall(t) => Self::FlashCall {
                pattern: t.pattern.clone(),
            },
            SentCodeType::MissedCall(t) => Self::MissedCall {
                prefix: t.prefix.clone(),
            },
            SentCodeType::FragmentSms(t) => Self::Fragment { url: t.url.clone() },
            SentCodeType::EmailCode(t) => Self::EmailLogin {
                email_pattern: t.email_pattern.clone(),
            },
        }
    }

    /// Returns the localized description text for this delivery channel (`CodeWidget::updateDescText`).
    #[must_use]
    pub fn description_text(&self, formatted_phone: &str) -> String {
        match self {
            Self::App => rich_step_text(&tr::lng_code_from_telegram()),
            Self::Sms => tr::lng_code_desc(),
            Self::Call => tr::lng_code_called(),
            Self::FlashCall { pattern } => {
                format!("{}\n({pattern})", tr::lng_code_called())
            }
            Self::MissedCall { prefix } => {
                format!("{}\n({prefix}…)", tr::lng_code_called())
            }
            Self::Fragment { .. } => tr::lng_intro_fragment_about(formatted_phone),
            Self::EmailLogin { email_pattern } | Self::EmailSetup { email_pattern } => {
                tr::lng_intro_email_confirm_subtitle(email_pattern)
            }
        }
    }
}

/// Formats the phone-call resend status label (`CodeWidget::updateCallText`).
#[must_use]
pub fn format_call_status_text(
    code_by_telegram: bool,
    call_status: CallStatus,
    call_timeout_secs: i32,
) -> Option<String> {
    if code_by_telegram {
        return None;
    }
    match call_status {
        CallStatus::Disabled => None,
        CallStatus::Waiting => {
            let timeout = call_timeout_secs.max(0);
            let seconds = format!("{:02}", timeout % 60);
            let minutes = if timeout >= 3600 {
                format!("{}:{:02}", timeout / 3600, (timeout / 60) % 60)
            } else {
                format!("{}", timeout / 60)
            };
            Some(tr::lng_code_call(&minutes, &seconds))
        }
        CallStatus::Calling => Some(tr::lng_code_calling()),
        CallStatus::Called => Some(tr::lng_code_called()),
    }
}

/// Segmented verification code input model (`Ui::CodeInput` in `intro_code_input.cpp`).
#[derive(Clone)]
pub struct SegmentedCodeInput {
    digits: Vec<Option<u8>>,
    /// Active cursor slot index (`0..digits.len()`).
    pub focused_index: usize,
    /// Whether error border color is currently active.
    pub error_border: bool,
    /// Shake animation triggered on invalid digit/code.
    pub shake: ShakeAnimation,
}

/// Without the digits: codes do not belong into a log.
impl std::fmt::Debug for SegmentedCodeInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SegmentedCodeInput")
            .field("length", &self.digits.len())
            .finish_non_exhaustive()
    }
}

impl Default for SegmentedCodeInput {
    fn default() -> Self {
        Self::new(5)
    }
}

impl SegmentedCodeInput {
    /// Creates a segmented code input with `length` digit slots (`1..=32`).
    #[must_use]
    pub fn new(length: usize) -> Self {
        let len = length.clamp(1, MAX_DIGITS_COUNT);
        Self {
            digits: vec![None; len],
            focused_index: 0,
            error_border: false,
            shake: ShakeAnimation::default(),
        }
    }

    /// Resizes the input to `length` digit slots and clears existing digits.
    pub fn set_length(&mut self, length: usize) {
        let len = length.clamp(1, MAX_DIGITS_COUNT);
        if self.digits.len() != len {
            self.digits = vec![None; len];
            self.focused_index = 0;
            self.error_border = false;
        }
    }

    /// Number of expected code digits.
    #[must_use]
    pub fn len(&self) -> usize {
        self.digits.len()
    }

    /// Returns `true` if there are zero slots (never true after clamp).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.digits.is_empty()
    }

    /// Returns the digit slice for rendering/inspection.
    #[must_use]
    pub fn digits(&self) -> &[Option<u8>] {
        &self.digits
    }

    /// Clears all digits and resets focus to slot 0 (`CodeInput::clear`).
    pub fn clear(&mut self) {
        self.digits.fill(None);
        self.focused_index = 0;
        self.error_border = false;
    }

    /// Clears digits, turns borders red, and triggers shake (`CodeInput::showError`).
    pub fn show_error(&mut self, now: Instant) {
        self.clear();
        self.error_border = true;
        self.shake.trigger(now);
    }

    /// Collects all entered digits into a string (`CodeInput::collectDigits`).
    #[must_use]
    pub fn collect_code(&self) -> String {
        let mut out = String::with_capacity(self.digits.len());
        for d in self.digits.iter().flatten() {
            out.push(char::from(b'0' + *d));
        }
        out
    }

    /// Returns `true` if every digit slot is filled.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.digits.iter().all(Option::is_some)
    }

    /// Sets digits from a string (stripping non-digits) (`CodeInput::setCode`).
    ///
    /// Returns `Some(code)` if all slots are now filled and ready for auto-submit.
    pub fn set_code(&mut self, text: &str) -> Option<String> {
        self.error_border = false;
        let only_digits: Vec<u8> = text
            .bytes()
            .filter(u8::is_ascii_digit)
            .take(self.digits.len())
            .map(|b| b - b'0')
            .collect();
        if only_digits.is_empty() {
            return None;
        }
        for (i, d) in only_digits.into_iter().enumerate() {
            self.digits[i] = Some(d);
        }
        self.focused_index = self
            .digits
            .iter()
            .position(Option::is_none)
            .unwrap_or_else(|| self.digits.len().saturating_sub(1));
        if self.is_complete() {
            Some(self.collect_code())
        } else {
            None
        }
    }

    /// Processes one typed digit `0..=9` (`CodeInput::processDigit`).
    ///
    /// Returns `Some(code)` when entering the final digit completes the code.
    pub fn input_digit(&mut self, digit: u8) -> Option<String> {
        if digit > 9 || self.digits.is_empty() {
            return None;
        }
        self.error_border = false;
        let len = self.digits.len();
        self.digits[self.focused_index] = Some(digit);
        self.focused_index = (self.focused_index + 1) % len;
        if self.focused_index == 0 {
            if self.is_complete() {
                self.focused_index = len - 1;
                return Some(self.collect_code());
            }
            if let Some(first_empty) = self.digits.iter().position(Option::is_none) {
                self.focused_index = first_empty;
            }
        }
        None
    }

    /// Processes Backspace matching `CodeInput::keyPressEvent`.
    pub fn backspace(&mut self) {
        if self.digits.is_empty() {
            return;
        }
        self.error_border = false;
        let was_empty = self.digits[self.focused_index].is_none();
        self.digits[self.focused_index] = None;
        self.focused_index = self.focused_index.saturating_sub(1);
        if was_empty {
            self.digits[self.focused_index] = None;
        }
    }

    /// Moves focus circularly left/right (`CodeInput::Circular`).
    pub fn move_focus(&mut self, delta: isize) {
        let len = self.digits.len() as isize;
        if len <= 0 {
            return;
        }
        let next = ((self.focused_index as isize + delta) % len + len) % len;
        self.focused_index = next as usize;
    }
}

/// Actions emitted by [`CodeStepState::show`].
#[derive(Clone, PartialEq, Eq)]
pub enum CodeStepAction {
    /// Submit the completed verification code.
    SubmitCode(String),
    /// User clicked `"Send code via SMS"` (`CodeWidget::noTelegramCode`).
    ResendViaSms,
    /// 1-second timer tick for the phone-call fallback countdown (`CodeWidget::sendCall`).
    TickCallTimer,
    /// User clicked `"Open Fragment"` on a Fragment anonymous-number code step.
    OpenFragment(String),
}

impl std::fmt::Debug for CodeStepAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SubmitCode(_) => "SubmitCode",
            Self::ResendViaSms => "ResendViaSms",
            Self::TickCallTimer => "TickCallTimer",
            Self::OpenFragment(_) => "OpenFragment",
        })
    }
}

/// UI state for the verification code step (`Intro::CodeWidget`).
pub struct CodeStepState {
    /// Segmented digit input widget state.
    pub input: SegmentedCodeInput,
    /// Optional delivery override (used for FlashCall / MissedCall previews and tests).
    pub delivery_override: Option<CodeDeliveryKind>,
    /// Last time the 1-second call countdown ticked.
    last_call_tick: Instant,
    /// Last submitted code (prevents duplicate submission of identical code).
    pub last_submitted_code: String,
    /// Optional status note (e.g. after clicking Open Fragment).
    pub info_note: Option<String>,
}

impl std::fmt::Debug for CodeStepState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeStepState")
            .field("input", &self.input)
            .finish_non_exhaustive()
    }
}

impl Default for CodeStepState {
    fn default() -> Self {
        Self::new()
    }
}

impl CodeStepState {
    /// Creates a new `CodeStepState`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            input: SegmentedCodeInput::new(5),
            delivery_override: None,
            last_call_tick: tg_app_core::clock::now(),
            last_submitted_code: String::new(),
            info_note: None,
        }
    }

    /// Resets the code input when entering a new code step of length `code_length`.
    pub fn prepare(&mut self, code_length: i32, now: Instant) {
        let len = if code_length > 0 {
            code_length as usize
        } else {
            5
        };
        self.input = SegmentedCodeInput::new(len);
        self.delivery_override = None;
        self.last_call_tick = now;
        self.last_submitted_code.clear();
        self.info_note = None;
    }

    /// Triggers error shake and clears the entered code.
    pub fn trigger_error(&mut self, now: Instant) {
        self.last_submitted_code.clear();
        self.input.show_error(now);
    }

    /// Renders the verification code step (`CodeWidget` + `CodeInput`).
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        place: &StepPlace,
        formatted_phone: &str,
        delivery: &CodeDeliveryKind,
        code_length: i32,
        code_by_telegram: bool,
        call_status: CallStatus,
        call_timeout_secs: i32,
        error_text: &str,
        now: Instant,
        palette: &Palette,
    ) -> Option<CodeStepAction> {
        let mut action = None;
        let expected_len = if code_length > 0 {
            code_length as usize
        } else {
            5
        };
        if self.input.len() != expected_len {
            self.input.set_length(expected_len);
        }

        // Advance 1-second call countdown when waiting (`CodeWidget::_callTimer`).
        if !code_by_telegram && call_status == CallStatus::Waiting {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
            if now.saturating_duration_since(self.last_call_tick) >= Duration::from_secs(1) {
                self.last_call_tick = now;
                action = Some(CodeStepAction::TickCallTimer);
            }
        }

        let effective_delivery = self.delivery_override.as_ref().unwrap_or(delivery);
        let is_fragment = matches!(effective_delivery, CodeDeliveryKind::Fragment { .. });
        let shake_dx = self.input.shake.offset(now);
        if self.input.shake.is_animating(now) {
            ui.ctx().request_repaint();
        }

        // Handle keyboard input for segmented digit boxes (`CodeInput::keyPressEvent`)
        let events = ui.input(|i| i.events.clone());
        let mut auto_submit_code: Option<String> = None;
        for ev in &events {
            match ev {
                Event::Text(text) => {
                    for ch in text.chars() {
                        if let Some(d) = ch.to_digit(10) {
                            if let Some(done) = self.input.input_digit(d as u8) {
                                auto_submit_code = Some(done);
                            }
                        } else if ch.is_alphabetic() {
                            self.input.shake.trigger(now);
                        }
                    }
                }
                Event::Paste(text) => {
                    if let Some(done) = self.input.set_code(text) {
                        auto_submit_code = Some(done);
                    }
                }
                Event::Key {
                    key, pressed: true, ..
                } => match key {
                    Key::Backspace => self.input.backspace(),
                    Key::ArrowLeft | Key::ArrowUp => self.input.move_focus(-1),
                    Key::ArrowRight | Key::ArrowDown | Key::Space => self.input.move_focus(1),
                    Key::Home => self.input.focused_index = 0,
                    Key::End => {
                        self.input.focused_index = self.input.len().saturating_sub(1);
                    }
                    Key::Enter => {
                        if self.input.is_complete() {
                            auto_submit_code = Some(self.input.collect_code());
                        } else {
                            self.input.shake.trigger(now);
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }

        if let Some(code) = auto_submit_code
            && code != self.last_submitted_code
        {
            self.last_submitted_code = code.clone();
            action = Some(CodeStepAction::SubmitCode(code));
        }

        let title = if is_fragment {
            tr::lng_intro_fragment_title()
        } else {
            formatted_phone.to_owned()
        };
        let description = effective_delivery.description_text(formatted_phone);
        show_step_head(ui, place, &title, &description, palette);

        // The digits (`CodeInput::setDigitsCountMax`, `CodeWidget::updateControlsGeometry`).
        let height = px(st::intro_code_digit_height);
        let width = height * DIGIT_WIDTH_RATIO;
        let skip = px(st::intro_code_digit_skip);
        let row = place.field(st::intro_step_field_top)
            + Vec2::new(
                skip - px(st::shake_shift) - px(st::line_width) + shake_dx,
                px(st::intro_phone_top) * 3.0,
            );
        for i in 0..self.input.len() {
            let corner = row + Vec2::new((width + skip) * i as f32, 0.0);
            let rect = Rect::from_min_size(corner, Vec2::new(width, height));
            let id = ui.scope_id().with(("intro_code_digit", i));
            let response = ui.interact(rect, id, Sense::click());
            if response.clicked() {
                self.input.focused_index = i;
            }
            let border = if self.input.error_border {
                palette.color("activeLineFgError")
            } else if i == self.input.focused_index {
                palette.window_active_text_fg
            } else {
                palette.color("windowBgRipple")
            };
            let radius = CornerRadius::same(px(st::box_radius) as u8);
            // The line is cut by the shape it goes around: its inner half is left.
            let line = Stroke::new(px(st::intro_code_digit_border_width) / 2.0, border);
            let painter = ui.painter();
            painter.rect_filled(rect, radius, palette.window_bg_over);
            painter.rect_stroke(rect, radius, line, StrokeKind::Inside);
            if let Some(digit) = self.input.digits()[i] {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    digit.to_string(),
                    FontSpec::from_tg(st::intro_code_digit_font).font_id(),
                    palette.window_fg,
                );
            }
        }

        // "Send code via SMS" or how long until the call.
        let below = Pos2::new(
            place.label(st::intro_step_field_top).x,
            row.y + height + px(st::intro_link_top),
        );
        if code_by_telegram {
            let label = tr::lng_code_no_telegram();
            if step_link(ui, below, LabelSide::Left, &label, palette).clicked() {
                action = Some(CodeStepAction::ResendViaSms);
            }
        } else if let Some(text) =
            format_call_status_text(code_by_telegram, call_status, call_timeout_secs)
        {
            let width = px(st::intro_next_button.width);
            let style = &st::intro_description;
            step_label(ui, below, LabelSide::Left, width, &text, style, palette);
        }

        let error_place = place.label(st::intro_error_below_link_top);
        let note = self.info_note.as_deref().unwrap_or_default();
        let shown = if error_text.is_empty() {
            note
        } else {
            error_text
        };
        step_error(ui, error_place, LabelSide::Left, shown, palette);

        let (label, style) = if is_fragment {
            (tr::lng_intro_fragment_button(), &st::intro_fragment_button)
        } else {
            (tr::lng_intro_next(), &st::intro_next_button)
        };
        let corner = place.field(st::intro_next_top);
        if step_button(ui, corner, &label, style, false, palette).clicked() {
            if let CodeDeliveryKind::Fragment { url } = effective_delivery {
                action = Some(CodeStepAction::OpenFragment(url.clone()));
            } else if self.input.is_complete() {
                let code = self.input.collect_code();
                self.last_submitted_code = code.clone();
                action = Some(CodeStepAction::SubmitCode(code));
            } else {
                self.input.shake.trigger(now);
            }
        }

        action
    }
}
