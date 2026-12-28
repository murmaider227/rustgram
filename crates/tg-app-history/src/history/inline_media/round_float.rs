//! The round video message that plays with sound, for the floating circle
//! (`Media::Player::Float`, `media/player/media_player_float.cpp`): while its message is not on
//! screen, or another chat is open, its picture goes on there.

use super::*;

/// Decoder of the floating circle; the message has one of its own (`media_item_id_for_msg`).
const FLOAT_ITEM: MediaItemId = MediaItemId(0x7800_0000);

/// The round video message whose sound was started last.
#[derive(Clone)]
pub(super) struct RoundPlay {
    pub peer_id: PeerId,
    pub msg_id: MsgId,
    pub audio_id: AudioMsgId,
    pub duration_secs: u32,
    /// Its video, once it is known: the chat it is from can be left.
    pub data: Option<InlineDocumentData>,
}

/// What the floating circle shows now.
#[derive(Clone)]
pub struct FloatingRound {
    /// Chat of the message.
    pub peer_id: PeerId,
    /// The message.
    pub msg_id: MsgId,
    /// Its message is on screen: the circle is hidden (`hiddenByHistory`).
    pub on_screen: bool,
    /// The picture, already round; `None` while the first one is decoded.
    pub texture: Option<TextureHandle>,
    /// How much was played.
    pub progress: f32,
    /// The sound is paused.
    pub paused: bool,
}

impl HistoryMediaRuntime {
    /// The round video message that plays with sound (`FloatController::checkCurrent`), with its
    /// picture at `side_px` when its message is not on screen. Nothing is decoded otherwise.
    pub fn floating_round(
        &mut self,
        ctx: &egui::Context,
        side_px: u32,
        now_ms: i64,
    ) -> Option<FloatingRound> {
        // A list that is not painted (no chat, or a page over it) shows nothing.
        let painted = std::mem::take(&mut self.list_painted);
        let play = self.round_play.as_ref()?;
        let state = self.audio_player_bar.player().get_state(AudioType::Voice);
        let current = self.audio_player_bar.player().current(AudioType::Voice);
        if current != play.audio_id || state.state.is_stopped_or_stopping() {
            self.end_floating_round();
            return None;
        }
        let (peer_id, msg_id) = (play.peer_id, play.msg_id);
        if play.data.is_none() && self.active_peer == peer_id {
            let data = self
                .descriptors
                .get(&msg_id)
                .and_then(|d| d.video_data.clone())
                .or_else(|| self.round_stream_data(msg_id));
            if let Some(play) = &mut self.round_play {
                play.data = data;
            }
        }
        let play = self.round_play.as_ref()?;
        let on_screen =
            painted && self.active_peer == peer_id && self.visible_last_frame.contains(&msg_id);
        let progress = (state.progress() as f32).clamp(0.0, 1.0);
        let paused = !state.state.show_pause_icon();
        let mut texture = None;
        if on_screen {
            self.inline.remove(FLOAT_ITEM);
        } else if let Some(data) = play.data.as_ref() {
            // The open decoder has the file: it is not copied for every frame.
            let data = if self.inline.item_position_ms(FLOAT_ITEM).is_some() {
                InlineDocumentData::Bytes(Vec::new())
            } else {
                data.clone()
            };
            let audio_ms = (f64::from(progress) * f64::from(play.duration_secs) * 1000.0) as i64;
            self.inline.set_autoplay_round_videos(true);
            let source = InlineMediaSource {
                id: FLOAT_ITEM,
                kind: InlinePlaybackKind::RoundVideo,
                data,
                target_size: Some((side_px, side_px)),
            };
            let started = self.inline.item_position_ms(FLOAT_ITEM).is_none();
            let frame = self.inline.frame_for(ctx, &source, now_ms);
            self.inline.set_item_paused(FLOAT_ITEM, paused, now_ms);
            let position = self.inline.item_position_ms(FLOAT_ITEM);
            let apart =
                position.is_some_and(|at| (at - audio_ms).abs() > round_video::RESYNC_DRIFT_MS);
            if !paused && (started || apart) {
                self.inline.seek_item(FLOAT_ITEM, audio_ms, now_ms);
            }
            texture = frame.texture;
        }
        Some(FloatingRound {
            peer_id,
            msg_id,
            on_screen,
            texture,
            progress,
            paused,
        })
    }

    /// `msg_id` plays in a place of its own (a view-once message): it has no circle
    /// (`FloatController::checkCurrent`: `!media->ttlSeconds()`).
    pub fn keep_round_out_of_circle(&mut self, msg_id: MsgId) {
        self.round_play.take_if(|play| play.msg_id == msg_id);
    }

    /// Pauses the sound of the floating circle, or lets it go on (`Float::pauseResume`).
    pub fn pause_floating_round(&mut self) {
        let _ = self
            .audio_player_bar
            .player_mut()
            .play_pause(AudioType::Voice);
    }

    /// The circle was dragged out of the window (`MainWidget::floatPlayerClosed`): the player
    /// closes.
    pub fn close_floating_round(&mut self) {
        self.audio_player_bar.stop_and_close();
        self.end_floating_round();
    }

    fn end_floating_round(&mut self) {
        self.inline.remove(FLOAT_ITEM);
        if let Some(play) = self.round_play.take()
            && self.unmuted_round_msg == Some(play.msg_id)
        {
            self.unmuted_round_msg = None;
            self.round_sound_seen_active = false;
            self.round_seek_positions.remove(&play.msg_id);
        }
    }
}
