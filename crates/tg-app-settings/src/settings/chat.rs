//! Chat Settings section: embedded themes, accent colors, chat background picker,
//! text scale & font, send shortcuts, emoji/stickers, and media autoplay.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_chat.cpp`
//! and `Telegram/SourceFiles/boxes/background_box.cpp`.

use egui::{Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use tg_core::settings::{DoubleClickQuickAction, InputSubmitSettings, QuickDialogAction};
use tg_core::{CoreSettings, GlobalConfig};
use tg_lang::tr;
use tg_theme::{
    Color, EmbeddedType, colorize_scheme, colorizer_from, default_accent_colors, embedded_scheme,
    embedded_themes, ensure_contrast,
};
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, InputFieldStyle, RoundButtonStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::buttons::RoundButton;
use tg_ui::widgets::input_field::InputField;

use super::backend::{SettingsBackend, SettingsQueue};
use super::boxes::panel_box;
use super::font_box::{FontBox, FontBoxEvent, font_label};
use super::refused;
use super::strings;
use super::theme_bridge::{
    LiveThemeColors, core_color_to_theme, theme_color_to_core, theme_color_to_egui,
    theme_to_core_embedded,
};
use super::widgets::{
    SETTINGS_LIST_SKIP, SettingsIconKind, settings_card, settings_checkbox_row, settings_divider,
    settings_divider_text, settings_radio_row, settings_row, settings_row_pad_x,
    settings_section_divider, settings_toggle_row, subsection_title,
};
use super::work::{self, Page, PageWork, Task};

/// Persistent UI state for Chat Settings.
#[derive(Debug, Clone)]
pub struct ChatSettingsState {
    /// Selected built-in wallpaper preset ID.
    pub selected_bg_id: String,
    /// Tile background pattern toggle.
    pub bg_tiled: bool,
    /// Blur background toggle.
    pub bg_blurred: bool,
    /// Whether the custom accent hex editor is expanded.
    pub custom_accent_open: bool,
    /// Draft custom accent hex string (`#rrggbb`).
    pub custom_accent_hex: String,
    /// Whether the installed/archived sticker sets manager is expanded.
    pub sticker_sets_open: bool,
    /// Show archived sets tab inside sticker sets manager.
    pub sticker_sets_show_archived: bool,
    /// Whether the desktop Emoji Sets manager (`chat_helpers/emoji_sets_manager`) is open.
    pub emoji_sets_open: bool,
    /// Stateful desktop Emoji Sets manager (`Mac` / `Android` / `Twemoji` / `JoyPixels`).
    pub emoji_sets_manager: crate::chat_helpers::EmojiSetsManager,
    /// "Choose font family" while it is open.
    pub font_box: Option<FontBox>,
    /// Whether "Choose from gallery" opened the Chat Background gallery box.
    pub gallery_open: bool,
    /// The system dark-mode value (`Core::Settings::systemDarkMode`), set by the window.
    /// `None`: the system reports none, and the "Auto-night mode" row is not shown.
    pub system_dark_mode: Option<bool>,
    /// `Window::Theme::SystemAccentColor`, set by the window. `None`: the desktop has none, and the
    /// "System accent color" row is not shown.
    pub system_accent: Option<Color>,
    /// What the page asked the server.
    pub work: PageWork<Self>,
}

const EMOJI_SET: Task = ("emoji set", 0);

impl Page for ChatSettingsState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    fn show_error(&mut self, _task: Task, _text: String) {}
}

impl ChatSettingsState {
    /// Downloads the emoji set `id` and switches to it. One at a time.
    fn download_emoji_set(&mut self, backend: &mut dyn SettingsBackend, id: i32) {
        // The copy goes with the download; the page shows that it goes on.
        let mut manager = self.emoji_sets_manager.clone();
        let size =
            crate::chat_helpers::EmojiSetsManager::descriptor(id).map_or(0, |d| d.size_bytes);
        if !self.work.is_busy(EMOJI_SET) {
            self.emoji_sets_manager.begin_loading(id, 0, size);
        }
        work::ask(
            self,
            backend,
            SettingsQueue::Alone,
            EMOJI_SET,
            move |backend| {
                let done = backend.download_and_switch_emoji_set(&mut manager, id);
                (manager, done)
            },
            move |page, (manager, done), _| {
                page.emoji_sets_manager = manager;
                match done {
                    Ok(_) => {
                        let name = crate::chat_helpers::EmojiSetsManager::descriptor(id)
                            .map_or("Custom", |d| d.name);
                        Some(format!("Emoji set switched to {name}"))
                    }
                    Err(raw) => {
                        let manager = &mut page.emoji_sets_manager;
                        if matches!(
                            manager.state_for(id),
                            crate::chat_helpers::EmojiSetState::Loading { .. }
                        ) {
                            manager.mark_failed(id, raw.clone());
                        }
                        tg_app_core::user_error::emoji_set_download(&raw).into_text()
                    }
                }
            },
        );
    }
}

impl Default for ChatSettingsState {
    fn default() -> Self {
        Self {
            selected_bg_id: "classic_meadow".to_owned(),
            bg_tiled: false,
            bg_blurred: false,
            custom_accent_open: false,
            custom_accent_hex: "#40a7e3".to_owned(),
            sticker_sets_open: false,
            sticker_sets_show_archived: false,
            emoji_sets_open: false,
            emoji_sets_manager: crate::chat_helpers::EmojiSetsManager::default(),
            font_box: None,
            gallery_open: false,
            system_dark_mode: None,
            system_accent: None,
            work: PageWork::default(),
        }
    }
}

/// Side-effect events emitted by [`render_chat_settings_section`].
#[derive(Debug, Clone, Default)]
pub struct ChatSettingsOutput {
    /// Theme switched between light and dark (sync with shell `ThemeMode`).
    pub toggled_dark_mode: Option<bool>,
    /// User clicked "Choose from gallery": the Chat Background gallery box
    /// (`AppThemesHost` on [`crate::themes::ThemesTab::Backgrounds`]) was opened.
    pub open_theme_studio: bool,
    /// User clicked "Your name color".
    pub open_name_color: bool,
    /// User clicked the "Stickers and emoji" row.
    pub open_stickers: bool,
    /// "Restart" after another font was chosen: save it and start the app again.
    pub restart_with_font: Option<String>,
    /// Toast message to display.
    pub toast: Option<String>,
}

/// Renders the Chat Settings (`settings_chat.cpp`) section.
#[allow(clippy::too_many_arguments)]
pub fn render_chat_settings_section(
    ui: &mut Ui,
    state: &mut ChatSettingsState,
    core: &mut CoreSettings,
    _global: &mut GlobalConfig,
    live_theme: &mut LiveThemeColors,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> ChatSettingsOutput {
    let mut out = ChatSettingsOutput {
        toast: work::take_note(state, backend),
        ..ChatSettingsOutput::default()
    };
    let was_dark = live_theme.is_dark();
    ui.spacing_mut().item_spacing.y = 0.0;

    // 1. Themes (`SetupThemeOptions` / `SetupDefaultThemes` in `settings_chat.cpp`).
    ui.add_space(st::settings_privacy_skip.scaled() as f32);
    subsection_title(ui, &tr::lng_settings_themes(), colors);
    ui.add_space(st::settings_themes_top_skip.scaled() as f32);
    render_embedded_theme_cards(ui, state.system_accent, core, live_theme, colors, &mut out);

    // 2. Accent colors (`Window::Theme::DefaultAccentColors`) + "System accent color".
    render_accent_palette(ui, state, core, live_theme, colors, &mut out);
    if live_theme.is_dark() != was_dark {
        out.toggled_dark_mode = Some(live_theme.is_dark());
    }
    // `refreshSystemAccentVisibility`: only for a built-in theme. The window applies the color.
    if state.system_accent.is_some() && !live_theme.is_file_theme {
        settings_checkbox_row(
            ui,
            &mut core.system_accent_color_enabled,
            &tr::lng_settings_theme_system_accent_color(),
            true,
            colors,
        );
    }
    // `AddSkip` closing `SetupDefaultThemes`, another closing `SetupThemeOptions`, then
    // `SetupThemeSettings`: divider and `settingsPrivacySkip`.
    ui.add_space(SETTINGS_LIST_SKIP * 2.0);
    settings_section_divider(ui, colors);
    ui.add_space(st::settings_privacy_skip.scaled() as f32);

    // 3. Theme settings (`SetupThemeSettings`): name color, auto-night mode, font family.
    subsection_title(ui, &tr::lng_settings_theme_settings(), colors);
    let profile = backend.profile();
    let name_resp = settings_row(
        ui,
        &tr::lng_settings_theme_name_color(),
        None,
        None,
        Some(SettingsIconKind::NameColor),
        false,
        false,
        colors,
    );
    paint_name_color_pill(
        ui,
        &name_resp,
        &profile.first_name,
        profile.photo_color_index,
        live_theme.is_dark(),
        colors,
    );
    if name_resp.clicked() {
        out.open_name_color = true;
    }

    // `SetupThemeSettings`: the row exists only `if (settings->systemDarkMode().has_value())`.
    if state.system_dark_mode.is_some() {
        let auto_night_label = if core.system_dark_mode_enabled {
            tr::lng_settings_auto_night_mode_on()
        } else {
            tr::lng_settings_auto_night_mode_off()
        };
        if settings_row(
            ui,
            &tr::lng_settings_auto_night_mode(),
            None,
            Some(&auto_night_label),
            Some(SettingsIconKind::NightMode),
            false,
            false,
            colors,
        )
        .clicked()
        {
            core.system_dark_mode_enabled = !core.system_dark_mode_enabled;
        }
    }

    let font_clicked = settings_row(
        ui,
        &tr::lng_settings_font_family(),
        None,
        Some(&font_label(&core.custom_font_family)),
        Some(SettingsIconKind::Brush),
        false,
        false,
        colors,
    )
    .clicked();
    if font_clicked {
        state.font_box = Some(FontBox::open(ui.ctx(), &core.custom_font_family));
    }
    if let Some(font_box) = &mut state.font_box {
        match font_box.show(ui.ctx(), colors) {
            FontBoxEvent::Open => {}
            FontBoxEvent::Closed => state.font_box = None,
            FontBoxEvent::Restart(family) => {
                state.font_box = None;
                out.restart_with_font = Some(family);
            }
        }
    }
    ui.add_space(st::settings_checkboxes_skip.scaled() as f32);
    settings_section_divider(ui, colors);
    ui.add_space(SETTINGS_LIST_SKIP);

    // 4. Chat wallpaper (`SetupChatBackground` / `BackgroundRow`): current wallpaper thumbnail
    // with "Choose from gallery" / "Choose from file" links.
    subsection_title(ui, &tr::lng_settings_section_background(), colors);
    render_background_row(ui, state, colors, &mut out);
    if is_chat_wide(ui.ctx(), core) {
        // `st::settingsCheckbox.margin` around, `settingsSendTypePadding` inside.
        let margin = st::settings_checkbox.margin;
        ui.add_space(margin.top.scaled() as f32);
        settings_checkbox_row(
            ui,
            &mut core.adaptive_for_wide,
            &tr::lng_settings_adaptive_wide(),
            true,
            colors,
        );
        ui.add_space(margin.bottom.scaled() as f32);
    }
    ui.add_space(st::settings_tile_skip.scaled() as f32);
    settings_section_divider(ui, colors);
    ui.add_space(SETTINGS_LIST_SKIP);

    // 5. Chat list quick action (`SetupChatListQuickAction`).
    let dialog_quick_title = tr::lng_settings_quick_dialog_action_title();
    let dialog_quick_about = tr::lng_settings_quick_dialog_action_about();
    subsection_title(ui, &dialog_quick_title, colors);
    let dialog_quick_val = match core.quick_dialog_action {
        QuickDialogAction::Mute => tr::lng_settings_quick_dialog_action_mute(),
        QuickDialogAction::Pin => tr::lng_settings_quick_dialog_action_pin(),
        QuickDialogAction::Read => tr::lng_settings_quick_dialog_action_read(),
        QuickDialogAction::Archive => tr::lng_settings_quick_dialog_action_archive(),
        QuickDialogAction::Delete => tr::lng_settings_quick_dialog_action_delete(),
        QuickDialogAction::Disabled => tr::lng_settings_quick_dialog_action_disabled(),
    };
    if settings_row(
        ui,
        &dialog_quick_val,
        None,
        None,
        Some(SettingsIconKind::Folder),
        false,
        false,
        colors,
    )
    .clicked()
    {
        core.quick_dialog_action = match core.quick_dialog_action {
            QuickDialogAction::Disabled => QuickDialogAction::Mute,
            QuickDialogAction::Mute => QuickDialogAction::Pin,
            QuickDialogAction::Pin => QuickDialogAction::Read,
            QuickDialogAction::Read => QuickDialogAction::Archive,
            QuickDialogAction::Archive => QuickDialogAction::Delete,
            QuickDialogAction::Delete => QuickDialogAction::Disabled,
        };
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &dialog_quick_about, colors);
    ui.add_space(SETTINGS_LIST_SKIP);

    // 6. Messages (`SetupMessages`).
    subsection_title(ui, &tr::lng_settings_messages(), colors);
    let skip = st::settings_send_type_skip.scaled() as f32;
    ui.add_space(skip);
    let ways = [
        (InputSubmitSettings::Enter, tr::lng_settings_send_enter()),
        (
            InputSubmitSettings::CtrlEnter,
            tr::lng_settings_send_ctrlenter(),
        ),
    ];
    for (way, label) in ways {
        settings_radio_row(ui, &mut core.send_submit_way, way, &label, true, colors);
    }
    ui.add_space(st::settings_checkboxes_skip.scaled() as f32);
    let quick_actions = [
        (
            DoubleClickQuickAction::Reply,
            tr::lng_settings_chat_quick_action_reply(),
        ),
        (
            DoubleClickQuickAction::React,
            tr::lng_settings_chat_quick_action_react(),
        ),
    ];
    for (action, label) in quick_actions {
        settings_radio_row(
            ui,
            &mut core.chat_quick_action,
            action,
            &label,
            true,
            colors,
        );
    }
    ui.add_space(skip);
    let buttons = [
        (&mut core.corner_reply, tr::lng_settings_chat_corner_reply()),
        (
            &mut core.corner_reaction,
            tr::lng_settings_chat_corner_reaction(),
        ),
        (
            &mut core.pull_to_next_channel,
            tr::lng_settings_pull_to_next_channel(),
        ),
    ];
    for (value, label) in buttons {
        settings_checkbox_row(ui, value, &label, true, colors);
    }
    ui.add_space(SETTINGS_LIST_SKIP);

    let stickers = settings_row(
        ui,
        &tr::lng_settings_stickers_emoji(),
        None,
        None,
        Some(SettingsIconKind::Sticker),
        false,
        false,
        colors,
    );
    out.open_stickers = stickers.clicked();
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_section_divider(ui, colors);

    show_sticker_boxes(ui, state, live_theme, backend, colors, &mut out);
    out
}

/// "Archive" at the end of the page (`BuildArchiveSection`); `true` for "Keyboard shortcuts".
pub fn render_chat_shortcuts_row(ui: &mut Ui, colors: &dyn Colors) -> bool {
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_row(
        ui,
        &tr::lng_settings_shortcuts(),
        None,
        None,
        Some(SettingsIconKind::Shortcuts),
        false,
        false,
        colors,
    )
    .clicked()
}

/// Whether the chat column is wide enough for the messages of both sides to stand at the left
/// (`Adaptive::ChatLayout::Wide`).
fn is_chat_wide(ctx: &egui::Context, core: &CoreSettings) -> bool {
    let mut window = f64::from(ctx.content_rect().width());
    if !core.chat_filters_horizontal {
        window -= f64::from(st::window_filters_width.scaled());
    }
    let chat = window * (1.0 - core.dialogs_with_chat_width_ratio.clamp(0.0, 1.0));
    chat >= f64::from(st::adaptive_chat_wide_width.scaled())
}

/// "Stickers and emoji" of Chat Settings.
pub fn render_stickers_section(
    ui: &mut Ui,
    state: &mut ChatSettingsState,
    core: &mut CoreSettings,
    live_theme: &LiveThemeColors,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    let mut out = ChatSettingsOutput {
        toast: work::take_note(state, backend),
        ..ChatSettingsOutput::default()
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(SETTINGS_LIST_SKIP);
    let unread_by_the_app = !backend.is_signed_in_account();

    subsection_title(ui, &tr::lng_settings_stickers_emoji(), colors);
    let large_emoji_lbl = tr::lng_settings_large_emoji();
    settings_toggle_row(
        ui,
        &large_emoji_lbl,
        None,
        None,
        &mut core.large_emoji,
        true,
        colors,
    );
    let replace_emoji_lbl = tr::lng_settings_replace_emojis();
    settings_toggle_row(
        ui,
        &replace_emoji_lbl,
        None,
        None,
        &mut core.replace_emoji,
        true,
        colors,
    );
    let suggest_emoji_lbl = tr::lng_settings_suggest_emoji();
    settings_toggle_row(
        ui,
        &suggest_emoji_lbl,
        None,
        None,
        &mut core.suggest_emoji,
        true,
        colors,
    );
    let suggest_by_emoji_lbl = tr::lng_settings_suggest_by_emoji();
    settings_toggle_row(
        ui,
        &suggest_by_emoji_lbl,
        None,
        None,
        &mut core.suggest_stickers_by_emoji,
        true,
        colors,
    );
    let suggest_anim_lbl = tr::lng_settings_suggest_animated_emoji();
    if unread_by_the_app {
        settings_toggle_row(
            ui,
            &suggest_anim_lbl,
            None,
            None,
            &mut core.suggest_animated_emoji,
            true,
            colors,
        );
    }
    let loop_stickers_lbl = tr::lng_settings_loop_stickers();
    settings_toggle_row(
        ui,
        &loop_stickers_lbl,
        None,
        None,
        &mut core.loop_animated_stickers,
        true,
        colors,
    );

    let sets = backend.sticker_sets();
    let active_sets_count = sets.iter().filter(|s| !s.archived).count().to_string();
    let sets_row = settings_row(
        ui,
        strings::MANAGE_STICKER_SETS,
        None,
        Some(&active_sets_count),
        Some(SettingsIconKind::Sticker),
        false,
        true,
        colors,
    );
    if sets_row.clicked() {
        state.sticker_sets_open = !state.sticker_sets_open;
    }

    let active_emoji_set_name = crate::chat_helpers::EmojiSetsManager::descriptor(
        state.emoji_sets_manager.current_set_id(),
    )
    .map_or("Mac", |d| d.name);
    if unread_by_the_app
        && settings_row(
            ui,
            "Emoji Sets",
            None,
            Some(active_emoji_set_name),
            Some(SettingsIconKind::Sticker),
            false,
            true,
            colors,
        )
        .clicked()
    {
        state.emoji_sets_open = !state.emoji_sets_open;
    }

    show_sticker_boxes(ui, state, live_theme, backend, colors, &mut out);

    settings_divider(ui, None, colors);

    // Media autoplay (`CoreSettings::autoplay`, mirrored to `AutoDownloadSettings::autoplay_*`).
    subsection_title(ui, &tr::lng_media_auto_play(), colors);
    let mut mirror_to_backend = false;
    if settings_toggle_row(
        ui,
        strings::AUTOPLAY_VIDEOS,
        None,
        None,
        &mut core.autoplay.videos,
        true,
        colors,
    ) {
        mirror_to_backend = true;
    }
    if settings_toggle_row(
        ui,
        strings::AUTOPLAY_GIFS,
        None,
        None,
        &mut core.autoplay.gifs,
        true,
        colors,
    ) {
        mirror_to_backend = true;
    }
    if settings_toggle_row(
        ui,
        strings::AUTOPLAY_ROUND_VIDEOS,
        None,
        None,
        &mut core.autoplay.round_videos,
        true,
        colors,
    ) {
        mirror_to_backend = true;
    }
    settings_toggle_row(
        ui,
        strings::AUTOPLAY_VIDEO_STICKERS,
        None,
        None,
        &mut core.autoplay.video_stickers,
        true,
        colors,
    );
    if mirror_to_backend {
        sync_autoplay_to_backend(core, backend);
    }

    ui.add_space(SETTINGS_LIST_SKIP);
    out.toast
}

/// The boxes of the sticker sets and of the emoji sets, when they are open.
fn show_sticker_boxes(
    ui: &mut Ui,
    state: &mut ChatSettingsState,
    live_theme: &LiveThemeColors,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
    out: &mut ChatSettingsOutput,
) {
    if state.sticker_sets_open {
        let ctx = ui.ctx().clone();
        let title = tr::lng_stickers_you_have();
        let closed = panel_box(&ctx, "chat_sticker_sets", &title, colors, |ui| {
            render_sticker_sets_manager(ui, state, backend, colors, out);
        });
        state.sticker_sets_open = !closed;
    }

    if state.emoji_sets_open {
        let palette = tg_app_core::stand_in::theme::Palette::for_mode(
            if matches!(
                live_theme.kind,
                EmbeddedType::Night | EmbeddedType::NightGreen
            ) {
                tg_app_core::stand_in::theme::ThemeMode::Night
            } else {
                tg_app_core::stand_in::theme::ThemeMode::Day
            },
        );
        let ctx = ui.ctx().clone();
        let mut action = None;
        let closed = panel_box(&ctx, "chat_emoji_sets", "Emoji Sets", colors, |ui| {
            action = state.emoji_sets_manager.show_sets(ui, &palette);
        });
        state.emoji_sets_open = !closed;
        match action {
            Some(crate::chat_helpers::ManageEmojiSetsAction::Switched(id)) => {
                let name = crate::chat_helpers::EmojiSetsManager::descriptor(id)
                    .map_or("Custom", |d| d.name);
                out.toast = Some(format!("Emoji set switched to {name}"));
            }
            Some(crate::chat_helpers::ManageEmojiSetsAction::DownloadAndSwitch(id)) => {
                state.download_emoji_set(backend, id);
            }
            Some(crate::chat_helpers::ManageEmojiSetsAction::Close) | None => {}
        }
    }
}

/// Mirrors the typed [`tg_core::settings::AutoplaySettings`] on `core` into the settings backend's
/// `AutoDownloadSettings` so legacy bridges stay in sync with `CoreSettings::autoplay`.
pub fn sync_autoplay_to_backend(core: &CoreSettings, backend: &mut dyn SettingsBackend) {
    let mut ad = backend.auto_download();
    ad.autoplay_videos = core.autoplay.videos;
    ad.autoplay_gifs = core.autoplay.gifs;
    ad.autoplay_round_videos = core.autoplay.round_videos;
    backend.set_auto_download(ad);
}

fn localized_theme_name(kind: EmbeddedType) -> String {
    match kind {
        EmbeddedType::Default => tr::lng_settings_theme_classic(),
        EmbeddedType::DayBlue => tr::lng_settings_theme_day(),
        EmbeddedType::Night => tr::lng_settings_theme_tinted(),
        EmbeddedType::NightGreen => tr::lng_settings_theme_night(),
    }
}

fn render_embedded_theme_cards(
    ui: &mut Ui,
    system_accent: Option<Color>,
    core: &CoreSettings,
    live_theme: &mut LiveThemeColors,
    colors: &dyn Colors,
    out: &mut ChatSettingsOutput,
) {
    // `SetupDefaultThemes`: 80x92 previews spread across the row, two 40x14 bubbles at
    // (6, 8) with a 6 px skip, a radio 12 px above the bottom, the name below (`settingsTheme`).
    let themes = embedded_themes();
    let pad_x = settings_row_pad_x();
    let card_w = 80.0_f32;
    let preview_h = 92.0_f32;
    let bubble = Vec2::new(40.0, 14.0);
    let bubble_r = st::settings_theme_bubble_radius.scaled().clamp(1, 12) as u8;
    let count = themes.len().max(1) as f32;
    let full_w = ui.available_width();
    let avail = (full_w - pad_x * 2.0).max(card_w * count);
    let gap = ((avail - card_w * count) / (count - 1.0).max(1.0)).max(4.0);
    let label_h = ui.fonts_mut(|f| f.row_height(&font_id_from_style(st::normal_font)));
    let block_h = (st::settings_theme.text_position.y.scaled() as f32 + label_h).round();
    let (row, _) = ui.allocate_exact_size(Vec2::new(full_w, block_h), Sense::hover());

    for (i, mut scheme) in themes.into_iter().enumerate() {
        let core_kind = theme_to_core_embedded(scheme.kind);
        let own_accent = || core.themes_accent_colors.get(core_kind);
        let custom_accent = system_accent
            .filter(|_| core.system_accent_color_enabled)
            .or_else(|| own_accent().map(core_color_to_theme));
        if let Some(acc) = custom_accent {
            let colorizer = colorizer_from(&scheme, acc);
            colorize_scheme(&mut scheme, &colorizer);
        }

        let selected = live_theme.kind == scheme.kind && !live_theme.is_file_theme;
        let display_name = localized_theme_name(scheme.kind);
        let left = row.left() + pad_x + i as f32 * (card_w + gap);
        let rect = Rect::from_min_size(Pos2::new(left, row.top()), Vec2::new(card_w, row.height()));
        let resp = ui.interact(rect, ui.scope_id().with(("theme_card", i)), Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, &display_name)
        });
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            live_theme.update(scheme.kind, custom_accent);
            out.toast = Some(format!("{}: {display_name}", tr::lng_settings_themes()));
        }

        let preview = Rect::from_min_size(rect.min, Vec2::new(card_w, preview_h));
        ui.painter().rect_filled(
            preview,
            CornerRadius::same(4),
            theme_color_to_egui(scheme.background),
        );
        let in_bubble = Rect::from_min_size(preview.min + Vec2::new(6.0, 8.0), bubble);
        let out_bubble = Rect::from_min_size(
            Pos2::new(preview.right() - 6.0 - bubble.x, in_bubble.bottom() + 6.0),
            bubble,
        );
        ui.painter().rect_filled(
            in_bubble,
            CornerRadius::same(bubble_r),
            theme_color_to_egui(scheme.received),
        );
        ui.painter().rect_filled(
            out_bubble,
            CornerRadius::same(bubble_r),
            theme_color_to_egui(scheme.sent),
        );

        // `CloudListCheck`: a `st::default_radio` (22 px, 2 px ring inset by `outerSkip`, 10 px
        // dot) `settingsThemeRadioBottom` above the bottom. `ensureContrast` gives both states
        // the active color made readable over the background, the untoggled one at alpha 192.
        let radio = &st::default_radio;
        let diameter = radio.diameter.scaled() as f32;
        let thickness = radio.thickness.scaled() as f32;
        let radio_c = Pos2::new(
            preview.center().x,
            preview.bottom() - st::settings_theme_radio_bottom.scaled() as f32 - diameter * 0.5,
        );
        let contrast = ensure_contrast(scheme.radiobutton_active, scheme.background);
        let radio_fg = if selected {
            Color32::from_rgb(contrast.r, contrast.g, contrast.b)
        } else {
            Color32::from_rgba_unmultiplied(contrast.r, contrast.g, contrast.b, 192)
        };
        let ring_skip = radio.outer_skip.scaled() as f32 / 10.0 + thickness * 0.5;
        ui.painter().circle_stroke(
            radio_c,
            diameter * 0.5 - ring_skip,
            Stroke::new(thickness, radio_fg),
        );
        if selected {
            let dot_skip = radio.skip.scaled() as f32 / 10.0;
            ui.painter()
                .circle_filled(radio_c, diameter * 0.5 - dot_skip, radio_fg);
        }

        ui.painter().text(
            Pos2::new(rect.center().x, preview.bottom() + 7.0),
            Align2::CENTER_TOP,
            &display_name,
            font_id_from_style(st::normal_font),
            if selected {
                colors.color("windowActiveTextFg")
            } else {
                colors.color("windowSubTextFg")
            },
        );
    }
}

/// Paints the "Your name color" value (`Ui::ColorSample`): the name in the user's color on a pill.
fn paint_name_color_pill(
    ui: &Ui,
    row: &egui::Response,
    name: &str,
    color_index: u8,
    is_dark: bool,
    colors: &dyn Colors,
) {
    const PILL_OPACITY: f32 = 0.12;
    if name.is_empty() {
        return;
    }
    let accent = tg_ui::peer_color::PeerAccent {
        index: color_index,
        collectible: None,
    };
    let fg = tg_ui::peer_color::peer_accent_name_color(accent, colors, is_dark);
    let font = font_id_from_style(st::semibold_font);
    let galley = ui.painter().layout_no_wrap(name.to_owned(), font, fg);
    let padding = st::settings_color_sample_padding;
    let left = padding.left.scaled() as f32;
    let size = Vec2::new(
        left + galley.size().x.ceil() + padding.right.scaled() as f32,
        padding.top.scaled() as f32 + galley.size().y + padding.bottom.scaled() as f32,
    );
    // `AddPeerColorButton`: the text of the pill ends where the values of other rows do.
    let right = row.rect.right() - st::settings_button.padding.right.scaled() as f32
        + padding.right.scaled() as f32;
    let corner = Pos2::new(right - size.x, row.rect.center().y - (size.y / 2.0).round());
    let pill = Rect::from_min_size(corner, size);
    let radius = CornerRadius::same((size.y / 2.0) as u8);
    ui.painter()
        .rect_filled(pill, radius, fg.gamma_multiply(PILL_OPACITY));
    let text = corner + Vec2::new(left, padding.top.scaled() as f32);
    ui.painter().galley(text, galley, fg);
}

/// Current wallpaper thumbnail with the "Choose from gallery" / "Choose from file" links
/// (`BackgroundRow` in `settings_chat.cpp`).
fn render_background_row(
    ui: &mut Ui,
    state: &mut ChatSettingsState,
    colors: &dyn Colors,
    out: &mut ChatSettingsOutput,
) {
    // `BackgroundRow` (76 px thumb) inside `settingsBackgroundPadding` (22, 11, 10, 12).
    let pad = st::settings_background_padding;
    let thumb = st::settings_background_thumb.scaled() as f32;
    let full_w = ui.available_width();
    let row_h = pad.top.scaled() as f32 + thumb + pad.bottom.scaled() as f32;
    let (row, _) = ui.allocate_exact_size(Vec2::new(full_w, row_h), Sense::hover());
    let thumb_rect = Rect::from_min_size(
        Pos2::new(
            row.left() + pad.left.scaled() as f32,
            row.top() + pad.top.scaled() as f32,
        ),
        Vec2::splat(thumb),
    );
    {
        let bg = crate::themes::active_chat_background(ui.ctx());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(thumb_rect));
        child.set_clip_rect(thumb_rect.intersect(ui.clip_rect()));
        if let Ok(mut bg) = bg.lock() {
            bg.paint_thumbnail(&mut child, thumb_rect, 480.0);
        };
    }

    // `BackgroundRow::resizeGetHeight`: `settingsLink` buttons at `settingsFromGalleryTop`,
    // the second `settingsFromFileTop` below the first.
    let link_x = thumb_rect.right() + st::settings_thumb_skip.scaled() as f32;
    let link_font = font_id_from_style(st::settings_link.font);
    let link_fg = colors.color("windowActiveTextFg");
    let link_h = ui.fonts_mut(|f| f.row_height(&link_font));
    let gallery_top = thumb_rect.top() + st::settings_from_gallery_top.scaled() as f32;
    let links = [
        (tr::lng_settings_bg_from_gallery(), gallery_top),
        (
            tr::lng_settings_bg_from_file(),
            gallery_top + link_h + st::settings_from_file_top.scaled() as f32,
        ),
    ];
    for (i, (label, y)) in links.iter().enumerate() {
        let r = ui.painter().text(
            Pos2::new(link_x, *y),
            Align2::LEFT_TOP,
            label,
            link_font.clone(),
            link_fg,
        );
        let resp = ui.interact(r, ui.scope_id().with(("bg_link", i)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, label));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            ui.painter().line_segment(
                [
                    Pos2::new(r.left(), r.bottom() - 1.0),
                    Pos2::new(r.right(), r.bottom() - 1.0),
                ],
                Stroke::new(1.0, link_fg),
            );
        }
        if resp.clicked() {
            if i == 0 {
                // `controller->show(Box<BackgroundBox>(controller))`.
                open_background_gallery_box(ui.ctx(), state, out);
            } else {
                choose_background_file(ui.ctx(), out);
            }
        }
    }
}

/// "Choose from gallery": opens the Chat Background gallery box (`BackgroundBox`) instead of
/// expanding presets inline.
fn open_background_gallery_box(
    ctx: &egui::Context,
    state: &mut ChatSettingsState,
    out: &mut ChatSettingsOutput,
) {
    crate::themes::AppThemesHost::open(ctx, Some(crate::themes::ThemesTab::Backgrounds));
    state.gallery_open = true;
    out.open_theme_studio = true;
}

/// "Choose from file": loads an image and makes it the global chat wallpaper.
fn choose_background_file(ctx: &egui::Context, out: &mut ChatSettingsOutput) {
    let Some(path) = rfd::FileDialog::new()
        .set_title(tr::lng_settings_bg_from_file())
        .add_filter(
            tg_lang::tr::lng_local_storage_image_title(),
            &["jpg", "jpeg", "png", "webp"],
        )
        .pick_file()
    else {
        return;
    };
    match image::open(&path) {
        Ok(img) => {
            let config = crate::themes::BackgroundConfig::from_image(img.to_rgba8(), false, false);
            if let Ok(mut bg) = crate::themes::active_chat_background(ctx).lock() {
                bg.set_global(config);
            }
            out.toast = Some(tr::lng_settings_section_background());
        }
        Err(err) => {
            out.toast = Some(tg_app_core::user_error::toast_error(
                "chat",
                &err.to_string(),
            ))
        }
    }
}

fn render_accent_palette(
    ui: &mut Ui,
    state: &mut ChatSettingsState,
    core: &mut CoreSettings,
    live_theme: &mut LiveThemeColors,
    colors: &dyn Colors,
    out: &mut ChatSettingsOutput,
) {
    // `ColorsPalette::show`: the scheme's own accent first, then `DefaultAccentColors`; a
    // current color missing from the list replaces its last entry.
    let scheme_accent = embedded_scheme(live_theme.kind).accent_color;
    let mut list = default_accent_colors(live_theme.kind);
    list.insert(0, scheme_accent);
    let active_accent = live_theme.accent;
    let current = active_accent.unwrap_or(scheme_accent);
    let selected_idx = match list.iter().position(|&c| c == current) {
        Some(i) => i,
        None => {
            let last = list.len() - 1;
            list[last] = current;
            last
        }
    };
    let core_kind = theme_to_core_embedded(live_theme.kind);

    // `ColorsPalette::updateInnerGeometry`: `settingsAccentColorSize` buttons spread across the
    // `settingsButtonNoIcon` padding, `2 * defaultVerticalListSkip` above and one below.
    let size = st::settings_accent_color_size.scaled() as f32;
    let padding = st::settings_button_no_icon.padding;
    let pad_left = padding.left.scaled() as f32;
    let pad_right = padding.right.scaled() as f32;
    let top = SETTINGS_LIST_SKIP * 2.0;
    let full_w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(
        Vec2::new(full_w, top + size + SETTINGS_LIST_SKIP),
        Sense::hover(),
    );
    let count = list.len() + 1;
    let inner_w = full_w - pad_left - pad_right;
    let skip = ((inner_w - size * count as f32) / (count - 1) as f32).max(0.0);
    let button_rect = |index: usize| {
        let x = (row.left() + pad_left + index as f32 * (size + skip)).round();
        Rect::from_min_size(Pos2::new(x, row.top() + top), Vec2::splat(size))
    };

    for (idx, color) in list.iter().copied().enumerate() {
        let rect = button_rect(idx);
        let resp = ui.interact(rect, ui.scope_id().with(("accent", idx)), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            core.system_accent_color_enabled = false;
            if color == scheme_accent {
                core.themes_accent_colors.clear(core_kind);
                live_theme.update(live_theme.kind, None);
            } else {
                core.themes_accent_colors
                    .set(core_kind, theme_color_to_core(color));
                live_theme.update(live_theme.kind, Some(color));
            }
            out.toast = Some(format!(
                "{} ({})",
                tr::lng_settings_theme_accent_title(),
                color.to_hex_string()
            ));
        }
        // `PaintRoundColorButton`: the filled circle; the chosen one gets a `boxBg` ring of
        // `settingsAccentColorLine` inset by `settingsAccentColorSkip`.
        ui.painter()
            .circle_filled(rect.center(), size * 0.5, theme_color_to_egui(color));
        if idx == selected_idx {
            let line = st::settings_accent_color_line.scaled() as f32;
            let inset = st::settings_accent_color_skip.scaled() as f32;
            ui.painter().circle_stroke(
                rect.center(),
                size * 0.5 - inset,
                Stroke::new(line, colors.color("boxBg")),
            );
        }
    }

    // `PaintCustomButton`: the first seven colors as dots, one in the center and six around.
    let cust_rect = button_rect(list.len());
    let cust_resp = ui.interact(
        cust_rect,
        ui.scope_id().with("accent_custom"),
        Sense::click(),
    );
    if cust_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let small = size / 8.0;
    let dot_at = |center: Vec2, color: Color| {
        let at = cust_rect.min + (Vec2::splat(1.0) + center) * (size * 0.5);
        ui.painter()
            .circle_filled(at, small, theme_color_to_egui(color));
    };
    if let Some(&first) = list.first() {
        dot_at(Vec2::ZERO, first);
    }
    for i in 0..6 {
        let angle = i as f32 * std::f32::consts::PI / 3.0;
        let point = Vec2::new(angle.cos(), angle.sin()) * (1.0 - 2.0 * small / size);
        if let Some(&color) = list.get(i + 1) {
            dot_at(point, color);
        }
    }
    if cust_resp
        .on_hover_text(strings::CUSTOM_ACCENT_TOOLTIP)
        .clicked()
    {
        state.custom_accent_open = !state.custom_accent_open;
        if let Some(cur) = active_accent {
            state.custom_accent_hex = cur.to_hex_string();
        }
    }

    if state.custom_accent_open {
        let title = tr::lng_settings_theme_accent_title();
        let ctx = ui.ctx().clone();
        let closed = panel_box(&ctx, "chat_accent", &title, colors, |ui| {
            settings_card(ui, colors, |ui| {
                ui.horizontal(|ui| {
                    InputField::single_line(
                        "custom_accent_hex",
                        &mut state.custom_accent_hex,
                        "#40a7e3",
                        InputFieldStyle::default_input(colors),
                    )
                    .width(140.0)
                    .show(ui);
                    ui.add_space(8.0);
                    if RoundButton::new(
                        strings::APPLY_HEX_BTN,
                        RoundButtonStyle::default_active(colors),
                    )
                    .show(ui)
                    .clicked()
                    {
                        if let Some(parsed) = Color::from_hex(state.custom_accent_hex.trim()) {
                            core.system_accent_color_enabled = false;
                            core.themes_accent_colors
                                .set(core_kind, theme_color_to_core(parsed));
                            live_theme.update(live_theme.kind, Some(parsed));
                            state.custom_accent_open = false;
                            out.toast = Some(format!(
                                "{}: {}",
                                tr::lng_settings_theme_accent_title(),
                                parsed.to_hex_string()
                            ));
                        } else {
                            out.toast = Some(strings::INVALID_HEX_TOAST.to_owned());
                        }
                    }
                    ui.add_space(6.0);
                    if RoundButton::new(
                        &tr::lng_signin_reset(),
                        RoundButtonStyle::default_light(colors),
                    )
                    .show(ui)
                    .clicked()
                    {
                        core.system_accent_color_enabled = false;
                        core.themes_accent_colors.clear(core_kind);
                        live_theme.update(live_theme.kind, None);
                        state.custom_accent_open = false;
                        out.toast = Some(strings::RESET_ACCENT_TOAST.to_owned());
                    }
                });
            });
        });
        state.custom_accent_open &= !closed;
    }
}

fn render_sticker_sets_manager(
    ui: &mut Ui,
    state: &mut ChatSettingsState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
    out: &mut ChatSettingsOutput,
) {
    let sets = backend.sticker_sets();
    settings_card(ui, colors, |ui| {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(
                    !state.sticker_sets_show_archived,
                    strings::STICKERS_INSTALLED_TAB,
                )
                .clicked()
            {
                state.sticker_sets_show_archived = false;
            }
            if ui
                .selectable_label(
                    state.sticker_sets_show_archived,
                    strings::STICKERS_ARCHIVED_TAB,
                )
                .clicked()
            {
                state.sticker_sets_show_archived = true;
            }
        });
        ui.add_space(6.0);
        let filtered: Vec<_> = sets
            .into_iter()
            .filter(|s| s.archived == state.sticker_sets_show_archived)
            .collect();
        if filtered.is_empty() {
            ui.label(
                egui::RichText::new(strings::STICKERS_EMPTY_TAB)
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
            );
        } else {
            let remove_lbl = tr::lng_filters_remove_yes();
            for set in filtered {
                ui.horizontal(|ui| {
                    let kind = if set.is_emoji { "emoji" } else { "stickers" };
                    let anim = if set.animated { " · animated" } else { "" };
                    ui.label(
                        egui::RichText::new(format!(
                            "{} ({} {}{})",
                            set.title, set.count, kind, anim
                        ))
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("windowFg")),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(&remove_lbl).clicked() {
                            let done = backend.remove_sticker_set(set.id);
                            out.toast = refused("messages.uninstallStickerSet", done)
                                .or_else(|| Some(format!("{remove_lbl}: {}", set.title)));
                        }
                        let arch_label = if set.archived {
                            &tr::lng_proxy_menu_restore()
                        } else {
                            strings::STICKERS_ARCHIVE_BTN
                        };
                        if ui.small_button(arch_label).clicked() {
                            let done = backend.set_sticker_set_archived(set.id, !set.archived);
                            out.toast = refused("messages.toggleStickerSets", done)
                                .or_else(|| Some(format!("{arch_label}: {}", set.title)));
                        }
                    });
                });
            }
        }
    });
}

/// Maps `EmbeddedType` to a display label.
#[must_use]
pub const fn embedded_theme_label(kind: EmbeddedType) -> &'static str {
    match kind {
        EmbeddedType::Default => "Classic",
        EmbeddedType::DayBlue => "Day",
        EmbeddedType::Night => "Tinted",
        EmbeddedType::NightGreen => "Night",
    }
}
