//! "Devices": where the account is logged in, with the boxes of one device, of the name of this one
//! and of the end of old sessions.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_active_sessions.cpp`.

use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, Pos2, Rect, Role, Sense, Ui, Vec2,
    WidgetInfo,
};
use tg_core::CoreSettings;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, InputFieldStyle};
use tg_ui::tg_style::{Icon, st};
use tg_ui::widgets::input_field::InputField;

use super::backend::{
    ActiveSession, DeviceKind, SESSION_TTL_OPTIONS, SettingsBackend, SettingsRead,
};
use super::boxes::{self, BoxButton, Pressed, SettingsBox};
use super::privacy::{days_box, format_ttl_days};
use super::strings;
use super::widgets::{
    SETTINGS_LIST_SKIP, SettingsIconKind, paint_settings_icon, paint_tinted_icon, settings_divider,
    settings_divider_text, settings_row, settings_row_pad_x, settings_section_divider,
    settings_toggle_row, subsection_title,
};

/// Maximum length of custom device model string (`kMaxDeviceModelLength` in `settings_active_sessions.cpp`).
pub const MAX_DEVICE_MODEL_LEN: usize = 32;

/// Persistent UI state for the Active Sessions section.
#[derive(Debug, Clone, Default)]
pub struct SessionsState {
    /// The device whose box is open.
    pub selected_hash: Option<u64>,
    /// Whether "Terminate all other sessions?" is asked.
    pub confirm_terminate_all: bool,
    /// The device that is asked about: "Terminate this session?".
    pub confirm_terminate: Option<u64>,
    /// Whether the box with the name of this device is open.
    pub rename_open: bool,
    /// Draft custom device name.
    pub rename_draft: String,
    /// The box "If inactive for..." and the days chosen in it.
    pub editing_ttl: Option<i32>,
    /// The place of a link that is not opened yet.
    link: Option<String>,
}

impl SessionsState {
    /// Opens what a link `tg://settings/devices/…` leads to.
    pub fn follow_link(&mut self, place: &str) {
        self.link = Some(place.to_owned());
    }

    /// The devices are known now.
    fn open_link(&mut self, has_others: bool, ttl_days: i32) {
        let Some(place) = self.link.take() else {
            return;
        };
        if place.ends_with("terminate-all") {
            self.confirm_terminate_all = has_others;
        } else if place.ends_with("auto-terminate") {
            self.editing_ttl = Some(ttl_days);
        }
    }
}

/// Renders the Active Sessions (`settings_active_sessions.cpp`) section.
pub fn render_sessions_section(
    ui: &mut Ui,
    state: &mut SessionsState,
    core: &mut CoreSettings,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    let pad_x = settings_row_pad_x();
    let sessions = backend.active_sessions();
    let mut current = sessions.iter().find(|s| s.is_current()).cloned();
    let others: Vec<_> = sessions.into_iter().filter(|s| !s.is_current()).collect();
    // The name does not reach the server yet: a signed-in account cannot change it.
    let may_rename = !backend.is_signed_in_account();
    if let Some(current) = &mut current
        && may_rename
        && !core.custom_device_model.is_empty()
    {
        current.device_model.clone_from(&core.custom_device_model);
    }

    // 1. This device.
    subsection_title(ui, &tr::lng_sessions_header(), colors);
    if let Some(current) = &current {
        match render_session_row(ui, current, may_rename, colors) {
            Some(RowClick::Row) => state.selected_hash = Some(current.hash),
            Some(RowClick::Link) => {
                state.rename_open = true;
                state.rename_draft = core.custom_device_model.clone();
            }
            None => {}
        }
    }
    if others.is_empty() {
        settings_divider(ui, None, colors);
    } else {
        let end_all = tr::lng_sessions_terminate_all();
        let icon = Some(SettingsIconKind::Blocked);
        if settings_row(ui, &end_all, None, None, icon, true, false, colors).clicked() {
            state.confirm_terminate_all = true;
        }
        ui.add_space(SETTINGS_LIST_SKIP);
        settings_divider_text(ui, &tr::lng_sessions_terminate_all_about(), colors);
    }

    // 1b. Whoever knows the code and not the password: a sign that the password has to change.
    let (incomplete, others): (Vec<_>, Vec<_>) = others.into_iter().partition(|s| s.incomplete);
    if !incomplete.is_empty() {
        subsection_title(ui, &tr::lng_sessions_incomplete(), colors);
        for session in &incomplete {
            match render_session_row(ui, session, false, colors) {
                Some(RowClick::Row) => state.selected_hash = Some(session.hash),
                Some(RowClick::Link) => state.confirm_terminate = Some(session.hash),
                None => {}
            }
        }
        ui.add_space(SETTINGS_LIST_SKIP);
        settings_divider_text(ui, &tr::lng_sessions_incomplete_about(), colors);
    }

    // 2. The others.
    subsection_title(ui, &tr::lng_sessions_other_header(), colors);
    // `SessionsContent::paintEvent`: "Loading..." until `account.getAuthorizations` answers.
    let failed = backend.settings_read_failed(SettingsRead::ActiveSessions);
    let loading = failed || backend.settings_read_pending(SettingsRead::ActiveSessions);
    if loading {
        let text = if failed {
            strings::READ_FAILED.to_owned()
        } else {
            tr::lng_contacts_loading()
        };
        ui.horizontal(|ui| {
            ui.add_space(pad_x);
            ui.label(
                egui::RichText::new(text)
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
            );
        });
    } else {
        for session in &others {
            match render_session_row(ui, session, false, colors) {
                Some(RowClick::Row) => state.selected_hash = Some(session.hash),
                Some(RowClick::Link) => state.confirm_terminate = Some(session.hash),
                None => {}
            }
        }
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    if others.is_empty() && !loading {
        settings_divider_text(ui, &tr::lng_sessions_other_desc(), colors);
    } else {
        settings_section_divider(ui, colors);
    }

    // 3. The end of old sessions.
    subsection_title(ui, &tr::lng_settings_terminate_title(), colors);
    let ttl_days = backend.session_ttl_days();
    let value = if loading {
        String::new()
    } else {
        format_ttl_days(ttl_days)
    };
    let title = tr::lng_settings_terminate_if();
    if settings_row(ui, &title, None, Some(&value), None, false, false, colors).clicked()
        && !loading
    {
        state.editing_ttl = Some(ttl_days);
    }
    ui.add_space(16.0);
    if !loading {
        state.open_link(!others.is_empty() || !incomplete.is_empty(), ttl_days);
    }

    let all: Vec<&ActiveSession> = current.iter().chain(&incomplete).chain(&others).collect();
    show_boxes(ui.ctx(), state, &all, core, backend, colors)
}

fn show_boxes(
    ctx: &Context,
    state: &mut SessionsState,
    sessions: &[&ActiveSession],
    core: &mut CoreSettings,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    let mut toast = None;
    let find = |hash| sessions.iter().find(|session| session.hash == hash);
    // A device that is not there any more has no box.
    state.selected_hash = state.selected_hash.filter(|hash| find(*hash).is_some());
    state.confirm_terminate = state.confirm_terminate.filter(|hash| find(*hash).is_some());
    if let Some(session) = state.selected_hash.and_then(find) {
        let mut accepts = session.accept_calls;
        let pressed = session_box(ctx, session, &mut accepts, colors);
        if accepts != session.accept_calls {
            let secret = session.accept_secret_chats;
            backend.update_session_permissions(session.hash, accepts, secret);
        }
        match pressed {
            Pressed::Nothing => {}
            // Its left button.
            Pressed::Button(usize::MAX) => state.confirm_terminate = Some(session.hash),
            _ => state.selected_hash = None,
        }
    }
    if state.rename_open {
        match rename_box(ctx, &mut state.rename_draft, colors) {
            Pressed::Nothing => {}
            Pressed::Button(0) => {
                let words: Vec<&str> = state.rename_draft.split_whitespace().collect();
                let name = words.join(" ");
                core.custom_device_model = name.chars().take(MAX_DEVICE_MODEL_LEN).collect();
                state.rename_open = false;
            }
            _ => state.rename_open = false,
        }
    }
    if let Some(hash) = state.confirm_terminate {
        let text = tr::lng_settings_reset_one_sure();
        // The device leaves the list when the server confirms; Telegram Desktop tells nothing.
        match end_question(ctx, "sessions_end_one", &text, colors) {
            Pressed::Nothing => {}
            Pressed::Button(0) => {
                if backend.terminate_session(hash) {
                    state.selected_hash = None;
                }
                state.confirm_terminate = None;
            }
            _ => state.confirm_terminate = None,
        }
    }
    if state.confirm_terminate_all {
        let text = tr::lng_settings_reset_sure();
        match end_question(ctx, "sessions_end_all", &text, colors) {
            Pressed::Nothing => {}
            Pressed::Button(0) => {
                backend.terminate_all_other_sessions();
                state.confirm_terminate_all = false;
                state.selected_hash = None;
            }
            _ => state.confirm_terminate_all = false,
        }
    }
    if let Some(days) = &mut state.editing_ttl {
        let title = tr::lng_self_destruct_sessions_title();
        let about = tr::lng_self_destruct_sessions_description();
        let id = "sessions_ttl";
        match days_box(ctx, id, &title, &about, &SESSION_TTL_OPTIONS, days, colors) {
            Pressed::Nothing => {}
            Pressed::Button(0) => {
                backend.set_session_ttl_days(*days);
                toast = Some(format!("{title}: {}", format_ttl_days(*days)));
                state.editing_ttl = None;
            }
            _ => state.editing_ttl = None,
        }
    }
    toast
}

fn end_question(ctx: &Context, id: &str, text: &str, colors: &dyn Colors) -> Pressed {
    let button = BoxButton::attention(tr::lng_settings_reset_button());
    boxes::confirm_box(ctx, id, "", text, button, |_| {}, colors)
}

/// `RenameBox`.
fn rename_box(ctx: &Context, draft: &mut String, colors: &dyn Colors) -> Pressed {
    SettingsBox::new("sessions_rename", tr::lng_settings_rename_device_title())
        .narrow()
        .button(BoxButton::new(tr::lng_settings_save()))
        .button(BoxButton::new(tr::lng_cancel()))
        .show(
            ctx,
            colors,
            |_| {},
            |ui| {
                subsection_title(ui, &tr::lng_settings_device_name(), colors);
                let hint = tg_platform::system_info::device_model_pretty();
                boxes::box_row(ui, |ui| {
                    let style = InputFieldStyle::default_input(colors);
                    InputField::single_line("settings_device_rename", draft, &hint, style)
                        .max_length(MAX_DEVICE_MODEL_LEN)
                        .main_field()
                        .show(ui);
                });
                ui.add_space(12.0);
            },
        )
}

/// `SessionInfoBox`.
fn session_box(
    ctx: &Context,
    session: &ActiveSession,
    accepts_calls: &mut bool,
    colors: &dyn Colors,
) -> Pressed {
    let modal = SettingsBox::new("sessions_info", "").button(BoxButton::new(tr::lng_about_done()));
    let modal = if session.is_current() {
        modal
    } else {
        modal.left_button(BoxButton::attention(tr::lng_sessions_terminate()))
    };
    let kind = session.device_kind();
    modal.show(
        ctx,
        colors,
        |_| {},
        |ui| {
            let badge = |ui: &Ui, rect: Rect| paint_badge(ui, rect, kind, colors);
            info_cover(
                ui,
                badge,
                &session.device_model,
                &session.active_time,
                colors,
            );
            let rows = [
                (
                    tr::lng_sessions_application(),
                    &session.app_name_version,
                    SettingsIconKind::Sessions,
                ),
                (
                    tr::lng_sessions_system(),
                    &session.system_version,
                    SettingsIconKind::Help,
                ),
                (
                    tr::lng_sessions_ip(),
                    &session.ip,
                    SettingsIconKind::IpAddress,
                ),
                (
                    tr::lng_sessions_location(),
                    &session.location,
                    SettingsIconKind::Network,
                ),
            ];
            info_rows(ui, &rows, colors);
            if !session.location.is_empty() {
                settings_divider_text(ui, &tr::lng_sessions_location_about(), colors);
            }
            // The switch of the page of the calls, for every device.
            let label = tr::lng_settings_call_accept_calls();
            settings_toggle_row(ui, &label, None, None, accepts_calls, true, colors);
        },
    )
}

/// The picture, the name and a gray line in the middle of a box, and the title "Info".
pub(super) fn info_cover(
    ui: &mut Ui,
    picture: impl FnOnce(&Ui, Rect),
    name: &str,
    about: &str,
    colors: &dyn Colors,
) {
    let pad = st::session_big_cover_padding;
    let size = st::session_big_userpic_size.scaled() as f32;
    let name_font = font_id_from_style(st::session_big_name.style.font);
    let about_font = font_id_from_style(st::normal_font);
    let width = ui.available_width() - 2.0 * settings_row_pad_x();
    let name_fg = colors.color("windowFg");
    let about_fg = colors.color("windowSubTextFg");
    let wrapped = |text: &str, font, color| {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
        job.halign = egui::Align::Center;
        ui.painter().layout_job(job)
    };
    let name_text = wrapped(name, name_font, name_fg);
    let about_text = wrapped(about, about_font, about_fg);
    let (top, bottom) = (pad.top.scaled() as f32, pad.bottom.scaled() as f32);
    let height = top + size + bottom + name_text.size().y + 4.0 + about_text.size().y;
    let height = height + st::session_date_skip.scaled() as f32;
    let place = Vec2::new(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(place, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Heading, true, name));
    let middle = rect.center().x;
    let corner = Pos2::new(middle - size * 0.5, rect.top() + top);
    picture(ui, Rect::from_min_size(corner, Vec2::splat(size)));
    let mut y = corner.y + size + bottom;
    let name_height = name_text.size().y;
    ui.painter()
        .galley(Pos2::new(middle, y), name_text, name_fg);
    y += name_height + 4.0;
    ui.painter()
        .galley(Pos2::new(middle, y), about_text, about_fg);
    settings_section_divider(ui, colors);
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_sessions_info(), colors);
}

/// `AddSessionInfoRow`: a value with its name under it. Nothing without a value.
pub(super) fn info_rows(
    ui: &mut Ui,
    rows: &[(String, &String, SettingsIconKind)],
    colors: &dyn Colors,
) {
    for (name, value, icon) in rows {
        if value.is_empty() {
            continue;
        }
        let left = (st::box_row_padding.left + st::session_value_padding.left).scaled() as f32;
        let width = ui.available_width() - left - settings_row_pad_x();
        let font = font_id_from_style(st::normal_font);
        let color = colors.color("windowFg");
        let text = ui
            .painter()
            .layout((*value).clone(), font.clone(), color, width);
        let size = Vec2::new(ui.available_width(), text.size().y + 30.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {value}")));
        let icon_rect = Rect::from_min_size(
            Pos2::new(rect.left() + settings_row_pad_x(), rect.top() + 8.0),
            Vec2::splat(24.0),
        );
        paint_settings_icon(ui.painter(), icon_rect, *icon, colors);
        let x = rect.left() + left;
        let end = rect.top() + 4.0 + text.size().y;
        ui.painter()
            .galley(Pos2::new(x, rect.top() + 4.0), text, color);
        let gray = colors.color("windowSubTextFg");
        let at = Pos2::new(x, end + 2.0);
        ui.painter().text(at, Align2::LEFT_TOP, name, font, gray);
    }
    ui.add_space(st::session_value_skip.scaled() as f32);
}

fn paint_badge(ui: &Ui, rect: Rect, kind: DeviceKind, colors: &dyn Colors) {
    let round = CornerRadius::same((rect.width() * 0.28).clamp(4.0, 32.0) as u8);
    ui.painter()
        .rect_filled(rect, round, device_badge_color(kind, colors));
    let icon = rect.shrink(rect.width() * 0.14);
    paint_tinted_icon(
        ui.painter(),
        icon,
        device_style_icon(kind),
        colors,
        Some(Color32::WHITE),
    );
}

fn device_badge_color(kind: DeviceKind, colors: &dyn Colors) -> Color32 {
    let key = match kind {
        DeviceKind::Windows | DeviceKind::Mac | DeviceKind::IPhone | DeviceKind::IPad => {
            "settingsIconBg4"
        }
        DeviceKind::Ubuntu => "settingsIconBg8",
        DeviceKind::Linux => "settingsIconBg5",
        DeviceKind::Android => "settingsIconBg2",
        DeviceKind::Web
        | DeviceKind::Chrome
        | DeviceKind::Edge
        | DeviceKind::Firefox
        | DeviceKind::Safari => "settingsIconBg1",
        DeviceKind::Other => "settingsIconBg6",
    };
    let c = colors.color(key);
    if c.a() == 0 {
        colors.color("windowBgActive")
    } else {
        c
    }
}

fn device_style_icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Windows => st::session_icon_windows,
        DeviceKind::Mac => st::session_icon_mac,
        DeviceKind::Ubuntu => st::session_icon_ubuntu,
        DeviceKind::Linux => st::session_icon_linux,
        DeviceKind::IPhone | DeviceKind::IPad => st::menu_icon_devices,
        DeviceKind::Android => st::session_icon_android,
        DeviceKind::Web => st::session_icon_web,
        DeviceKind::Chrome => st::session_icon_chrome,
        DeviceKind::Edge => st::session_icon_edge,
        DeviceKind::Firefox => st::session_icon_firefox,
        DeviceKind::Safari => st::session_icon_safari,
        DeviceKind::Other => st::session_icon_other,
    }
}

/// What was clicked in the row of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowClick {
    Row,
    /// "Rename", or the cross that ends the session.
    Link,
}

fn render_session_row(
    ui: &mut Ui,
    session: &ActiveSession,
    may_rename: bool,
    colors: &dyn Colors,
) -> Option<RowClick> {
    let pad_x = settings_row_pad_x();
    let size = Vec2::new(ui.available_width().max(220.0), 68.0);
    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
    let name = &session.device_model;
    row.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));

    // The right side: "Rename" of this device, the cross of another one.
    let blue = colors.color("windowActiveTextFg");
    let font = font_id_from_style(st::normal_font);
    let label = tr::lng_settings_rename_device();
    let text = may_rename.then(|| {
        ui.painter()
            .layout_no_wrap(label.clone(), font.clone(), blue)
    });
    let link_size = match &text {
        Some(text) => text.size(),
        None if session.is_current() => Vec2::ZERO,
        None => Vec2::splat(20.0),
    };
    let link_at = Rect::from_min_size(
        Pos2::new(rect.right() - pad_x - link_size.x, rect.top() + 12.0),
        link_size,
    );
    let link = (link_size.x > 0.0).then(|| {
        let link = ui.interact(link_at.expand(6.0), row.id.with("link"), Sense::click());
        let label = if may_rename {
            label
        } else {
            tr::lng_sessions_terminate()
        };
        link.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        link
    });
    let over_link = link
        .as_ref()
        .is_some_and(|link| link.hovered() || link.has_focus());
    if row.hovered() || row.has_focus() || over_link {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let over = colors.color("windowBgOver");
        ui.painter().rect_filled(rect, CornerRadius::ZERO, over);
    }
    if let Some(text) = text {
        ui.painter().galley(link_at.min, text, blue);
    } else if link.is_some() {
        let key = if over_link {
            "attentionButtonFg"
        } else {
            "windowSubTextFg"
        };
        let stroke = egui::Stroke::new(1.5, colors.color(key));
        let cross = Rect::from_center_size(link_at.center(), Vec2::splat(10.0));
        ui.painter()
            .line_segment([cross.left_top(), cross.right_bottom()], stroke);
        ui.painter()
            .line_segment([cross.right_top(), cross.left_bottom()], stroke);
    }

    let badge = Rect::from_center_size(
        Pos2::new(rect.left() + pad_x + 18.0, rect.center().y),
        Vec2::splat(36.0),
    );
    paint_badge(ui, badge, session.device_kind(), colors);
    let text_x = badge.right() + 14.0;
    let line = |text: String, font, color: Color32, y: f32, end: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((end - text_x).max(20.0));
        let galley = ui.painter().layout_job(job);
        ui.painter()
            .galley(Pos2::new(text_x, rect.top() + y), galley, color);
    };
    let right = rect.right() - pad_x;
    let name_end = if link.is_some() {
        link_at.left() - 10.0
    } else {
        right
    };
    let bold = font_id_from_style(st::semibold_font);
    line(
        name.clone(),
        bold,
        colors.color("windowBoldFg"),
        10.0,
        name_end,
    );
    line(
        session.app_name_version.clone(),
        font.clone(),
        colors.color("windowFg"),
        28.0,
        right,
    );
    line(
        session.location_and_date(),
        font,
        colors.color("windowSubTextFg"),
        46.0,
        right,
    );

    if link.is_some_and(|link| link.clicked()) {
        Some(RowClick::Link)
    } else {
        row.clicked().then_some(RowClick::Row)
    }
}
