//! The viewer never waits for a file: reading happens on other threads. Also the album strip,
//! the links of a caption and "Copy Frame".

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use egui::{Pos2, Rect, Vec2};
use egui_kittest::Harness;
use image::{Rgba, RgbaImage};
use tg_audio::{AudioDataSource, AudioMsgId, PlaylistProvider};
use tg_text::{EntityInText, EntityType, TextWithEntities};
use tg_video::{MemoryRangeLoader, RangeLoader};

use super::{MediaOverlayWidget, OverlayEvent};
use crate::media::backend::{
    AudioTrackMetadata, MediaBackend, MediaItem, MediaItemId, MediaItemKind, MediaRef,
};
use crate::media::mock::{MockMediaBackend, generate_test_mp4};

const SIZE: Vec2 = Vec2::new(1000.0, 700.0);

fn png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let [r, g, b] = color;
    RgbaImage::from_pixel(width, height, Rgba([r, g, b, 255]))
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

fn item(id: u64, kind: MediaItemKind) -> MediaItem {
    MediaItem {
        id: MediaItemId(id),
        peer_id: 7,
        msg_id: id as i32,
        kind,
        width: 80,
        height: 40,
        duration_ms: 0,
        file_size: 88,
        file_name: String::new(),
        mime_type: String::new(),
        sender_name: "Testname".to_owned(),
        date_text: String::new(),
        caption: TextWithEntities::default(),
        rotation_degrees: 0,
        has_alpha: false,
        allows_forward: true,
        allows_delete: true,
        allows_save: true,
        local_path: None,
        attached_stickers_media: None,
        grouped_id: Some(1),
    }
}

/// A connection that breaks: while `down`, nothing but the start of the file and its index comes.
struct Flaky {
    file: MemoryRangeLoader,
    down: Arc<AtomicBool>,
}

impl RangeLoader for Flaky {
    fn size(&self) -> u64 {
        self.file.size()
    }
    fn load_range(&self, offset: u64, len: usize) -> tg_video::Result<Vec<u8>> {
        if self.down.load(Ordering::Acquire) {
            return Err(tg_video::StreamingError::LoadFailed.into());
        }
        self.file.load_range(offset, len)
    }
}

/// A slow disk: files come only while the gate is open.
struct Disk {
    items: Mutex<Vec<MediaItem>>,
    video: Vec<u8>,
    open: AtomicBool,
    /// Small pictures do not come.
    broken: AtomicBool,
    /// Videos do not come.
    down: Arc<AtomicBool>,
    /// Threads that read a file.
    readers: Mutex<Vec<ThreadId>>,
    copied: Mutex<Vec<RgbaImage>>,
    inner: MockMediaBackend,
}

impl Disk {
    fn read(&self) {
        let me = std::thread::current().id();
        self.readers.lock().expect("readers").push(me);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !self.open.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The backend of a window: hands out itself for other threads.
#[derive(Clone)]
struct Window(Arc<Disk>);

impl Window {
    fn new(items: Vec<MediaItem>, video: Vec<u8>) -> Self {
        Self(Arc::new(Disk {
            items: Mutex::new(items),
            video,
            open: AtomicBool::new(false),
            broken: AtomicBool::new(false),
            down: Arc::default(),
            readers: Mutex::default(),
            copied: Mutex::default(),
            inner: MockMediaBackend::new(),
        }))
    }
}

impl MediaBackend for Window {
    fn shared(&self) -> Option<Arc<dyn MediaBackend>> {
        Some(Arc::new(self.clone()))
    }
    fn get_item(&self, MediaRef { id, .. }: MediaRef) -> Option<MediaItem> {
        let items = self.0.items.lock().expect("items");
        items.iter().find(|i| i.id == id).cloned()
    }
    fn siblings_in_chat(&self, _: i64, _: MediaItemId) -> Vec<MediaItem> {
        self.0.items.lock().expect("items").clone()
    }
    fn load_bytes(&self, id: MediaItemId) -> anyhow::Result<Vec<u8>> {
        self.0.read();
        Ok(png(80, 40, [id.0 as u8, 0, 0]))
    }
    fn load_thumb(&self, id: MediaItemId) -> anyhow::Result<Vec<u8>> {
        self.0.read();
        anyhow::ensure!(!self.0.broken.load(Ordering::Acquire), "no connection");
        Ok(png(20, 10, [id.0 as u8, 0, 0]))
    }
    fn open_range_loader(&self, _: MediaItemId) -> anyhow::Result<Arc<dyn RangeLoader>> {
        self.0.read();
        Ok(Arc::new(Flaky {
            file: MemoryRangeLoader::new(self.0.video.clone())?,
            down: Arc::clone(&self.0.down),
        }))
    }
    fn save_to_disk(&self, _: MediaRef, destination: &Path) -> anyhow::Result<PathBuf> {
        Ok(destination.to_path_buf())
    }
    fn copy_item(&self, _: MediaRef) -> anyhow::Result<()> {
        anyhow::bail!("the whole file is not what is copied")
    }
    fn copy_picture(&self, _: MediaRef, picture: &RgbaImage) -> anyhow::Result<()> {
        self.0.copied.lock().expect("copied").push(picture.clone());
        Ok(())
    }
    fn forward_item(&self, _: MediaRef) -> anyhow::Result<()> {
        Ok(())
    }
    fn show_in_chat(&self, _: i64, _: i32) {}
    fn open_in_external_app(&self, _: MediaRef) -> anyhow::Result<PathBuf> {
        anyhow::bail!("not here")
    }
    fn audio_track_metadata(&self, _: AudioMsgId) -> Option<AudioTrackMetadata> {
        None
    }
    fn audio_data_source(&self) -> Arc<dyn AudioDataSource> {
        self.0.inner.audio_data_source()
    }
    fn playlist_provider(&self) -> Arc<dyn PlaylistProvider> {
        self.0.inner.playlist_provider()
    }
}

struct Viewer {
    overlay: MediaOverlayWidget,
    events: Vec<OverlayEvent>,
    now_ms: i64,
}

fn viewer(window: &Window, first: u64) -> Harness<'static, Viewer> {
    let mut overlay = MediaOverlayWidget::new();
    overlay
        .open_item(window, 7, MediaItemId(first), 0)
        .expect("open");
    let window = window.clone();
    let state = Viewer {
        overlay,
        events: Vec::new(),
        now_ms: 0,
    };
    Harness::builder().with_size(SIZE).build_ui_state(
        move |ui, viewer: &mut Viewer| {
            viewer.now_ms += 16;
            let ctx = ui.ctx().clone();
            let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
            let events = viewer.overlay.show(&ctx, rect, &window, viewer.now_ms);
            viewer.events.extend(events);
        },
        state,
    )
}

fn step_until(harness: &mut Harness<'_, Viewer>, what: &str, done: impl Fn(&Viewer) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(harness.state()) {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(2));
        harness.step();
    }
}

#[test]
fn opening_and_turning_pages_reads_nothing_on_the_window_s_thread() {
    let window = Window::new(
        (1..=3).map(|id| item(id, MediaItemKind::Photo)).collect(),
        vec![],
    );
    let mut harness = viewer(&window, 1);
    for _ in 0..5 {
        harness.step();
    }
    assert!(
        harness.state().overlay.is_loading(),
        "the window is drawn meanwhile"
    );
    // On to the next photo before the first one came.
    assert!(harness.state_mut().overlay.navigate(&window, 1, 100));
    window.0.open.store(true, Ordering::Release);
    step_until(&mut harness, "the photo", |v| !v.overlay.is_loading());
    let current = harness.state().overlay.gallery().current().map(|i| i.id);
    assert_eq!(current, Some(MediaItemId(2)));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::C);
    harness.event(egui::Event::Copy);
    harness.step();
    let copied = Arc::clone(&window.0);
    step_until(&mut harness, "the copy", move |_| {
        !copied.copied.lock().expect("copied").is_empty()
    });
    let shown = window.0.copied.lock().expect("copied")[0].clone();
    assert_eq!(shown.dimensions(), (80, 40));
    assert_eq!(
        shown.get_pixel(0, 0).0[0],
        2,
        "the second photo is shown and copied"
    );

    let me = std::thread::current().id();
    let readers = window.0.readers.lock().expect("readers");
    assert!(!readers.is_empty() && readers.iter().all(|reader| *reader != me));
}

#[test]
fn the_strip_of_an_album_shows_every_picture() {
    let items = vec![
        item(1, MediaItemKind::Photo),
        item(2, MediaItemKind::Photo),
        item(3, MediaItemKind::Video),
    ];
    let window = Window::new(items, vec![]);
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    step_until(&mut harness, "all pictures", |v| {
        (1..=3).all(|id| v.overlay.group_thumbs.has_thumb(MediaItemId(id)))
    });
}

#[test]
fn copy_frame_copies_the_frame_that_is_shown() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    generate_test_mp4(&path, 160, 90, 1, false).expect("mp4");
    let window = Window::new(
        vec![item(1, MediaItemKind::Video)],
        std::fs::read(&path).expect("mp4"),
    );
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    step_until(&mut harness, "the video", |v| !v.overlay.is_loading());
    harness.state_mut().overlay.zoom_state_mut().rotate_cw();
    harness.step();
    harness.event(egui::Event::Copy);
    harness.step();
    let copied = Arc::clone(&window.0);
    step_until(&mut harness, "the copy", move |_| {
        !copied.copied.lock().expect("copied").is_empty()
    });
    let frame = window.0.copied.lock().expect("copied")[0].clone();
    assert_eq!(frame.dimensions(), (90, 160), "turned as it is shown");
}

#[test]
fn links_of_a_caption_can_be_clicked() {
    let text = "site.org and here #tag plain";
    let entity = |kind, needle: &str, data: &str| {
        let at = text.find(needle).expect("needle") as i32;
        EntityInText::with_data(kind, at, needle.len() as i32, data)
    };
    let mut photo = item(1, MediaItemKind::Photo);
    photo.caption = TextWithEntities {
        text: text.to_owned(),
        entities: vec![
            entity(EntityType::Url, "site.org", ""),
            entity(EntityType::CustomUrl, "here", "https://hidden.org/"),
            entity(EntityType::Hashtag, "#tag", ""),
        ],
    };
    let window = Window::new(vec![photo], vec![]);
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    step_until(&mut harness, "the photo", |v| !v.overlay.is_loading());
    let click = |harness: &mut Harness<'_, Viewer>, character: usize| {
        let pos = harness
            .state()
            .overlay
            .caption_position(character)
            .expect("the caption is shown");
        harness.state_mut().events.clear();
        for pressed in [None, Some(true), Some(false)] {
            harness.event(egui::Event::PointerMoved(pos));
            if let Some(pressed) = pressed {
                harness.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                });
            }
            harness.step();
        }
        harness.state().events.iter().find_map(|event| match event {
            OverlayEvent::OpenLink { target, hidden } => Some((target.clone(), *hidden)),
            _ => None,
        })
    };
    let at = |needle: &str| text.find(needle).expect("needle") + 1;
    let link = |target: &str, hidden| Some((target.to_owned(), hidden));
    assert_eq!(
        click(&mut harness, at("site")),
        link("https://site.org", false)
    );
    assert_eq!(
        click(&mut harness, at("here")),
        link("https://hidden.org/", true)
    );
    assert_eq!(
        click(&mut harness, at("#tag")),
        link("tg-entity:hashtag/#tag", false)
    );
    assert_eq!(click(&mut harness, at("plain")), None);
}

/// The sound was turned off while the video was still loading.
#[test]
fn a_video_starts_with_the_volume_and_speed_of_now() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    generate_test_mp4(&path, 160, 90, 1, false).expect("mp4");
    let video = std::fs::read(&path).expect("mp4");
    let window = Window::new(vec![item(1, MediaItemKind::Video)], video);
    let mut harness = viewer(&window, 1);
    harness.step();
    let screen = Rect::from_min_size(Pos2::ZERO, SIZE);
    let shown = item(1, MediaItemKind::Video);
    let overlay = &mut harness.state_mut().overlay;
    assert!(overlay.is_loading());
    for action in [
        super::PlaybackControlsAction::VolumeChanged(0.0),
        super::PlaybackControlsAction::SpeedChanged(2.0),
    ] {
        overlay.handle_playback_action(action, screen, &shown, 100, &mut Vec::new());
    }
    window.0.open.store(true, Ordering::Release);
    step_until(&mut harness, "the video", |v| !v.overlay.is_loading());
    let super::ActiveContent::Video { player, .. } = &harness.state().overlay.content else {
        panic!("{:?}", harness.state().overlay.error_message());
    };
    assert_eq!(player.volume(), 0.0, "it plays aloud");
    assert_eq!(player.speed(), 2.0);
}

/// Its sound would begin in the call when its data comes.
#[test]
fn a_video_that_waits_for_data_is_paused_by_a_call() {
    use tg_audio::MixerCore;
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    generate_test_mp4(&path, 160, 90, 1, true).expect("mp4");
    let video = std::fs::read(&path).expect("mp4");
    let window = Window::new(vec![item(1, MediaItemKind::Video)], video);
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    let mixer = Arc::new(Mutex::new(MixerCore::new()));
    let output = crate::media::video_sound::VideoSoundOutput::new(mixer, None);
    let overlay = &mut harness.state_mut().overlay;
    overlay.set_video_sound_output(Some(output));
    step_until(&mut harness, "the video", |v| v.overlay.has_video_sound());
    let overlay = &mut harness.state_mut().overlay;
    let state = |overlay: &mut MediaOverlayWidget| {
        let super::ActiveContent::Video { player, .. } = &mut overlay.content else {
            panic!("no video");
        };
        (player.is_paused(), player.is_paused_by_user())
    };
    if let super::ActiveContent::Video { player, .. } = &mut overlay.content {
        player.seek(0, Some(100)).expect("the start");
        player.start(100);
    }
    assert_eq!(state(overlay), (true, false), "it waits");
    overlay.set_in_call(true);
    assert!(state(overlay).1, "it does not begin in the call");
    overlay.set_in_call(false);
    assert!(!state(overlay).1, "and goes on after it");
}

/// A picture that is read in a moment does not flash «Loading…» after the one before it.
#[test]
fn the_picture_before_stays_until_the_next_one_is_read() {
    let items = (1..=2).map(|id| item(id, MediaItemKind::Photo)).collect();
    let window = Window::new(items, vec![]);
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    step_until(&mut harness, "the photo", |v| !v.overlay.is_loading());
    harness.step();
    window.0.open.store(false, Ordering::Release);
    let says_loading = |harness: &Harness<'_, Viewer>| {
        let words = tg_lang::tr::lng_contacts_loading();
        harness.output().shapes.iter().any(
            |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == words),
        )
    };
    let now = harness.state().now_ms;
    assert!(harness.state_mut().overlay.navigate(&window, 1, now));
    harness.step();
    assert!(harness.state().overlay.is_loading() && !says_loading(&harness));
    // One that takes long says so.
    for _ in 0..30 {
        harness.step();
    }
    assert!(harness.state().overlay.is_loading() && says_loading(&harness));
    window.0.open.store(true, Ordering::Release);
    step_until(&mut harness, "the next photo", |v| !v.overlay.is_loading());
    assert!(harness.state().overlay.held.is_none());
}

/// The small pictures go with the viewer, and one that did not come is asked for the next time.
#[test]
fn a_closed_viewer_keeps_no_pictures_of_the_album() {
    let items = (1..=3).map(|id| item(id, MediaItemKind::Photo)).collect();
    let window = Window::new(items, vec![]);
    window.0.open.store(true, Ordering::Release);
    window.0.broken.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    let all = |v: &Viewer| (1..=3).all(|id| v.overlay.group_thumbs.has_thumb(MediaItemId(id)));
    for _ in 0..50 {
        harness.step();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!all(harness.state()));
    window.0.broken.store(false, Ordering::Release);
    harness.state_mut().overlay.close();
    let overlay = &mut harness.state_mut().overlay;
    overlay
        .open_item(&window, 7, MediaItemId(1), 5_000)
        .expect("open");
    step_until(&mut harness, "all pictures after a failure", all);
    harness.state_mut().overlay.close();
    let kept = (1..=3)
        .filter(|id| {
            let strip = &harness.state().overlay.group_thumbs;
            strip.has_thumb(MediaItemId(*id))
        })
        .count();
    assert_eq!(kept, 0, "textures of a closed viewer");
}

/// `OverlayWidget` closes when the message it shows is deleted, and its list follows the chat.
#[test]
fn the_viewer_follows_messages_that_come_and_go() {
    let items = (1..=3).map(|id| item(id, MediaItemKind::Photo)).collect();
    let window = Window::new(items, vec![]);
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    step_until(&mut harness, "the photo", |v| !v.overlay.is_loading());
    let shown = |v: &Viewer| v.overlay.gallery().current().map(|i| i.id.0);
    // The neighbour is deleted, and a new photo comes.
    {
        let mut items = window.0.items.lock().expect("items");
        items.retain(|i| i.id.0 != 2);
        items.push(item(4, MediaItemKind::Photo));
    }
    assert!(harness.state_mut().overlay.navigate(&window, 1, 1_000));
    assert_eq!(shown(harness.state()), Some(3), "not the deleted one");
    assert!(harness.state_mut().overlay.navigate(&window, 1, 1_100));
    assert_eq!(shown(harness.state()), Some(4), "the new one");
    step_until(&mut harness, "the photo", |v| !v.overlay.is_loading());
    assert!(harness.state().overlay.is_open());
    window.0.items.lock().expect("items").pop();
    harness.step();
    harness.step();
    assert!(!harness.state().overlay.is_open(), "its message is deleted");
}

/// The words under a spoiler cannot be read, however they are formatted.
#[test]
fn a_covered_spoiler_shows_no_letters() {
    let caption = TextWithEntities {
        text: "plain bold link".to_owned(),
        entities: vec![
            EntityInText::new(EntityType::Spoiler, 0, 15),
            EntityInText::new(EntityType::Bold, 6, 4),
            EntityInText::with_data(EntityType::CustomUrl, 11, 4, "https://hidden.org/"),
        ],
    };
    let mut revealed = std::collections::HashSet::new();
    let job = super::build_caption_layout_job(&caption, 500.0, &revealed);
    for section in &job.sections {
        assert_eq!(section.format.color.a(), 0, "{:?}", section.byte_range);
        assert_eq!(section.format.underline.color.a(), 0);
    }
    revealed.insert(0);
    let job = super::build_caption_layout_job(&caption, 500.0, &revealed);
    assert!(job.sections.iter().all(|s| s.format.color.a() == 255));
}

#[test]
fn a_video_starts_at_the_asked_moment_and_a_time_in_its_caption_goes_there() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    generate_test_mp4(&path, 160, 90, 6, false).expect("mp4");
    let mut clip = item(1, MediaItemKind::Video);
    clip.duration_ms = 6_000;
    clip.caption = TextWithEntities::simple("0:01 and 0:09");
    let window = Window::new(vec![clip], std::fs::read(&path).expect("mp4"));
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    let now_ms = harness.state().now_ms;
    harness
        .state_mut()
        .overlay
        .open_message_item_at(&window, MediaRef::new(7, 1, MediaItemId(1)), 4_000, now_ms)
        .expect("open");
    step_until(&mut harness, "the video", |v| !v.overlay.is_loading());
    harness.step();
    let position = harness.state().overlay.controls().position_ms;
    assert!((3_500..5_500).contains(&position), "from 0:04: {position}");

    let mut click = |character: usize| {
        let overlay = &harness.state().overlay;
        let pos = overlay.caption_position(character).expect("shown");
        for pressed in [None, Some(true), Some(false)] {
            harness.event(egui::Event::PointerMoved(pos));
            if let Some(pressed) = pressed {
                harness.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                });
            }
            harness.step();
        }
        harness.state().overlay.controls().position_ms
    };
    let after = click(1);
    assert!((900..2_500).contains(&after), "at 0:01: {after}");
    // Past the end is no link.
    let after = click(11);
    assert!(after < 2_500, "{after}");
}

fn press(harness: &mut Harness<'_, Viewer>, pos: Pos2, button: egui::PointerButton) {
    harness.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
}

#[test]
fn the_title_and_the_menu_lead_to_all_photos_of_the_chat() {
    use egui_kittest::kittest::Queryable;
    use tg_app_core::info::backend::SharedMediaTab;
    let window = Window::new(vec![item(1, MediaItemKind::Photo)], Vec::new());
    window.0.open.store(true, Ordering::Release);
    let asked = |harness: &Harness<'_, Viewer>| {
        harness.state().events.iter().any(|event| {
            matches!(
                event,
                OverlayEvent::ShowOverview {
                    peer_id: 7,
                    tab: SharedMediaTab::PhotosVideos,
                }
            )
        })
    };
    let mut harness = viewer(&window, 1);
    step_until(&mut harness, "the photo", |v| !v.overlay.is_loading());
    let title = tg_lang::tr::lng_mediaview_single_photo();
    harness.get_by_label(&title).click();
    harness.step();
    assert!(asked(&harness));
    assert!(!harness.state().overlay.is_open());

    // The menu of a right click on the picture has the same.
    let mut harness = viewer(&window, 1);
    step_until(&mut harness, "the photo", |v| !v.overlay.is_loading());
    let middle = (SIZE / 2.0).to_pos2();
    press(&mut harness, middle, egui::PointerButton::Secondary);
    harness.step();
    harness
        .get_by_label(&tg_lang::tr::lng_mediaview_photos_all())
        .click();
    harness.step();
    assert!(asked(&harness));
}

/// The next video comes, or the viewer closes, while the space bar is held.
#[test]
fn the_double_speed_ends_with_the_video_it_was_for() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    generate_test_mp4(&path, 160, 90, 2, false).expect("mp4");
    let videos = vec![item(1, MediaItemKind::Video), item(2, MediaItemKind::Video)];
    let window = Window::new(videos, std::fs::read(&path).expect("mp4"));
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    let key = |pressed| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for next in [true, false] {
        step_until(&mut harness, "the video", |v| !v.overlay.is_loading());
        harness.event(key(true));
        step_until(&mut harness, "double speed", |v| v.overlay.speed == 2.0);
        let now = harness.state().now_ms;
        let overlay = &mut harness.state_mut().overlay;
        if next {
            assert!(overlay.navigate(&window, 1, now));
        } else {
            overlay.close();
        }
        assert_eq!((overlay.speed, overlay.controls.speed), (1.0, 1.0));
        harness.event(key(false));
        harness.step();
        assert_eq!(harness.state().overlay.speed, 1.0);
    }
}

#[test]
fn keys_and_chapters_of_a_video() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    generate_test_mp4(&path, 160, 90, 4, false).expect("mp4");
    let video = std::fs::read(&path).expect("mp4");
    let mut clip = item(1, MediaItemKind::Video);
    clip.duration_ms = 4_000;
    clip.caption = TextWithEntities::simple("0:01 Tea\n0:03 - Cake");
    let window = Window::new(vec![clip], video);
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    step_until(&mut harness, "the video", |v| !v.overlay.is_loading());
    let marks: Vec<_> = harness.state().overlay.controls().timestamps.clone();
    let names: Vec<_> = marks.iter().map(|mark| mark.label.as_str()).collect();
    assert_eq!(names, ["Tea", "Cake"]);
    assert!((marks[0].position - 0.25).abs() < 1e-6);

    let full = |h: &Harness<'_, Viewer>| h.state().overlay.zoom_state().full_screen_video;
    assert!(!full(&harness));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    harness.step();
    assert!(full(&harness));
    harness.key_press(egui::Key::Num5);
    harness.step();
    let position = harness.state().overlay.controls().position_ms;
    assert!((1_900..=2_600).contains(&position), "{position}");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    harness.step();
    assert!(!full(&harness));
}

/// The clip of [`broken_video`] at a time when its stream has just failed.
fn broken_video(harness: &mut Harness<'_, Viewer>, window: &Window) -> i64 {
    step_until(harness, "the video", |v| {
        v.overlay.controls().position_ms > 200
    });
    window.0.down.store(true, Ordering::Release);
    step_until(harness, "the failure", |v| v.overlay.is_stream_failed());
    harness.state().overlay.controls().position_ms
}

fn playing(viewer: &Viewer) -> bool {
    matches!(&viewer.overlay.content, super::ActiveContent::Video { player, .. }
        if player.is_active() && !player.is_paused())
}

fn long_video() -> Vec<u8> {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    tg_video::generate_test_clip(&path, 640, 360, 30, 20_000, false).expect("mp4");
    let video = std::fs::read(&path).expect("mp4");
    assert!(
        video.len() > 4 * tg_video::PART_SIZE as usize,
        "{}",
        video.len()
    );
    video
}

/// A part that did not come ended the video for good (TGB-3432).
#[test]
fn play_and_seek_start_a_failed_video_again() {
    let window = Window::new(vec![item(1, MediaItemKind::Video)], long_video());
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    let stopped = broken_video(&mut harness, &window);
    for _ in 0..20 {
        harness.step();
    }
    let controls = harness.state().overlay.controls();
    assert!(
        !controls.show_pause,
        "the play button shows that it stopped"
    );
    assert_eq!(controls.position_ms, stopped, "the time does not run on");

    // Still no connection: it can be tried again and again.
    harness.key_press(egui::Key::K);
    harness.step();
    step_until(&mut harness, "the second failure", |v| {
        v.overlay.error_message().is_some()
    });
    window.0.down.store(false, Ordering::Release);
    harness.key_press(egui::Key::K);
    harness.step();
    step_until(&mut harness, "play", playing);
    let position = harness.state().overlay.controls().position_ms;
    assert!(
        (stopped - 50..stopped + 1_500).contains(&position),
        "{position}, not {stopped}"
    );

    broken_video(&mut harness, &window);
    window.0.down.store(false, Ordering::Release);
    harness.state_mut().overlay.toggle_fullscreen_video();
    let now_ms = harness.state().now_ms;
    harness.state_mut().overlay.seek_video(15_000, now_ms);
    harness.step();
    step_until(&mut harness, "seek", playing);
    let overlay = &harness.state().overlay;
    assert!((15_000..17_000).contains(&overlay.controls().position_ms));
    assert!(
        overlay.zoom_state().full_screen_video,
        "it stays in full screen"
    );
}

/// `Pip::handleStreamingError` closes the small window.
#[test]
fn a_failed_video_leaves_picture_in_picture() {
    let window = Window::new(vec![item(1, MediaItemKind::Video)], long_video());
    window.0.open.store(true, Ordering::Release);
    let mut harness = viewer(&window, 1);
    broken_video(&mut harness, &window);
    let content = std::mem::replace(
        &mut harness.state_mut().overlay.content,
        super::ActiveContent::None,
    );
    let super::ActiveContent::Video { player, .. } = content else {
        panic!("no video");
    };
    let screen = crate::media::PipRect::new(0, 0, 1000, 700);
    let shown = item(1, MediaItemKind::Video);
    let mut pip = crate::media::PipWindow::new(shown, *player, screen, 1.0);
    let ctx = harness.ctx.clone();
    let event = pip.show(&ctx, Rect::from_min_size(Pos2::ZERO, SIZE), 10_000);
    assert!(matches!(event, Some(crate::media::PipEvent::Closed)));
}
