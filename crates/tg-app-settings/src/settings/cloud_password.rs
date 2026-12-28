//! Two-Step Verification (Cloud Password) multi-step setup and management wizard.
//!
//! Port origin: `Telegram/SourceFiles/settings/cloud_password/`
//! (`settings_cloud_password_start.cpp`, `settings_cloud_password_input.cpp`,
//! `settings_cloud_password_hint.cpp`, `settings_cloud_password_email.cpp`,
//! `settings_cloud_password_email_confirm.cpp`, `settings_cloud_password_manage.cpp`).

use egui::Ui;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, InputFieldStyle, RoundButtonStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::buttons::RoundButton;
use tg_ui::widgets::input_field::{InputField, submitted};

use super::backend::{
    CloudPasswordError, CloudPasswordState, SettingsBackend, SettingsQueue, SettingsRead,
};
use super::boxes::{BoxButton, Pressed, box_error, confirm_box};
use super::strings;
use super::widgets::{
    SettingsIconKind, settings_card, settings_divider, settings_row, subsection_title,
};
use super::work::{self, CARD, Page, PageWork, Task, asking_button, lock_fields};

/// Wizard step for Two-Step Verification (`settings/cloud_password/*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloudPasswordStep {
    /// Entry screen: shows Start CTA when disabled, or EnterCurrent / Manage when enabled.
    #[default]
    Start,
    /// Verify existing 2FA password before managing/changing/disabling.
    EnterCurrent,
    /// Manage enabled 2FA password (Change Password / Turn Off / Change Recovery Email).
    Manage,
    /// Step 1 of setup/change: enter and confirm new password.
    InputPassword,
    /// Step 2 of setup/change: enter optional hint (validated != password).
    Hint,
    /// Step 3 of setup/change: enter recovery email or skip with warning.
    Email,
    /// Step 4: verify 6-digit email confirmation code.
    EmailConfirm,
    /// Confirm disabling 2FA password.
    DisableConfirm,
}

/// Persistent wizard state for Two-Step Verification.
#[derive(Clone, Default)]
pub struct CloudPasswordWizard {
    /// Active wizard step.
    pub step: CloudPasswordStep,
    /// Whether this flow is changing an existing password (vs creating one).
    pub is_changing: bool,
    /// Whether this flow is only updating recovery email.
    pub email_only: bool,
    /// Verified current password held in memory for the duration of the wizard.
    pub verified_current: String,
    /// Input buffer for current password check.
    pub current_input: String,
    /// New password input buffer.
    pub new_password: String,
    /// Re-entered new password buffer.
    pub confirm_password: String,
    /// Optional password hint buffer.
    pub hint: String,
    /// Optional recovery email buffer.
    pub email: String,
    /// 6-digit email verification code buffer.
    pub email_code: String,
    /// Whether the "Skip recovery email?" warning is shown.
    pub confirm_skip_email: bool,
    /// The password is being set without a recovery email.
    pub skipping: bool,
    /// Validation or backend error message.
    pub error: Option<String>,
    /// When somebody used the page last.
    pub used_at: Option<f64>,
    /// What the server is asked for.
    pub work: PageWork<Self>,
}

/// Without what was typed: passwords and codes do not belong into a log.
impl std::fmt::Debug for CloudPasswordWizard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudPasswordWizard")
            .field("step", &self.step)
            .field("work", &self.work)
            .finish_non_exhaustive()
    }
}

impl Page for CloudPasswordWizard {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    fn show_error(&mut self, _task: Task, text: String) {
        self.error = Some(text);
    }
}

/// The error as every request tells it, so that the line under the field has plain words.
fn raw(error: CloudPasswordError) -> String {
    match error {
        // The bare name of a refusal; everything else is a request without an answer.
        CloudPasswordError::Server(name) if !name.contains(' ') => {
            format!("RPC error 400: {name}")
        }
        CloudPasswordError::Server(text) => text,
        error => error.to_string(),
    }
}

/// What a step asks the server for.
enum Ask {
    /// Is the typed password the current one?
    Verify,
    /// Sets the password, the hint and, unless it was skipped, the recovery email.
    Set {
        email: Option<String>,
    },
    ConfirmEmail,
    AbortEmail,
    Disable,
}

impl CloudPasswordWizard {
    /// Asks the server. The step stays until the answer and nothing else can be asked meanwhile,
    /// so no password goes out twice.
    fn ask(&mut self, what: Ask, has_password: bool, backend: &mut dyn SettingsBackend) {
        if self.work.is_busy(CARD) {
            return;
        }
        self.error = None;
        let current = has_password.then(|| self.verified_current.clone());
        let queue = SettingsQueue::Password;
        match what {
            Ask::Verify => {
                let typed = self.current_input.clone();
                let ask = move |backend: &mut dyn SettingsBackend| {
                    let answer = backend.verify_cloud_password(&typed);
                    answer.map(|()| typed).map_err(raw)
                };
                work::save(self, backend, queue, CARD, ask, |wizard, typed, is_open| {
                    if is_open {
                        wizard.verified_current = typed;
                        wizard.current_input.clear();
                        wizard.step = CloudPasswordStep::Manage;
                    }
                    None
                });
            }
            Ask::Set { email } => {
                let (new, hint) = (self.new_password.clone(), self.hint.clone());
                let ask = move |backend: &mut dyn SettingsBackend| {
                    let set = backend.set_cloud_password(
                        current.as_deref(),
                        &new,
                        &hint,
                        email.as_deref(),
                    );
                    // Without a code to wait for the email is confirmed already.
                    set.map(|now| {
                        (
                            new,
                            email.filter(|_| !now.unconfirmed_email_pattern.is_empty()),
                        )
                    })
                    .map_err(raw)
                };
                let saved = |wizard: &mut Self, (new, email): (String, Option<String>), is_open| {
                    // Also after "Cancel": from now on this is the password. Not after the page was
                    // closed: it asks for the password again.
                    if is_open || !wizard.verified_current.is_empty() {
                        wizard.verified_current = new;
                    }
                    match email {
                        Some(email) => {
                            if is_open {
                                wizard.step = CloudPasswordStep::EmailConfirm;
                            }
                            Some(tr::lng_cloud_password_waiting_code(&email))
                        }
                        None => {
                            if is_open {
                                wizard.reset_drafts(true);
                            }
                            Some(tr::lng_cloud_password_was_set())
                        }
                    }
                };
                work::save(self, backend, queue, CARD, ask, saved);
            }
            Ask::ConfirmEmail => {
                let code = self.email_code.clone();
                let ask = move |backend: &mut dyn SettingsBackend| {
                    let answer = backend.confirm_recovery_email(&code);
                    answer.map_err(raw)
                };
                let done = strings::CLOUD_PWD_EMAIL_CONFIRMED_TOAST;
                self.end_email(backend, ask, done);
            }
            Ask::AbortEmail => {
                let ask = |backend: &mut dyn SettingsBackend| {
                    let answer = backend.cancel_recovery_email();
                    answer.map_err(raw)
                };
                // A new password counts only with its email. Which one counts now is asked for.
                if !self.email_only {
                    self.verified_current.clear();
                }
                let done = strings::CLOUD_PWD_EMAIL_CANCELLED_TOAST;
                self.end_email(backend, ask, done);
            }
            Ask::Disable => {
                let password = self.verified_current.clone();
                let ask = move |backend: &mut dyn SettingsBackend| {
                    let answer = backend.disable_cloud_password(&password);
                    answer.map(drop).map_err(raw)
                };
                work::save(self, backend, queue, CARD, ask, |wizard, (), _| {
                    // Also after "Cancel": there is no password to manage any more.
                    wizard.verified_current.clear();
                    wizard.reset_drafts(false);
                    Some(tr::lng_cloud_password_removed())
                });
            }
        }
    }

    /// Confirms the recovery email or gives it up.
    fn end_email(
        &mut self,
        backend: &mut dyn SettingsBackend,
        ask: impl FnOnce(&mut dyn SettingsBackend) -> Result<CloudPasswordState, String>
        + Send
        + 'static,
        done: &'static str,
    ) {
        let queue = SettingsQueue::Password;
        work::save(self, backend, queue, CARD, ask, move |wizard, state, _| {
            wizard.reset_drafts(state.has_password);
            Some(done.to_owned())
        });
    }

    /// Synchronizes the initial wizard step with the backend's current 2FA state.
    pub fn sync_initial_step(&mut self, backend: &dyn SettingsBackend) {
        // The step follows the real state, not the placeholder shown while it loads.
        if work::missing(backend, SettingsRead::CloudPassword).is_some() {
            return;
        }
        let st = backend.cloud_password_state();
        if self.step == CloudPasswordStep::Start {
            if !st.unconfirmed_email_pattern.is_empty() {
                self.step = CloudPasswordStep::EmailConfirm;
            } else if st.has_password {
                self.step = if self.verified_current.is_empty() {
                    CloudPasswordStep::EnterCurrent
                } else {
                    CloudPasswordStep::Manage
                };
            }
        }
    }

    /// The page was left: whoever opens it next has to know the password. What it asked the server
    /// goes on, and is told.
    pub fn close(&mut self) {
        self.work.forget(CARD);
        let work = std::mem::take(&mut self.work);
        *self = Self {
            work,
            ..Self::default()
        };
    }

    /// One step back in the pages of a new password or a new email; `false` when the page itself is
    /// left. A code that is waited for stays waited for.
    pub fn step_back(&mut self, has_password: bool) -> bool {
        match self.step {
            CloudPasswordStep::InputPassword => self.reset_drafts(has_password),
            CloudPasswordStep::Email if self.email_only => self.reset_drafts(has_password),
            CloudPasswordStep::Hint => self.step = CloudPasswordStep::InputPassword,
            CloudPasswordStep::Email => {
                self.work.forget(CARD);
                self.confirm_skip_email = false;
                self.step = CloudPasswordStep::Hint;
            }
            CloudPasswordStep::DisableConfirm => self.step = CloudPasswordStep::Manage,
            CloudPasswordStep::Start
            | CloudPasswordStep::EnterCurrent
            | CloudPasswordStep::Manage
            | CloudPasswordStep::EmailConfirm => return false,
        }
        self.error = None;
        true
    }

    /// Whether nobody did anything on the page for ten minutes: it closes itself then
    /// (`kAutoCloseTimeout`), and the password is asked for again.
    pub fn is_left_alone(&mut self, ctx: &egui::Context) -> bool {
        const AUTO_CLOSE: f64 = 600.0;
        let (now, is_used) = ctx.input(|i| {
            let used = i.events.iter().any(|event| {
                // A pointer that leaves the window is nobody at the computer.
                !matches!(
                    event,
                    egui::Event::PointerGone | egui::Event::WindowFocused(false)
                )
            });
            (i.time, used)
        });
        let since = *self.used_at.get_or_insert(now);
        if is_used {
            self.used_at = Some(now);
        }
        // What was typed after ten minutes comes too late.
        let left = AUTO_CLOSE - (now - since);
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        left <= 0.0
    }

    /// Clears sensitive draft fields and resets back to Manage or Start.
    pub fn reset_drafts(&mut self, has_password: bool) {
        self.work.forget(CARD);
        self.new_password.clear();
        self.confirm_password.clear();
        self.hint.clear();
        self.email.clear();
        self.email_code.clear();
        self.confirm_skip_email = false;
        self.error = None;
        self.is_changing = false;
        self.email_only = false;
        self.step = if has_password && !self.verified_current.is_empty() {
            CloudPasswordStep::Manage
        } else if has_password {
            CloudPasswordStep::EnterCurrent
        } else {
            CloudPasswordStep::Start
        };
    }

    /// Advances from [`CloudPasswordStep::InputPassword`] to [`CloudPasswordStep::Hint`].
    pub fn submit_new_password(&mut self) -> Result<(), String> {
        if self.new_password.is_empty() {
            return Err(strings::CLOUD_PWD_EMPTY_ERROR.to_owned());
        }
        if self.new_password != self.confirm_password {
            return Err(tr::lng_cloud_password_differ());
        }
        self.error = None;
        self.step = CloudPasswordStep::Hint;
        Ok(())
    }

    /// Advances from [`CloudPasswordStep::Hint`] to [`CloudPasswordStep::Email`].
    pub fn submit_hint(&mut self) -> Result<(), String> {
        let trimmed = self.hint.trim();
        if !trimmed.is_empty() && trimmed == self.new_password {
            return Err(tr::lng_cloud_password_bad());
        }
        self.error = None;
        self.step = CloudPasswordStep::Email;
        Ok(())
    }
}

/// Renders the Two-Step Verification (Cloud Password) multi-step section.
pub fn render_cloud_password_section(
    ui: &mut Ui,
    wizard: &mut CloudPasswordWizard,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    let mut ask = None;
    wizard.sync_initial_step(backend);
    let state = backend.cloud_password_state();
    let busy = wizard.work.is_busy(CARD);

    match wizard.step {
        CloudPasswordStep::Start => {
            subsection_title(ui, &tr::lng_settings_cloud_password_start_title(), colors);
            settings_card(ui, colors, |ui| {
                ui.label(
                    egui::RichText::new(tr::lng_settings_cloud_password_start_about())
                        .font(font_id_from_style(st::semibold_font))
                        .color(colors.color("windowBoldFg")),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(tr::lng_cloud_password_about())
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("windowSubTextFg")),
                );
                ui.add_space(12.0);
                // There may be a password already: none can be set before that is known.
                if let Some(text) = work::missing(backend, SettingsRead::CloudPassword) {
                    ui.label(
                        egui::RichText::new(text)
                            .font(font_id_from_style(st::normal_font))
                            .color(colors.color("windowSubTextFg")),
                    );
                    return;
                }
                if RoundButton::new(
                    &tr::lng_settings_cloud_password_password_subtitle(),
                    RoundButtonStyle::default_active(colors),
                )
                .show(ui)
                .clicked()
                {
                    wizard.is_changing = false;
                    wizard.email_only = false;
                    wizard.error = None;
                    wizard.step = CloudPasswordStep::InputPassword;
                }
            });
        }
        CloudPasswordStep::EnterCurrent => {
            subsection_title(
                ui,
                &tr::lng_settings_cloud_password_check_subtitle(),
                colors,
            );
            settings_card(ui, colors, |ui| {
                if !state.hint.is_empty() {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {}",
                            tr::lng_settings_cloud_password_hint_title(),
                            state.hint
                        ))
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("windowSubTextFg")),
                    );
                    ui.add_space(6.0);
                }
                let mut is_done = false;
                ui.scope(|ui| {
                    lock_fields(ui, busy);
                    let field = InputField::single_line(
                        "cloud_pwd_current",
                        &mut wizard.current_input,
                        &tr::lng_cloud_password_enter_old(),
                        InputFieldStyle::default_input(colors),
                    )
                    .password(true)
                    .error(wizard.error.is_some())
                    .main_field()
                    .show(ui);
                    is_done = submitted(ui, &field) && !busy;
                });
                render_error(ui, &wizard.error, colors);
                ui.add_space(10.0);
                is_done |= asking_button(
                    ui,
                    &tr::lng_continue(),
                    RoundButtonStyle::default_active(colors),
                    busy,
                    true,
                    colors,
                );
                if is_done {
                    ask = Some(Ask::Verify);
                }
            });
        }
        // "Turn off" is asked in a box over the page.
        CloudPasswordStep::Manage | CloudPasswordStep::DisableConfirm => {
            subsection_title(ui, &tr::lng_settings_cloud_password_start_title(), colors);
            settings_card(ui, colors, |ui| {
                let hint_text = if state.hint.is_empty() {
                    strings::CLOUD_PWD_NO_HINT.to_owned()
                } else {
                    format!(
                        "{}: {}",
                        tr::lng_settings_cloud_password_hint_title(),
                        state.hint
                    )
                };
                let email_text = if state.has_recovery {
                    format!(
                        "{}: {}",
                        tr::lng_settings_cloud_password_email_title(),
                        state.email_pattern
                    )
                } else if !state.unconfirmed_email_pattern.is_empty() {
                    tr::lng_cloud_password_waiting_code(&state.unconfirmed_email_pattern)
                } else {
                    strings::CLOUD_PWD_EMAIL_NOT_SET.to_owned()
                };
                ui.label(
                    egui::RichText::new(hint_text)
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("windowFg")),
                );
                ui.label(
                    egui::RichText::new(email_text)
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("windowSubTextFg")),
                );
            });
            settings_divider(ui, None, colors);

            let change_pwd_lbl = tr::lng_settings_cloud_password_manage_password_change();
            if settings_row(
                ui,
                &change_pwd_lbl,
                None,
                None,
                Some(SettingsIconKind::Key),
                false,
                false,
                colors,
            )
            .clicked()
            {
                wizard.is_changing = true;
                wizard.email_only = false;
                wizard.error = None;
                wizard.step = CloudPasswordStep::InputPassword;
            }

            let email_row_lbl = if state.has_recovery {
                tr::lng_settings_cloud_password_manage_email_change()
            } else {
                tr::lng_settings_cloud_password_manage_email_new()
            };
            if settings_row(
                ui,
                &email_row_lbl,
                None,
                if state.has_recovery {
                    Some(state.email_pattern.as_str())
                } else {
                    None
                },
                Some(SettingsIconKind::Account),
                false,
                false,
                colors,
            )
            .clicked()
            {
                wizard.is_changing = true;
                wizard.email_only = true;
                wizard.new_password = wizard.verified_current.clone();
                wizard.hint = state.hint.clone();
                wizard.error = None;
                wizard.step = CloudPasswordStep::Email;
            }

            if settings_row(
                ui,
                &tr::lng_cloud_password_remove(),
                None,
                None,
                Some(SettingsIconKind::Blocked),
                true,
                false,
                colors,
            )
            .clicked()
            {
                wizard.step = CloudPasswordStep::DisableConfirm;
            }
        }
        CloudPasswordStep::InputPassword => {
            let title = if wizard.is_changing {
                tr::lng_cloud_password_enter_new()
            } else {
                tr::lng_settings_cloud_password_password_subtitle()
            };
            subsection_title(ui, &title, colors);
            settings_card(ui, colors, |ui| {
                let first = InputField::single_line(
                    "cloud_pwd_new",
                    &mut wizard.new_password,
                    &tr::lng_cloud_password_enter_new(),
                    InputFieldStyle::default_input(colors),
                )
                .password(true)
                .main_field()
                .show(ui);
                ui.add_space(6.0);
                let again = InputField::single_line(
                    "cloud_pwd_confirm",
                    &mut wizard.confirm_password,
                    &tr::lng_cloud_password_confirm_new(),
                    InputFieldStyle::default_input(colors),
                )
                .password(true)
                .show(ui);
                // `SubmitPasswordFields`.
                let mut is_done = submitted(ui, &again);
                if submitted(ui, &first) {
                    again.request_focus();
                }
                render_error(ui, &wizard.error, colors);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    is_done |= RoundButton::new(
                        &tr::lng_continue(),
                        RoundButtonStyle::default_active(colors),
                    )
                    .show(ui)
                    .clicked();
                    if is_done && let Err(e) = wizard.submit_new_password() {
                        wizard.error =
                            Some(tg_app_core::user_error::box_error("cloud password", &e));
                    }
                    ui.add_space(8.0);
                    if RoundButton::new(&tr::lng_cancel(), RoundButtonStyle::default_light(colors))
                        .show(ui)
                        .clicked()
                    {
                        wizard.reset_drafts(state.has_password);
                    }
                });
            });
        }
        CloudPasswordStep::Hint => {
            subsection_title(ui, &tr::lng_settings_cloud_password_hint_subtitle(), colors);
            settings_card(ui, colors, |ui| {
                ui.label(
                    egui::RichText::new(tr::lng_settings_cloud_password_hint_about())
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("windowSubTextFg")),
                );
                ui.add_space(6.0);
                let field = InputField::single_line(
                    "cloud_pwd_hint",
                    &mut wizard.hint,
                    &tr::lng_cloud_password_hint(),
                    InputFieldStyle::default_input(colors),
                )
                .main_field()
                .show(ui);
                let mut is_done = submitted(ui, &field);
                render_error(ui, &wizard.error, colors);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    is_done |= RoundButton::new(
                        &tr::lng_continue(),
                        RoundButtonStyle::default_active(colors),
                    )
                    .show(ui)
                    .clicked();
                    if is_done && let Err(e) = wizard.submit_hint() {
                        wizard.error =
                            Some(tg_app_core::user_error::box_error("cloud password", &e));
                    }
                    ui.add_space(8.0);
                    if RoundButton::new(
                        &tr::lng_create_group_skip(),
                        RoundButtonStyle::default_light(colors),
                    )
                    .show(ui)
                    .clicked()
                    {
                        wizard.hint.clear();
                        wizard.error = None;
                        wizard.step = CloudPasswordStep::Email;
                    }
                });
            });
        }
        CloudPasswordStep::Email => {
            subsection_title(
                ui,
                &tr::lng_settings_cloud_password_email_subtitle(),
                colors,
            );
            settings_card(ui, colors, |ui| {
                ui.label(
                    egui::RichText::new(tr::lng_settings_cloud_password_email_about())
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("windowSubTextFg")),
                );
                ui.add_space(6.0);
                let mut is_done = false;
                ui.scope(|ui| {
                    lock_fields(ui, busy);
                    let field = InputField::single_line(
                        "cloud_pwd_email",
                        &mut wizard.email,
                        &tr::lng_cloud_password_email(),
                        InputFieldStyle::default_input(colors),
                    )
                    .main_field()
                    .show(ui);
                    is_done = submitted(ui, &field) && !busy;
                });
                render_error(ui, &wizard.error, colors);

                if wizard.confirm_skip_email {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(tr::lng_cloud_password_about_recover())
                            .font(font_id_from_style(st::normal_font))
                            .color(colors.color("boxTextFgError")),
                    );
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    is_done |= asking_button(
                        ui,
                        &tr::lng_settings_cloud_password_save(),
                        RoundButtonStyle::default_active(colors),
                        busy && !wizard.skipping,
                        !busy,
                        colors,
                    );
                    if is_done {
                        let email = wizard.email.trim();
                        if email.is_empty() {
                            wizard.error = Some(strings::CLOUD_PWD_ENTER_OR_SKIP.to_owned());
                        } else {
                            wizard.skipping = false;
                            ask = Some(Ask::Set {
                                email: Some(email.to_owned()),
                            });
                        }
                    }
                    ui.add_space(8.0);
                    if !wizard.email_only {
                        let skip_label = if wizard.confirm_skip_email {
                            &tr::lng_cloud_password_skip_email()
                        } else {
                            &tr::lng_create_group_skip()
                        };
                        if asking_button(
                            ui,
                            skip_label,
                            RoundButtonStyle::default_light(colors),
                            busy && wizard.skipping,
                            !busy,
                            colors,
                        ) {
                            if wizard.confirm_skip_email {
                                wizard.skipping = true;
                                ask = Some(Ask::Set { email: None });
                            } else {
                                wizard.confirm_skip_email = true;
                            }
                        }
                    } else if RoundButton::new(
                        &tr::lng_cancel(),
                        RoundButtonStyle::default_light(colors),
                    )
                    .show(ui)
                    .clicked()
                    {
                        wizard.reset_drafts(state.has_password);
                    }
                });
            });
        }
        CloudPasswordStep::EmailConfirm => {
            subsection_title(ui, &tr::lng_cloud_password_confirm(), colors);
            settings_card(ui, colors, |ui| {
                ui.label(
                    egui::RichText::new(tr::lng_cloud_password_waiting_code(
                        &state.unconfirmed_email_pattern,
                    ))
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
                );
                ui.add_space(6.0);
                let mut is_done = false;
                ui.scope(|ui| {
                    lock_fields(ui, busy);
                    let field = InputField::single_line(
                        "cloud_pwd_code",
                        &mut wizard.email_code,
                        strings::CLOUD_PWD_CODE_PH,
                        InputFieldStyle::default_input(colors),
                    )
                    .max_length(6)
                    .main_field()
                    .show(ui);
                    is_done = submitted(ui, &field) && !busy;
                });
                render_error(ui, &wizard.error, colors);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    is_done |= asking_button(
                        ui,
                        &tr::lng_settings_cloud_password_email_confirm(),
                        RoundButtonStyle::default_active(colors),
                        busy,
                        true,
                        colors,
                    );
                    if is_done {
                        ask = Some(Ask::ConfirmEmail);
                    }
                    ui.add_space(8.0);
                    if RoundButton::new(
                        strings::CLOUD_PWD_ABORT_EMAIL_BTN,
                        RoundButtonStyle::attention_box(colors),
                    )
                    .enabled(!busy)
                    .show(ui)
                    .clicked()
                    {
                        ask = Some(Ask::AbortEmail);
                    }
                });
            });
        }
    }

    ui.add_space(16.0);
    if wizard.step == CloudPasswordStep::DisableConfirm {
        let pressed = confirm_box(
            ui.ctx(),
            "cloud_password_disable",
            &tr::lng_cloud_password_remove(),
            &tr::lng_settings_cloud_password_manage_disable_sure(),
            BoxButton::attention(tr::lng_settings_auto_night_disable()).busy(busy),
            |ui| box_error(ui, wizard.error.as_deref(), colors),
            colors,
        );
        match pressed {
            Pressed::Nothing => {}
            Pressed::Button(0) => ask = Some(Ask::Disable),
            _ => {
                wizard.work.forget(CARD);
                wizard.error = None;
                wizard.step = CloudPasswordStep::Manage;
            }
        }
    }
    if let Some(ask) = ask {
        wizard.ask(ask, state.has_password, backend);
    }
    work::take_note(wizard, backend)
}

fn render_error(ui: &mut Ui, error: &Option<String>, colors: &dyn Colors) {
    if let Some(msg) = error {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(msg)
                .font(font_id_from_style(st::normal_font))
                .color(colors.color("boxTextFgError")),
        );
    }
}
