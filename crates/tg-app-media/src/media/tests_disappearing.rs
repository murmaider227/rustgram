//! View-once and timed photos in the viewer: viewed on the first painted frame, used up on
//! close, untouched when they fail to load (tdesktop 6d11f0fa, 13b3f4b3).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};
use tg_audio::{AudioDataSource, AudioMsgId, PlaylistProvider};
use tg_text::TextWithEntities;
use tg_video::RangeLoader;

use super::MediaOverlayWidget;
use crate::media::backend::{
    AudioTrackMetadata, DisappearingMedia, MediaBackend, MediaItem, MediaItemId, MediaItemKind,
    MediaRef,
};
use crate::media::disappearing::DisappearingEvent;
use crate::media::mock::MockMediaBackend;

const PEER: i64 = 1001;
const ID: MediaItemId = MediaItemId(77);
const HWND: isize = 0;

struct OnceBackend {
    ttl: DisappearingMedia,
    bytes: Option<Vec<u8>>,
    kind: MediaItemKind,
    inner: MockMediaBackend,
}

impl OnceBackend {
    fn new(ttl_seconds: i32, incoming: bool, loads: bool) -> Self {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 200, 30, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode png");
        Self {
            ttl: DisappearingMedia {
                ttl_seconds,
                incoming,
                destroy_in_ms: None,
            },
            bytes: loads.then(|| png.into_inner()),
            kind: MediaItemKind::Photo,
            inner: MockMediaBackend::new(),
        }
    }
}

impl MediaBackend for OnceBackend {
    fn get_item(&self, MediaRef { id, .. }: MediaRef) -> Option<MediaItem> {
        Some(MediaItem {
            id,
            peer_id: PEER,
            msg_id: 5,
            kind: self.kind,
            width: 8,
            height: 8,
            duration_ms: 0,
            file_size: 88,
            file_name: "photo.jpg".to_owned(),
            mime_type: String::new(),
            sender_name: "Testname".to_owned(),
            date_text: "today".to_owned(),
            caption: TextWithEntities::default(),
            rotation_degrees: 0,
            has_alpha: false,
            allows_forward: false,
            allows_delete: false,
            allows_save: false,
            local_path: None,
            grouped_id: None,
            attached_stickers_media: None,
        })
    }
    fn siblings_in_chat(&self, _peer_id: i64, _item_id: MediaItemId) -> Vec<MediaItem> {
        (1..4)
            .filter_map(|i| self.get_item(MediaRef::new(PEER, i as i32, MediaItemId(i))))
            .collect()
    }
    fn disappearing_media(&self, MediaRef { id, .. }: MediaRef) -> Option<DisappearingMedia> {
        (id == ID).then_some(self.ttl)
    }
    fn load_bytes(&self, _id: MediaItemId) -> anyhow::Result<Vec<u8>> {
        self.bytes
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no connection"))
    }
    fn open_range_loader(&self, _id: MediaItemId) -> anyhow::Result<Arc<dyn RangeLoader>> {
        self.inner.open_range_loader(crate::media::MOCK_VIDEO_ID)
    }
    fn save_to_disk(&self, _item: MediaRef, _destination: &Path) -> anyhow::Result<PathBuf> {
        panic!("protected media must not be saved")
    }
    fn copy_item(&self, _item: MediaRef) -> anyhow::Result<()> {
        panic!("protected media must not be copied")
    }
    fn forward_item(&self, _item: MediaRef) -> anyhow::Result<()> {
        panic!("protected media must not be forwarded")
    }
    fn show_in_chat(&self, _peer_id: i64, _msg_id: i32) {}
    fn open_in_external_app(&self, _item: MediaRef) -> anyhow::Result<PathBuf> {
        panic!("protected media must not be opened outside")
    }
    fn audio_track_metadata(&self, _id: AudioMsgId) -> Option<AudioTrackMetadata> {
        None
    }
    fn audio_data_source(&self) -> Arc<dyn AudioDataSource> {
        self.inner.audio_data_source()
    }
    fn playlist_provider(&self) -> Arc<dyn PlaylistProvider> {
        self.inner.playlist_provider()
    }
}

fn frame(
    ctx: &egui::Context,
    overlay: &mut MediaOverlayWidget,
    backend: &OnceBackend,
    now_ms: i64,
    events: Vec<Event>,
) -> Vec<DisappearingEvent> {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0));
    let input = RawInput {
        screen_rect: Some(rect),
        events,
        ..RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let _ = overlay.show(ui.ctx(), rect, backend, now_ms);
    });
    output.textures_delta.clear();
    overlay.take_disappearing_events()
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn open(backend: &OnceBackend) -> (egui::Context, MediaOverlayWidget) {
    let ctx = egui::Context::default();
    let mut overlay = MediaOverlayWidget::new();
    overlay
        .open_item(backend, PEER, ID, 1_000)
        .expect("the viewer opens");
    (ctx, overlay)
}

const SHOWN: DisappearingEvent = DisappearingEvent::Shown {
    peer_id: PEER,
    msg_id: 5,
};
const BURNED: DisappearingEvent = DisappearingEvent::Burned {
    peer_id: PEER,
    msg_id: 5,
};

#[test]
fn a_view_once_photo_is_viewed_when_painted_and_used_up_when_closed() {
    let backend = OnceBackend::new(i32::MAX, true, true);
    let (ctx, mut overlay) = open(&backend);
    assert!(
        overlay.take_disappearing_events().is_empty(),
        "nothing was on screen yet"
    );
    assert_eq!(overlay.gallery.len(), 1, "the arrows lead nowhere");
    assert!(overlay.content_needs_screenshot_protection());
    overlay.sync_screenshot_protection(HWND);

    assert_eq!(frame(&ctx, &mut overlay, &backend, 1_010, vec![]), [SHOWN]);
    assert!(frame(&ctx, &mut overlay, &backend, 1_020, vec![]).is_empty());
    let esc = vec![key(Key::Escape, Modifiers::NONE)];
    assert_eq!(frame(&ctx, &mut overlay, &backend, 1_030, esc), [BURNED]);
    assert!(!overlay.is_open());
}

#[test]
fn a_photo_that_fails_to_load_stays_unopened() {
    let backend = OnceBackend::new(i32::MAX, true, false);
    let (ctx, mut overlay) = open(&backend);
    assert!(frame(&ctx, &mut overlay, &backend, 1_010, vec![]).is_empty());
    assert!(overlay.error_message().is_some());
    overlay.close();
    assert!(overlay.take_disappearing_events().is_empty());
}

#[test]
fn the_sender_can_look_without_using_it_up() {
    let backend = OnceBackend::new(i32::MAX, false, true);
    let (ctx, mut overlay) = open(&backend);
    assert!(frame(&ctx, &mut overlay, &backend, 1_010, vec![]).is_empty());
    overlay.close();
    assert!(overlay.take_disappearing_events().is_empty());
}

#[test]
fn a_timed_photo_closes_when_its_countdown_ends() {
    let backend = OnceBackend::new(10, true, true);
    let (ctx, mut overlay) = open(&backend);
    // The countdown starts with the first frame, not with the click.
    assert_eq!(frame(&ctx, &mut overlay, &backend, 5_000, vec![]), [SHOWN]);
    assert!(frame(&ctx, &mut overlay, &backend, 14_900, vec![]).is_empty());
    assert!(overlay.is_open());
    let _ = frame(&ctx, &mut overlay, &backend, 15_000, vec![]);
    assert!(!overlay.is_open());
}

#[test]
fn protected_media_cannot_be_saved_or_copied_with_the_keyboard() {
    let backend = OnceBackend::new(i32::MAX, true, true);
    let (ctx, mut overlay) = open(&backend);
    let _ = frame(&ctx, &mut overlay, &backend, 1_010, vec![]);
    let save = vec![key(Key::S, Modifiers::COMMAND | Modifiers::CTRL)];
    let _ = frame(&ctx, &mut overlay, &backend, 1_020, save);
    let _ = frame(&ctx, &mut overlay, &backend, 1_030, vec![Event::Copy]);
    let mut events = Vec::new();
    overlay.request_open_external_current(&backend, 1_040, &mut events);
    assert!(events.is_empty());
}

/// A GIF starts again at its end, so there is no end the viewer could wait for.
#[test]
fn a_timed_gif_closes_with_its_countdown() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mp4 = dir.path().join("clip.mp4");
    crate::media::generate_test_mp4(&mp4, 160, 120, 1, true).expect("generate mp4");
    let mut backend = OnceBackend::new(2, true, true);
    backend.kind = MediaItemKind::Gif;
    backend
        .inner
        .register_video_file(crate::media::MockVideoFile {
            id: crate::media::MOCK_VIDEO_ID,
            kind: MediaItemKind::Gif,
            path: mp4,
            width: 160,
            height: 120,
            duration_ms: 1_000,
            sender_name: "Testname".to_owned(),
            caption: TextWithEntities::default(),
        })
        .expect("register video");
    let (ctx, mut overlay) = open(&backend);
    let mut seen = Vec::new();
    for now_ms in (1_000..=2_900).step_by(100) {
        seen.extend(frame(&ctx, &mut overlay, &backend, now_ms, vec![]));
        if seen.is_empty() {
            // The first picture is decoded in the background.
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    assert_eq!(seen, [SHOWN], "{:?}", overlay.error_message());
    assert!(overlay.is_open(), "its time is not over");
    for now_ms in (3_000..=6_000).step_by(100) {
        frame(&ctx, &mut overlay, &backend, now_ms, vec![]);
    }
    assert!(!overlay.is_open());
}

/// A chat can have the same photo twice; the viewer shows, and acts on, the message clicked.
#[test]
fn the_gallery_opens_at_the_message_and_not_at_the_first_with_the_same_photo() {
    let backend = OnceBackend::new(10, true, true);
    let at = |msg_id| MediaItem {
        msg_id,
        ..backend
            .get_item(MediaRef::new(PEER, msg_id, ID))
            .expect("item")
    };
    let mut gallery = crate::media::overlay::GalleryNavigator::new(vec![at(5), at(8), at(9)], ID);
    gallery.focus_message(PEER, 8);
    assert_eq!(gallery.current().map(|item| item.msg_id), Some(8));
    gallery.focus_message(PEER, 700);
    assert_eq!(gallery.current().map(|item| item.msg_id), Some(8));

    // A supergroup and the group it was have a message 5 each.
    let new = MediaItem {
        peer_id: PEER + 1,
        ..at(5)
    };
    let mut gallery = crate::media::overlay::GalleryNavigator::new(vec![at(5), new], ID);
    gallery.focus_message(PEER + 1, 5);
    assert_eq!(gallery.current().map(|item| item.peer_id), Some(PEER + 1));
}
