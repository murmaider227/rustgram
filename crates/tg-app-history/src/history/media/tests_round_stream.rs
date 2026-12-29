//! TGB-3116: a round video message that is not downloaded plays while it downloads. A click
//! asks the backend for a loader instead of the whole file; the circle shows its first frame
//! and the sound starts before the last part of the file has been served. The old code
//! downloaded the whole file first (TGB-2997) and started it only then.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tg_app_core::core_types::misc::InlineDocumentData;
use tg_app_media::media::inline::InlineFrameState;
use tg_audio::AudioType;
use tg_video::{MemoryRangeLoader, PART_SIZE, RangeLoader};

use super::*;
use crate::history::inline_media::{InlineMediaDescriptor, RoundVideoPhase, VoiceLoadState};

const ROUND: MsgId = MsgId(63);
const PEER: PeerId = PeerId(77);

/// Serves only the parts the test released; a read of any other part waits for it.
struct GatedLoader {
    inner: MemoryRangeLoader,
    released: Mutex<HashSet<u64>>,
    changed: Condvar,
    served: Mutex<HashSet<u64>>,
    /// The connection is gone: nothing comes.
    down: AtomicBool,
}

impl GatedLoader {
    fn new(bytes: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            inner: MemoryRangeLoader::new(bytes).expect("loader"),
            released: Mutex::new(HashSet::new()),
            changed: Condvar::new(),
            served: Mutex::new(HashSet::new()),
            down: AtomicBool::new(false),
        })
    }

    fn part_count(&self) -> u64 {
        self.inner.size().div_ceil(PART_SIZE)
    }

    fn release(&self, part: u64) {
        self.released
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(part);
        self.changed.notify_all();
    }

    fn served(&self) -> HashSet<u64> {
        self.served
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl RangeLoader for GatedLoader {
    fn size(&self) -> u64 {
        self.inner.size()
    }

    fn load_range(&self, offset: u64, len: usize) -> tg_video::Result<Vec<u8>> {
        if self.down.load(Ordering::Acquire) {
            return Err(tg_video::StreamingError::LoadFailed.into());
        }
        let first = offset / PART_SIZE;
        let last = (offset + len.max(1) as u64 - 1) / PART_SIZE;
        let released = self.released.lock().unwrap_or_else(PoisonError::into_inner);
        let (_released, timeout) = self
            .changed
            .wait_timeout_while(released, Duration::from_secs(20), |r| {
                !(first..=last).all(|part| r.contains(&part))
            })
            .unwrap_or_else(PoisonError::into_inner);
        if timeout.timed_out() {
            return Err(tg_video::StreamingError::LoadFailed.into());
        }
        self.served
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(first..=last);
        self.inner.load_range(offset, len)
    }
}

/// A faststart H.264 + AAC round video spanning several parts.
fn round_file() -> Vec<u8> {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("round.mp4");
    tg_video::generate_test_clip(&path, 480, 480, 30, 8_000, true).expect("generate the clip");
    std::fs::read(&path).expect("read the clip")
}

fn not_downloaded() -> InlineMediaDescriptor {
    InlineMediaDescriptor {
        voice_load: Some(VoiceLoadState::NotLoaded),
        ..InlineMediaDescriptor::default()
    }
}

fn position_ms(rt: &HistoryMediaRuntime) -> i64 {
    let (active, _, _, _, state) = rt.audio_item_state(ROUND, AudioType::Voice);
    if active {
        state.position * 1000 / i64::from(state.frequency.max(1))
    } else {
        0
    }
}

#[test]
fn a_round_video_that_is_not_downloaded_plays_while_it_downloads() {
    let loader = GatedLoader::new(round_file());
    let parts = loader.part_count();
    assert!(parts >= 3, "the file spans several parts");
    for part in 0..parts - 1 {
        loader.release(part);
    }

    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(ROUND, not_downloaded());
    assert_eq!(rt.round_video_phase(ROUND), RoundVideoPhase::Static);
    rt.click_round_video(PEER, ROUND, "Ivo Marten", 8, 1_000);
    assert_eq!(
        rt.take_download_actions(),
        vec![(ROUND, MediaDownloadAction::Stream)],
        "the click asks for a stream, not for the whole file"
    );
    assert!(rt.is_round_video_unmuted(ROUND));
    assert_eq!(rt.round_video_phase(ROUND), RoundVideoPhase::SoundPlaying);
    assert_eq!(rt.pending_voice_msg(), None, "nothing waits for a download");

    rt.provide_voice_stream(ROUND, Some(Arc::clone(&loader) as Arc<dyn RangeLoader>));

    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut now_ms = 1_000;
    let (mut frame_shown, mut sound_ms) = (false, 0);
    while !(frame_shown && sound_ms >= 500) {
        assert!(
            Instant::now() < deadline,
            "frame {frame_shown}, sound at {sound_ms} ms"
        );
        let frame = rt.round_clip_frame(&ctx, ROUND, 240, true, now_ms);
        assert!(
            frame.as_ref().is_some_and(|f| f.error.is_none()),
            "no error"
        );
        frame_shown |= frame.is_some_and(|f| f.texture.is_some());
        rt.advance_audio_ms(20);
        now_ms += 20;
        sound_ms = position_ms(&rt);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        !loader.served().contains(&(parts - 1)),
        "the first frame and the sound came before the last part"
    );
    assert!(rt.take_download_actions().is_empty(), "no full download");

    loader.release(parts - 1);
}

#[test]
fn a_backend_that_cannot_stream_downloads_the_round_video_first() {
    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(ROUND, not_downloaded());
    rt.click_round_video(PEER, ROUND, "Ivo Marten", 3, 1_000);
    assert_eq!(
        rt.take_download_actions(),
        vec![(ROUND, MediaDownloadAction::Stream)]
    );
    rt.provide_voice_stream(ROUND, None);
    assert!(!rt.is_round_video_unmuted(ROUND), "no sound without a file");
    assert_eq!(
        rt.take_download_actions(),
        vec![(ROUND, MediaDownloadAction::Start)],
        "the whole file downloads instead (TGB-2997)"
    );
    assert_eq!(rt.round_video_phase(ROUND), RoundVideoPhase::NotLoaded);
    assert_eq!(
        rt.pending_voice_msg(),
        Some(ROUND),
        "and plays when it is there"
    );
}

fn wait_for<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(found) = ask() {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// The list was painted with the message, and is not painted now.
fn now_ms_covered(rt: &mut HistoryMediaRuntime, ctx: &egui::Context) {
    let covered = rt.floating_round(ctx, 100, 1_030).expect("plays");
    assert!(!covered.on_screen, "the circle comes");
}

#[test]
fn a_round_video_that_leaves_the_screen_goes_on_in_the_floating_circle() {
    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(
        ROUND,
        InlineMediaDescriptor {
            video_data: Some(InlineDocumentData::Bytes(round_file())),
            audio_bytes: Some(round_file()),
            audio_ext: Some("mp4".to_owned()),
            ..InlineMediaDescriptor::default()
        },
    );
    rt.sync_peer_audio_tracks(PEER, &[]);
    let ctx = egui::Context::default();
    assert!(rt.floating_round(&ctx, 100, 0).is_none(), "nothing plays");
    rt.click_round_video(PEER, ROUND, "Ivo Marten", 8, 1_000);
    let frame = |rt: &mut HistoryMediaRuntime, now_ms: i64, on_screen: bool| {
        rt.begin_frame(now_ms);
        if on_screen {
            let _ = rt.round_clip_frame(&ctx, ROUND, 240, true, now_ms);
        }
        rt.finish_frame(now_ms);
        rt.advance_audio_ms(20);
        rt.floating_round(&ctx, 100, now_ms)
    };
    let mut now_ms = 1_000;
    let mut next = || {
        now_ms += 20;
        now_ms
    };
    let shown = frame(&mut rt, next(), true).expect("plays");
    assert!(
        shown.on_screen && shown.texture.is_none(),
        "not decoded twice"
    );

    // A page covers the list, or the chat is closed: nothing paints it any more.
    now_ms_covered(&mut rt, &ctx);

    // Scrolled away: the sound goes on and the circle has its picture.
    let away = wait_for("a picture for the circle", || {
        frame(&mut rt, next(), false).filter(|r| r.texture.is_some() && r.progress > 0.05)
    });
    assert_eq!(
        (away.peer_id, away.msg_id, away.on_screen),
        (PEER, ROUND, false)
    );
    assert!(!away.paused);
    // Another chat is open: its messages have other numbers, and the circle stays.
    rt.sync_peer_audio_tracks(PeerId(78), &[]);
    assert!(frame(&mut rt, next(), true).is_some_and(|r| !r.on_screen));

    rt.pause_floating_round();
    let paused = wait_for("the pause", || {
        frame(&mut rt, next(), false).filter(|r| r.paused)
    });
    let later = frame(&mut rt, next(), false).expect("still there");
    assert!((later.progress - paused.progress).abs() < 0.02);
    rt.close_floating_round();
    assert!(frame(&mut rt, next(), false).is_none());
    assert!(!rt.is_round_video_unmuted(ROUND));
}

#[test]
fn a_long_round_video_autoplays_from_a_stream_when_it_is_on_screen() {
    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(
        ROUND,
        InlineMediaDescriptor {
            file_load: Some(tg_app_core::core_types::dto::inline_media::FileLoadState::StreamOnly),
            ..not_downloaded()
        },
    );
    assert!(
        rt.take_download_actions().is_empty(),
        "not before it is shown"
    );
    assert!(rt.round_autoplays_from_stream(ROUND));
    let ctx = egui::Context::default();
    let rv = crate::history::sections_model::RoundVideoAttachment {
        duration_secs: 8,
        diameter_px: 240,
        accent_rgb: ([1, 2, 3], [4, 5, 6]),
        is_unread: true,
    };
    let colors = HistoryColors::from_palette(&tg_app_core::stand_in::theme::Palette::day());
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(240.0));
        let _ =
            paint_round_video_inline(ui, PEER, ROUND, "Ivo Marten", &rv, rect, &colors, &mut rt);
    });
    out.textures_delta.clear();
    assert_eq!(
        rt.take_download_actions(),
        vec![(ROUND, MediaDownloadAction::Stream)]
    );
    assert_eq!(rt.round_video_phase(ROUND), RoundVideoPhase::SilentLoop);
    assert!(!rt.is_round_video_unmuted(ROUND));
}

/// The same file with its index (`moov`) at the end, as a camera writes it.
fn index_at_the_end(file: &[u8]) -> Vec<u8> {
    let number = |bytes: &[u8]| u32::from_be_bytes(bytes[..4].try_into().expect("4 bytes"));
    let (mut rest, mut index, mut at) = (Vec::new(), Vec::new(), 0);
    while at < file.len() {
        let len = number(&file[at..]) as usize;
        let atom = &file[at..at + len];
        if &atom[4..8] == b"moov" {
            assert!(
                !rest.windows(4).any(|w| w == b"mdat"),
                "it was at the start"
            );
            index = atom.to_vec();
        } else {
            rest.extend_from_slice(atom);
        }
        at += len;
    }
    let moved = index.len() as u32;
    let tables: Vec<usize> = (0..index.len() - 4)
        .filter(|&i| &index[i..i + 4] == b"stco")
        .collect();
    assert!(!tables.is_empty(), "the index says where the samples are");
    for table in tables {
        for i in 0..number(&index[table + 8..]) as usize {
            let place = table + 12 + 4 * i;
            let offset = number(&index[place..]) - moved;
            index[place..place + 4].copy_from_slice(&offset.to_be_bytes());
        }
    }
    rest.extend_from_slice(&index);
    rest
}

/// Plays until the circle has a picture and the sound is at `sound_ms`.
fn play_until(
    rt: &mut HistoryMediaRuntime,
    ctx: &egui::Context,
    now_ms: &mut i64,
    what: &str,
    done: impl Fn(&HistoryMediaRuntime, Option<&InlineFrameState>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let frame = rt.round_clip_frame(ctx, ROUND, 240, true, *now_ms);
        if done(rt, frame.as_ref()) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}");
        rt.advance_audio_ms(20);
        *now_ms += 20;
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn shows_and_sounds(rt: &HistoryMediaRuntime, frame: Option<&InlineFrameState>) -> bool {
    frame.is_some_and(|f| f.texture.is_some() && f.error.is_none()) && position_ms(rt) >= 500
}

/// The index of such a file is read first, and it plays from the stream like any other
/// (TGB-3432).
#[test]
fn a_round_video_with_its_index_at_the_end_plays_while_it_downloads() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("round.mp4");
    tg_video::generate_test_clip(&path, 480, 480, 30, 20_000, true).expect("the clip");
    let file = std::fs::read(&path).expect("read the clip");
    let loader = GatedLoader::new(index_at_the_end(&file));
    let parts = loader.part_count();
    assert!(parts >= 8, "the file spans several parts: {parts}");
    // The index is read, some of the file before it, and the start.
    let late = parts - 4;
    for part in (0..parts).filter(|part| *part != late) {
        loader.release(part);
    }
    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(ROUND, not_downloaded());
    rt.click_round_video(PEER, ROUND, "Ivo Marten", 8, 1_000);
    rt.provide_voice_stream(ROUND, Some(Arc::clone(&loader) as Arc<dyn RangeLoader>));
    let (ctx, mut now_ms) = (egui::Context::default(), 1_000);
    play_until(&mut rt, &ctx, &mut now_ms, "it plays", shows_and_sounds);
    assert!(!loader.served().contains(&late), "not all of it came");
    loader.release(late);
}

/// The picture of a round video whose stream failed stays away until it is clicked, and then
/// comes back (TGB-3432).
#[test]
fn a_click_starts_a_failed_round_video_again() {
    let loader = GatedLoader::new(round_file());
    for part in 0..loader.part_count() {
        loader.release(part);
    }
    loader.down.store(true, Ordering::Release);
    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(ROUND, not_downloaded());
    rt.click_round_video(PEER, ROUND, "Ivo Marten", 8, 1_000);
    rt.provide_voice_stream(ROUND, Some(Arc::clone(&loader) as Arc<dyn RangeLoader>));
    let (ctx, mut now_ms) = (egui::Context::default(), 1_000);
    play_until(&mut rt, &ctx, &mut now_ms, "it fails", |rt, frame| {
        let (active, ..) = rt.audio_item_state(ROUND, AudioType::Voice);
        !active && frame.is_some_and(|f| f.error.is_some())
    });
    rt.sync_round_video(ROUND, 8, now_ms);
    loader.down.store(false, Ordering::Release);
    rt.click_round_video(PEER, ROUND, "Ivo Marten", 8, now_ms);
    play_until(&mut rt, &ctx, &mut now_ms, "it plays", shows_and_sounds);
}
