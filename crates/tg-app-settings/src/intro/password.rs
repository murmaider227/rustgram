//! Two-step verification cloud password, email recovery, and account reset step.
//!
//! Port origin: `Telegram/SourceFiles/intro/intro_password_check.cpp` and
//! `Telegram/SourceFiles/intro/intro_widget.cpp` (`showResetButton`, `resetAccount`).

use std::time::Instant;

use egui::{
    Align, CornerRadius, Frame, Id, Key, Layout, Margin, Order, Pos2, RichText, Sense, Stroke, Ui,
    Vec2,
};
use tg_api::login::{CloudPasswordState, NewCloudPassword, PasswordCheckMode};
use tg_lang::tr;

use crate::intro::phone::show_simple_inform_modal;
use crate::intro::style::{
    LabelSide, ShakeAnimation, StepField, StepPlace, next_button, show_step_head, step_button,
    step_button_width, step_error, step_label, step_link,
};
use tg_app_core::stand_in::theme::Palette;
use tg_ui::style::px;
use tg_ui::tg_style::st;

/// Formats `2FA_CONFIRM_WAIT_<seconds>` using tdesktop's exact day/hour/minute breakdown
/// (`Intro::Widget::resetAccount` in `intro_widget.cpp:573-615`).
#[must_use]
pub fn format_reset_confirm_wait(formatted_phone: &str, seconds: u32) -> String {
    let adjusted = seconds.saturating_add(59);
    let days = i64::from(adjusted / 86_400);
    let hours = i64::from((adjusted % 86_400) / 3_600);
    let minutes = i64::from((adjusted % 3_600) / 60);
    let minutes_str = tr::lng_minutes(minutes);
    let when = if days > 0 {
        let days_str = tr::lng_days(days);
        let hours_str = tr::lng_hours(hours);
        tr::lng_signin_reset_in_days(&days_str, &hours_str, &minutes_str)
    } else if hours > 0 {
        let hours_str = tr::lng_hours(hours);
        tr::lng_signin_reset_in_hours(&hours_str, &minutes_str)
    } else {
        minutes_str
    };
    tr::lng_signin_reset_wait(formatted_phone, &when)
}

/// Active modal box inside the Password step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordModal {
    /// Inform modal shown when `has_recovery == false` (`lng_signin_no_email_forgot`).
    NoEmailForgot,
    /// Inform modal shown when user clicks `"Unable to access your email?"` (`lng_signin_cant_email_forgot`).
    CantEmailForgot,
    /// Confirmation modal warning that Telegram Passport data will be lost on recovery.
    PassportWarning,
    /// Whether the account shall go on without a password after the old one was recovered.
    NoNewPassword,
    /// Confirmation dialog before calling `account.deleteAccount` (`lng_signin_sure_reset`).
    ConfirmReset,
    /// Inform dialog showing `2FA_CONFIRM_WAIT_X` or `2FA_RECENT_CONFIRM`.
    ResetNotice(String),
}

/// Actions emitted by [`PasswordStepState::show`].
#[derive(Clone, PartialEq, Eq)]
pub enum PasswordStepAction {
    /// Submit 2FA cloud password for SRP check.
    SubmitPassword(String),
    /// User clicked `"Forgot password?"` when recovery email is available.
    RequestRecovery,
    /// Submit 2FA email recovery code.
    SubmitRecoveryCode(String),
    /// The person cannot read the letter: back to the password.
    LeaveRecovery,
    /// Back from the new password to the code of the letter.
    LeaveNewPassword,
    /// The code was right: set this password, or none after the question was answered.
    CompleteRecovery(Option<NewCloudPassword>),
    /// User confirmed destructive account reset (`account.deleteAccount`).
    ConfirmAccountReset,
}

/// Without passwords and codes: they do not belong into a log.
impl std::fmt::Debug for PasswordStepAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SubmitPassword(_) => "SubmitPassword",
            Self::RequestRecovery => "RequestRecovery",
            Self::SubmitRecoveryCode(_) => "SubmitRecoveryCode",
            Self::LeaveRecovery => "LeaveRecovery",
            Self::LeaveNewPassword => "LeaveNewPassword",
            Self::CompleteRecovery(Some(_)) => "CompleteRecovery(new password)",
            Self::CompleteRecovery(None) => "CompleteRecovery(no password)",
            Self::ConfirmAccountReset => "ConfirmAccountReset",
        })
    }
}

/// UI state for `LoginStep::PasswordCheck` (`Intro::PasswordCheckWidget`).
pub struct PasswordStepState {
    /// Current plaintext password input buffer.
    pub password_input: String,
    /// Whether the password field is temporarily revealed.
    pub show_password: bool,
    /// Current email recovery code input buffer.
    pub recovery_code_input: String,
    /// The password that takes the place of the forgotten one (`PasscodeBox::_newPasscode`).
    pub new_password: String,
    /// The new password once more (`PasscodeBox::_reenterPasscode`).
    pub confirm_password: String,
    /// The hint of the new password (`PasscodeBox::_passwordHint`).
    pub new_hint: String,
    /// Why the new password was not taken (`PasscodeBox::_newError`).
    new_error: Option<String>,
    /// The field that gets the keyboard next on the page of the new password.
    focus_field: Option<NewField>,
    /// Whether the bottom red `"Reset your account"` button has been unlocked.
    pub reset_button_visible: bool,
    /// Active modal overlay, if any.
    pub modal: Option<PasswordModal>,
    /// Horizontal shake animation on invalid password or recovery code.
    pub shake: ShakeAnimation,
    /// Focus request on entering step or after error.
    pub request_focus: bool,
}

/// The fields of the new password, in the order Enter goes through them (`PasscodeBox::submit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewField {
    Password,
    Confirm,
    Hint,
}

/// Without what was typed.
impl std::fmt::Debug for PasswordStepState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordStepState")
            .field("modal", &self.modal)
            .finish_non_exhaustive()
    }
}

impl Default for PasswordStepState {
    fn default() -> Self {
        Self::new()
    }
}

impl PasswordStepState {
    /// Creates a new `PasswordStepState`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            password_input: String::new(),
            show_password: false,
            recovery_code_input: String::new(),
            new_password: String::new(),
            confirm_password: String::new(),
            new_hint: String::new(),
            new_error: None,
            focus_field: None,
            reset_button_visible: false,
            modal: None,
            shake: ShakeAnimation::default(),
            request_focus: true,
        }
    }

    /// Forgets all inputs and modals when a `PasswordCheck` step is entered or left.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// The code of the letter was right: a new password is asked for.
    pub fn ask_new_password(&mut self) {
        self.reset();
        self.focus_field = Some(NewField::Password);
    }

    /// Takes the new password as `PasscodeBox::save` does, or tells what is wrong with it.
    fn take_new_password(&mut self, now: Instant) -> Option<NewCloudPassword> {
        let (field, error) = if self.new_password.is_empty() {
            (NewField::Password, None)
        } else if self.new_password != self.confirm_password {
            let differ = !self.confirm_password.is_empty();
            let differ = differ.then(tr::lng_cloud_password_differ);
            (NewField::Confirm, differ)
        } else if self.new_password == self.new_hint {
            (NewField::Password, Some(tr::lng_cloud_password_bad()))
        } else {
            self.new_error = None;
            return Some(NewCloudPassword {
                password: self.new_password.clone(),
                hint: self.new_hint.clone(),
            });
        };
        self.new_error = error;
        self.focus_field = Some(field);
        self.shake.trigger(now);
        None
    }

    /// Triggers input shake and refocuses the active input.
    pub fn trigger_error(&mut self, now: Instant) {
        self.shake.trigger(now);
        self.request_focus = true;
    }

    /// Reveals the bottom `"Reset your account"` button (`PasswordCheckWidget::showReset`).
    pub fn reveal_reset_button(&mut self) {
        self.reset_button_visible = true;
        self.recovery_code_input.clear();
        self.request_focus = true;
    }

    /// The page of the new password (`PasscodeBox` with `CloudFields::fromRecoveryCode`). "Disable"
    /// is the link of `settings_cloud_password_input.cpp`, with a question before it.
    fn show_new_password(
        &mut self,
        ui: &mut Ui,
        place: &StepPlace,
        error_text: &str,
        now: Instant,
        palette: &Palette,
    ) -> Option<PasswordStepAction> {
        let shake_dx = self.shake.offset(now);
        let mut saved = false;
        let mut action = None;
        show_step_head(
            ui,
            place,
            &tr::lng_cloud_password_change(),
            &tr::lng_cloud_password_about(),
            palette,
        );
        let mut top = place.field(st::intro_password_top);
        let has_error = self.new_error.is_some() || !error_text.is_empty();
        let fields = [
            (NewField::Password, tr::lng_cloud_password_enter_new()),
            (NewField::Confirm, tr::lng_cloud_password_confirm_new()),
            (NewField::Hint, tr::lng_cloud_password_change_hint()),
        ];
        for (field, placeholder) in fields {
            let (id, value) = match field {
                NewField::Password => ("intro_new_password", &mut self.new_password),
                NewField::Confirm => ("intro_new_password_again", &mut self.confirm_password),
                NewField::Hint => ("intro_new_password_hint", &mut self.new_hint),
            };
            let is_hidden = field != NewField::Hint;
            let field_is_wrong = has_error && is_hidden;
            let resp = StepField {
                id,
                value,
                placeholder: &placeholder,
                style: &st::setting_local_passcode_input_field,
                is_password: is_hidden,
                has_error: field_is_wrong,
            }
            .show(ui, top, if is_hidden { shake_dx } else { 0.0 }, palette);
            top.y += px(st::setting_local_passcode_input_field.height_min);
            if resp.changed() {
                self.new_error = None;
            }
            if self.focus_field == Some(field) && self.modal.is_none() {
                resp.request_focus();
                self.focus_field = None;
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                match field {
                    NewField::Password => self.focus_field = Some(NewField::Confirm),
                    NewField::Confirm
                        if !self.new_password.is_empty() && !self.confirm_password.is_empty() =>
                    {
                        self.focus_field = Some(NewField::Hint);
                    }
                    NewField::Confirm | NewField::Hint => saved = true,
                }
            }
        }
        let error = self.new_error.as_deref().unwrap_or(error_text);
        let error_place = top + Vec2::new(px(st::button_radius), 0.0);
        step_error(ui, error_place, LabelSide::Left, error, palette);
        let save = next_button(ui, place, &tr::lng_settings_save(), palette);
        if save.clicked() || saved {
            let new = self.take_new_password(now);
            action = new.map(|new| PasswordStepAction::CompleteRecovery(Some(new)));
        }
        let links = place.label(st::intro_next_top)
            + Vec2::new(0.0, save.rect.height() + px(st::intro_link_top));
        let cancel = step_link(ui, links, LabelSide::Left, &tr::lng_cancel(), palette);
        if cancel.clicked() {
            action = Some(PasswordStepAction::LeaveNewPassword);
        }
        let disable = Pos2::new(cancel.rect.right() + px(st::intro_link_top), links.y);
        let label = tr::lng_settings_auto_night_disable();
        if step_link(ui, disable, LabelSide::Left, &label, palette).clicked() {
            self.modal = Some(PasswordModal::NoNewPassword);
        }
        action
    }

    /// The page of the password or of the code from the letter
    /// (`PasswordCheckWidget::updateControlsGeometry`).
    #[allow(clippy::too_many_arguments)]
    fn show_password_page(
        &mut self,
        ui: &mut Ui,
        place: &StepPlace,
        password_state: &CloudPasswordState,
        mode: &PasswordCheckMode,
        error_text: &str,
        shake: f32,
        now: Instant,
        palette: &Palette,
    ) -> Option<PasswordStepAction> {
        let mut action = None;
        let recovery = match mode {
            PasswordCheckMode::Recovery { email_pattern } => Some(email_pattern),
            _ => None,
        };
        let description = recovery.map_or_else(tr::lng_signin_desc, |email| {
            tr::lng_signin_recover_desc(email)
        });
        show_step_head(ui, place, &tr::lng_signin_title(), &description, palette);

        let (id, value, placeholder, top) = if recovery.is_some() {
            (
                "intro_recovery_code_field",
                &mut self.recovery_code_input,
                tr::lng_signin_code(),
                st::intro_step_field_top,
            )
        } else {
            (
                "intro_password_field",
                &mut self.password_input,
                tr::lng_signin_password(),
                st::intro_password_top,
            )
        };
        let field = StepField {
            id,
            value,
            placeholder: &placeholder,
            style: &st::intro_password,
            is_password: recovery.is_none() && !self.show_password,
            has_error: !error_text.is_empty(),
        }
        .show(ui, place.field(top), shake, palette);
        tg_ui::widgets::input_field::forget_undo(ui.ctx(), field.id);
        if self.request_focus && self.modal.is_none() {
            field.request_focus();
            self.request_focus = false;
        }
        let is_entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

        if recovery.is_none() && !password_state.hint.is_empty() {
            step_label(
                ui,
                place.label(st::intro_password_hint_top),
                LabelSide::Left,
                px(st::intro_next_button.width),
                &tr::lng_signin_hint(&password_state.hint),
                &st::intro_password_hint,
                palette,
            );
        }
        let below_field = px(st::intro_password.height_min) + px(st::intro_link_top);
        let link = place.label(st::intro_step_field_top) + Vec2::new(0.0, below_field);
        let label = if recovery.is_some() {
            tr::lng_signin_try_password()
        } else {
            tr::lng_signin_recover()
        };
        if step_link(ui, link, LabelSide::Left, &label, palette).clicked() {
            if recovery.is_some() {
                self.modal = Some(PasswordModal::CantEmailForgot);
            } else if password_state.has_recovery {
                action = Some(PasswordStepAction::RequestRecovery);
            } else {
                self.modal = Some(PasswordModal::NoEmailForgot);
            }
        }

        let error = place.label(st::intro_error_below_link_top);
        step_error(ui, error, LabelSide::Left, error_text, palette);

        let submit = next_button(ui, place, &tr::lng_intro_submit(), palette);
        if submit.clicked() || is_entered {
            if recovery.is_some() {
                let code = self.recovery_code_input.trim().to_owned();
                if code.is_empty() {
                    self.trigger_error(now);
                } else if password_state.not_empty_passport {
                    self.modal = Some(PasswordModal::PassportWarning);
                } else {
                    action = Some(PasswordStepAction::SubmitRecoveryCode(code));
                }
            } else if self.password_input.is_empty() {
                self.trigger_error(now);
            } else {
                action = Some(PasswordStepAction::SubmitPassword(
                    self.password_input.clone(),
                ));
            }
        }

        // `Intro::Widget::showResetButton`: at the bottom of the page.
        if self.reset_button_visible && recovery.is_none() {
            let style = &st::intro_reset_button;
            let label = tr::lng_signin_reset_account();
            let width = step_button_width(ui, &label, style, true, palette);
            let corner = Pos2::new(
                (place.page.center().x - width / 2.0).round(),
                place.page.bottom() - px(st::intro_reset_bottom) - px(style.height),
            );
            if step_button(ui, corner, &label, style, true, palette).clicked() {
                self.modal = Some(PasswordModal::ConfirmReset);
            }
        }
        action
    }

    /// Renders the 2FA password / recovery step (`PasswordCheckWidget`).
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        place: &StepPlace,
        password_state: &CloudPasswordState,
        mode: &PasswordCheckMode,
        error_text: &str,
        now: Instant,
        palette: &Palette,
    ) -> Option<PasswordStepAction> {
        let mut action = None;
        let shake_dx = self.shake.offset(now);
        if self.shake.is_animating(now) {
            ui.ctx().request_repaint();
        }

        if matches!(mode, PasswordCheckMode::RecoveryVerified { .. }) {
            action = self.show_new_password(ui, place, error_text, now, palette);
        } else {
            action = self
                .show_password_page(
                    ui,
                    place,
                    password_state,
                    mode,
                    error_text,
                    shake_dx,
                    now,
                    palette,
                )
                .or(action);
        }

        // Modals
        if let Some(modal) = self.modal.clone() {
            match modal {
                PasswordModal::NoEmailForgot => {
                    if show_simple_inform_modal(
                        ui.ctx(),
                        "intro_no_email_forgot",
                        &tr::lng_signin_no_email_forgot(),
                        palette,
                    ) {
                        self.modal = None;
                        self.reveal_reset_button();
                    }
                }
                PasswordModal::CantEmailForgot => {
                    if show_simple_inform_modal(
                        ui.ctx(),
                        "intro_cant_email_forgot",
                        &tr::lng_signin_cant_email_forgot(),
                        palette,
                    ) {
                        self.modal = None;
                        self.reveal_reset_button();
                        action = Some(PasswordStepAction::LeaveRecovery);
                    }
                }
                PasswordModal::ResetNotice(msg) => {
                    if show_simple_inform_modal(ui.ctx(), "intro_reset_notice", &msg, palette) {
                        self.modal = None;
                    }
                }
                PasswordModal::PassportWarning => {
                    match show_confirm_modal(
                        ui.ctx(),
                        "intro_passport_warning",
                        &tr::lng_cloud_password_passport_losing(),
                        &tr::lng_continue(),
                        false,
                        palette,
                    ) {
                        Some(true) => {
                            self.modal = None;
                            let code = self.recovery_code_input.trim().to_owned();
                            action = Some(PasswordStepAction::SubmitRecoveryCode(code));
                        }
                        Some(false) => {
                            self.modal = None;
                        }
                        None => {}
                    }
                }
                PasswordModal::NoNewPassword => {
                    let answer = show_confirm_modal(
                        ui.ctx(),
                        "intro_no_new_password",
                        &tr::lng_settings_cloud_password_manage_disable_sure(),
                        &tr::lng_settings_auto_night_disable(),
                        true,
                        palette,
                    );
                    if answer.is_some() {
                        self.modal = None;
                        self.focus_field = Some(NewField::Password);
                    }
                    if answer == Some(true) {
                        action = Some(PasswordStepAction::CompleteRecovery(None));
                    }
                }
                PasswordModal::ConfirmReset => {
                    match show_confirm_modal(
                        ui.ctx(),
                        "intro_confirm_reset",
                        &tr::lng_signin_sure_reset(),
                        &tr::lng_signin_reset(),
                        true,
                        palette,
                    ) {
                        Some(true) => {
                            self.modal = None;
                            action = Some(PasswordStepAction::ConfirmAccountReset);
                        }
                        Some(false) => {
                            self.modal = None;
                        }
                        None => {}
                    }
                }
            }
        }

        action
    }
}

/// Renders a two-button confirm modal (`Ui::MakeConfirmBox`). Returns `Some(true)` on confirm,
/// `Some(false)` on cancel, or `None` while still open.
pub(crate) fn show_confirm_modal(
    ctx: &egui::Context,
    id_salt: &str,
    message: &str,
    confirm_label: &str,
    destructive: bool,
    palette: &Palette,
) -> Option<bool> {
    let over = tg_ui::over::Over::page(ctx, id_salt);
    let screen = ctx.content_rect();
    let mut result = None;
    if over.back() {
        result = Some(false);
    }

    egui::Area::new(Id::unique(format!("{id_salt}_backdrop")))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            tg_ui::dim::dim(ui.painter(), screen, 1.0);
            if over.beside(resp.clicked()) {
                result = Some(false);
            }
        });

    let box_w = 350.0_f32.min(screen.width() - 32.0);
    let box_pos = Pos2::new(screen.center().x - box_w * 0.5, screen.center().y - 100.0);

    egui::Area::new(Id::unique(id_salt))
        .order(Order::Tooltip)
        .fixed_pos(box_pos)
        .show(ctx, |ui| {
            Frame::NONE
                .fill(palette.window_bg)
                .corner_radius(CornerRadius::same(8))
                .stroke(Stroke::new(1.0, palette.divider))
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(box_w - 40.0);
                    ui.label(RichText::new(message).size(14.0).color(palette.window_fg));
                    ui.add_space(20.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let confirm_color = if destructive {
                            palette.attention_fg
                        } else {
                            palette.window_active_text_fg
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(confirm_label.to_uppercase())
                                        .size(13.0)
                                        .strong()
                                        .color(confirm_color),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            result = Some(true);
                        }
                        ui.add_space(16.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(tr::lng_cancel().to_uppercase())
                                        .size(13.0)
                                        .strong()
                                        .color(palette.window_active_text_fg),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            result = Some(false);
                        }
                    });
                });
        });

    result
}
