//! Language settings section with cloud list, search, selection, apply, and
//! `tg://setlanguage` / `t.me/setlanguage/...` confirmation dialogs.
//!
//! Port origin: `Telegram/SourceFiles/boxes/language_box.cpp` and
//! `ConfirmSwitchBox` / `NotReadyBox` / `showOfferSwitchBox` in
//! `Telegram/SourceFiles/lang/lang_cloud_manager.cpp`.

use egui::{Align2, Color32, Context, CornerRadius, CursorIcon, Pos2, Rect, Sense, Ui, Vec2};
use tg_app_core::user_error;
use tg_core::CoreSettings;
use tg_lang::{
    Instance as LangInstance, LangPackLanguageInfo, Language, format_set_language_link, tr,
};
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, InputFieldStyle, RadioStyle, RoundButtonStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::buttons::RoundButton;
use tg_ui::widgets::checkbox::paint_radio_view;
use tg_ui::widgets::input_field::InputField;

use super::backend::{LanguagePrompt, SettingsBackend, SettingsQueue};
use super::boxes::{BoxButton, Pressed, SettingsBox, box_text, confirm_box};
use super::strings;
use super::widgets::{
    SETTINGS_LIST_SKIP, paint_badge_pill, settings_divider, settings_divider_text,
    settings_locked_toggle_row, settings_row_pad_x, settings_search_row, settings_toggle_row,
    subsection_title,
};
use super::work::{self, Page, PageWork, Task};

/// Persistent UI state for the Language section (`LanguageBox`).
#[derive(Debug, Clone, Default)]
pub struct LanguageState {
    /// A switch of Telegram Premium was clicked without it.
    pub open_premium: bool,
    /// Live search filter query.
    pub search_query: String,
    /// Currently applied active language code (e.g. `"en"`, `"de"`, `"#TEST_X"`).
    pub active_lang_code: String,
    /// Currently selected language code in the list (applied when clicking "Apply").
    pub selected_lang_code: String,
    /// Optional `tg://setlanguage?lang=...` / `t.me/setlanguage/...` link input.
    pub link_input: String,
    /// Local confirmation/notice prompt override (synced with `SettingsBackend`).
    pub pending_prompt: Option<LanguagePrompt>,
    /// The language the account switched to: the page takes it over in its next frame.
    switched: Option<Language>,
    work: PageWork<Self>,
}

/// Another language: the chosen one, or that of a link or a suggestion.
const SWITCH: Task = ("switch", 0);
const LINK: Task = ("link", 0);

impl Page for LanguageState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    fn show_error(&mut self, _task: Task, _text: String) {}
}

impl LanguageState {
    /// Creates a new [`LanguageState`] initialized to `active_lang_code`.
    #[must_use]
    pub fn new(active_lang_code: impl Into<String>) -> Self {
        let code = active_lang_code.into();
        Self {
            open_premium: false,
            search_query: String::new(),
            selected_lang_code: code.clone(),
            active_lang_code: code,
            link_input: String::new(),
            pending_prompt: None,
            switched: None,
            work: PageWork::default(),
        }
    }

    /// Switches to `language`, or to the one the open question is about.
    fn switch(
        &mut self,
        backend: &mut dyn SettingsBackend,
        language: Language,
        answers_question: bool,
    ) {
        let code = language.id.clone();
        work::ask(
            self,
            backend,
            SettingsQueue::Language,
            SWITCH,
            move |backend| {
                if answers_question {
                    backend.confirm_language_prompt()
                } else {
                    backend.apply_language(&code).map(Some)
                }
            },
            move |page, answer, _| match answer {
                Ok(name) => {
                    if answers_question {
                        page.pending_prompt = None;
                        // The question was answered already.
                        name.as_ref()?;
                    }
                    let name = name.filter(|name| !name.is_empty());
                    let name = name.unwrap_or_else(|| language.name.clone());
                    let title = tr::lng_settings_language();
                    let note = format!("{title}: {name} ({})", language.id);
                    page.switched = Some(language);
                    Some(note)
                }
                Err(raw) => Some(user_error::toast_error("language", &raw)),
            },
        );
    }

    /// Asks which language `url` is about.
    pub(super) fn open_link(&mut self, backend: &mut dyn SettingsBackend, url: String) {
        work::ask(
            self,
            backend,
            SettingsQueue::Language,
            LINK,
            move |backend| backend.open_set_language_link(&url),
            |page, answer, _| match answer {
                Ok(prompt) => {
                    let note = prompt.is_none().then(tr::lng_languages);
                    page.pending_prompt = prompt;
                    note
                }
                Err(raw) => Some(user_error::toast_error("language", &raw)),
            },
        );
    }

    /// The question is closed.
    fn dismiss(&mut self, backend: &mut dyn SettingsBackend) {
        backend.dismiss_language_prompt();
        self.pending_prompt = None;
    }
}

/// Splits `recent` and `cloud` languages the way `PrepareLists()` does in `language_box.cpp:267`:
///
/// - Official/cloud languages are returned in `official` with any recently-used official entries
///   moved to the top in recency order.
/// - Non-official/custom recent languages remain in `non_official_recent`.
#[must_use]
pub fn prepare_language_lists(
    cloud: &[LangPackLanguageInfo],
    recent: &[Language],
    current_code: &str,
) -> (Vec<LangPackLanguageInfo>, Vec<LangPackLanguageInfo>) {
    let mut ordered_cloud = cloud.to_vec();
    let mut non_official = Vec::new();
    let mut front_idx = 0usize;

    for r in recent {
        if let Some(pos) = ordered_cloud[front_idx..]
            .iter()
            .position(|l| l.lang_code == r.id)
        {
            let abs_pos = front_idx + pos;
            let item = ordered_cloud.remove(abs_pos);
            ordered_cloud.insert(front_idx, item);
            front_idx += 1;
        } else if !non_official
            .iter()
            .any(|l: &LangPackLanguageInfo| l.lang_code == r.id)
        {
            non_official.push(LangPackLanguageInfo {
                official: false,
                rtl: false,
                beta: false,
                name: r.name.clone(),
                native_name: r.native_name.clone(),
                lang_code: r.id.clone(),
                base_lang_code: (!r.base_id.is_empty()).then(|| r.base_id.clone()),
                plural_code: r.plural_id.clone(),
                strings_count: 100,
                translated_count: 100,
                translations_url: format_set_language_link(&r.id),
            });
        }
    }

    // Ensure the currently active language is promoted to the front of its respective group.
    if let Some(pos) = non_official
        .iter()
        .position(|l| l.lang_code == current_code)
    {
        let cur = non_official.remove(pos);
        non_official.insert(0, cur);
    } else if let Some(pos) = ordered_cloud
        .iter()
        .position(|l| l.lang_code == current_code)
    {
        let cur = ordered_cloud.remove(pos);
        ordered_cloud.insert(0, cur);
    }

    (non_official, ordered_cloud)
}

/// Filters `languages` by `query` against English name, native name, and language code
/// (multi-word case-insensitive match mirroring `Rows::filter` in `language_box.cpp:680-725`).
#[must_use]
pub fn filter_languages<'a>(
    languages: &'a [LangPackLanguageInfo],
    query: &str,
) -> Vec<&'a LangPackLanguageInfo> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return languages.iter().collect();
    }
    languages
        .iter()
        .filter(|lang| {
            let name = lang.name.to_lowercase();
            let native = lang.native_name.to_lowercase();
            let code = lang.lang_code.to_lowercase();
            words
                .iter()
                .all(|w| name.contains(w) || native.contains(w) || code.contains(w))
        })
        .collect()
}

/// Builds a [`LanguagePrompt::ConfirmLinkSwitch`] or [`LanguagePrompt::NotReady`] from cloud
/// language metadata using exact `tg_lang::tr::*` strings (`ConfirmSwitchBox` / `NotReadyBox` in
/// `lang_cloud_manager.cpp:64-143`).
pub use super::backend::build_switch_confirmation_prompt;

/// Applies `info` to the live [`tg_lang::Instance`] and updates `state.active_lang_code`
/// and `state.selected_lang_code`.
pub fn apply_language_switch(
    lang_instance: &mut LangInstance,
    state: &mut LanguageState,
    info: &LangPackLanguageInfo,
) {
    let descriptor = info.to_language();
    lang_instance.switch_to_id(&descriptor);
    state.active_lang_code = info.lang_code.clone();
    state.selected_lang_code = info.lang_code.clone();
}

/// `st::defaultBox.margin.top()`, over and under a list of languages.
const LIST_SKIP: f32 = 10.0;

/// Renders the Language settings section (`language_box.cpp`).
pub fn render_language_section(
    ui: &mut Ui,
    state: &mut LanguageState,
    core: &mut CoreSettings,
    lang_instance: &mut LangInstance,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> Option<String> {
    let mut toast = work::take_note(state, backend);
    let mut open_premium = false;
    let pad_x = settings_row_pad_x();
    if let Some(language) = state.switched.take() {
        lang_instance.switch_to_id(&language);
        // The strings came into the pack of the whole program.
        tg_lang::with_current(|global| lang_instance.copy_from(global));
        state.active_lang_code = language.id.clone();
        state.selected_lang_code = language.id;
        ui.ctx().request_repaint();
    }
    let switches = state.work.is_busy(SWITCH);

    let backend_active = backend.active_language_code();
    if state.active_lang_code.is_empty() {
        let cur = if !backend_active.is_empty() {
            backend_active
        } else if !lang_instance.id().is_empty() {
            lang_instance.id().to_owned()
        } else {
            "en".to_owned()
        };
        state.active_lang_code = cur.clone();
        if state.selected_lang_code.is_empty() {
            state.selected_lang_code = cur;
        }
    } else if !backend_active.is_empty()
        && backend_active != state.active_lang_code
        && state.active_lang_code != "#TEST_X"
        && state.active_lang_code != "#TEST_0"
    {
        // Reflect external runtime switches (e.g., cloud diff or confirmed setlanguage link).
        if state.selected_lang_code == state.active_lang_code {
            state.selected_lang_code = backend_active.clone();
        }
        state.active_lang_code = backend_active;
    }
    if state.selected_lang_code.is_empty() {
        state.selected_lang_code = state.active_lang_code.clone();
    }

    // Sync any backend-originated prompt (e.g. from `help.getConfig` suggested_lang_code or a
    // `tg://setlanguage?lang=...` deep link).
    if state.pending_prompt.is_none()
        && let Some(backend_prompt) = backend.pending_language_prompt()
    {
        state.pending_prompt = Some(backend_prompt);
    }

    // Render active confirmation / suggested-language card at the top of the Language screen.
    if let Some(prompt) = state.pending_prompt.clone() {
        show_prompt_box(ui.ctx(), &prompt, state, backend, colors);
    }

    // The row is pinned over the page: not moved up under the line of the bar as others are.
    ui.add_space(1.0);
    settings_search_row(
        ui,
        "settings_lang_search",
        &mut state.search_query,
        &tr::lng_dlg_filter(),
        colors,
    );
    if state.search_query.is_empty() {
        open_premium = show_translation_switches(ui, core, backend.am_premium(), colors);
    }

    if open_premium {
        state.open_premium = true;
    }
    let all_languages = backend.languages();
    let recent_languages = backend.recent_languages();
    let (recent_custom, official_list) =
        prepare_language_lists(&all_languages, &recent_languages, &state.active_lang_code);

    let filtered_recent = filter_languages(&recent_custom, &state.search_query);
    let filtered_official = filter_languages(&official_list, &state.search_query);

    let mut copy_link_for: Option<String> = None;
    let mut remove_recent_id: Option<String> = None;

    if filtered_recent.is_empty() && filtered_official.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(pad_x);
            ui.label(
                egui::RichText::new(tr::lng_languages_none())
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
            );
        });
    } else {
        let radio_st = RadioStyle::default_radio(colors);
        // `LanguageList`: the skip around each list.
        ui.add_space(LIST_SKIP);
        if !filtered_recent.is_empty() {
            subsection_title(ui, strings::LANG_RECENT_LANGUAGES, colors);
            for lang in &filtered_recent {
                render_language_row(
                    ui,
                    lang,
                    false,
                    &radio_st,
                    state,
                    colors,
                    &mut copy_link_for,
                    &mut remove_recent_id,
                );
            }
            if !filtered_official.is_empty() {
                ui.add_space(LIST_SKIP);
                settings_divider(ui, None, colors);
                ui.add_space(LIST_SKIP);
            }
        }
        for lang in &filtered_official {
            render_language_row(
                ui,
                lang,
                lang.official,
                &radio_st,
                state,
                colors,
                &mut copy_link_for,
                &mut remove_recent_id,
            );
        }
    }

    if let Some(code) = copy_link_for {
        let link = format_set_language_link(&code);
        ui.ctx().copy_text(link.clone());
        toast = Some(format!("Copied {link}"));
    }
    if let Some(code) = remove_recent_id {
        backend.remove_recent_language(&code);
        toast = Some(format!("Removed recent language ({code})"));
    }

    // Explicit "Apply Language" button when the user has selected a different language.
    let pending_selection_differs =
        !state.selected_lang_code.is_empty() && state.selected_lang_code != state.active_lang_code;
    if pending_selection_differs {
        ui.add_space(10.0);
    }
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        if pending_selection_differs {
            let apply_label = tr::lng_language_switch_apply();
            let style = RoundButtonStyle::default_active(colors);
            if work::asking_button(ui, &apply_label, style, switches, true, colors) {
                let code = state.selected_lang_code.clone();
                let mut known = all_languages.iter().chain(&recent_custom);
                let language = known
                    .find(|l| l.lang_code == code)
                    .map(LangPackLanguageInfo::to_language);
                let language = language.unwrap_or_else(|| Language {
                    id: code.clone(),
                    plural_id: String::new(),
                    base_id: String::new(),
                    name: code.clone(),
                    native_name: code,
                });
                state.switch(backend, language, false);
            }
            let cancel_label = tr::lng_cancel();
            if RoundButton::new(&cancel_label, RoundButtonStyle::default_light(colors))
                .show(ui)
                .clicked()
            {
                state.selected_lang_code = state.active_lang_code.clone();
            }
        }
    });

    settings_divider(ui, None, colors);

    // Both are tools of ours: a signed-in account opens such a link in a chat.
    if backend.is_signed_in_account() {
        return toast;
    }

    // Direct `tg://setlanguage?lang=...` / `t.me/setlanguage/...` link resolver.
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        let input_w = (ui.available_width() - pad_x - 110.0).max(160.0);
        InputField::single_line(
            "settings_lang_link_input",
            &mut state.link_input,
            strings::LANG_LINK_PH,
            InputFieldStyle::default_input(colors),
        )
        .width(input_w)
        .show(ui);
        let style = RoundButtonStyle::default_light(colors);
        let asks = state.work.is_busy(LINK);
        if work::asking_button(
            ui,
            &tr::lng_polls_option_open_link_title(),
            style,
            asks,
            true,
            colors,
        ) {
            let url = state.link_input.trim().to_owned();
            if !url.is_empty() {
                state.open_link(backend, url);
            }
        }
    });

    settings_divider(ui, None, colors);

    // Developer / Test pseudo-language toggle (`#TEST_X` in `tg-lang`).
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        let active_label = format!(
            "{}: {} (plural rule: {:?})",
            tr::lng_languages_custom(),
            if lang_instance.id().is_empty() {
                "en"
            } else {
                lang_instance.id()
            },
            lang_instance.plural_rule()
        );
        ui.label(
            egui::RichText::new(active_label)
                .font(egui::FontId::new(12.0, tg_ui::fonts::family_regular()))
                .color(colors.color("windowSubTextFg")),
        );
        if state.active_lang_code == "#TEST_X" {
            paint_badge_pill(ui, "TEST", colors.color("windowBgActive"), Color32::WHITE);
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(pad_x);
        if RoundButton::new(
            strings::LANG_TEST_PSEUDO_BTN,
            RoundButtonStyle::default_light(colors),
        )
        .show(ui)
        .clicked()
        {
            let test_lang = Language {
                id: "#TEST_X".to_owned(),
                plural_id: "en".to_owned(),
                base_id: String::new(),
                name: "Test X".to_owned(),
                native_name: "Test X".to_owned(),
            };
            state.switch(backend, test_lang, false);
            toast = Some(strings::LANG_TEST_PSEUDO_TOAST.to_owned());
        }
    });

    ui.add_space(16.0);
    toast
}

/// `SetupTranslationControls`: the switches of translations, above the languages.
///
/// `true` when Telegram Premium is to be shown.
fn show_translation_switches(
    ui: &mut Ui,
    core: &mut CoreSettings,
    has_premium: bool,
    colors: &dyn Colors,
) -> bool {
    let mut open_premium = false;
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_toggle_row(
        ui,
        &tr::lng_translate_settings_show(),
        None,
        None,
        &mut core.translate_button_enabled,
        true,
        colors,
    );
    // Only where the system has a translator; Windows has none.
    if core.translate_button_enabled
        && tg_platform::translate_win::is_translate_provider_available()
    {
        settings_toggle_row(
            ui,
            &tr::lng_translate_settings_use_platform_linux(),
            None,
            None,
            &mut core.use_platform_translation,
            true,
            colors,
        );
    }
    let chats = tr::lng_translate_settings_chat();
    if has_premium {
        let enabled = &mut core.translate_chat_enabled;
        settings_toggle_row(ui, &chats, None, None, enabled, true, colors);
    } else {
        open_premium = settings_locked_toggle_row(ui, &chats, colors);
    }
    ui.add_space(SETTINGS_LIST_SKIP);
    settings_divider_text(ui, &tr::lng_translate_settings_about(), colors);
    open_premium
}

#[allow(clippy::too_many_arguments)]
fn render_language_row(
    ui: &mut Ui,
    lang: &LangPackLanguageInfo,
    is_official: bool,
    radio_st: &RadioStyle,
    state: &mut LanguageState,
    colors: &dyn Colors,
    copy_link_for: &mut Option<String>,
    remove_recent_id: &mut Option<String>,
) {
    let selected = state.selected_lang_code == lang.lang_code;
    let is_active = state.active_lang_code == lang.lang_code;
    // `Rows::paintEvent`: `passportRowPadding`, the circle, the native and the English name.
    let padding = st::passport_row_padding;
    let title_font = font_id_from_style(st::semibold_font);
    let about_font = font_id_from_style(st::normal_font);
    let line = |style: &tg_ui::tg_style::structs::TextStyle| {
        tg_ui::style::TextStyle::from_tg(style).font.line_height()
    };
    let title_h = line(&st::semibold_text_style);
    let about_h = line(&st::default_text_style);
    let title_top = padding.top.scaled() as f32;
    let about_top = title_top + title_h + st::passport_row_skip.scaled() as f32;
    let h = about_top + about_h + padding.bottom.scaled() as f32;
    let w = ui.available_width().max(220.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, colors.color("windowBgOver"));
    }
    let left = padding.left.scaled() as f32;
    let side = radio_st.diameter;
    let radio_rect = Rect::from_min_size(
        Pos2::new(rect.left() + left, rect.top() + ((h - side) / 2.0).floor()),
        Vec2::splat(side),
    );
    let toggled = if selected { 1.0 } else { 0.0 };
    paint_radio_view(ui.painter(), radio_rect, radio_st, toggled, 1.0);

    let text_x = radio_rect.right() + left;
    ui.painter().text(
        Pos2::new(text_x, rect.top() + title_top),
        Align2::LEFT_TOP,
        &lang.native_name,
        title_font,
        tg_ui::theme::resolve_color_ref(st::passport_row_title_fg, colors),
    );
    ui.painter().text(
        Pos2::new(text_x, rect.top() + about_top),
        Align2::LEFT_TOP,
        &lang.name,
        about_font,
        colors.color("windowSubTextFg"),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, &lang.native_name)
    });

    if resp.clicked() {
        state.selected_lang_code = lang.lang_code.clone();
    }

    // Context menu for non-official languages (`Rows::showMenu` in `language_box.cpp:560-643`).
    if !is_official {
        resp.context_menu(|ui| {
            if !lang.lang_code.starts_with('#') && ui.button(tr::lng_group_invite_copy()).clicked()
            {
                *copy_link_for = Some(lang.lang_code.clone());
                ui.close();
            }
            if !is_active && ui.button(tr::lng_stickers_remove_pack_confirm()).clicked() {
                *remove_recent_id = Some(lang.lang_code.clone());
                ui.close();
            }
        });
    }
}

/// The question about the language of a link, or what became of the link (`ConfirmSwitchBox`,
/// `NotReadyBox`).
fn show_prompt_box(
    ctx: &Context,
    prompt: &LanguagePrompt,
    state: &mut LanguageState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let (title, text, switch) = match prompt {
        LanguagePrompt::ConfirmLinkSwitch {
            info,
            title,
            body,
            apply_label,
        } => {
            let button = (apply_label.clone(), info.to_language());
            (title.clone(), body.clone(), Some(button))
        }
        LanguagePrompt::NotReady { title, body, .. } => (title.clone(), body.clone(), None),
        LanguagePrompt::AlreadyUsing { message, .. } | LanguagePrompt::NotFound { message, .. } => {
            (String::new(), message.clone(), None)
        }
        LanguagePrompt::SuggestedLanguage {
            language,
            switch_cta,
            prompt_text,
        } => {
            let label = if switch_cta.is_empty() {
                &tr::lng_auction_change_button()
            } else {
                switch_cta
            };
            let button = (label.to_owned(), language.clone());
            (String::new(), prompt_text.clone(), Some(button))
        }
    };
    let Some((label, language)) = switch else {
        let pressed = SettingsBox::new("language_prompt", title)
            .narrow()
            .button(BoxButton::new(tr::lng_box_ok()))
            .show(
                ctx,
                colors,
                |_| {},
                |ui| {
                    ui.add_space(14.0);
                    box_text(ui, &text, colors);
                    ui.add_space(8.0);
                },
            );
        if pressed != Pressed::Nothing {
            state.dismiss(backend);
        }
        return;
    };
    let button = BoxButton::new(label).busy(state.work.is_busy(SWITCH));
    match confirm_box(
        ctx,
        "language_prompt",
        &title,
        &text,
        button,
        |_| {},
        colors,
    ) {
        Pressed::Nothing => {}
        Pressed::Button(0) => state.switch(backend, language, true),
        _ => state.dismiss(backend),
    }
}
