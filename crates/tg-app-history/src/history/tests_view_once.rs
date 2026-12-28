//! View-once voice and round video messages: loaded first, viewed with the first sound or frame,
//! used up on close, untouched when the file does not load (tdesktop 6d11f0fa, 13b3f4b3).

use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};

use super::HistoryWidget;
use super::view_once::ViewOnceLayer;
use crate::history::backend::{HistoryMedia, HistoryMessage, VoiceAttachment};
use crate::history::inline_media::synthesize_tone_wav;
use crate::history::mock::MockHistoryStore;
use crate::history::tests_round_video_snap::{generated_round_mp4, round_post};
use crate::history::theme::HistoryColors;
use tg_app_core::core_types::dto::inline_media::{
    FileLoadState, InlineMediaDescriptor, VoiceLoadState,
};
use tg_app_core::core_types::misc::InlineDocumentData;
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_app_core::stand_in::types::{MsgId, PeerId};

const MSG: MsgId = MsgId(31);

struct Fixture {
    ctx: egui::Context,
    widget: HistoryWidget,
    store: MockHistoryStore,
    now: f64,
}

fn peer() -> PeerId {
    PeerId::from_user(7_001)
}

fn message(media: HistoryMedia, outgoing: bool) -> HistoryMessage {
    let mut msg = round_post(peer(), MSG.0, 2, 0);
    msg.media = Some(media);
    msg.outgoing = outgoing;
    msg.is_post = false;
    msg.extra.ttl_seconds = Some(i32::MAX);
    msg
}

fn voice(outgoing: bool) -> HistoryMessage {
    message(
        HistoryMedia::Voice(VoiceAttachment {
            duration_secs: 2,
            waveform_5bit: Vec::new(),
            size_bytes: 16_300,
            is_unread: true,
            transcription: None,
        }),
        outgoing,
    )
}

fn not_loaded() -> InlineMediaDescriptor {
    InlineMediaDescriptor {
        voice_load: Some(VoiceLoadState::NotLoaded),
        ..InlineMediaDescriptor::default()
    }
}

impl Fixture {
    fn open(msg: &HistoryMessage, descriptor: InlineMediaDescriptor) -> Self {
        let mut store = MockHistoryStore::new();
        store.set_media_descriptor(peer(), MSG, descriptor);
        let mut widget = HistoryWidget::new();
        widget.view_once = ViewOnceLayer::for_message(msg, "Testname");
        assert!(widget.is_view_once_open());
        Self {
            ctx: egui::Context::default(),
            widget,
            store,
            now: 10.0,
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.now += 0.1;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
            time: Some(self.now),
            events,
            ..RawInput::default()
        };
        let colors = HistoryColors::from_palette(&Palette::for_mode(ThemeMode::Day));
        let (widget, store, now) = (&mut self.widget, &mut self.store, self.now);
        let mut output = self.ctx.run_ui(input, |ui| {
            widget.show_view_once(ui, store, &colors, now);
        });
        output.textures_delta.clear();
    }

    fn play(&mut self, ms: i64) {
        self.widget.media_runtime_mut().advance_audio_ms(ms);
        self.frame(vec![]);
    }

    fn calls(&self) -> Vec<(&'static str, MsgId)> {
        self.store.ttl_calls().to_vec()
    }
}

#[test]
fn a_view_once_voice_message_is_loaded_played_and_only_then_viewed() {
    let mut f = Fixture::open(&voice(false), not_loaded());
    f.store
        .set_voice_file(peer(), MSG, synthesize_tone_wav(300.0, 2.0));
    f.frame(vec![]);
    assert_eq!(f.store.download_calls(), [(MSG, true)], "loaded first");
    assert!(f.calls().is_empty(), "nothing was heard yet");

    f.frame(vec![]);
    f.play(200);
    assert_eq!(f.calls(), [("viewed", MSG)], "the first sound is out");
    f.play(200);
    assert_eq!(f.calls().len(), 1, "reported once");

    assert!(f.widget.close_view_once(), "Escape closes the layer");
    f.frame(vec![]);
    assert!(!f.widget.is_view_once_open());
    assert_eq!(f.calls(), [("viewed", MSG), ("expired", MSG)]);
    assert!(
        f.widget.media_runtime().descriptor(MSG).is_none(),
        "the sound is not kept"
    );
}

#[test]
fn the_end_of_the_message_closes_the_layer() {
    let mut f = Fixture::open(&voice(false), not_loaded());
    f.store
        .set_voice_file(peer(), MSG, synthesize_tone_wav(300.0, 2.0));
    for _ in 0..2 {
        f.frame(vec![]);
    }
    for _ in 0..30 {
        f.play(200);
    }
    assert!(!f.widget.is_view_once_open());
    assert_eq!(f.calls(), [("viewed", MSG), ("expired", MSG)]);
}

#[test]
fn a_voice_message_that_does_not_load_stays_unopened() {
    let mut f = Fixture::open(&voice(false), not_loaded());
    for _ in 0..3 {
        f.frame(vec![]);
    }
    assert!(!f.widget.is_view_once_open());
    assert!(f.calls().is_empty());
}

#[test]
fn closing_before_the_first_sound_leaves_it_unopened() {
    let loading = InlineMediaDescriptor {
        voice_load: Some(VoiceLoadState::Loading),
        ..InlineMediaDescriptor::default()
    };
    let mut f = Fixture::open(&voice(false), loading);
    f.frame(vec![]);
    f.frame(vec![]);
    assert!(f.widget.is_view_once_open(), "still loading");
    f.widget.close_view_once();
    f.frame(vec![Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(!f.widget.is_view_once_open());
    assert!(f.calls().is_empty());
}

#[test]
fn the_sender_can_listen_again() {
    let mut f = Fixture::open(&voice(true), not_loaded());
    f.store
        .set_voice_file(peer(), MSG, synthesize_tone_wav(300.0, 2.0));
    for _ in 0..2 {
        f.frame(vec![]);
    }
    f.play(200);
    let (widget, store) = (&mut f.widget, &mut f.store);
    widget.finish_view_once(store);
    assert!(f.calls().is_empty());
}

#[test]
fn a_round_video_is_viewed_with_its_first_frame() {
    let Some(mp4) = generated_round_mp4("view_once") else {
        return;
    };
    let msg = message(
        round_post(peer(), MSG.0, 3, 0).media.expect("round video"),
        false,
    );
    let descriptor = InlineMediaDescriptor {
        video_data: Some(InlineDocumentData::Bytes(mp4.clone())),
        audio_bytes: Some(mp4),
        audio_ext: Some("mp4".to_owned()),
        ..InlineMediaDescriptor::default()
    };
    let mut f = Fixture::open(&msg, descriptor);
    for _ in 0..4 {
        f.play(50);
    }
    assert_eq!(f.calls(), [("viewed", MSG)]);
    let ctx = f.ctx.clone();
    let floating = f.widget.media_runtime_mut().floating_round(&ctx, 100, 0);
    assert!(floating.is_none(), "it is seen here once, and nowhere else");
    let (widget, store) = (&mut f.widget, &mut f.store);
    widget.finish_view_once(store);
    assert_eq!(f.calls(), [("viewed", MSG), ("expired", MSG)]);
}

#[test]
fn a_covered_round_video_plays_once_it_is_opened() {
    let Some(mp4) = generated_round_mp4("view_once_covered") else {
        return;
    };
    let round = round_post(peer(), MSG.0, 3, 0).media.expect("round video");
    let covered = InlineMediaDescriptor {
        has_spoiler: true,
        video_data: Some(InlineDocumentData::Bytes(mp4.clone())),
        audio_bytes: Some(mp4),
        audio_ext: Some("mp4".to_owned()),
        ..InlineMediaDescriptor::default()
    };
    let mut f = Fixture::open(&message(round, false), covered);
    for _ in 0..4 {
        f.play(50);
    }
    assert_eq!(f.calls(), [("viewed", MSG)]);
}

#[test]
fn a_broken_round_video_stays_unopened() {
    let msg = message(
        round_post(peer(), MSG.0, 3, 0).media.expect("round video"),
        false,
    );
    let descriptor = InlineMediaDescriptor {
        video_data: Some(InlineDocumentData::Bytes(vec![0; 64])),
        audio_bytes: Some(vec![0; 64]),
        audio_ext: Some("mp4".to_owned()),
        ..InlineMediaDescriptor::default()
    };
    let mut f = Fixture::open(&msg, descriptor);
    for _ in 0..3 {
        f.frame(vec![]);
    }
    assert!(!f.widget.is_view_once_open());
    assert!(f.calls().is_empty());
}

/// A file over the limit of the cache is never downloaded as a whole: it plays while it comes.
#[test]
fn a_message_too_large_for_the_cache_plays_from_a_stream() {
    let large = InlineMediaDescriptor {
        file_load: Some(FileLoadState::StreamOnly),
        ..not_loaded()
    };
    let mut f = Fixture::open(&voice(false), large);
    f.frame(vec![]);
    assert!(
        f.store.download_calls().is_empty(),
        "no download that is refused"
    );
    // Its first parts take longer than a file on the disk needs to start.
    for _ in 0..70 {
        f.frame(vec![]);
    }
    assert!(f.widget.is_view_once_open(), "still waiting");
    assert!(f.calls().is_empty(), "nothing was heard yet");
    let wav = synthesize_tone_wav(300.0, 2.0);
    let loader: std::sync::Arc<dyn tg_video::RangeLoader> =
        std::sync::Arc::new(tg_video::MemoryRangeLoader::new(wav).expect("loader"));
    let runtime = f.widget.media_runtime_mut();
    runtime.provide_voice_stream(MSG, Some(loader));
    for _ in 0..100 {
        f.play(20);
        if !f.calls().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(f.calls(), [("viewed", MSG)], "the first sound is out");
}
