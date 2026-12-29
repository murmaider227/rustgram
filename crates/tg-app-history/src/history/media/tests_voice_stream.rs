//! TGB-3000: a voice message that is not cached plays while it downloads. The first play
//! starts the track at once and asks the backend for a loader; sound starts after the parts the
//! decoder needs, not after the whole file. The old code downloaded the whole file first (and a
//! file over the inline cap never played), and moving on through the playlist stopped the
//! player while the next file downloaded, so the top bar closed and reopened.

use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tg_audio::{AudioType, encode_ogg_opus_i16};
use tg_video::{MemoryRangeLoader, PART_SIZE, RangeLoader};

use super::*;
use crate::history::backend::HistoryMessage;
use crate::history::inline_media::{InlineMediaDescriptor, VoiceLoadState};

const FIRST: MsgId = MsgId(51);
const SECOND: MsgId = MsgId(52);
const PEER: PeerId = PeerId(77);

/// An OGG/Opus voice file of `secs` seconds, large enough to span several 128 KB parts.
fn voice_file(secs: usize) -> Vec<u8> {
    let rate = 48_000;
    let pcm: Vec<i16> = (0..rate * secs)
        .map(|i| (((i as f32) * 0.07).sin() * 9_000.0) as i16)
        .collect();
    encode_ogg_opus_i16(
        &pcm,
        rate as u32,
        1,
        256_000,
        tg_audio::opus_codec::Application::Audio,
    )
    .expect("encode voice")
}

/// Serves only the parts the test released; a read of any other part waits for it.
struct GatedLoader {
    inner: MemoryRangeLoader,
    released: Mutex<HashSet<u64>>,
    changed: Condvar,
    asked: Mutex<Vec<u64>>,
}

impl GatedLoader {
    fn new(bytes: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            inner: MemoryRangeLoader::new(bytes).expect("loader"),
            released: Mutex::new(HashSet::new()),
            changed: Condvar::new(),
            asked: Mutex::new(Vec::new()),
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

    fn release_all(&self) {
        for part in 0..self.part_count() {
            self.release(part);
        }
    }

    fn served(&self) -> HashSet<u64> {
        self.released
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn asked(&self) -> Vec<u64> {
        self.asked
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
        let part = offset / PART_SIZE;
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(part);
        let released = self.released.lock().unwrap_or_else(PoisonError::into_inner);
        let (_released, timeout) = self
            .changed
            .wait_timeout_while(released, Duration::from_secs(20), |r| !r.contains(&part))
            .unwrap_or_else(PoisonError::into_inner);
        if timeout.timed_out() {
            return Err(tg_video::StreamingError::LoadFailed.into());
        }
        self.inner.load_range(offset, len)
    }
}

fn not_cached() -> InlineMediaDescriptor {
    InlineMediaDescriptor {
        voice_load: Some(VoiceLoadState::NotLoaded),
        ..InlineMediaDescriptor::default()
    }
}

/// Advances the software mixer until `done` holds (the decoder runs on its own thread).
fn advance_until(
    rt: &mut HistoryMediaRuntime,
    what: &str,
    mut done: impl FnMut(&HistoryMediaRuntime) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.advance_audio_ms(20);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn position_ms(rt: &HistoryMediaRuntime, msg_id: MsgId) -> i64 {
    let (active, _, _, _, state) = rt.audio_item_state(msg_id, AudioType::Voice);
    if active {
        state.position * 1000 / i64::from(state.frequency.max(1))
    } else {
        0
    }
}

#[test]
fn a_voice_that_is_not_cached_starts_at_once_and_plays_while_it_downloads() {
    let file = voice_file(12);
    let loader = GatedLoader::new(file);
    assert!(loader.part_count() >= 3, "the file spans several parts");

    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(FIRST, not_cached());
    rt.toggle_or_seek_voice(PEER, FIRST, "Ivo Marten", 12, None);
    assert_eq!(
        rt.take_download_actions(),
        vec![(FIRST, MediaDownloadAction::Stream)],
        "the play asks for a stream, not for the whole file"
    );
    assert!(!rt.voice_play_pending(FIRST));
    let (active, playing, ..) = rt.audio_item_state(FIRST, AudioType::Voice);
    assert!(
        active && playing,
        "the track starts before any byte is there"
    );

    rt.provide_voice_stream(FIRST, Some(Arc::clone(&loader) as Arc<dyn RangeLoader>));
    // The decoder needs the first part and the last one (the Ogg duration); the middle stays
    // downloading.
    loader.release(0);
    loader.release(loader.part_count() - 1);
    advance_until(&mut rt, "sound from the first part", |rt| {
        position_ms(rt, FIRST) >= 500
    });
    let (active, playing, ..) = rt.audio_item_state(FIRST, AudioType::Voice);
    assert!(active && playing);
    assert!(
        !loader.served().contains(&1),
        "sound started before the second part arrived"
    );
    assert!(
        rt.take_download_actions().is_empty(),
        "no full download is started (a file over the inline cap plays too)"
    );

    loader.release_all();
    advance_until(&mut rt, "the end of the message", |rt| {
        !rt.audio_item_state(FIRST, AudioType::Voice).0
    });
    assert!(loader.asked().contains(&1));
}

#[test]
fn moving_on_to_a_voice_that_is_not_cached_keeps_the_player_open() {
    let first = GatedLoader::new(voice_file(2));
    first.release_all();
    let second = GatedLoader::new(voice_file(2));

    let mut rt = HistoryMediaRuntime::new(false);
    // The playlist is built before the load state of the messages is known: the tracks are
    // registered first and switch to streaming once their descriptors come.
    let messages: Vec<HistoryMessage> = [FIRST, SECOND]
        .into_iter()
        .map(|id| {
            let mut msg =
                crate::history::tests_w4_text_snap::message(PEER, id.0, 7001, "Ivo Marten", "");
            msg.media = Some(HistoryMedia::Voice(VoiceAttachment {
                duration_secs: 2,
                waveform_5bit: vec![0x55; 63],
                size_bytes: 40_000,
                is_unread: false,
                transcription: None,
            }));
            msg
        })
        .collect();
    rt.sync_peer_audio_tracks(PEER, &messages);
    rt.register_descriptor(FIRST, not_cached());
    rt.register_descriptor(SECOND, not_cached());

    rt.toggle_or_seek_voice(PEER, FIRST, "Ivo Marten", 2, None);
    for (id, action) in rt.take_download_actions() {
        assert_eq!(action, MediaDownloadAction::Stream);
        let loader: Arc<dyn RangeLoader> = if id == FIRST {
            Arc::clone(&first) as Arc<dyn RangeLoader>
        } else {
            Arc::clone(&second) as Arc<dyn RangeLoader>
        };
        rt.provide_voice_stream(id, Some(loader));
    }

    // Play the first message to its end; the player moves on to the second one, which waits
    // for its loader and then for its first part, without stopping.
    let mut stopped_between = false;
    advance_until(&mut rt, "the second message", |rt| {
        rt.audio_item_state(SECOND, AudioType::Voice).0
    });
    for _ in 0..20 {
        rt.guard_unloaded_voice();
        for (id, action) in rt.take_download_actions() {
            assert_eq!((id, action), (SECOND, MediaDownloadAction::Stream));
            rt.provide_voice_stream(id, Some(Arc::clone(&second) as Arc<dyn RangeLoader>));
        }
        rt.advance_audio_ms(20);
        stopped_between |= !rt.audio_item_state(SECOND, AudioType::Voice).0;
    }
    assert!(
        !stopped_between,
        "the player waits for the second file instead of stopping"
    );
    let waiting_at = position_ms(&rt, SECOND);
    assert_eq!(waiting_at, 0, "silence while the first part is missing");
    second.release_all();
    advance_until(&mut rt, "sound of the second message", |rt| {
        position_ms(rt, SECOND) >= 300
    });
}

/// A song of `secs` seconds; it holds no seek table, so the decoder reads it from the start.
fn song_file(secs: f32) -> Vec<u8> {
    crate::history::inline_media::synthesize_tone_wav(440.0, secs)
}

fn song() -> crate::history::backend::DocumentAttachment {
    crate::history::backend::DocumentAttachment {
        file_name: "Synth Ensemble - Nocturne.wav".to_owned(),
        size_bytes: 1_900_000,
        mime_type: "audio/x-wav".to_owned(),
        thumb_rgb: None,
    }
}

fn song_not_cached() -> InlineMediaDescriptor {
    InlineMediaDescriptor {
        audio_ext: Some("wav".to_owned()),
        music_title: Some("Nocturne".to_owned()),
        music_duration_secs: Some(20),
        ..not_cached()
    }
}

fn song_position_ms(rt: &HistoryMediaRuntime, msg_id: MsgId) -> i64 {
    let (active, _, _, _, state) = rt.audio_item_state(msg_id, AudioType::Song);
    if active {
        state.position * 1000 / i64::from(state.frequency.max(1))
    } else {
        0
    }
}

#[test]
fn a_song_that_is_not_downloaded_plays_itself_while_it_loads() {
    let loader = GatedLoader::new(song_file(20.0));
    assert!(loader.part_count() >= 4);
    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(FIRST, song_not_cached());
    // Nothing is asked for before it is played.
    rt.ensure_music_registered(PEER, FIRST, &song());
    assert!(rt.take_download_actions().is_empty());
    rt.toggle_or_seek_music(PEER, FIRST, &song(), None);
    assert_eq!(
        rt.take_download_actions(),
        vec![(FIRST, MediaDownloadAction::Stream)]
    );
    assert_eq!(
        rt.stream_progress(FIRST),
        Some(0.0),
        "the arc is there at once"
    );
    for _ in 0..10 {
        rt.advance_audio_ms(20);
    }
    assert_eq!(
        song_position_ms(&rt, FIRST),
        0,
        "no tone while nothing has come"
    );

    rt.provide_voice_stream(FIRST, Some(Arc::clone(&loader) as Arc<dyn RangeLoader>));
    loader.release(0);
    advance_until(&mut rt, "sound from the first part", |rt| {
        song_position_ms(rt, FIRST) >= 300
    });
    assert!(!loader.served().contains(&2));
    let length = rt.audio_item_state(FIRST, AudioType::Song).4.length_ms();
    assert!(
        length >= 19_000,
        "the song and not a short tone: {length} ms"
    );
    loader.release_all();
}

#[test]
fn the_next_song_asks_for_its_file() {
    let mut rt = HistoryMediaRuntime::new(false);
    for id in [FIRST, SECOND] {
        rt.register_descriptor(id, song_not_cached());
        rt.ensure_music_registered(PEER, id, &song());
    }
    rt.toggle_or_seek_music(PEER, FIRST, &song(), None);
    let _ = rt.take_download_actions();
    rt.guard_unloaded_voice();
    assert!(rt.take_download_actions().is_empty());
    // The player goes on by itself: only the widget's guard sees it.
    rt.audio_player_bar_mut()
        .play_item(rt_id(SECOND), None)
        .expect("next song");
    rt.guard_unloaded_voice();
    assert_eq!(
        rt.take_download_actions(),
        vec![(SECOND, MediaDownloadAction::Stream)]
    );
}

fn rt_id(msg_id: MsgId) -> tg_audio::AudioMsgId {
    let mut rt = HistoryMediaRuntime::new(false);
    rt.register_descriptor(msg_id, song_not_cached());
    rt.ensure_music_registered(PEER, msg_id, &song())
}

/// A message with a song.
fn song_message(id: MsgId) -> HistoryMessage {
    let mut msg = crate::history::tests_w4_text_snap::message(PEER, id.0, 7001, "Ivo Marten", "");
    msg.media = Some(HistoryMedia::Document(song()));
    msg
}

const OTHER: PeerId = PeerId(78);

#[test]
fn a_song_is_not_taken_for_the_message_of_the_same_number_in_another_chat() {
    let mut rt = HistoryMediaRuntime::new(false);
    rt.enter_peer(PEER);
    rt.register_descriptor(FIRST, song_not_cached());
    rt.sync_peer_audio_tracks(PEER, &[song_message(FIRST)]);
    rt.toggle_or_seek_music(PEER, FIRST, &song(), None);
    let here = rt.ensure_music_registered(PEER, FIRST, &song());
    assert!(rt.audio_item_state(FIRST, AudioType::Song).0);

    rt.enter_peer(OTHER);
    assert!(
        rt.descriptor(FIRST).is_none(),
        "a file of the other chat is not this one"
    );
    rt.register_descriptor(FIRST, song_not_cached());
    rt.sync_peer_audio_tracks(OTHER, &[song_message(FIRST)]);
    let there = rt.ensure_music_registered(OTHER, FIRST, &song());
    assert_ne!(here, there);
    assert_ne!(here.document_id, there.document_id);
    assert!(
        !rt.audio_item_state(FIRST, AudioType::Song).0,
        "message {FIRST:?} of this chat does not play"
    );
    // Back in the chat its message shows that it plays.
    rt.enter_peer(PEER);
    rt.register_descriptor(FIRST, song_not_cached());
    rt.sync_peer_audio_tracks(PEER, &[song_message(FIRST)]);
    assert!(rt.audio_item_state(FIRST, AudioType::Song).0);
}

#[test]
fn the_next_song_plays_while_another_chat_is_open() {
    let first = GatedLoader::new(song_file(1.0));
    let second = GatedLoader::new(song_file(3.0));
    first.release_all();
    second.release_all();
    let mut rt = HistoryMediaRuntime::new(false);
    rt.enter_peer(PEER);
    for id in [FIRST, SECOND] {
        rt.register_descriptor(id, song_not_cached());
    }
    rt.sync_peer_audio_tracks(PEER, &[song_message(FIRST), song_message(SECOND)]);
    rt.toggle_or_seek_music(PEER, FIRST, &song(), None);
    let _ = rt.take_download_actions();
    rt.provide_voice_stream(FIRST, Some(Arc::clone(&first) as Arc<dyn RangeLoader>));
    rt.guard_unloaded_voice();

    rt.sync_peer_audio_tracks(OTHER, &[]);
    let next = |rt: &HistoryMediaRuntime| rt.audio_player_bar().player().current(AudioType::Song);
    advance_until(&mut rt, "the next song", |rt| {
        next(rt).context_id.msg.0 == i64::from(SECOND.0)
    });
    rt.guard_unloaded_voice();
    assert!(
        rt.take_download_actions().is_empty(),
        "the open chat is not asked for a message of its own"
    );
    let asked = rt.take_away_streams();
    assert_eq!(asked, [next(&rt)]);
    assert_eq!(asked[0].context_id.peer.0, PEER.0);
    rt.provide_away_stream(asked[0], Some(Arc::clone(&second) as Arc<dyn RangeLoader>));
    advance_until(&mut rt, "its sound", |rt| {
        let state = rt.audio_player_bar().player().get_state(AudioType::Song);
        state.position_ms() >= 300
    });
}

#[test]
fn the_song_goes_on_in_a_topic_and_its_message_shows_it() {
    let mut chat = HistoryMediaRuntime::new(false);
    chat.enter_peer(PEER);
    chat.register_descriptor(FIRST, song_not_cached());
    chat.sync_peer_audio_tracks(PEER, &[song_message(FIRST)]);
    chat.toggle_or_seek_music(PEER, FIRST, &song(), None);
    // The chat is left before the backend gave the loader.
    let mut topic = HistoryMediaRuntime::new(false);
    chat.hand_audio_to(&mut topic);
    let asked = topic.take_away_streams();
    assert_eq!(asked.len(), 1, "the loader is still asked for");
    let loader = GatedLoader::new(song_file(3.0));
    loader.release_all();
    topic.enter_peer(PEER);
    topic.provide_away_stream(asked[0], Some(loader as Arc<dyn RangeLoader>));
    topic.register_descriptor(FIRST, song_not_cached());
    topic.sync_peer_audio_tracks(PEER, &[song_message(FIRST)]);
    advance_until(&mut topic, "sound", |rt| song_position_ms(rt, FIRST) >= 300);
    topic.hand_audio_to(&mut chat);
    chat.sync_peer_audio_tracks(PEER, &[song_message(FIRST)]);
    assert!(song_position_ms(&chat, FIRST) >= 300);
}

#[test]
fn the_next_song_of_the_chat_plays_while_its_topic_is_open() {
    let mut chat = HistoryMediaRuntime::new(false);
    chat.enter_peer(PEER);
    for id in [FIRST, SECOND] {
        chat.register_descriptor(id, song_not_cached());
    }
    chat.sync_peer_audio_tracks(PEER, &[song_message(FIRST), song_message(SECOND)]);
    let second = chat.ensure_music_registered(PEER, SECOND, &song());
    chat.toggle_or_seek_music(PEER, FIRST, &song(), None);
    // The topic has the same chat and none of these messages.
    let mut topic = HistoryMediaRuntime::new(false);
    chat.hand_audio_to(&mut topic);
    topic.sync_peer_audio_tracks(PEER, &[]);
    let _ = topic.take_away_streams();
    topic
        .audio_player_bar_mut()
        .play_item(second, None)
        .expect("the player goes on");
    topic.guard_unloaded_voice();
    assert_eq!(topic.take_away_streams(), [second]);
}

#[test]
fn what_plays_stops_when_its_message_is_deleted() {
    let mut rt = HistoryMediaRuntime::new(false);
    rt.enter_peer(PEER);
    for id in [FIRST, SECOND] {
        rt.register_descriptor(id, song_not_cached());
    }
    rt.toggle_or_seek_music(PEER, FIRST, &song(), None);
    rt.stop_deleted(&[SECOND], false);
    assert!(
        rt.audio_item_state(FIRST, AudioType::Song).0,
        "another one goes on"
    );
    // A scheduled message has the same number, and its list has the player now.
    let mut scheduled = HistoryMediaRuntime::new(false);
    scheduled.enter_peer(PEER);
    rt.hand_audio_to(&mut scheduled);
    scheduled.stop_deleted(&[FIRST], true);
    let playing = scheduled.audio_player_bar().player();
    assert!(
        playing.current(AudioType::Song).is_valid(),
        "that is another message"
    );
    scheduled.hand_audio_to(&mut rt);
    rt.stop_deleted(&[FIRST], false);
    assert!(!rt.audio_item_state(FIRST, AudioType::Song).0);
}

#[test]
fn a_round_video_the_player_goes_on_to_is_shown_as_playing() {
    let mut rt = HistoryMediaRuntime::new(false);
    rt.enter_peer(PEER);
    for id in [FIRST, SECOND] {
        rt.register_descriptor(id, not_cached());
    }
    let mut round = crate::history::tests_round_video_snap::round_post(PEER, SECOND.0, 2, 0);
    round.is_post = false;
    rt.sync_peer_audio_tracks(PEER, &[round]);
    rt.toggle_or_seek_voice(PEER, FIRST, "Ivo Marten", 2, None);
    rt.guard_unloaded_voice();
    let id = rt.ensure_voice_registered(PEER, SECOND, "Ivo Marten", 2, true);
    rt.audio_player_bar_mut()
        .play_item(id, None)
        .expect("the player goes on");
    rt.guard_unloaded_voice();
    assert!(rt.is_round_video_unmuted(SECOND));
    let ctx = egui::Context::default();
    let floating = rt.floating_round(&ctx, 100, 0).expect("it has its circle");
    assert_eq!((floating.peer_id, floating.msg_id), (PEER, SECOND));
}

/// What plays goes to the window of another account, whose chats have messages of the same numbers.
#[test]
fn a_song_goes_on_in_another_account_and_is_not_taken_for_its_messages() {
    let mut left = HistoryMediaRuntime::new(false);
    left.enter_peer(PEER);
    for id in [FIRST, SECOND] {
        left.register_descriptor(id, song_not_cached());
    }
    left.sync_peer_audio_tracks(PEER, &[song_message(FIRST), song_message(SECOND)]);
    let song = left.ensure_music_registered(PEER, FIRST, &song());
    left.toggle_or_seek_music(PEER, FIRST, &self::song(), None);

    let mut asked = Vec::new();
    left.pack_tracks(1, &mut |id| {
        asked.push(id.context_id.msg.0);
        let loader = GatedLoader::new(song_file(3.0));
        loader.release_all();
        Some(loader as Arc<dyn RangeLoader>)
    });
    asked.sort_unstable();
    // The other account cannot ask for them.
    assert_eq!(asked, [i64::from(FIRST.0), i64::from(SECOND.0)]);

    let mut next = HistoryMediaRuntime::new(false);
    left.hand_audio_to(&mut next);
    next.unpack_tracks(2);
    next.enter_peer(PEER);
    assert_eq!(next.visiting_account(), Some(1));
    assert_eq!(next.account_of_message(song.context_id), Some(1));
    advance_until(&mut next, "sound", |rt| {
        rt.audio_player_bar()
            .player()
            .get_state(AudioType::Song)
            .position_ms()
            >= 300
    });
    assert!(next.take_away_streams().is_empty());
    assert_eq!(
        song_position_ms(&next, FIRST),
        0,
        "not a message of this account"
    );
    assert!(!left.has_track());

    next.hand_audio_to(&mut left);
    left.unpack_tracks(1);
    left.sync_peer_audio_tracks(PEER, &[song_message(FIRST)]);
    assert_eq!(left.visiting_account(), None);
    assert!(
        song_position_ms(&left, FIRST) >= 300,
        "its message shows it again"
    );
}
