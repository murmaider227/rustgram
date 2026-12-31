//! The box "Choose font family", used as a person does.

use egui::{Key, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use resvg::usvg::fontdb::Database;
use tg_lang::tr;

use super::*;
use crate::settings::theme_bridge::LiveThemeColors;

type FontWindow = Harness<'static, (FontBox, Vec<FontBoxEvent>)>;

fn window(now: &str) -> FontWindow {
    let mut installed = Database::new();
    for font in [
        tg_ui::fonts::HACK_REGULAR_BYTES,
        tg_ui::fonts::OPEN_SANS_REGULAR_BYTES,
    ] {
        installed.load_font_data(font.to_vec());
    }
    let state = FontBox::with_fonts(SystemFonts::from_database(installed), now);
    let mut h = Harness::builder()
        .with_size(Vec2::new(390.0, 700.0))
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            tg_ui::fonts::register_tdesktop_fonts(ctx);
            tg_ui::over::install(ctx);
        })
        .build_ui_state(
            |ui, (state, events): &mut (FontBox, Vec<FontBoxEvent>)| {
                let event = state.show(ui.ctx(), &LiveThemeColors::default());
                if event != FontBoxEvent::Open {
                    events.push(event);
                }
            },
            (state, Vec::new()),
        );
    h.run_steps(20);
    h
}

fn click(h: &mut FontWindow, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn names(h: &FontWindow) -> Vec<String> {
    let state = &h.state().0;
    let names = state.shown.iter().map(|&row| state.rows[row].text.clone());
    names.collect()
}

#[test]
fn the_present_font_stands_before_the_others() {
    let first = [tr::lng_font_default(), tr::lng_font_system()];
    let of = |now: &str| names(&window(now)).split_off(2);
    assert_eq!(names(&window(""))[..2], first);
    assert_eq!(of(""), ["Hack", "Open Sans"]);
    assert_eq!(of("Open Sans"), ["Open Sans", "Hack"]);
    assert_eq!(of(SYSTEM_FONT_TAG), ["Hack", "Open Sans"]);
    assert_eq!(of("Gone"), ["Gone", "Hack", "Open Sans"]);
}

#[test]
fn another_font_is_saved_only_with_the_restart() {
    let mut h = window("");
    click(&mut h, "Hack");
    click(&mut h, &tr::lng_settings_save());
    assert!(h.state().1.is_empty());
    h.get_by_label(&tr::lng_settings_need_restart());
    // "Cancel" of the question leaves the box open.
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().1.is_empty());
    assert!(h.query_by_label(&tr::lng_settings_need_restart()).is_none());
    click(&mut h, &tr::lng_settings_save());
    click(&mut h, &tr::lng_settings_restart_now());
    assert_eq!(h.state().1[0], FontBoxEvent::Restart("Hack".to_owned()));
}

#[test]
fn the_same_font_closes_the_box() {
    let mut h = window("");
    click(&mut h, &tr::lng_settings_save());
    assert_eq!(h.state().1[0], FontBoxEvent::Closed);
}

#[test]
fn the_search_and_the_arrows_choose_a_font() {
    let mut h = window("");
    // The search has the keyboard.
    h.event(egui::Event::Text("sa op".to_owned()));
    h.run_steps(4);
    assert_eq!(names(&h), ["Open Sans"]);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().0.chosen, "Open Sans");
    assert_eq!(names(&h).len(), 4, "the search is over");
    for _ in 0..3 {
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
    }
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().0.chosen, "Hack");
    h.event(egui::Event::Text("zzz".to_owned()));
    h.run_steps(4);
    h.get_by_label(&tr::lng_font_not_found());
    assert!(h.state().1.is_empty());
}
