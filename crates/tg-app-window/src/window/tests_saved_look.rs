//! The theme and the wallpaper after a restart: each test closes the window and opens a new one
//! over the same `tdata`.

use std::sync::{Arc, Mutex};

use egui::Context;
use image::{Rgba, RgbaImage};
use tg_app_core::stand_in::settings::ShellSettings;
use tg_app_core::themes::store::ThemeStore;
use tg_app_settings::themes::{
    BackgroundConfig, ChatBackground, LoadedTheme, PatternKind, StudioThemeChange,
    active_chat_background,
};
use tg_storage::LocalStorage;
use tg_theme::{CloudTheme, Color, EmbeddedType, ParsedTheme, WallPaper, pack_theme};

use super::WindowController;
use crate::mock_session::MockSession;
use crate::window::layer_stack::LayerAction;

const PINK: Color = Color::rgb(0xff, 0x40, 0xa0);

/// One run of the program.
struct Run {
    window: WindowController,
    ctx: Context,
}

fn store(tdata: &std::path::Path) -> ThemeStore {
    let storage = LocalStorage::open_or_init(tdata).expect("tdata");
    ThemeStore::new(Arc::new(Mutex::new(storage)))
}

fn start(tdata: &std::path::Path) -> Run {
    tg_app_core::clock::init_test_clock();
    let mut window = WindowController::with_session(
        MockSession::new(true),
        ShellSettings::default(),
        tdata.join("shell_state.json"),
    );
    window.set_theme_store(store(tdata));
    let run = Run {
        window,
        ctx: Context::default(),
    };
    run.frame()
}

impl Run {
    fn frame(mut self) -> Self {
        self.window.sync_chat_background(&self.ctx);
        self
    }

    fn background<R>(&self, f: impl FnOnce(&mut ChatBackground) -> R) -> R {
        let shared = active_chat_background(&self.ctx);
        let mut shared = shared.lock().expect("background");
        f(&mut shared)
    }

    fn colors(&self) -> Vec<Color> {
        self.background(|b| b.global_config().wallpaper.background_colors.clone())
    }

    fn window_bg(&self) -> Color {
        self.window.theme_manager().palette().window_bg
    }
}

/// A theme file with a pink window and a two-colored chat background.
fn theme_file() -> Vec<u8> {
    let mut picture = RgbaImage::from_pixel(4, 4, Rgba([1, 2, 3, 255]));
    picture.put_pixel(0, 0, Rgba([200, 100, 50, 255]));
    let mut background = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut background, image::ImageFormat::Png)
        .expect("png");
    pack_theme(&ParsedTheme {
        palette: b"windowBg: #ff40a0;\n".to_vec(),
        background: background.into_inner(),
        is_png: true,
        tiled: true,
    })
    .expect("theme file")
}

#[test]
fn every_built_in_theme_starts_with_its_own_background() {
    let tdata = tempfile::tempdir().expect("dir");
    let mut run = start(tdata.path());
    let classic = WallPaper::construct_default().background_colors;
    assert_eq!(run.colors(), classic);
    // `background.png` of the theme files of Telegram Desktop: one pixel each.
    for (kind, color) in [
        (EmbeddedType::DayBlue, Color::rgb(0x74, 0xb4, 0xe0)),
        (EmbeddedType::Night, Color::rgb(0x0e, 0x16, 0x21)),
        (EmbeddedType::NightGreen, Color::rgb(0x18, 0x19, 0x1d)),
    ] {
        run.window.apply_theme(kind, None);
        run = run.frame();
        assert_eq!(run.colors(), [color], "{kind:?}");
        let again = start(tdata.path());
        assert_eq!(again.window.theme_manager().embedded_type(), kind);
        assert_eq!(again.colors(), [color], "{kind:?} after a restart");
    }
    run.window.apply_theme(EmbeddedType::Default, None);
    run = run.frame();
    assert_eq!(run.colors(), classic);
    assert!(!start(tdata.path()).window.theme_manager().is_dark());
}

#[test]
fn a_chosen_wallpaper_is_there_after_a_restart_for_its_own_mode() {
    let tdata = tempfile::tempdir().expect("dir");
    let mut run = start(tdata.path());
    let photo = RgbaImage::from_fn(6, 4, |x, y| Rgba([x as u8 * 40, y as u8 * 60, 9, 255]));
    run.background(|b| b.set_global(BackgroundConfig::from_image(photo.clone(), true, false)));
    run = run.frame();
    run.window.toggle_night_mode();
    run = run.frame();
    assert_eq!(run.colors(), [Color::rgb(0x0e, 0x16, 0x21)]);
    let night = BackgroundConfig::gradient(
        vec![PINK, Color::rgb(1, 2, 3)],
        45,
        PatternKind::Waves,
        -40,
        false,
    );
    run.background(|b| b.set_global(night));
    let _ = run.frame();

    let mut run = start(tdata.path());
    assert!(run.window.theme_manager().is_dark());
    assert_eq!(run.colors(), [PINK, Color::rgb(1, 2, 3)]);
    run.background(|b| {
        let config = b.global_config();
        assert_eq!(config.wallpaper.intensity, -40);
        assert_eq!(config.wallpaper.rotation, 45);
        assert!(config.wallpaper.is_pattern() && config.has_real_pattern());
    });
    run.window.toggle_night_mode();
    run = run.frame();
    run.background(|b| {
        let config = b.global_config();
        assert_eq!(config.custom_image.as_deref(), Some(&photo));
        assert!(config.tiled);
    });
}

#[test]
fn a_theme_file_is_saved_when_it_is_kept_and_not_when_it_is_reverted() {
    let tdata = tempfile::tempdir().expect("dir");
    let mut run = start(tdata.path());
    let before = run.window_bg();
    let classic = run.colors();
    let theme = LoadedTheme::from_file(&theme_file(), "/themes/pink.tdesktop-theme", {
        CloudTheme::default()
    })
    .expect("theme");
    let hand_over = |run: &Run, theme: LoadedTheme| {
        tg_app_settings::themes::AppThemesHost::with_studio(&run.ctx, |studio| {
            studio.set_app_theme(StudioThemeChange::Test(Box::new(theme)));
        });
    };

    hand_over(&run, theme.clone());
    let ctx = run.ctx.clone();
    run.window.exchange_studio_theme(&ctx);
    run = run.frame();
    assert_eq!(run.window_bg(), PINK);
    assert!(run.background(|b| b.global_config().custom_image.is_some()));
    run.window.handle_layer_action(LayerAction::RevertTheme);
    run = run.frame();
    assert_eq!(run.window_bg(), before);
    assert_eq!(run.colors(), classic);
    assert_eq!(start(tdata.path()).window_bg(), before);

    hand_over(&run, theme);
    run.window.exchange_studio_theme(&ctx);
    run = run.frame();
    run.window.handle_layer_action(LayerAction::KeepTheme);
    let _ = run.frame();
    let mut run = start(tdata.path());
    assert_eq!(run.window_bg(), PINK);
    run.background(|b| {
        let config = b.global_config();
        assert!(config.tiled, "tiled.png");
        assert_eq!(
            config.custom_image.as_ref().map(|i| i.dimensions()),
            Some((4, 4))
        );
    });
    let saved = store(tdata.path()).read_theme(false).expect("saved");
    assert_eq!(saved.object.path_absolute, "/themes/pink.tdesktop-theme");
    assert_eq!(saved.object.content, theme_file());

    // A built-in theme replaces it for good.
    run.window.apply_theme(EmbeddedType::Default, None);
    let _ = run.frame();
    assert_eq!(start(tdata.path()).window_bg(), before);
}

/// The profile was used by Telegram Desktop before: its accent colour and theme are shown.
#[test]
fn the_look_saved_by_telegram_desktop_is_taken_over() {
    let tdata = tempfile::tempdir().expect("dir");
    let mut storage = LocalStorage::open_or_init(tdata.path()).expect("tdata");
    let mut core = tg_core::CoreSettings::default();
    core.themes_accent_colors.set(
        tg_core::settings::EmbeddedThemeType::NightGreen,
        tg_storage::qdatastream::QtColor::rgb(0xff, 0x40, 0xa0),
    );
    core.save_to_local_storage(&mut storage).expect("settings");
    let theirs = ThemeStore::new(Arc::new(Mutex::new(storage)));
    theirs.write_theme(
        true,
        &LoadedTheme::embedded(EmbeddedType::NightGreen, Some(PINK)).saved,
    );
    theirs.set_night_mode(true);

    let run = start(tdata.path());
    let theme = run.window.theme_manager();
    assert_eq!(theme.embedded_type(), EmbeddedType::NightGreen);
    assert_eq!(theme.accent(), Some(PINK));
}

/// "Dimming" of a photo is part of the choice.
#[test]
fn the_dimming_of_a_wallpaper_is_there_after_a_restart() {
    let tdata = tempfile::tempdir().expect("dir");
    let photo = RgbaImage::from_fn(6, 4, |x, y| Rgba([x as u8 * 40, y as u8 * 60, 9, 255]));
    for dimming in [0, 60, 100] {
        let mut run = start(tdata.path());
        run.background(|b| {
            b.set_global(BackgroundConfig {
                dark_dimming: dimming,
                ..BackgroundConfig::from_image(photo.clone(), false, false)
            });
        });
        run = run.frame();
        drop(run);
        let again = start(tdata.path()).background(|b| b.global_config().dark_dimming);
        assert_eq!(again, dimming);
    }
    // Telegram Desktop has written it: no dimming is known, so the usual one.
    let theirs = WallPaper::custom();
    store(tdata.path()).write_background(false, &theirs, Some(&photo));
    let run = start(tdata.path());
    assert_eq!(run.background(|b| b.global_config().dark_dimming), 25);
}
