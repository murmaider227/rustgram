//! Before/after snapshots for security review #2 (SEC2-A): a `-sendpath` activation while the
//! passcode lock is shown (L1), a `?start=` bot link (L4) and a first-time Mini App link (L5).
//! Run with `RUSTGRAM_SNAPSHOT_DIR=<dir>` and `RUSTGRAM_SEC2A_SNAP_STAGE=before|after`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::Queryable;

use crate::common::{AppTestState, build_wgpu_harness, settle_layout};

// ---------------------------------------------------------------------------------------------

static WGPU_SEC2A_LOCK: Mutex<()> = Mutex::new(());

fn save_png(harness: &mut egui_kittest::Harness<'static, AppTestState>, path: &Path) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create snap dir");
    }
    let img = harness.render().expect("wgpu render");
    img.save(path).expect("save png");
}

#[test]
#[ignore = "captures before/after PNGs under RUSTGRAM_SNAPSHOT_DIR (or temp dir)"]
fn capture_sec2a_snapshots() {
    let _guard = WGPU_SEC2A_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let stage = std::env::var("RUSTGRAM_SEC2A_SNAP_STAGE").unwrap_or_else(|_| "after".to_owned());
    let dir = std::env::var_os("RUSTGRAM_SNAPSHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("rustgram-snap").join("sec2a"));
    let file_dir = tempfile::tempdir().expect("tempdir");
    let shared = file_dir.path().join("holiday.png");
    std::fs::write(&shared, b"png").expect("write file");

    for (size_label, size) in [
        ("1440x900", Vec2::new(1440.0, 900.0)),
        ("390x844", Vec2::new(390.0, 844.0)),
    ] {
        // 1. `-sendpath` activation while the passcode lock is shown.
        {
            let mut state = AppTestState::main_workspace();
            let verifier: tg_app::settings::local_passcode::PasscodeVerifierFn =
                Arc::new(|candidate: &str| candidate == "2468");
            state
                .controller
                .set_external_passcode_verifier(Some(verifier));
            state.controller.setup_passcode_lock();
            let mut h = build_wgpu_harness(state, size);
            settle_layout(&mut h);
            let ctx = h.ctx.clone();
            h.state_mut().controller.handle_incoming_activation(
                tg_app::startup::ipc::IncomingActivation {
                    urls: Vec::new(),
                    send_paths: vec![shared.clone()],
                    show: true,
                    quit: false,
                },
                &ctx,
            );
            settle_layout(&mut h);
            save_png(
                &mut h,
                &dir.join(format!("locked_sendpath_{size_label}_{stage}.png")),
            );
        }

        // 2. `?start=` bot link.
        {
            let state = AppTestState::main_workspace();
            let mut h = build_wgpu_harness(state, size);
            settle_layout(&mut h);
            h.state_mut()
                .controller
                .open_link("https://t.me/catalog_demo_bot?start=promo42");
            settle_layout(&mut h);
            save_png(
                &mut h,
                &dir.join(format!("bot_start_link_{size_label}_{stage}.png")),
            );
        }

        // 3. First-time Mini App link.
        {
            let state = AppTestState::main_workspace();
            let mut h = build_wgpu_harness(state, size);
            settle_layout(&mut h);
            h.state_mut()
                .controller
                .open_link("https://t.me/catalog_demo_bot?startapp=promo42");
            settle_layout(&mut h);
            save_png(
                &mut h,
                &dir.join(format!("mini_app_link_{size_label}_{stage}.png")),
            );
            if stage == "after" {
                assert!(
                    h.query_by_label(&tg_lang::tr::lng_view_button_bot_app())
                        .is_some(),
                    "Launch button visible"
                );
            }
        }
    }
}

fn open_menu_with_accounts(h: &mut egui_kittest::Harness<'static, AppTestState>) {
    use tg_app::window::main_menu::MainMenuAccountItem;
    let account = |slot_index, name: &str, unread_count, is_active| MainMenuAccountItem {
        slot_index,
        name: name.to_owned(),
        initials: name[..1].to_owned(),
        avatar_rgb: [0x4D, 0xA6, 0xE8],
        phone: String::new(),
        is_active,
        is_premium: false,
        unread_count,
        unread_muted: false,
    };
    let controller = &mut h.state_mut().controller;
    let accounts = vec![account(0, "Ann", 12, true), account(1, "Bob", 3, false)];
    controller.set_menu_accounts(accounts, 3);
    controller.open_main_menu();
    controller.main_menu_mut().set_accounts_expanded(true);
    settle_layout(h);
}

/// The chats of the account on screen have their own counters: the menu counts the others.
#[test]
fn the_menu_has_no_number_beside_the_account_on_screen() {
    let state = AppTestState::main_workspace();
    let mut h = crate::common::build_harness(state, Vec2::new(900.0, 640.0));
    settle_layout(&mut h);
    open_menu_with_accounts(&mut h);
    assert!(h.query_by_label("Ann (12 unread)").is_none());
    assert!(h.query_by_label("Ann").is_some());
    assert!(h.query_by_label("Bob (3 unread)").is_some());
}

/// The lock of the chat list: only with a passcode, at the right end of the search field, away while
/// somebody searches, and in the narrow column there is no room for it.
#[test]
fn the_lock_of_the_chat_list_locks_the_program() {
    let verifier: tg_app::settings::local_passcode::PasscodeVerifierFn =
        Arc::new(|candidate: &str| candidate == "2468");
    let lock = tg_lang::tr::lng_shortcuts_lock();
    let state = AppTestState::main_workspace();
    let mut h = crate::common::build_harness(state, Vec2::new(1100.0, 700.0));
    settle_layout(&mut h);
    assert!(h.query_by_label(&lock).is_none(), "there is no passcode");
    let top_of_list = |h: &egui_kittest::Harness<'static, AppTestState>| {
        h.get_by_label_contains("Archived").rect().top()
    };
    let without_lock = top_of_list(&h);

    let controller = &mut h.state_mut().controller;
    controller.set_external_passcode_verifier(Some(verifier));
    settle_layout(&mut h);
    let place = h.get_by_label(&lock).rect();
    let window = h.state_mut().controller.main_widget_mut();
    let field = window.dialogs_mut().search_field_rect().expect("a field");
    assert!(
        (place.right() - field.right()).abs() <= 1.0,
        "{place:?} in {field:?}"
    );
    assert!(
        field.expand(4.0).contains_rect(place),
        "{place:?} in {field:?}"
    );
    assert_eq!(top_of_list(&h), without_lock, "the list stays where it was");

    // The menu of the lock has the page of the passcode.
    h.get_by_label(&lock).click_secondary();
    settle_layout(&mut h);
    let entry = tg_lang::tr::lng_settings_passcode_title();
    assert!(h.query_by_label(&entry).is_some());
    h.key_press(egui::Key::Escape);
    settle_layout(&mut h);

    h.state_mut()
        .controller
        .main_widget_mut()
        .dialogs_mut()
        .search_active = true;
    settle_layout(&mut h);
    assert!(h.query_by_label(&lock).is_none(), "somebody searches");
    h.state_mut()
        .controller
        .main_widget_mut()
        .dialogs_mut()
        .cancel_search();
    settle_layout(&mut h);

    h.get_by_label(&lock).click();
    settle_layout(&mut h);
    assert!(h.state().controller.is_passcode_locked());
    h.event(egui::Event::Text("2468".to_owned()));
    h.step();
    h.key_press(egui::Key::Enter);
    settle_layout(&mut h);
    assert!(!h.state().controller.is_passcode_locked());
    assert!(h.query_by_label(&lock).is_some());
}

/// Pictures of the pages of the local passcode, of the chat list with one, and of the main menu.
#[test]
#[ignore = "captures PNGs under RUSTGRAM_SNAPSHOT_DIR (or temp dir)"]
fn capture_passcode_pages() {
    let _guard = WGPU_SEC2A_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = std::env::var_os("RUSTGRAM_SNAPSHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("rustgram-snap").join("passcode"));
    let verifier: tg_app::settings::local_passcode::PasscodeVerifierFn =
        Arc::new(|candidate: &str| candidate == "2468");
    let window = |size: Vec2, has_passcode: bool| {
        let mut state = AppTestState::main_workspace();
        if has_passcode {
            let verifier = Some(Arc::clone(&verifier));
            state.controller.set_external_passcode_verifier(verifier);
        }
        let mut h = build_wgpu_harness(state, size);
        h.set_pixels_per_point(2.0);
        h.set_size(size * 2.0);
        settle_layout(&mut h);
        h
    };
    let size = Vec2::new(900.0, 640.0);

    let mut h = window(size, true);
    save_png(&mut h, &dir.join("chats.png"));
    h.state_mut().controller.setup_passcode_lock();
    settle_layout(&mut h);
    save_png(&mut h, &dir.join("lock.png"));
    h.event(egui::Event::Text("1234".to_owned()));
    h.step();
    h.key_press(egui::Key::Enter);
    settle_layout(&mut h);
    save_png(&mut h, &dir.join("lock_wrong.png"));

    let mut h = window(Vec2::new(390.0, 640.0), true);
    h.key_press(egui::Key::Escape);
    settle_layout(&mut h);
    save_png(&mut h, &dir.join("chats_narrow.png"));

    let mut h = window(size, false);
    open_menu_with_accounts(&mut h);
    save_png(&mut h, &dir.join("main_menu_accounts.png"));

    for (name, has_passcode) in [("settings_off", false), ("settings_on", true)] {
        let mut h = window(size, has_passcode);
        h.state_mut()
            .controller
            .open_link("tg://settings/privacy/passcode");
        settle_layout(&mut h);
        let settings = h.state_mut().controller.main_widget_mut().settings_mut();
        let settings = settings.expect("the settings are open");
        let known = has_passcode.then(|| Arc::clone(&verifier));
        settings.sync_local_passcode_from_tdata(has_passcode, known);
        settle_layout(&mut h);
        save_png(&mut h, &dir.join(format!("{name}.png")));
        if has_passcode {
            h.event(egui::Event::Text("2468".to_owned()));
            h.step();
            h.key_press(egui::Key::Enter);
            settle_layout(&mut h);
            save_png(&mut h, &dir.join("settings_manage.png"));
            h.get_by_label(&tg_lang::tr::lng_passcode_change()).click();
            settle_layout(&mut h);
            save_png(&mut h, &dir.join("settings_change.png"));
        }
    }
}
