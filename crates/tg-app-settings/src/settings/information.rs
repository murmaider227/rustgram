//! My Account / Information settings section.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_information.cpp`
//! and `Telegram/SourceFiles/boxes/username_box.cpp`.

use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use tg_app_core::media::transfers::Started;
use tg_app_core::user_error;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, InputFieldStyle, RoundButtonStyle};
use tg_ui::tg_style::st;
use tg_ui::userpic::{EmptyUserpic, userpic_colors};
use tg_ui::widgets::buttons::RoundButton;
use tg_ui::widgets::input_field::InputField;

use super::backend::{
    Birthday, MAX_BIO_LEN, ProfilePhotoUpload, SettingsBackend, SettingsQueue, SettingsRead,
    UsernameStatus, validate_username_syntax,
};
use super::strings;
use super::widgets::{
    SettingsIconKind, paint_tinted_icon, settings_divider, settings_row, settings_row_pad_x,
    subsection_title,
};
use super::work::{self, CARD, Page, PageWork, Task, asking_button, lock_fields};

const BIO: Task = ("bio", 0);
const USERNAME_CHECK: Task = ("username check", 0);

/// Active inline edit box inside My Account settings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum InfoEditor {
    /// No sub-editor open.
    #[default]
    None,
    /// Editing first & last name.
    Name {
        first_name: String,
        last_name: String,
        error: Option<String>,
    },
    /// Editing `@username`.
    Username {
        input: String,
        error: Option<String>,
    },
    /// Editing birthday.
    Birthday {
        day: String,
        month: String,
        year: String,
        error: Option<String>,
    },
    /// Selecting avatar photo color, local photo/video file upload, or fallback photo.
    Photo {
        color_index: u8,
        label: String,
        file_path: String,
        fallback: bool,
        video_start_ts: String,
        error: Option<String>,
    },
}

/// Persistent UI state for the My Account section.
#[derive(Debug, Clone, Default)]
pub struct InformationState {
    /// Live bio text buffer synced with backend.
    pub bio_draft: String,
    /// Whether `bio_draft` has been initialized from backend.
    pub bio_initialized: bool,
    /// Active inline editor box.
    pub editor: InfoEditor,
    /// Last bio error, if any.
    pub bio_error: Option<String>,
    /// The bio of the account when it was looked at last.
    bio_seen: String,
    /// The last name the server was asked for, and its answer.
    username_checked: Option<(String, UsernameStatus)>,
    work: PageWork<Self>,
}

impl Page for InformationState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    fn show_error(&mut self, task: Task, text: String) {
        if task == BIO {
            self.bio_error = Some(text);
            return;
        }
        match &mut self.editor {
            InfoEditor::None => {}
            InfoEditor::Name { error, .. }
            | InfoEditor::Username { error, .. }
            | InfoEditor::Birthday { error, .. }
            | InfoEditor::Photo { error, .. } => *error = Some(text),
        }
    }
}

impl InformationState {
    /// Shows another card, or none. What the one before saves goes on.
    fn open(&mut self, editor: InfoEditor) {
        self.work.forget(CARD);
        self.username_checked = None;
        self.editor = editor;
    }

    fn clear_error(&mut self) {
        match &mut self.editor {
            InfoEditor::None => {}
            InfoEditor::Name { error, .. }
            | InfoEditor::Username { error, .. }
            | InfoEditor::Birthday { error, .. }
            | InfoEditor::Photo { error, .. } => *error = None,
        }
    }

    /// Saves what the open card shows.
    fn save(
        &mut self,
        backend: &mut dyn SettingsBackend,
        done: String,
        ask: impl FnOnce(&mut dyn SettingsBackend) -> Result<(), String> + Send + 'static,
    ) {
        self.clear_error();
        work::save(
            self,
            backend,
            SettingsQueue::Profile,
            CARD,
            ask,
            |state, (), is_open| {
                if is_open {
                    state.open(InfoEditor::None);
                }
                Some(done)
            },
        );
    }

    /// Reads the photo or the video and starts its upload, which tells its end by itself. The card
    /// stays while the file is read.
    fn upload_photo(
        &mut self,
        backend: &mut dyn SettingsBackend,
        path: std::path::PathBuf,
        start: Option<f64>,
        fallback: bool,
    ) {
        self.clear_error();
        let done = strings::PHOTO_UPDATED_TOAST;
        work::ask(
            self,
            backend,
            SettingsQueue::Alone,
            CARD,
            move |backend| {
                let bytes =
                    std::fs::read(&path).map_err(|e| format!("Could not read file: {e}"))?;
                let name = path.file_name().and_then(|n| n.to_str());
                let name = name.unwrap_or("avatar.jpg").to_owned();
                let kind = path.extension().and_then(|e| e.to_str());
                let kind = kind.map(str::to_ascii_lowercase).unwrap_or_default();
                let upload = if matches!(kind.as_str(), "mp4" | "mov" | "webm" | "mkv") {
                    ProfilePhotoUpload::video_avatar(name, bytes, start, fallback)
                } else {
                    ProfilePhotoUpload::static_photo(name, bytes, fallback)
                };
                backend
                    .start_profile_photo(upload, done)
                    .map_err(|raw| user_error::box_error("information", &raw))
            },
            move |state, started, is_open| match started {
                Ok(started) => {
                    if is_open {
                        state.open(InfoEditor::None);
                    }
                    (started == Started::Done).then(|| done.to_owned())
                }
                Err(text) if is_open => {
                    state.show_error(CARD, text);
                    None
                }
                Err(text) => Some(text),
            },
        );
    }

    /// Whether `name` is free; `None` while the server is asked. One question is on its way at a
    /// time, so only the last name of someone who types fast is asked for.
    fn username_status(
        &mut self,
        name: &str,
        current: &str,
        backend: &mut dyn SettingsBackend,
    ) -> Option<UsernameStatus> {
        let syntax = validate_username_syntax(name);
        if syntax != UsernameStatus::Available {
            return Some(syntax);
        }
        if name
            .trim()
            .trim_start_matches('@')
            .eq_ignore_ascii_case(current)
        {
            return Some(UsernameStatus::Current);
        }
        let is_known = |known: &Option<(String, UsernameStatus)>| {
            known
                .as_ref()
                .filter(|(asked, _)| asked == name)
                .map(|(_, status)| *status)
        };
        if let Some(status) = is_known(&self.username_checked) {
            return Some(status);
        }
        let asked = name.to_owned();
        work::ask(
            self,
            backend,
            SettingsQueue::Alone,
            USERNAME_CHECK,
            move |backend| (backend.check_username(&asked), asked),
            |state, (status, asked), _| {
                state.username_checked = Some((asked, status));
                None
            },
        );
        is_known(&self.username_checked)
    }
}

/// Output emitted by [`render_information_section`].
#[derive(Debug, Clone, Default)]
pub struct InformationOutput {
    /// Toast message to display.
    pub toast: Option<String>,
    /// User clicked `"Your Color"` to open `EditPeerColorBox` for their own profile.
    pub open_peer_color: bool,
    /// User clicked Log Out.
    pub request_logout: bool,
}

/// Renders the My Account (`settings_information.cpp`) section.
pub fn render_information_section(
    ui: &mut Ui,
    state: &mut InformationState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> InformationOutput {
    let mut out = InformationOutput::default();
    backend.need_own_profile();
    let profile = backend.profile();
    // Until the bio and the birthday are known nothing can be saved over them.
    let missing = work::missing(backend, SettingsRead::OwnProfile);
    let pad_x = settings_row_pad_x();
    // The bio can come after the page was opened: a field nobody touched follows it.
    if !state.bio_initialized || state.bio_seen != profile.bio {
        if !state.bio_initialized || state.bio_draft.trim() == state.bio_seen {
            state.bio_draft = profile.bio.clone();
        }
        state.bio_seen = profile.bio.clone();
        state.bio_initialized = true;
    }
    let bio_busy = state.work.is_busy(BIO);

    // Profile avatar + name cover (`st::settings_info_photo_*`).
    ui.add_space(st::settings_info_photo_top.scaled().max(12) as f32);
    ui.vertical_centered(|ui| {
        let photo_size = st::settings_info_photo_size.scaled().max(80) as f32;
        let (av_rect, av_resp) = ui.allocate_exact_size(Vec2::splat(photo_size), Sense::click());
        let userpic =
            EmptyUserpic::for_color_index(profile.photo_color_index, &profile.full_name(), colors);
        // A user's full peer id is its bare id (`peerFromUser`).
        userpic.paint_circle_or_photo(ui.painter(), av_rect, profile.user_id as i64);

        // Camera / Edit photo badge on bottom-right corner using real `st::menu_icon_photo_set`.
        let badge_r = 14.0_f32;
        let badge_c = Pos2::new(av_rect.right() - badge_r, av_rect.bottom() - badge_r);
        ui.painter()
            .circle_filled(badge_c, badge_r, colors.color("windowBgActive"));
        ui.painter()
            .circle_stroke(badge_c, badge_r, Stroke::new(2.0, colors.color("windowBg")));
        let badge_rect = Rect::from_center_size(badge_c, Vec2::splat(16.0));
        paint_tinted_icon(
            ui.painter(),
            badge_rect,
            st::menu_icon_photo_set,
            colors,
            Some(Color32::WHITE),
        );

        if av_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if av_resp
            .on_hover_text(strings::CHANGE_PROFILE_PHOTO_TOOLTIP)
            .clicked()
        {
            state.open(InfoEditor::Photo {
                color_index: profile.photo_color_index,
                label: profile.photo_label.clone().unwrap_or_default(),
                file_path: String::new(),
                fallback: false,
                video_start_ts: String::new(),
                error: None,
            });
        }

        ui.add_space(st::settings_info_name_skip.scaled().max(6) as f32);
        ui.label(
            egui::RichText::new(profile.full_name())
                .font(font_id_from_style(st::settings_cover_name.style.font))
                .color(colors.color("windowBoldFg")),
        );
        ui.label(
            egui::RichText::new(tr::lng_status_online())
                .font(font_id_from_style(st::normal_font))
                .color(colors.color("windowActiveTextFg")),
        );
    });
    ui.add_space(12.0);

    // Inline Bio editor with remaining-character counter (`SetupBio` in `settings_information.cpp`).
    let bio_len = state.bio_draft.chars().count();
    let remaining = MAX_BIO_LEN as isize - bio_len as isize;
    let bio_label = tr::lng_bio_placeholder();
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        ui.label(
            egui::RichText::new(&bio_label)
                .font(font_id_from_style(st::default_subsection_title.style.font))
                .color(colors.color("windowActiveTextFg")),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(pad_x);
            let count_color = if remaining < 0 {
                colors.color("boxTextFgError")
            } else {
                colors.color("windowSubTextFg")
            };
            ui.label(
                egui::RichText::new(format!("{remaining}"))
                    .font(font_id_from_style(st::normal_font))
                    .color(count_color),
            );
        });
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        let avail = (ui.available_width() - pad_x).max(180.0);
        let mut field_style = InputFieldStyle::default_input(colors);
        field_style.height_min = 42.0;
        field_style.height_max = 86.0;
        lock_fields(ui, bio_busy || missing.is_some());
        InputField::multi_line(
            "settings_info_bio",
            &mut state.bio_draft,
            &bio_label,
            field_style,
        )
        .error(remaining < 0)
        .width(avail)
        .show(ui);
    });
    if let Some(text) = &missing {
        settings_divider(ui, Some(text), colors);
    }
    if missing.is_none() && state.bio_draft.trim() != profile.bio {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(pad_x);
            if asking_button(
                ui,
                &tr::lng_settings_save(),
                RoundButtonStyle::default_active(colors),
                bio_busy,
                remaining >= 0,
                colors,
            ) {
                state.bio_error = None;
                let bio = state.bio_draft.clone();
                work::save(
                    state,
                    backend,
                    SettingsQueue::Profile,
                    BIO,
                    move |backend| backend.update_bio(&bio),
                    |_, (), _| Some(strings::BIO_UPDATED_TOAST.to_owned()),
                );
            }
            ui.add_space(8.0);
            if RoundButton::new(
                strings::BIO_RESET_BUTTON,
                RoundButtonStyle::default_light(colors),
            )
            .show(ui)
            .clicked()
            {
                state.work.forget(BIO);
                state.bio_draft = profile.bio.clone();
                state.bio_error = None;
            }
        });
    }
    if let Some(err) = &state.bio_error {
        ui.horizontal(|ui| {
            ui.add_space(pad_x);
            ui.label(
                egui::RichText::new(err)
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("boxTextFgError")),
            );
        });
    }

    settings_divider(ui, Some(strings::BIO_ABOUT_EXAMPLE), colors);

    // Editable account details rows matching `settings_information.cpp` icons.
    subsection_title(ui, &tr::lng_settings_section_info(), colors);

    let name_val = profile.full_name();
    let name_label = tr::lng_settings_name_label();
    if settings_row(
        ui,
        &name_label,
        None,
        Some(&name_val),
        Some(SettingsIconKind::Account),
        false,
        false,
        colors,
    )
    .clicked()
    {
        state.open(InfoEditor::Name {
            first_name: profile.first_name.clone(),
            last_name: profile.last_name.clone(),
            error: None,
        });
    }

    let phone_display = if profile.phone_hidden {
        strings::PHONE_HIDDEN_CLICK_REVEAL.to_owned()
    } else {
        profile.phone.clone()
    };
    let phone_label = tr::lng_settings_phone_label();
    if settings_row(
        ui,
        &phone_label,
        Some(strings::PHONE_VISIBILITY_SUBTITLE),
        Some(&phone_display),
        Some(SettingsIconKind::Phone),
        false,
        false,
        colors,
    )
    .clicked()
    {
        backend.set_phone_hidden(!profile.phone_hidden);
        out.toast = Some(if !profile.phone_hidden {
            strings::PHONE_HIDDEN_TOAST.to_owned()
        } else {
            strings::PHONE_VISIBLE_TOAST.to_owned()
        });
    }

    let username_val = if profile.username.is_empty() {
        strings::USERNAME_NONE.to_owned()
    } else {
        format!("@{}", profile.username)
    };
    let username_label = tr::lng_settings_username_label();
    if settings_row(
        ui,
        &username_label,
        None,
        Some(&username_val),
        Some(SettingsIconKind::Username),
        false,
        false,
        colors,
    )
    .clicked()
    {
        state.open(InfoEditor::Username {
            input: profile.username.clone(),
            error: None,
        });
    }

    let birthday_val = missing.clone().unwrap_or_else(|| {
        profile
            .birthday
            .map_or_else(tr::lng_settings_birthday_add, Birthday::format_display)
    });
    let birthday_label = tr::lng_settings_birthday_label();
    if settings_row(
        ui,
        &birthday_label,
        None,
        Some(&birthday_val),
        Some(SettingsIconKind::Birthday),
        false,
        false,
        colors,
    )
    .clicked()
        && missing.is_none()
    {
        let (day, month, year) = match profile.birthday {
            Some(b) => (
                b.day.to_string(),
                b.month.to_string(),
                b.year.map(|y| y.to_string()).unwrap_or_default(),
            ),
            None => ("1".to_owned(), "1".to_owned(), String::new()),
        };
        state.open(InfoEditor::Birthday {
            day,
            month,
            year,
            error: None,
        });
    }

    if settings_row(
        ui,
        "Your Color",
        Some("Customize your name and profile accent color"),
        None,
        Some(SettingsIconKind::Brush),
        false,
        false,
        colors,
    )
    .clicked()
    {
        out.open_peer_color = true;
    }

    // Inline editor card when a field is being edited.
    render_inline_editor(ui, state, backend, colors, &mut out);

    let username_about = tr::lng_settings_username_about();
    settings_divider(ui, Some(&username_about), colors);

    let logout_label = tr::lng_settings_logout();
    if settings_row(
        ui,
        &logout_label,
        None,
        None,
        Some(SettingsIconKind::Logout),
        true,
        false,
        colors,
    )
    .clicked()
    {
        out.request_logout = true;
    }

    ui.add_space(16.0);
    out.toast = out.toast.or_else(|| work::take_note(state, backend));
    out
}

/// Why a username was not saved, in words (`UsernameEditor::updateFail`).
fn username_error(raw: String) -> String {
    if raw.contains("USERNAME_INVALID") {
        tr::lng_username_invalid()
    } else if [
        "USERNAME_OCCUPIED",
        "USERNAMES_UNAVAILABLE",
        "USERNAME_PURCHASE_AVAILABLE",
    ]
    .iter()
    .any(|name| raw.contains(name))
    {
        tr::lng_username_occupied()
    } else {
        raw
    }
}

/// What a click in the open card does after it was drawn.
enum CardClick {
    Photo {
        path: std::path::PathBuf,
        start: Option<f64>,
        fallback: bool,
    },
    Close,
    Name(String, String),
    Username(String),
    Birthday(Option<Birthday>),
}

fn render_inline_editor(
    ui: &mut Ui,
    state: &mut InformationState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
    out: &mut InformationOutput,
) {
    if state.editor == InfoEditor::None {
        return;
    }

    let mut click = None;
    let busy = state.work.is_busy(CARD);
    let username_status = match &state.editor {
        InfoEditor::Username { input, .. } if !busy => {
            let input = input.clone();
            let current = backend.profile().username;
            state.username_status(&input, &current, backend)
        }
        _ => None,
    };
    ui.add_space(8.0);
    super::widgets::settings_card(ui, colors, |ui| match &mut state.editor {
        InfoEditor::None => {}
        InfoEditor::Name {
            first_name,
            last_name,
            error,
        } => {
            ui.label(
                egui::RichText::new(strings::EDIT_YOUR_NAME_TITLE)
                    .font(font_id_from_style(st::semibold_font))
                    .color(colors.color("windowBoldFg")),
            );
            ui.add_space(6.0);
            ui.scope(|ui| {
                lock_fields(ui, busy);
                InputField::single_line(
                    "info_first_name",
                    first_name,
                    &tr::lng_signup_firstname(),
                    InputFieldStyle::default_input(colors),
                )
                .main_field()
                .show(ui);
                ui.add_space(6.0);
                InputField::single_line(
                    "info_last_name",
                    last_name,
                    &tr::lng_signup_lastname(),
                    InputFieldStyle::default_input(colors),
                )
                .show(ui);
            });
            if let Some(msg) = error {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg.as_str())
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("boxTextFgError")),
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if asking_button(
                    ui,
                    &tr::lng_settings_save(),
                    RoundButtonStyle::default_active(colors),
                    busy,
                    true,
                    colors,
                ) {
                    click = Some(CardClick::Name(first_name.clone(), last_name.clone()));
                }
                ui.add_space(8.0);
                if RoundButton::new(&tr::lng_cancel(), RoundButtonStyle::default_light(colors))
                    .show(ui)
                    .clicked()
                {
                    click = Some(CardClick::Close);
                }
            });
        }
        InfoEditor::Username { input, error } => {
            ui.label(
                egui::RichText::new(tr::lng_username_title())
                    .font(font_id_from_style(st::semibold_font))
                    .color(colors.color("windowBoldFg")),
            );
            ui.add_space(6.0);
            let is_err = matches!(
                username_status,
                Some(
                    UsernameStatus::Taken
                        | UsernameStatus::TooShort
                        | UsernameStatus::TooLong
                        | UsernameStatus::InvalidChars
                )
            );
            ui.scope(|ui| {
                lock_fields(ui, busy);
                InputField::single_line(
                    "info_username",
                    input,
                    &tr::lng_settings_username_label(),
                    InputFieldStyle::default_input(colors),
                )
                .error(is_err)
                .main_field()
                .show(ui);
            });
            ui.add_space(4.0);
            // Nothing is said while the server is asked.
            let (status_text, status_color) = match username_status.unwrap_or(UsernameStatus::Empty)
            {
                UsernameStatus::Empty if username_status.is_none() => {
                    (String::new(), colors.color("windowSubTextFg"))
                }
                UsernameStatus::Empty => (
                    strings::USERNAME_REMOVE_HINT.to_owned(),
                    colors.color("windowSubTextFg"),
                ),
                UsernameStatus::Current => (
                    strings::USERNAME_CURRENT_HINT.to_owned(),
                    colors.color("windowSubTextFg"),
                ),
                UsernameStatus::Available => {
                    (tr::lng_username_available(), colors.color("boxTextFgGood"))
                }
                UsernameStatus::Taken => {
                    (tr::lng_username_occupied(), colors.color("boxTextFgError"))
                }
                UsernameStatus::Unknown => (
                    tg_app_core::user_error::no_answer_text(),
                    colors.color("windowSubTextFg"),
                ),
                UsernameStatus::TooShort => {
                    (tr::lng_username_too_short(), colors.color("boxTextFgError"))
                }
                UsernameStatus::TooLong => (
                    strings::USERNAME_TOO_LONG.to_owned(),
                    colors.color("boxTextFgError"),
                ),
                UsernameStatus::InvalidChars => (
                    tr::lng_username_bad_symbols(),
                    colors.color("boxTextFgError"),
                ),
            };
            ui.label(
                egui::RichText::new(status_text)
                    .font(font_id_from_style(st::normal_font))
                    .color(status_color),
            );
            if let Some(msg) = error {
                ui.label(
                    egui::RichText::new(msg.as_str())
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("boxTextFgError")),
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if asking_button(
                    ui,
                    &tr::lng_settings_save(),
                    RoundButtonStyle::default_active(colors),
                    busy,
                    !is_err,
                    colors,
                ) {
                    click = Some(CardClick::Username(input.clone()));
                }
                ui.add_space(8.0);
                if RoundButton::new(&tr::lng_cancel(), RoundButtonStyle::default_light(colors))
                    .show(ui)
                    .clicked()
                {
                    click = Some(CardClick::Close);
                }
            });
        }
        InfoEditor::Birthday {
            day,
            month,
            year,
            error,
        } => {
            ui.label(
                egui::RichText::new(tr::lng_settings_birthday_title())
                    .font(font_id_from_style(st::semibold_font))
                    .color(colors.color("windowBoldFg")),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                lock_fields(ui, busy);
                InputField::single_line(
                    "bday_day",
                    day,
                    strings::BIRTHDAY_DAY_PH,
                    InputFieldStyle::default_input(colors),
                )
                .width(90.0)
                .show(ui);
                ui.add_space(8.0);
                InputField::single_line(
                    "bday_month",
                    month,
                    strings::BIRTHDAY_MONTH_PH,
                    InputFieldStyle::default_input(colors),
                )
                .width(100.0)
                .show(ui);
                ui.add_space(8.0);
                InputField::single_line(
                    "bday_year",
                    year,
                    strings::BIRTHDAY_YEAR_PH,
                    InputFieldStyle::default_input(colors),
                )
                .width(100.0)
                .show(ui);
            });
            if let Some(msg) = error {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg.as_str())
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("boxTextFgError")),
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if asking_button(
                    ui,
                    &tr::lng_settings_save(),
                    RoundButtonStyle::default_active(colors),
                    busy,
                    true,
                    colors,
                ) {
                    let parsed_day = day.trim().parse::<u8>().ok();
                    let parsed_month = month.trim().parse::<u8>().ok();
                    let parsed_year = if year.trim().is_empty() {
                        Ok(None)
                    } else {
                        year.trim().parse::<u16>().map(Some).map_err(|_| ())
                    };
                    match (parsed_day, parsed_month, parsed_year) {
                        (Some(d), Some(m), Ok(y)) => {
                            let b = Birthday {
                                day: d,
                                month: m,
                                year: y,
                            };
                            click = Some(CardClick::Birthday(Some(b)));
                        }
                        _ => *error = Some(strings::BIRTHDAY_INVALID_ERROR.to_owned()),
                    }
                }
                ui.add_space(8.0);
                if RoundButton::new(
                    &tr::lng_settings_birthday_reset(),
                    RoundButtonStyle::attention_box(colors),
                )
                .enabled(!busy)
                .show(ui)
                .clicked()
                {
                    click = Some(CardClick::Birthday(None));
                }
                ui.add_space(8.0);
                if RoundButton::new(&tr::lng_cancel(), RoundButtonStyle::default_light(colors))
                    .show(ui)
                    .clicked()
                {
                    click = Some(CardClick::Close);
                }
            });
        }
        InfoEditor::Photo {
            color_index,
            label,
            file_path,
            fallback,
            video_start_ts,
            error,
        } => {
            ui.label(
                egui::RichText::new(strings::PHOTO_AVATAR_EDITOR_TITLE)
                    .font(font_id_from_style(st::semibold_font))
                    .color(colors.color("windowBoldFg")),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for idx in 0u8..7 {
                    let bg = userpic_colors(idx, colors);
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                    ui.painter().circle_filled(r.center(), 13.0, bg.color1);
                    if *color_index == idx {
                        ui.painter().circle_stroke(
                            r.center(),
                            14.5,
                            Stroke::new(2.0, colors.color("windowBoldFg")),
                        );
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        *color_index = idx;
                    }
                }
            });
            ui.add_space(8.0);
            InputField::single_line(
                "info_photo_label",
                label,
                strings::PHOTO_LABEL_PH,
                InputFieldStyle::default_input(colors),
            )
            .show(ui);
            ui.add_space(6.0);
            InputField::single_line(
                "info_photo_file_path",
                file_path,
                "Image or video file path (.jpg, .png, .mp4)",
                InputFieldStyle::default_input(colors),
            )
            .show(ui);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.checkbox(fallback, "Set as public fallback photo");
                ui.add_space(12.0);
                InputField::single_line(
                    "info_photo_video_ts",
                    video_start_ts,
                    "Video frame (sec)",
                    InputFieldStyle::default_input(colors),
                )
                .width(120.0)
                .show(ui);
            });
            if let Some(msg) = error {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg.as_str())
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("boxTextFgError")),
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if RoundButton::new(
                    strings::PHOTO_APPLY_BUTTON,
                    RoundButtonStyle::default_active(colors),
                )
                .show(ui)
                .clicked()
                {
                    // A file named in the other field is uploaded too.
                    let is_file = |name: &&str| std::path::Path::new(name).is_file();
                    let path = Some(file_path.trim()).filter(|path| !path.is_empty());
                    if let Some(path) = path.or(Some(label.trim()).filter(is_file)) {
                        click = Some(CardClick::Photo {
                            path: path.into(),
                            start: video_start_ts.trim().parse::<f64>().ok(),
                            fallback: *fallback,
                        });
                    } else {
                        let opt = if label.trim().is_empty() {
                            None
                        } else {
                            Some(label.trim().to_owned())
                        };
                        backend.update_profile_photo(*color_index, opt);
                        out.toast = Some(strings::PHOTO_UPDATED_TOAST.to_owned());
                        click = Some(CardClick::Close);
                    }
                }
                ui.add_space(8.0);
                if RoundButton::new(&tr::lng_cancel(), RoundButtonStyle::default_light(colors))
                    .show(ui)
                    .clicked()
                {
                    click = Some(CardClick::Close);
                }
            });
        }
    });

    match click {
        None => {}
        Some(CardClick::Close) => state.open(InfoEditor::None),
        Some(CardClick::Photo {
            path,
            start,
            fallback,
        }) => state.upload_photo(backend, path, start, fallback),
        Some(CardClick::Name(first, last)) => {
            let done = strings::NAME_UPDATED_TOAST.to_owned();
            state.save(backend, done, move |b| b.update_name(&first, &last));
        }
        Some(CardClick::Username(name)) => {
            let done = strings::USERNAME_SAVED_TOAST.to_owned();
            state.save(backend, done, move |b| {
                b.update_username(&name).map_err(username_error)
            });
        }
        Some(CardClick::Birthday(birthday)) => {
            let done = if birthday.is_some() {
                tr::lng_settings_birthday_saved()
            } else {
                strings::BIRTHDAY_REMOVED_TOAST.to_owned()
            };
            state.save(backend, done, move |b| b.update_birthday(birthday));
        }
    }
}
