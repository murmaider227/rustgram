//! The pictures of the repository page. `screenshots.rs` says how to make them; the chats are in
//! `mock_session/showcase.rs`.
//!
//! The window is drawn off screen, 1440x900 at two pixels per point, so the pictures are the same
//! on every machine and need no monitor.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Pos2, Rect, UiBuilder, Vec2};
use egui_kittest::{Harness, HarnessBuilder};
use tg_app_core::stand_in::settings::ShellSettings;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_media::calls::backend::{ActiveCallSnapshot, CallPeerInfo, CallsBackend};
use tg_app_media::calls::mock::MockCallsBackend;
use tg_app_media::calls::panel::CallPanelState;
use tg_app_media::calls::theme::CallPalette;
use tg_app_settings::settings::backend::SettingsBackend;
use tg_app_settings::themes::{BackgroundConfig, PatternKind};
use tg_theme::{Color, EmbeddedType};

use crate::mock_session::showcase::{
    DETOURS, HIKERS, HIKERS_VIEWER_MSG, INES, NORA, READERS, ShowcaseUserpics, showcase_session,
};
use crate::window::controller::WindowController;
use crate::window::section::{SectionShow, SettingsPage};

const SIZE: Vec2 = Vec2::new(1440.0, 900.0);

struct Shot {
    name: &'static str,
    chat: PeerId,
    theme: EmbeddedType,
    prepare: fn(&mut WindowController),
    /// Where the pointer rests; `None` keeps it out of the window.
    pointer: Option<Pos2>,
    /// What to click after `prepare`.
    click: Option<Pos2>,
    call: bool,
}

const SHOTS: [Shot; 7] = [
    Shot {
        name: "main",
        chat: HIKERS,
        theme: EmbeddedType::Default,
        prepare: |_| {},
        pointer: None,
        click: None,
        call: false,
    },
    Shot {
        name: "night",
        chat: NORA,
        theme: EmbeddedType::Night,
        prepare: |_| {},
        pointer: None,
        click: None,
        call: false,
    },
    Shot {
        name: "channel",
        chat: DETOURS,
        theme: EmbeddedType::Default,
        prepare: |c| {
            if let Some(session) = c.session_mut() {
                session.show_peer_info(DETOURS, SectionShow::forward().with_animated(false));
            }
        },
        pointer: None,
        click: Some(Pos2::new(1250.0, 382.0)),
        call: false,
    },
    Shot {
        name: "media_viewer",
        chat: HIKERS,
        theme: EmbeddedType::Night,
        prepare: |c| c.open_history_media(HIKERS, HIKERS_VIEWER_MSG, None),
        pointer: Some(Pos2::new(720.0, 300.0)),
        click: None,
        call: false,
    },
    Shot {
        name: "panel",
        chat: READERS,
        theme: EmbeddedType::Default,
        prepare: |c| c.main_widget_mut().tabbed_panel_mut().show_immediate(),
        pointer: None,
        click: None,
        call: false,
    },
    Shot {
        name: "call",
        chat: HIKERS,
        theme: EmbeddedType::Night,
        prepare: |_| {},
        pointer: None,
        click: None,
        call: true,
    },
    Shot {
        name: "settings",
        chat: HIKERS,
        theme: EmbeddedType::Default,
        prepare: |c| {
            if let Some(session) = c.session_mut() {
                session.show_settings(SettingsPage::ChatSettings);
                session.finish_slide_animation();
            }
        },
        pointer: None,
        click: None,
        call: false,
    },
];

/// The call window over the main window.
struct CallWindow {
    backend: MockCallsBackend,
    panel: CallPanelState,
    call: ActiveCallSnapshot,
    now_ms: u64,
}

impl CallWindow {
    fn new() -> Self {
        let mut backend = MockCallsBackend::new();
        backend.setup_demo_active_call(MockCallsBackend::PEER_AUDIO_LAB, 468, 900_000);
        let mut call = backend.active_call().cloned().expect("a call is running");
        // The demo call's fingerprint has a national flag in it.
        call.emoji_fingerprint = Some(["🌵", "🎈", "🐙", "🥐"].map(str::to_owned));
        call.peer = CallPeerInfo {
            id: INES,
            name: "Ines Duarte".to_owned(),
            short_name: "Ines".to_owned(),
            initials: "ID".to_owned(),
            ..call.peer
        };
        Self {
            backend,
            panel: CallPanelState::default(),
            call,
            now_ms: 900_000,
        }
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        let rect = Rect::from_center_size(ui.max_rect().center(), Vec2::new(720.0, 540.0));
        self.now_ms += 100;
        self.panel.advance_animations(&self.call, self.now_ms);
        self.panel.paint_panel_contents(
            ui,
            rect,
            &self.call,
            &mut self.backend,
            &CallPalette::tdesktop(),
            0.0,
            self.now_ms,
        );
    }
}

struct App {
    controller: WindowController,
    call: Option<CallWindow>,
}

/// The program's own doodle pattern on a dark blue gradient, a wallpaper a person can choose for
/// the night theme (which starts with a plain colour).
fn night_wallpaper() -> BackgroundConfig {
    let pattern = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tg-app-settings/src/themes/assets/background.tgv");
    let colors = [
        Color::rgb(0x0F, 0x1C, 0x2B),
        Color::rgb(0x1B, 0x34, 0x47),
        Color::rgb(0x14, 0x23, 0x38),
        Color::rgb(0x23, 0x31, 0x50),
    ];
    BackgroundConfig::gradient(colors.to_vec(), 0, PatternKind::None, 45, true)
        .with_pattern_bytes(std::fs::read(pattern).expect("the bundled pattern"))
}

fn open(shot: &Shot, settings_dir: &Path) -> Harness<'static, App> {
    let mut settings = ShellSettings {
        folders_sidebar_enabled: true,
        ..ShellSettings::default()
    };
    // The invented groups have no list of members to show there.
    settings.columns.third_section_info_enabled = false;
    let mut controller = WindowController::with_session(
        showcase_session(),
        settings,
        settings_dir.join("settings.json"),
    );
    controller.apply_theme(shot.theme, None);
    if let Some(session) = controller.session_mut() {
        session.update_layout(SIZE.x as i32);
        session.show_peer_history(
            shot.chat,
            SectionShow::instant_clear_stack(),
            MsgId::SHOW_AT_END,
        );
    }
    let app = App {
        controller,
        call: shot.call.then(CallWindow::new),
    };
    HarnessBuilder::default()
        .with_size(SIZE)
        .with_pixels_per_point(2.0)
        .with_render_cursor(false)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, app: &mut App| {
                // The harness puts a margin around its content; the window has none.
                let window = Rect::from_min_size(Pos2::ZERO, SIZE);
                let ui = &mut ui.new_child(UiBuilder::new().max_rect(window));
                ui.set_clip_rect(window);
                app.controller.show(ui);
                if let Some(call) = &mut app.call {
                    call.show(ui);
                }
            },
            app,
        )
}

/// Draws frames for `time`: photos are decoded on worker threads and appear a little later.
fn run_for(harness: &mut Harness<'static, App>, time: Duration, pointer: Option<Pos2>) {
    let end = Instant::now() + time;
    let mut frame = 0_u8;
    while Instant::now() < end {
        if let Some(pos) = pointer {
            // The viewer hides its controls when the pointer rests.
            frame = frame.wrapping_add(1);
            harness.hover_at(pos + Vec2::X * f32::from(frame % 2));
        }
        // The viewer asks for a fullscreen window; it already is one here.
        harness
            .input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .fullscreen = Some(true);
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "draws the pictures of the repository page; run tools/showcase/make.py"]
fn capture_showcase() {
    let out = std::env::var_os("RUSTGRAM_SHOWCASE_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/showcase"),
        PathBuf::from,
    );
    std::fs::create_dir_all(&out).expect("output folder");
    let only = std::env::var("RUSTGRAM_SHOWCASE_ONLY").unwrap_or_default();
    let settings_id = SettingsBackend::profile(&showcase_session()).user_id;
    let userpics = Arc::new(ShowcaseUserpics::load(settings_id));
    for shot in &SHOTS {
        if !only.is_empty() && !only.split(',').any(|name| name == shot.name) {
            continue;
        }
        let settings_dir = tempfile::tempdir().expect("temporary folder");
        let mut harness = open(shot, settings_dir.path());
        tg_ui::userpic_images::install_userpic_source(&harness.ctx, userpics.clone());
        let ctx = harness.ctx.clone();
        harness
            .state_mut()
            .controller
            .theme_manager_mut()
            .apply_to_egui(&ctx);
        if shot.theme.is_dark()
            && let Ok(mut background) = tg_app_settings::themes::active_chat_background(&ctx).lock()
        {
            background.set_global(night_wallpaper());
        }
        run_for(&mut harness, Duration::from_millis(1_500), None);
        (shot.prepare)(&mut harness.state_mut().controller);
        if shot.name == "media_viewer" {
            // The strip shows only photos that were open once: page through the album and back.
            for msg in [1102, 1103, 1104, HIKERS_VIEWER_MSG.0] {
                let controller = &mut harness.state_mut().controller;
                controller.open_history_media(HIKERS, MsgId(msg), None);
                run_for(&mut harness, Duration::from_millis(500), shot.pointer);
            }
        }
        if let Some(pos) = shot.click {
            run_for(&mut harness, Duration::from_millis(300), None);
            harness.hover_at(pos);
            harness.drag_at(pos);
            harness.step();
            harness.drop_at(pos);
            harness.step();
            harness.remove_cursor();
        }
        run_for(&mut harness, Duration::from_millis(2_000), shot.pointer);
        let picture = harness.render().expect("the window is drawn");
        assert_eq!(picture.dimensions(), (2880, 1800));
        let path = out.join(format!("{}.png", shot.name));
        picture.save(&path).expect("the picture is saved");
        println!("{}", path.display());
    }
}
