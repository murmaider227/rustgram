//! "Archive settings" and "How does it work?" of the archive's menu.
//!
//! Port of `ArchiveSettingsBox` in `Telegram/SourceFiles/settings/sections/settings_advanced.cpp`
//! and `ArchiveHintBox` in `Telegram/SourceFiles/boxes/about_box.cpp`.

use egui::{Align, Color32, Context, CursorIcon, Pos2, Rect, Sense, Ui, Vec2, WidgetInfo};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::{Colors, RoundButtonStyle};
use tg_ui::tg_style::structs::FlatLabel;
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::{ColorsResolver, resolve_color_ref};
use tg_ui::widgets::buttons::RoundButton;

use super::SettingsController;
use super::backend::SettingsRead;
use super::boxes::{BoxButton, SettingsBox};
use super::privacy::{GlobalSwitch, PrivacyState};
use super::widgets::{
    SETTINGS_LIST_SKIP, settings_divider, settings_divider_text, settings_toggle_row,
    subsection_title,
};
use super::work;

/// What the server has to be asked before the box shows it.
const NEEDS: [SettingsRead; 1] = [SettingsRead::GlobalPrivacy];

impl SettingsController {
    /// `PreloadArchiveSettings`.
    pub fn preload_archive_settings(&self) {
        self.backend.read_settings_again(&NEEDS);
    }

    /// Whether an archived chat with a new message can come back to the list
    /// (`unarchiveOnNewMessageCurrent`).
    #[must_use]
    pub fn unarchives_on_new_message(&self) -> bool {
        !self.backend.global_privacy().keep_archived_unmuted
    }

    /// Draws "Archive settings" over the window; `false`: it was closed.
    pub fn show_archive_settings(&mut self, ctx: &Context) -> bool {
        let colors = self.live_theme.clone();
        let (state, backend) = (&mut self.privacy, self.backend.as_mut());
        work::settle(state, backend);
        let missing = work::missing(backend, SettingsRead::GlobalPrivacy);
        let is_known = missing.is_none();
        let settings = state.shown_switches(backend);
        let has_premium = backend.am_premium();
        let mut switched = None;
        let pressed = SettingsBox::new("archive_settings", tr::lng_settings_archive_title())
            .button(BoxButton::new(tr::lng_about_done()))
            .show(
                ctx,
                &colors,
                |_| {},
                |ui| {
                    if let Some(text) = &missing {
                        settings_divider(ui, Some(text), &colors);
                    }
                    let row = |ui: &mut Ui, title: &str, about: &str, on: bool| {
                        ui.add_space(SETTINGS_LIST_SKIP);
                        subsection_title(ui, title, &colors);
                        let mut is_on = on;
                        let label = tr::lng_settings_always_in_archive();
                        ui.push_id(title, |ui| {
                            let on = &mut is_on;
                            settings_toggle_row(ui, &label, None, None, on, is_known, &colors);
                        });
                        ui.add_space(SETTINGS_LIST_SKIP);
                        settings_divider_text(ui, about, &colors);
                        (is_on != on).then_some(is_on)
                    };
                    let keeps_all = settings.keep_archived_unmuted;
                    let title = tr::lng_settings_unmuted_chats();
                    let about = tr::lng_settings_unmuted_chats_about();
                    if let Some(on) = row(ui, &title, &about, keeps_all) {
                        switched = Some(GlobalSwitch::KeepArchived {
                            unmuted: on,
                            folders: on || settings.keep_archived_folders,
                        });
                    }
                    if !keeps_all {
                        let title = tr::lng_settings_chats_from_folders();
                        let about = tr::lng_settings_chats_from_folders_about();
                        let on = settings.keep_archived_folders;
                        if let Some(on) = row(ui, &title, &about, on) {
                            switched = Some(GlobalSwitch::KeepArchived {
                                unmuted: false,
                                folders: on,
                            });
                        }
                    }
                    // `showArchiveAndMute`: the server allows it to everybody or only with Premium.
                    if !has_premium {
                        return;
                    }
                    ui.add_space(SETTINGS_LIST_SKIP);
                    subsection_title(ui, &tr::lng_settings_new_unknown(), &colors);
                    let mut mutes = settings.archive_and_mute_new;
                    let label = tr::lng_settings_auto_archive();
                    if settings_toggle_row(ui, &label, None, None, &mut mutes, is_known, &colors) {
                        switched = Some(GlobalSwitch::ArchiveAndMuteNew(mutes));
                    }
                    ui.add_space(SETTINGS_LIST_SKIP);
                    settings_divider_text(ui, &tr::lng_settings_auto_archive_about(), &colors);
                },
            );
        if let Some(switch) = switched {
            state.switch(switch, backend);
        }
        !pressed.closes(0)
    }

    /// Draws "How does it work?" over the window.
    pub fn show_archive_hint(&self, ctx: &Context) -> HintAnswer {
        let colors = self.live_theme.clone();
        let mut answer = HintAnswer::Open;
        let unarchives = self.unarchives_on_new_message();
        let pressed = SettingsBox::new("archive_hint", "").narrow().show(
            ctx,
            &colors,
            |_| {},
            |ui| {
                if hint_body(ui, unarchives, &colors) {
                    answer = HintAnswer::Settings;
                }
                let look = &st::premium_preview_doubled_limits_box;
                let pad = look.button_padding;
                ui.add_space(pad.top.scaled() as f32);
                let left = pad.left.scaled() as f32;
                let width = ui.available_width() - 2.0 * left;
                ui.horizontal(|ui| {
                    ui.add_space(left);
                    let style = RoundButtonStyle::default_active(&colors);
                    let label = tr::lng_archive_hint_button();
                    let button = RoundButton::new(&label, style).full_width(width);
                    if button.show(ui).clicked() {
                        answer = HintAnswer::Closed;
                    }
                });
                // The button is not as high as its row.
                let below = look.button_height - st::default_active_button.height;
                ui.add_space((pad.bottom + below).scaled() as f32);
            },
        );
        if pressed.closes(0) {
            answer = HintAnswer::Closed;
        }
        answer
    }
}

/// What somebody did with "How does it work?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintAnswer {
    /// It is still open.
    Open,
    /// It was closed.
    Closed,
    /// "Tap to change": the settings of the archive open over it.
    Settings,
}

impl PrivacyState {
    /// The switches with what was clicked and is not answered yet.
    pub(super) fn shown_switches(
        &mut self,
        backend: &dyn super::backend::SettingsBackend,
    ) -> super::backend::GlobalPrivacySettings {
        let mut settings = backend.global_privacy();
        let work = &self.work;
        self.clicked
            .retain(|(click, _)| work.is_busy(("switch", *click)));
        for (_, switch) in &self.clicked {
            switch.apply(&mut settings);
        }
        settings
    }
}

/// `true`: the link to the settings was clicked.
fn hint_body(ui: &mut Ui, unarchives: bool, colors: &dyn Colors) -> bool {
    let skip = SETTINGS_LIST_SKIP;
    let width = ui.available_width();
    ui.add_space(3.0 * skip);
    let icon = st::dialogs_archive_userpic;
    let size = icon.scaled_size().map_or(Vec2::splat(24.0), |size| {
        Vec2::new(size.width as f32, size.height as f32)
    });
    let (row, _) = ui.allocate_exact_size(Vec2::new(width, 2.0 * size.y), Sense::hover());
    let center = Pos2::new(row.center().x.round(), row.center().y);
    let circle = colors.color("activeButtonBg");
    ui.painter().circle_filled(center, size.y, circle);
    let place = Rect::from_center_size(center, size);
    paint_style_icon(ui.painter(), place, icon, &ColorsResolver(colors), None);
    ui.add_space(2.0 * skip);

    let pad = st::box_row_padding;
    let (left, right) = (pad.left.scaled() as f32, pad.right.scaled() as f32);
    let place = (left, width - left - right, Align::Center);
    label(
        ui,
        &tr::lng_archive_hint_title(),
        &st::box_title,
        place,
        colors,
    );
    ui.add_space(2.0 * skip);
    let clicked = about_with_link(ui, unarchives, left, width - left - right, colors);
    ui.add_space(4.0 * skip);

    let entries: [(String, String, Icon); 3] = [
        (
            tr::lng_archive_hint_section_1(),
            tr::lng_archive_hint_section_1_info(),
            st::menu_icon_archive,
        ),
        (
            tr::lng_archive_hint_section_2(),
            tr::lng_archive_hint_section_2_info(),
            st::menu_icon_stealth,
        ),
        (
            tr::lng_archive_hint_section_3(),
            tr::lng_archive_hint_section_3_info(),
            st::menu_icon_stories_saved_section,
        ),
    ];
    let text_left = st::settings_button.padding.left.scaled() as f32;
    let three = st::channel_earn_history_three_skip.scaled() as f32;
    for (title, about, icon) in entries {
        let top = ui.cursor().top();
        let place = (text_left, width - text_left - right, Align::LEFT);
        label(ui, &title, &st::channel_earn_semibold_label, place, colors);
        ui.add_space(three);
        let gray = &st::channel_earn_history_recipient_label;
        label(ui, &about, gray, place, colors);
        let size = icon.scaled_size().map_or(Vec2::splat(24.0), |size| {
            Vec2::new(size.width as f32, size.height as f32)
        });
        let at = Pos2::new(
            row.left() + ((text_left - size.x) / 2.0).floor(),
            top + three,
        );
        let place = Rect::from_min_size(at, size);
        paint_style_icon(ui.painter(), place, icon, &ColorsResolver(colors), None);
        ui.add_space(2.0 * skip);
    }
    ui.add_space(3.0 * skip);
    clicked
}

/// A text of the box: its left edge, its width and how it stands.
fn label(
    ui: &mut Ui,
    text: &str,
    style: &FlatLabel,
    (left, width, align): (f32, f32, Align),
    colors: &dyn Colors,
) {
    let color = resolve_color_ref(style.text_fg, colors);
    let font = font_id_from_style(style.style.font);
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.halign = align;
    let galley = ui.painter().layout_job(job);
    let size = Vec2::new(ui.available_width(), galley.size().y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, text));
    let x = match align {
        Align::Center => rect.left() + left + width / 2.0,
        _ => rect.left() + left,
    };
    ui.painter().galley(Pos2::new(x, rect.top()), galley, color);
}

/// "Archived chats will remain in the Archive … Tap to change".
fn about_with_link(
    ui: &mut Ui,
    unarchives: bool,
    left: f32,
    width: f32,
    colors: &dyn Colors,
) -> bool {
    const LINK: &str = "\u{1}";
    let text = if unarchives {
        tr::lng_archive_hint_about_unmuted(LINK)
    } else {
        tr::lng_archive_hint_about(LINK)
    };
    let link = tr::lng_archive_hint_about_link("\u{203A}");
    let (before, after) = text.split_once(LINK).unwrap_or((&text, ""));
    let style = &st::channel_earn_history_recipient_label;
    let font = font_id_from_style(style.style.font);
    let format = |color: Color32| egui::TextFormat::simple(font.clone(), color);
    let gray = resolve_color_ref(style.text_fg, colors);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    job.append(before, 0.0, format(gray));
    job.append(
        link.trim_end(),
        0.0,
        format(colors.color("windowActiveTextFg")),
    );
    job.append(after, 0.0, format(gray));
    let galley = ui.painter().layout_job(job);
    let size = Vec2::new(ui.available_width(), galley.size().y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Link, true, link.trim_end()));
    let at = Pos2::new(rect.left() + left, rect.top());
    let from = before.chars().count();
    let is_link = |place: Pos2| {
        let char = galley.cursor_from_pos(place - at).index;
        (from..from + link.trim_end().chars().count()).contains(&char.into())
    };
    let is_over = response.hover_pos().is_some_and(is_link);
    if is_over {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().galley(at, galley, gray);
    response.clicked() && is_over
}
