//! The look of the send files box and what its controls do.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Key, Modifiers, Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, HarnessBuilder};
use tg_app_core::history::backend::{HistoryMedia, SendMessageExtended};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;
use tg_app_info::boxes::self_destruct::MediaTtlPreset;

use super::HistoryWidget;
use super::attach_files::list_files;
use super::compose_boxes::AttachFilesBoxState;
use super::tests_user_errors::{FailingBackend, backend};

struct Chat {
    widget: HistoryWidget,
    backend: FailingBackend,
    palette: Palette,
}

type Window = Harness<'static, Chat>;

struct Screen {
    size: Vec2,
    density: f32,
    night: bool,
}

const DAY: Screen = Screen {
    size: vec2(640.0, 720.0),
    density: 1.0,
    night: false,
};

fn window(screen: &Screen, files: AttachFilesBoxState) -> Window {
    let palette = if screen.night {
        Palette::night()
    } else {
        Palette::day()
    };
    let mut window = HarnessBuilder::default()
        .with_size(screen.size)
        .with_pixels_per_point(screen.density)
        .with_render_cursor(false)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, chat: &mut Chat| {
                let _ = chat.widget.show_with_backend(
                    ui,
                    PeerId::from_user(1001),
                    &mut chat.backend,
                    false,
                    false,
                    true,
                    &chat.palette.clone(),
                    &tg_app_core::stand_in::strings::EnglishStrings,
                );
            },
            Chat {
                widget: HistoryWidget::new(),
                backend: backend().0,
                palette,
            },
        );
    window.step();
    window.state_mut().widget.attach_box = Some(files);
    ready(&mut window);
    window
}

fn files_of(window: &mut Window) -> &mut AttachFilesBoxState {
    window.state_mut().widget.attach_box_mut().expect("the box")
}

/// Shows frames until the files are read and the box is laid out.
fn ready(window: &mut Window) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        window.step();
        let files = files_of(window);
        if files.shown && !files.checks.is_reading() {
            break;
        }
        assert!(Instant::now() < deadline, "the files are not read");
        std::thread::sleep(Duration::from_millis(3));
    }
    for _ in 0..3 {
        window.step();
    }
}

fn showcase(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/showcase/photos");
    root.canonicalize().expect("showcase photos").join(name)
}

fn photos(names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| showcase(&format!("{name}.jpg")))
        .collect()
}

/// The photo in twice its size: "High Quality" is for photos of more than 1280 pixels.
fn enlarged(dir: &Path, name: &str) -> PathBuf {
    let photo = image::open(showcase(&format!("{name}.jpg"))).expect("photo");
    let (w, h) = (photo.width() * 2, photo.height() * 2);
    let path = dir.join(format!("{name}.jpg"));
    let large = photo.resize(w, h, image::imageops::FilterType::Triangle);
    large.save(&path).expect("large photo");
    path
}

fn file(dir: &Path, name: &str, size: usize) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, vec![7; size]).expect("file");
    path
}

fn box_with(paths: Vec<PathBuf>) -> AttachFilesBoxState {
    AttachFilesBoxState::with_files(list_files(paths, false), false, false)
}

/// Presses the control `label`, the last one if there are more: the box is over the chat.
fn press(window: &mut Window, label: &str) {
    window
        .get_all_by_label(label)
        .last()
        .unwrap_or_else(|| panic!("no {label}"))
        .click();
    for _ in 0..3 {
        window.step();
    }
}

/// Chooses a row of the menu under the three dots.
fn choose(window: &mut Window, label: &str) {
    press(window, "Send options");
    press(window, label);
}

fn place(window: &Window, label: &str) -> Rect {
    let found = window.get_all_by_label(label).last();
    found.unwrap_or_else(|| panic!("no {label}")).rect()
}

fn names(window: &mut Window) -> Vec<String> {
    let name = |path: &str| {
        Path::new(path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    };
    files_of(window)
        .prepared
        .files
        .iter()
        .map(|f| name(&f.path))
        .collect()
}

fn sent(window: &mut Window) -> Vec<SendMessageExtended> {
    press(window, "Send");
    let deadline = Instant::now() + Duration::from_secs(20);
    while window.state().widget.is_attach_box_open() {
        assert!(Instant::now() < deadline, "the files do not go");
        window.step();
        std::thread::sleep(Duration::from_millis(3));
    }
    window.state().backend.requests.clone()
}

// --- Sizes -------------------------------------------------------------------------------------

/// The numbers are from the style files of Telegram Desktop (dev, ee5819b), written out here so that a
/// change of the generated styles does not change them too.
#[test]
fn the_sizes_are_those_of_telegram_desktop() {
    let mut window = window(&DAY, box_with(photos(&["alps_autumn"])));
    let picture = place(&window, "alps_autumn.jpg");
    // boxWideWidth 364, sendMediaPreviewSize 308, boxPhotoPadding.left 28.
    let left = (640.0 - 364.0) / 2.0;
    assert_eq!((picture.left(), picture.width()), (left + 28.0, 308.0));
    // 1200x800 pixels: 308 * 800 / 1200.
    assert_eq!(picture.height(), 205.0);
    // boxTopMargin 8 + boxTitleHeight 48 over the picture.
    let top = picture.top() - 56.0;
    let title = place(&window, "Send an image");
    assert_eq!((title.left(), title.top()), (left + 28.0, top + 13.0));
    // defaultComposeFilesMenu 48x54 in the corner.
    let dots = place(&window, "Send options");
    assert_eq!(
        dots,
        Rect::from_min_size(pos2(left + 364.0 - 48.0, top), vec2(48.0, 54.0))
    );
    // sendBoxAlbumGroupSize 48x26, 5 from the top and the right.
    let more = place(&window, "Options of alps_autumn.jpg");
    let cross = place(&window, "Remove alps_autumn.jpg");
    assert_eq!(
        more.min,
        pos2(picture.right() - 5.0 - 48.0, picture.top() + 5.0)
    );
    assert_eq!(
        cross.max,
        pos2(picture.right() - 5.0, picture.top() + 5.0 + 26.0)
    );
    // boxPhotoCaptionSkip 8, heightMin 55, buttonPadding 10, buttonHeight 34.
    let send = place(&window, "Send");
    assert_eq!(send.top(), picture.bottom() + 8.0 + 55.0 + 10.0);
    assert_eq!((send.height(), send.right()), (34.0, left + 364.0 - 10.0));
    let cancel = place(&window, "Cancel");
    assert_eq!(send.left() - cancel.right(), 6.0);
    assert_eq!(place(&window, "Add").left(), left + 10.0);
    // boxAttachEmoji 30x30 at boxAttachEmojiTop 20.
    let emoji = files_of(&mut window)
        .look
        .emoji_button()
        .expect("the emoji button");
    let corner = pos2(picture.right() - 30.0, picture.bottom() + 8.0 + 20.0);
    assert_eq!(emoji, Rect::from_min_size(corner, vec2(30.0, 30.0)));
}

#[test]
fn rows_of_files_have_the_sizes_of_telegram_desktop() {
    let dir = tempfile::tempdir().expect("dir");
    let paths = vec![file(dir.path(), "a.pdf", 10), file(dir.path(), "b.pdf", 10)];
    let first = window(&DAY, box_with(paths));
    let (a, b) = (place(&first, "a.pdf"), place(&first, "b.pdf"));
    // attachPreviewLayout.thumbSize 44, sendMediaRowSkip 10.
    assert_eq!(
        (a.width(), a.height(), b.top() - a.top()),
        (308.0, 44.0, 54.0)
    );
    // editMediaButtonSize 32, skips 2 and 1, -1 between them.
    let (more, cross) = (
        place(&first, "Options of a.pdf"),
        place(&first, "Remove a.pdf"),
    );
    assert_eq!(cross.size(), vec2(32.0, 32.0));
    assert_eq!(
        (cross.right(), cross.top()),
        (a.right() - 1.0, a.top() + 2.0)
    );
    assert_eq!(more.right(), cross.left() + 1.0);

    let mut photos = window(&DAY, box_with(photos(&["alps_autumn", "cat_a"])));
    choose(&mut photos, "Send as documents");
    // attachPreviewThumbLayout.thumbSize 64.
    let (a, b) = (
        place(&photos, "alps_autumn.jpg"),
        place(&photos, "cat_a.jpg"),
    );
    assert_eq!((a.height(), b.top() - a.top()), (64.0, 74.0));
}

#[test]
fn the_box_fits_the_smallest_window_and_many_files_scroll() {
    let dir = tempfile::tempdir().expect("dir");
    let many = (0..40).map(|n| file(dir.path(), &format!("{n}.pdf"), 10));
    let screen = Screen {
        size: vec2(380.0, 480.0),
        ..DAY
    };
    let mut window = window(&screen, box_with(many.collect()));
    // Margins of 10 above and below (`defaultBox.margin`).
    assert_eq!(place(&window, "Send options").top(), 10.0);
    assert_eq!(place(&window, "Send").bottom(), 480.0 - 10.0 - 10.0);
    assert!(window.query_by_label("39.pdf").is_none(), "not painted yet");
    let middle = place(&window, "2.pdf").center();
    window.event(egui::Event::PointerMoved(middle));
    window.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -10_000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    for _ in 0..60 {
        window.step();
    }
    assert!(place(&window, "39.pdf").bottom() <= place(&window, "Send").top());
}

// --- What the controls do ----------------------------------------------------------------------

#[test]
fn the_title_says_what_is_sent() {
    let dir = tempfile::tempdir().expect("dir");
    let clip = dir.path().join("clip.mp4");
    tg_video::generate_test_clip(&clip, 320, 240, 10, 1_000, true).expect("clip");
    let pdf = file(dir.path(), "a.pdf", 10);
    let mut both = photos(&["cat_a"]);
    both.push(pdf.clone());
    for (paths, title) in [
        (photos(&["cat_a"]), "Send an image"),
        (photos(&["cat_a", "cat_b", "cat_c"]), "3 images selected"),
        (vec![clip], "Send a video file"),
        (vec![pdf], "Send as a file"),
        (both, "2 files selected"),
    ] {
        let window = window(&DAY, box_with(paths));
        let _ = place(&window, title);
    }
}

fn drag(window: &mut Window, from: Pos2, to: Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    window.event(egui::Event::PointerMoved(from));
    window.step();
    window.event(button(from, true));
    window.step();
    for part in 1..=8 {
        let at = from + (to - from) * (part as f32 / 8.0);
        window.event(egui::Event::PointerMoved(at));
        window.step();
    }
    window.event(button(to, false));
    for _ in 0..30 {
        window.step();
    }
}

#[test]
fn a_dragged_picture_goes_where_it_is_dropped_and_is_sent_there() {
    let names_before = ["alps_autumn", "golden_puppy", "tent_orange", "city_dusk"];
    let mut window = window(&DAY, box_with(photos(&names_before)));
    let label = |name: &str| format!("{name}.jpg");
    let from = place(&window, &label("alps_autumn"));
    let last = place(&window, &label("city_dusk"));
    let to = last.center() + vec2(last.width() / 4.0, 0.0);
    drag(&mut window, from.center(), to);
    let order = ["golden_puppy", "tent_orange", "city_dusk", "alps_autumn"];
    assert_eq!(names(&mut window), order);
    assert!(files_of(&mut window).active_editor.is_none(), "no click");

    // A small move brings it back to its place.
    let at = place(&window, &label("golden_puppy")).center();
    drag(&mut window, at, at + vec2(12.0, 4.0));
    assert_eq!(names(&mut window), order);

    let requests = sent(&mut window);
    let Some(HistoryMedia::Album(items)) = &requests[0].media else {
        panic!("not an album: {:?}", requests[0].media);
    };
    let sent: Vec<bool> = items
        .iter()
        .zip(order)
        .map(|(item, name)| item.label.ends_with(&label(name)))
        .collect();
    assert_eq!(sent, [true; 4]);
}

#[test]
fn a_click_on_a_picture_opens_the_editor_and_the_cross_removes_it() {
    let mut window = window(&DAY, box_with(photos(&["cat_a", "cat_b"])));
    press(&mut window, "Remove cat_a.jpg");
    assert_eq!(names(&mut window), ["cat_b"]);
    press(&mut window, "cat_b.jpg");
    let deadline = Instant::now() + Duration::from_secs(20);
    while files_of(&mut window).active_editor.is_none() {
        assert!(Instant::now() < deadline, "no editor");
        window.step();
        std::thread::sleep(Duration::from_millis(3));
    }
    files_of(&mut window).active_editor = None;
    window.step();
    window.step();
    press(&mut window, "Remove cat_b.jpg");
    let open = window.state().widget.is_attach_box_open();
    assert!(!open, "the box goes with its last file");
    assert!(window.state().backend.requests.is_empty());
}

#[test]
fn the_menu_changes_what_is_sent() {
    let dir = tempfile::tempdir().expect("dir");
    let paths = ["cat_a", "cat_b"].map(|name| enlarged(dir.path(), name));
    let mut window = window(&DAY, box_with(paths.to_vec()));
    files_of(&mut window).caption = "Cats".to_owned();
    choose(&mut window, "High Quality");
    choose(&mut window, "Hide with Spoiler");
    choose(&mut window, "Move Caption Up");
    // One of them without a spoiler.
    press(&mut window, "Options of cat_a.jpg");
    press(&mut window, "Hide with Spoiler");
    let requests = sent(&mut window);
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert!(request.large_photos && request.caption_above);
    assert!(!request.spoiler, "not all of them");
    assert_eq!(request.spoilers.len(), 1);
    assert!(request.spoilers[0].ends_with("cat_b.jpg"));
}

#[test]
fn a_timer_is_offered_to_one_person_only_and_goes_with_the_files() {
    let mut window = window(&DAY, box_with(photos(&["cat_a", "cat_b"])));
    choose(&mut window, "Group items");
    press(&mut window, "Send options");
    let row = place(&window, "Self-Destruct Timer").center();
    window.event(egui::Event::PointerMoved(row));
    window.step();
    window.step();
    press(&mut window, "View Once");
    let requests = sent(&mut window);
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r.ttl_seconds == Some(i32::MAX)));

    let mut files = box_with(photos(&["cat_a"]));
    files.timer_allowed = false;
    let mut look = AttachFilesBoxHarness::new(files);
    assert!(!look.menu_has("Self-Destruct Timer"));
    look.files.timer_allowed = true;
    assert!(look.menu_has("Self-Destruct Timer"));
}

/// The box alone, without the chat that sets what is allowed.
struct AttachFilesBoxHarness {
    files: AttachFilesBoxState,
}

impl AttachFilesBoxHarness {
    const fn new(files: AttachFilesBoxState) -> Self {
        Self { files }
    }

    fn menu_has(&self, label: &str) -> bool {
        self.files.box_menu_labels().iter().any(|l| l == label)
    }
}

#[test]
fn the_send_button_has_its_own_menu() {
    let mut window = window(&DAY, box_with(photos(&["cat_a"])));
    let found = window.get_all_by_label("Send").last().expect("Send");
    found.click_secondary();
    window.step();
    window.step();
    press(&mut window, "Send without sound");
    let deadline = Instant::now() + Duration::from_secs(20);
    while window.state().widget.is_attach_box_open() && Instant::now() < deadline {
        window.step();
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(window.state().backend.requests[0].silent);
}

#[test]
fn escape_closes_the_menu_first_and_enter_chooses_in_it() {
    let mut window = window(&DAY, box_with(photos(&["cat_a", "cat_b"])));
    press(&mut window, "Send options");
    window.key_press(Key::Escape);
    window.step();
    assert!(window.state().widget.is_attach_box_open());
    assert!(window.query_by_label("Group items").is_none());

    press(&mut window, "Send options");
    window.key_press(Key::ArrowDown);
    window.step();
    window.key_press(Key::Enter);
    window.step();
    window.step();
    assert!(
        window.state().widget.is_attach_box_open(),
        "nothing is sent"
    );
    assert!(!files_of(&mut window).way.send_images_as_photos());
    window.key_press(Key::Escape);
    window.step();
    assert!(!window.state().widget.is_attach_box_open());
}

#[test]
fn the_caption_has_lines_and_takes_emoji_at_the_cursor() {
    let mut window = window(&DAY, box_with(photos(&["cat_a"])));
    let low = place(&window, "Send").top() - place(&window, "cat_a.jpg").bottom();
    window.event(egui::Event::Text("ab".to_owned()));
    window.step();
    window.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    window.step();
    window.event(egui::Event::Text("cd".to_owned()));
    for _ in 0..4 {
        window.step();
    }
    assert_eq!(files_of(&mut window).caption, "ab\ncd");
    window.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    for _ in 0..4 {
        window.step();
    }
    let high = place(&window, "Send").top() - place(&window, "cat_a.jpg").bottom();
    assert!(high > low, "the field grows: {low}, {high}");
    window.key_press(Key::ArrowUp);
    window.key_press(Key::ArrowUp);
    window.step();
    window.step();
    let widget = &mut window.state_mut().widget;
    widget.insert_emoji_from_panel("\u{1F600}", 0);
    widget.insert_emoji_from_panel("\u{1F600}", 0);
    window.step();
    window.step();
    window.event(egui::Event::Text("!".to_owned()));
    window.step();
    let caption = files_of(&mut window).caption.clone();
    let first = caption.lines().next().expect("a line");
    assert!(first.contains("\u{1F600}\u{1F600}!"), "{caption:?}");
    assert_eq!(window.state_mut().widget.compose_mut().text, "");
}

#[test]
fn only_too_many_characters_are_counted() {
    let mut files = box_with(photos(&["cat_a"]));
    files.caption = "x".repeat(1_030);
    let shown = |window: &Window, text: &str| {
        window.output().shapes.iter().any(
            |clipped| matches!(&clipped.shape, egui::Shape::Text(t) if t.galley.text() == text),
        )
    };
    let mut window = window(&DAY, files);
    assert!(shown(&window, "-6"));
    files_of(&mut window).caption.truncate(1_024);
    window.step();
    window.step();
    assert!(!shown(&window, "-6") && !shown(&window, "-0"));
}

// --- Pictures ----------------------------------------------------------------------------------

/// Writes the states of the box to `$TGFORK_SHOTS_DIR`.
#[test]
#[ignore = "writes PNGs; run with TGFORK_SHOTS_DIR set"]
fn send_box_shots() {
    let Some(out) = std::env::var_os("TGFORK_SHOTS_DIR").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).expect("shots dir");
    let dir = tempfile::tempdir().expect("dir");
    let clip = dir.path().join("Harbour at night.mp4");
    tg_video::generate_test_clip(&clip, 640, 360, 10, 4_000, true).expect("clip");
    let save = |window: &mut Window, name: &str| {
        for _ in 0..12 {
            window.step();
        }
        let picture = window.render().expect("render");
        picture.save(out.join(format!("{name}.png"))).expect("save");
    };
    let night = Screen { night: true, ..DAY };
    let sharp = Screen {
        density: 2.0,
        ..DAY
    };
    let album = || {
        photos(&[
            "alps_autumn",
            "golden_puppy",
            "tent_orange",
            "city_dusk",
            "cat_a",
        ])
    };

    for (screen, name) in [
        (&DAY, "photo"),
        (&night, "photo_night"),
        (&sharp, "photo_2x"),
    ] {
        let mut window = window(screen, box_with(photos(&["alps_autumn"])));
        save(&mut window, name);
    }
    let mut tall = window(&DAY, box_with(photos(&["cat_a"])));
    files_of(&mut tall).caption = "She sleeps like this every day".to_owned();
    save(&mut tall, "photo_tall_caption");
    let mut video = window(&DAY, box_with(vec![clip.clone()]));
    save(&mut video, "video");
    let large = || box_with(vec![enlarged(dir.path(), "alps_autumn")]);
    let mut quality = window(&sharp, large());
    files_of(&mut quality).way.set_send_large_photos(true);
    save(&mut quality, "high_quality_2x");
    let mut veiled = window(&sharp, large());
    files_of(&mut veiled).spoiler = true;
    files_of(&mut veiled).ttl_preset = MediaTtlPreset::Seconds(10);
    files_of(&mut veiled).way.set_send_large_photos(true);
    save(&mut veiled, "spoiler_timer_hd_2x");

    for (screen, name) in [
        (&DAY, "album"),
        (&night, "album_night"),
        (&sharp, "album_2x"),
    ] {
        let mut window = window(screen, box_with(album()));
        files_of(&mut window).caption = "From the weekend".to_owned();
        save(&mut window, name);
    }
    let mut once = window(&DAY, box_with(album()));
    files_of(&mut once).ttl_preset = MediaTtlPreset::ViewOnce;
    files_of(&mut once)
        .spoilers
        .insert(showcase("golden_puppy.jpg").to_string_lossy().into_owned());
    save(&mut once, "album_view_once_one_spoiler");
    let mut single = window(&DAY, box_with(album()));
    files_of(&mut single).way.set_group_files(false);
    save(&mut single, "not_grouped");
    for (screen, name) in [(&DAY, "as_files"), (&night, "as_files_night")] {
        let mut window = window(screen, box_with(album()));
        files_of(&mut window).way.set_send_images_as_photos(false);
        save(&mut window, name);
    }

    let mixed = |dir: &Path| {
        let mut paths = photos(&["mountains_rest", "dog_licking"]);
        paths.push(clip.clone());
        paths.push(file(dir, "Budget.pdf", 340_000));
        paths.push(file(
            dir,
            "Minutes of the very long meeting about the new harbour building, final version 3.docx",
            48_200,
        ));
        paths
    };
    let mut files = window(&DAY, box_with(mixed(dir.path())));
    save(&mut files, "mixed");
    let mut one = window(
        &DAY,
        box_with(vec![file(dir.path(), "Budget.pdf", 340_000)]),
    );
    save(&mut one, "file");

    let many = (1..=24).map(|n| file(dir.path(), &format!("Scan {n:02}.pdf"), n * 21_000));
    let mut many = window(&DAY, box_with(many.collect()));
    save(&mut many, "many");
    let small = Screen {
        size: vec2(380.0, 480.0),
        ..DAY
    };
    let mut small = window(&small, box_with(album()));
    files_of(&mut small).caption = "In the smallest window".to_owned();
    save(&mut small, "smallest");
    let mut files = box_with(photos(&["river_dusk"]));
    files.caption = "We walked along the river until it was dark. ".repeat(24);
    let mut long = window(&DAY, files);
    save(&mut long, "caption_too_long");

    for (screen, name) in [(&DAY, "menu"), (&night, "menu_night")] {
        let mut files = box_with(album());
        files.caption = "From the weekend".to_owned();
        files.spoiler = true;
        let mut window = window(screen, files);
        press(&mut window, "Send options");
        let row = place(&window, "Self-Destruct Timer").center();
        window.event(egui::Event::PointerMoved(row));
        save(&mut window, name);
    }
    let mut files = box_with(album());
    files.caption = "From the weekend".to_owned();
    let mut send = window(&DAY, files);
    let button = send.get_all_by_label("Send").last().expect("Send");
    button.click_secondary();
    save(&mut send, "menu_send");
    let mut covered = window(&DAY, box_with(vec![clip]));
    press(&mut covered, "Options of Harbour at night.mp4");
    save(&mut covered, "menu_video");
    let mut held = window(&DAY, box_with(album()));
    let from = place(&held, "alps_autumn.jpg").center();
    held.event(egui::Event::PointerMoved(from));
    held.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    held.step();
    let to = place(&held, "tent_orange.jpg").center();
    for part in 1..=6 {
        held.event(egui::Event::PointerMoved(
            from + (to - from) * (part as f32 / 6.0),
        ));
        held.step();
    }
    save(&mut held, "drag");
}
