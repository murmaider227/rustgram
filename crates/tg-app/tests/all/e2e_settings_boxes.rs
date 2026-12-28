//! The boxes and pickers of the settings in the whole window, clicked as a person does.

use std::path::{Path, PathBuf};

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_app::window::section::SettingsPage;
use tg_lang::tr;
use tg_theme::EmbeddedType;

use crate::common::{AppTestState, build_wgpu_harness, click_at, settle_layout, step_frames};

const WIDE: Vec2 = Vec2::new(1440.0, 900.0);
const NARROW: Vec2 = Vec2::new(390.0, 844.0);

type Window = Harness<'static, AppTestState>;

/// Clicks the topmost thing whose name begins with `label`.
fn click(h: &mut Window, label: &str) {
    let mut found = h.query_all_by_label_contains(label).collect::<Vec<_>>();
    let node = found
        .pop()
        .unwrap_or_else(|| panic!("nothing named {label:?}"));
    let at = node.rect().center();
    drop(found);
    click_at(h, at);
    step_frames(h, 20);
}

fn open_page(h: &mut Window, page: SettingsPage) {
    let session = h.state_mut().controller.session_mut().expect("session");
    session.show_settings(page);
    step_frames(h, 20);
}

fn save(h: &mut Window, dir: &Path, name: &str) {
    let image = h.render().expect("render");
    image.save(dir.join(format!("{name}.png"))).expect("saved");
}

/// `RUSTGRAM_SHOTS=<dir>`: the pictures for a pull request, outside of the repository.
#[test]
#[ignore = "pictures; set RUSTGRAM_SHOTS"]
fn pictures_of_the_settings_boxes() {
    let Some(dir) = std::env::var_os("RUSTGRAM_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("a folder");
    for (size_name, size) in [("wide", WIDE), ("narrow", NARROW)] {
        for (theme_name, theme) in [
            ("day", EmbeddedType::Default),
            ("night", EmbeddedType::Night),
        ] {
            let name = |what: &str| format!("{what}_{theme_name}_{size_name}");
            let start = || {
                let mut h = build_wgpu_harness(AppTestState::main_workspace(), size);
                settle_layout(&mut h);
                let controller = &mut h.state_mut().controller;
                controller.choose_embedded_theme(theme, None);
                step_frames(&mut h, 4);
                open_page(&mut h, SettingsPage::PrivacySecurity);
                h
            };
            let shot = |what: &str, clicks: &[String]| {
                let mut h = start();
                for label in clicks {
                    click(&mut h, label);
                }
                save(&mut h, &dir, &name(what));
            };
            shot("privacy", &[]);
            shot("rule", &[tr::lng_settings_last_seen()]);
            let never = tr::lng_edit_privacy_lastseen_never_empty();
            shot("picker", &[tr::lng_settings_last_seen(), never]);
            shot("rule_phone", &[tr::lng_settings_phone_number_privacy()]);
            shot("rule_forwards", &[tr::lng_settings_forwards_privacy()]);
            shot("rule_gifts", &[tr::lng_settings_gifts_privacy()]);
            let paid = tr::lng_messages_privacy_charge();
            shot("messages", &[tr::lng_settings_messages_privacy(), paid]);
            let blocked = tr::lng_settings_blocked_users();
            shot("blocked", std::slice::from_ref(&blocked));
            shot("block_user", &[blocked, tr::lng_blocked_list_add()]);
            shot("auto_delete", &[tr::lng_settings_ttl_title()]);
            let devices = tr::lng_settings_show_sessions();
            shot("devices", std::slice::from_ref(&devices));
            shot("device", &[devices, "Pixel 8 Pro".to_owned()]);
        }
    }
}
