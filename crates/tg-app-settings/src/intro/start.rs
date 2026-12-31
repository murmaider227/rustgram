//! Welcome cover step (`Intro::StartWidget`) and language switch link.
//!
//! Port origin: `Telegram/SourceFiles/intro/intro_start.h`,
//! `Telegram/SourceFiles/intro/intro_start.cpp`, and
//! `Telegram/SourceFiles/intro/intro_widget.cpp` (`createLanguageLink`).

use egui::{Key, Ui, Vec2};
use tg_lang::{tr, with_current};
use tg_ui::tg_style::st;

use crate::intro::language_link::LanguageSuggestion;
use crate::intro::style::{LabelSide, StepPlace, next_button, step_label, step_link};
use tg_app_core::stand_in::theme::Palette;

/// Actions emitted by the Start step UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartStepAction {
    /// User clicked "Start Messaging" (or pressed Enter).
    StartMessaging,
    /// User clicked the language link below the primary button (switch to the suggested
    /// language, or back to English).
    ToggleLanguage,
}

/// Local UI state for the Start step (`intro_start.cpp`).
#[derive(Debug, Clone)]
pub struct StartStepState {
    /// Server-suggested language and its `lng_switch_to_this` text; `None` until
    /// `help.getConfig` suggests a language whose strings loaded.
    pub suggestion: Option<LanguageSuggestion>,
    /// Whether the language link may be shown. tdesktop hides it when an account is already
    /// logged in (the add-account intro).
    pub language_link_enabled: bool,
}

impl Default for StartStepState {
    fn default() -> Self {
        Self::new()
    }
}

impl StartStepState {
    /// Creates a new `StartStepState` with no language suggestion (no link until the server
    /// suggests a language).
    #[must_use]
    pub fn new() -> Self {
        Self {
            suggestion: None,
            language_link_enabled: true,
        }
    }

    /// Returns the label for the language switch link, or `None` when there is no link
    /// (`Intro::Widget::createLanguageLink`).
    ///
    /// When the active `tg-lang` pack is not the default English pack, the link offers the
    /// original `"Continue in English"` (`get_original_value(lng_switch_to_this)`); otherwise it
    /// offers the server-suggested language with the server's `lng_switch_to_this` text.
    #[must_use]
    pub fn language_link_label(&self) -> Option<String> {
        let current_id = with_current(|inst| tg_lang::language_id_or_default(inst.id()).to_owned());
        self.language_link_label_for(&current_id)
    }

    /// [`Self::language_link_label`] for an explicit active language id.
    #[must_use]
    pub fn language_link_label_for(&self, current_id: &str) -> Option<String> {
        if !self.language_link_enabled {
            return None;
        }
        let current_id = tg_lang::language_id_or_default(current_id);
        if current_id != tg_lang::default_language_id() {
            return Some(
                tg_lang::get_original_value(tg_lang::key_ids::lng_switch_to_this).to_owned(),
            );
        }
        self.suggestion
            .as_ref()
            .filter(|s| s.lang_id != current_id)
            .map(|s| s.label.clone())
    }

    /// Renders the Start step body below the gradient cover (`StartWidget`).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        place: &StepPlace,
        palette: &Palette,
    ) -> Option<StartStepAction> {
        let mut action = None;
        let width = place.page.width();
        step_label(
            ui,
            place.center(st::intro_cover_title_top),
            LabelSide::Center,
            width,
            "Rustgram Desktop",
            &st::intro_cover_title,
            palette,
        );
        step_label(
            ui,
            place.center(st::intro_cover_description_top),
            LabelSide::Center,
            width,
            &tr::lng_intro_about(),
            &st::intro_cover_description,
            palette,
        );
        let start = next_button(ui, place, &tr::lng_start_msgs(), palette);
        if start.clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
            action = Some(StartStepAction::StartMessaging);
        }
        if let Some(label) = self.language_link_label() {
            // One height of the link below the button (`Widget::updateControlsGeometry`).
            let skip = tg_ui::style::FontSpec::from_tg(st::intro_link.font).line_height();
            let corner = place.center(st::intro_next_top);
            let corner = corner + Vec2::new(0.0, start.rect.height() + skip);
            if step_link(ui, corner, LabelSide::Center, &label, palette).clicked() {
                action = Some(StartStepAction::ToggleLanguage);
            }
        }
        action
    }
}
