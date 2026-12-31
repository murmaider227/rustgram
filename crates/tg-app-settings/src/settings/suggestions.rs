//! The cards of the main Settings page that ask the person to confirm something.
//!
//! Port origin: `SetupValidatePhoneNumberSuggestion` and `SetupValidatePasswordSuggestion` in
//! `Telegram/SourceFiles/settings/sections/settings_main.cpp`.

use egui::{Pos2, Rect, Sense, Ui, UiBuilder, Vec2};
use tg_lang::tr;
use tg_ui::stand_in::{Colors, FlatLabelStyle, RoundButtonStyle};
use tg_ui::text::RichText;
use tg_ui::tg_style::st;
use tg_ui::widgets::buttons::RoundButton;
use tg_ui::widgets::labels::FlatLabel;

use super::SettingsSection;
use super::boxes::{self, BoxButton, Pressed, SettingsBox};
use super::main_page::{MainPageOutput, format_cover_phone};
use super::widgets::{SETTINGS_LIST_SKIP, settings_section_divider, subsection_title};

/// What the server suggests to confirm the phone number (`kSugValidatePhone`).
pub const VALIDATE_PHONE: &str = "VALIDATE_PHONE_NUMBER";
/// What the server suggests to confirm the password (`SugValidatePassword`).
pub const VALIDATE_PASSWORD: &str = "VALIDATE_PASSWORD";

/// Suggestions of the server that Settings show, and the answers to them.
#[derive(Debug, Clone, Default)]
pub struct Suggestions {
    /// "Is this still your number?" waits for an answer.
    pub validate_phone: bool,
    /// "Do you remember your password?" waits for an answer.
    pub validate_password: bool,
    change_number_open: bool,
    dismissed: Vec<&'static str>,
}

impl Suggestions {
    /// The keys the person has answered, for `help.dismissSuggestion`.
    pub fn take_dismissed(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.dismissed)
    }
}

struct Card {
    title: String,
    about: RichText,
    yes: String,
    no: String,
}

enum Answer {
    Yes,
    No,
    Link(String),
}

pub(super) fn show(
    ui: &mut Ui,
    state: &mut Suggestions,
    phone: &str,
    colors: &dyn Colors,
    out: &mut MainPageOutput,
) {
    if state.validate_phone {
        let link = tr::lng_collectible_learn_more();
        let about = tr::lng_settings_suggestion_phone_number_about(&link);
        let about = match about.split_once(&link) {
            Some((before, after)) => RichText::new()
                .push_plain(before)
                .push_link(&link, tr::lng_settings_suggestion_phone_number_about_link())
                .push_plain(after),
            None => RichText::plain(about),
        };
        let phone = format_cover_phone(phone);
        let card = Card {
            title: tr::lng_settings_suggestion_phone_number_title(&phone),
            about,
            yes: tr::lng_box_yes(),
            no: tr::lng_box_no(),
        };
        match show_card(ui, &card, colors) {
            Some(Answer::Yes) => {
                state.validate_phone = false;
                state.dismissed.push(VALIDATE_PHONE);
            }
            Some(Answer::No) => state.change_number_open = true,
            Some(Answer::Link(url)) => out.open_link = Some(url),
            None => {}
        }
    } else if state.validate_password {
        let card = Card {
            title: tr::lng_settings_suggestion_password_title(),
            about: RichText::plain(tr::lng_settings_suggestion_password_about()),
            yes: tr::lng_settings_suggestion_password_yes(),
            no: tr::lng_settings_suggestion_password_no(),
        };
        match show_card(ui, &card, colors) {
            Some(Answer::Yes) => {
                state.validate_password = false;
                state.dismissed.push(VALIDATE_PASSWORD);
            }
            Some(Answer::No) => out.navigate = Some(SettingsSection::CloudPassword),
            Some(Answer::Link(_)) | None => {}
        }
    }
    if state.change_number_open {
        let ctx = ui.ctx().clone();
        let text = tr::lng_settings_suggestion_phone_number_change("");
        let pressed = SettingsBox::new("settings_change_number", "")
            .button(BoxButton::new(tr::lng_box_ok()))
            .show(
                &ctx,
                colors,
                |_| {},
                |ui| boxes::box_text(ui, text.trim(), colors),
            );
        state.change_number_open = matches!(pressed, Pressed::Nothing);
    }
}

fn show_card(ui: &mut Ui, card: &Card, colors: &dyn Colors) -> Option<Answer> {
    let mut answer = None;
    let row = st::box_row_padding;
    // The title starts where the text does: `boxRowPadding`, not the padding of titles.
    let title_shift = row.left.scaled() - st::default_subsection_title_padding.left.scaled();
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: title_shift as i8,
            ..egui::Margin::ZERO
        })
        .show(ui, |ui| subsection_title(ui, &card.title, colors));
    let width = ui.available_width() - row.left.scaled() as f32 - row.right.scaled() as f32;
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: row.left.scaled() as i8,
            right: row.right.scaled() as i8,
            ..egui::Margin::ZERO
        })
        .show(ui, |ui| {
            let style = FlatLabelStyle::from_tg(&st::box_label, colors);
            let shown = FlatLabel::rich(card.about.clone(), style)
                .id_salt("settings_suggestion_about")
                .max_width(width)
                .show(ui);
            answer = shown.clicked_link.map(Answer::Link);
        });
    ui.add_space(SETTINGS_LIST_SKIP * 2.0);

    let padding = st::invite_link_buttons_padding;
    let height = st::invite_link_button.height.scaled() as f32;
    let full = Vec2::new(ui.available_width(), height);
    let (buttons, _) = ui.allocate_exact_size(full, Sense::hover());
    let left = buttons.left() + padding.left.scaled() as f32;
    let right = buttons.right() - padding.right.scaled() as f32;
    let skip = st::invite_link_buttons_skip.scaled() as f32;
    let width = ((right - left - skip) / 2.0).floor();
    let places = [(left, &card.yes), (right - width, &card.no)];
    for (index, (x, label)) in places.into_iter().enumerate() {
        let place = Rect::from_min_size(Pos2::new(x, buttons.top()), Vec2::new(width, height));
        let style = RoundButtonStyle::from_tg(&st::invite_link_button, colors);
        let clicked = ui
            .scope_builder(UiBuilder::new().max_rect(place), |ui| {
                // `full_width` adds the padding of the style, and this style has none.
                RoundButton::new(label, style)
                    .full_radius(true)
                    .full_width(width)
                    .show(ui)
                    .clicked()
            })
            .inner;
        if clicked {
            answer = Some(if index == 0 { Answer::Yes } else { Answer::No });
        }
    }
    ui.add_space(SETTINGS_LIST_SKIP * 2.0);
    settings_section_divider(ui, colors);
    ui.add_space(SETTINGS_LIST_SKIP);
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::theme_bridge::LiveThemeColors;
    use egui_kittest::kittest::Queryable as _;

    #[test]
    fn yes_answers_the_card_of_the_phone_once() {
        let colors = LiveThemeColors::default();
        let state = Suggestions {
            validate_phone: true,
            ..Suggestions::default()
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .with_size(Vec2::new(392.0, 300.0))
            .build_ui_state(
                move |ui, state: &mut Suggestions| {
                    let mut out = MainPageOutput::default();
                    show(ui, state, "99966123456", &colors, &mut out);
                },
                state,
            );
        harness.get_by_label(&tr::lng_box_yes()).click();
        harness.run();
        let state = harness.state_mut();
        assert!(!state.validate_phone);
        assert_eq!(state.take_dismissed(), [VALIDATE_PHONE]);
        assert!(state.take_dismissed().is_empty());
        assert!(harness.query_by_label(&tr::lng_box_yes()).is_none());
    }

    #[test]
    fn no_dismisses_nothing_and_says_where_to_change_the_number() {
        let colors = LiveThemeColors::default();
        let state = Suggestions {
            validate_phone: true,
            ..Suggestions::default()
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .with_size(Vec2::new(800.0, 600.0))
            .build_ui_state(
                move |ui, state: &mut Suggestions| {
                    let mut out = MainPageOutput::default();
                    show(ui, state, "99966123456", &colors, &mut out);
                },
                state,
            );
        harness.get_by_label(&tr::lng_box_no()).click();
        harness.run();
        assert!(harness.state().change_number_open);
        assert!(harness.state().validate_phone);
        assert!(harness.state_mut().take_dismissed().is_empty());
    }
}
