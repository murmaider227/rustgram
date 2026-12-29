//! Files come into a chat through the file dialog, drag and drop and the clipboard, in every place that
//! takes files, and leave it as the person said. The system behind it is [`Desktop`].

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, HarnessBuilder};
use tg_app_core::history::backend::{HistoryBackend as _, HistoryMedia, SendMessageExtended};
use tg_app_core::history::file_sending::FileSendRights;
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{MsgId, PeerId};

use super::HistoryWidget;
use super::file_entry::{ClipboardFiles, FilePlace, FileSources};
use super::mock_ext::{
    DEMO_CHANNEL_PEER_ID, DEMO_CHANNEL_POST_ID, DEMO_FORUM_PEER_ID, DEMO_SAVED_PEER_ID,
};
use super::sections_ui::HistorySectionKind;
use super::tests_user_errors::{FailingBackend, backend};

/// A dialog, a clipboard and a pointer that say what the test wants.
#[derive(Debug, Default)]
struct Desktop {
    picks: Mutex<Vec<PathBuf>>,
    clipboard: Mutex<ClipboardFiles>,
    pointer: Mutex<Option<(f64, f64)>>,
    /// Dialog and clipboard answer only after this, if it is set.
    gate: Mutex<Option<Receiver<()>>>,
    /// The filters and threads of the dialogs that were opened.
    dialogs: Mutex<Vec<(bool, ThreadId)>>,
    pastes: Mutex<Vec<ThreadId>>,
}

fn locked<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desktop {
    fn wait(&self) {
        if let Some(gate) = locked(&self.gate).take() {
            let _ = gate.recv_timeout(Duration::from_secs(20));
        }
    }
}

impl FileSources for Desktop {
    fn pick(&self, media_only: bool) -> Vec<PathBuf> {
        locked(&self.dialogs).push((media_only, std::thread::current().id()));
        self.wait();
        locked(&self.picks).clone()
    }

    fn clipboard(&self) -> ClipboardFiles {
        locked(&self.pastes).push(std::thread::current().id());
        self.wait();
        locked(&self.clipboard).clone()
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        *locked(&self.pointer)
    }
}

struct Chat {
    widget: HistoryWidget,
    backend: FailingBackend,
    peer: PeerId,
}

type Window = Harness<'static, Chat>;

fn window(peer: PeerId) -> (Window, Arc<Desktop>) {
    let desktop = Arc::new(Desktop::default());
    let mut chat = Chat {
        widget: HistoryWidget::new(),
        backend: backend().0,
        peer,
    };
    chat.widget
        .set_file_sources(Some(Arc::clone(&desktop) as Arc<dyn FileSources>));
    (window_of(chat), desktop)
}

fn window_of(chat: Chat) -> Window {
    let mut window = HarnessBuilder::default()
        .with_size(Vec2::new(900.0, 900.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .renderer(tg_test_support::serialized_wgpu_renderer())
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, chat: &mut Chat| {
                let _ = chat.widget.show_with_backend(
                    ui,
                    chat.peer,
                    &mut chat.backend,
                    false,
                    false,
                    true,
                    &tg_app_core::stand_in::theme::Palette::day(),
                    &tg_app_core::stand_in::strings::EnglishStrings,
                );
            },
            chat,
        );
    window.step();
    window.step();
    window
}

fn chat() -> (Window, Arc<Desktop>) {
    window(PeerId::from_user(1001))
}

/// Shows frames until `done`, as the app does while something happens in the background.
fn until(window: &mut Window, what: &str, done: impl Fn(&Chat) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(window.state()) {
        assert!(
            Instant::now() < deadline,
            "{what}; the note says {:?}",
            window.state().widget.active_toast()
        );
        window.step();
        std::thread::sleep(Duration::from_millis(3));
    }
    window.step();
}

fn names(window: &Window) -> Vec<String> {
    let files = window.state().widget.attach_box().expect("the box");
    files
        .candidates
        .iter()
        .map(|f| {
            Path::new(&f.path)
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

fn box_opens(window: &mut Window) {
    until(window, "the box opens", |c| c.widget.is_attach_box_open());
}

fn note(window: &mut Window) -> String {
    until(window, "a note", |c| c.widget.active_toast().is_some());
    window
        .state()
        .widget
        .active_toast()
        .unwrap_or_default()
        .to_owned()
}

fn files_are_read(window: &mut Window) {
    until(window, "the files are read", |c| {
        c.widget
            .attach_box()
            .is_none_or(|files| !files.checks.is_reading())
    });
}

/// Presses the button `label`, the last one if there are more: the box is over the chat.
fn press(window: &mut Window, label: &str) {
    // The box is laid out again after a change, also when its files are read, and moves with its size.
    files_are_read(window);
    for _ in 0..3 {
        window.step();
    }
    window
        .get_all_by_label(label)
        .last()
        .unwrap_or_else(|| panic!("no {label}"))
        .click();
    window.step();
    window.step();
}

/// Chooses a row of the menu under the three dots.
fn choose(window: &mut Window, label: &str) {
    press(window, "Send options");
    press(window, label);
}

/// Chooses the editor in the menu of the first photo.
fn open_editor(window: &mut Window) {
    let key = window
        .state()
        .widget
        .attach_box()
        .expect("the box")
        .prepared
        .files[0]
        .path
        .clone();
    let name = key.rsplit(['/', '\\']).next().unwrap_or(&key).to_owned();
    press(window, &format!("Options of {name}"));
    press(window, &tg_lang::tr::lng_context_draw());
}

fn send(window: &mut Window) -> Vec<SendMessageExtended> {
    let before = window.state().backend.requests.len();
    press(window, "Send");
    until(window, "the files go", |c| !c.widget.is_attach_box_open());
    window.state().backend.requests[before..].to_vec()
}

fn photo(dir: &Path, name: &str, size: (u32, u32)) -> PathBuf {
    let path = dir.join(name);
    image::RgbImage::from_fn(size.0, size.1, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
    })
    .save(&path)
    .expect("photo");
    path
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("file");
    path
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        panic!("the bytes of a dropped file are read on the window's thread")
    }
}

fn hover(window: &mut Window, paths: &[PathBuf]) {
    window.input_mut().hovered_files = paths
        .iter()
        .map(|path| egui::HoveredFile {
            path: Some(path.clone()),
            ..egui::HoveredFile::default()
        })
        .collect();
    until(window, "the drop areas", |c| {
        c.widget.desk.entry.drag_known()
    });
}

fn drop_files(window: &mut Window, paths: &[PathBuf]) {
    window.input_mut().hovered_files.clear();
    window.input_mut().dropped_files = paths
        .iter()
        .map(|path| Arc::new(Dropped(path.clone())) as _)
        .collect();
    window.step();
    window.input_mut().dropped_files.clear();
}

fn documents(request: &SendMessageExtended) -> Vec<String> {
    request
        .media
        .iter()
        .chain(&request.more_files)
        .map(|media| match media {
            HistoryMedia::Document(file) => Path::new(&file.file_name)
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned(),
            other => panic!("not a file: {other:?}"),
        })
        .collect()
}

// --- The file dialog ---------------------------------------------------------------------------

#[test]
fn the_attach_button_opens_the_dialog_and_the_files_go_in_order() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, desktop) = chat();
    *locked(&desktop.picks) = vec![
        photo(dir.path(), "b.jpg", (800, 600)),
        photo(dir.path(), "a.png", (300, 400)),
        file(dir.path(), "notes.txt", b"text"),
    ];
    window.state_mut().widget.compose_mut().text = "Our holiday".to_owned();
    press(&mut window, "Attach");
    box_opens(&mut window);
    assert_eq!(names(&window), ["b.jpg", "a.png", "notes.txt"]);
    let asked: Vec<bool> = locked(&desktop.dialogs).iter().map(|(m, _)| *m).collect();
    assert_eq!(asked, [false], "all files, not only photos");

    let sent = send(&mut window);
    assert_eq!(sent.len(), 2, "an album and a file");
    let Some(HistoryMedia::Album(items)) = &sent[0].media else {
        panic!("not an album: {:?}", sent[0].media);
    };
    let sizes: Vec<_> = items.iter().map(|i| (i.width, i.height)).collect();
    assert_eq!(sizes, [(800, 600), (300, 400)], "the pictures were read");
    assert_eq!(sent[0].text.text, "Our holiday", "the field is the caption");
    assert_eq!(documents(&sent[1]), ["notes.txt"]);
    assert_eq!(window.state_mut().widget.compose_mut().text, "");
}

#[test]
fn a_dialog_that_is_open_does_not_stop_the_window_and_opens_once() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, desktop) = chat();
    let (open, gate) = channel();
    *locked(&desktop.gate) = Some(gate);
    *locked(&desktop.picks) = vec![file(dir.path(), "a.txt", b"a")];
    press(&mut window, "Attach");
    let since = Instant::now();
    for _ in 0..5 {
        press(&mut window, "Attach");
    }
    assert!(since.elapsed() < Duration::from_secs(15), "frames go on");
    assert!(!window.state().widget.is_attach_box_open());
    open.send(()).expect("the dialog waits");
    box_opens(&mut window);
    let dialogs = locked(&desktop.dialogs).clone();
    assert_eq!(dialogs.len(), 1, "one dialog at a time");
    assert_ne!(dialogs[0].1, std::thread::current().id());
}

#[test]
fn the_menu_sends_photos_as_photos_or_as_files() {
    let dir = tempfile::tempdir().expect("dir");
    let path = photo(dir.path(), "a.jpg", (640, 480));
    for (label, as_photos) in [("Photo or video", true), ("File", false)] {
        let (mut window, desktop) = chat();
        *locked(&desktop.picks) = vec![path.clone()];
        window
            .get_all_by_label("Attach")
            .last()
            .expect("the button")
            .click_secondary();
        window.step();
        window.step();
        press(&mut window, label);
        box_opens(&mut window);
        assert_eq!(locked(&desktop.dialogs)[0].0, as_photos, "the filter");
        let sent = send(&mut window);
        if as_photos {
            assert!(matches!(sent[0].media, Some(HistoryMedia::Photo(_))));
        } else {
            assert_eq!(documents(&sent[0]), ["a.jpg"]);
        }
    }
}

#[test]
fn a_cancelled_dialog_changes_nothing_and_add_brings_more() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, desktop) = chat();
    press(&mut window, "Attach");
    for _ in 0..20 {
        window.step();
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(!window.state().widget.is_attach_box_open());
    assert_eq!(window.state().widget.active_toast(), None);

    *locked(&desktop.picks) = vec![file(dir.path(), "a.txt", b"a")];
    press(&mut window, "Attach");
    box_opens(&mut window);
    assert!(
        window.query_by_label_contains("Sample").is_none(),
        "no sample files"
    );
    *locked(&desktop.picks) = vec![file(dir.path(), "b.txt", b"b")];
    press(&mut window, "Add");
    until(&mut window, "the second file", |c| {
        c.widget
            .attach_box()
            .is_some_and(|b| b.candidates.len() == 2)
    });
    let sent = send(&mut window);
    assert_eq!(documents(&sent[0]), ["a.txt", "b.txt"], "one album");
}

#[test]
fn replace_puts_another_file_in_the_same_place() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, desktop) = chat();
    let paths = ["a.txt", "b.txt", "c.txt"].map(|name| file(dir.path(), name, b"text"));
    drop_files(&mut window, &paths);
    box_opens(&mut window);
    *locked(&desktop.picks) = vec![photo(dir.path(), "new.jpg", (640, 480))];
    press(&mut window, "Options of b.txt");
    press(&mut window, "Replace attachment");
    until(&mut window, "the new file", |c| {
        let files = c.widget.attach_box().expect("the box");
        files.candidates[1].path.ends_with("new.jpg")
    });
    assert_eq!(names(&window), ["a.txt", "new.jpg", "c.txt"]);

    // A file that may not go there changes nothing.
    window.state_mut().backend.rights.files = Some("No files here.".to_owned());
    *locked(&desktop.picks) = vec![file(dir.path(), "other.txt", b"text")];
    press(&mut window, "Options of new.jpg");
    press(&mut window, "Replace attachment");
    assert_eq!(note(&mut window), "No files here.");
    assert_eq!(names(&window), ["a.txt", "new.jpg", "c.txt"]);
}

#[test]
fn demo_mode_keeps_its_samples() {
    let chat = Chat {
        widget: HistoryWidget::new(),
        backend: backend().0,
        peer: PeerId::from_user(1001),
    };
    let mut window = window_of(chat);
    press(&mut window, "Attach");
    press(&mut window, "Photo, Video or File...");
    let files = window.state().widget.attach_box().expect("the box");
    assert!(files.samples);
}

// --- Drag and drop -----------------------------------------------------------------------------

#[test]
fn the_area_decides_between_photos_and_files() {
    let dir = tempfile::tempdir().expect("dir");
    let path = photo(dir.path(), "a.jpg", (640, 480));
    for (y, as_photos) in [(100.0, false), (700.0, true)] {
        let (mut window, desktop) = chat();
        window
            .input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .inner_rect = Some(egui::Rect::from_min_size(
            egui::pos2(50.0, 40.0),
            egui::vec2(900.0, 900.0),
        ));
        *locked(&desktop.pointer) = Some((450.0 + 50.0, y + 40.0));
        hover(&mut window, std::slice::from_ref(&path));
        drop_files(&mut window, std::slice::from_ref(&path));
        box_opens(&mut window);
        let sent = send(&mut window);
        assert_eq!(
            matches!(sent[0].media, Some(HistoryMedia::Photo(_))),
            as_photos,
            "at {y}: {:?}",
            sent[0].media
        );
    }
}

#[test]
fn photos_dropped_before_the_areas_are_there_go_as_photos() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, desktop) = chat();
    let root = window.input_mut().viewports.entry(egui::ViewportId::ROOT);
    root.or_default().inner_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(900.0, 900.0),
    ));
    *locked(&desktop.pointer) = Some((450.0, 100.0));
    drop_files(&mut window, &[photo(dir.path(), "a.jpg", (640, 480))]);
    box_opens(&mut window);
    let sent = send(&mut window);
    assert!(matches!(sent[0].media, Some(HistoryMedia::Photo(_))));
}

#[test]
fn files_dropped_on_the_open_box_are_added() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    drop_files(&mut window, &[file(dir.path(), "a.txt", b"a")]);
    box_opens(&mut window);
    drop_files(&mut window, &[file(dir.path(), "b.txt", b"b")]);
    until(&mut window, "the second file", |c| {
        c.widget
            .attach_box()
            .is_some_and(|b| b.candidates.len() == 2)
    });
    assert_eq!(names(&window), ["a.txt", "b.txt"]);
}

#[test]
fn folders_and_empty_files_are_left_out_with_a_note() {
    let dir = tempfile::tempdir().expect("dir");
    let folder = dir.path().join("Pictures");
    std::fs::create_dir(&folder).expect("folder");
    let (mut window, _) = chat();
    drop_files(&mut window, std::slice::from_ref(&folder));
    let text = note(&mut window);
    assert!(
        text.contains("Pictures") && text.contains("folder"),
        "{text}"
    );
    assert!(!window.state().widget.is_attach_box_open());

    let (mut window, _) = chat();
    let empty = file(dir.path(), "empty.txt", b"");
    drop_files(&mut window, &[empty, file(dir.path(), "a.txt", b"a")]);
    box_opens(&mut window);
    assert_eq!(names(&window), ["a.txt"], "the good one stays");
    let text = note(&mut window);
    assert!(text.contains("empty.txt"), "{text}");
    let shown = dir.path().to_string_lossy().into_owned();
    assert!(!text.contains(&shown), "no folder names in notes: {text}");
}

#[test]
fn files_over_the_limit_are_refused_without_and_taken_with_premium() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("big.bin");
    // Three gigabytes that take no room on the disk.
    std::fs::File::create(&path)
        .and_then(|f| f.set_len(3 * 1024 * 1024 * 1024))
        .expect("big file");
    let (mut window, _) = chat();
    drop_files(&mut window, std::slice::from_ref(&path));
    let text = note(&mut window);
    assert!(
        text.contains("big.bin") && text.contains('2') && text.contains('4'),
        "{text}"
    );
    assert!(!window.state().widget.is_attach_box_open());

    let (mut window, _) = chat();
    window.state_mut().widget.set_is_premium(true);
    drop_files(&mut window, &[path]);
    box_opens(&mut window);
}

// --- The clipboard -----------------------------------------------------------------------------

fn paste(window: &mut Window, event: Option<Event>) {
    window
        .input_mut()
        .events
        .push(Event::ModifiersChanged(Modifiers::COMMAND));
    window.step();
    if let Some(event) = event {
        window.input_mut().events.push(event);
    }
    window.step();
    window.input_mut().events.push(Event::Key {
        key: Key::V,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    });
    window.step();
    window
        .input_mut()
        .events
        .push(Event::ModifiersChanged(Modifiers::NONE));
    window.step();
}

fn focus_field(window: &mut Window) {
    window.state_mut().widget.compose_mut().focus_requested = true;
    window.step();
    window.step();
}

#[test]
fn copied_files_are_pasted_even_when_the_system_tells_of_no_paste() {
    let dir = tempfile::tempdir().expect("dir");
    let path = file(dir.path(), "a.txt", b"a");
    let as_text = Event::Paste(path.to_string_lossy().into_owned());
    // Linux file managers offer the path as text too; Windows sends no event at all.
    for event in [Some(as_text), None] {
        let (mut window, desktop) = chat();
        locked(&desktop.clipboard).paths = vec![path.clone()];
        focus_field(&mut window);
        paste(&mut window, event);
        box_opens(&mut window);
        assert_eq!(names(&window), ["a.txt"]);
        assert_eq!(window.state_mut().widget.compose_mut().text, "");
        let pastes = locked(&desktop.pastes).clone();
        assert_eq!(pastes.len(), 1, "one paste");
        assert_ne!(pastes[0], std::thread::current().id());
    }
}

fn screenshot() -> Arc<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(320, 200, image::Rgba([10, 120, 200, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("png");
    Arc::new(png.into_inner())
}

#[test]
fn a_picture_in_the_clipboard_is_sent_and_its_text_comes_back_on_cancel() {
    let (mut window, desktop) = chat();
    let picture = screenshot();
    locked(&desktop.clipboard).picture = Some(Arc::clone(&picture));
    focus_field(&mut window);
    paste(&mut window, Some(Event::Paste("cell".to_owned())));
    box_opens(&mut window);
    assert_eq!(window.state_mut().widget.compose_mut().text, "");
    press(&mut window, "Cancel");
    window.step();
    assert_eq!(window.state_mut().widget.compose_mut().text, "cell");

    let (mut window, desktop) = chat();
    locked(&desktop.clipboard).picture = Some(Arc::clone(&picture));
    focus_field(&mut window);
    paste(&mut window, None);
    box_opens(&mut window);
    let sent = send(&mut window);
    let Some(HistoryMedia::Photo(photo)) = &sent[0].media else {
        panic!("not a photo: {:?}", sent[0].media);
    };
    assert_eq!((photo.width, photo.height), (320, 200));
    assert_eq!(sent[0].contents[0].path, photo.file_name);
    assert_eq!(sent[0].contents[0].bytes, picture);
}

#[test]
fn text_is_pasted_as_text_and_keys_typed_after_it_stay_after_it() {
    let (mut window, desktop) = chat();
    let (answer, gate) = channel();
    *locked(&desktop.gate) = Some(gate);
    focus_field(&mut window);
    paste(&mut window, Some(Event::Paste("pasted".to_owned())));
    window.input_mut().events.push(Event::Text("!".to_owned()));
    window.step();
    assert_eq!(window.state_mut().widget.compose_mut().text, "");
    answer.send(()).expect("the clipboard waits");
    until(&mut window, "the text", |c| {
        c.widget.compose.text == "pasted!"
    });
    assert!(!window.state().widget.is_attach_box_open());
}

#[test]
fn files_can_be_pasted_after_text() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, desktop) = chat();
    focus_field(&mut window);
    paste(&mut window, Some(Event::Paste("text".to_owned())));
    until(&mut window, "the text", |c| c.widget.compose.text == "text");
    locked(&desktop.clipboard).paths = vec![file(dir.path(), "a.txt", b"a")];
    // As on Windows, where copied files are no paste event.
    paste(&mut window, None);
    box_opens(&mut window);
    assert_eq!(names(&window), ["a.txt"]);
}

#[test]
fn enter_right_after_a_paste_of_files_does_not_send_the_text_alone() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, desktop) = chat();
    let (answer, gate) = channel();
    *locked(&desktop.gate) = Some(gate);
    locked(&desktop.clipboard).paths = vec![file(dir.path(), "a.txt", b"a")];
    window.state_mut().widget.compose_mut().text = "See this".to_owned();
    focus_field(&mut window);
    paste(&mut window, None);
    window.key_press(Key::Enter);
    window.step();
    assert!(window.state().backend.requests.is_empty(), "not alone");
    answer.send(()).expect("the clipboard waits");
    until(&mut window, "it is sent", |c| {
        !c.backend.requests.is_empty()
    });
    let sent = &window.state().backend.requests;
    assert_eq!(sent.len(), 1);
    assert_eq!(documents(&sent[0]), ["a.txt"]);
    assert_eq!(sent[0].text.text, "See this");
}

// --- Places ------------------------------------------------------------------------------------

fn sent_from(peer: PeerId, section: HistorySectionKind) -> (Vec<SendMessageExtended>, Window) {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = window(peer);
    window.state_mut().widget.open_section(section);
    window.step();
    let paths = [
        file(dir.path(), "a.txt", b"a"),
        file(dir.path(), "b.txt", b"b"),
    ];
    drop_files(&mut window, &paths);
    box_opens(&mut window);
    if !matches!(section, HistorySectionKind::Scheduled { .. }) {
        press(&mut window, "Send");
    } else {
        // The time is asked for next.
        press(&mut window, "Next");
        let scheduled = |w: &Window| w.query_all_by_label("Schedule").count() > 1;
        let deadline = Instant::now() + Duration::from_secs(20);
        while !scheduled(&window) && Instant::now() < deadline {
            window.step();
            std::thread::sleep(Duration::from_millis(3));
        }
        press(&mut window, "Schedule");
    }
    until(&mut window, "the files go", |c| {
        !c.widget.is_attach_box_open()
    });
    (window.state().backend.requests.clone(), window)
}

#[test]
fn every_place_sends_files_to_itself() {
    let topic = backend().0.inner.forum_topics(DEMO_FORUM_PEER_ID)[0].root_id;
    let places = [
        (
            HistorySectionKind::ForumTopicHistory {
                peer_id: DEMO_FORUM_PEER_ID,
                topic_root_id: topic,
            },
            Some(ThreadKey::Topic {
                peer_id: DEMO_FORUM_PEER_ID,
                topic_root_id: topic,
            }),
        ),
        (
            HistorySectionKind::Replies {
                peer_id: DEMO_CHANNEL_PEER_ID,
                root_msg_id: DEMO_CHANNEL_POST_ID,
            },
            Some(ThreadKey::Replies {
                peer_id: DEMO_CHANNEL_PEER_ID,
                root_msg_id: DEMO_CHANNEL_POST_ID,
            }),
        ),
        (
            HistorySectionKind::SavedSublistHistory {
                peer_id: DEMO_SAVED_PEER_ID,
                sublist_peer_id: DEMO_SAVED_PEER_ID,
            },
            Some(ThreadKey::SavedSublist {
                peer_id: DEMO_SAVED_PEER_ID,
                sublist_peer_id: DEMO_SAVED_PEER_ID,
            }),
        ),
        (
            HistorySectionKind::Scheduled {
                peer_id: DEMO_FORUM_PEER_ID,
                topic_root_id: None,
            },
            None,
        ),
    ];
    for (section, thread) in places {
        let (requests, _) = sent_from(section.peer_id(), section);
        assert_eq!(requests.len(), 1, "{section:?}");
        assert_eq!(requests[0].thread_key, thread);
        assert_eq!(documents(&requests[0]), ["a.txt", "b.txt"]);
        let at = requests[0].schedule_date;
        let scheduled = matches!(section, HistorySectionKind::Scheduled { .. });
        assert_eq!(at.is_some(), scheduled, "{section:?}");
    }
}

#[test]
fn a_comment_goes_with_its_reply_its_text_and_its_sender() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, desktop) = window(DEMO_CHANNEL_PEER_ID);
    let widget = &mut window.state_mut().widget;
    widget.open_section(HistorySectionKind::Replies {
        peer_id: DEMO_CHANNEL_PEER_ID,
        root_msg_id: DEMO_CHANNEL_POST_ID,
    });
    window.step();
    let compose = window.state_mut().widget.compose_mut();
    compose.text = "Look".to_owned();
    compose.start_reply(MsgId(7), "Mira".to_owned(), "Hi".to_owned());
    compose.send_as.selected = Some(DEMO_FORUM_PEER_ID);
    *locked(&desktop.picks) = vec![photo(dir.path(), "a.jpg", (640, 480))];
    press(&mut window, "Attach");
    box_opens(&mut window);
    let sent = send(&mut window);
    assert_eq!(sent[0].text.text, "Look");
    assert_eq!(sent[0].reply_to, Some(MsgId(7)));
    assert_eq!(sent[0].send_as, Some(DEMO_FORUM_PEER_ID));
    let compose = window.state_mut().widget.compose_mut();
    assert_eq!(compose.text, "");
    assert_eq!(compose.reply_target().0, None);
}

#[test]
fn direct_messages_of_a_channel_take_files() {
    let dir = tempfile::tempdir().expect("dir");
    let path = file(dir.path(), "a.txt", b"a");
    let (mut backend, _, _) = backend();
    let desktop = Arc::new(Desktop::default());
    let mut widget = HistoryWidget::new();
    widget.set_file_sources(Some(desktop as Arc<dyn FileSources>));
    let (channel, mira) = (DEMO_FORUM_PEER_ID, PeerId::from_user(1001));
    widget.monoforum_section.active_sublist = Some(mira);
    let place = widget.direct_place(channel);
    let key = ThreadKey::SavedSublist {
        peer_id: channel,
        sublist_peer_id: mira,
    };
    assert_eq!(
        place,
        Some(FilePlace {
            thread: Some(key),
            ..FilePlace::chat(channel)
        })
    );
    widget.monoforum_active = Some((channel, "Channel".to_owned(), true));
    let of_mira = tg_app_core::history::backend::SendPlace::thread(key);
    widget.change_place(Some(of_mira), &mut backend);
    widget.compose.text = "For you".to_owned();
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut input = egui::RawInput {
        dropped_files: vec![Arc::new(Dropped(path))],
        ..egui::RawInput::default()
    };
    while backend.requests.is_empty() && Instant::now() < deadline {
        let mut out = ctx.run_ui(std::mem::take(&mut input), |ui| {
            let rect = ui.max_rect();
            let colors = super::theme::HistoryColors::from_palette(
                &tg_app_core::stand_in::theme::Palette::day(),
            );
            widget.begin_files(ui, rect, place, &mut backend, 1.0);
            widget.end_files(ui, place, &colors, &mut backend, 1.0);
        });
        out.textures_delta.clear();
        if widget.is_attach_box_open() {
            input.events.push(Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(backend.requests.len(), 1, "{:?}", widget.active_toast());
    assert_eq!(backend.requests[0].thread_key, Some(key));
    assert_eq!(backend.requests[0].text.text, "For you");
    assert_eq!(widget.compose.text, "");
}

#[test]
fn the_reply_and_the_silent_switch_go_with_the_files() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    let compose = window.state_mut().widget.compose_mut();
    compose.start_reply(MsgId(5), "Mira".to_owned(), "Hi".to_owned());
    compose.silent_mode = true;
    drop_files(&mut window, &[file(dir.path(), "a.txt", b"a")]);
    box_opens(&mut window);
    let sent = send(&mut window);
    assert_eq!((sent[0].reply_to, sent[0].silent), (Some(MsgId(5)), true));
    let target = window.state_mut().widget.compose_mut().reply_target();
    assert_eq!(target.0, None, "answered");
}

// --- Refusals ----------------------------------------------------------------------------------

#[test]
fn a_chat_without_files_says_so_before_the_dialog() {
    let (mut window, desktop) = chat();
    let no = Some("No media in this group.".to_owned());
    window.state_mut().backend.rights = FileSendRights {
        photos: no.clone(),
        videos: no.clone(),
        gifs: no.clone(),
        stickers: no.clone(),
        music: no.clone(),
        files: no,
        read_only: false,
        ..FileSendRights::default()
    };
    press(&mut window, "Attach");
    assert_eq!(note(&mut window), "No media in this group.");
    assert!(locked(&desktop.dialogs).is_empty());
}

#[test]
fn a_kind_that_is_not_allowed_is_refused_and_the_text_stays() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    window.state_mut().backend.rights.files = Some("No files here.".to_owned());
    window.state_mut().widget.compose_mut().text = "Read this".to_owned();
    drop_files(&mut window, &[file(dir.path(), "a.txt", b"a")]);
    assert_eq!(note(&mut window), "No files here.");
    assert!(!window.state().widget.is_attach_box_open());
    assert_eq!(window.state_mut().widget.compose_mut().text, "Read this");

    // A photo may go as a photo there, but not as a file.
    let (mut window, _) = chat();
    window.state_mut().backend.rights.files = Some("No files here.".to_owned());
    drop_files(&mut window, &[photo(dir.path(), "a.jpg", (640, 480))]);
    box_opens(&mut window);
    choose(&mut window, "Send as a document");
    press(&mut window, "Send");
    assert_eq!(note(&mut window), "No files here.");
    assert!(window.state().widget.is_attach_box_open(), "nothing lost");
    choose(&mut window, "Send as a document");
    assert_eq!(send(&mut window).len(), 1);
}

#[test]
fn slow_mode_lets_one_message_go_and_then_makes_wait() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    window.state_mut().backend.slow.seconds = 30;
    let text = file(dir.path(), "a.txt", b"a");
    let eleven: Vec<PathBuf> = (0..11)
        .map(|n| file(dir.path(), &format!("{n}.txt"), b"n"))
        .collect();
    drop_files(&mut window, &eleven);
    assert_eq!(note(&mut window), tg_lang::tr::lng_slowmode_no_many());
    assert!(!window.state().widget.is_attach_box_open());
    drop_files(&mut window, std::slice::from_ref(&text));
    box_opens(&mut window);
    assert_eq!(send(&mut window).len(), 1);

    drop_files(&mut window, &[text]);
    until(&mut window, "the time to wait", |c| {
        c.widget
            .active_toast()
            .is_some_and(|note| note.contains("Slow Mode") || note.contains("slow mode"))
    });
    assert!(!window.state().widget.is_attach_box_open());
}

#[test]
fn a_file_that_vanished_is_left_out_with_a_note_and_the_rest_goes() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    let gone = file(dir.path(), "gone.txt", b"gone");
    let changed = file(dir.path(), "changed.txt", b"short");
    let stays = file(dir.path(), "stays.txt", b"stays");
    drop_files(&mut window, &[gone.clone(), stays, changed.clone()]);
    box_opens(&mut window);
    // A file that vanishes before it was read leaves the box at once, with its own note.
    files_are_read(&mut window);
    std::fs::remove_file(gone).expect("remove");
    std::fs::write(changed, b"much longer now").expect("change");
    press(&mut window, "Send");
    let text = note(&mut window);
    assert!(
        text.contains("gone.txt") && text.contains("changed.txt"),
        "{text}"
    );
    assert_eq!(names(&window), ["stays.txt"]);
    assert!(window.state().backend.requests.is_empty(), "asked first");
    assert_eq!(documents(&send(&mut window)[0]), ["stays.txt"]);
}

#[test]
fn what_is_refused_stays_in_the_box() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    window.state_mut().backend.refuse_send = Some(2);
    let paths = [
        photo(dir.path(), "a.jpg", (640, 480)),
        file(dir.path(), "b.txt", b"b"),
    ];
    window.state_mut().widget.compose_mut().text = "Both".to_owned();
    drop_files(&mut window, &paths);
    box_opens(&mut window);
    press(&mut window, "Send");
    until(&mut window, "both tried", |c| c.backend.requests.len() == 2);
    assert_eq!(names(&window), ["b.txt"]);
    let sent = send(&mut window);
    assert_eq!(documents(&sent[0]), ["b.txt"]);
    assert_eq!(sent[0].text.text, "", "the caption went with the photo");
}

#[test]
fn a_caption_that_is_too_long_keeps_the_box() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    window.state_mut().widget.compose_mut().text = "x".repeat(1_025);
    drop_files(&mut window, &[file(dir.path(), "a.txt", b"a")]);
    box_opens(&mut window);
    press(&mut window, "Send");
    until(&mut window, "the limit", |c| {
        c.widget.active_premium_limit_modal().is_some()
    });
    assert!(window.state().widget.is_attach_box_open());
    assert!(window.state().backend.requests.is_empty());
}

// --- What goes out -----------------------------------------------------------------------------

#[test]
fn an_edited_photo_goes_out_edited() {
    let dir = tempfile::tempdir().expect("dir");
    let path = photo(dir.path(), "a.jpg", (640, 480));
    let key = path.to_string_lossy().into_owned();
    for compress in [true, false] {
        let (mut window, _) = chat();
        drop_files(&mut window, std::slice::from_ref(&path));
        box_opens(&mut window);
        let edited = b"edited".to_vec();
        let files = window.state_mut().widget.attach_box_mut().expect("the box");
        files.edited_jpegs.insert(key.clone(), edited.clone());
        files.way.set_send_images_as_photos(compress);
        let sent = send(&mut window);
        assert_eq!(*sent[0].contents[0].bytes, edited, "compress: {compress}");
    }
}

#[test]
fn without_compression_photos_and_videos_are_files_in_one_album() {
    let dir = tempfile::tempdir().expect("dir");
    let clip = dir.path().join("clip.mp4");
    tg_video::generate_test_clip(&clip, 320, 240, 10, 1_000, true).expect("clip");
    let (mut window, _) = chat();
    drop_files(&mut window, &[photo(dir.path(), "a.jpg", (640, 480)), clip]);
    box_opens(&mut window);
    choose(&mut window, "Send as documents");
    let sent = send(&mut window);
    assert_eq!(sent.len(), 1);
    assert_eq!(documents(&sent[0]), ["a.jpg", "clip.mp4"]);
}

#[test]
fn a_picture_of_odd_shape_goes_as_a_file() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    drop_files(&mut window, &[photo(dir.path(), "strip.png", (2_100, 100))]);
    box_opens(&mut window);
    let sent = send(&mut window);
    assert_eq!(documents(&sent[0]), ["strip.png"]);
}

// --- What a second look found ------------------------------------------------------------------

fn frames(window: &mut Window, count: usize) {
    for _ in 0..count {
        window.step();
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn a_paste_belongs_to_the_chat_it_was_made_in() {
    let dir = tempfile::tempdir().expect("dir");
    let (sam, other) = (PeerId::from_user(1001), PeerId::from_user(1002));
    // The clipboard answers late, and another chat is open by then.
    let (mut window, desktop) = window(sam);
    let (answer, gate) = channel();
    *locked(&desktop.gate) = Some(gate);
    locked(&desktop.clipboard).paths = vec![file(dir.path(), "for_sam.txt", b"a")];
    focus_field(&mut window);
    paste(&mut window, None);
    window.state_mut().peer = other;
    frames(&mut window, 2);
    answer.send(()).expect("the clipboard waits");
    frames(&mut window, 60);
    assert!(
        !window.state().widget.is_attach_box_open(),
        "the box of the other chat"
    );
    window.state_mut().peer = sam;
    box_opens(&mut window);
    assert_eq!(names(&window), ["for_sam.txt"]);
}

#[test]
fn text_pasted_into_one_chat_and_enter_do_nothing_in_the_next() {
    let (mut window, desktop) = window(PeerId::from_user(1001));
    let (answer, gate) = channel();
    *locked(&desktop.gate) = Some(gate);
    focus_field(&mut window);
    paste(&mut window, Some(Event::Paste("for Sam only".to_owned())));
    window.key_press(Key::Enter);
    window.step();
    window.state_mut().peer = PeerId::from_user(1002);
    focus_field(&mut window);
    window
        .input_mut()
        .events
        .push(Event::Text("typed here".to_owned()));
    window.step();
    answer.send(()).expect("the clipboard waits");
    frames(&mut window, 60);
    assert!(window.state().backend.requests.is_empty(), "nothing sent");
    assert_eq!(window.state().widget.compose.text, "typed here");
}

/// The bytes that go out for each file, by the lookup of the upload; `None`: the file itself.
fn bytes_of(request: &SendMessageExtended) -> Vec<Option<Vec<u8>>> {
    let files = request.media.iter().chain(&request.more_files);
    files
        .map(|media| {
            let HistoryMedia::Document(file) = media else {
                panic!("not a file: {media:?}");
            };
            let content = request.contents.iter().find(|c| c.path == file.file_name)?;
            Some(content.bytes.to_vec())
        })
        .collect()
}

#[test]
fn an_edited_picture_does_not_replace_another_file_of_the_same_name() {
    let dir = tempfile::tempdir().expect("dir");
    let paths = [
        photo(dir.path(), "a.png", (640, 480)),
        photo(dir.path(), "a.jpg", (640, 480)),
        photo(dir.path(), "a.webp", (640, 480)),
    ];
    let (mut window, _) = chat();
    drop_files(&mut window, &paths);
    box_opens(&mut window);
    let files = window.state_mut().widget.attach_box_mut().expect("the box");
    files.way.set_send_images_as_photos(false);
    for (path, edited) in [(&paths[0], "png edited"), (&paths[2], "webp edited")] {
        let key = path.to_string_lossy().into_owned();
        files.edited_jpegs.insert(key, edited.as_bytes().to_vec());
    }
    let sent = send(&mut window);
    assert_eq!(
        bytes_of(&sent[0]),
        [
            Some(b"png edited".to_vec()),
            None,
            Some(b"webp edited".to_vec())
        ]
    );
    let names = documents(&sent[0]);
    assert_eq!(names[1], "a.jpg", "the file that was not edited");
    assert!(names.iter().all(|name| name.ends_with(".jpg")), "{names:?}");
}

#[test]
fn a_video_that_was_cut_is_cut_as_a_file_too() {
    let dir = tempfile::tempdir().expect("dir");
    let clip = dir.path().join("clip.mp4");
    tg_video::generate_test_clip(&clip, 320, 240, 10, 3_000, true).expect("clip");
    let paths = [clip.clone(), file(dir.path(), "a.txt", b"a")];
    // In an album of files, and alone.
    for count in [2, 1] {
        let (mut window, _) = chat();
        drop_files(&mut window, &paths[..count]);
        box_opens(&mut window);
        let files = window.state_mut().widget.attach_box_mut().expect("the box");
        files.way.set_send_images_as_photos(false);
        files.edited_videos.insert(
            clip.to_string_lossy().into_owned(),
            tg_editor::video::VideoModifications {
                from_ms: 1_000,
                till_ms: 2_000,
                ..Default::default()
            },
        );
        let sent = send(&mut window);
        assert_eq!(documents(&sent[0]).len(), count);
        let edit = sent[0].videos.first().and_then(|video| video.edit);
        let edit = edit.expect("the cut goes with the file");
        assert_eq!((edit.from_ms, edit.till_ms), (1_000, 2_000));
    }
}

#[test]
fn restored_files_do_not_follow_into_a_topic() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = window(DEMO_FORUM_PEER_ID);
    let topic = backend().0.inner.forum_topics(DEMO_FORUM_PEER_ID)[0].root_id;
    drop_files(&mut window, &[file(dir.path(), "a.txt", b"a")]);
    box_opens(&mut window);
    choose(&mut window, "Stash files Ctrl+S");
    let chat = window.state_mut();
    assert!(
        chat.widget
            .exchange_compose_stash(DEMO_FORUM_PEER_ID, &mut chat.backend, 0.0)
    );
    window.step();
    assert!(window.state().widget.is_attach_box_open(), "restored");
    window
        .state_mut()
        .widget
        .open_section(HistorySectionKind::ForumTopicHistory {
            peer_id: DEMO_FORUM_PEER_ID,
            topic_root_id: topic,
        });
    window.step();
    assert!(
        !window.state().widget.is_attach_box_open(),
        "Send would go to the topic"
    );
}

#[test]
fn a_pasted_picture_that_was_stashed_is_the_one_in_the_editor() {
    let peer = PeerId::from_user(1001);
    let (mut window, desktop) = window(peer);
    locked(&desktop.clipboard).picture = Some(screenshot());
    focus_field(&mut window);
    paste(&mut window, None);
    box_opens(&mut window);
    choose(&mut window, "Stash files Ctrl+S");
    let chat = window.state_mut();
    assert!(
        chat.widget
            .exchange_compose_stash(peer, &mut chat.backend, 0.0)
    );
    window.step();
    open_editor(&mut window);
    until(&mut window, "the editor", |c| {
        c.widget
            .attach_box()
            .is_some_and(|b| b.active_editor.is_some())
    });
    let files = window.state().widget.attach_box().expect("the box");
    let editor = files.active_editor.as_ref().expect("the editor");
    assert_eq!(
        editor.source_image.dimensions(),
        (320, 200),
        "not a sample picture"
    );
    assert_eq!(
        editor.source_image.get_pixel(5, 5).0,
        [10, 120, 200, 255],
        "the screenshot"
    );
}

#[test]
fn removing_a_file_that_is_there_twice_keeps_the_edit_of_the_other() {
    let dir = tempfile::tempdir().expect("dir");
    let path = photo(dir.path(), "a.jpg", (640, 480));
    let (mut window, _) = chat();
    drop_files(&mut window, &[path.clone(), path.clone()]);
    box_opens(&mut window);
    let files = window.state_mut().widget.attach_box_mut().expect("the box");
    let key = path.to_string_lossy().into_owned();
    files.edited_jpegs.insert(key, b"edited".to_vec());
    files.remove_item(1);
    let sent = send(&mut window);
    assert_eq!(sent.len(), 1);
    assert_eq!(*sent[0].contents[0].bytes, b"edited");
}

#[test]
fn an_edited_photo_keeps_the_size_of_high_quality() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut window, _) = chat();
    drop_files(&mut window, &[photo(dir.path(), "a.jpg", (2_000, 1_500))]);
    box_opens(&mut window);
    choose(&mut window, "High Quality");
    open_editor(&mut window);
    until(&mut window, "the editor", |c| {
        c.widget
            .attach_box()
            .is_some_and(|b| b.active_editor.is_some())
    });
    press(&mut window, "Apply Edit");
    until(&mut window, "the edit", |c| {
        c.widget
            .attach_box()
            .is_some_and(|b| !b.edited_jpegs.is_empty())
    });
    let sent = send(&mut window);
    assert!(sent[0].large_photos);
    let edited = image::load_from_memory(&sent[0].contents[0].bytes).expect("a photo");
    assert_eq!((edited.width(), edited.height()), (2_000, 1_500));
}

#[test]
fn the_choices_of_stashed_files_are_not_lost_when_they_are_sent_from_the_stash() {
    use super::compose_boxes::AttachFilesBoxState;
    use super::compose_stash::StashedWork;
    let mut files = AttachFilesBoxState::default();
    assert!(!StashedWork::of(&files).is_needed());
    files.way.set_send_large_photos(true);
    assert!(StashedWork::of(&files).is_needed(), "high quality");
}

#[test]
fn a_table_cell_can_be_pasted_while_a_message_is_edited() {
    let (mut window, desktop) = chat();
    // Excel puts a picture next to the text.
    locked(&desktop.clipboard).picture = Some(screenshot());
    let compose = window.state_mut().widget.compose_mut();
    compose.start_edit(MsgId(5), "Total: ".to_owned(), String::new());
    focus_field(&mut window);
    paste(&mut window, Some(Event::Paste("42".to_owned())));
    until(&mut window, "the paste", |c| {
        c.widget.compose.text.contains("42") || c.widget.active_toast().is_some()
    });
    assert_eq!(window.state().widget.compose.text, "Total: 42");
    assert!(!window.state().widget.is_attach_box_open());
}

/// A file that nobody can read: without its rights, or for root one that can only be written.
#[cfg(target_os = "linux")]
fn locked_file(dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = file(dir, "locked.txt", b"locked");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("rights");
    [path, PathBuf::from("/sys/bus/pci/rescan")]
        .into_iter()
        .find(|path| path.is_file() && std::fs::File::open(path).is_err())
}

#[test]
#[cfg(target_os = "linux")]
fn a_file_that_cannot_be_read_is_left_out_before_the_box() {
    let dir = tempfile::tempdir().expect("dir");
    let Some(path) = locked_file(dir.path()) else {
        return;
    };
    let name = path.file_name().expect("name").to_string_lossy();
    let (mut window, _) = chat();
    drop_files(
        &mut window,
        &[path.clone(), file(dir.path(), "a.txt", b"a")],
    );
    box_opens(&mut window);
    assert_eq!(names(&window), ["a.txt"]);
    let text = note(&mut window);
    assert!(
        text.contains(&*name) && text.contains("read") && !text.contains("empty"),
        "{text}"
    );
}

#[test]
fn a_long_note_stays_longer() {
    let shown_for = |text: &str| {
        let mut widget = HistoryWidget::new();
        widget.show_toast(text, 100.0);
        widget.status_toast.last_seconds().expect("a note")
    };
    assert!((shown_for("Files sent") - 2.6).abs() < 1e-9, "as before");
    let sentence = "Photos can't be sent here. ".repeat(3);
    assert!((4.0..8.0).contains(&shown_for(&sentence)));
    assert!((shown_for(&sentence.repeat(10)) - 8.0).abs() < 1e-9);
}

fn enter(window: &mut Window) {
    for pressed in [true, false] {
        window.input_mut().events.push(Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        window.step();
    }
}

fn goes(window: &mut Window) -> Vec<SendMessageExtended> {
    until(window, "Enter sends", |c| !c.widget.is_attach_box_open());
    window.state().backend.requests.clone()
}

#[test]
fn enter_sends_one_pasted_picture_and_three_files() {
    let dir = tempfile::tempdir().expect("dir");
    // One picture, as soon as the box is there: the field under it had the focus.
    let (mut window, desktop) = chat();
    locked(&desktop.clipboard).picture = Some(screenshot());
    focus_field(&mut window);
    paste(&mut window, None);
    box_opens(&mut window);
    enter(&mut window);
    let sent = goes(&mut window);
    assert_eq!(sent.len(), 1);
    assert!(matches!(sent[0].media, Some(HistoryMedia::Photo(_))));
    frames(&mut window, 3);
    window
        .input_mut()
        .events
        .push(Event::Text("next".to_owned()));
    window.step();
    assert_eq!(
        window.state().widget.compose.text,
        "next",
        "the person goes on writing"
    );

    // The picture and two copied files after it.
    let (mut window, desktop) = chat();
    locked(&desktop.clipboard).picture = Some(screenshot());
    focus_field(&mut window);
    paste(&mut window, None);
    box_opens(&mut window);
    *locked(&desktop.clipboard) = ClipboardFiles {
        paths: vec![
            file(dir.path(), "note.txt", b"a"),
            file(dir.path(), "b.txt", b"b"),
        ],
        picture: None,
    };
    paste(&mut window, None);
    until(&mut window, "three files", |c| {
        c.widget
            .attach_box()
            .is_some_and(|b| b.candidates.len() == 3)
    });
    enter(&mut window);
    assert_eq!(goes(&mut window).len(), 2, "a photo and an album of files");
}

#[test]
fn enter_sends_wherever_the_focus_is_in_the_box() {
    for tabs in 0..8 {
        let (mut window, desktop) = chat();
        locked(&desktop.clipboard).picture = Some(screenshot());
        focus_field(&mut window);
        paste(&mut window, None);
        box_opens(&mut window);
        for _ in 0..tabs {
            window.key_press(Key::Tab);
            window.step();
        }
        enter(&mut window);
        assert_eq!(goes(&mut window).len(), 1, "after {tabs} tabs");
    }
}

#[test]
fn what_is_typed_after_a_paste_is_the_caption_and_enter_sends_it() {
    let (mut window, desktop) = chat();
    let (answer, gate) = channel();
    *locked(&desktop.gate) = Some(gate);
    locked(&desktop.clipboard).picture = Some(screenshot());
    focus_field(&mut window);
    paste(&mut window, None);
    window
        .input_mut()
        .events
        .push(Event::Text("Look".to_owned()));
    window.step();
    enter(&mut window);
    answer.send(()).expect("the clipboard waits");
    until(&mut window, "it is sent", |c| {
        !c.backend.requests.is_empty()
    });
    let sent = &window.state().backend.requests;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].text.text, "Look");
    assert!(matches!(sent[0].media, Some(HistoryMedia::Photo(_))));
}

// --- Pictures ----------------------------------------------------------------------------------

/// Writes the box with real files and the drop areas to `$TGFORK_SHOTS_DIR`.
#[test]
#[ignore = "writes PNGs; run with TGFORK_SHOTS_DIR set"]
fn file_entry_shots() {
    let Some(out) = std::env::var_os("TGFORK_SHOTS_DIR").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).expect("shots dir");
    let dir = tempfile::tempdir().expect("dir");
    let clip = dir.path().join("Harbour.mp4");
    tg_video::generate_test_clip(&clip, 640, 360, 10, 4_000, true).expect("clip");
    let photos = [photo(dir.path(), "Mountains.jpg", (1_600, 1_067))];
    let save = |window: &mut Window, name: &str| {
        window.step();
        window
            .render()
            .expect("render")
            .save(out.join(name))
            .expect("save");
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0));
    let notes = file(dir.path(), "Notes.pdf", &[7; 40_000]);
    let mixed = [photos[0].clone(), clip, notes.clone()];
    for (name, paths) in [
        ("drop_photos.png", &photos[..]),
        ("drop_media.png", &mixed[..2]),
        ("drop_files.png", &mixed[2..]),
    ] {
        let (mut window, desktop) = chat();
        let root = window.input_mut().viewports.entry(egui::ViewportId::ROOT);
        root.or_default().inner_rect = Some(screen);
        *locked(&desktop.pointer) = Some((450.0, 600.0));
        hover(&mut window, paths);
        save(&mut window, name);
    }
    let (mut window, _) = chat();
    window.state_mut().widget.compose_mut().text = "From the weekend".to_owned();
    drop_files(&mut window, &mixed);
    box_opens(&mut window);
    until(&mut window, "read", |c| {
        c.widget
            .attach_box()
            .is_some_and(|b| !b.checks.is_reading())
    });
    save(&mut window, "box.png");
}
