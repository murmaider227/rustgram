//! One sound of a kind for the whole program: `Media::Player::Instance` is one object in
//! tdesktop, here every list of messages has a [`crate::PlayerInstance`] of its own. What one
//! of them starts takes the place of what the others play, whichever chat, window or account they
//! belong to.
//!
//! The players live on the thread of the user interface, and so does their stage.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex, Weak};

use crate::mixer::MixerCore;
use crate::output::AudioOutputEngine;
use crate::player::save_last_playback_position;
use crate::source::ResumePositionStore;
use crate::types::{AudioType, PlaybackState};

thread_local! {
    static STAGE: RefCell<Stage> = RefCell::new(Stage::default());
}

#[derive(Default)]
struct Stage {
    next_id: u64,
    seats: Vec<Seat>,
    /// The player whose song waits for the end of a voice message (`resumeOnVoiceEnd`).
    waiting: Option<u64>,
}

struct Seat {
    id: u64,
    mixer: Weak<Mutex<MixerCore>>,
    output: Option<Weak<AudioOutputEngine>>,
    positions: Arc<dyn ResumePositionStore>,
    taken: Rc<Taken>,
}

/// What another player took from this one.
#[derive(Default)]
struct Taken {
    song: Cell<bool>,
    voice: Cell<bool>,
}

impl Taken {
    fn of(&self, audio_type: AudioType) -> Option<&Cell<bool>> {
        match audio_type {
            AudioType::Song => Some(&self.song),
            AudioType::Voice => Some(&self.voice),
            _ => None,
        }
    }
}

/// The place of one player among all of them; it is given up when the player is dropped.
pub(crate) struct StagePlace {
    id: u64,
    taken: Rc<Taken>,
}

impl StagePlace {
    pub(crate) fn new(
        mixer: &Arc<Mutex<MixerCore>>,
        output: Option<&Arc<AudioOutputEngine>>,
        positions: &Arc<dyn ResumePositionStore>,
    ) -> Self {
        let taken = Rc::<Taken>::default();
        let id = STAGE.with_borrow_mut(|stage| {
            stage.next_id += 1;
            stage.seats.push(Seat {
                id: stage.next_id,
                mixer: Arc::downgrade(mixer),
                output: output.map(Arc::downgrade),
                positions: Arc::clone(positions),
                taken: Rc::clone(&taken),
            });
            stage.next_id
        });
        Self { id, taken }
    }

    /// Whether another player started a track of this kind since this one did.
    pub(crate) fn is_taken(&self, audio_type: AudioType) -> bool {
        self.taken.of(audio_type).is_some_and(Cell::get)
    }

    /// This player starts a track: what the others have of its kind stops.
    pub(crate) fn take(&self, audio_type: AudioType) {
        if let Some(taken) = self.taken.of(audio_type) {
            taken.set(false);
        }
        STAGE.with_borrow_mut(|stage| {
            if audio_type == AudioType::Song {
                stage.waiting = None;
            }
            for seat in stage.seats.iter().filter(|seat| seat.id != self.id) {
                seat.stop(audio_type);
            }
        });
    }

    /// A voice message starts: the song that sounds, whoever plays it, waits for its end
    /// (`Instance::pauseSongForVoice`).
    pub(crate) fn pause_song(&self) {
        STAGE.with_borrow_mut(|stage| {
            if let Some(seat) = stage.seats.iter().find(|seat| seat.pause(AudioType::Song)) {
                stage.waiting = Some(seat.id);
            }
        });
    }

    /// The song of this player no longer waits: the person started or stopped it.
    pub(crate) fn forget_waiting(&self) {
        STAGE.with_borrow_mut(|stage| {
            stage.waiting.take_if(|id| *id == self.id);
        });
    }

    /// No song waits any more, whoever plays it.
    pub(crate) fn forget_all_waiting(&self) {
        STAGE.with_borrow_mut(|stage| stage.waiting = None);
    }

    /// The voice message ended: the song that waited goes on (`Instance::resumeSong…`).
    pub(crate) fn resume_song(&self) {
        STAGE.with_borrow_mut(|stage| {
            let waiting = stage.waiting.take();
            if let Some(seat) = stage.seats.iter().find(|seat| Some(seat.id) == waiting) {
                seat.resume_song();
            }
        });
    }
}

impl Drop for StagePlace {
    fn drop(&mut self) {
        // The thread may be ending.
        let _ = STAGE.try_with(|stage| {
            if let Ok(mut stage) = stage.try_borrow_mut() {
                stage.seats.retain(|seat| seat.id != self.id);
                stage.waiting.take_if(|id| *id == self.id);
            }
        });
    }
}

/// A video with sound starts: whatever sounds, in whichever chat, window or account, is paused
/// (`OverlayWidget::playbackPauseMusic`). Nothing goes on by itself afterwards.
pub fn pause_music() {
    STAGE.with_borrow_mut(|stage| {
        for seat in &stage.seats {
            seat.pause(AudioType::Voice);
            seat.pause(AudioType::Song);
        }
    });
}

/// A sound of another kind is heard for so long, as that of a notification: whatever plays gets
/// quieter meanwhile (`mixer()->suppressAll`, `scheduleFaderCallback`).
pub fn lower_music(duration_ms: i64) {
    STAGE.with_borrow(|stage| {
        for seat in &stage.seats {
            seat.lower(duration_ms);
        }
    });
}

impl Seat {
    fn lower(&self, duration_ms: i64) {
        let Some(mixer) = self.mixer.upgrade() else {
            return;
        };
        let Ok(mut mixer) = mixer.lock() else {
            return;
        };
        // The time goes on only while something is played: what starts later must not begin quiet.
        let kinds = [AudioType::Voice, AudioType::Song, AudioType::Video];
        if kinds
            .iter()
            .any(|kind| mixer.current_state(*kind).state.is_active())
        {
            mixer.suppress_all(duration_ms);
        }
    }

    fn stop(&self, audio_type: AudioType) {
        if let Some(taken) = self.taken.of(audio_type) {
            taken.set(true);
        }
        let Some(mixer) = self.mixer.upgrade() else {
            return;
        };
        let Ok(mut mixer) = mixer.lock() else {
            return;
        };
        let state = mixer.current_state(audio_type);
        if state.id.is_valid() && !state.state.is_stopped() {
            save_last_playback_position(&state.id, &state, self.positions.as_ref());
            mixer.stop_with_state(state.id, PlaybackState::Stopped);
        }
    }

    fn pause(&self, audio_type: AudioType) -> bool {
        let Some(mixer) = self.mixer.upgrade() else {
            return false;
        };
        let Ok(mut mixer) = mixer.lock() else {
            return false;
        };
        let state = mixer.current_state(audio_type);
        let sounds = state.id.is_valid()
            && !state.state.is_stopped()
            && !state.state.is_paused()
            && state.state != PlaybackState::Pausing;
        sounds && mixer.pause(state.id, false)
    }

    fn resume_song(&self) {
        let Some(mixer) = self.mixer.upgrade() else {
            return;
        };
        if let Ok(mut mixer) = mixer.lock() {
            let id = mixer.current_state(AudioType::Song).id;
            mixer.resume(id, false);
        }
        if let Some(output) = self.output.as_ref().and_then(Weak::upgrade) {
            let _ = output.ensure_attached();
        }
    }
}
