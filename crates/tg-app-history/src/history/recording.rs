//! Nothing recorded is thrown away without a question, and nothing is recorded out of sight
//! (`VoiceRecordBar::showDiscardBox`, `ComposeControls::preventsClose`). The window asks before it
//! leaves the place with the recording: it knows where the person wants to go.

use egui::Ui;
use tg_app_core::history::backend::{HistoryBackend, TypingAction};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;

use super::HistoryWidget;
use super::backend::{HistoryMedia, SendMessageExtended};
use super::compose_search::ComposeSearch;
use super::field_events::Outgoing;
use super::sections_ui::HistorySectionKind;
use super::theme::HistoryColors;

/// The question whether a recording can be thrown away.
#[derive(Default)]
pub(super) struct DiscardBox {
    /// A finished recording that was not sent: no time was chosen for it.
    finished: Option<Outgoing>,
    /// Escape was pressed: as "Cancel".
    keep: bool,
}

/// Whether `out` holds something that was recorded.
pub(super) fn is_recorded(out: &Outgoing) -> bool {
    let recorded = |m: &SendMessageExtended| {
        m.voice_ogg.is_some() || matches!(m.media, Some(HistoryMedia::RoundVideo(_)))
    };
    matches!(out, Outgoing::Messages(all) if all.iter().any(recorded))
}

/// Removes the files of a recording nobody wants.
fn throw_away(out: Outgoing) {
    if let Outgoing::Messages(all) = out {
        for path in all.into_iter().filter_map(|m| m.round_video_path) {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl HistoryWidget {
    /// Whether something is recorded, or was and is not sent yet, in the field on screen.
    #[must_use]
    pub fn has_recording(&self) -> bool {
        self.compose.is_recording()
            || self.waiting_for_time.as_ref().is_some_and(is_recorded)
            || self
                .discard_box
                .as_ref()
                .is_some_and(|asked| asked.finished.is_some())
    }

    /// Asks whether the recording can go; `false` when there is none.
    pub fn ask_to_discard(&mut self) -> bool {
        let has = self.has_recording();
        if has && self.discard_box.is_none() {
            self.discard_box = Some(DiscardBox::default());
        }
        has
    }

    /// No time was chosen for a finished recording: nothing of it is lost before it is asked.
    pub(super) fn ask_to_discard_finished(&mut self, out: Outgoing) {
        self.discard_box = Some(DiscardBox {
            finished: Some(out),
            keep: false,
        });
    }

    /// Escape closes the question; `false` when it is not open.
    pub(super) fn escape_question(&mut self) -> bool {
        if std::mem::take(&mut self.cancel_edit_box) {
            return true;
        }
        self.discard_box
            .as_mut()
            .map(|asked| asked.keep = true)
            .is_some()
    }

    /// The recording stays; a finished one asks for its time again.
    fn keep_recording(&mut self, backend: &dyn HistoryBackend) {
        let finished = self.discard_box.take().and_then(|asked| asked.finished);
        if let Some(out) = finished
            && let Some(info) = self.field_info(backend)
        {
            self.ask_time(out, &info, backend);
        }
    }

    /// Ends the recording for good.
    fn discard_recording(&mut self, backend: &mut dyn HistoryBackend) {
        if self.compose.stop_recording() {
            backend.send_typing_in(self.field_place(), TypingAction::Cancel);
        }
        let finished = self.discard_box.take().and_then(|asked| asked.finished);
        let waiting = self.waiting_for_time.take_if(|out| is_recorded(out));
        if waiting.is_some() {
            self.schedule_box = None;
        }
        for out in [finished, waiting].into_iter().flatten() {
            throw_away(out);
        }
    }

    /// Escape while a message is edited: a changed text is not thrown away without a question
    /// (`ComposeControls::maybeCancelEditMessage`).
    pub(super) fn cancel_edit_or_ask(&mut self) {
        let Some(edit) = self.compose.edit_draft() else {
            return;
        };
        let as_it_was = self
            .find_loaded_message(edit.msg_id)
            .is_some_and(|m| m.text == edit.text);
        if as_it_was {
            self.compose.cancel_mode();
        } else {
            self.cancel_edit_box = true;
        }
    }

    fn show_cancel_edit_box(&mut self, ui: &mut Ui, palette: &Palette) {
        if self.compose.edit_draft().is_none() {
            // Saved meanwhile.
            self.cancel_edit_box = false;
            return;
        }
        let answer = super::compose_boxes::show_question(
            ui,
            &tg_lang::tr::lng_cancel_edit_post_sure(),
            (
                &tg_lang::tr::lng_cancel_edit_post_yes(),
                &tg_lang::tr::lng_cancel_edit_post_no(),
            ),
            &HistoryColors::from_palette(palette),
        );
        if let Some(sure) = answer {
            self.cancel_edit_box = false;
            if sure {
                self.compose.cancel_mode();
            }
        }
    }

    /// Shows the question about a recording or an edit while it is open. Returns whether the
    /// recording is gone, once answered.
    pub fn show_discard_box(
        &mut self,
        ui: &mut Ui,
        palette: &Palette,
        backend: &mut dyn HistoryBackend,
    ) -> Option<bool> {
        if self.cancel_edit_box {
            self.show_cancel_edit_box(ui, palette);
        }
        if self.discard_box.as_ref()?.keep {
            self.keep_recording(&*backend);
            return Some(false);
        }
        if !self.has_recording() {
            self.discard_box = None;
            return Some(true);
        }
        use tg_lang::tr;
        let done = !self.compose.is_recording() || self.compose.voice_recorder.is_paused();
        let round = !self.compose.voice_recorder.is_active();
        let text = match (done, round) {
            (true, true) => tr::lng_record_listen_cancel_sure_round(),
            (true, false) => tr::lng_record_listen_cancel_sure(),
            (false, true) => tr::lng_record_lock_cancel_sure_round(),
            (false, false) => tr::lng_record_lock_cancel_sure(),
        };
        let sure = super::compose_boxes::show_question(
            ui,
            &text,
            (&tr::lng_record_lock_discard(), &tg_lang::tr::lng_cancel()),
            &HistoryColors::from_palette(palette),
        )?;
        if sure {
            self.discard_recording(backend);
        } else {
            self.keep_recording(&*backend);
        }
        Some(sure)
    }

    /// The view goes out of sight without the person asking for it: another account, the lock.
    pub fn pause_recording(&mut self) {
        self.compose.pause_recording();
    }

    /// Where the view is.
    #[must_use]
    pub fn view_place(&self) -> ViewPlace {
        ViewPlace {
            section: self.active_section,
            direct: self.monoforum_active.clone(),
            over: self.monoforum_over,
            person: self.monoforum_section.active_sublist,
            searching: self.search_open,
            search: None,
        }
    }

    /// Where the view is about to go, with the search that was begun for it.
    pub fn take_view_place(&mut self) -> ViewPlace {
        let mut place = self.view_place();
        if place.searching {
            place.search = Some(std::mem::take(&mut self.compose_search));
        }
        place
    }

    /// Goes to a place that was kept.
    pub fn go_to_view_place(&mut self, place: ViewPlace) {
        self.active_section = place.section;
        self.monoforum_active = place.direct;
        self.monoforum_over = place.over;
        self.monoforum_section.active_sublist = place.person;
        self.close_chat_search();
        if place.searching {
            self.search_open = true;
            self.compose_search = place.search.unwrap_or_default();
        }
    }
}

/// Where a chat view is: the section, the direct messages of a channel, the search.
#[derive(Debug, Default)]
pub struct ViewPlace {
    section: Option<HistorySectionKind>,
    direct: Option<(PeerId, String, bool)>,
    over: Option<PeerId>,
    person: Option<PeerId>,
    searching: bool,
    search: Option<ComposeSearch>,
}

impl ViewPlace {
    /// Whether the same field is on screen in both.
    #[must_use]
    pub fn has_same_field(&self, other: &Self) -> bool {
        self.section == other.section
            && self.direct == other.direct
            && self.person == other.person
            && self.searching == other.searching
    }
}
