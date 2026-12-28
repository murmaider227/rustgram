//! The layer that plays a view-once voice or round video message.
//!
//! Port of `ChatHelpers::ShowTTLMediaLayerWidget`
//! (`chat_helpers/ttl_media_layer_widget.cpp`): the message alone over a dimmed window, played
//! at once, with a hint above it and "Delete and close" under it. It counts as listened to once
//! its first sound (voice) or first frame (round video) is out; one that fails to load or play
//! stays unopened. Closing the layer, or the end of playback, uses a received message up.
//!
//! Internal design differs from tdesktop: the file is downloaded in full, into memory, before
//! playback starts, so a connection that breaks in the middle cannot use up a message that was
//! only half heard. Only a file that is too large to be held in memory plays while it comes.
//!
//! View-once photos and videos open in the media viewer (`tg_app_media::media::disappearing`).

use egui::{
    Align2, Area, Color32, CornerRadius, CursorIcon, FontId, Id, Order, Pos2, Rect, Sense, Shape,
    Stroke, Ui, Vec2,
};
use tg_audio::{AudioType, PlaybackState};
use tg_ui::tg_style::st;

use crate::history::backend::{HistoryBackend, HistoryMedia, HistoryMessage, VoiceAttachment};
use crate::history::inline_media::{
    HistoryMediaRuntime, RoundVideoPhase, paint_round_video_inline,
};
use crate::history::media::format_duration;
use crate::history::sections_model::RoundVideoAttachment;
use crate::history::theme::HistoryColors;
use crate::history::voice_view::{
    WaveformBarsCache, paint_waveform_bars, waveform_available_width,
};
use tg_app_core::core_types::dto::inline_media::{FileLoadState, VoiceLoadState};
use tg_app_core::stand_in::types::{MsgId, PeerId};

/// A started track that reports no playback for this long has failed.
const START_TIMEOUT_SECS: f64 = 5.0;
/// The same for one that plays while it comes: its first parts have to be downloaded.
const STREAM_TIMEOUT_SECS: f64 = 30.0;
/// Size of the voice message bubble.
const VOICE_BUBBLE: Vec2 = Vec2::new(320.0, 64.0);
/// Play / pause circle of the voice message.
const VOICE_BUTTON: f32 = 44.0;
const VOICE_PADDING: f32 = 10.0;

#[derive(Debug, Clone)]
enum Content {
    Voice(VoiceAttachment),
    Round(RoundVideoAttachment),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// The file is not there yet; `requested` once its download was started.
    Loading { requested: bool },
    /// Handed to the player at `since`; `active` once the player reported it.
    /// It has failed when nothing came out after `limit` seconds.
    Playing {
        since: f64,
        active: bool,
        limit: f64,
    },
}

/// What the history widget does after a frame of the layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewOnceOutcome {
    /// Nothing changed.
    Open,
    /// The first sound or frame of a received message is out: report it as viewed.
    Viewed,
    /// The layer is closed. `burn`: a received message was viewed, so it expires.
    Closed {
        /// The message expires now.
        burn: bool,
    },
    /// The file could not be loaded or played; the message stays unopened.
    Failed,
}

/// State of the open layer.
#[derive(Debug)]
pub struct ViewOnceLayer {
    peer_id: PeerId,
    msg_id: MsgId,
    outgoing: bool,
    sender_name: String,
    /// The other side of the chat, for the sender's hint.
    peer_name: String,
    content: Content,
    stage: Stage,
    viewed: bool,
    close_requested: bool,
    bars: WaveformBarsCache,
}

impl ViewOnceLayer {
    /// The layer for `msg`, `None` when it is not a voice or round video message.
    #[must_use]
    pub fn for_message(msg: &HistoryMessage, peer_name: &str) -> Option<Self> {
        let content = match msg.media.as_ref()? {
            HistoryMedia::Voice(voice) => Content::Voice(voice.clone()),
            HistoryMedia::RoundVideo(round) => Content::Round(round.clone()),
            _ => return None,
        };
        Some(Self {
            peer_id: msg.peer_id,
            msg_id: msg.id,
            outgoing: msg.outgoing,
            sender_name: msg.sender_name.clone(),
            peer_name: peer_name.to_owned(),
            content,
            stage: Stage::Loading { requested: false },
            viewed: false,
            close_requested: false,
            bars: WaveformBarsCache::default(),
        })
    }

    /// Chat of the message.
    #[must_use]
    pub const fn peer_id(&self) -> PeerId {
        self.peer_id
    }

    /// The message.
    #[must_use]
    pub const fn msg_id(&self) -> MsgId {
        self.msg_id
    }

    /// Closes the layer on its next frame (Escape, another chat, the passcode lock).
    pub fn request_close(&mut self) {
        self.close_requested = true;
    }

    /// Runs and paints one frame.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        runtime: &mut HistoryMediaRuntime,
        backend: &dyn HistoryBackend,
        colors: &HistoryColors,
        now_secs: f64,
    ) -> ViewOnceOutcome {
        if self.close_requested {
            return self.close(runtime);
        }
        if let Stage::Loading { requested } = self.stage
            && !self.load(runtime, backend, requested, now_secs)
        {
            return ViewOnceOutcome::Failed;
        }
        let (clicked_close, frame_shown, frame_failed) = self.paint(ui, runtime, colors);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(40));
        // The frame of the click may be the first one that shows or plays something: that is
        // reported first, and the layer closes on the next frame.
        self.close_requested |= clicked_close;
        self.follow_playback(runtime, frame_shown, frame_failed, now_secs)
    }

    /// Waits for the file and starts it. Returns `false` when it cannot be loaded.
    fn load(
        &mut self,
        runtime: &mut HistoryMediaRuntime,
        backend: &dyn HistoryBackend,
        requested: bool,
        now_secs: f64,
    ) -> bool {
        let Some(desc) = backend.inline_media_descriptor(self.peer_id, self.msg_id) else {
            return false;
        };
        let streams = desc.file_load == Some(FileLoadState::StreamOnly);
        if desc.audio_bytes.is_none() && desc.video_data.is_none() && !streams {
            let not_loading = desc.voice_load == Some(VoiceLoadState::NotLoaded);
            if requested {
                return !not_loading;
            }
            backend.start_media_download(self.peer_id, self.msg_id);
            self.stage = Stage::Loading { requested: true };
            return true;
        }
        runtime.register_descriptor(self.msg_id, desc);
        // Opening it was the click on its cover.
        runtime.reveal_spoiler(self.msg_id, now_secs);
        match &self.content {
            Content::Voice(voice) => runtime.toggle_or_seek_voice(
                self.peer_id,
                self.msg_id,
                &self.sender_name,
                voice.duration_secs,
                Some(0.0),
            ),
            Content::Round(round) => runtime.click_round_video(
                self.peer_id,
                self.msg_id,
                &self.sender_name,
                round.duration_secs,
                (now_secs * 1000.0).max(0.0) as i64,
            ),
        }
        self.stage = Stage::Playing {
            since: now_secs,
            active: false,
            limit: if streams {
                STREAM_TIMEOUT_SECS
            } else {
                START_TIMEOUT_SECS
            },
        };
        true
    }

    /// Whether the message got out to the user, ended or failed in this frame.
    fn follow_playback(
        &mut self,
        runtime: &mut HistoryMediaRuntime,
        frame_shown: bool,
        frame_failed: bool,
        now_secs: f64,
    ) -> ViewOnceOutcome {
        let Stage::Playing {
            since,
            active,
            limit,
        } = &mut self.stage
        else {
            return ViewOnceOutcome::Open;
        };
        // It plays here only, and leaves with this layer.
        runtime.keep_round_out_of_circle(self.msg_id);
        let (now_active, _, _, _, state) = runtime.audio_item_state(self.msg_id, AudioType::Voice);
        *active |= now_active;
        let (started, ended) = match self.content {
            Content::Voice(_) => (
                now_active && state.position_ms() > 0 && !state.waiting_for_data,
                *active && !now_active,
            ),
            Content::Round(_) => (
                frame_shown,
                *active
                    && !matches!(
                        runtime.round_video_phase(self.msg_id),
                        RoundVideoPhase::SoundPlaying | RoundVideoPhase::SoundPaused
                    ),
            ),
        };
        if !self.viewed {
            let sound_failed = !now_active
                && matches!(
                    state.state,
                    PlaybackState::StoppedAtError | PlaybackState::StoppedAtStart
                );
            let never_started = !*active && now_secs - *since > *limit;
            if frame_failed || (!started && (sound_failed || never_started)) {
                runtime.forget_view_once(self.msg_id);
                return ViewOnceOutcome::Failed;
            }
            // A clip shorter than one frame of this widget: it was played to its end.
            if started || (ended && state.state == PlaybackState::StoppedAtEnd) {
                self.viewed = true;
                if ended {
                    self.close_requested = true;
                }
                return if self.outgoing {
                    ViewOnceOutcome::Open
                } else {
                    ViewOnceOutcome::Viewed
                };
            }
        }
        if ended {
            return self.close(runtime);
        }
        ViewOnceOutcome::Open
    }

    /// Stops the message and drops what was kept to play it.
    pub fn close(&mut self, runtime: &mut HistoryMediaRuntime) -> ViewOnceOutcome {
        runtime.forget_view_once(self.msg_id);
        ViewOnceOutcome::Closed {
            burn: self.viewed && !self.outgoing,
        }
    }

    /// Returns (close clicked, a video frame is on screen, the video failed).
    fn paint(
        &mut self,
        ui: &Ui,
        runtime: &mut HistoryMediaRuntime,
        colors: &HistoryColors,
    ) -> (bool, bool, bool) {
        let ctx = ui.ctx();
        let screen = ctx.viewport_rect();
        let over = tg_ui::over::Over::page(ctx, ("tg_view_once_layer", self.msg_id.0));
        let mut close = over.back();
        let mut frame = (false, false);
        Area::new(Id::unique(("tg_view_once_layer", self.msg_id.0)))
            .order(Order::Foreground)
            .fade_in(false)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, backdrop) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(178));
                close |= over.beside(backdrop.clicked());

                let content_rect = match &self.content {
                    Content::Voice(_) => Rect::from_center_size(rect.center(), VOICE_BUBBLE),
                    Content::Round(_) => {
                        let side = (st::max_video_message_size.0 as f32)
                            .min(rect.height() - 200.0)
                            .max(80.0);
                        Rect::from_center_size(rect.center(), Vec2::splat(side))
                    }
                };
                self.paint_hint(ui, content_rect);
                match self.content.clone() {
                    Content::Voice(voice) => {
                        self.paint_voice(ui, content_rect, &voice, runtime, colors);
                    }
                    Content::Round(round) => {
                        let shown = paint_round_video_inline(
                            ui,
                            self.peer_id,
                            self.msg_id,
                            &self.sender_name,
                            &round,
                            content_rect,
                            colors,
                            runtime,
                        );
                        if let Some(shown) = shown {
                            frame = (shown.texture.is_some(), shown.error.is_some());
                        }
                    }
                }
                close |= self.paint_close_button(ui, rect, content_rect, colors);
            });
        (close, frame.0, frame.1 && !frame.0)
    }

    /// `lng_ttl_voice_tooltip_in` and its round video / sender variants.
    fn hint_text(&self) -> String {
        use tg_lang::tr;
        match (&self.content, self.outgoing) {
            (Content::Voice(_), false) => tr::lng_ttl_voice_tooltip_in(),
            (Content::Round(_), false) => tr::lng_ttl_round_tooltip_in(),
            (Content::Voice(_), true) => tr::lng_ttl_voice_tooltip_out(&self.peer_name),
            (Content::Round(_), true) => tr::lng_ttl_round_tooltip_out(&self.peer_name),
        }
        .replace("**", "")
    }

    fn paint_hint(&self, ui: &Ui, content_rect: Rect) {
        let galley = ui.painter().layout(
            self.hint_text(),
            FontId::proportional(13.0),
            Color32::WHITE,
            st::dialogs_stories_tooltip_max_width.0 as f32,
        );
        let padding = Vec2::new(12.0, 8.0);
        let rect = Align2::CENTER_BOTTOM.anchor_size(
            Pos2::new(content_rect.center().x, content_rect.top() - 16.0),
            galley.size() + 2.0 * padding,
        );
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), Color32::from_black_alpha(204));
        ui.painter()
            .galley(rect.min + padding, galley, Color32::WHITE);
    }

    fn paint_close_button(
        &self,
        ui: &Ui,
        screen: Rect,
        content_rect: Rect,
        colors: &HistoryColors,
    ) -> bool {
        let label = if self.outgoing {
            tg_lang::tr::lng_close()
        } else {
            tg_lang::tr::lng_ttl_voice_close_in()
        };
        let galley =
            ui.painter()
                .layout_no_wrap(label.clone(), FontId::proportional(14.0), Color32::WHITE);
        let height = st::ttl_media_button.height.0 as f32;
        let size = Vec2::new(galley.size().x + height, height);
        let bottom = (screen.bottom() - st::ttl_media_button_bottom_skip.0 as f32)
            .max(content_rect.bottom() + 8.0 + height);
        let rect = Align2::CENTER_BOTTOM.anchor_size(Pos2::new(screen.center().x, bottom), size);
        let resp = ui.interact(
            rect,
            Id::unique(("tg_view_once_close", self.msg_id.0)),
            Sense::click(),
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        ui.painter().rect_filled(
            rect,
            CornerRadius::same((height / 2.0) as u8),
            colors.accent,
        );
        let text_pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(text_pos, galley, Color32::WHITE);
        resp.clicked()
    }

    /// The voice message bubble: play / pause, the waveform and the time left. The waveform
    /// cannot be used to seek, as in tdesktop.
    fn paint_voice(
        &mut self,
        ui: &Ui,
        rect: Rect,
        voice: &VoiceAttachment,
        runtime: &mut HistoryMediaRuntime,
        colors: &HistoryColors,
    ) {
        let (bg, active_color, inactive, date_fg) = if self.outgoing {
            (
                colors.msg_out_bg,
                colors.wave_out_active,
                colors.wave_out_inactive,
                colors.msg_out_date_fg,
            )
        } else {
            (
                colors.msg_in_bg,
                colors.wave_in_active,
                colors.wave_in_inactive,
                colors.msg_in_date_fg,
            )
        };
        let (is_active, is_playing, progress, _, _) =
            runtime.audio_item_state(self.msg_id, AudioType::Voice);
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(12), bg);
        let button = Rect::from_min_size(
            rect.min + Vec2::splat(VOICE_PADDING),
            Vec2::splat(VOICE_BUTTON),
        );
        let c = button.center();
        painter.circle_filled(c, VOICE_BUTTON / 2.0, active_color);
        if matches!(self.stage, Stage::Loading { .. }) {
            // The message is on its way: a turning arc instead of the play icon.
            let start = ui.input(|i| i.time) as f32 * 4.0;
            let points = (0..=16)
                .map(|i| c + Vec2::angled(start + i as f32 * 0.25) * (VOICE_BUTTON / 2.0 - 6.0))
                .collect();
            painter.add(Shape::line(points, Stroke::new(2.5, Color32::WHITE)));
        } else if is_playing {
            for dx in [-3.5, 3.5] {
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(c.x + dx, c.y), Vec2::new(3.2, 13.0)),
                    CornerRadius::same(1),
                    Color32::WHITE,
                );
            }
        } else {
            painter.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 4.0, c.y - 7.5),
                    Pos2::new(c.x + 8.0, c.y),
                    Pos2::new(c.x - 4.0, c.y + 7.5),
                ],
                Color32::WHITE,
                Stroke::NONE,
            ));
        }

        let left = button.right() + VOICE_PADDING;
        let wave_width =
            waveform_available_width((rect.right() - VOICE_PADDING - left).floor() as i32);
        let bars = self
            .bars
            .bars(self.msg_id, &voice.waveform_5bit, wave_width);
        paint_waveform_bars(
            painter,
            Pos2::new(left, button.top()),
            &bars,
            wave_width,
            if is_active { progress } else { 0.0 },
            active_color,
            inactive,
        );
        let left_secs = f64::from(voice.duration_secs) * (1.0 - f64::from(progress));
        painter.text(
            Pos2::new(left, button.bottom()),
            Align2::LEFT_BOTTOM,
            format_duration(left_secs.ceil() as u32),
            FontId::proportional(13.0),
            date_fg,
        );

        let resp = ui.interact(
            button,
            Id::unique(("tg_view_once_play", self.msg_id.0)),
            Sense::click(),
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() && is_active {
            runtime.toggle_or_seek_voice(
                self.peer_id,
                self.msg_id,
                &self.sender_name,
                voice.duration_secs,
                None,
            );
        }
        // A click on the bubble is not a click on the backdrop.
        let _ = ui.interact(
            rect.with_min_x(button.right()),
            Id::unique(("tg_view_once_bubble", self.msg_id.0)),
            Sense::click(),
        );
    }
}
