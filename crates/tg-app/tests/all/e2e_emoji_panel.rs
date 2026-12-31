//! The gear and the row of groups of the emoji panel.

use egui::{Modifiers, MouseWheelUnit, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app::stand_in::mock_session::session_peers;
use tg_app::stand_in::types::MsgId;
use tg_app::window::section::{SectionMemento, SectionShow, SettingsPage};

use crate::common::{AppTestState, build_harness, settle_layout, step_frames};

const WORKSPACE_SIZE: Vec2 = Vec2::new(1280.0, 800.0);

fn open_panel() -> Harness<'static, AppTestState> {
    let mut h = build_harness(AppTestState::main_workspace(), WORKSPACE_SIZE);
    if let Some(session) = h.state_mut().controller.session_mut() {
        session.show_peer_history(
            session_peers::GROUP_CORE,
            SectionShow::instant_clear_stack(),
            MsgId::SHOW_AT_END,
        );
    }
    h.state_mut()
        .controller
        .main_widget_mut()
        .tabbed_panel_mut()
        .show_immediate();
    settle_layout(&mut h);
    step_frames(&mut h, 5);
    h
}

fn picture(h: &mut Harness<'static, AppTestState>, name: &str) {
    if let Some(dir) = std::env::var_os("EMOJI_PANEL_SHOTS") {
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        h.render().expect("render").save(path).expect("save");
    }
}

#[test]
fn the_gear_of_the_emoji_panel_opens_the_settings_of_the_sets() {
    let mut h = open_panel();
    let gear = h
        .get_by_label(&tg_lang::tr::lng_stickers_installed_tab())
        .rect();
    let panel = h
        .state_mut()
        .controller
        .main_widget_mut()
        .docked_tabbed_rect()
        .expect("docked panel");
    assert!(
        gear.left() - panel.left() < 8.0,
        "{gear} is first in {panel}"
    );
    crate::common::click_at(&mut h, gear.center());
    settle_layout(&mut h);
    step_frames(&mut h, 10);
    let ctrl = &mut h.state_mut().controller;
    assert_eq!(
        ctrl.session().and_then(|s| s.main_section()).cloned(),
        Some(SectionMemento::Settings {
            page: SettingsPage::Main
        })
    );
    let settings = ctrl.main_widget_mut().settings_mut().expect("settings");
    assert!(settings.chat.sticker_sets_open);
    // The box of the sets, as `StickersBox` in Telegram Desktop.
    let row = h.get_by_label(&tg_lang::tr::lng_stickers_you_have()).rect();
    assert!(
        row.top() >= 0.0 && row.bottom() <= WORKSPACE_SIZE.y,
        "{row} is on the screen"
    );
    picture(&mut h, "gear");
}

#[test]
fn the_wheel_brings_the_last_group_icon_whole_into_the_search_row() {
    let mut h = open_panel();
    picture(&mut h, "row_before");
    let (first, last) = ("Love", "Silly");
    let panel = h
        .state_mut()
        .controller
        .main_widget_mut()
        .docked_tabbed_rect()
        .expect("docked panel");
    let first = h.get_by_label(first).rect();
    // The pill ends here, and its last 16 px are the round end.
    let end = panel.right() - 4.0;
    assert!(
        h.query_by_label(last)
            .is_none_or(|n| n.rect().right() > end),
        "the row is longer than the panel"
    );
    h.event(egui::Event::PointerMoved(first.center()));
    for _ in 0..30 {
        h.event(egui::Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -40.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        h.step();
    }
    step_frames(&mut h, 20);
    let rect = h.get_by_label(last).rect();
    assert!(rect.right() <= end + 0.5, "{rect} ends before {end}");
    assert!(rect.width() > 20.0);
    picture(&mut h, "row_after");
    crate::common::click_at(&mut h, rect.center());
    h.step();
    assert!(h.get_by_label(last).rect().right() <= end + 0.5);
}
