//! Downloads the user starts or cancels on a message's media (TGB-2982, TGB-2958).
//!
//! Port origin:
//! - `Photo::textState` / `Photo::draw` (`history/view/media/history_view_photo.cpp`): a click
//!   on a photo that is downloading cancels it (`_cancell`), a click on one that is neither
//!   loaded nor loading starts it (`_savel`), and the circle in its centre is
//!   `msgDateImgBgOver` while the pointer is over that link.
//! - Voice messages are never downloaded automatically (`Data::AutoDownload::Should`); the
//!   first play streams the file (`Media::Streaming::Player` over the document's loader, TGB-3000)
//!   and `Document::updateStatusText` shows the size only while the file is not in the cache.
//!
//! Internal design differs from tdesktop: click handlers there call the loader directly.
//! Painting here has no backend, so a click queues a [`MediaDownloadAction`] that the history
//! widget hands to the backend once per frame, before it paints. A voice track that is not
//! cached starts at once and decodes on a background thread that waits for the loader the widget
//! hands over ([`VoiceStreamSlot`]); the mixer plays silence until data comes. A backend that
//! cannot stream gets the old path: the play downloads the file and plays when it is there.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use egui::{Color32, Painter, Pos2, Rect, Stroke, Vec2};
use tg_app_core::core_types::dto::inline_media::FileLoadState;
use tg_app_core::core_types::misc::{InlineDocumentData, StreamedDocument};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_audio::{AudioError, AudioInput, AudioMsgId, AudioType, StreamedInputOpener};
use tg_video::{RangeLoader, RangeReadSeek};

use super::{
    HistoryMediaRuntime, MSG_DATE_IMG_BG, PHOTO_RADIAL_SIZE, PhotoLoadState, VoiceLoadState,
};

/// `msgDateImgBgOver` (`#00000074`): the circle with the pointer over its link.
pub(super) const MSG_DATE_IMG_BG_OVER: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 0x74);
/// `st::msgFileOverDuration`: how long the circle takes to change colour.
pub const MSG_FILE_OVER_DURATION_SECS: f32 = 0.2;

/// What a click on a photo does (`Photo::textState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoLink {
    /// Loaded (or its state is unknown): opens the media viewer (`_openl`).
    Open,
    /// Downloading: cancels the download (`_cancell`).
    Cancel,
    /// Not loaded and not downloading: starts the download (`_savel`).
    Save,
}

/// A download request the history widget passes to its backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaDownloadAction {
    /// `HistoryBackend::start_media_download`.
    Start,
    /// `HistoryBackend::cancel_media_download`.
    Cancel,
    /// `HistoryBackend::open_media_stream`, answered with
    /// [`HistoryMediaRuntime::provide_voice_stream`].
    Stream,
}

/// How long a started voice track waits for the widget to hand over its loader.
const STREAM_LOADER_TIMEOUT: Duration = Duration::from_secs(30);
/// How often, and how many times, a streamed message is asked for again after its track
/// stopped: the backend keeps a file the stream read in full (TGB-3115).
const STREAM_RECHECK_EVERY: Duration = Duration::from_millis(250);
const STREAM_RECHECK_TRIES: u8 = 8;
/// `kWaitingShowDelay`, `kWaitingShowDuration`, `kWaitingFastDuration`
/// (`media_streaming_document.cpp`), in seconds.
const WAITING_SHOW_DELAY: f64 = 0.5;
const WAITING_SHOW_DURATION: f64 = 0.5;
const WAITING_FAST_DURATION: f64 = 0.2;

/// After a streamed message's track stopped, the backend may have kept its file.
#[derive(Debug, Default, Clone, Copy)]
struct StreamRecheck {
    played: bool,
    tries_left: u8,
    last: Option<std::time::Instant>,
}

/// The waiting radial of a streamed round video (`Streaming::Document::waitingOpacity`): it
/// shows after the stream waited for [`WAITING_SHOW_DELAY`] and fades out fast.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct WaitingRadial {
    waiting_since: Option<f64>,
    fade_out_from: Option<(f64, f32)>,
    opacity: f32,
}

impl WaitingRadial {
    /// The radial's opacity at `now` (seconds) for the stream's `waiting` state.
    pub(crate) fn update(&mut self, waiting: bool, now: f64) -> f32 {
        self.opacity = if waiting {
            self.fade_out_from = None;
            // Waiting again while it fades out: go on from where it is.
            let shown = f64::from(self.opacity);
            let since = *self.waiting_since.get_or_insert(if shown > 0.0 {
                now - WAITING_SHOW_DELAY - shown * WAITING_SHOW_DURATION
            } else {
                now
            });
            ((now - since - WAITING_SHOW_DELAY) / WAITING_SHOW_DURATION).clamp(0.0, 1.0) as f32
        } else {
            self.waiting_since = None;
            if self.opacity > 0.0 {
                let (from, opacity) = *self.fade_out_from.get_or_insert((now, self.opacity));
                (f64::from(opacity) - (now - from) / WAITING_FAST_DURATION).max(0.0) as f32
            } else {
                0.0
            }
        };
        self.opacity
    }
}

#[derive(Default)]
enum StreamLoader {
    #[default]
    Waiting,
    Ready(Arc<dyn RangeLoader>),
    Unavailable,
}

/// The loader a streamed voice track waits for (TGB-3000): its decoder thread blocks in
/// [`Self::wait`] until the widget asks the backend and hands the answer over.
#[derive(Default)]
pub(super) struct VoiceStreamSlot {
    loader: Mutex<StreamLoader>,
    changed: Condvar,
}

impl fmt::Debug for VoiceStreamSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VoiceStreamSlot")
    }
}

impl VoiceStreamSlot {
    fn set(&self, loader: Option<Arc<dyn RangeLoader>>) {
        *self.loader.lock().unwrap_or_else(PoisonError::into_inner) =
            loader.map_or(StreamLoader::Unavailable, StreamLoader::Ready);
        self.changed.notify_all();
    }

    fn ready(&self) -> Option<Arc<dyn RangeLoader>> {
        match &*self.loader.lock().unwrap_or_else(PoisonError::into_inner) {
            StreamLoader::Ready(loader) => Some(Arc::clone(loader)),
            StreamLoader::Waiting | StreamLoader::Unavailable => None,
        }
    }

    fn is_waiting(&self) -> bool {
        matches!(
            *self.loader.lock().unwrap_or_else(PoisonError::into_inner),
            StreamLoader::Waiting
        )
    }

    fn wait(&self, timeout: Duration) -> Option<Arc<dyn RangeLoader>> {
        let guard = self.loader.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = self
            .changed
            .wait_timeout_while(guard, timeout, |l| matches!(l, StreamLoader::Waiting))
            .unwrap_or_else(PoisonError::into_inner);
        match &*guard {
            StreamLoader::Ready(loader) => Some(Arc::clone(loader)),
            StreamLoader::Waiting | StreamLoader::Unavailable => None,
        }
    }

    /// The input of a streamed track: waits for the loader, then reads the file as it arrives.
    pub(super) fn opener(self: &Arc<Self>, ext: String) -> StreamedInputOpener {
        let slot = Arc::clone(self);
        Arc::new(move || {
            let loader = slot
                .wait(STREAM_LOADER_TIMEOUT)
                .ok_or_else(|| AudioError::SourceNotFound("voice stream unavailable".into()))?;
            let reader = RangeReadSeek::new(loader)
                .map_err(|e| AudioError::SourceNotFound(e.to_string()))?;
            // No length: with one the decoder probes the end of the file for trailing tags,
            // which waits for the last part (TGB-3116: round video sound before it).
            Ok(AudioInput {
                reader: Box::new(reader),
                byte_len: None,
                hint_ext: Some(ext.clone()),
            })
        })
    }
}

/// A voice message the user started while its file was not cached.
#[derive(Debug, Clone, Copy)]
struct PendingVoicePlay {
    peer_id: PeerId,
    msg_id: MsgId,
    seek_frac: Option<f64>,
}

/// A round video message clicked while its file was not downloaded (TGB-2997): it starts with
/// sound once the file is there.
#[derive(Debug, Clone)]
struct PendingRoundPlay {
    peer_id: PeerId,
    msg_id: MsgId,
    sender_name: String,
    duration_secs: u32,
    clicked_at_ms: i64,
}

/// What registering a voice track needs again once its real bytes are there.
#[derive(Debug, Clone)]
struct VoiceMeta {
    sender_name: String,
    duration_secs: u32,
}

/// Download requests and the voice message waiting for its file.
#[derive(Debug, Default)]
pub(super) struct MediaDownloads {
    actions: Vec<(MsgId, MediaDownloadAction)>,
    pending_voice: Option<PendingVoicePlay>,
    pending_round: Option<PendingRoundPlay>,
    voice_meta: HashMap<MsgId, VoiceMeta>,
    /// The voice track last checked by [`HistoryMediaRuntime::guard_unloaded_voice`].
    guarded: Option<AudioMsgId>,
    /// The same for the song that plays.
    guarded_song: Option<AudioMsgId>,
    /// Loaders of the streamed voice tracks, by message.
    voice_streams: HashMap<MsgId, Arc<VoiceStreamSlot>>,
    /// Messages whose loader was asked from the backend.
    stream_requested: HashSet<MsgId>,
    /// Voice messages whose registered track streams its file.
    streamed_tracks: HashSet<MsgId>,
    /// Loaders of the tracks of a chat that plays and is not shown here.
    pub(super) left: HashMap<AudioMsgId, Arc<VoiceStreamSlot>>,
    /// Those of them that have to be asked from the backend.
    pub(super) away: Vec<AudioMsgId>,
    /// The tracks that came with the player from another account, and which one.
    pub(super) visiting: Option<(i32, HashSet<AudioMsgId>)>,
    /// The backend cannot stream: voice messages download in full before they play.
    streams_unavailable: bool,
    /// Streamed messages asked for again after their track stopped (TGB-3115).
    rechecks: HashMap<MsgId, StreamRecheck>,
    /// Waiting radials of streamed round videos.
    pub(super) waiting: HashMap<MsgId, WaitingRadial>,
}

impl MediaDownloads {
    /// Forgets what was kept by the numbers of the messages of a chat that is left.
    pub(super) fn leave_messages(&mut self) {
        self.actions.clear();
        self.pending_voice = None;
        self.pending_round = None;
        self.voice_meta.clear();
        self.rechecks.clear();
        self.waiting.clear();
    }
}

/// Circle colour between `msgDateImgBg` and `msgDateImgBgOver` (`anim::brush`).
#[must_use]
pub(super) fn circle_bg(over: f32) -> Color32 {
    let (from, to) = (
        f32::from(MSG_DATE_IMG_BG.a()),
        f32::from(MSG_DATE_IMG_BG_OVER.a()),
    );
    let alpha = from + (to - from) * over.clamp(0.0, 1.0);
    Color32::from_rgba_premultiplied(0, 0, 0, alpha.round() as u8)
}

/// `historyFileThumbDownload` (`history_file_download.png`): a down arrow, 2 px strokes.
fn paint_download_arrow(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(2.0, color);
    let tip = center + Vec2::new(0.0, 7.0);
    let ends = [
        center + Vec2::new(0.0, -8.0),
        center + Vec2::new(-6.5, 0.5),
        center + Vec2::new(6.5, 0.5),
    ];
    for end in ends {
        painter.line_segment([end, tip], stroke);
        painter.circle_filled(end, 1.0, color);
    }
    painter.circle_filled(tip, 1.0, color);
}

impl HistoryMediaRuntime {
    /// What a click on the photo of `msg_id` does.
    #[must_use]
    pub fn photo_link(&self, msg_id: MsgId) -> PhotoLink {
        match self
            .descriptors
            .get(&msg_id)
            .and_then(|d| d.photo_load.as_ref())
        {
            Some(PhotoLoadState::Loading { .. }) => PhotoLink::Cancel,
            Some(PhotoLoadState::NotLoaded) => PhotoLink::Save,
            Some(PhotoLoadState::Ready { .. } | PhotoLoadState::Pending) | None => PhotoLink::Open,
        }
    }

    /// Queues a download request for the backend.
    pub fn queue_download(&mut self, msg_id: MsgId, action: MediaDownloadAction) {
        self.downloads.actions.push((msg_id, action));
    }

    /// Download requests queued since the last call.
    pub fn take_download_actions(&mut self) -> Vec<(MsgId, MediaDownloadAction)> {
        std::mem::take(&mut self.downloads.actions)
    }

    /// The not loaded state of a photo (`Photo::draw` with `!loaded && !_data->loading()`):
    /// the circle with the download arrow.
    pub(in crate::history) fn paint_photo_download(painter: &Painter, rect: Rect, over: f32) {
        let center = rect.center();
        painter.circle_filled(center, PHOTO_RADIAL_SIZE / 2.0, circle_bg(over));
        paint_download_arrow(painter, center, Color32::WHITE);
    }

    /// Whether the voice file of `msg_id` is in the media cache: `Some(false)` while it has to
    /// be downloaded, `None` for data without a cache (demo).
    #[must_use]
    pub fn voice_loaded(&self, msg_id: MsgId) -> Option<bool> {
        let desc = self.descriptors.get(&msg_id)?;
        if desc.audio_bytes.is_some() {
            Some(true)
        } else {
            desc.voice_load.map(|load| load == VoiceLoadState::Cached)
        }
    }

    /// Which player `msg_id` belongs to: songs have one of their own.
    fn track_type(&self, msg_id: MsgId) -> AudioType {
        match self.registered_audio.get(&msg_id) {
            Some(id) => id.audio_type,
            None => AudioType::Voice,
        }
    }

    /// How much of the file of `msg_id` its stream has got (`Document::dataProgress`); `None`
    /// when it does not stream, or all of it is here.
    #[must_use]
    pub fn stream_progress(&self, msg_id: MsgId) -> Option<f32> {
        let slot = self.downloads.voice_streams.get(&msg_id)?;
        if self.voice_loaded(msg_id) != Some(false)
            || !self.audio_item_state(msg_id, self.track_type(msg_id)).0
        {
            return None;
        }
        let Some(loader) = slot.ready() else {
            return slot.is_waiting().then_some(0.0);
        };
        let (loaded, size) = (loader.loaded_bytes()?, loader.size().max(1));
        (loaded < size).then_some((loaded as f64 / size as f64) as f32)
    }

    /// Whether `msg_id` was started and waits for its file.
    #[must_use]
    pub fn voice_play_pending(&self, msg_id: MsgId) -> bool {
        self.downloads
            .pending_voice
            .is_some_and(|p| p.msg_id == msg_id)
    }

    /// The voice message (or round video message) waiting for its file, polled by the history
    /// widget.
    #[must_use]
    pub fn pending_voice_msg(&self) -> Option<MsgId> {
        self.downloads
            .pending_voice
            .map(|p| p.msg_id)
            .or_else(|| self.downloads.pending_round.as_ref().map(|p| p.msg_id))
    }

    /// Whether the round video `msg_id` is not downloaded and waits for a click to download
    /// (its autoplay is off): tdesktop shows the play button over the thumbnail then.
    #[must_use]
    pub(super) fn round_waits_for_click(&self, msg_id: MsgId) -> bool {
        self.descriptors
            .get(&msg_id)
            .is_some_and(|d| d.voice_load == Some(VoiceLoadState::NotLoaded))
            && !self
                .downloads
                .pending_round
                .as_ref()
                .is_some_and(|p| p.msg_id == msg_id)
    }

    /// A click on a round video that is not downloaded: downloads it (unless it already
    /// downloads) and starts it with sound when it is there. Returns `false` for data without
    /// a download state (nothing to wait for).
    pub(super) fn request_round_play(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        sender_name: &str,
        duration_secs: u32,
        now_ms: i64,
    ) -> bool {
        let Some(load) = self.descriptors.get(&msg_id).and_then(|d| d.voice_load) else {
            return false;
        };
        self.downloads.pending_round = Some(PendingRoundPlay {
            peer_id,
            msg_id,
            sender_name: sender_name.to_owned(),
            duration_secs,
            clicked_at_ms: now_ms,
        });
        if load == VoiceLoadState::NotLoaded {
            self.queue_download(msg_id, MediaDownloadAction::Start);
        }
        true
    }

    /// Starts the pending round video once its file is registered.
    pub(super) fn play_pending_round_if_loaded(&mut self, msg_id: MsgId) {
        let ready = self
            .descriptors
            .get(&msg_id)
            .is_some_and(|d| d.video_data.is_some() || d.audio_bytes.is_some());
        if !ready {
            return;
        }
        let Some(pending) = self.downloads.pending_round.take_if(|p| p.msg_id == msg_id) else {
            return;
        };
        self.click_round_video(
            pending.peer_id,
            msg_id,
            &pending.sender_name,
            pending.duration_secs,
            pending.clicked_at_ms,
        );
    }

    pub(super) fn remember_voice_meta(
        &mut self,
        msg_id: MsgId,
        sender_name: &str,
        duration_secs: u32,
    ) {
        self.downloads.voice_meta.insert(
            msg_id,
            VoiceMeta {
                sender_name: sender_name.to_owned(),
                duration_secs,
            },
        );
    }

    /// A click on the round video `msg_id` that is not downloaded: it plays from a stream
    /// while it downloads (TGB-3116), so it counts as loaded from now on. `false` when the
    /// backend cannot stream: the click downloads the whole file first (TGB-2997).
    pub(super) fn stream_round(&mut self, msg_id: MsgId) -> bool {
        let not_loaded = self
            .descriptors
            .get(&msg_id)
            .is_some_and(|d| d.voice_load == Some(VoiceLoadState::NotLoaded));
        // A round video that already downloads in full only waits for it.
        if !not_loaded || !self.streams_voice(msg_id) {
            return false;
        }
        self.request_voice_stream(msg_id);
        true
    }

    /// Whether the round video `msg_id` is to start by itself from a stream, and does not yet.
    pub(in crate::history) fn round_autoplays_from_stream(&self, msg_id: MsgId) -> bool {
        self.policy
            .allows_inline(tg_app_media::media::inline::InlinePlaybackKind::RoundVideo)
            && !self.downloads.stream_requested.contains(&msg_id)
            && self.descriptors.get(&msg_id).is_some_and(|d| {
                d.voice_load == Some(VoiceLoadState::NotLoaded)
                    && d.file_load == Some(FileLoadState::StreamOnly)
            })
    }

    /// Whether the round video `msg_id` that is not downloaded plays from a stream: its loader
    /// was asked for and has not been refused.
    pub(super) fn round_streams(&self, msg_id: MsgId) -> bool {
        self.downloads.stream_requested.contains(&msg_id)
            && self
                .downloads
                .voice_streams
                .get(&msg_id)
                .is_some_and(|slot| slot.is_waiting() || slot.ready().is_some())
    }

    /// The video of the round video `msg_id` that plays from a stream, once the backend
    /// handed over its loader.
    pub(super) fn round_stream_data(&self, msg_id: MsgId) -> Option<InlineDocumentData> {
        let loader = self.downloads.voice_streams.get(&msg_id)?.ready()?;
        Some(InlineDocumentData::Stream(StreamedDocument(loader)))
    }

    /// Whether the not cached voice message `msg_id` plays from a stream (TGB-3000).
    pub(super) fn streams_voice(&self, msg_id: MsgId) -> bool {
        !self.downloads.streams_unavailable
            && self
                .descriptors
                .get(&msg_id)
                .is_some_and(|d| d.audio_bytes.is_none() && d.voice_load.is_some())
    }

    /// The loader slot of `msg_id`'s streamed track.
    pub(super) fn voice_stream_slot(&mut self, msg_id: MsgId) -> Arc<VoiceStreamSlot> {
        Arc::clone(self.downloads.voice_streams.entry(msg_id).or_default())
    }

    /// Asks the backend (on the next frame) for the loader of `msg_id`, once.
    pub(super) fn request_voice_stream(&mut self, msg_id: MsgId) {
        let slot = self.voice_stream_slot(msg_id);
        if slot.is_waiting() && self.downloads.stream_requested.insert(msg_id) {
            self.queue_download(msg_id, MediaDownloadAction::Stream);
        }
    }

    /// The backend's answer to [`MediaDownloadAction::Stream`]. Without a loader the backend
    /// cannot stream: the voice message that was to play downloads in full and plays then.
    pub fn provide_voice_stream(&mut self, msg_id: MsgId, loader: Option<Arc<dyn RangeLoader>>) {
        let streamed = loader.is_some();
        self.voice_stream_slot(msg_id).set(loader);
        if streamed {
            return;
        }
        if self.track_type(msg_id) == AudioType::Song {
            // The message is gone, or its file has no size: there is nothing to play.
            if let Some(audio_id) = self.registered_audio.remove(&msg_id)
                && self.audio_player_bar.player().current(AudioType::Song) == audio_id
            {
                self.audio_player_bar
                    .player_mut()
                    .stop(AudioType::Song, false);
            }
            self.drop_voice_stream(msg_id);
            return;
        }
        self.downloads.streams_unavailable = true;
        if self.unmuted_round_msg == Some(msg_id) {
            self.round_stream_refused(msg_id);
        }
        // Tracks registered to stream fail at once and register again as before.
        for (id, slot) in std::mem::take(&mut self.downloads.voice_streams) {
            slot.set(None);
            if id != msg_id {
                self.registered_audio.remove(&id);
            }
        }
        self.downloads.stream_requested.clear();
        self.downloads.streamed_tracks.clear();
        let Some(audio_id) = self.registered_audio.remove(&msg_id) else {
            return;
        };
        let player = self.audio_player_bar.player();
        if player.current(AudioType::Voice) != audio_id
            || player
                .get_state(AudioType::Voice)
                .state
                .is_stopped_or_stopping()
        {
            return;
        }
        self.audio_player_bar
            .player_mut()
            .stop(AudioType::Voice, false);
        let peer_id = self.active_peer;
        self.request_voice_play(peer_id, msg_id, None);
    }

    /// The backend cannot stream the round video that was to play from a stream: stop its
    /// sound and download it in full, then play it (the TGB-2997 path).
    fn round_stream_refused(&mut self, msg_id: MsgId) {
        if let Some(audio_id) = self.registered_audio.get(&msg_id).copied()
            && self.audio_player_bar.player().current(AudioType::Voice) == audio_id
        {
            self.audio_player_bar
                .player_mut()
                .stop(AudioType::Voice, false);
        }
        self.unmuted_round_msg = None;
        self.round_sound_seen_active = false;
        let Some(meta) = self.downloads.voice_meta.get(&msg_id).cloned() else {
            return;
        };
        let peer_id = self.active_peer;
        self.request_round_play(peer_id, msg_id, &meta.sender_name, meta.duration_secs, 0);
    }

    /// Streamed messages to ask the backend for again: their track stopped after it played,
    /// and the backend keeps a file the stream read in full (TGB-3115), which then counts as
    /// loaded. Asked a few times, [`STREAM_RECHECK_EVERY`] apart; the flag says whether more
    /// asks are due (the widget repaints for them).
    pub fn take_stream_rechecks(&mut self) -> (Vec<MsgId>, bool) {
        let streamed: Vec<MsgId> = self.downloads.voice_streams.keys().copied().collect();
        let now = std::time::Instant::now();
        let (mut due, mut more) = (Vec::new(), false);
        for msg_id in streamed {
            let active = self.audio_item_state(msg_id, self.track_type(msg_id)).0;
            let recheck = self.downloads.rechecks.entry(msg_id).or_default();
            if active {
                *recheck = StreamRecheck {
                    played: true,
                    tries_left: STREAM_RECHECK_TRIES,
                    last: None,
                };
                continue;
            }
            if !recheck.played || recheck.tries_left == 0 {
                continue;
            }
            more = true;
            if recheck
                .last
                .is_some_and(|last| now.duration_since(last) < STREAM_RECHECK_EVERY)
            {
                continue;
            }
            recheck.last = Some(now);
            recheck.tries_left -= 1;
            due.push(msg_id);
        }
        (due, more)
    }

    /// Whether the streamed round video `msg_id` waits for data: no frame yet, or its sound
    /// waits for the stream (`Streaming::Instance::waitingShown`).
    pub(crate) fn round_stream_waiting(&self, msg_id: MsgId, has_frame: bool) -> bool {
        if !self.round_streams(msg_id)
            || self
                .descriptors
                .get(&msg_id)
                .is_some_and(|d| d.video_data.is_some())
        {
            return false;
        }
        let (active, _, _, _, state) = self.audio_item_state(msg_id, AudioType::Voice);
        !has_frame || (active && state.waiting_for_data)
    }

    /// Forgets the stream of `msg_id` once its file is in the cache.
    pub(super) fn drop_voice_stream(&mut self, msg_id: MsgId) {
        self.downloads.rechecks.remove(&msg_id);
        self.downloads.waiting.remove(&msg_id);
        self.downloads.voice_streams.remove(&msg_id);
        self.downloads.stream_requested.remove(&msg_id);
        self.downloads.streamed_tracks.remove(&msg_id);
    }

    /// The input of `msg_id`'s streamed track; marks the registration as streamed.
    pub(super) fn voice_stream_opener(
        &mut self,
        msg_id: MsgId,
        is_round: bool,
    ) -> tg_audio::StreamedInputOpener {
        let ext = self
            .descriptors
            .get(&msg_id)
            .and_then(|d| d.audio_ext.clone())
            .unwrap_or_else(|| {
                let ext = match (is_round, self.track_type(msg_id)) {
                    (true, _) => "mp4",
                    (false, AudioType::Song) => "mp3",
                    (false, _) => "ogg",
                };
                ext.to_owned()
            });
        self.downloads.streamed_tracks.insert(msg_id);
        self.voice_stream_slot(msg_id).opener(ext)
    }

    /// A voice track registered before the message was known to be not cached plays a
    /// stand-in: switch the same track (same id, so the playlist keeps it) to the stream.
    pub(super) fn stream_registered_voice(&mut self, msg_id: MsgId) {
        if !self.streams_voice(msg_id)
            || self.downloads.streamed_tracks.contains(&msg_id)
            || (self.track_type(msg_id) == AudioType::Voice
                && !self.downloads.voice_meta.contains_key(&msg_id))
        {
            return;
        }
        let Some(&audio_id) = self.registered_audio.get(&msg_id) else {
            return;
        };
        let open = self.voice_stream_opener(msg_id, false);
        self.audio_backend.stream_track(audio_id, open);
    }

    /// A play (or seek) of a voice message whose file is not cached and cannot be streamed:
    /// starts the download and plays when it arrives. A second click before that takes the
    /// play back, like a pause.
    pub(super) fn request_voice_play(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        seek_frac: Option<f64>,
    ) {
        if self.voice_play_pending(msg_id) && seek_frac.is_none() {
            self.downloads.pending_voice = None;
            return;
        }
        self.downloads.pending_voice = Some(PendingVoicePlay {
            peer_id,
            msg_id,
            seek_frac,
        });
        self.queue_download(msg_id, MediaDownloadAction::Start);
    }

    /// Plays the pending voice message once its bytes are registered.
    pub(super) fn play_pending_voice_if_loaded(&mut self, msg_id: MsgId) {
        if !self.voice_play_pending(msg_id) || self.voice_loaded(msg_id) != Some(true) {
            return;
        }
        let Some(pending) = self.downloads.pending_voice.take() else {
            return;
        };
        let Some(meta) = self.downloads.voice_meta.get(&msg_id).cloned() else {
            return;
        };
        self.toggle_or_seek_voice(
            pending.peer_id,
            msg_id,
            &meta.sender_name,
            meta.duration_secs,
            pending.seek_frac,
        );
    }

    /// Forgets which message has which track. The loaders of the chats that play stay, so that
    /// their playlists go on.
    pub(super) fn leave_tracks(&mut self) {
        let player = self.audio_player_bar.player();
        let playing: Vec<_> = [AudioType::Voice, AudioType::Song]
            .into_iter()
            .filter(|&kind| !player.get_state(kind).state.is_stopped_or_stopping())
            .map(|kind| player.current(kind).context_id.peer)
            .collect();
        for (msg_id, audio_id) in std::mem::take(&mut self.registered_audio) {
            let Some(slot) = self.downloads.voice_streams.remove(&msg_id) else {
                continue;
            };
            if slot.is_waiting() && self.downloads.stream_requested.contains(&msg_id) {
                self.downloads.away.push(audio_id);
            }
            self.downloads.left.insert(audio_id, slot);
        }
        self.downloads
            .left
            .retain(|id, _| playing.contains(&id.context_id.peer));
        self.downloads.voice_streams.clear();
        self.downloads.stream_requested.clear();
        self.downloads.streamed_tracks.clear();
        self.unmuted_round_msg = None;
        self.round_sound_seen_active = false;
    }

    /// The chat that is shown may be the one that plays: its messages show it again. Its loaders
    /// stay among those of the playlist, too: a topic shows only some of its messages.
    pub(super) fn take_tracks_back(&mut self) {
        let peer = tg_audio::PeerId(self.active_peer.0);
        let back: Vec<AudioMsgId> = (self.downloads.left.keys())
            .filter(|id| id.context_id.peer == peer && self.account_of(**id).is_none())
            .copied()
            .collect();
        for id in back {
            if let Some(slot) = self.downloads.left.get(&id).cloned()
                && let Ok(msg) = i32::try_from(id.context_id.msg.0)
            {
                if !slot.is_waiting() {
                    self.downloads.stream_requested.insert(MsgId(msg));
                }
                self.downloads.voice_streams.insert(MsgId(msg), slot);
            }
        }
        if let Some(play) = &self.round_play
            && play.peer_id == self.active_peer
            && self.account_of(play.audio_id).is_none()
            && self.audio_player_bar.player().current(AudioType::Voice) == play.audio_id
        {
            self.unmuted_round_msg = Some(play.msg_id);
            self.registered_audio.insert(play.msg_id, play.audio_id);
        }
    }

    /// The account of a track that plays here and is not of this one.
    #[must_use]
    pub fn account_of(&self, id: AudioMsgId) -> Option<i32> {
        let (account, tracks) = self.downloads.visiting.as_ref()?;
        tracks.contains(&id).then_some(*account)
    }

    /// The same for the message a track is of.
    #[must_use]
    pub fn account_of_message(&self, id: tg_audio::FullMsgId) -> Option<i32> {
        let player = self.audio_player_bar.player();
        [AudioType::Song, AudioType::Voice]
            .map(|kind| player.current(kind))
            .into_iter()
            .filter(|track| track.context_id == id)
            .find_map(|track| self.account_of(track))
    }

    /// The account that is not this one and whose track the player has.
    #[must_use]
    pub fn visiting_account(&self) -> Option<i32> {
        let player = self.audio_player_bar.player();
        [AudioType::Song, AudioType::Voice]
            .into_iter()
            .filter(|&kind| !player.get_state(kind).state.is_stopped_or_stopping())
            .find_map(|kind| self.account_of(player.current(kind)))
    }

    /// Whether something plays or is paused in the player of this list.
    #[must_use]
    pub fn has_track(&self) -> bool {
        self.audio_player_bar.player().has_track()
    }

    /// The tracks that go on in another account: those of the playlists that play. The other
    /// account cannot ask for their files, so `open` gives them their loaders now.
    pub(crate) fn pack_tracks(
        &mut self,
        account: i32,
        open: &mut dyn FnMut(AudioMsgId) -> Option<Arc<dyn RangeLoader>>,
    ) {
        if self.visiting_account().is_some() {
            return;
        }
        self.leave_tracks();
        self.downloads.away.clear();
        for (id, slot) in &self.downloads.left {
            if slot.is_waiting() {
                slot.set(open(*id));
            }
        }
        let player = self.audio_player_bar.player();
        let mut tracks: HashSet<_> = self.downloads.left.keys().copied().collect();
        tracks.extend([AudioType::Song, AudioType::Voice].map(|kind| player.current(kind)));
        tracks.remove(&AudioMsgId::default());
        self.downloads.visiting = Some((account, tracks));
    }

    /// The player is again in the account it belongs to, or plays something of this one.
    pub(crate) fn unpack_tracks(&mut self, account: i32) {
        self.downloads
            .visiting
            .take_if(|(owner, _)| *owner == account);
    }

    /// Tracks of other chats that wait for their loader: the player went on to them.
    pub fn take_away_streams(&mut self) -> Vec<AudioMsgId> {
        std::mem::take(&mut self.downloads.away)
    }

    /// The backend's answer for one of [`Self::take_away_streams`]. Without a loader there is
    /// nothing to play.
    pub fn provide_away_stream(&mut self, id: AudioMsgId, loader: Option<Arc<dyn RangeLoader>>) {
        let gone = loader.is_none();
        if let Some(slot) = self.downloads.left.get(&id) {
            slot.set(loader);
        }
        if gone && self.audio_player_bar.player().current(id.audio_type) == id {
            self.audio_player_bar
                .player_mut()
                .stop(id.audio_type, false);
        }
    }

    /// The loaders of the shown chat that are asked for, when its list is not painted.
    pub fn take_stream_actions(&mut self) -> Vec<MsgId> {
        self.downloads
            .actions
            .extract_if(.., |(_, action)| *action == MediaDownloadAction::Stream)
            .map(|(id, _)| id)
            .collect()
    }

    /// Asks for the loader of `current` when its chat is not shown. `false` when it is.
    fn guard_away(&mut self, current: AudioMsgId) -> bool {
        let Some(slot) = self.downloads.left.get(&current) else {
            return false;
        };
        if slot.is_waiting() && !self.downloads.away.contains(&current) {
            self.downloads.away.push(current);
        }
        true
    }

    /// The player went on to a round video by itself: it shows that it plays like one that was
    /// clicked, in its message or in the floating circle.
    fn follow_round_track(&mut self, msg_id: MsgId, current: AudioMsgId) {
        if !current.is_video_message || self.unmuted_round_msg == Some(msg_id) {
            return;
        }
        self.unmuted_round_msg = Some(msg_id);
        self.round_sound_seen_active = false;
        self.round_play = Some(super::round_float::RoundPlay {
            peer_id: self.active_peer,
            msg_id,
            audio_id: current,
            duration_secs: u32::try_from(current.duration_ms / 1000).unwrap_or(0),
            data: None,
        });
    }

    /// The playlist moved on to a song: its track waits for the loader.
    fn guard_song(&mut self) {
        let player = self.audio_player_bar.player();
        let current = player.current(AudioType::Song);
        if self.downloads.guarded_song == Some(current) {
            return;
        }
        self.downloads.guarded_song = Some(current);
        if self.guard_away(current) {
            return;
        }
        let next = self
            .registered_audio
            .iter()
            .find_map(|(msg_id, id)| (*id == current).then_some(*msg_id));
        if let Some(msg_id) = next
            && self.streams_voice(msg_id)
        {
            self.request_voice_stream(msg_id);
        }
    }

    /// The playlist moved on to a voice message whose file is not cached (the previous one
    /// ended, or the bar's next / previous button). Its streamed track already plays and waits
    /// for its loader: ask the backend for it, the bar stays open. Without streaming the track
    /// is only a stand-in, so stop it and play the message through the download path instead.
    pub fn guard_unloaded_voice(&mut self) {
        self.guard_song();
        let player = self.audio_player_bar.player();
        let current = player.current(AudioType::Voice);
        if self.downloads.guarded == Some(current) {
            return;
        }
        self.downloads.guarded = Some(current);
        if player
            .get_state(AudioType::Voice)
            .state
            .is_stopped_or_stopping()
        {
            return;
        }
        if self.guard_away(current) {
            return;
        }
        let Some(msg_id) = self
            .registered_audio
            .iter()
            .find_map(|(msg_id, id)| (*id == current).then_some(*msg_id))
        else {
            return;
        };
        self.follow_round_track(msg_id, current);
        if self.voice_loaded(msg_id) != Some(false) {
            return;
        }
        if self.streams_voice(msg_id) {
            self.request_voice_stream(msg_id);
            return;
        }
        self.audio_player_bar
            .player_mut()
            .stop(AudioType::Voice, false);
        self.downloads.guarded = None;
        let peer_id = self.active_peer;
        self.request_voice_play(peer_id, msg_id, None);
    }
}
