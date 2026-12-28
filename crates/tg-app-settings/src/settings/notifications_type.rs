//! The notifications of one kind of chats, with their exceptions and the box of the sounds.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_notifications_type.cpp` and
//! `Telegram/SourceFiles/boxes/ringtones_box.cpp`.

use egui::{Align2, Context, CursorIcon, Pos2, Rect, Role, Sense, Ui, WidgetInfo};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::Colors;
use tg_ui::tg_style::st;

use super::backend::{
    DEFAULT_RINGTONE_MAX_SIZE, NotifyException, NotifyScope, PeerRef, ScopeNotifySettings,
    SettingsBackend, SettingsRead, format_bytes,
};
use super::boxes::{BoxButton, Pressed, SettingsBox, confirm_box};
use super::notifications::{
    NotificationsState, REMOVE_SOUND, SOUND_DEFAULT, SOUND_NONE, UPLOAD_SOUND, scope_sound_choices,
};
use super::people::{
    RowClick, RowMark, empty_line, matches, person_row, search_field, visible_rows,
};
use super::privacy_box::link_row;
use super::strings;
use super::widgets::{
    SETTINGS_LIST_SKIP, SettingsIconKind, settings_divider_text, settings_radio_row, settings_row,
    settings_row_pad_x, settings_section_divider, settings_toggle_row, subsection_title,
};
use super::work::{self, lock_fields};

/// The box over the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NotifyBox {
    /// No box.
    #[default]
    None,
    /// `RingtonesBox` with the sound that is chosen.
    Sounds(String),
    /// Somebody gets an exception; the text of the search.
    AddException(String),
    /// "Are you sure you want to delete all exceptions?"
    ClearExceptions,
}

/// The name of the sound a kind of chats has.
fn sound_name(sound: &str, backend: &dyn SettingsBackend) -> String {
    for (value, label) in scope_sound_choices() {
        if sound.eq_ignore_ascii_case(value) || (value == SOUND_DEFAULT && sound.is_empty()) {
            return label;
        }
    }
    let tones = backend.saved_ringtones();
    let tone = tones.iter().find(|tone| sound_key(tone.id) == sound);
    tone.map_or_else(|| sound.to_owned(), |tone| tone.display_name())
}

/// A sound of the account by its number: a name is a sound of this computer for the server.
fn sound_key(id: i64) -> String {
    format!("Ringtone {id}")
}

/// Draws the page of `scope`.
pub fn render_notifications_type_section(
    ui: &mut Ui,
    scope: NotifyScope,
    state: &mut NotificationsState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    work::settle(state, backend);
    let heading = match scope {
        NotifyScope::PrivateChats => tr::lng_notification_title_private_chats(),
        NotifyScope::Groups => tr::lng_notification_title_groups(),
        NotifyScope::Channels => tr::lng_notification_title_channels(),
    };
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &heading, colors);
    let before = backend.scope_notifications(scope);
    // What the server has not told is not shown, and cannot be changed.
    if let Some(text) = work::missing(backend, SettingsRead::ScopeNotifications(scope)) {
        settings_divider_text(ui, &text, colors);
        return work::take_note(state, backend);
    }
    let mut now = before.clone();
    let enable = tr::lng_notification_enable();
    let icon = Some(SettingsIconKind::Notifications);
    settings_toggle_row(ui, &enable, None, icon, &mut now.enabled, true, colors);
    if now.enabled {
        let mut has_sound = !now.sound.eq_ignore_ascii_case(SOUND_NONE);
        let label = tr::lng_notification_sound();
        let icon = Some(SettingsIconKind::Mic);
        if settings_toggle_row(ui, &label, None, icon, &mut has_sound, true, colors) {
            now.sound = if has_sound { SOUND_DEFAULT } else { SOUND_NONE }.to_owned();
        }
        if has_sound {
            let tone = tr::lng_notification_tone();
            let value = sound_name(&now.sound, backend);
            let icon = Some(SettingsIconKind::Speaker);
            if settings_row(ui, &tone, None, Some(&value), icon, false, false, colors).clicked() {
                state.modal = NotifyBox::Sounds(now.sound.clone());
            }
        }
    }
    let preview = strings::SCOPE_SHOW_PREVIEW;
    let icon = Some(SettingsIconKind::Chat);
    settings_toggle_row(ui, preview, None, icon, &mut now.show_preview, true, colors);
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_section_divider(ui, colors);

    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_notification_exceptions_title(), colors);
    if link_row(ui, &tr::lng_notification_exceptions_add(), colors) {
        state.modal = NotifyBox::AddException(String::new());
    }
    let mut clicked = None;
    let count = now.exceptions.len();
    let remove = tr::lng_notification_exceptions_remove();
    let id = |number: usize| now.exceptions[number].peer.id;
    visible_rows(ui, count, id, |ui, number| {
        let exception = &now.exceptions[number];
        let status = if exception.muted {
            tr::lng_notification_exceptions_muted()
        } else {
            tr::lng_notification_exceptions_unmuted()
        };
        let mark = RowMark::Link(&remove, true);
        if let Some(click) = person_row(ui, &exception.peer, Some(&status), mark, false, colors) {
            clicked = Some((number, click));
        }
    });
    match clicked {
        Some((number, RowClick::Link)) => {
            now.exceptions.remove(number);
        }
        Some((number, RowClick::Row)) => {
            let exception = &mut now.exceptions[number];
            exception.muted = !exception.muted;
        }
        None => {}
    }
    if count > 0 {
        let clear = tr::lng_notification_exceptions_clear();
        ui.add_space(SETTINGS_LIST_SKIP);
        if settings_row(ui, &clear, None, None, None, true, false, colors).clicked() {
            state.modal = NotifyBox::ClearExceptions;
        }
    }
    ui.add_space(16.0);

    let toast = show_box(ui.ctx(), scope, state, &mut now, backend, colors);
    if now != before {
        backend.set_scope_notifications(scope, now);
    }
    toast.or_else(|| work::take_note(state, backend))
}

fn show_box(
    ctx: &Context,
    scope: NotifyScope,
    state: &mut NotificationsState,
    now: &mut ScopeNotifySettings,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    let mut toast = None;
    let mut modal = std::mem::take(&mut state.modal);
    let is_open = match &mut modal {
        NotifyBox::None => false,
        NotifyBox::Sounds(chosen) => {
            let pressed = sounds_box(ctx, state, chosen, backend, colors, &mut toast);
            if pressed == Pressed::Button(0) {
                now.sound.clone_from(chosen);
            }
            pressed == Pressed::Nothing
        }
        NotifyBox::AddException(query) => {
            match exception_box(ctx, scope, query, now, backend, colors) {
                Ok(is_open) => is_open,
                Err(peer) => {
                    now.exceptions.push(NotifyException {
                        peer,
                        muted: now.enabled,
                        sound: SOUND_NONE.to_owned(),
                    });
                    false
                }
            }
        }
        NotifyBox::ClearExceptions => {
            let pressed = confirm_box(
                ctx,
                "notifications_clear",
                "",
                &tr::lng_notification_exceptions_clear_sure(),
                BoxButton::attention(tr::lng_notification_exceptions_clear_button()),
                |_| {},
                colors,
            );
            if pressed == Pressed::Button(0) {
                now.exceptions.clear();
            }
            pressed == Pressed::Nothing
        }
    };
    if is_open {
        state.modal = modal;
    }
    toast
}

/// The chats that can get an exception; `Err` has the one that was clicked.
fn exception_box(
    ctx: &Context,
    scope: NotifyScope,
    query: &mut String,
    now: &ScopeNotifySettings,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) -> Result<bool, PeerRef> {
    let list = backend.contacts();
    let groups: std::collections::HashSet<i64> = if scope == NotifyScope::PrivateChats {
        Default::default()
    } else {
        let all = backend.people_and_groups().into_iter();
        all.filter(|peer| peer.is_group_or_channel)
            .map(|peer| peer.id)
            .collect()
    };
    let fits = |peer: &&PeerRef| match scope {
        NotifyScope::PrivateChats => !peer.is_group_or_channel,
        NotifyScope::Groups => groups.contains(&peer.id),
        NotifyScope::Channels => peer.is_group_or_channel && !groups.contains(&peer.id),
    };
    let has = |id: i64| {
        now.exceptions
            .iter()
            .any(|exception| exception.peer.id == id)
    };
    let mut chosen = None;
    let query = std::cell::RefCell::new(query);
    let title = tr::lng_notification_exceptions_add();
    let pressed = SettingsBox::new("notifications_exception", title)
        .button(BoxButton::new(tr::lng_cancel()))
        .enter_is_for_body()
        .show(
            ctx,
            colors,
            |ui| {
                let id = "notifications_exception_search";
                search_field(ui, id, &mut query.borrow_mut(), colors);
            },
            |ui| {
                let query = query.borrow();
                let shown: Vec<&PeerRef> = list
                    .iter()
                    .filter(fits)
                    .filter(|peer| !has(peer.id) && matches(peer, &query))
                    .collect();
                if shown.is_empty() {
                    empty_line(ui, &tr::lng_bot_no_chats(), colors);
                }
                visible_rows(
                    ui,
                    shown.len(),
                    |n| shown[n].id,
                    |ui, number| {
                        let peer = shown[number];
                        if person_row(ui, peer, None, RowMark::None, false, colors).is_some() {
                            chosen = Some(peer.clone());
                        }
                    },
                );
            },
        );
    chosen.map_or(Ok(pressed == Pressed::Nothing), Err)
}

/// `RingtonesBox`.
fn sounds_box(
    ctx: &Context,
    state: &mut NotificationsState,
    chosen: &mut String,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
    toast: &mut Option<String>,
) -> Pressed {
    let tones = backend.saved_ringtones();
    let loading = work::missing(backend, SettingsRead::Ringtones);
    let uploads = state.work.is_busy(UPLOAD_SOUND);
    let (mut removed, mut wants_file) = (None, false);
    let mut choices: Vec<String> = Vec::new();
    choices.extend(scope_sound_choices().map(|(value, _)| value.to_owned()));
    choices.extend(tones.iter().map(|tone| sound_key(tone.id)));
    let is_it = |value: &String| value.eq_ignore_ascii_case(chosen);
    let mut at = choices.iter().position(is_it).unwrap_or(0);
    let pressed = SettingsBox::new("notifications_sounds", tr::lng_ringtones_box_title())
        .button(BoxButton::new(tr::lng_settings_save()))
        .button(BoxButton::new(tr::lng_cancel()))
        .show(
            ctx,
            colors,
            |_| {},
            |ui| {
                subsection_title(ui, &tr::lng_ringtones_box_cloud_subtitle(), colors);
                for (number, (_, label)) in scope_sound_choices().iter().enumerate() {
                    settings_radio_row(ui, &mut at, number, label, true, colors);
                    ui.add_space(SETTINGS_LIST_SKIP);
                }
                for (number, tone) in tones.iter().enumerate() {
                    let number = number + scope_sound_choices().len();
                    let row =
                        settings_radio_row(ui, &mut at, number, &tone.display_name(), true, colors);
                    let asks = state.work.is_busy((REMOVE_SOUND, tone.id));
                    if delete_link(ui, row.rect, !asks, colors) {
                        removed = Some(tone.id);
                    }
                    ui.add_space(SETTINGS_LIST_SKIP);
                }
                if let Some(text) = loading.filter(|_| tones.is_empty()) {
                    super::boxes::box_text(ui, &text, colors);
                }
                ui.scope(|ui| {
                    lock_fields(ui, uploads);
                    let label = if uploads {
                        tr::lng_contacts_loading()
                    } else {
                        tr::lng_ringtones_box_upload_button()
                    };
                    wants_file = link_row(ui, &label, colors);
                });
                ui.add_space(SETTINGS_LIST_SKIP);
                settings_divider_text(ui, &tr::lng_ringtones_box_about(), colors);
            },
        );
    if let Some(value) = choices.get(at) {
        chosen.clone_from(value);
    }
    if let Some(id) = removed {
        state.remove_sound(id, backend);
        if *chosen == sound_key(id) {
            SOUND_DEFAULT.clone_into(chosen);
        }
    }
    if wants_file && let Some((name, bytes)) = choose_file(toast) {
        state.upload_sound(name, bytes, backend);
    }
    pressed
}

fn delete_link(ui: &Ui, row: Rect, enabled: bool, colors: &dyn Colors) -> bool {
    let text = tr::lng_box_delete();
    let color = if enabled {
        colors.color("attentionButtonFg")
    } else {
        colors.color("windowSubTextFg")
    };
    let font = font_id_from_style(st::normal_font);
    let galley = ui.painter().layout_no_wrap(text.clone(), font, color);
    let right = ui.max_rect().right() - settings_row_pad_x();
    let middle = Pos2::new(right - galley.size().x * 0.5, row.center().y);
    let rect = Align2::CENTER_CENTER.anchor_size(middle, galley.size());
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let id = ui.scope_id().with(("delete_sound", row.top() as i32));
    let response = ui.interact(rect.expand(4.0), id, sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &text));
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().galley(rect.min, galley, color);
    response.clicked()
}

fn choose_file(toast: &mut Option<String>) -> Option<(String, Vec<u8>)> {
    let path = rfd::FileDialog::new()
        .set_title(tr::lng_ringtones_box_upload_choose())
        .add_filter(
            tg_lang::tr::lng_media_type_songs(),
            &["mp3", "ogg", "opus", "wav"],
        )
        .pick_file()?;
    match std::fs::read(&path) {
        Ok(bytes) if bytes.len() > DEFAULT_RINGTONE_MAX_SIZE => {
            let limit = format_bytes(DEFAULT_RINGTONE_MAX_SIZE as i64);
            *toast = Some(tr::lng_ringtones_error_max_size(&limit));
            None
        }
        Ok(bytes) => {
            let name = path.file_name().and_then(|name| name.to_str());
            Some((name.unwrap_or("ringtone.mp3").to_owned(), bytes))
        }
        Err(error) => {
            let text = tg_app_core::user_error::toast_error("notifications", &error.to_string());
            *toast = Some(text);
            None
        }
    }
}
