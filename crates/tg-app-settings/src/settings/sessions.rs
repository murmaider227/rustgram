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
    SETTINGS_LIST_SKIP, SettingsIconKind, paint_settings_icon, paint_tinted_icon,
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
    ui.add_space(st::settings_privacy_skip.scaled() as f32);
    let title_top = ui.cursor().top();
    subsection_title(ui, &tr::lng_sessions_header(), colors);
    if may_rename && current.is_some() && rename_link(ui, title_top, colors) {
        state.rename_open = true;
        state.rename_draft = core.custom_device_model.clone();
    }
    ui.add_space(LIST_TOP);
    if let Some(current) = &current
        && render_session_row(ui, current, colors) == Some(RowClick::Row)
    {
        state.selected_hash = Some(current.hash);
    }
    if others.is_empty() {
        ui.add_space(st::session_current_skip.scaled() as f32);
    } else {
        ui.add_space(st::session_current_skip.scaled() as f32);
        if terminate_all_row(ui, &tr::lng_sessions_terminate_all(), colors) {
            state.confirm_terminate_all = true;
        }
        ui.add_space(SETTINGS_LIST_SKIP);
        settings_divider_text(ui, &tr::lng_sessions_terminate_all_about(), colors);
    }

    // 1b. Whoever knows the code and not the password: a sign that the password has to change.
    let (incomplete, others): (Vec<_>, Vec<_>) = others.into_iter().partition(|s| s.incomplete);
    if !incomplete.is_empty() {
        ui.add_space(st::session_subtitle_skip.scaled() as f32);
        subsection_title(ui, &tr::lng_sessions_incomplete(), colors);
        ui.add_space(LIST_TOP);
        for session in &incomplete {
            match render_session_row(ui, session, colors) {
                Some(RowClick::Row) => state.selected_hash = Some(session.hash),
                Some(RowClick::Link) => state.confirm_terminate = Some(session.hash),
                None => {}
            }
        }
        ui.add_space(SETTINGS_LIST_SKIP);
        settings_divider_text(ui, &tr::lng_sessions_incomplete_about(), colors);
    }

    // 2. The others.
    if !others.is_empty() || !loaded(backend) {
        ui.add_space(st::session_subtitle_skip.scaled() as f32);
        subsection_title(ui, &tr::lng_sessions_other_header(), colors);
        ui.add_space(LIST_TOP);
    }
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
            match render_session_row(ui, session, colors) {
                Some(RowClick::Row) => state.selected_hash = Some(session.hash),
                Some(RowClick::Link) => state.confirm_terminate = Some(session.hash),
                None => {}
            }
        }
    }
    let ttl_days = backend.session_ttl_days();
    if others.is_empty() && !loading {
        // `placeholder`: nothing to end, and nothing about old sessions.
        settings_divider_text(ui, &tr::lng_sessions_other_desc(), colors);
    } else {
        ui.add_space(SETTINGS_LIST_SKIP);
        settings_divider_text(ui, &tr::lng_sessions_about_apps(), colors);

        // 3. The end of old sessions.
        ui.add_space(st::session_subtitle_skip.scaled() as f32);
        subsection_title(ui, &tr::lng_settings_terminate_title(), colors);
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
        ui.add_space(SETTINGS_LIST_SKIP);
    }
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

/// `GenerateUserpic`: a disk in the colors of the device with its picture in the middle.
fn paint_badge(ui: &Ui, rect: Rect, kind: DeviceKind, colors: &dyn Colors) {
    let peer = device_color_slot(kind);
    let top = colors.color(&format!("historyPeer{peer}UserpicBg"));
    let bottom = colors.color(&format!("historyPeer{peer}UserpicBg2"));
    tg_ui::userpic::paint_vertical_gradient_circle(ui.painter(), rect, top, bottom);
    paint_tinted_icon(
        ui.painter(),
        rect,
        device_style_icon(kind),
        colors,
        Some(colors.color("historyPeerUserpicFg")),
    );
}

/// `GradientForType`.
const fn device_color_slot(kind: DeviceKind) -> u8 {
    match kind {
        DeviceKind::Windows | DeviceKind::Mac | DeviceKind::Other => 4,
        DeviceKind::Ubuntu => 8,
        DeviceKind::Linux => 5,
        DeviceKind::IPhone | DeviceKind::IPad => 7,
        DeviceKind::Android => 2,
        DeviceKind::Web
        | DeviceKind::Chrome
        | DeviceKind::Edge
        | DeviceKind::Firefox
        | DeviceKind::Safari => 6,
    }
}

fn device_style_icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Windows => st::session_icon_windows,
        DeviceKind::Mac => st::session_icon_mac,
        DeviceKind::Ubuntu => st::session_icon_ubuntu,
        DeviceKind::Linux => st::session_icon_linux,
        DeviceKind::IPhone => st::session_iconi_phone,
        DeviceKind::IPad => st::session_iconi_pad,
        DeviceKind::Android => st::session_icon_android,
        DeviceKind::Web => st::session_icon_web,
        DeviceKind::Chrome => st::session_icon_chrome,
        DeviceKind::Edge => st::session_icon_edge,
        DeviceKind::Firefox => st::session_icon_firefox,
        DeviceKind::Safari => st::session_icon_safari,
        DeviceKind::Other => st::session_icon_other,
    }
}

/// `st::sessionList.padding.top`: above the first device of a list.
const LIST_TOP: f32 = st::session_list.padding.top.raw() as f32;

fn loaded(backend: &dyn SettingsBackend) -> bool {
    !backend.settings_read_failed(SettingsRead::ActiveSessions)
        && !backend.settings_read_pending(SettingsRead::ActiveSessions)
}

/// "Terminate all other sessions" (`st::infoBlockButton` with `st::infoIconBlock`).
fn terminate_all_row(ui: &mut Ui, label: &str, colors: &dyn Colors) -> bool {
    let style = &st::info_block_button;
    let padding = style.padding;
    let height = (padding.top.scaled() + style.height.scaled() + padding.bottom.scaled()) as f32;
    let size = Vec2::new(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if response.hovered() || response.has_focus() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let over = colors.color("windowBgOver");
        ui.painter().rect_filled(rect, CornerRadius::ZERO, over);
    }
    let color = colors.color("attentionButtonFg");
    let icon = st::info_icon_block;
    if let Ok(icon_size) = icon.scaled_size() {
        let icon_size = Vec2::new(icon_size.width as f32, icon_size.height as f32);
        let corner = Pos2::new(
            rect.left() + style.icon_left.scaled() as f32,
            rect.top() + ((height - icon_size.y) / 2.0).floor(),
        );
        let place = Rect::from_min_size(corner, icon_size);
        paint_tinted_icon(ui.painter(), place, icon, colors, Some(color));
    }
    ui.painter().text(
        Pos2::new(
            rect.left() + padding.left.scaled() as f32,
            rect.top() + padding.top.scaled() as f32,
        ),
        Align2::LEFT_TOP,
        label,
        font_id_from_style(style.style.font),
        color,
    );
    response.clicked()
}

/// "Rename" on the line of the title "This device"; `true` when it was clicked.
pub(super) fn rename_link(ui: &mut Ui, title_top: f32, colors: &dyn Colors) -> bool {
    let label = tr::lng_settings_rename_device();
    let font = font_id_from_style(st::default_link_button.font);
    let color = colors.color("windowActiveTextFg");
    let text = ui.painter().layout_no_wrap(label.clone(), font, color);
    let page = ui.max_rect();
    let skip = st::session_terminate_skip.scaled() + st::session_terminate.icon_position.x.scaled();
    // Both texts stand on one line: the title is larger.
    let title_font = font_id_from_style(st::default_subsection_title.style.font);
    let title_height = ui.fonts_mut(|f| f.row_height(&title_font));
    let top = title_top + st::default_subsection_title_padding.top.scaled() as f32;
    let corner = Pos2::new(
        page.right() - skip as f32 - text.size().x,
        top + ((title_height - text.size().y) * 0.8).round(),
    );
    let place = Rect::from_min_size(corner, text.size());
    let id = ui.scope_id().with("sessions_rename_link");
    let response = ui
        .interact(place, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    if response.hovered() {
        let y = place.bottom() - 1.0;
        let line = egui::Stroke::new(1.0, color);
        ui.painter().hline(place.x_range(), y, line);
    }
    ui.painter().galley(corner, text, color);
    response.clicked()
}

/// What was clicked in the row of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowClick {
    Row,
    /// The cross that ends the session.
    Link,
}

fn render_session_row(
    ui: &mut Ui,
    session: &ActiveSession,
    colors: &dyn Colors,
) -> Option<RowClick> {
    let item = &st::session_list_item;
    let height = item.height.scaled() as f32;
    let size = Vec2::new(ui.available_width().max(220.0), height);
    let (rect, row) = ui.allocate_exact_size(size, Sense::click());
    let name = &session.device_model;
    row.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));

    // The cross that ends the session (`Row::rightActionSize`), not for this device.
    let button = &st::session_terminate;
    let side = Vec2::new(button.width.scaled() as f32, button.height.scaled() as f32);
    let cross = Rect::from_min_size(
        Pos2::new(
            rect.right() - st::session_terminate_skip.scaled() as f32 - side.x,
            rect.top() + st::session_terminate_top.scaled() as f32,
        ),
        side,
    );
    let link = (!session.is_current()).then(|| {
        let link = ui.interact(cross, row.id.with("link"), Sense::click());
        let label = tr::lng_sessions_terminate();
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
    if link.is_some() {
        let icon = if over_link {
            button.icon_over
        } else {
            button.icon
        };
        if let Ok(icon_size) = icon.scaled_size() {
            let place = Rect::from_min_size(
                cross.min
                    + Vec2::new(
                        button.icon_position.x.scaled() as f32,
                        button.icon_position.y.scaled() as f32,
                    ),
                Vec2::new(icon_size.width as f32, icon_size.height as f32),
            );
            paint_tinted_icon(ui.painter(), place, icon, colors, None);
        }
    }

    let at = |point: tg_ui::tg_style::types::Point| {
        rect.min + Vec2::new(point.x.scaled() as f32, point.y.scaled() as f32)
    };
    let photo = Rect::from_min_size(
        at(item.photo_position),
        Vec2::splat(item.photo_size.scaled() as f32),
    );
    paint_badge(ui, photo, session.device_kind(), colors);

    let right = rect.right() - st::contacts_padding.right.scaled() as f32;
    let line = |text: String, font, color: Color32, place: Pos2, end: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((end - place.x).max(20.0));
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(place, galley, color);
    };
    let name_end = if link.is_some() { cross.left() } else { right };
    let normal = font_id_from_style(st::normal_font);
    let name_place = at(item.name_position);
    let bold = font_id_from_style(item.name_style.font);
    let name_fg = colors.color("windowFg");
    line(name.clone(), bold, name_fg, name_place, name_end);
    let app = session.app_name_version.clone();
    let app_place = at(item.status_position);
    line(
        app,
        normal.clone(),
        colors.color("windowFg"),
        app_place,
        right,
    );
    let location_top = rect.top() + st::session_location_top.scaled() as f32;
    let location_place = Pos2::new(name_place.x, location_top);
    let location = session.location_and_date();
    let sub_fg = colors.color("windowSubTextFg");
    line(location, normal, sub_fg, location_place, right);

    if link.is_some_and(|link| link.clicked()) {
        Some(RowClick::Link)
    } else {
        row.clicked().then_some(RowClick::Row)
    }
}
