//! Login email setup step (`Intro::EmailWidget`).
//!
//! Port origin: `Telegram/SourceFiles/intro/intro_email.h` and
//! `Telegram/SourceFiles/intro/intro_email.cpp`.

use std::time::Instant;

use egui::{Key, Pos2, Rect, Ui, Vec2};
use tg_lang::tr;

use crate::intro::style::{
    LabelSide, ShakeAnimation, StepField, StepPlace, next_button, step_label,
};
use tg_app_core::stand_in::theme::Palette;
use tg_ui::style::px;
use tg_ui::tg_style::st;

/// Actions emitted by [`EmailStepState::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmailStepAction {
    /// Submit the entered login email address (`account.sendVerifyEmailCode`).
    Submit(String),
}

/// UI state for `LoginStep::EmailSetup` (`Intro::EmailWidget`).
#[derive(Debug)]
pub struct EmailStepState {
    /// Email address text field value.
    pub email_input: String,
    /// Shake animation on invalid / disallowed email error.
    pub shake: ShakeAnimation,
    /// Focus request when step activates.
    pub request_focus: bool,
}

impl Default for EmailStepState {
    fn default() -> Self {
        Self::new()
    }
}

impl EmailStepState {
    /// Creates a new `EmailStepState`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            email_input: String::new(),
            shake: ShakeAnimation::default(),
            request_focus: true,
        }
    }

    /// Resets the email step state.
    pub fn reset(&mut self) {
        self.email_input.clear();
        self.shake.stop();
        self.request_focus = true;
    }

    /// Triggers input shake and refocuses the email field.
    pub fn trigger_error(&mut self, now: Instant) {
        self.shake.trigger(now);
        self.request_focus = true;
    }

    /// Renders the Login Email Setup step (`EmailWidget`).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        place: &StepPlace,
        error_text: &str,
        now: Instant,
        palette: &Palette,
    ) -> Option<EmailStepAction> {
        let mut action = None;
        let shake_dx = self.shake.offset(now);
        if self.shake.is_animating(now) {
            ui.ctx().request_repaint();
        }

        // One column from the top of the step (`EmailWidget`).
        let width = px(st::intro_next_button.width);
        let title = step_label(
            ui,
            place.field(tg_ui::tg_style::types::Pixels::new(0)),
            LabelSide::Left,
            width,
            &tr::lng_intro_email_setup_title(),
            &st::intro_title,
            palette,
        );
        let below = title.left_bottom() + Vec2::new(0.0, px(st::line_width) * 2.0);
        let about = step_label(
            ui,
            below,
            LabelSide::Left,
            width,
            &tr::lng_settings_cloud_login_email_about(),
            &st::intro_description,
            palette,
        );
        let size = (px(st::settings_cloud_password_icon_size) / 3.0).floor() * 2.0;
        let center_x = title.left() + width / 2.0;
        let icon = Rect::from_center_size(
            Pos2::new(center_x, about.bottom() + size / 2.0),
            Vec2::splat(size),
        );
        let letter = crate::settings::animation::EMAIL;
        crate::settings::animation::show(ui, icon, "intro_email", letter);

        let field_style = &st::setting_local_passcode_input_field;
        let field_left = (center_x - px(field_style.width) / 2.0).round();
        let resp = StepField {
            id: "intro_email_setup_field",
            value: &mut self.email_input,
            placeholder: &tr::lng_settings_cloud_login_email_placeholder(),
            style: field_style,
            is_password: false,
            has_error: !error_text.is_empty(),
        }
        .show(ui, Pos2::new(field_left, icon.bottom()), shake_dx, palette);
        if self.request_focus {
            resp.request_focus();
            self.request_focus = false;
        }
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

        let error_top =
            icon.bottom() + px(field_style.height_min) + px(st::default_vertical_list_skip);
        step_label(
            ui,
            Pos2::new(center_x, error_top),
            LabelSide::Center,
            width,
            error_text,
            &st::setting_local_passcode_error,
            palette,
        );

        if next_button(ui, place, &tr::lng_intro_next(), palette).clicked() || enter {
            let trimmed = self.email_input.trim().to_owned();
            if trimmed.is_empty() {
                self.trigger_error(now);
            } else {
                action = Some(EmailStepAction::Submit(trimmed));
            }
        }

        action
    }
}
