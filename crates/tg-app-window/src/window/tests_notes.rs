//! Notes over the chat and over the window are wrapped inside them (TGB-3481), and the emoji panel of
//! the send files box.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Rect, Vec2};
use egui_kittest::{Harness, HarnessBuilder};
use tg_app_core::core_types::window_types::{WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH};
use tg_app_history::history::file_entry::{ClipboardFiles, FileSources};

use super::controller::WindowController;
use crate::mock_session::MockSession;
use tg_app_core::stand_in::settings::ShellSettings;

#[derive(Debug)]
struct NoDesktop;

impl FileSources for NoDesktop {
    fn pick(&self, _media_only: bool) -> Vec<PathBuf> {
        Vec::new()
    }
    fn clipboard(&self) -> ClipboardFiles {
        ClipboardFiles::default()
    }
    fn pointer(&self) -> Option<(f64, f64)> {
        None
    }
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("not asked".to_owned())
    }
}

type Window = Harness<'static, WindowController>;

const SIZES: [(&str, Vec2); 2] = [
    ("1024", Vec2::new(1024.0, 768.0)),
    (
        "smallest",
        Vec2::new(WINDOW_MIN_WIDTH as f32, WINDOW_MIN_HEIGHT as f32),
    ),
];

fn window(size: Vec2) -> Window {
    let mut controller = WindowController::with_session(
        MockSession::new(true),
        ShellSettings::default(),
        std::env::temp_dir().join("rustgram_note_tests.json"),
    );
    controller.set_file_sources(Some(Arc::new(NoDesktop)));
    let mut window = HarnessBuilder::default()
        .with_size(size)
        .with_render_cursor(false)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, window: &mut WindowController| window.show(ui),
            controller,
        );
    for _ in 0..4 {
        window.step();
    }
    window
}

/// Where the text that begins with `start` is, and its number of lines.
fn note(window: &Window, start: &str) -> Option<(Rect, usize)> {
    window
        .output()
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text().starts_with(start) => {
                Some((text.visual_bounding_rect(), text.galley.rows.len()))
            }
            _ => None,
        })
}

/// Drops a folder with a long name on the open chat and waits for the note about it.
fn file_note(window: &mut Window) -> (Rect, usize) {
    let dir = tempfile::tempdir().expect("dir");
    let folder = dir
        .path()
        .join("Pictures of the harbour, the mountains and the long way home in the rain");
    std::fs::create_dir(&folder).expect("folder");
    window.input_mut().dropped_files = vec![Arc::new(Dropped(folder))];
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        window.step();
        if let Some(found) = note(window, "\u{201c}Pictures") {
            return found;
        }
        assert!(Instant::now() < deadline, "no note");
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn a_long_note_is_wrapped_inside_the_chat_and_the_window() {
    for (name, size) in SIZES {
        let mut window = window(size);
        let chat = window.state().main_widget().history().last_compose_rect();
        assert!(chat.width() > 0.0, "a chat is open");
        let (place, lines) = file_note(&mut window);
        assert!(lines > 1, "{name}: wrapped");
        assert!(
            place.left() >= chat.left() && place.right() <= chat.right(),
            "{name}: {place} is not inside the chat {chat}"
        );
        assert!(place.top() >= 0.0 && place.bottom() <= size.y, "{name}");

        let long = "A note of the window itself with ".to_owned() + &"many words ".repeat(20);
        window.state_mut().show_toast(long);
        window.step();
        window.step();
        let (place, lines) = note(&window, "A note of the window").expect("the note");
        assert!(lines > 1, "{name}: wrapped");
        assert!(
            place.left() >= 0.0 && place.right() <= size.x && place.width() <= 480.0,
            "{name}: {place}"
        );
    }
}

/// Drops a photo on the open chat and opens the emoji panel of the box.
fn box_with_emoji_panel(window: &mut Window, dir: &Path) {
    let photo = dir.join("harbour.jpg");
    image::RgbImage::from_pixel(640, 480, image::Rgb([40, 90, 160]))
        .save(&photo)
        .expect("photo");
    window.input_mut().dropped_files = vec![Arc::new(Dropped(photo))];
    let deadline = Instant::now() + Duration::from_secs(20);
    while history(window).files_emoji_button().is_none() {
        assert!(Instant::now() < deadline, "no box");
        window.step();
        std::thread::sleep(Duration::from_millis(3));
    }
    for _ in 0..30 {
        window.step();
    }
    let button = history(window).files_emoji_button().expect("the button");
    click(window, button.center());
}

fn history(window: &Window) -> &tg_app_history::history::HistoryWidget {
    window.state().main_widget().history()
}

fn click(window: &mut Window, pos: egui::Pos2) {
    window.hover_at(pos);
    window.step();
    window.drag_at(pos);
    window.step();
    window.drop_at(pos);
    for _ in 0..30 {
        window.step();
    }
}

fn emoji_panel(window: &Window) -> Option<Rect> {
    let id = egui::Id::unique("tg_tabbed_panel_area");
    let shown = window.ctx.memory(|m| {
        m.areas()
            .is_visible(&egui::LayerId::new(egui::Order::Foreground, id))
    });
    shown
        .then(|| window.ctx.memory(|m| m.area_rect(id)))
        .flatten()
}

fn escape(window: &mut Window) {
    window.key_press(egui::Key::Escape);
    for _ in 0..30 {
        window.step();
    }
}

#[test]
fn the_emoji_button_of_the_send_box_writes_into_its_caption() {
    for (name, size) in SIZES {
        let dir = tempfile::tempdir().expect("dir");
        let mut window = window(size);
        box_with_emoji_panel(&mut window, dir.path());
        let panel = emoji_panel(&window).unwrap_or_else(|| panic!("{name}: no panel"));
        let inside = Rect::from_min_size(egui::Pos2::ZERO, size);
        assert!(inside.intersects(panel), "{name}: {panel}");
        // Somewhere in the first rows of the panel is an emoji.
        let place = panel.min + Vec2::new(40.0, 110.0);
        click(&mut window, place);
        let caption = history(&window)
            .attach_box()
            .expect("the box stays")
            .caption
            .clone();
        assert!(!caption.is_empty(), "{name}: nothing in the caption");

        escape(&mut window);
        assert_eq!(emoji_panel(&window), None, "{name}: the panel goes first");
        assert!(history(&window).is_attach_box_open(), "{name}: not the box");
        let peer = |window: &Window| {
            let session = window.state().session();
            session.map(super::session_controller::SessionController::active_peer)
        };
        let before = peer(&window);
        escape(&mut window);
        assert!(!history(&window).is_attach_box_open(), "{name}");
        assert_eq!(peer(&window), before, "{name}: the chat stays");
    }
}

/// The box is a page over the window itself: it still takes files (`SendFilesBox::addFiles`).
#[test]
fn a_second_file_goes_into_the_open_send_box() {
    let dir = tempfile::tempdir().expect("dir");
    let mut window = window(Vec2::new(1024.0, 768.0));
    let count = |window: &Window| {
        let files = history(window).attach_box();
        files.map_or(0, |files| files.candidates.len())
    };
    for (name, wanted) in [("harbour.jpg", 1), ("mountain.jpg", 2)] {
        let photo = dir.path().join(name);
        image::RgbImage::from_pixel(640, 480, image::Rgb([40, 90, 160]))
            .save(&photo)
            .expect("photo");
        window.input_mut().dropped_files = vec![Arc::new(Dropped(photo))];
        let deadline = Instant::now() + Duration::from_secs(5);
        while count(&window) < wanted {
            assert!(Instant::now() < deadline, "{name} is not in the box");
            window.step();
            std::thread::sleep(Duration::from_millis(3));
        }
        for _ in 0..30 {
            window.step();
        }
    }
}

/// Writes `note_<size>.png` and `emoji_panel_<size>.png` to `$TGFORK_SHOTS_DIR`.
#[test]
#[ignore = "writes PNGs; run with TGFORK_SHOTS_DIR set"]
fn note_shots() {
    let Some(out) = std::env::var_os("TGFORK_SHOTS_DIR").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).expect("shots dir");
    for (name, size) in SIZES {
        let mut window = window(size);
        let _ = file_note(&mut window);
        let picture = window.render().expect("render");
        picture
            .save(out.join(format!("note_{name}.png")))
            .expect("save");
        let dir = tempfile::tempdir().expect("dir");
        let mut window = self::window(size);
        box_with_emoji_panel(&mut window, dir.path());
        window
            .render()
            .expect("render")
            .save(out.join(format!("emoji_panel_{name}.png")))
            .expect("save");
    }
}
