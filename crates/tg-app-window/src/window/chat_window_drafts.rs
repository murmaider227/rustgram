//! The text field of a separate chat window is the draft of its chat, as in the main window
//! (`HistoryWidget::applyDraft`, `saveDraftIfNeeded`): it opens with the draft, saves what is typed
//! a moment later and before the window goes, and takes over a draft changed elsewhere while
//! nothing was typed.

use std::collections::HashMap;
use std::time::Duration;

use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::{HistoryBackend, SendMessageExtended};
use tg_app_core::history::sections_model::{ThreadKey, text_with_entities_to_markdown};
use tg_app_core::stand_in::types::{PeerId, PeerKind};
use tg_app_core::user_error::{self, UserFacingError};
use tg_app_history::history::compose::{DraftSaveDue, DraftSaveScheduler, SAVE_DRAFT_TIMEOUT_MS};
use tg_app_history::history::text_bridge::parse_compose_markdown;
use tg_app_history::history::user_errors::send_target;

use super::chat_preview::{SavedChatWindow, SavedWindowsManager};

/// How often the stored draft of an open window is looked at.
const CHECK_INTERVAL_MS: u64 = 500;

/// One field and the draft behind it.
#[derive(Debug, Default)]
struct Field {
    /// The draft as last seen in the store.
    stored: Option<RichThreadDraft>,
    /// The field when it was last loaded or saved.
    shown: String,
    /// The field at the last frame.
    seen: String,
    timer: DraftSaveScheduler,
    next_check_ms: u64,
    /// The user knows that the draft may have been sent before the last exit.
    told_of_doubt: bool,
}

impl Field {
    fn open(window: &mut SavedChatWindow, backend: &dyn HistoryBackend, now_ms: u64) -> Self {
        let mut field = Self {
            next_check_ms: now_ms + CHECK_INTERVAL_MS,
            ..Self::default()
        };
        let stored = backend.load_rich_draft(thread(window));
        if stored.is_some() {
            window.draft_text = field_text(stored.as_ref());
            field.shown.clone_from(&window.draft_text);
        }
        field.stored = stored;
        field.seen.clone_from(&field.shown);
        field
    }

    /// Takes over a draft that changed elsewhere, unless something was typed here.
    fn refresh(&mut self, window: &mut SavedChatWindow, backend: &dyn HistoryBackend, now_ms: u64) {
        if now_ms < self.next_check_ms {
            return;
        }
        self.next_check_ms = now_ms + CHECK_INTERVAL_MS;
        let stored = backend.load_rich_draft(thread(window));
        if stored == self.stored {
            return;
        }
        let text = field_text(stored.as_ref());
        self.stored = stored;
        // Our own save can come back slightly different; that is no reason to touch the field.
        if window.draft_text == self.shown && text.trim() != self.shown.trim() {
            self.shown.clone_from(&text);
            self.seen.clone_from(&text);
            window.draft_text = text;
        }
    }

    fn save(&mut self, window: &SavedChatWindow, backend: &mut dyn HistoryBackend) {
        if window.draft_text == self.shown {
            return;
        }
        let draft = RichThreadDraft {
            text: parse_compose_markdown(&window.draft_text),
            ..self.stored.take().unwrap_or_default()
        };
        self.stored =
            (!draft.text.text.trim().is_empty() || draft.reply_to.is_some()).then_some(draft);
        backend.save_rich_draft(thread(window), self.stored.clone());
        self.shown.clone_from(&window.draft_text);
    }
}

fn thread(window: &SavedChatWindow) -> ThreadKey {
    ThreadKey::Main(PeerId(window.peer_id))
}

fn field_text(draft: Option<&RichThreadDraft>) -> String {
    draft.map_or_else(String::new, |d| text_with_entities_to_markdown(&d.text))
}

/// The fields of the separate windows, by chat.
#[derive(Debug, Default)]
pub(super) struct WindowFields(HashMap<i64, Field>);

impl SavedWindowsManager {
    /// Keeps the fields and the drafts of their chats in step. Call every frame; returns when to
    /// look again while something is waiting to be saved.
    pub fn sync_drafts(
        &mut self,
        backend: &mut dyn HistoryBackend,
        now_ms: u64,
    ) -> Option<Duration> {
        self.save_closed(backend);
        let mut waiting = false;
        for window in &mut self.open {
            let field = self
                .fields
                .0
                .entry(window.peer_id)
                .or_insert_with(|| Field::open(window, backend, now_ms));
            // Stored drafts are read after the start, so this can turn up late.
            if !field.told_of_doubt
                && field.stored.is_some()
                && backend.draft_may_be_sent(thread(window))
            {
                field.told_of_doubt = true;
                self.doubt = true;
            }
            field.refresh(window, backend, now_ms);
            if window.draft_text != field.seen {
                field.seen.clone_from(&window.draft_text);
                field.timer.mark_edited(now_ms);
            }
            if field.timer.poll(now_ms) != DraftSaveDue::None {
                field.save(window, backend);
            }
            waiting |= field.timer.is_dirty();
        }
        waiting.then(|| Duration::from_millis(SAVE_DRAFT_TIMEOUT_MS))
    }

    /// Whether a window shows a text that may have been sent already; `true` once per window.
    pub fn take_doubt(&mut self) -> bool {
        std::mem::take(&mut self.doubt)
    }

    /// Saves every field now: the windows are about to go.
    pub fn save_drafts(&mut self, backend: &mut dyn HistoryBackend) {
        self.save_closed(backend);
        for window in &self.open {
            if let Some(field) = self.fields.0.get_mut(&window.peer_id) {
                field.save(window, backend);
            }
        }
    }

    /// A closed window keeps nothing: its text is the draft, and it opens with the draft again.
    fn save_closed(&mut self, backend: &mut dyn HistoryBackend) {
        for window in &mut self.closed {
            let reopened = self.open.iter().any(|w| w.peer_id == window.peer_id);
            if !reopened && let Some(mut field) = self.fields.0.remove(&window.peer_id) {
                field.save(window, backend);
                window.draft_text.clear();
            }
        }
    }

    /// Files went out from the window of `peer_id`: with them the reply of its draft, and the text
    /// if it was the caption.
    pub(super) fn files_sent(
        &mut self,
        peer_id: i64,
        with_text: bool,
        backend: &mut dyn HistoryBackend,
    ) {
        let Some(window) = self.open.iter_mut().find(|w| w.peer_id == peer_id) else {
            return;
        };
        let field = self.fields.0.entry(peer_id).or_default();
        if with_text {
            window.draft_text.clear();
            backend.forget_sent_draft(thread(window));
            field.stored = None;
            field.shown.clear();
            field.seen.clear();
            field.timer.reset();
        } else if field.stored.as_ref().is_some_and(|d| d.reply_to.is_some()) {
            // Saves the text again, without the reply.
            field.stored = None;
            field.shown.clear();
            field.save(window, backend);
            if window.draft_text.is_empty() {
                backend.save_rich_draft(thread(window), None);
            }
        }
    }

    /// Sends `text` from the window of `peer_id`. A refused text goes back into the field.
    pub fn send_from_window(
        &mut self,
        peer_id: PeerId,
        text: &str,
        backend: &mut dyn HistoryBackend,
    ) -> Result<(), UserFacingError> {
        let field = self.fields.0.entry(peer_id.0).or_default();
        let draft = field.stored.clone().unwrap_or_default();
        let request = SendMessageExtended {
            text: parse_compose_markdown(text.trim()),
            reply_to: draft.reply_to,
            reply_quote: draft.reply_quote,
            no_webpage: draft.no_webpage,
            clear_draft: true,
            ..SendMessageExtended::default()
        };
        match backend.send_message_extended(peer_id, request) {
            Ok(_) => {
                backend.forget_sent_draft(ThreadKey::Main(peer_id));
                field.stored = None;
                field.shown.clear();
                field.seen.clear();
                field.timer.reset();
                Ok(())
            }
            Err(error) => {
                if let Some(window) = self.open.iter_mut().find(|w| w.peer_id == peer_id.0)
                    && window.draft_text.trim().is_empty()
                {
                    text.clone_into(&mut window.draft_text);
                }
                let kind = backend
                    .peer_info(peer_id)
                    .map_or(PeerKind::User, |info| info.summary.kind);
                Err(user_error::send_message(&error, send_target(kind)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_app_core::stand_in::types::MsgId;
    use tg_app_history::history::mock::MockHistoryStore;
    use tg_text::TextWithEntities;

    fn peer() -> PeerId {
        PeerId::from_user(1001)
    }

    fn other() -> PeerId {
        PeerId::from_user(1002)
    }

    fn windows(peers: &[PeerId]) -> SavedWindowsManager {
        let mut windows = SavedWindowsManager::new();
        for &peer in peers {
            windows.open_window(SavedChatWindow::new(peer, "Chat"));
        }
        windows
    }

    fn draft(text: &str) -> Option<RichThreadDraft> {
        Some(RichThreadDraft {
            text: TextWithEntities::simple(text),
            ..RichThreadDraft::default()
        })
    }

    fn stored(backend: &MockHistoryStore, peer: PeerId) -> Option<String> {
        backend
            .load_rich_draft(ThreadKey::Main(peer))
            .map(|d| d.text.text)
    }

    fn newest(backend: &MockHistoryStore, peer: PeerId) -> String {
        let slice = backend.load_slice_around(peer, MsgId::SHOW_AT_END, 1, 0);
        slice.messages.last().expect("a message").text.text.clone()
    }

    #[test]
    fn a_window_opens_with_the_draft_and_does_not_overwrite_it() {
        let mut backend = MockHistoryStore::new();
        backend.save_rich_draft(ThreadKey::Main(peer()), draft("half a thought"));
        let mut windows = windows(&[peer()]);
        windows.sync_drafts(&mut backend, 0);
        assert_eq!(windows.open_windows()[0].draft_text, "half a thought");
        windows.sync_drafts(&mut backend, 60_000);
        windows.save_drafts(&mut backend);
        assert_eq!(stored(&backend, peer()).as_deref(), Some("half a thought"));

        // Changed in the main window: the untouched field follows.
        backend.save_rich_draft(ThreadKey::Main(peer()), draft("the whole thought"));
        windows.sync_drafts(&mut backend, 120_000);
        assert_eq!(windows.open_windows()[0].draft_text, "the whole thought");
    }

    #[test]
    fn typed_text_is_saved_after_a_moment_on_close_and_at_exit() {
        let mut backend = MockHistoryStore::new();
        let mut windows = windows(&[peer(), other()]);
        windows.sync_drafts(&mut backend, 0);
        windows.open[0].draft_text = "typed".to_owned();
        assert!(windows.sync_drafts(&mut backend, 100).is_some());
        assert_eq!(stored(&backend, peer()), None, "still typing");
        assert!(windows.sync_drafts(&mut backend, 5_000).is_none());
        assert_eq!(stored(&backend, peer()).as_deref(), Some("typed"));

        windows.open[0].draft_text = "typed, then closed".to_owned();
        assert!(windows.close_window(peer()));
        windows.sync_drafts(&mut backend, 5_100);
        assert_eq!(
            stored(&backend, peer()).as_deref(),
            Some("typed, then closed")
        );
        assert_eq!(windows.reopen_last_closed(), Some(peer()));
        windows.sync_drafts(&mut backend, 5_200);
        assert_eq!(windows.open[1].draft_text, "typed, then closed");

        windows.open[0].draft_text = "typed at exit".to_owned();
        windows.save_drafts(&mut backend);
        assert_eq!(stored(&backend, other()).as_deref(), Some("typed at exit"));
    }

    #[test]
    fn sending_from_a_window_sends_and_drops_the_draft() {
        let mut backend = MockHistoryStore::new();
        backend.save_rich_draft(ThreadKey::Main(peer()), draft("see you at six"));
        let mut windows = windows(&[peer()]);
        windows.sync_drafts(&mut backend, 0);
        let text = std::mem::take(&mut windows.open[0].draft_text);
        windows
            .send_from_window(peer(), &text, &mut backend)
            .expect("sent");
        assert_eq!(newest(&backend, peer()), "see you at six");
        assert_eq!(stored(&backend, peer()), None);
        windows.sync_drafts(&mut backend, 60_000);
        assert_eq!(windows.open[0].draft_text, "");
    }

    #[test]
    fn a_refused_text_returns_to_the_window() {
        let mut backend = MockHistoryStore::new();
        let mut windows = windows(&[peer()]);
        windows.sync_drafts(&mut backend, 0);
        // The mock refuses an empty message.
        assert!(
            windows
                .send_from_window(peer(), "   ", &mut backend)
                .is_err()
        );
        assert_eq!(windows.open[0].draft_text, "   ");
    }
}
