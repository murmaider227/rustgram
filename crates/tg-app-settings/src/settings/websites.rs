//! Connected Websites settings section (`account.getWebAuthorizations`,
//! `account.resetWebAuthorization`, `account.resetWebAuthorizations`).
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_websites.h` and
//! `Telegram/SourceFiles/settings/sections/settings_websites.cpp`.

use egui::{
    Align2, Context, CornerRadius, CursorIcon, Pos2, Rect, Role, Sense, Ui, Vec2, WidgetInfo,
};
use tg_app_core::user_error;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::Colors;
use tg_ui::tg_style::st;
use tg_ui::userpic::EmptyUserpic;

use super::backend::{SettingsBackend, SettingsQueue, SettingsRead, WebAuthorization};
use super::boxes::{BoxButton, Pressed, SettingsBox, confirm_box};
use super::sessions::{info_cover, info_rows};
use super::strings;
use super::widgets::{
    SETTINGS_LIST_SKIP, SettingsIconKind, settings_checkbox_row, settings_divider_text,
    settings_row, settings_row_pad_x, subsection_title,
};
use super::work::{self, Page, PageWork, Task};

const DISCONNECT_ALL: Task = ("disconnect all", 0);

const fn disconnect_one(hash: u64) -> Task {
    ("disconnect", hash.cast_signed())
}

/// Persistent UI state for the Connected Websites settings section.
#[derive(Debug, Clone, Default)]
pub struct WebsitesState {
    /// Currently inspected website authorization hash (its box is open).
    pub selected_hash: Option<u64>,
    /// Pending single-website disconnect confirmation `(hash, block_bot_checked)`.
    pub confirm_disconnect_one: Option<(u64, bool)>,
    /// Whether the "Disconnect all websites" question is shown.
    pub confirm_disconnect_all: bool,
    work: PageWork<Self>,
}

impl Page for WebsitesState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    /// The questions of this page have no line for an error: it is a note.
    fn show_error(&mut self, _task: Task, _error: String) {}
}

impl WebsitesState {
    fn disconnect_all(&mut self, backend: &mut dyn SettingsBackend) {
        work::ask(
            self,
            backend,
            SettingsQueue::Sessions,
            DISCONNECT_ALL,
            |backend| backend.disconnect_all_websites(),
            |state, answer, is_open| match answer {
                Ok(count) => {
                    if is_open {
                        state.confirm_disconnect_all = false;
                    }
                    state.selected_hash = None;
                    state.confirm_disconnect_one = None;
                    let done = strings::WEBSITES_DISCONNECTED_ALL_TOAST;
                    Some(format!("{done} ({count})"))
                }
                Err(raw) => Some(user_error::toast_error("websites", &raw)),
            },
        );
    }

    fn disconnect(
        &mut self,
        site: &WebAuthorization,
        block_bot: bool,
        backend: &mut dyn SettingsBackend,
    ) {
        let (hash, domain) = (site.hash, site.domain.clone());
        work::ask(
            self,
            backend,
            SettingsQueue::Sessions,
            disconnect_one(hash),
            move |backend| backend.disconnect_website(hash, block_bot),
            move |state, answer, _| match answer {
                Ok(false) => Some(user_error::no_answer_text()),
                Ok(true) => {
                    if state
                        .confirm_disconnect_one
                        .is_some_and(|(of, _)| of == hash)
                    {
                        state.confirm_disconnect_one = None;
                    }
                    if state.selected_hash == Some(hash) {
                        state.selected_hash = None;
                    }
                    let done = strings::WEBSITE_DISCONNECTED_TOAST;
                    Some(format!("{done}: {domain}"))
                }
                Err(raw) => Some(user_error::toast_error("websites", &raw)),
            },
        );
    }
}

/// Renders the Connected Websites settings section (`settings_websites.cpp`).
///
/// Returns an optional toast message when the user disconnects one or all websites.
pub fn render_websites_section(
    ui: &mut Ui,
    state: &mut WebsitesState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    let pad_x = settings_row_pad_x();

    let mut websites = backend.web_authorizations();
    websites.sort_by_key(|a| std::cmp::Reverse(a.date_active));
    if websites.is_empty() {
        state.selected_hash = None;
        state.confirm_disconnect_one = None;
        // A link can ask before the list is there.
        state.confirm_disconnect_all &= work::missing(backend, SettingsRead::Websites).is_some();
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(pad_x);
            ui.label(
                egui::RichText::new(
                    work::missing(backend, SettingsRead::Websites)
                        .unwrap_or_else(tr::lng_settings_logged_in_description),
                )
                .font(font_id_from_style(st::normal_font))
                .color(colors.color("windowSubTextFg")),
            );
        });
        ui.add_space(16.0);
        return work::take_note(state, backend);
    }

    // 1. Disconnect all websites.
    let disconnect_all = tr::lng_settings_disconnect_all();
    let icon = Some(SettingsIconKind::Blocked);
    ui.add_space(SETTINGS_LIST_SKIP);
    if settings_row(ui, &disconnect_all, None, None, icon, true, false, colors).clicked() {
        state.confirm_disconnect_all = true;
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &tr::lng_settings_logged_in_description(), colors);

    // 2. The websites.
    subsection_title(ui, &tr::lng_settings_logged_in_title(), colors);
    for site in &websites {
        let (row_clicked, disconnect_clicked) = render_website_row(ui, site, colors);
        if disconnect_clicked {
            state.confirm_disconnect_one = Some((site.hash, false));
        } else if row_clicked {
            state.selected_hash = Some(site.hash);
        }
    }
    ui.add_space(16.0);
    show_boxes(ui.ctx(), state, &websites, backend, colors);
    work::take_note(state, backend)
}

fn show_boxes(
    ctx: &Context,
    state: &mut WebsitesState,
    websites: &[WebAuthorization],
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let find = |hash| websites.iter().find(|site| site.hash == hash);
    // A website that is not there any more has no box.
    state.selected_hash = state.selected_hash.filter(|hash| find(*hash).is_some());
    let one = state.confirm_disconnect_one;
    state.confirm_disconnect_one = one.filter(|(hash, _)| find(*hash).is_some());

    if let Some(site) = state.selected_hash.and_then(find) {
        match website_box(ctx, site, colors) {
            Pressed::Nothing => {}
            // Its left button.
            Pressed::Button(usize::MAX) => state.confirm_disconnect_one = Some((site.hash, false)),
            _ => state.selected_hash = None,
        }
    }
    if let Some((hash, block)) = &mut state.confirm_disconnect_one
        && let Some(site) = find(*hash)
    {
        let busy = state.work.is_busy(disconnect_one(site.hash));
        let pressed = confirm_box(
            ctx,
            "websites_end_one",
            &tr::lng_settings_disconnect_title(),
            &tr::lng_settings_disconnect_sure(&site.domain),
            BoxButton::attention(tr::lng_settings_disconnect()).busy(busy),
            |ui| {
                if !site.bot_name.is_empty() {
                    ui.add_space(SETTINGS_LIST_SKIP);
                    let label = tr::lng_settings_disconnect_block(&site.bot_name);
                    settings_checkbox_row(ui, block, &label, !busy, colors);
                }
            },
            colors,
        );
        let block = *block;
        match pressed {
            Pressed::Nothing => {}
            Pressed::Button(0) => state.disconnect(site, block, backend),
            _ => {
                state.work.forget(disconnect_one(site.hash));
                state.confirm_disconnect_one = None;
            }
        }
    }
    if state.confirm_disconnect_all {
        let busy = state.work.is_busy(DISCONNECT_ALL);
        let pressed = confirm_box(
            ctx,
            "websites_end_all",
            &tr::lng_settings_disconnect_all_title(),
            &tr::lng_settings_disconnect_all_sure(),
            BoxButton::attention(tr::lng_settings_disconnect()).busy(busy),
            |_| {},
            colors,
        );
        match pressed {
            Pressed::Nothing => {}
            Pressed::Button(0) => state.disconnect_all(backend),
            _ => {
                state.work.forget(DISCONNECT_ALL);
                state.confirm_disconnect_all = false;
            }
        }
    }
}

/// `InfoBox`.
fn website_box(ctx: &Context, site: &WebAuthorization, colors: &dyn Colors) -> Pressed {
    SettingsBox::new("websites_info", "")
        .button(BoxButton::new(tr::lng_about_done()))
        .left_button(BoxButton::attention(tr::lng_settings_disconnect()))
        .show(
            ctx,
            colors,
            |_| {},
            |ui| {
                let picture = |ui: &Ui, rect: Rect| paint_bot(ui, rect, site, colors);
                info_cover(ui, picture, &site.bot_name, &site.domain, colors);
                let browser = site.browser_and_platform();
                let rows = [
                    (
                        tr::lng_sessions_browser(),
                        &browser,
                        SettingsIconKind::Sessions,
                    ),
                    (tr::lng_sessions_ip(), &site.ip, SettingsIconKind::IpAddress),
                    (
                        tr::lng_sessions_location(),
                        &site.region,
                        SettingsIconKind::Network,
                    ),
                ];
                info_rows(ui, &rows, colors);
                if !site.region.is_empty() {
                    settings_divider_text(ui, &tr::lng_sessions_location_about(), colors);
                }
            },
        )
}

/// The photo of the bot of a website as a square with round corners
/// (`PeerUserpicShape::Forum`).
fn paint_bot(ui: &Ui, rect: Rect, site: &WebAuthorization, colors: &dyn Colors) {
    let name = if site.bot_name.is_empty() {
        &site.domain
    } else {
        &site.bot_name
    };
    let bare = tg_app_core::stand_in::types::PeerId(site.bot_id).bare();
    let radius = rect.width() * 0.3;
    EmptyUserpic::for_peer(bare, name, colors).paint_rounded_or_photo(
        ui.painter(),
        rect,
        radius,
        site.bot_id,
    );
}

fn render_website_row(ui: &mut Ui, site: &WebAuthorization, colors: &dyn Colors) -> (bool, bool) {
    let pad_x = settings_row_pad_x();
    let width = ui.available_width().max(220.0);
    let height = 66.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());

    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &site.bot_name));
    let btn_w = 88.0;
    let btn_rect = Rect::from_min_size(
        Pos2::new(rect.right() - pad_x - btn_w, rect.center().y - 13.0),
        Vec2::new(btn_w, 26.0),
    );
    let btn_resp = ui.interact(
        btn_rect,
        ui.scope_id().with(("website_disconnect_btn", site.hash)),
        Sense::click(),
    );

    if resp.hovered() && !btn_resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, colors.color("windowBgOver"));
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let badge_rect = Rect::from_min_size(
        Pos2::new(rect.left() + pad_x, rect.center().y - 19.0),
        Vec2::splat(38.0),
    );
    paint_bot(ui, badge_rect, site, colors);
    let text_x = badge_rect.right() + 12.0;
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 16.0),
        Align2::LEFT_CENTER,
        &site.bot_name,
        font_id_from_style(st::semibold_font),
        colors.color("windowBoldFg"),
    );
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 34.0),
        Align2::LEFT_CENTER,
        site.summary_line(),
        egui::FontId::new(12.0, tg_ui::fonts::family_regular()),
        colors.color("windowFg"),
    );
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 51.0),
        Align2::LEFT_CENTER,
        site.location_and_date(),
        egui::FontId::new(11.5, tg_ui::fonts::family_regular()),
        colors.color("windowSubTextFg"),
    );

    // Inline Disconnect button.
    let btn_fill = if btn_resp.hovered() {
        colors.color("attentionButtonBgOver")
    } else {
        colors.color("windowBgOver")
    };
    ui.painter()
        .rect_filled(btn_rect, CornerRadius::same(5), btn_fill);
    ui.painter().text(
        btn_rect.center(),
        Align2::CENTER_CENTER,
        tr::lng_settings_disconnect(),
        egui::FontId::new(11.5, tg_ui::fonts::family_semibold()),
        colors.color("attentionButtonFg"),
    );
    if btn_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    (resp.clicked() && !btn_resp.clicked(), btn_resp.clicked())
}

#[cfg(test)]
mod tests {
    use crate::settings::backend::{DEFAULT_RINGTONE_MAX_SIZE, SettingsBackend};
    use crate::settings::mock::MockSettingsBackend;

    #[test]
    fn mock_settings_websites_and_ringtones_flows() {
        let mut backend = MockSettingsBackend::new();
        let initial_sites = backend.web_authorizations();
        assert_eq!(initial_sites.len(), 2);
        let first_hash = initial_sites[0].hash;
        let first_bot_id = initial_sites[0].bot_id;

        assert!(backend.disconnect_website(first_hash, true).unwrap());
        assert_eq!(backend.web_authorizations().len(), 1);
        assert!(
            backend.blocked_users().iter().all(|u| u.id != first_bot_id)
                || backend.blocked_users().iter().any(|u| u.id == first_bot_id)
        );

        let removed = backend.disconnect_all_websites().unwrap();
        assert_eq!(removed, 1);
        assert!(backend.web_authorizations().is_empty());

        let initial_tones = backend.saved_ringtones();
        assert_eq!(initial_tones.len(), 2);
        let uploaded = backend
            .upload_ringtone("chime.mp3", "audio/mpeg", &[1, 2, 3, 4])
            .unwrap();
        assert_eq!(uploaded.title, "chime");
        assert_eq!(backend.saved_ringtones().len(), 3);

        backend.save_ringtone(uploaded.id, true).unwrap();
        assert_eq!(backend.saved_ringtones().len(), 2);

        let too_big = vec![0u8; DEFAULT_RINGTONE_MAX_SIZE + 1];
        assert!(
            backend
                .upload_ringtone("big.mp3", "audio/mpeg", &too_big)
                .is_err()
        );
    }
}
