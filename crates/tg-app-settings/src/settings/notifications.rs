//! Notifications and Sounds settings section (including interactive corner position picker).
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_notifications.cpp`.

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use tg_core::CoreSettings;
use tg_core::settings::{NotifyView, ScreenCorner};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, MediaSliderStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::sliders::MediaSlider;

use super::backend::{
    ActiveSession, MAX_NOTIFICATIONS_COUNT, NotifyScope, ReactionsNotifyFrom, ScopeNotifySettings,
    SettingsBackend, SettingsQueue, SettingsRead,
};
use super::notifications_type::NotifyBox;
use super::strings;
use super::widgets::{
    SETTINGS_LIST_SKIP, SettingsIconKind, settings_divider_text, settings_row_pad_x,
    settings_section_divider, settings_split_toggle_row, settings_toggle_row, subsection_title,
};
use super::work::{self, Page, PageWork, Task};

/// Taking one sound off the account.
pub(super) const REMOVE_SOUND: &str = "remove sound";
pub(super) const UPLOAD_SOUND: Task = ("upload sound", 0);

/// Persistent UI state for the Notifications & Sounds section.
#[derive(Debug, Clone, Default)]
pub struct NotificationsState {
    /// The box over the page of one kind of chats.
    pub modal: NotifyBox,
    pub(super) work: PageWork<Self>,
}

impl Page for NotificationsState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    /// The questions of this page have no line for an error: it is a note.
    fn show_error(&mut self, _task: Task, _error: String) {}
}

impl NotificationsState {
    pub(super) fn remove_sound(&mut self, id: i64, backend: &mut dyn SettingsBackend) {
        work::ask(
            self,
            backend,
            SettingsQueue::Notifications,
            (REMOVE_SOUND, id),
            move |backend| backend.save_ringtone(id, true),
            |_, answer, _| {
                Some(sound_note(
                    answer,
                    strings::RINGTONE_REMOVED_TOAST.to_owned(),
                ))
            },
        );
    }

    pub(super) fn upload_sound(
        &mut self,
        name: String,
        bytes: Vec<u8>,
        backend: &mut dyn SettingsBackend,
    ) {
        work::ask(
            self,
            backend,
            // A slow upload holds up nothing else.
            SettingsQueue::Alone,
            UPLOAD_SOUND,
            move |backend| {
                let mime = ringtone_mime_for_filename(&name);
                backend.upload_ringtone(&name, mime, &bytes).map(drop)
            },
            |_, answer, _| Some(sound_note(answer, tr::lng_ringtones_toast_added())),
        );
    }
}

fn sound_note(answer: Result<(), String>, done: String) -> String {
    match answer {
        Ok(()) => done,
        Err(raw) => tg_app_core::user_error::toast_error("notifications", &raw),
    }
}

/// Output emitted by [`render_notifications_section`].
#[derive(Debug, Clone, Default)]
pub struct NotificationsOutput {
    /// Navigate to `Settings -> Notifications -> Reactions` (`settings_notifications_reactions.cpp`).
    pub open_reactions: bool,
    /// Open the page of one kind of chats (`settings_notifications_type.cpp`).
    pub open_scope: Option<NotifyScope>,
    /// Optional toast message (e.g. after resetting all notification settings).
    pub toast: Option<String>,
}

/// Renders the Notifications and Sounds section (`settings_notifications.cpp`).
pub fn render_notifications_section(
    ui: &mut Ui,
    state: &mut NotificationsState,
    core: &mut CoreSettings,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> NotificationsOutput {
    let mut out = NotificationsOutput::default();
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(st::settings_privacy_skip.scaled() as f32);

    // 1. Multi-account (`BuildMultiAccountSection`): only with more than one account.
    if core.accounts_order.len() > 1 {
        subsection_title(ui, &tr::lng_settings_show_from(), colors);
        let all_accounts_lbl = tr::lng_settings_notify_all();
        settings_toggle_row(
            ui,
            &all_accounts_lbl,
            None,
            None,
            &mut core.notify_from_all,
            true,
            colors,
        );
        ui.add_space(SETTINGS_LIST_SKIP);
        settings_divider_text(ui, &tr::lng_settings_notify_all_about(), colors);
        ui.add_space(SETTINGS_LIST_SKIP);
    }

    // 2. Global settings (`BuildGlobalNotificationsSection`).
    subsection_title(ui, &tr::lng_settings_notify_global(), colors);
    let desktop_notify_lbl = tr::lng_settings_desktop_notify();
    settings_toggle_row(
        ui,
        &desktop_notify_lbl,
        None,
        Some(SettingsIconKind::Notifications),
        &mut core.desktop_notify,
        true,
        colors,
    );
    settings_toggle_row(
        ui,
        &(if cfg!(windows) {
            tr::lng_settings_alert_windows()
        } else {
            tr::lng_settings_alert_linux()
        }),
        None,
        Some(SettingsIconKind::DockBounce),
        &mut core.flash_bounce_notify,
        true,
        colors,
    );
    let allow_sound_lbl = tr::lng_settings_sound_allowed();
    settings_toggle_row(
        ui,
        &allow_sound_lbl,
        None,
        Some(SettingsIconKind::Mic),
        &mut core.sound_notify,
        true,
        colors,
    );

    // Volume (`Ui::AddRingtonesVolumeSlider`): subsection title, slider, value label.
    subsection_title(ui, &tr::lng_settings_master_volume_notifications(), colors);
    let volume = if core.notifications_volume == 0 {
        100
    } else {
        core.notifications_volume.min(100)
    };
    let mut vol = f64::from(volume) / 100.0;
    if labeled_slider_row(
        ui,
        &mut vol,
        &format!("{volume}%"),
        !core.sound_notify,
        colors,
    ) {
        core.notifications_volume = (vol * 100.0).round().clamp(1.0, 100.0) as u16;
    }
    ui.add_space(SETTINGS_LIST_SKIP);

    // 3. Notification view preview (`SetupNotifyViewOptions`): sample toast on the chat
    // wallpaper with the "Name" / "Text" pills; a plain divider when notifications are off.
    if core.desktop_notify {
        render_notify_preview(ui, &mut core.notify_view, colors);
    } else {
        settings_section_divider(ui, colors);
    }

    // 4. Notifications for chats (`BuildNotifyTypeSection`).
    ui.add_space(st::notify_preview_bottom_skip.scaled() as f32);
    subsection_title(ui, &tr::lng_settings_notify_title(), colors);
    for scope in NotifyScope::ALL {
        let mut scope_cfg = backend.scope_notifications(scope);
        // Until the scope's settings arrive the row shows no status and keeps its toggle, so
        // the defaults shown meanwhile are never saved over the server's values.
        let read = SettingsRead::ScopeNotifications(scope);
        let failed = backend.settings_read_failed(read);
        let loading = failed || backend.settings_read_pending(read);
        let subtitle = if failed {
            strings::READ_FAILED.to_owned()
        } else if loading {
            String::new()
        } else {
            scope_status(&scope_cfg)
        };
        let icon = match scope {
            NotifyScope::PrivateChats => SettingsIconKind::Account,
            NotifyScope::Groups => SettingsIconKind::Groups,
            NotifyScope::Channels => SettingsIconKind::Channel,
        };
        let scope_title = scope.localized_title();
        let (clicked, toggled) = settings_split_toggle_row(
            ui,
            &scope_title,
            &subtitle,
            Some(icon),
            &mut scope_cfg.enabled,
            colors,
        );
        if toggled && !loading {
            backend.set_scope_notifications(scope, scope_cfg);
        }
        if clicked {
            out.open_scope = Some(scope);
        }
    }

    // Reactions split toggle (`AddReactionsButton`) -> `settings_notifications_reactions.cpp`.
    let mut events = backend.notification_events();
    let mut events_changed = false;
    let react_title = tr::lng_notification_reactions();
    let events_missing = work::missing(backend, SettingsRead::NotificationEvents);
    let events_known = events_missing.is_none();
    let react_subtitle = if let Some(text) = events_missing {
        text
    } else if events.reactions_enabled() {
        events.reactions_summary()
    } else {
        tr::lng_notification_click_to_change()
    };
    let mut react_enabled = events.reactions_enabled();
    let (react_clicked, react_toggled) = settings_split_toggle_row(
        ui,
        &react_title,
        &react_subtitle,
        Some(SettingsIconKind::Reactions),
        &mut react_enabled,
        colors,
    );
    if react_toggled && events_known {
        events.set_all_reactions_from(if react_enabled {
            ReactionsNotifyFrom::All
        } else {
            ReactionsNotifyFrom::None
        });
        events_changed = true;
    } else if react_clicked {
        out.open_reactions = true;
    }

    // 5. Events (`BuildEventNotificationsSection`).
    ui.add_space(SECTION_SKIP);
    settings_section_divider(ui, colors);
    ui.add_space(SECTION_SKIP);
    subsection_title(ui, &tr::lng_settings_events_title(), colors);
    let joined_lbl = tr::lng_settings_events_joined();
    if settings_toggle_row(
        ui,
        &joined_lbl,
        None,
        Some(SettingsIconKind::Invite),
        &mut events.contact_joined,
        events_known,
        colors,
    ) {
        events_changed = true;
    }
    let pinned_lbl = tr::lng_settings_events_pinned();
    settings_toggle_row(
        ui,
        &pinned_lbl,
        None,
        Some(SettingsIconKind::Pin),
        &mut core.notify_about_pinned,
        true,
        colors,
    );
    if events_changed {
        backend.set_notification_events(events);
    }

    // 6. Calls (`BuildCallNotificationsSection`): `callsDisabledHere` of the current session.
    ui.add_space(SECTION_SKIP);
    settings_section_divider(ui, colors);
    ui.add_space(SECTION_SKIP);
    subsection_title(ui, &tr::lng_settings_notifications_calls_title(), colors);
    let current = backend
        .active_sessions()
        .into_iter()
        .find(ActiveSession::is_current);
    let sessions_known = work::missing(backend, SettingsRead::ActiveSessions).is_none();
    let mut accept_calls = current.as_ref().is_none_or(|s| s.accept_calls);
    if settings_toggle_row(
        ui,
        &tr::lng_settings_call_accept_calls(),
        None,
        Some(SettingsIconKind::Calls),
        &mut accept_calls,
        sessions_known,
        colors,
    ) {
        let accept_secret = current.as_ref().is_none_or(|s| s.accept_secret_chats);
        backend.update_session_permissions(0, accept_calls, accept_secret);
    }

    // 7. Badge counter (`BuildBadgeCounterSection`).
    ui.add_space(SECTION_SKIP);
    settings_section_divider(ui, colors);
    ui.add_space(SECTION_SKIP);
    subsection_title(ui, &tr::lng_settings_badge_title(), colors);
    let mut badge_rows = vec![(
        &mut core.include_muted_counter,
        tr::lng_settings_include_muted(),
    )];
    if !backend.folders().is_empty() {
        badge_rows.push((
            &mut core.include_muted_counter_folders,
            tr::lng_settings_include_muted_folders(),
        ));
    }
    badge_rows.push((
        &mut core.count_unread_messages,
        tr::lng_settings_count_unread(),
    ));
    for (value, title) in badge_rows {
        settings_toggle_row(ui, &title, None, None, value, true, colors);
    }

    // 8. System integration (`BuildSystemIntegrationAndAdvancedSection`): the native toggle;
    // with native notifications off, focus mode, corner and count.
    ui.add_space(SECTION_SKIP);
    settings_section_divider(ui, colors);
    ui.add_space(SECTION_SKIP);
    subsection_title(ui, &tr::lng_settings_native_title(), colors);
    let mut native = core.native_notifications.unwrap_or(true);
    if settings_toggle_row(
        ui,
        &(if cfg!(windows) {
            tr::lng_settings_use_windows()
        } else {
            tr::lng_settings_use_native_notifications()
        }),
        None,
        None,
        &mut native,
        true,
        colors,
    ) {
        core.native_notifications = Some(native);
    }
    if !native {
        if cfg!(windows) {
            settings_toggle_row(
                ui,
                &tr::lng_settings_skip_in_focus(),
                None,
                None,
                &mut core.skip_toasts_in_focus,
                true,
                colors,
            );
        }
        ui.add_space(SECTION_SKIP);
        settings_section_divider(ui, colors);
        ui.add_space(SECTION_SKIP);
        subsection_title(ui, &tr::lng_settings_notifications_position(), colors);
        render_corner_picker(
            ui,
            &mut core.notifications_corner,
            core.desktop_notify,
            colors,
        );
        ui.add_space(SECTION_SKIP);
        subsection_title(ui, &tr::lng_settings_notifications_count(), colors);
        let clamped_count = core.notifications_count.clamp(1, MAX_NOTIFICATIONS_COUNT);
        core.notifications_count = clamped_count;
        let mut count_norm = f64::from(clamped_count - 1) / f64::from(MAX_NOTIFICATIONS_COUNT - 1);
        if labeled_slider_row(
            ui,
            &mut count_norm,
            &clamped_count.to_string(),
            !core.desktop_notify,
            colors,
        ) {
            core.notifications_count =
                1 + (count_norm * f64::from(MAX_NOTIFICATIONS_COUNT - 1)).round() as i32;
        }
    }

    out.toast = out.toast.or_else(|| work::take_note(state, backend));
    out
}

/// Vertical skip around the dividers of this page (`st::settings_checkboxes_skip`).
const SECTION_SKIP: f32 = 12.0;

/// Status line under a per-chat-type split toggle (`AddTypeButton`): "Click here to change"
/// without exceptions, otherwise "On, 2 exceptions" / "Off, 2 exceptions".
fn scope_status(cfg: &ScopeNotifySettings) -> String {
    let count = cfg.exceptions.len();
    if count == 0 {
        return tr::lng_notification_click_to_change();
    }
    let exc = tr::lng_notification_exceptions(count as i64);
    if cfg.enabled {
        tr::lng_notification_on(&exc)
    } else {
        tr::lng_notification_off(&exc)
    }
}

/// Full-width slider row: slider from the row padding, value label right-aligned
/// (`Ui::AddRingtonesVolumeSlider`, `NotificationsCount`). Returns `true` when changed.
fn labeled_slider_row(
    ui: &mut Ui,
    value: &mut f64,
    label: &str,
    disabled: bool,
    colors: &dyn Colors,
) -> bool {
    // `Ui::AddRingtonesVolumeSlider`: `MakeSliderWithLabel(settingsScale, settingsScaleLabel,
    // spacew * 2, width("100%"))` inside `settingsBigScalePadding`.
    let pad = st::settings_big_scale_padding;
    let pad_left = pad.left.scaled() as f32;
    let pad_right = pad.right.scaled() as f32;
    let slider_st = MediaSliderStyle::from_tg(&st::settings_scale, colors);
    let label_font = font_id_from_style(st::settings_scale_label.style.font);
    let label_fg = colors.color("windowActiveTextFg");
    let min_label_w = ui
        .painter()
        .layout_no_wrap("100%".to_owned(), label_font.clone(), label_fg)
        .size()
        .x;
    let label_galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), label_font.clone(), label_fg);
    let space_w = ui
        .painter()
        .layout_no_wrap(
            " ".to_owned(),
            font_id_from_style(st::normal_font),
            label_fg,
        )
        .size()
        .x;
    let row_h = slider_st
        .seek_size
        .height
        .max(ui.fonts_mut(|f| f.row_height(&label_font)));
    let full_w = ui.available_width();
    ui.add_space(pad.top.scaled() as f32);
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(full_w, row_h), Sense::hover());
    ui.add_space(pad.bottom.scaled() as f32);
    let label_right = label_galley.size().x.max(min_label_w) + space_w * 2.0;
    let slider_w = (full_w - pad_left - pad_right - label_right).max(slider_st.seek_size.width);
    let slider_rect = Rect::from_min_size(
        Pos2::new(row_rect.left() + pad_left, row_rect.top()),
        Vec2::new(slider_w, row_h),
    );
    // `new_child` leaves the cursor of the page under the row.
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(slider_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let changed = MediaSlider::new(value, slider_st)
        .always_display_marker(true)
        .disabled(disabled)
        .width(slider_w)
        .show(&mut child)
        .changed();
    ui.painter().galley(
        Pos2::new(
            row_rect.right() - pad_right - label_galley.size().x,
            row_rect.center().y - label_galley.size().y * 0.5,
        ),
        label_galley,
        label_fg,
    );
    changed
}

/// tdesktop's sample-notification userpic (`icons/settings/dino.svg`, GPL-3.0).
const DINO_SVG: &[u8] = include_bytes!("assets/dino.svg");

/// Rasterizes (once per context) the Dino Rex userpic used by the notification preview.
fn dino_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique("tg_settings_notify_preview_dino");
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(tex);
    }
    let size = 96_u32;
    let tree = resvg::usvg::Tree::from_data(DINO_SVG, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)?;
    let tree_size = tree.size();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(
            size as f32 / tree_size.width().max(1.0),
            size as f32 / tree_size.height().max(1.0),
        ),
        &mut pixmap.as_mut(),
    );
    let image =
        egui::ColorImage::from_rgba_premultiplied([size as usize, size as usize], pixmap.data());
    let tex = ctx.load_texture(
        "tg_settings_notify_dino",
        image,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

/// `ServiceCheck` when it is on: a white disk with the mark cut out of it.
fn service_check_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    use resvg::tiny_skia::{
        BlendMode, Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke,
        Transform,
    };
    let style = &st::background_check;
    let side = style.diameter.scaled() as f32;
    let scale = ctx.pixels_per_point();
    let size = (side * scale).round().max(1.0) as u32;
    let id = egui::Id::unique(("tg_settings_service_check", size));
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture);
    }
    let mut pixmap = Pixmap::new(size, size)?;
    let transform = Transform::from_scale(scale, scale);
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(Color::WHITE);
    let disk = PathBuilder::from_circle(side / 2.0, side / 2.0, side / 2.0)?;
    pixmap.fill_path(&disk, &paint, FillRule::Winding, transform, None);
    let (tip_x, tip_y) = (style.tip.x.scaled() as f32, style.tip.y.scaled() as f32);
    let (small, large) = (style.small.scaled() as f32, style.large.scaled() as f32);
    let mut mark = PathBuilder::new();
    mark.move_to(tip_x - small, tip_y - small);
    mark.line_to(tip_x, tip_y);
    mark.line_to(tip_x + large, tip_y - large);
    let mark = mark.finish()?;
    paint.blend_mode = BlendMode::Clear;
    let stroke = Stroke {
        width: style.stroke.scaled() as f32,
        line_cap: LineCap::Square,
        line_join: LineJoin::Miter,
        ..Stroke::default()
    };
    pixmap.stroke_path(&mark, &paint, &stroke, transform, None);
    let size = [size as usize, size as usize];
    let image = egui::ColorImage::from_rgba_premultiplied(size, pixmap.data());
    let name = "tg_settings_service_check";
    let texture = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}

/// Notification preview card (`NotifyPreview` + `SetupNotifyViewOptions`): the chat wallpaper,
/// a `msgInBg` sample toast ("Dino Rex" / "It's morning in Tokyo"), and the "Name" / "Text"
/// service pills that set [`NotifyView`].
fn render_notify_preview(ui: &mut Ui, view: &mut NotifyView, colors: &dyn Colors) {
    // `st::notify_preview_margins` (40, 20, 40, 58), userpic 36 px at (14, 13), text at 64.
    let (m_left, m_top, m_right, m_bottom) = (40.0_f32, 20.0_f32, 40.0_f32, 58.0_f32);
    let card_h = 58.0_f32;
    let width = ui.available_width();
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(width, m_top + card_h + m_bottom), Sense::hover());
    {
        let bg = crate::themes::active_chat_background(ui.ctx());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        if let Ok(mut bg) = bg.lock() {
            // `SectionWidget::PaintBackground` with `QSize(width, window height)`: the strip
            // shows the top of a window-tall wallpaper, so the pattern keeps its chat scale.
            let window_h = ui.ctx().content_rect().height().max(rect.height());
            let area = Rect::from_min_size(rect.min, Vec2::new(rect.width(), window_h));
            bg.paint(&mut child, area, None);
        };
    }

    let card = Rect::from_min_size(
        Pos2::new(rect.left() + m_left, rect.top() + m_top),
        Vec2::new((width - m_left - m_right).max(120.0), card_h),
    );
    let radius = st::box_radius.scaled().clamp(2, 16) as u8;
    ui.painter()
        .rect_filled(card, CornerRadius::same(radius), colors.color("msgInBg"));

    let name_shown = *view != NotifyView::ShowNothing;
    let text_shown = *view == NotifyView::ShowPreview;
    let userpic = Rect::from_min_size(card.min + Vec2::new(14.0, 11.0), Vec2::splat(36.0));
    if let Some(tex) = name_shown.then(|| dino_texture(ui.ctx())).flatten() {
        ui.painter().image(
            tex.id(),
            userpic,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        ui.painter()
            .circle_filled(userpic.center(), 18.0, colors.color("windowBgActive"));
    }
    let text_fg = colors.color("historyTextInFg");
    let painter = ui.painter().with_clip_rect(card.shrink(4.0));
    let title = if name_shown {
        tr::lng_notification_preview_title()
    } else {
        "Rustgram".to_owned()
    };
    painter.text(
        Pos2::new(card.left() + 64.0, card.top() + 9.0),
        Align2::LEFT_TOP,
        title,
        font_id_from_style(st::default_subsection_title.style.font),
        text_fg,
    );
    let body = if text_shown {
        tr::lng_notification_preview_text()
    } else {
        tr::lng_notification_preview()
    };
    painter.text(
        Pos2::new(card.left() + 64.0, card.top() + 30.0),
        Align2::LEFT_TOP,
        body,
        font_id_from_style(st::box_text_style.font),
        text_fg,
    );

    // "Name" / "Text" pills (`Ui::MakeChatServiceCheckbox`, `st::background_checkbox`).
    let pill_font = font_id_from_style(st::semibold_font);
    let labels = [
        tr::lng_notification_show_name(),
        tr::lng_notification_show_text(),
    ];
    let check = &st::background_check;
    let check_side = check.diameter.scaled() as f32;
    let check_left = check.margin.left.scaled() as f32;
    let check_w = check_left + check_side + check.margin.right.scaled() as f32;
    let widths: Vec<f32> = labels
        .iter()
        .map(|l| {
            ui.painter()
                .layout_no_wrap(l.clone(), pill_font.clone(), Color32::WHITE)
                .size()
                .x
                .ceil()
                + check_w
                + -(st::background_checkbox.width.scaled() as f32)
        })
        .collect();
    let skip = 12.0_f32;
    let total = widths.iter().sum::<f32>() + skip;
    let pill_h = 30.0_f32;
    let pill_top = card.bottom() + (m_bottom - pill_h) * 0.5;
    let mut x = rect.center().x - total * 0.5;
    let service_bg = colors.color("msgServiceBg");
    let service_fg = colors.color("msgServiceFg");
    for (i, label) in labels.iter().enumerate() {
        let pill = Rect::from_min_size(Pos2::new(x, pill_top), Vec2::new(widths[i], pill_h));
        x += widths[i] + skip;
        let resp = ui.interact(
            pill,
            ui.scope_id().with(("notify_view_pill", i)),
            Sense::click(),
        );
        let checked = if i == 0 { name_shown } else { text_shown };
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, checked, label.clone())
        });
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            *view = match (i, checked) {
                (0, true) => NotifyView::ShowNothing,
                (0, false) => NotifyView::ShowName,
                (_, true) => NotifyView::ShowName,
                (_, false) => NotifyView::ShowPreview,
            };
        }
        ui.painter()
            .rect_filled(pill, CornerRadius::same((pill_h * 0.5) as u8), service_bg);
        let check_rect = Rect::from_min_size(
            Pos2::new(
                pill.left() + check_left,
                pill.top() + check.margin.top.scaled() as f32,
            ),
            Vec2::splat(check_side),
        );
        if checked && let Some(mark) = service_check_texture(ui.ctx()) {
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            ui.painter().image(mark.id(), check_rect, uv, service_fg);
        } else {
            let line = check.thickness.scaled() as f32;
            let radius = (check_side - line) / 2.0;
            ui.painter()
                .circle_stroke(check_rect.center(), radius, Stroke::new(line, service_fg));
        }
        ui.painter().text(
            Pos2::new(pill.left() + check_w, pill.center().y),
            Align2::LEFT_CENTER,
            label,
            pill_font.clone(),
            service_fg,
        );
    }
}

/// Interactive mini-monitor 4-corner notification position picker (`settings_notifications.cpp`).
pub fn render_corner_picker(
    ui: &mut Ui,
    corner: &mut ScreenCorner,
    enabled: bool,
    colors: &dyn Colors,
) {
    let pad_x = settings_row_pad_x();
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        let monitor_w = 240.0;
        let monitor_h = 136.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(monitor_w, monitor_h), Sense::hover());

        let screen_bg = colors.color("windowBgOver");
        let border_col = colors.color("windowSubTextFg");
        let active_col = colors.color("windowBgActive");
        let inactive_col = colors.color("inputBorderFg");

        // Monitor bezel.
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), screen_bg);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(2.0, border_col),
            StrokeKind::Inside,
        );

        let pad = 12.0;
        let box_w = 88.0;
        let box_h = 44.0;
        let corners = [
            (
                ScreenCorner::TopLeft,
                Rect::from_min_size(
                    Pos2::new(rect.left() + pad, rect.top() + pad),
                    Vec2::new(box_w, box_h),
                ),
                strings::CORNER_TOP_LEFT,
            ),
            (
                ScreenCorner::TopRight,
                Rect::from_min_size(
                    Pos2::new(rect.right() - pad - box_w, rect.top() + pad),
                    Vec2::new(box_w, box_h),
                ),
                strings::CORNER_TOP_RIGHT,
            ),
            (
                ScreenCorner::BottomLeft,
                Rect::from_min_size(
                    Pos2::new(rect.left() + pad, rect.bottom() - pad - box_h),
                    Vec2::new(box_w, box_h),
                ),
                strings::CORNER_BOTTOM_LEFT,
            ),
            (
                ScreenCorner::BottomRight,
                Rect::from_min_size(
                    Pos2::new(rect.right() - pad - box_w, rect.bottom() - pad - box_h),
                    Vec2::new(box_w, box_h),
                ),
                strings::CORNER_BOTTOM_RIGHT,
            ),
        ];

        for (candidate, c_rect, label) in corners {
            let sense = if enabled {
                Sense::click()
            } else {
                Sense::hover()
            };
            let resp = ui.interact(
                c_rect,
                ui.scope_id().with(("notify_corner", candidate as i32)),
                sense,
            );
            let selected = *corner == candidate;
            if enabled && resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if enabled && resp.clicked() {
                *corner = candidate;
            }

            let fill = if selected {
                active_col
            } else if resp.hovered() && enabled {
                colors.color("lightButtonBgOver")
            } else {
                colors.color("windowBg")
            };
            let stroke = if selected {
                Stroke::new(1.5, active_col)
            } else {
                Stroke::new(1.0, inactive_col)
            };
            ui.painter()
                .rect_filled(c_rect, CornerRadius::same(5), fill);
            ui.painter()
                .rect_stroke(c_rect, CornerRadius::same(5), stroke, StrokeKind::Inside);
            ui.painter().text(
                c_rect.center(),
                Align2::CENTER_CENTER,
                label,
                egui::FontId::new(11.0, tg_ui::fonts::family_regular()),
                if selected {
                    Color32::WHITE
                } else {
                    colors.color("windowFg")
                },
            );
        }

        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.add_space(16.0);
            ui.label(
                egui::RichText::new(strings::CORNER_SCREEN_CORNER)
                    .font(font_id_from_style(st::semibold_font))
                    .color(colors.color("windowBoldFg")),
            );
            ui.add_space(4.0);
            let name = match corner {
                ScreenCorner::TopLeft => strings::CORNER_TOP_LEFT,
                ScreenCorner::TopRight => strings::CORNER_TOP_RIGHT,
                ScreenCorner::BottomLeft => strings::CORNER_BOTTOM_LEFT,
                ScreenCorner::BottomRight => strings::CORNER_BOTTOM_RIGHT,
            };
            ui.label(
                egui::RichText::new(format!("{} {name}", strings::CORNER_SELECTED_PREFIX))
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowActiveTextFg")),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(strings::CORNER_CLICK_HINT)
                    .font(egui::FontId::new(11.5, tg_ui::fonts::family_regular()))
                    .color(colors.color("windowSubTextFg")),
            );
        });
    });
}

/// Stored value of the "Default" sound (tdesktop's `msg_incoming.mp3`).
pub const SOUND_DEFAULT: &str = "Default";
/// Stored value of "No sound".
pub const SOUND_NONE: &str = "None";

/// The built-in entries of tdesktop's notification sound list, in its order (`RingtonesBox`,
/// `boxes/ringtones_box.cpp:237-247`): "Default", then "No sound". Saved cloud ringtones follow.
#[must_use]
pub fn scope_sound_choices() -> [(&'static str, String); 2] {
    [
        (SOUND_DEFAULT, tr::lng_ringtones_box_default()),
        (SOUND_NONE, tr::lng_ringtones_box_no_sound()),
    ]
}

fn ringtone_mime_for_filename(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".ogg") || lower.ends_with(".opus") {
        "audio/ogg"
    } else if lower.ends_with(".wav") {
        "audio/wav"
    } else {
        "audio/mpeg"
    }
}

#[cfg(test)]
mod sound_list_tests {
    use super::*;

    #[test]
    fn scope_sound_list_matches_tdesktop_ringtones_box() {
        let choices = scope_sound_choices();
        let values: Vec<&str> = choices.iter().map(|(value, _)| *value).collect();
        assert_eq!(values, [SOUND_DEFAULT, SOUND_NONE]);
        assert_eq!(choices[0].1, tr::lng_ringtones_box_default());
        assert_eq!(choices[1].1, tr::lng_ringtones_box_no_sound());
    }
}
