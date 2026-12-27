//! An unfinished edit stays with its chat: it is kept while the user looks at other chats and over
//! a restart, and opens again with the chat (`HistoryWidget::saveFieldToHistoryLocalDraft`,
//! `applyDraft`, `Data::DraftKey::LocalEdit`).

use tg_app_core::history::backend::{EditDraft, HistoryBackend, SendPlace};
use tg_app_core::stand_in::types::{MsgId, PeerId};

use super::HistoryWidget;
use super::compose::{
    ComposeControls, ComposeMode, DraftSaveDue, DraftSaveScheduler, SAVE_DRAFT_TIMEOUT_MS,
};

/// How often a chat without an edit is asked for one: the stored ones are read after the start.
const CHECK_INTERVAL_MS: u64 = 500;

#[derive(Default)]
pub(super) struct EditDrafts {
    /// What is stored for the open chat.
    stored: Option<EditDraft>,
    /// The edit at the last frame.
    seen: Option<EditDraft>,
    timer: DraftSaveScheduler,
    next_check_ms: u64,
}

/// Texts the server was asked to save (`Data::Draft::saveRequestId`): the place whose field they
/// are from, the chat of the message, and the edit.
#[derive(Default)]
pub(super) struct SavingEdits(Vec<(SendPlace, PeerId, EditDraft)>);

impl EditDrafts {
    /// Another chat was opened: its edit is looked for at once.
    pub(super) fn opened(&mut self) {
        self.stored = None;
        self.seen = None;
        self.timer.reset();
        self.next_check_ms = 0;
    }

    /// Stores the edit in the field, or that there is none any more.
    pub(super) fn save_now(
        &mut self,
        place: SendPlace,
        compose: &ComposeControls,
        backend: &mut dyn HistoryBackend,
    ) {
        let current = compose.edit_draft();
        if !place.thread.peer_id().is_zero() && current != self.stored {
            backend.save_place_edit(place, current.clone());
            self.stored = current;
        }
        self.timer.reset();
    }
}

impl SavingEdits {
    /// The edit in the field of `place` went to the server.
    pub(super) fn saving(&mut self, place: SendPlace, peer_id: PeerId, compose: &ComposeControls) {
        if let Some(edit) = compose.edit_draft() {
            self.0.push((place, peer_id, edit));
        }
    }

    /// Whether the server was asked to save this very text.
    fn is_saving(&self, place: SendPlace, edit: &EditDraft) -> bool {
        self.0
            .iter()
            .any(|(of, _, sent)| *of == place && sent == edit)
    }

    /// The server answered the oldest edit of this message that waits. Returns whether a later one
    /// of it still does. A saved edit of a chat that is not open is forgotten, unless it was
    /// changed again; the open chat does that itself when its field leaves the edit.
    pub(super) fn answered(
        &mut self,
        peer_id: PeerId,
        msg_id: MsgId,
        saved: bool,
        backend: &mut dyn HistoryBackend,
    ) -> bool {
        let of_message = |(_, peer, edit): &(SendPlace, PeerId, EditDraft)| {
            (*peer, edit.msg_id) == (peer_id, msg_id)
        };
        let Some(index) = self.0.iter().position(of_message) else {
            return false;
        };
        let (place, _, submitted) = self.0.remove(index);
        let edited_again = self.0.iter().any(of_message);
        if saved && !edited_again && backend.load_place_edit(place).as_ref() == Some(&submitted) {
            backend.save_place_edit(place, None);
        }
        edited_again
    }
}

impl HistoryWidget {
    /// Keeps the stored edit of the open chat and its field in step. Call every frame.
    pub(super) fn sync_open_edit(
        &mut self,
        place: SendPlace,
        backend: &mut dyn HistoryBackend,
        ctx: &egui::Context,
        now_ms: u64,
    ) {
        let current = self.compose.edit_draft();
        if current.is_none() && self.edits.stored.is_none() {
            self.resume_stored_edit(place, backend, now_ms);
            return;
        }
        if current.is_none() {
            // Saved or cancelled: it must not come back.
            self.edits.save_now(place, &self.compose, backend);
            self.edits.seen = None;
            return;
        }
        if current != self.edits.seen {
            self.edits.seen = current;
            self.edits.timer.mark_edited(now_ms);
        }
        if self.edits.timer.poll(now_ms) != DraftSaveDue::None {
            self.edits.save_now(place, &self.compose, backend);
        } else if self.edits.timer.is_dirty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(SAVE_DRAFT_TIMEOUT_MS));
        }
    }

    fn resume_stored_edit(&mut self, place: SendPlace, backend: &dyn HistoryBackend, now_ms: u64) {
        let busy = matches!(self.compose.mode, ComposeMode::Forward { .. })
            || self.compose.recording_voice
            || self.compose.is_recording();
        if busy || now_ms < self.edits.next_check_ms {
            return;
        }
        self.edits.next_check_ms = now_ms + CHECK_INTERVAL_MS;
        let Some(edit) = backend.load_place_edit(place) else {
            return;
        };
        let preview = self
            .find_loaded_message(edit.msg_id)
            .map_or_else(|| edit.text.text.clone(), |m| m.preview_snippet());
        let saving = self.saving_edits.is_saving(place, &edit);
        self.edits.stored = Some(edit.clone());
        self.edits.seen = Some(edit.clone());
        self.compose.resume_edit(edit, preview, saving);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::mock::MockHistoryStore;
    use tg_text::TextWithEntities;

    fn first() -> PeerId {
        PeerId::from_user(1001)
    }

    fn edit(text: &str) -> EditDraft {
        EditDraft {
            msg_id: MsgId(7),
            text: TextWithEntities::simple(text),
        }
    }

    /// A chat with an edit in its field.
    fn editing(backend: &mut MockHistoryStore) -> (HistoryWidget, egui::Context) {
        let ctx = egui::Context::default();
        let mut widget = HistoryWidget::new();
        widget.active_peer = first();
        widget.compose.text = "typed before".to_owned();
        widget
            .compose
            .start_edit(MsgId(7), "half an edit".to_owned(), "old".to_owned());
        widget.sync_open_edit(SendPlace::chat(first()), backend, &ctx, 0);
        (widget, ctx)
    }

    #[test]
    fn an_edit_left_for_another_chat_opens_again_with_its_chat() {
        let mut backend = MockHistoryStore::new();
        let (mut widget, ctx) = editing(&mut backend);
        widget.save_open_draft(&mut backend);
        assert_eq!(backend.load_edit_draft(first()), Some(edit("half an edit")));

        // A new window, or the application started again.
        let mut widget = HistoryWidget::new();
        widget.active_peer = first();
        widget.compose.text = "typed before".to_owned();
        widget.sync_open_edit(SendPlace::chat(first()), &mut backend, &ctx, 0);
        assert_eq!(widget.compose.edit_draft(), Some(edit("half an edit")));
        widget.compose.cancel_mode();
        assert_eq!(widget.compose.text, "typed before");
        widget.sync_open_edit(SendPlace::chat(first()), &mut backend, &ctx, 10);
        assert_eq!(backend.load_edit_draft(first()), None, "it was cancelled");
        widget.sync_open_edit(SendPlace::chat(first()), &mut backend, &ctx, 10_000);
        assert_eq!(widget.compose.edit_draft(), None);
    }

    #[test]
    fn an_edit_is_stored_a_moment_after_the_typing_stops() {
        let mut backend = MockHistoryStore::new();
        let (mut widget, ctx) = editing(&mut backend);
        assert_eq!(backend.load_edit_draft(first()), None);
        widget.sync_open_edit(SendPlace::chat(first()), &mut backend, &ctx, 5_000);
        assert_eq!(backend.load_edit_draft(first()), Some(edit("half an edit")));
    }

    #[test]
    fn an_edit_saved_after_its_chat_was_left_is_forgotten() {
        let mut backend = MockHistoryStore::new();
        let (mut widget, _ctx) = editing(&mut backend);
        widget
            .saving_edits
            .saving(SendPlace::chat(first()), first(), &widget.compose);
        widget.save_open_draft(&mut backend);
        widget.active_peer = PeerId::from_user(1002);
        widget
            .saving_edits
            .answered(first(), MsgId(7), true, &mut backend);
        assert_eq!(backend.load_edit_draft(first()), None);

        // A refused one stays for the next visit.
        let (mut widget, _ctx) = editing(&mut backend);
        widget
            .saving_edits
            .saving(SendPlace::chat(first()), first(), &widget.compose);
        widget.save_open_draft(&mut backend);
        widget
            .saving_edits
            .answered(first(), MsgId(7), false, &mut backend);
        assert_eq!(backend.load_edit_draft(first()), Some(edit("half an edit")));
    }
}
